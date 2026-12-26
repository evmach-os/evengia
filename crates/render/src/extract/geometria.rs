//! Primitivas das malhas visuais (no referencial da peça): caixa com cantos gastos, telha
//! curva, pedra lascada, cilindro, cone truncado e tufo de folhas.

use crate::scene::Finish;
use glam::{Quat, Vec3};

/// Geometria no referencial do objeto.
#[derive(Clone, Debug, Default)]
pub(crate) struct Geo {
    pub p: Vec<Vec3>,
    pub n: Vec<Vec3>,
    /// Coordenada do padrão procedural.
    pub l: Vec<Vec3>,
    pub f: Vec<Finish>,
    pub t: Vec<u32>,
}

impl Geo {
    fn face(&mut self, verts: &[Vec3], locais: &[Vec3], tris: &[[u32; 3]], fin: Finish) {
        let base = self.p.len() as u32;
        self.p.extend_from_slice(verts);
        self.l.extend_from_slice(locais);
        self.f.extend(std::iter::repeat_n(fin, verts.len()));
        self.n.extend(std::iter::repeat_n(Vec3::ZERO, verts.len()));
        for t in tris {
            self.t.extend([t[0] + base, t[1] + base, t[2] + base]);
        }
    }

    /// Normais por área dos triângulos (vértices de faces diferentes não se misturam).
    pub fn normais(&mut self) {
        self.n.fill(Vec3::ZERO);
        for t in self.t.as_chunks::<3>().0 {
            let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
            let n = (self.p[b] - self.p[a]).cross(self.p[c] - self.p[a]);
            self.n[a] += n;
            self.n[b] += n;
            self.n[c] += n;
        }
        for n in &mut self.n {
            *n = n.normalize_or(Vec3::Y);
        }
    }

    /// Acrescenta outra geometria transformada (rotação + translação).
    pub fn juntar(&mut self, g: &Geo, rot: Quat, t: Vec3) {
        let base = self.p.len() as u32;
        self.p.extend(g.p.iter().map(|p| t + rot * *p));
        self.n.extend(g.n.iter().map(|n| rot * *n));
        self.l.extend_from_slice(&g.l);
        self.f.extend_from_slice(&g.f);
        self.t.extend(g.t.iter().map(|i| i + base));
    }
}

/// Hash determinístico em [0, 1).
pub(crate) fn hash01(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Ruído suave de valor em 3D (determinístico pela semente).
fn ruido(p: Vec3, semente: u32) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let h = |x: i32, y: i32, z: i32| -> f32 {
        let k = (x.wrapping_mul(73_856_093)
            ^ y.wrapping_mul(19_349_663)
            ^ z.wrapping_mul(83_492_791)) as u32;
        hash01(k, semente)
    };
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(
            l(h(x, y, z), h(x + 1, y, z), u.x),
            l(h(x, y + 1, z), h(x + 1, y + 1, z), u.x),
            u.y,
        ),
        l(
            l(h(x, y, z + 1), h(x + 1, y, z + 1), u.x),
            l(h(x, y + 1, z + 1), h(x + 1, y + 1, z + 1), u.x),
            u.y,
        ),
        u.z,
    )
}

