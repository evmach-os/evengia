//! Malha de triângulos e voxelização em partículas.
//!
//! Teste dentro/fora robusto: para cada eixo (X, Y, Z) lança-se um raio por linha da grade e
//! conta-se a paridade das interseções antes de cada centro de célula; a célula fica dentro se
//! ao menos `votos_minimos` dos 3 eixos concordarem (2 por padrão). Os raios são levemente
//! deslocados (fração fixa do espaçamento) para não passar exatamente por arestas e vértices,
//! e os centros das células ficam em `(i + ½)·espaçamento`, fora dos planos "redondos" onde
//! malhas de autor costumam ter faces. Isso tolera pequenos furos e faces duplicadas.
//!
//! A profundidade de cada partícula é a distância exata até o triângulo mais próximo (BVH), e o
//! material vem desse triângulo, de camadas por profundidade ou de camadas por material.

use crate::error::ImportError;
use generators::{BondOptions, DepthLayers, LatticeBuilder, LatticeCell, ParticleAsset};
use glam::Vec3;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Phase};
use std::collections::BTreeMap;

/// Malha de triângulos (espaço do mundo da cena) com material por triângulo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TriMesh {
    /// Vértices.
    pub positions: Vec<Vec3>,
    /// Triângulos (índices em `positions`).
    pub triangles: Vec<[u32; 3]>,
    /// Material de cada triângulo (índice em `materials`).
    pub tri_material: Vec<u16>,
    /// Nomes de material (sem `mb:`).
    pub materials: Vec<String>,
}

impl TriMesh {
    /// Malha vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Índice do material (acrescenta se faltar; tira `mb:`; vazio → `desconhecido`).
    pub fn material_index(&mut self, name: &str) -> u16 {
        let name = normalize_material_name(Some(name));
        if let Some(i) = self.materials.iter().position(|m| *m == name) {
            return i as u16;
        }
        self.materials.push(name);
        (self.materials.len() - 1) as u16
    }

    /// Acrescenta um triângulo solto (3 vértices novos).
    pub fn push_triangle(&mut self, a: Vec3, b: Vec3, c: Vec3, material: &str) {
        let m = self.material_index(material);
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(&[a, b, c]);
        self.triangles.push([base, base + 1, base + 2]);
        self.tri_material.push(m);
    }

    /// Acrescenta outra malha (unifica os materiais pelo nome).
    pub fn append(&mut self, other: &TriMesh) {
        let base = self.positions.len() as u32;
        let remap: Vec<u16> = other
            .materials
            .iter()
            .map(|m| self.material_index(m))
            .collect();
        self.positions.extend_from_slice(&other.positions);
        for (t, m) in other.triangles.iter().zip(&other.tri_material) {
            self.triangles.push([t[0] + base, t[1] + base, t[2] + base]);
            self.tri_material
                .push(remap.get(*m as usize).copied().unwrap_or(0));
        }
    }

    /// Vértices do triângulo `i`.
    pub fn triangle(&self, i: usize) -> [Vec3; 3] {
        let t = self.triangles[i];
        [
            self.positions[t[0] as usize],
            self.positions[t[1] as usize],
            self.positions[t[2] as usize],
        ]
    }

    /// Quantidade de triângulos.
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Nome do material do triângulo `i`.
    pub fn triangle_material(&self, i: usize) -> &str {
        self.tri_material
            .get(i)
            .and_then(|&m| self.materials.get(m as usize))
            .map(String::as_str)
            .unwrap_or(materials::UNKNOWN_MATERIAL)
    }

