//! Reconstrução de superfície na CPU: campo de densidade suavizado das partículas numa grade
//! regular e marching cubes (paralelo com rayon, saída determinística).
//!
//! A tabela de triângulos do marching cubes é gerada na primeira chamada a partir da
//! topologia do cubo: em cada face, o contorno separa os cantos "dentro" (densidade acima do
//! limiar) dos "fora"; nas faces ambíguas os cantos de dentro ficam separados. Como a regra
//! depende só dos quatro cantos da face, cubos vizinhos concordam e a malha fica sem frestas.

use crate::scene::{SurfaceMesh, SurfaceStyle, SurfaceVertex};
use glam::Vec3;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

/// Parâmetros da reconstrução.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceParams {
    /// Lado da célula da grade, m.
    pub cell_size: f32,
    /// Raio do núcleo de suavização, m.
    pub kernel_radius: f32,
    /// Limiar da densidade normalizada (1 = volume cheio) que define a superfície.
    pub iso: f32,
    /// Máximo de pontos da grade; acima disso a célula cresce.
    pub max_grid_points: usize,
}

impl SurfaceParams {
    /// Parâmetros para partículas de raio `radius` com os fatores de um preset de qualidade.
    pub fn for_radius(radius: f32, settings: &crate::quality::QualitySettings) -> Self {
        let r = radius.max(1e-4);
        Self {
            cell_size: r * settings.surface_cell_factor,
            kernel_radius: r * settings.surface_kernel_factor,
            iso: 0.5,
            max_grid_points: 24_000_000,
        }
    }
}

/// Estatísticas de uma reconstrução.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SurfaceStats {
    /// Pontos da grade (nx, ny, nz).
    pub grid: [usize; 3],
    /// Lado efetivo da célula, m.
    pub cell_size: f32,
    /// Triângulos gerados.
    pub triangles: usize,
}

