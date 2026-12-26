//! Volume da pele: amostras da carne dentro da malha.
//!
//! 1. A malha (fechada, com os olhos tampando as órbitas) é rasterizada numa grade fina
//!    (célula ≤ metade do espaçamento da carne): as células tocadas viram "superfície".
//! 2. Preenchimento a partir da borda da grade (vizinhança de 6): o que não é alcançado nem é
//!    superfície fica "dentro".
//! 3. Uma retícula cúbica de passo `espaçamento` (com uma camada apoiada na sola) é testada:
//!    pontos dentro, com o centro a pelo menos meio espaçamento da pele (a partícula inteira
//!    fica sob a pele) e fora do osso viram carne. A profundidade é a distância ao vértice
//!    mais próximo da malha; o osso dono é, entre os ossos com peso nos vértices mais
//!    próximos, o de eixo mais próximo.
//!
//! Tudo em ordem fixa de varredura (determinístico).

use super::SkinWeights;
use glam::Vec3;
use std::collections::VecDeque;

/// Amostra da carne.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FleshSample {
    /// Posição (espaço da malha), m.
    pub pos: Vec3,
    /// Distância do centro até a pele, m.
    pub depth: f32,
    /// Osso dono (índice em `BodyDef::bones`).
    pub bone: usize,
    /// Camada a partir da pele (0 = a de fora).
    pub shell: usize,
}

struct Vizinhos {
    lo: Vec3,
    h: f32,
    n: [i32; 3],
    baldes: Vec<Vec<u32>>,
}

impl Vizinhos {
    fn new(pos: &[Vec3], lo: Vec3, hi: Vec3, h: f32) -> Self {
        let tam = hi - lo;
        let n = [
            (tam.x / h).ceil() as i32 + 1,
            (tam.y / h).ceil() as i32 + 1,
            (tam.z / h).ceil() as i32 + 1,
        ];
        let mut baldes = vec![Vec::new(); (n[0] * n[1] * n[2]) as usize];
        let mut v = Self {
            lo,
            h,
            n,
            baldes: Vec::new(),
        };
        for (i, p) in pos.iter().enumerate() {
            let c = v.celula(*p);
            baldes[v.indice(c)].push(i as u32);
        }
        v.baldes = baldes;
        v
    }

    fn celula(&self, p: Vec3) -> [i32; 3] {
        let q = (p - self.lo) / self.h;
        [
            (q.x.floor() as i32).clamp(0, self.n[0] - 1),
            (q.y.floor() as i32).clamp(0, self.n[1] - 1),
            (q.z.floor() as i32).clamp(0, self.n[2] - 1),
        ]
    }

    fn indice(&self, c: [i32; 3]) -> usize {
        ((c[2] * self.n[1] + c[1]) * self.n[0] + c[0]) as usize
    }