    /// Caixa dos vértices usados.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for t in &self.triangles {
            for &i in t {
                b.grow(self.positions[i as usize]);
            }
        }
        b
    }

    /// Área total, m².
    pub fn surface_area(&self) -> f32 {
        (0..self.triangles.len())
            .map(|i| {
                let [a, b, c] = self.triangle(i);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    /// Volume com sinal pelo teorema da divergência (positivo com normais para fora), m³.
    pub fn signed_volume(&self) -> f32 {
        (0..self.triangles.len())
            .map(|i| {
                let [a, b, c] = self.triangle(i);
                a.dot(b.cross(c)) / 6.0
            })
            .sum()
    }

    /// Arestas de borda (usadas por um só triângulo) depois de soldar vértices de mesma
    /// posição. Zero = malha fechada.
    pub fn boundary_edge_count(&self) -> usize {
        let mut weld: BTreeMap<[u32; 3], u32> = BTreeMap::new();
        let ids: Vec<u32> = self
            .positions
            .iter()
            .map(|p| {
                let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
                let n = weld.len() as u32;
                *weld.entry(key).or_insert(n)
            })
            .collect();
        let mut edges: BTreeMap<(u32, u32), u32> = BTreeMap::new();
        for t in &self.triangles {
            for e in 0..3 {
                let a = ids[t[e] as usize];
                let b = ids[t[(e + 1) % 3] as usize];
                if a == b {
                    continue;
                }
                *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
            }
        }
        edges.values().filter(|&&c| c == 1).count()
    }
}

/// Normaliza um nome de material vindo do Blender/MPFB: tira `mb:`; ausente ou vazio →
/// `desconhecido`; sem prefixo → nome literal.
pub fn normalize_material_name(name: Option<&str>) -> String {
    match name.map(str::trim) {
        None | Some("") => materials::UNKNOWN_MATERIAL.to_string(),
        Some(n) => {
            let s = materials::strip_mb_prefix(n).trim();
            if s.is_empty() {
                materials::UNKNOWN_MATERIAL.to_string()
            } else {
                s.to_string()
            }
        }
    }
}

/// Ponto mais próximo de `p` no triângulo `abc` (Ericson, Real-Time Collision Detection).
pub fn closest_point_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return a + ab * v;
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return a + ac * w;
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return b + (c - b) * w;
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    a + ab * v + ac * w
}

#[derive(Clone, Copy, Debug)]
struct BvhNode {
    min: Vec3,
    max: Vec3,
    /// Folha: primeiro triângulo em `order`; interno: índice do filho esquerdo.
    first: u32,
    /// Folha: quantidade (> 0); interno: 0.
    count: u32,
}

/// Consulta de distância a uma malha (BVH de caixas alinhadas).
#[derive(Clone, Debug)]
pub struct MeshDistance<'a> {
    mesh: &'a TriMesh,
    nodes: Vec<BvhNode>,
    order: Vec<u32>,
}

fn box_dist2(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    let d = (min - p).max(p - max).max(Vec3::ZERO);
    d.length_squared()
}

impl<'a> MeshDistance<'a> {
    /// Constrói a BVH (divisão pela mediana do maior eixo dos centroides, folhas de até 4).
    pub fn new(mesh: &'a TriMesh) -> Self {
        let mut order: Vec<u32> = (0..mesh.triangles.len() as u32).collect();
        let centroids: Vec<Vec3> = (0..mesh.triangles.len())
            .map(|i| {
                let [a, b, c] = mesh.triangle(i);
                (a + b + c) / 3.0
            })
            .collect();
        let mut nodes = Vec::new();
        if !order.is_empty() {
            nodes.push(BvhNode {
                min: Vec3::ZERO,
                max: Vec3::ZERO,
                first: 0,
                count: 0,
            });
            let n = order.len();
            build(mesh, &centroids, &mut order, 0, n, 0, &mut nodes);
        }
        Self { mesh, nodes, order }
    }