/// Reconstrói a superfície das partículas (`positions[i]` com raio `radii[i]`).
pub fn reconstruct_surface(
    positions: &[Vec3],
    radii: &[f32],
    params: &SurfaceParams,
    style: SurfaceStyle,
) -> (SurfaceMesh, SurfaceStats) {
    let vazio = (
        SurfaceMesh {
            vertices: Vec::new(),
            indices: Vec::new(),
            style,
        },
        SurfaceStats::default(),
    );
    let n = positions.len().min(radii.len());
    if n == 0 {
        return vazio;
    }
    let h = params.kernel_radius.max(1e-4);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for p in &positions[..n] {
        if p.is_finite() {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return vazio;
    }
    let mut cell = params.cell_size.max(1e-4);
    let margin = h + cell * 2.0;
    let lo = lo - Vec3::splat(margin);
    let hi = hi + Vec3::splat(margin);
    let size = hi - lo;
    let dims = |c: f32| -> [usize; 3] {
        [
            (size.x / c).ceil() as usize + 1,
            (size.y / c).ceil() as usize + 1,
            (size.z / c).ceil() as usize + 1,
        ]
    };
    let mut d = dims(cell);
    // água espalhada (rio, lago, gotas de chuva pelo vale): a caixa que envolve tudo tem milhões
    // de pontos quase todos vazios; por blocos só se calcula onde há água
    if d[0] * d[1] * d[2] > BLOCOS_A_PARTIR {
        return por_blocos(&positions[..n], &radii[..n], lo, cell, h, params, style);
    }
    while d[0] * d[1] * d[2] > params.max_grid_points.max(1000) {
        cell *= 1.25;
        d = dims(cell);
    }
    let [nx, ny, nz] = d;

    // Partículas ordenadas por fatia em Z (ordenação por contagem: determinística).
    let slab = h;
    let nb = (size.z / slab).ceil() as usize + 1;
    let mut counts = vec![0usize; nb + 1];
    let bin_of =
        |p: Vec3| -> usize { (((p.z - lo.z) / slab).floor().max(0.0) as usize).min(nb - 1) };
    for p in &positions[..n] {
        if p.is_finite() {
            counts[bin_of(*p) + 1] += 1;
        }
    }
    for i in 0..nb {
        counts[i + 1] += counts[i];
    }
    let mut cursor = counts.clone();
    let mut sorted = vec![0u32; counts[nb]];
    for (i, p) in positions[..n].iter().enumerate() {
        if p.is_finite() {
            let b = bin_of(*p);
            sorted[cursor[b]] = i as u32;
            cursor[b] += 1;
        }
    }

    // Densidade normalizada: soma de v_i · W(x - x_i), com W poly6 de integral 1 e
    // v_i = (2 r_i)³ (volume ocupado por partícula num empacotamento cúbico).
    let h2 = h * h;
    let wnorm = 315.0 / (64.0 * std::f32::consts::PI * h * h * h);
    let layer = nx * ny;
    let mut density = vec![0f32; layer * nz];
    density
        .par_chunks_mut(layer)
        .enumerate()
        .for_each(|(iz, plane)| {
            let zc = lo.z + iz as f32 * cell;
            let b0 = (((zc - h - lo.z) / slab).floor().max(0.0) as usize).min(nb - 1);
            let b1 = (((zc + h - lo.z) / slab).floor().max(0.0) as usize).min(nb - 1);
            for &pi in &sorted[counts[b0]..counts[b1 + 1]] {
                let p = positions[pi as usize];
                let dz = p.z - zc;
                let rest = h2 - dz * dz;
                if rest <= 0.0 {
                    continue;
                }
                let r = radii[pi as usize].max(1e-5);
                let vol = 8.0 * r * r * r * wnorm;
                let rr = rest.sqrt();
                let x0 = (((p.x - rr - lo.x) / cell).ceil().max(0.0)) as usize;
                let x1 = ((((p.x + rr - lo.x) / cell).floor()) as usize).min(nx - 1);
                let y0 = (((p.y - rr - lo.y) / cell).ceil().max(0.0)) as usize;
                let y1 = ((((p.y + rr - lo.y) / cell).floor()) as usize).min(ny - 1);
                for iy in y0..=y1 {
                    let dy = lo.y + iy as f32 * cell - p.y;
                    let row = iy * nx;
                    for ix in x0..=x1 {
                        let dx = lo.x + ix as f32 * cell - p.x;
                        let q = dx * dx + dy * dy + dz * dz;
                        if q < h2 {
                            let s = 1.0 - q / h2;
                            plane[row + ix] += vol * s * s * s;
                        }
                    }
                }
            }
        });

    let (vertices, indices) = mc_field(&density, [nx, ny, nz], lo, cell, params.iso);
    let stats = SurfaceStats {
        grid: [nx, ny, nz],
        cell_size: cell,
        triangles: indices.len() / 3,
    };
    (
        SurfaceMesh {
            vertices,
            indices,
            style,
        },
        stats,
    )
}

/// A partir deste número de pontos da grade densa, a reconstrução vai por blocos esparsos.
const BLOCOS_A_PARTIR: usize = 64 * 64 * 64;

/// Lado de um bloco, em células.
const BLOCO: i64 = 24;

/// Máximo de pontos somados de todos os blocos; acima disso a célula cresce.
const BLOCOS_MAX_PONTOS: usize = 24_000_000;

/// Reconstrução por blocos: a mesma rede de pontos (origem `lo`, lado `cell`) da grade densa,
/// mas só nos blocos de [`BLOCO`]³ células com partícula a até `h` — e cada bloco em paralelo.
/// Cada bloco calcula a densidade nos pontos dele com um ponto de folga em volta (o gradiente
/// das normais fica igual ao da grade inteira) e o marching cubes só nas células dele: as
/// costuras entre blocos batem (os vértices das costuras se repetem, um por bloco).
fn por_blocos(
    positions: &[Vec3],
    radii: &[f32],
    lo: Vec3,
    cell0: f32,
    h: f32,
    params: &SurfaceParams,
    style: SurfaceStyle,
) -> (SurfaceMesh, SurfaceStats) {
    let mut cell = cell0;
    let mut blocos: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
    loop {
        blocos.clear();
        let bloco_de = |v: f32| -> i64 { ((v / cell).floor() as i64).div_euclid(BLOCO) };
        for (i, p) in positions.iter().enumerate() {
            if !p.is_finite() {
                continue;
            }
            let a = *p - lo - Vec3::splat(h + cell);
            let b = *p - lo + Vec3::splat(h + cell);
            for bz in bloco_de(a.z)..=bloco_de(b.z) {
                for by in bloco_de(a.y)..=bloco_de(b.y) {
                    for bx in bloco_de(a.x)..=bloco_de(b.x) {
                        blocos.entry([bx, by, bz]).or_default().push(i as u32);
                    }
                }
            }
        }
        let lado = (BLOCO + 3) as usize;
        if blocos.len() * lado * lado * lado
            <= BLOCOS_MAX_PONTOS.min(params.max_grid_points.max(1000))
        {
            break;
        }
        cell *= 1.25;
    }
    let h2 = h * h;
    let wnorm = 315.0 / (64.0 * std::f32::consts::PI * h * h * h);
    let lado = (BLOCO + 3) as usize;
    let lista: Vec<(&[i64; 3], &Vec<u32>)> = blocos.iter().collect();
    let partes: Vec<(Vec<SurfaceVertex>, Vec<u32>)> = lista
        .par_iter()
        .map(|(b, ids)| {
            // pontos do bloco: do ponto `b·BLOCO − 1` ao `b·BLOCO + BLOCO + 1`
            let p0 = [b[0] * BLOCO - 1, b[1] * BLOCO - 1, b[2] * BLOCO - 1];
            let origem = lo + Vec3::new(p0[0] as f32, p0[1] as f32, p0[2] as f32) * cell;
            let mut dens = vec![0f32; lado * lado * lado];
            for &pi in ids.iter() {
                let p = positions[pi as usize];
                let r = radii[pi as usize].max(1e-5);
                let vol = 8.0 * r * r * r * wnorm;
                let q = p - origem;
                let faixa = |c: f32| -> (usize, usize) {
                    let a = ((c - h) / cell).ceil().max(0.0) as usize;
                    let b = (((c + h) / cell).floor().max(-1.0) as i64).min(lado as i64 - 1);
                    (a, b.max(-1) as usize)
                };
                let (x0, x1) = faixa(q.x);
                let (y0, y1) = faixa(q.y);
                let (z0, z1) = faixa(q.z);
                if (q.x + h) < 0.0 || (q.y + h) < 0.0 || (q.z + h) < 0.0 {
                    continue;
                }
                for iz in z0..=z1.min(lado - 1) {
                    let dz = iz as f32 * cell - q.z;
                    for iy in y0..=y1.min(lado - 1) {
                        let dy = iy as f32 * cell - q.y;
                        let base = (iz * lado + iy) * lado;
                        for ix in x0..=x1.min(lado - 1) {
                            let dx = ix as f32 * cell - q.x;
                            let d2 = dx * dx + dy * dy + dz * dz;
                            if d2 < h2 {
                                let s = 1.0 - d2 / h2;
                                dens[base + ix] += vol * s * s * s;
                            }
                        }
                    }
                }
            }
            let fim = BLOCO as usize + 1;
            mc_field_range(
                &dens,
                [lado, lado, lado],
                origem,
                cell,
                params.iso,
                [(1, fim), (1, fim), (1, fim)],
                None,
            )
        })
        .collect();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (v, t) in partes {
        let base = vertices.len() as u32;
        vertices.extend_from_slice(&v);
        indices.extend(t.into_iter().map(|i| i + base));
    }
    let stats = SurfaceStats {
        grid: [blocos.len() * lado, lado, lado],
        cell_size: cell,
        triangles: indices.len() / 3,
    };
    (
        SurfaceMesh {
            vertices,
            indices,
            style,
        },
        stats,
    )
}

/// Marching cubes num campo escalar regular (`campo[(z·ny + y)·nx + x]` no ponto
/// `lo + (x, y, z)·cell`); dentro = valor acima de `iso`. Normais pelo gradiente, para fora.
pub(crate) fn mc_field(
    density: &[f32],
    dims: [usize; 3],
    lo: Vec3,
    cell: f32,
    iso: f32,
) -> (Vec<SurfaceVertex>, Vec<u32>) {
    let [nx, ny, nz] = dims;
    mc_field_range(
        density,
        dims,
        lo,
        cell,
        iso,
        [
            (0, nx.saturating_sub(1)),
            (0, ny.saturating_sub(1)),
            (0, nz.saturating_sub(1)),
        ],
        None,
    )
}

/// [`mc_field`] só nas células `[a, b)` de cada eixo (índice da célula = do canto de menor
/// índice).
pub(crate) fn mc_field_range(
    density: &[f32],
    dims: [usize; 3],
    lo: Vec3,
    cell: f32,
    iso: f32,
    faixa: [(usize, usize); 3],
    so: Option<&[bool]>,
) -> (Vec<SurfaceVertex>, Vec<u32>) {
    let [nx, ny, nz] = dims;
    if nx < 2 || ny < 2 || nz < 2 || density.len() < nx * ny * nz {
        return (Vec::new(), Vec::new());
    }
    let [(x0, x1), (y0, y1), (z0, z1)] = faixa;
    let (x1, y1, z1) = (x1.min(nx - 1), y1.min(ny - 1), z1.min(nz - 1));
    let table = mc_table();
    let idx = |x: usize, y: usize, z: usize| -> usize { (z * ny + y) * nx + x };
    let grad = |x: usize, y: usize, z: usize| -> Vec3 {
        let gx = density[idx((x + 1).min(nx - 1), y, z)] - density[idx(x.saturating_sub(1), y, z)];
        let gy = density[idx(x, (y + 1).min(ny - 1), z)] - density[idx(x, y.saturating_sub(1), z)];
        let gz = density[idx(x, y, (z + 1).min(nz - 1))] - density[idx(x, y, z.saturating_sub(1))];
        Vec3::new(gx, gy, gz)
    };

    // Marching cubes por fatia de células em Z.
    let parts: Vec<(Vec<SurfaceVertex>, Vec<u32>)> = (z0..z1)
        .into_par_iter()
        .map(|iz| {
            let mut verts: Vec<SurfaceVertex> = Vec::new();
            let mut tris: Vec<u32> = Vec::new();
            let mut cache: HashMap<u64, u32> = HashMap::new();
            for iy in y0..y1 {
                for ix in x0..x1 {
                    if so.is_some_and(|s| !s[iz * nx + ix]) {
                        continue;
                    }
                    let mut case = 0usize;
                    let mut vals = [0f32; 8];
                    for (c, v) in vals.iter_mut().enumerate() {
                        let (cx, cy, cz) = (ix + (c & 1), iy + ((c >> 1) & 1), iz + ((c >> 2) & 1));
                        *v = density[idx(cx, cy, cz)];
                        if *v > iso {
                            case |= 1 << c;
                        }
                    }
                    if case == 0 || case == 255 {
                        continue;
                    }
                    for tri in &table[case] {
                        for &e in tri {
                            let (ca, cb) = EDGES[e as usize];
                            let pa = [ix + (ca & 1), iy + ((ca >> 1) & 1), iz + ((ca >> 2) & 1)];
                            let pb = [ix + (cb & 1), iy + ((cb >> 1) & 1), iz + ((cb >> 2) & 1)];
                            let axis = EDGE_AXIS[e as usize] as u64;
                            let key = (idx(pa[0], pa[1], pa[2]) as u64) * 3 + axis;
                            let vi = *cache.entry(key).or_insert_with(|| {
                                let va = vals[ca];
                                let vb = vals[cb];
                                let den = vb - va;
                                let t = if den.abs() > 1e-12 {
                                    ((iso - va) / den).clamp(0.0, 1.0)
                                } else {
                                    0.5
                                };
                                let wa =
                                    lo + Vec3::new(pa[0] as f32, pa[1] as f32, pa[2] as f32) * cell;
                                let wb =
                                    lo + Vec3::new(pb[0] as f32, pb[1] as f32, pb[2] as f32) * cell;
                                let pos = wa.lerp(wb, t);
                                let g =
                                    grad(pa[0], pa[1], pa[2]).lerp(grad(pb[0], pb[1], pb[2]), t);
                                let normal = (-g).normalize_or(Vec3::Y);
                                verts.push(SurfaceVertex {
                                    position: pos.to_array(),
                                    normal: normal.to_array(),
                                });
                                (verts.len() - 1) as u32
                            });
                            tris.push(vi);
                        }
                    }
                }
            }
            (verts, tris)
        })
        .collect();

    let total_v: usize = parts.iter().map(|p| p.0.len()).sum();
    let total_i: usize = parts.iter().map(|p| p.1.len()).sum();
    let mut vertices = Vec::with_capacity(total_v);
    let mut indices = Vec::with_capacity(total_i);
    for (v, t) in parts {
        let base = vertices.len() as u32;
        vertices.extend_from_slice(&v);
        indices.extend(t.into_iter().map(|i| i + base));
    }
    (vertices, indices)
}

/// Arestas do cubo (canto a, canto b), cantos numerados pelos bits (x, y, z).
const EDGES: [(usize, usize); 12] = [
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

/// Eixo de cada aresta (0 = x, 1 = y, 2 = z).
const EDGE_AXIS: [u8; 12] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2];

/// Faces do cubo com os cantos em ordem anti-horária vista de fora.
const FACES: [[usize; 4]; 6] = [
    [0, 4, 6, 2],
    [1, 3, 7, 5],
    [0, 1, 5, 4],
    [2, 6, 7, 3],
    [0, 2, 3, 1],
    [4, 5, 7, 6],
];

fn edge_index(a: usize, b: usize) -> u8 {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    EDGES
        .iter()
        .position(|&e| e == (a, b))
        .map(|i| i as u8)
        .unwrap_or(0)
}

/// Tabela de triângulos por caso (256 casos; cada triângulo é um trio de arestas).
pub(crate) fn mc_table() -> &'static Vec<Vec<[u8; 3]>> {
    static TABELA: OnceLock<Vec<Vec<[u8; 3]>>> = OnceLock::new();
    TABELA.get_or_init(|| (0..256).map(gerar_caso).collect())
}

