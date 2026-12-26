//! Marching cubes num campo escalar regular (dentro = valor abaixo do limiar).
//!
//! A tabela de triângulos é gerada a partir da topologia do cubo: em cada face o contorno
//! separa os cantos de dentro dos de fora (nas faces ambíguas os de dentro ficam separados);
//! como a regra só depende dos quatro cantos da face, cubos vizinhos concordam e a malha sai
//! fechada. Saída determinística (ordem de varredura fixa).

use glam::Vec3;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Campo escalar numa grade regular: `valores[(z * ny + y) * nx + x]` no ponto
/// `origem + (x, y, z) · celula`.
pub(crate) struct Grade {
    pub origem: Vec3,
    pub celula: f32,
    pub n: [usize; 3],
    pub valores: Vec<f32>,
}

impl Grade {
    pub fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    pub fn ponto(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.origem + Vec3::new(x as f32, y as f32, z as f32) * self.celula
    }
}

const ARESTAS: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];
const EIXO_ARESTA: [u8; 12] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2];
const FACES: [[usize; 4]; 6] = [
    [0, 4, 6, 2],
    [1, 3, 7, 5],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 2, 3, 1],
    [4, 5, 7, 6],
];

fn aresta(a: usize, b: usize) -> u8 {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    ARESTAS
        .iter()
        .position(|&e| e == (a, b))
        .map(|i| i as u8)
        .unwrap_or(0)
}

fn tabela() -> &'static Vec<Vec<[u8; 3]>> {
    static T: OnceLock<Vec<Vec<[u8; 3]>>> = OnceLock::new();
    T.get_or_init(|| (0..256).map(caso).collect())
}

fn caso(c: usize) -> Vec<[u8; 3]> {
    let dentro = |k: usize| c & (1 << k) != 0;
    let mut segs: Vec<(u8, u8)> = Vec::new();
    for f in FACES {
        let s = [dentro(f[0]), dentro(f[1]), dentro(f[2]), dentro(f[3])];
        if s.iter().all(|&x| x) || s.iter().all(|&x| !x) {
            continue;
        }
        for k in 0..4 {
            let ant = (k + 3) % 4;
            if s[k] && !s[ant] {
                let mut e = k;
                while s[(e + 1) % 4] {
                    e = (e + 1) % 4;
                }
                segs.push((aresta(f[e], f[(e + 1) % 4]), aresta(f[ant], f[k])));
            }
        }
    }
    let mut usado = vec![false; segs.len()];
    let mut tris = Vec::new();
    for ini in 0..segs.len() {
        if usado[ini] {
            continue;
        }
        let mut laco = Vec::new();
        let mut at = ini;
        loop {
            usado[at] = true;
            laco.push(segs[at].0);
            let alvo = segs[at].1;
            match (0..segs.len()).find(|&j| !usado[j] && segs[j].0 == alvo) {
                Some(j) => at = j,
                None => break,
            }
        }
        for i in 1..laco.len().saturating_sub(1) {
            tris.push([laco[0], laco[i + 1], laco[i]]);
        }
    }
    tris
}

/// Superfície `valor = 0` (dentro = negativo), normais para fora.
pub(crate) fn marching_cubes(g: &Grade) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let [nx, ny, nz] = g.n;
    let mut verts: Vec<Vec3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    if nx < 2 || ny < 2 || nz < 2 {
        return (verts, tris);
    }
    let t = tabela();
    let mut cache: HashMap<u64, u32> = HashMap::new();
    for iz in 0..nz - 1 {
        for iy in 0..ny - 1 {
            for ix in 0..nx - 1 {
                let mut c = 0usize;
                let mut vals = [0f32; 8];
                for (k, v) in vals.iter_mut().enumerate() {
                    *v = g.valores[g.idx(ix + (k & 1), iy + ((k >> 1) & 1), iz + ((k >> 2) & 1))];
                    if *v < 0.0 {
                        c |= 1 << k;
                    }
                }
                if c == 0 || c == 255 {
                    continue;
                }
                for tri in &t[c] {
                    let mut ids = [0u32; 3];
                    for (s, &e) in tri.iter().enumerate() {
                        let (ca, cb) = ARESTAS[e as usize];
                        let pa = [ix + (ca & 1), iy + ((ca >> 1) & 1), iz + ((ca >> 2) & 1)];
                        let pb = [ix + (cb & 1), iy + ((cb >> 1) & 1), iz + ((cb >> 2) & 1)];
                        let chave = (g.idx(pa[0], pa[1], pa[2]) as u64) * 3
                            + EIXO_ARESTA[e as usize] as u64;
                        ids[s] = *cache.entry(chave).or_insert_with(|| {
                            let (va, vb) = (vals[ca], vals[cb]);
                            let den = vb - va;
                            let tt = if den.abs() > 1e-12 {
                                (-va / den).clamp(0.0, 1.0)
                            } else {
                                0.5
                            };
                            let a = g.ponto(pa[0], pa[1], pa[2]);
                            let b = g.ponto(pb[0], pb[1], pb[2]);
                            verts.push(a.lerp(b, tt));
                            (verts.len() - 1) as u32
                        });
                    }
                    if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
                        tris.push(ids);
                    }
                }
            }
        }
    }
    (verts, tris)
}

/// Suavização de Taubin (λ/μ) pelos vizinhos de cada vértice: tira o aspecto de grade sem
/// encolher a malha.
pub(crate) fn taubin(pos: &mut [Vec3], tris: &[[u32; 3]], iteracoes: u32) {
    let n = pos.len();
    let mut viz: Vec<Vec<u32>> = vec![Vec::new(); n];
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if !viz[a as usize].contains(&b) {
                viz[a as usize].push(b);
            }
            if !viz[b as usize].contains(&a) {
                viz[b as usize].push(a);
            }
        }
    }
    let mut tmp = pos.to_vec();
    for it in 0..iteracoes * 2 {
        let f = if it % 2 == 0 { 0.5 } else { -0.53 };
        for i in 0..n {
            let v = &viz[i];
            if v.is_empty() {
                tmp[i] = pos[i];
                continue;
            }
            let m: Vec3 = v.iter().map(|&j| pos[j as usize]).sum::<Vec3>() / v.len() as f32;
            tmp[i] = pos[i] + (m - pos[i]) * f;
        }
        pos.copy_from_slice(&tmp);
    }
}