    /// Triângulo mais próximo de `p`: `(distância, triângulo, ponto)`. `None` se a malha
    /// estiver vazia.
    pub fn closest(&self, p: Vec3) -> Option<(f32, u32, Vec3)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best = (f32::INFINITY, u32::MAX, Vec3::ZERO);
        let mut stack = vec![0u32];
        while let Some(ni) = stack.pop() {
            let n = self.nodes[ni as usize];
            if box_dist2(p, n.min, n.max) >= best.0 {
                continue;
            }
            if n.count > 0 {
                for k in n.first..n.first + n.count {
                    let t = self.order[k as usize];
                    let [a, b, c] = self.mesh.triangle(t as usize);
                    let q = closest_point_triangle(p, a, b, c);
                    let d2 = (q - p).length_squared();
                    if d2 < best.0 || (d2 == best.0 && t < best.1) {
                        best = (d2, t, q);
                    }
                }
            } else {
                let l = n.first;
                let r = n.first + 1;
                let ln = self.nodes[l as usize];
                let rn = self.nodes[r as usize];
                let dl = box_dist2(p, ln.min, ln.max);
                let dr = box_dist2(p, rn.min, rn.max);
                // empilha o mais distante primeiro
                if dl <= dr {
                    stack.push(r);
                    stack.push(l);
                } else {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
        (best.1 != u32::MAX).then(|| (best.0.sqrt(), best.1, best.2))
    }
}

fn build(
    mesh: &TriMesh,
    centroids: &[Vec3],
    order: &mut [u32],
    start: usize,
    end: usize,
    node: usize,
    nodes: &mut Vec<BvhNode>,
) {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut cmin = min;
    let mut cmax = max;
    for &t in &order[start..end] {
        for v in mesh.triangle(t as usize) {
            min = min.min(v);
            max = max.max(v);
        }
        let c = centroids[t as usize];
        cmin = cmin.min(c);
        cmax = cmax.max(c);
    }
    let count = end - start;
    if count <= 4 {
        nodes[node] = BvhNode {
            min,
            max,
            first: start as u32,
            count: count as u32,
        };
        return;
    }
    let ext = cmax - cmin;
    let axis = if ext.x >= ext.y && ext.x >= ext.z {
        0
    } else if ext.y >= ext.z {
        1
    } else {
        2
    };
    order[start..end].sort_by(|&a, &b| {
        centroids[a as usize][axis]
            .total_cmp(&centroids[b as usize][axis])
            .then(a.cmp(&b))
    });
    let mid = start + count / 2;
    let left = nodes.len();
    let placeholder = BvhNode {
        min: Vec3::ZERO,
        max: Vec3::ZERO,
        first: 0,
        count: 0,
    };
    nodes.push(placeholder);
    nodes.push(placeholder);
    nodes[node] = BvhNode {
        min,
        max,
        first: left as u32,
        count: 0,
    };
    build(mesh, centroids, order, start, mid, left, nodes);
    build(mesh, centroids, order, mid, end, left + 1, nodes);
}

/// De onde vem o material das partículas na voxelização.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum MaterialSource {
    /// Material do triângulo mais próximo.
    #[default]
    Malha,
    /// Camadas por profundidade para o volume inteiro.
    Camadas(DepthLayers),
    /// Camadas por profundidade escolhidas pelo material do triângulo mais próximo (materiais
    /// sem entrada usam o próprio nome).
    CamadasPorMaterial(BTreeMap<String, DepthLayers>),
}

/// Opções da voxelização.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoxelOptions {
    /// Espaçamento das partículas, m.
    pub espacamento: f32,
    /// Origem do material.
    pub material: MaterialSource,
    /// Ligações entre vizinhas.
    pub ligacao: BondOptions,
    /// Modo 2D: só a fatia `z = plano_z`.
    pub plano_z: Option<f32>,
    /// Limite de células da grade.
    pub max_celulas: u64,
    /// Votos (de 3 eixos) para considerar uma célula dentro.
    pub votos_minimos: u8,
}

impl Default for VoxelOptions {
    fn default() -> Self {
        Self {
            espacamento: 0.1,
            material: MaterialSource::Malha,
            ligacao: BondOptions::default(),
            plano_z: None,
            max_celulas: 20_000_000,
            votos_minimos: 2,
        }
    }
}

/// Deslocamento fixo dos raios (fração do espaçamento) por eixo perpendicular.
const RAY_JITTER: [f32; 3] = [0.001_237, 0.002_113, 0.000_731];

