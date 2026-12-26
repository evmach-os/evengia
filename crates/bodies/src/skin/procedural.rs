//! Pele procedural de qualquer esqueleto: campo de distância com união suave das cápsulas dos
//! ossos (raio = osso + carne), marching cubes e suavização de Taubin; pesos de skin pela
//! distância de cada vértice à superfície de cada osso (decaimento exponencial, os quatro
//! maiores). Usada no quadrúpede, na criatura, no verme, nos esqueletos do OpenSim e no
//! humanoide quando a malha base do MakeHuman não está disponível.

use super::mc::{Grade, marching_cubes, taubin};
use super::{SkinFinish, SkinMesh, SkinOptions, SkinSource, SkinWeights, skin_tone_for};
use crate::def::{BodyDef, Species};
use crate::geom::perpendicular;
use glam::Vec3;

#[derive(Clone, Copy, Debug)]
struct Capsula {
    a: Vec3,
    b: Vec3,
    r: f32,
    /// Achatamento lateral (pés): raio no eixo `lat` multiplicado.
    largura: f32,
    lat: Vec3,
}

impl Capsula {
    fn distancia(&self, p: Vec3) -> f32 {
        let ab = self.b - self.a;
        let t = ((p - self.a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
        let mut d = p - (self.a + ab * t);
        if self.largura != 1.0 {
            let l = d.dot(self.lat);
            d += self.lat * (l / self.largura - l);
        }
        d.length() - self.r
    }
}

/// União suave polinomial.
fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn capsulas(def: &BodyDef) -> Vec<Capsula> {
    let nb = def.bones.len();
    let mut filhos = vec![0usize; nb];
    for b in &def.bones {
        if let Some(p) = b.parent.filter(|&p| p < nb) {
            filhos[p] += 1;
        }
    }
    for j in &def.joints {
        if j.parent < nb {
            filhos[j.parent] += 1;
        }
    }
    let chao = def
        .bones
        .iter()
        .map(|b| b.head.y.min(b.tail.y))
        .fold(f32::INFINITY, f32::min);
    let altura = def
        .bones
        .iter()
        .map(|b| b.head.y.max(b.tail.y))
        .fold(f32::NEG_INFINITY, f32::max)
        - chao;
    def.bones
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let grossura = def.flesh.as_ref().map_or(0.0, |f| f.thickness_of(&b.name));
            let r = (b.radius + grossura).max(b.radius * 1.4).max(0.004);
            let u = (b.tail - b.head).normalize_or(Vec3::Y);
            // pés: ossos sem filhos, perto do chão e deitados → achatados e mais largos
            let apoio = filhos[i] == 0
                && b.head.y.min(b.tail.y) <= chao + 0.08 * altura.max(0.01)
                && u.y.abs() < 0.5;
            let lat = (Vec3::X - u * u.dot(Vec3::X)).normalize_or(perpendicular(u));
            Capsula {
                a: b.head,
                b: b.tail,
                r,
                largura: if apoio { 1.35 } else { 1.0 },
                lat,
            }
        })
        .collect()
}

/// Pele procedural da definição.
pub fn procedural_skin(def: &BodyDef, opts: &SkinOptions) -> SkinMesh {
    let caps = capsulas(def);
    let mut out = SkinMesh {
        source: SkinSource::Procedural,
        ..SkinMesh::default()
    };
    if caps.is_empty() {
        return out;
    }
    let r_min = caps
        .iter()
        .map(|c| c.r)
        .fold(f32::INFINITY, f32::min)
        .max(0.003);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for c in &caps {
        let m = Vec3::splat(c.r * c.largura * 1.6 + 0.01);
        lo = lo.min(c.a.min(c.b) - m);
        hi = hi.max(c.a.max(c.b) + m);
    }
    let tam = hi - lo;
    let detalhe = opts.procedural_detail.clamp(2.0, 6.0);
    let mut cel = (r_min / detalhe).max(tam.max_element() / 400.0);
    let dims = |c: f32| -> [usize; 3] {
        [
            (tam.x / c).ceil() as usize + 1,
            (tam.y / c).ceil() as usize + 1,
            (tam.z / c).ceil() as usize + 1,
        ]
    };
    let mut n = dims(cel);
    while n[0] * n[1] * n[2] > 900_000 {
        cel *= 1.15;
        n = dims(cel);
    }
    let mut g = Grade {
        origem: lo,
        celula: cel,
        n,
        valores: vec![f32::INFINITY; n[0] * n[1] * n[2]],
    };
    // cada cápsula só mexe na sua caixa (com a margem da união suave)
    for c in &caps {
        let k = 0.55 * c.r;
        let m = Vec3::splat(c.r * c.largura + k + cel);
        let a = ((c.a.min(c.b) - m - lo) / cel).floor().max(Vec3::ZERO);
        let b = ((c.a.max(c.b) + m - lo) / cel).ceil();
        let (x0, y0, z0) = (a.x as usize, a.y as usize, a.z as usize);
        let x1 = (b.x as usize).min(n[0] - 1);
        let y1 = (b.y as usize).min(n[1] - 1);
        let z1 = (b.z as usize).min(n[2] - 1);
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = g.idx(x, y, z);
                    let d = c.distancia(g.ponto(x, y, z));
                    let atual = g.valores[i];
                    g.valores[i] = if atual.is_finite() {
                        smin(atual, d, k)
                    } else {
                        d
                    };
                }
            }
        }
    }
    for v in g.valores.iter_mut() {
        if !v.is_finite() {
            *v = cel * 4.0;
        }
    }
    let (mut pos, tris) = marching_cubes(&g);
    taubin(&mut pos, &tris, 4);

    // pesos pela distância à superfície de cada osso
    let mut pares: Vec<(u16, f32)> = Vec::with_capacity(caps.len());
    for p in &pos {
        let ds: Vec<f32> = caps.iter().map(|c| c.distancia(*p)).collect();
        let dmin = ds.iter().copied().fold(f32::INFINITY, f32::min);
        let mut perto = 0;
        for (i, d) in ds.iter().enumerate() {
            if *d <= dmin {
                perto = i;
            }
        }
        let sigma = (caps[perto].r * 0.3).max(0.004);
        pares.clear();
        for (i, d) in ds.iter().enumerate() {
            let x = ((dmin - d) / sigma).exp();
            if x > 1e-3 {
                pares.push((i as u16, x));
            }
        }
        out.weights.push(SkinWeights::from_pairs(&mut pares));
    }
    let (fin, cor) = match def.params.species {
        Species::Humanoid => (
            SkinFinish::Pele,
            opts.skin_tone.unwrap_or_else(|| skin_tone_for(def)),
        ),
        Species::Quadruped => (SkinFinish::Pelagem, [0.22, 0.13, 0.06]),
        Species::Critter => (SkinFinish::Pele, [0.16, 0.2, 0.09]),
        Species::Worm => (SkinFinish::Pele, [0.45, 0.2, 0.18]),
    };
    out.finishes = vec![fin; pos.len()];
    out.colors = vec![cor; pos.len()];
    out.positions = pos;
    out.triangles = tris;
    out.recompute_normals();
    out
}