/// Caixa de meias-dimensões `meia`, com as faces subdivididas e as quinas levemente
/// arredondadas (`gasto`, fração da menor meia-dimensão). `curva` arqueia a peça em Y ao longo
/// de X (telha); `lascada` deforma pela semente (pedra irregular). A coordenada local põe o
/// maior eixo em X (veios da madeira).
/// `bordas`: em vez da posição, a coordenada local guarda a distância (m) do ponto às bordas
/// da face (x, y) e uma semente (z), para o rejunte da alvenaria.
pub(crate) fn caixa(
    meia: Vec3,
    fin: Finish,
    gasto: f32,
    curva: f32,
    lascada: Option<u32>,
    bordas: Option<f32>,
) -> Geo {
    let mut g = Geo::default();
    let h = meia.max(Vec3::splat(1e-4));
    // eixos do padrão: o maior primeiro
    let mut ordem = [0usize, 1, 2];
    ordem.sort_by(|&a, &b| h[b].total_cmp(&h[a]).then(a.cmp(&b)));
    let local = |p: Vec3| Vec3::new(p[ordem[0]], p[ordem[1]], p[ordem[2]]);
    let menor = h.min_element();
    let r_gasto = (gasto * menor).min(menor * 0.9);
    let deformar = |p: Vec3, n: Vec3| -> Vec3 {
        // quinas gastas: aproxima de uma caixa arredondada de raio r_gasto
        let mut q = p;
        if r_gasto > 0.0 {
            let interno = (h - Vec3::splat(r_gasto)).max(Vec3::ZERO);
            let c = p.clamp(-interno, interno);
            let d = p - c;
            if d.length_squared() > 1e-12 {
                q = c + d.normalize() * r_gasto;
            }
        }
        if curva != 0.0 {
            let x = (q.x / h.x).clamp(-1.0, 1.0);
            q.y += curva * (1.0 - x * x);
        }
        if let Some(s) = lascada {
            let amp = menor * 0.22;
            let k = 2.2 / menor.max(1e-3);
            let d = ruido(q * k, s) - 0.5 + 0.5 * (ruido(q * k * 2.3, s ^ 0x55) - 0.5);
            q += n * (d * amp);
            // cantos mais comidos
            let canto = (q / h).abs();
            let c = (canto.x * canto.y + canto.y * canto.z + canto.x * canto.z) / 3.0;
            q *= 1.0 - 0.12 * c * c;
        }
        q
    };
    // (normal, u, v) com u × v = normal: triângulos anti-horários vistos de fora
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (-Vec3::X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (-Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (-Vec3::Z, Vec3::Y, Vec3::X),
    ];
    for (n, u, v) in faces {
        let (hu, hv, hn) = (h.dot(u.abs()), h.dot(v.abs()), h.dot(n.abs()));
        // subdivisões: mais onde a peça curva ou lasca
        let su = if curva != 0.0 && u.x.abs() > 0.5 {
            10
        } else if lascada.is_some() {
            4
        } else {
            2
        };
        let sv = if curva != 0.0 && v.x.abs() > 0.5 {
            10
        } else if lascada.is_some() {
            4
        } else {
            2
        };
        let mut vs = Vec::new();
        let mut ls = Vec::new();
        for j in 0..=sv {
            for i in 0..=su {
                let a = -1.0 + 2.0 * i as f32 / su as f32;
                let b = -1.0 + 2.0 * j as f32 / sv as f32;
                let p = n * hn + u * (a * hu) + v * (b * hv);
                let q = deformar(p, n);
                vs.push(q);
                ls.push(match bordas {
                    Some(sem) => Vec3::new(hu - (a * hu).abs(), hv - (b * hv).abs(), sem),
                    None => local(p),
                });
            }
        }
        let mut ts = Vec::new();
        let w = su + 1;
        for j in 0..sv {
            for i in 0..su {
                let (a, b) = (j * w + i, j * w + i + 1);
                let (c, d) = ((j + 1) * w + i, (j + 1) * w + i + 1);
                ts.push([a, b, d]);
                ts.push([a, d, c]);
            }
        }
        g.face(&vs, &ls, &ts, fin);
    }
    g.normais();
    g
}

/// Cone truncado ao longo de Y de `y0` a `y1` (raios `r0`, `r1`), com tampas opcionais.
pub(crate) fn tronco_cone(
    y0: f32,
    y1: f32,
    r0: f32,
    r1: f32,
    lados: u32,
    lateral: Finish,
    tampa: Option<Finish>,
) -> Geo {
    let mut g = Geo::default();
    let lados = lados.max(3);
    let mut vs = Vec::new();
    let mut ls = Vec::new();
    for (y, r) in [(y0, r0), (y1, r1)] {
        for i in 0..=lados {
            let a = std::f32::consts::TAU * i as f32 / lados as f32;
            let p = Vec3::new(a.cos() * r, y, a.sin() * r);
            vs.push(p);
            // padrão: perímetro em X, comprimento em Y
            ls.push(Vec3::new(a * r.max(0.02), y, a.sin() * 0.02));
        }
    }
    let w = lados + 1;
    let mut ts = Vec::new();
    for i in 0..lados {
        ts.push([i, i + w, i + 1 + w]);
        ts.push([i, i + 1 + w, i + 1]);
    }
    g.face(&vs, &ls, &ts, lateral);
    if let Some(ft) = tampa {
        for (y, r, cima) in [(y0, r0, false), (y1, r1, true)] {
            let mut vs = vec![Vec3::new(0.0, y, 0.0)];
            let mut ls = vec![Vec3::new(0.0, y, 0.0)];
            for i in 0..lados {
                let a = std::f32::consts::TAU * i as f32 / lados as f32;
                let p = Vec3::new(a.cos() * r, y, a.sin() * r);
                vs.push(p);
                // anéis do cerne: distância ao centro em Y/Z do padrão
                ls.push(Vec3::new(0.0, p.x, p.z));
            }
            let mut ts = Vec::new();
            for i in 0..lados {
                let (a, b) = (1 + i, 1 + (i + 1) % lados);
                ts.push(if cima { [0, b, a] } else { [0, a, b] });
            }
            g.face(&vs, &ls, &ts, ft);
        }
    }
    g.normais();
    g
}

/// Tufo de folhas em volta da origem: `n` folhas em losango dobrado na nervura, orientadas
/// pela semente, de comprimento `tam`.
pub(crate) fn tufo(n: u32, tam: f32, espalhar: f32, semente: u32) -> Geo {
    let mut g = Geo::default();
    for k in 0..n {
        let h = |j: u32| hash01(semente.wrapping_add(k * 7919), j);
        let c = Vec3::new(h(1) - 0.5, h(2) - 0.5, h(3) - 0.5) * (2.0 * espalhar);
        let eixo = Vec3::new(h(4) - 0.5, h(5) - 0.2, h(6) - 0.5).normalize_or(Vec3::Y);
        let rot = Quat::from_rotation_arc(Vec3::Z, eixo)
            * Quat::from_rotation_z(h(7) * std::f32::consts::TAU);
        let l = tam * (0.75 + 0.5 * h(8));
        let w = l * 0.32;
        let pts = [
            Vec3::new(0.0, 0.0, -l * 0.5),
            Vec3::new(w, 0.0, -l * 0.1),
            Vec3::new(0.0, l * 0.06, l * 0.05),
            Vec3::new(-w, 0.0, -l * 0.1),
            Vec3::new(0.0, 0.0, l * 0.5),
        ];
        let vs: Vec<Vec3> = pts.iter().map(|p| c + rot * *p).collect();
        let ls: Vec<Vec3> = pts.iter().map(|p| *p + Vec3::splat(k as f32)).collect();
        g.face(
            &vs,
            &ls,
            &[[0, 1, 2], [0, 2, 3], [2, 1, 4], [2, 4, 3]],
            Finish::Folha,
        );
    }
    g.normais();
    g
}