fn gerar_caso(case: usize) -> Vec<[u8; 3]> {
    let dentro = |c: usize| case & (1 << c) != 0;
    // Segmentos (de, para) com o lado de dentro à esquerda, vistos de fora do cubo.
    let mut segs: Vec<(u8, u8)> = Vec::new();
    for face in FACES {
        let s: [bool; 4] = [
            dentro(face[0]),
            dentro(face[1]),
            dentro(face[2]),
            dentro(face[3]),
        ];
        if s.iter().all(|&x| x) || s.iter().all(|&x| !x) {
            continue;
        }
        for k in 0..4 {
            let prev = (k + 3) % 4;
            if s[k] && !s[prev] {
                // começo de uma sequência de cantos de dentro
                let mut e = k;
                while s[(e + 1) % 4] {
                    e = (e + 1) % 4;
                }
                let antes = edge_index(face[prev], face[k]);
                let depois = edge_index(face[e], face[(e + 1) % 4]);
                segs.push((depois, antes));
            }
        }
    }
    // Encadeia os segmentos em laços e triangula em leque (normal para fora do volume).
    let mut usados = vec![false; segs.len()];
    let mut tris = Vec::new();
    for inicio in 0..segs.len() {
        if usados[inicio] {
            continue;
        }
        let mut laco: Vec<u8> = Vec::new();
        let mut atual = inicio;
        loop {
            usados[atual] = true;
            laco.push(segs[atual].0);
            let alvo = segs[atual].1;
            match (0..segs.len()).find(|&j| !usados[j] && segs[j].0 == alvo) {
                Some(j) => atual = j,
                None => break,
            }
        }
        for i in 1..laco.len().saturating_sub(1) {
            tris.push([laco[0], laco[i + 1], laco[i]]);
        }
    }
    tris
}

