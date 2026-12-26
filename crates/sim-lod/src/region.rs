//! Grade de regiões: coordenadas inteiras, limites, vizinhas e distâncias.
//!
//! - 2D ([`RegionLayout::Strip`]): regiões só em X (faixas verticais); `y = z = 0`.
//! - 3D em colunas ([`RegionLayout::Columns`]): regiões em X e Z, cada uma uma coluna inteira em
//!   Y (terreno, água e vegetação de um pedaço do mapa); `y = 0`.
//! - 3D completo ([`RegionLayout::Cells`]): cubos em X, Y e Z (cavernas, mundos em camadas).

use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Dim, Vec3};
use std::fmt;

/// Coordenada inteira de uma região.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct RegionCoord {
    /// Índice em X.
    pub x: i32,
    /// Índice em Y (só no layout `Cells`).
    pub y: i32,
    /// Índice em Z (layouts `Columns` e `Cells`).
    pub z: i32,
}

impl RegionCoord {
    /// Nova coordenada.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Nome do arquivo de streaming: `region_<x>_<y>_<z>.evreg`.
    pub fn file_name(&self) -> String {
        format!("region_{}_{}_{}.evreg", self.x, self.y, self.z)
    }

    /// Lê a coordenada de um nome de arquivo `region_<x>_<y>_<z>.evreg`.
    pub fn from_file_name(name: &str) -> Option<Self> {
        let core = name.strip_prefix("region_")?.strip_suffix(".evreg")?;
        let mut it = core.split('_');
        let x = it.next()?.parse().ok()?;
        let y = it.next()?.parse().ok()?;
        let z = it.next()?.parse().ok()?;
        if it.next().is_some() {
            return None;
        }
        Some(Self { x, y, z })
    }
}

impl fmt::Display for RegionCoord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {}, {})", self.x, self.y, self.z)
    }
}

/// Como o espaço é dividido em regiões.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegionLayout {
    /// 2D: só X.
    Strip,
    /// 3D em colunas: X e Z.
    #[default]
    Columns,
    /// 3D completo: X, Y e Z.
    Cells,
}

/// Uma região concreta (coordenada + caixa no mundo).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Coordenada.
    pub coord: RegionCoord,
    /// Caixa no mundo.
    pub bounds: Aabb,
}

/// Grade regular de regiões.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionGrid {
    /// Lado da região, m.
    pub size: f32,
    /// Origem (canto da região (0, 0, 0)).
    pub origin: Vec3,
    /// Divisão do espaço.
    pub layout: RegionLayout,
    /// Faixa vertical das regiões em `Strip`/`Columns` (mín., máx.), m.
    pub vertical: (f32, f32),
    /// Profundidade (em Z) atribuída às faixas 2D para áreas e volumes, m.
    pub strip_depth: f32,
}

impl RegionGrid {
    /// Grade com o layout dado.
    pub fn new(layout: RegionLayout, size: f32) -> Self {
        Self {
            size: size.max(1e-3),
            origin: Vec3::ZERO,
            layout,
            vertical: (-1.0e4, 1.0e4),
            strip_depth: 1.0,
        }
    }

    /// Grade 2D (regiões só em X).
    pub fn new_2d(size: f32) -> Self {
        Self::new(RegionLayout::Strip, size)
    }

    /// Grade 3D em colunas (X e Z).
    pub fn new_columns(size: f32) -> Self {
        Self::new(RegionLayout::Columns, size)
    }

    /// Grade 3D completa.
    pub fn new_cells(size: f32) -> Self {
        Self::new(RegionLayout::Cells, size)
    }

    /// Grade adequada à dimensão da simulação (2D → faixas, 3D → colunas).
    pub fn for_dim(dim: Dim, size: f32) -> Self {
        match dim {
            Dim::D2 => Self::new_2d(size),
            Dim::D3 => Self::new_columns(size),
        }
    }

    /// Mesma grade com outra origem.
    pub fn with_origin(mut self, origin: Vec3) -> Self {
        self.origin = origin;
        self
    }

    fn idx(&self, v: f32, o: f32) -> i32 {
        ((v - o) / self.size).floor() as i32
    }

    /// Região que contém o ponto.
    pub fn coord_of(&self, p: Vec3) -> RegionCoord {
        let x = self.idx(p.x, self.origin.x);
        match self.layout {
            RegionLayout::Strip => RegionCoord::new(x, 0, 0),
            RegionLayout::Columns => RegionCoord::new(x, 0, self.idx(p.z, self.origin.z)),
            RegionLayout::Cells => RegionCoord::new(
                x,
                self.idx(p.y, self.origin.y),
                self.idx(p.z, self.origin.z),
            ),
        }
    }