/// Classifica as células da grade como dentro/fora por paridade de raios em 3 eixos.
/// `dims` = células por eixo; `origin` = centro da célula 0; devolve os votos por célula
/// (índice `x + nx * (y + ny * z)`).
fn parity_votes(mesh: &TriMesh, origin: Vec3, s: f32, dims: [usize; 3]) -> Vec<u8> {
    let total = dims[0] * dims[1] * dims[2];
    let mut votes = vec![0u8; total];
    for axis in 0..3 {
        let (ua, va) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let (nu, nv, na) = (dims[ua], dims[va], dims[axis]);
        // caixas dos triângulos por linha (u, v)
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); nu * nv];
        for t in 0..mesh.triangles.len() {
            let [a, b, c] = mesh.triangle(t);
            let lo = a.min(b).min(c);
            let hi = a.max(b).max(c);
            let u0 = ((lo[ua] - origin[ua]) / s).floor().max(0.0) as usize;
            let u1 = (((hi[ua] - origin[ua]) / s).ceil().max(0.0) as usize).min(nu - 1);
            let v0 = ((lo[va] - origin[va]) / s).floor().max(0.0) as usize;
            let v1 = (((hi[va] - origin[va]) / s).ceil().max(0.0) as usize).min(nv - 1);
            if u0 > u1 || v0 > v1 {
                continue;
            }
            for iv in v0..=v1 {
                for iu in u0..=u1 {
                    bins[iv * nu + iu].push(t as u32);
                }
            }
        }
        let rows: Vec<Vec<bool>> = (0..nu * nv)
            .into_par_iter()
            .map(|row| {
                let iu = row % nu;
                let iv = row / nu;
                let pu = origin[ua] + iu as f32 * s + RAY_JITTER[ua] * s;
                let pv = origin[va] + iv as f32 * s + RAY_JITTER[va] * s;
                let mut hits: Vec<f32> = Vec::new();
                for &t in &bins[row] {
                    let [a, b, c] = mesh.triangle(t as usize);
                    let (au, av) = (a[ua], a[va]);
                    let (bu, bv) = (b[ua], b[va]);
                    let (cu, cv) = (c[ua], c[va]);
                    let area = (bu - au) * (cv - av) - (bv - av) * (cu - au);
                    if area.abs() < 1e-20 {
                        continue;
                    }
                    let w0 = (cu - bu) * (pv - bv) - (cv - bv) * (pu - bu);
                    let w1 = (au - cu) * (pv - cv) - (av - cv) * (pu - cu);
                    let w2 = (bu - au) * (pv - av) - (bv - av) * (pu - au);
                    let inside = (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0)
                        || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0);
                    if inside {
                        let t_hit = (a[axis] * w0 + b[axis] * w1 + c[axis] * w2) / area;
                        hits.push(t_hit);
                    }
                }
                hits.sort_by(|x, y| x.total_cmp(y));
                let mut out = vec![false; na];
                let mut k = 0usize;
                for (ia, o) in out.iter_mut().enumerate() {
                    let ca = origin[axis] + ia as f32 * s;
                    while k < hits.len() && hits[k] < ca {
                        k += 1;
                    }
                    *o = k % 2 == 1;
                }
                out
            })
            .collect();
        for (row, inside) in rows.iter().enumerate() {
            let iu = row % nu;
            let iv = row / nu;
            for (ia, &ins) in inside.iter().enumerate() {
                if !ins {
                    continue;
                }
                let mut c = [0usize; 3];
                c[axis] = ia;
                c[ua] = iu;
                c[va] = iv;
                votes[c[0] + dims[0] * (c[1] + dims[1] * c[2])] += 1;
            }
        }
    }
    votes
}

