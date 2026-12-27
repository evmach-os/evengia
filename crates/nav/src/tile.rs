//! Tile de navegação: as colunas de uma região do `sim-lod`, com as células em camadas e o cache
//! dos intervalos dos colisores estáticos.

use crate::cell::NavCell;
use crate::column::{Interval, PInfo, Ponto};
use sim_core::MaterialId;
use sim_lod::RegionCoord;

/// Slot inexistente (vizinho não carregado).
pub(crate) const NO_SLOT: u32 = u32::MAX;

/// Colunas e células de uma região.
#[derive(Clone, Debug)]
pub(crate) struct NavTile {
    /// Região.
    pub coord: RegionCoord,
    /// Coluna global do canto local (0, 0).
    pub gx0: i32,
    /// Coluna global (Z) do canto local (0, 0).
    pub gz0: i32,
    /// Colunas em X.
    pub nx: u32,
    /// Colunas em Z (1 em 2D).
    pub nz: u32,
    /// Início das células de cada coluna (`nx * nz + 1`).
    pub col_start: Vec<u32>,
    /// Células, coluna a coluna, de baixo para cima.
    pub cells: Vec<NavCell>,
    /// Coluna local de cada célula.
    pub cell_col: Vec<u32>,
    /// Início dos intervalos de colisores de cada coluna (`nx * nz + 1`).
    pub iv_start: Vec<u32>,
    /// Intervalos sólidos dos colisores estáticos (cache).
    pub ivs: Vec<Interval>,
    /// Início das partículas-obstáculo de cada coluna (`nx * nz + 1`).
    pub pt_start: Vec<u32>,
    /// Partículas-obstáculo, coluna a coluna.
    pub pts: Vec<Ponto>,
    /// Nível da água de definição e o material dela, por coluna (vazio = nenhuma no tile).
    pub nivel: Vec<Option<(f32, MaterialId)>>,
    /// Topo do terreno mais alto do tile, m.
    pub terreno_max: f32,
    /// Água mais funda do tile, m.
    pub agua_max: f32,
    /// Revisão da última mudança deste tile.
    pub revisao: u64,
    /// Slots das regiões vizinhas (3 × 3, índice `(dz + 1) * 3 + (dx + 1)`; o centro é o próprio).
    pub viz: [u32; 9],
}

impl NavTile {
    /// Tile vazio.
    pub fn new(coord: RegionCoord, gx0: i32, gz0: i32, nx: u32, nz: u32) -> Self {
        let n = (nx * nz) as usize;
        Self {
            coord,
            gx0,
            gz0,
            nx,
            nz,
            col_start: vec![0; n + 1],
            cells: Vec::new(),
            cell_col: Vec::new(),
            iv_start: vec![0; n + 1],
            ivs: Vec::new(),
            pt_start: vec![0; n + 1],
            pts: Vec::new(),
            nivel: Vec::new(),
            terreno_max: f32::NEG_INFINITY,
            agua_max: 0.0,
            revisao: 0,
            viz: [NO_SLOT; 9],
        }
    }

    /// Quantidade de colunas.
    pub fn ncols(&self) -> usize {
        (self.nx * self.nz) as usize
    }

    /// Índice local da coluna global (gx, gz), se estiver no tile.
    pub fn local(&self, gx: i32, gz: i32) -> Option<u32> {
        let lx = gx - self.gx0;
        let lz = gz - self.gz0;
        if lx < 0 || lz < 0 || lx >= self.nx as i32 || lz >= self.nz as i32 {
            return None;
        }
        Some(lz as u32 * self.nx + lx as u32)
    }

    /// Coluna global de uma coluna local.
    pub fn global(&self, col: u32) -> (i32, i32) {
        (
            self.gx0 + (col % self.nx) as i32,
            self.gz0 + (col / self.nx) as i32,
        )
    }