    /// Caixa da região (em `Strip`, Z vai de −∞ a +∞ na prática: ±1e4).
    pub fn bounds(&self, c: RegionCoord) -> Aabb {
        let s = self.size;
        let o = self.origin;
        let x0 = o.x + c.x as f32 * s;
        let (y0, y1) = match self.layout {
            RegionLayout::Cells => (o.y + c.y as f32 * s, o.y + (c.y + 1) as f32 * s),
            _ => self.vertical,
        };
        let (z0, z1) = match self.layout {
            RegionLayout::Strip => (-1.0e4, 1.0e4),
            _ => (o.z + c.z as f32 * s, o.z + (c.z + 1) as f32 * s),
        };
        Aabb::new(Vec3::new(x0, y0, z0), Vec3::new(x0 + s, y1, z1))
    }

    /// Região concreta.
    pub fn region(&self, c: RegionCoord) -> Region {
        Region {
            coord: c,
            bounds: self.bounds(c),
        }
    }

    /// Centro horizontal da região (Y = 0 em `Strip`/`Columns`).
    pub fn center(&self, c: RegionCoord) -> Vec3 {
        let b = self.bounds(c);
        let mut m = b.center();
        if self.layout != RegionLayout::Cells {
            m.y = 0.0;
        }
        if self.layout == RegionLayout::Strip {
            m.z = 0.0;
        }
        m
    }

    /// Distância do ponto até a região (0 dentro). Em `Strip` só conta X; em `Columns`, X e Z.
    pub fn distance(&self, c: RegionCoord, p: Vec3) -> f32 {
        let b = self.bounds(c);
        let d = |v: f32, lo: f32, hi: f32| (lo - v).max(0.0).max(v - hi);
        let dx = d(p.x, b.min.x, b.max.x);
        match self.layout {
            RegionLayout::Strip => dx,
            RegionLayout::Columns => {
                let dz = d(p.z, b.min.z, b.max.z);
                (dx * dx + dz * dz).sqrt()
            }
            RegionLayout::Cells => {
                let dy = d(p.y, b.min.y, b.max.y);
                let dz = d(p.z, b.min.z, b.max.z);
                (dx * dx + dy * dy + dz * dz).sqrt()
            }
        }
    }

    /// Menor distância até qualquer foco (`INFINITY` sem focos).
    pub fn distance_to_foci(&self, c: RegionCoord, foci: &[Vec3]) -> f32 {
        foci.iter()
            .map(|&p| self.distance(c, p))
            .fold(f32::INFINITY, f32::min)
    }

    /// Vizinhas que dividem uma face, em ordem fixa.
    pub fn neighbors(&self, c: RegionCoord) -> Vec<RegionCoord> {
        let RegionCoord { x, y, z } = c;
        match self.layout {
            RegionLayout::Strip => {
                vec![RegionCoord::new(x - 1, y, z), RegionCoord::new(x + 1, y, z)]
            }
            RegionLayout::Columns => vec![
                RegionCoord::new(x - 1, y, z),
                RegionCoord::new(x + 1, y, z),
                RegionCoord::new(x, y, z - 1),
                RegionCoord::new(x, y, z + 1),
            ],
            RegionLayout::Cells => vec![
                RegionCoord::new(x - 1, y, z),
                RegionCoord::new(x + 1, y, z),
                RegionCoord::new(x, y - 1, z),
                RegionCoord::new(x, y + 1, z),
                RegionCoord::new(x, y, z - 1),
                RegionCoord::new(x, y, z + 1),
            ],
        }
    }

    /// Máximo de vizinhas por região.
    pub fn max_neighbors(&self) -> usize {
        match self.layout {
            RegionLayout::Strip => 2,
            RegionLayout::Columns => 4,
            RegionLayout::Cells => 6,
        }
    }

    /// Área horizontal da região, m² (2D: largura × `strip_depth`).
    pub fn area(&self) -> f64 {
        match self.layout {
            RegionLayout::Strip => self.size as f64 * self.strip_depth as f64,
            _ => self.size as f64 * self.size as f64,
        }
    }

    /// Regiões a no máximo `radius` de algum dos pontos, ordenadas.
    pub fn regions_near(&self, foci: &[Vec3], radius: f32) -> Vec<RegionCoord> {
        let mut out = std::collections::BTreeSet::new();
        let n = (radius / self.size).ceil() as i32 + 1;
        for &p in foci {
            let c = self.coord_of(p);
            let (ry, rz) = match self.layout {
                RegionLayout::Strip => (0, 0),
                RegionLayout::Columns => (0, n),
                RegionLayout::Cells => (n, n),
            };
            for dx in -n..=n {
                for dy in -ry..=ry {
                    for dz in -rz..=rz {
                        let k = RegionCoord::new(c.x + dx, c.y + dy, c.z + dz);
                        if self.distance(k, p) <= radius {
                            out.insert(k);
                        }
                    }
                }
            }
        }
        out.into_iter().collect()
    }
}
