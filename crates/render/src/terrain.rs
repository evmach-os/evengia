//! Malha de terreno a partir de um [`sim_core::Heightfield`], com cor por vértice ou por camada.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sim_core::Heightfield;
use std::sync::atomic::{AtomicU64, Ordering};

static PROXIMA_REVISAO: AtomicU64 = AtomicU64::new(1);

fn nova_revisao() -> u64 {
    PROXIMA_REVISAO.fetch_add(1, Ordering::Relaxed)
}

/// Vértice de terreno.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    /// Posição, m.
    pub position: [f32; 3],
    /// Normal unitária.
    pub normal: [f32; 3],
    /// Cor base linear RGBA.
    pub color: [f32; 4],
    /// Rugosidade, 0..1.
    pub roughness: f32,
    /// Quanto o chão cria grama e mostra pedra nas encostas, 0..1 (0 = a cor vale como está).
    pub cobertura: f32,
    /// Fator do clima sobre a cobertura, 0..1.
    pub fertil: f32,
}

/// Camada de material do terreno (cor e rugosidade).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainLayer {
    /// Cor base linear RGBA.
    pub color: [f32; 4],
    /// Rugosidade, 0..1.
    pub roughness: f32,
}

/// Coloração automática por altura e inclinação.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoTerrain {
    /// Altura do nível da água (abaixo dela: leito; logo acima: areia), m.
    pub water_level: f32,
    /// Faixa de areia acima da água, m.
    pub beach_height: f32,
    /// Altura a partir da qual aparece neve, m.
    pub snow_level: f32,
    /// Inclinação (1 - normal.y) a partir da qual aparece rocha.
    pub rock_slope: f32,
    /// Cor do leito submerso.
    pub bed: [f32; 4],
    /// Cor da areia.
    pub sand: [f32; 4],
    /// Cor da grama.
    pub grass: [f32; 4],
    /// Cor da rocha.
    pub rock: [f32; 4],
    /// Cor da neve.
    pub snow: [f32; 4],
}

impl Default for AutoTerrain {
    fn default() -> Self {
        Self {
            water_level: 0.0,
            beach_height: 0.6,
            snow_level: 40.0,
            rock_slope: 0.28,
            bed: [0.16, 0.13, 0.09, 1.0],
            sand: [0.55, 0.45, 0.30, 1.0],
            grass: [0.12, 0.22, 0.06, 1.0],
            rock: [0.22, 0.20, 0.19, 1.0],
            snow: [0.85, 0.88, 0.92, 1.0],
        }
    }
}

/// Como colorir o terreno.
#[derive(Clone, Debug, PartialEq)]
pub enum TerrainColoring {
    /// Uma cor só.
    Uniforme(TerrainLayer),
    /// Uma cor por amostra do heightfield (`nx * nz`, mesma ordem das alturas).
    PorVertice(Vec<[f32; 4]>),
    /// Uma camada por amostra: `ids[i]` indexa `camadas`.
    PorCamada {
        /// Paleta de camadas.
        camadas: Vec<TerrainLayer>,
        /// Camada de cada amostra (`nx * nz`).
        ids: Vec<u8>,
    },
    /// Por altura e inclinação.
    Automatica(AutoTerrain),
}

/// Malha de terreno pronta para desenhar.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainMesh {
    /// Vértices.
    pub vertices: Vec<TerrainVertex>,
    /// Índices (triângulos, anti-horário visto de cima).
    pub indices: Vec<u32>,
    /// Revisão: o renderer só reenvia a malha à GPU quando muda. Cada malha criada recebe
    /// uma revisão nova; chame [`TerrainMesh::touch`] depois de editar os vértices.
    pub revision: u64,
}

impl TerrainMesh {
    /// Malha a partir de vértices e índices prontos.
    pub fn new(vertices: Vec<TerrainVertex>, indices: Vec<u32>) -> Self {
        Self {
            vertices,
            indices,
            revision: nova_revisao(),
        }
    }