    /// Faixa de células da coluna local.
    pub fn col_range(&self, col: u32) -> std::ops::Range<usize> {
        self.col_start[col as usize] as usize..self.col_start[col as usize + 1] as usize
    }

    /// Células da coluna local.
    pub fn col_cells(&self, col: u32) -> &[NavCell] {
        &self.cells[self.col_range(col)]
    }

    /// Intervalos dos colisores da coluna local.
    pub fn col_ivs(&self, col: u32) -> &[Interval] {
        let a = self.iv_start[col as usize] as usize;
        let b = self.iv_start[col as usize + 1] as usize;
        &self.ivs[a..b]
    }

    /// Nível da água de definição na coluna local.
    pub fn col_nivel(&self, col: u32) -> Option<(f32, MaterialId)> {
        self.nivel.get(col as usize).copied().flatten()
    }

    /// Troca o nível da água de definição das colunas listadas.
    pub fn trocar_nivel(&mut self, cols: &[u32], novos: &[Option<(f32, MaterialId)>]) {
        if self.nivel.is_empty() {
            if novos.iter().all(Option::is_none) {
                return;
            }
            self.nivel = vec![None; self.ncols()];
        }
        for (c, v) in cols.iter().zip(novos) {
            self.nivel[*c as usize] = *v;
        }
    }

    /// Partículas-obstáculo da coluna local.
    pub fn col_pontos(&self, col: u32) -> &[Ponto] {
        let a = self.pt_start[col as usize] as usize;
        let b = self.pt_start[col as usize + 1] as usize;
        &self.pts[a..b]
    }

    /// As partículas-obstáculo das colunas listadas são as mesmas?
    pub fn mesmos_pontos(&self, cols: &[u32], bins: &TileBins) -> bool {
        // tremida de partícula acomodada não conta
        let perto = |a: &Ponto, b: &Ponto| {
            (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 0.02 && a.r == b.r
        };
        cols.iter().all(|&c| {
            let mut novos = bins.col(c).iter().filter_map(PInfo::ponto);
            self.col_pontos(c)
                .iter()
                .all(|a| novos.next().is_some_and(|b| perto(a, &b)))
                && novos.next().is_none()
        })
    }

    /// Troca as partículas-obstáculo das colunas listadas (em ordem crescente).
    pub fn trocar_pontos(&mut self, cols: &[u32], bins: &TileBins) {
        let n = self.ncols();
        let mut pts = Vec::with_capacity(self.pts.len());
        let mut start = Vec::with_capacity(n + 1);
        let mut k = 0usize;
        for col in 0..n as u32 {
            start.push(pts.len() as u32);
            if k < cols.len() && cols[k] == col {
                pts.extend(bins.col(col).iter().filter_map(PInfo::ponto));
                k += 1;
            } else {
                pts.extend_from_slice(self.col_pontos(col));
            }
        }
        start.push(pts.len() as u32);
        self.pts = pts;
        self.pt_start = start;
    }

    /// Troca as células das colunas listadas (em ordem crescente) por novas e remonta os
    /// vetores. `novas[k]` são as células da coluna `cols[k]`.
    pub fn replace_columns(&mut self, cols: &[u32], novas: &[Vec<NavCell>]) {
        if cols.is_empty() {
            return;
        }
        let n = self.ncols();
        let mut cells = Vec::with_capacity(self.cells.len());
        let mut cell_col = Vec::with_capacity(self.cells.len());
        let mut start = Vec::with_capacity(n + 1);
        let mut k = 0usize;
        for col in 0..n as u32 {
            start.push(cells.len() as u32);
            if k < cols.len() && cols[k] == col {
                for c in &novas[k] {
                    cells.push(*c);
                    cell_col.push(col);
                }
                k += 1;
            } else {
                for c in &self.cells[self.col_range(col)] {
                    cells.push(*c);
                    cell_col.push(col);
                }
            }
        }
        start.push(cells.len() as u32);
        self.cells = cells;
        self.cell_col = cell_col;
        self.col_start = start;
    }

    /// Troca os intervalos dos colisores das colunas listadas (em ordem crescente).
    pub fn replace_ivs(&mut self, cols: &[u32], novos: &[Vec<Interval>]) {
        if cols.is_empty() {
            return;
        }
        let n = self.ncols();
        let mut ivs = Vec::with_capacity(self.ivs.len());
        let mut start = Vec::with_capacity(n + 1);
        let mut k = 0usize;
        for col in 0..n as u32 {
            start.push(ivs.len() as u32);
            if k < cols.len() && cols[k] == col {
                ivs.extend_from_slice(&novos[k]);
                k += 1;
            } else {
                ivs.extend_from_slice(self.col_ivs(col));
            }
        }
        start.push(ivs.len() as u32);
        self.ivs = ivs;
        self.iv_start = start;
    }
}

/// Partículas distribuídas pelas colunas de um tile (ordenação por contagem).
#[derive(Clone, Debug, Default)]
pub(crate) struct TileBins {
    /// Início das partículas de cada coluna (`ncols + 1`).
    pub offsets: Vec<u32>,
    /// Partículas, coluna a coluna (ordem crescente de índice dentro da coluna).
    pub items: Vec<PInfo>,
}

impl TileBins {
    /// Monta a partir de pares (coluna local, partícula) já em ordem de índice de partícula.
    pub fn from_pairs(ncols: usize, pairs: &[(u32, PInfo)]) -> Self {
        let mut offsets = vec![0u32; ncols + 1];
        for (c, _) in pairs {
            offsets[*c as usize + 1] += 1;
        }
        for i in 0..ncols {
            offsets[i + 1] += offsets[i];
        }
        let mut fill = offsets.clone();
        let mut items = vec![
            PInfo {
                x: 0.0,
                z: 0.0,
                y: 0.0,
                r: 0.0,
                kind: crate::column::PKind::Leve,
                mat: sim_core::MaterialId::UNKNOWN,
                temp: 0.0,
                fire: false,
            };
            pairs.len()
        ];
        for (c, p) in pairs {
            let k = &mut fill[*c as usize];
            items[*k as usize] = *p;
            *k += 1;
        }
        Self { offsets, items }
    }