    /// Os `k` vértices mais próximos (distância, índice), em ordem.
    fn mais_proximos(&self, pos: &[Vec3], p: Vec3, k: usize, out: &mut Vec<(f32, u32)>) {
        out.clear();
        let c = self.celula(p);
        let max_anel = self.n[0].max(self.n[1]).max(self.n[2]);
        for anel in 0..=max_anel {
            for z in (c[2] - anel).max(0)..=(c[2] + anel).min(self.n[2] - 1) {
                for y in (c[1] - anel).max(0)..=(c[1] + anel).min(self.n[1] - 1) {
                    for x in (c[0] - anel).max(0)..=(c[0] + anel).min(self.n[0] - 1) {
                        let borda = (x - c[0]).abs() == anel
                            || (y - c[1]).abs() == anel
                            || (z - c[2]).abs() == anel;
                        if !borda {
                            continue;
                        }
                        for &i in &self.baldes[self.indice([x, y, z])] {
                            out.push(((pos[i as usize] - p).length(), i));
                        }
                    }
                }
            }
            if out.len() >= k {
                out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                // tudo fora do anel atual está a pelo menos `anel · h`
                if out[k - 1].0 <= anel as f32 * self.h {
                    break;
                }
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        out.truncate(k);
    }
}

/// Amostras da carne dentro da malha.
///
/// - `pos`, `tris`, `weights`: malha (posições no espaço em que a carne vai nascer);
/// - `bones`: segmentos (início, fim) de cada osso no mesmo espaço;
/// - `spacing`: espaçamento da retícula da carne (= diâmetro das partículas);
/// - `bone_radius`: raio de cada osso (a carne não entra no osso).
pub fn flesh_samples(
    pos: &[Vec3],
    tris: &[[u32; 3]],
    weights: &[SkinWeights],
    bones: &[(Vec3, Vec3)],
    bone_radius: &[f32],
    spacing: f32,
) -> Vec<FleshSample> {
    let mut out = Vec::new();
    if pos.is_empty() || tris.is_empty() || spacing <= 0.0 || weights.len() != pos.len() {
        return out;
    }
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for p in pos {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    if !lo.is_finite() || !hi.is_finite() {
        return out;
    }
    let mut c = (spacing * 0.5).min(0.012).max(spacing * 0.2);
    let margem = Vec3::splat(c * 2.0);
    let (glo, ghi) = (lo - margem, hi + margem);
    let tam = ghi - glo;
    let dims = |c: f32| -> [usize; 3] {
        [
            (tam.x / c).ceil() as usize + 1,
            (tam.y / c).ceil() as usize + 1,
            (tam.z / c).ceil() as usize + 1,
        ]
    };
    let mut n = dims(c);
    while n[0] * n[1] * n[2] > 6_000_000 {
        c *= 1.2;
        n = dims(c);
    }
    let [nx, ny, nz] = n;
    let id = |x: usize, y: usize, z: usize| (z * ny + y) * nx + x;
    // 0 = desconhecida, 1 = superfície, 2 = fora
    let mut g = vec![0u8; nx * ny * nz];
    let cel = |p: Vec3| -> (usize, usize, usize) {
        let q = (p - glo) / c;
        (
            (q.x.floor().max(0.0) as usize).min(nx - 1),
            (q.y.floor().max(0.0) as usize).min(ny - 1),
            (q.z.floor().max(0.0) as usize).min(nz - 1),
        )
    };
    for t in tris {
        let (a, b, d) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
        let maior = (b - a).length().max((d - a).length()).max((d - b).length());
        let k = ((maior / (c * 0.45)).ceil() as usize).clamp(1, 512);
        for i in 0..=k {
            for j in 0..=(k - i) {
                let u = i as f32 / k as f32;
                let v = j as f32 / k as f32;
                let p = a + (b - a) * u + (d - a) * v;
                let (x, y, z) = cel(p);
                g[id(x, y, z)] = 1;
            }
        }
    }
    // preenche o lado de fora a partir da borda
    let mut fila: VecDeque<(usize, usize, usize)> = VecDeque::new();
    let marca = |g: &mut [u8], fila: &mut VecDeque<_>, x, y, z| {
        let i = id(x, y, z);
        if g[i] == 0 {
            g[i] = 2;
            fila.push_back((x, y, z));
        }
    };
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                if x == 0 || y == 0 || z == 0 || x == nx - 1 || y == ny - 1 || z == nz - 1 {
                    marca(&mut g, &mut fila, x, y, z);
                }
            }
        }
    }
    while let Some((x, y, z)) = fila.pop_front() {
        if x > 0 {
            marca(&mut g, &mut fila, x - 1, y, z);
        }
        if x + 1 < nx {
            marca(&mut g, &mut fila, x + 1, y, z);
        }
        if y > 0 {
            marca(&mut g, &mut fila, x, y - 1, z);
        }
        if y + 1 < ny {
            marca(&mut g, &mut fila, x, y + 1, z);
        }
        if z > 0 {
            marca(&mut g, &mut fila, x, y, z - 1);
        }
        if z + 1 < nz {
            marca(&mut g, &mut fila, x, y, z + 1);
        }
    }

    // retícula da carne: uma camada com o centro a meio espaçamento acima da sola
    let r = spacing * 0.5;
    let base = Vec3::new(
        (lo.x / spacing).floor() * spacing,
        lo.y + r,
        (lo.z / spacing).floor() * spacing,
    );
    let viz = Vizinhos::new(pos, lo, hi, spacing.max(c * 2.0));
    let mut prox: Vec<(f32, u32)> = Vec::new();
    let mut cand: Vec<u16> = Vec::new();
    let kx = ((hi.x - base.x) / spacing).ceil() as i32 + 1;
    let ky = ((hi.y - base.y) / spacing).ceil() as i32 + 1;
    let kz = ((hi.z - base.z) / spacing).ceil() as i32 + 1;
    for iz in 0..kz {
        for iy in 0..ky {
            for ix in 0..kx {
                let p = base + Vec3::new(ix as f32, iy as f32, iz as f32) * spacing;
                let (x, y, z) = cel(p);
                if g[id(x, y, z)] == 2 {
                    continue;
                }
                // dentro do osso: não
                let no_osso = bones.iter().zip(bone_radius).any(|(&(a, b), &rb)| {
                    crate::geom::point_segment_distance(p, a, b) < rb + r * 0.5
                });
                if no_osso {
                    continue;
                }
                viz.mais_proximos(pos, p, 4, &mut prox);
                let Some(&(prof, _)) = prox.first() else {
                    continue;
                };
                if prof < r * 0.9 {
                    continue;
                }
                cand.clear();
                for &(_, vi) in &prox {
                    let w = &weights[vi as usize];
                    for k in 0..4 {
                        if w.weights[k] > 0.15 && !cand.contains(&w.bones[k]) {
                            cand.push(w.bones[k]);
                        }
                    }
                }
                let mut melhor = (f32::INFINITY, weights[prox[0].1 as usize].dominant());
                for &b in &cand {
                    if let Some(&(a, bb)) = bones.get(b as usize) {
                        let d = crate::geom::point_segment_distance(p, a, bb);
                        if d < melhor.0 {
                            melhor = (d, b as usize);
                        }
                    }
                }
                out.push(FleshSample {
                    pos: p,
                    depth: prof,
                    bone: melhor.1,
                    shell: ((prof - r) / spacing).floor().max(0.0) as usize,
                });
            }
        }
    }
    out
}