    /// Marca a malha como alterada (nova revisão).
    pub fn touch(&mut self) {
        self.revision = nova_revisao();
    }

    /// Gera a malha do heightfield com a coloração pedida.
    pub fn from_heightfield(hf: &Heightfield, coloring: &TerrainColoring) -> Self {
        let nx = hf.nx.max(2) as usize;
        let nz = hf.nz.max(2) as usize;
        let mut vertices = Vec::with_capacity(nx * nz);
        for iz in 0..nz {
            for ix in 0..nx {
                let i = iz * nx + ix;
                let h = hf.sample(ix as i64, iz as i64);
                let x = hf.origin.x + ix as f32 * hf.cell;
                let z = hf.origin.z + iz as f32 * hf.cell;
                let dx = hf.sample(ix as i64 + 1, iz as i64) - hf.sample(ix as i64 - 1, iz as i64);
                let dz = hf.sample(ix as i64, iz as i64 + 1) - hf.sample(ix as i64, iz as i64 - 1);
                let n = Vec3::new(-dx, 2.0 * hf.cell, -dz).normalize_or(Vec3::Y);
                let layer = colorir(coloring, i, h, n);
                vertices.push(TerrainVertex {
                    position: [x, h, z],
                    normal: n.to_array(),
                    color: layer.color,
                    roughness: layer.roughness,
                    cobertura: 0.0,
                    fertil: 0.0,
                });
            }
        }
        let mut indices = Vec::with_capacity((nx - 1) * (nz - 1) * 6);
        for iz in 0..nz - 1 {
            for ix in 0..nx - 1 {
                let v00 = (iz * nx + ix) as u32;
                let v10 = v00 + 1;
                let v01 = v00 + nx as u32;
                let v11 = v01 + 1;
                indices.extend_from_slice(&[v00, v01, v10, v10, v01, v11]);
            }
        }
        Self::new(vertices, indices)
    }

    /// Caixa que envolve o terreno.
    pub fn bounds(&self) -> sim_core::Aabb {
        let mut b = sim_core::Aabb::EMPTY;
        for v in &self.vertices {
            b.grow(Vec3::from_array(v.position));
        }
        b
    }
}

fn colorir(coloring: &TerrainColoring, i: usize, h: f32, n: Vec3) -> TerrainLayer {
    match coloring {
        TerrainColoring::Uniforme(l) => *l,
        TerrainColoring::PorVertice(cores) => TerrainLayer {
            color: cores.get(i).copied().unwrap_or([0.5, 0.5, 0.5, 1.0]),
            roughness: 0.85,
        },
        TerrainColoring::PorCamada { camadas, ids } => {
            let id = ids.get(i).copied().unwrap_or(0) as usize;
            camadas.get(id).copied().unwrap_or(TerrainLayer {
                color: [1.0, 0.0, 1.0, 1.0],
                roughness: 0.8,
            })
        }
        TerrainColoring::Automatica(a) => automatica(a, h, n),
    }
}

fn mix4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn automatica(a: &AutoTerrain, h: f32, n: Vec3) -> TerrainLayer {
    let slope = 1.0 - n.y;
    let rel = h - a.water_level;
    // leito → areia → grama
    let mut c = mix4(a.bed, a.sand, smoothstep(-0.6, 0.05, rel));
    c = mix4(
        c,
        a.grass,
        smoothstep(a.beach_height * 0.6, a.beach_height * 1.4, rel),
    );
    let mut rough = 0.9;
    // rocha nas encostas
    let rock = smoothstep(a.rock_slope * 0.75, a.rock_slope * 1.25, slope);
    c = mix4(c, a.rock, rock);
    rough += (0.7 - rough) * rock;
    // neve no alto e em encostas suaves
    let snow = smoothstep(a.snow_level - 2.0, a.snow_level + 2.0, h) * (1.0 - rock * 0.7);
    c = mix4(c, a.snow, snow);
    rough += (0.5 - rough) * snow;
    TerrainLayer {
        color: c,
        roughness: rough,
    }
}