    /// Partículas da coluna local.
    pub fn col(&self, col: u32) -> &[PInfo] {
        if self.offsets.is_empty() {
            return &[];
        }
        &self.items[self.offsets[col as usize] as usize..self.offsets[col as usize + 1] as usize]
    }
}

/// Retângulo de colunas globais `[x0, x1) × [z0, z1)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColRect {
    pub x0: i32,
    pub z0: i32,
    pub x1: i32,
    pub z1: i32,
}

impl ColRect {
    /// Vazio.
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.z0 >= self.z1
    }

    /// União.
    pub fn union(&self, o: &ColRect) -> ColRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        ColRect {
            x0: self.x0.min(o.x0),
            z0: self.z0.min(o.z0),
            x1: self.x1.max(o.x1),
            z1: self.z1.max(o.z1),
        }
    }

    /// Interseção.
    pub fn intersect(&self, o: &ColRect) -> ColRect {
        ColRect {
            x0: self.x0.max(o.x0),
            z0: self.z0.max(o.z0),
            x1: self.x1.min(o.x1),
            z1: self.z1.min(o.z1),
        }
    }

    /// Expande `m` colunas em X (e em Z se `three_d`).
    pub fn grow(&self, m: i32, three_d: bool) -> ColRect {
        let mz = if three_d { m } else { 0 };
        ColRect {
            x0: self.x0 - m,
            z0: self.z0 - mz,
            x1: self.x1 + m,
            z1: self.z1 + mz,
        }
    }

    /// Quantidade de colunas.
    pub fn area(&self) -> usize {
        if self.is_empty() {
            0
        } else {
            (self.x1 - self.x0) as usize * (self.z1 - self.z0) as usize
        }
    }
}