#[cfg(test)]
mod testes {
    use super::*;

    fn area(v: &[SurfaceVertex], t: &[u32]) -> f32 {
        t.chunks(3)
            .map(|c| {
                let p = |i: u32| Vec3::from_array(v[i as usize].position);
                (p(c[1]) - p(c[0])).cross(p(c[2]) - p(c[0])).length() * 0.5
            })
            .sum()
    }

    /// Duas poças longe uma da outra: por blocos sai a mesma superfície da grade densa (mesma
    /// rede de pontos; só a ordem das somas da densidade muda).
    #[test]
    fn blocos_igual_a_grade_densa() {
        let r = 0.05;
        let mut pos = Vec::new();
        for (cx, cz) in [(0.0f32, 0.0f32), (3.0, 1.5)] {
            for i in 0..8 {
                for j in 0..4 {
                    for k in 0..8 {
                        pos.push(Vec3::new(
                            cx + i as f32 * 2.0 * r,
                            j as f32 * 2.0 * r,
                            cz + k as f32 * 2.0 * r,
                        ));
                    }
                }
            }
        }
        let raios = vec![r; pos.len()];
        let params = SurfaceParams {
            cell_size: r * 0.6,
            kernel_radius: r * 3.0,
            iso: 0.5,
            max_grid_points: 24_000_000,
        };
        let (densa, sd) = reconstruct_surface(&pos, &raios, &params, SurfaceStyle::default());
        assert!(
            sd.grid[0] * sd.grid[1] * sd.grid[2] <= BLOCOS_A_PARTIR,
            "a densa tem que ser a densa"
        );
        // a mesma origem da grade densa
        let h = params.kernel_radius;
        let cell = params.cell_size;
        let mut lo = Vec3::splat(f32::INFINITY);
        for p in &pos {
            lo = lo.min(*p);
        }
        let lo = lo - Vec3::splat(h + cell * 2.0);
        let (blocos, sb) = por_blocos(&pos, &raios, lo, cell, h, &params, SurfaceStyle::default());
        assert_eq!(sb.cell_size, sd.cell_size);
        let (td, tb) = (densa.indices.len() / 3, blocos.indices.len() / 3);
        assert!(td > 100, "superfície vazia: {td} triângulos");
        assert!(
            (td as f32 - tb as f32).abs() <= td as f32 * 0.01,
            "triângulos: densa {td}, blocos {tb}"
        );
        let (ad, ab) = (
            area(&densa.vertices, &densa.indices),
            area(&blocos.vertices, &blocos.indices),
        );
        assert!(
            (ad - ab).abs() <= ad * 0.01,
            "área: densa {ad}, blocos {ab}"
        );
    }