/// Voxeliza uma malha fechada em asset de partículas.
///
/// A grade tem centros em `(i + ½)·espaçamento` (no 2D, a fatia `z = plano_z`). Cada célula
/// dentro vira uma partícula de raio `espaçamento / 2` com profundidade = distância ao
/// triângulo mais próximo e material conforme [`VoxelOptions::material`].
pub fn voxelize(
    mesh: &TriMesh,
    name: &str,
    opts: &VoxelOptions,
) -> Result<ParticleAsset, ImportError> {
    let s = opts.espacamento;
    if !(s.is_finite() && s > 0.0) {
        return Err(ImportError::Voxel(format!(
            "espaçamento {s} deve ser positivo"
        )));
    }
    if mesh.triangles.is_empty() {
        return Err(ImportError::Voxel(format!("malha `{name}` sem triângulos")));
    }
    let bounds = mesh.bounds();
    if !(bounds.min.is_finite() && bounds.max.is_finite()) {
        return Err(ImportError::Voxel(format!(
            "malha `{name}` com vértices inválidos"
        )));
    }
    let origin_lattice = match opts.plano_z {
        Some(z) => Vec3::new(s * 0.5, s * 0.5, z),
        None => Vec3::splat(s * 0.5),
    };
    let mut builder = LatticeBuilder::new(name, origin_lattice, s);
    // faixa de índices com centro dentro da caixa
    let lo = ((bounds.min - origin_lattice) / s).ceil();
    let hi = ((bounds.max - origin_lattice) / s).floor();
    let (k_lo, k_hi) = match opts.plano_z {
        Some(z) => {
            if z < bounds.min.z || z > bounds.max.z {
                return Ok(builder.finish_with_bonds(&opts.ligacao));
            }
            (0.0, 0.0)
        }
        None => (lo.z, hi.z),
    };
    if hi.x < lo.x || hi.y < lo.y || k_hi < k_lo {
        return Ok(builder.finish_with_bonds(&opts.ligacao));
    }
    let first = [lo.x as i32, lo.y as i32, k_lo as i32];
    let dims = [
        (hi.x - lo.x) as usize + 1,
        (hi.y - lo.y) as usize + 1,
        (k_hi - k_lo) as usize + 1,
    ];
    let cells = dims[0] as u64 * dims[1] as u64 * dims[2] as u64;
    if cells > opts.max_celulas {
        return Err(ImportError::Gen(generators::GenError::TooLarge {
            cells,
            limit: opts.max_celulas,
        }));
    }
    let grid_origin = builder.center(first);
    let votes = parity_votes(mesh, grid_origin, s, dims);
    let need = opts.votos_minimos.clamp(1, 3);
    let inside: Vec<[i32; 3]> = votes
        .iter()
        .enumerate()
        .filter(|(_, v)| **v >= need)
        .map(|(idx, _)| {
            let x = idx % dims[0];
            let y = (idx / dims[0]) % dims[1];
            let z = idx / (dims[0] * dims[1]);
            [
                first[0] + x as i32,
                first[1] + y as i32,
                first[2] + z as i32,
            ]
        })
        .collect();
    let query = MeshDistance::new(mesh);
    let nearest: Vec<(f32, u32)> = inside
        .par_iter()
        .map(|c| {
            let p = builder.center(*c);
            query.closest(p).map(|(d, t, _)| (d, t)).unwrap_or((0.0, 0))
        })
        .collect();
    let radius = s * 0.5;
    for (c, (depth, tri)) in inside.iter().zip(nearest) {
        let mesh_mat = mesh.triangle_material(tri as usize);
        let name = match &opts.material {
            MaterialSource::Malha => mesh_mat.to_string(),
            MaterialSource::Camadas(layers) => layers.material_at(depth).to_string(),
            MaterialSource::CamadasPorMaterial(map) => match map.get(mesh_mat) {
                Some(layers) => layers.material_at(depth).to_string(),
                None => mesh_mat.to_string(),
            },
        };
        let m = builder.material(&name);
        builder.set(
            *c,
            LatticeCell {
                depth,
                material: m,
                phase: Phase::Solid,
                radius,
                tag: 0,
            },
        );
    }
    Ok(builder.finish_with_bonds(&opts.ligacao))
}