    /// Água espalhada numa área grande vai por blocos e não estoura a memória.
    #[test]
    fn agua_espalhada_vai_por_blocos() {
        let r = 0.05;
        // 200 poças de 2×2×2 partículas (uma partícula sozinha fica abaixo do limiar)
        let mut pos = Vec::new();
        for i in 0..200 {
            let c = Vec3::new((i % 20) as f32 * 7.0, 0.0, (i / 20) as f32 * 9.0);
            for k in 0..8 {
                let d = Vec3::new((k & 1) as f32, ((k >> 1) & 1) as f32, (k >> 2) as f32);
                pos.push(c + d * 2.0 * r);
            }
        }
        let raios = vec![r; pos.len()];
        let params = SurfaceParams {
            cell_size: r * 0.6,
            kernel_radius: r * 3.0,
            iso: 0.5,
            max_grid_points: 24_000_000,
        };
        let (m, s) = reconstruct_surface(&pos, &raios, &params, SurfaceStyle::default());
        // 200 poças isoladas viram 200 bolhas fechadas
        assert!(
            m.indices.len() / 3 >= 200 * 8,
            "{} triângulos",
            m.indices.len() / 3
        );
        assert_eq!(
            s.cell_size, params.cell_size,
            "não precisou engrossar a célula"
        );
    }
}
