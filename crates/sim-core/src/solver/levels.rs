//! Grade em níveis por raio para as listas de vizinhos.
//!
//! Com raios muito diferentes na mesma cena (corpo de partículas de milímetros sobre terreno de
//! partículas de 10 cm), uma grade única precisa de células do tamanho das maiores, e cada
//! partícula pequena varreria centenas de vizinhas pequenas na mesma célula. Aqui as partículas
//! são separadas em níveis por raio (fator [`LEVEL_RATIO`] entre níveis) e cada nível tem a
//! célula do próprio alcance. A partícula `i` consulta só o próprio nível e os de partículas
//! maiores (sempre 27 células); os pares com partículas menores entram depois pelo lado da
//! menor (passada reversa), então as listas continuam simétricas. Ordem da
//! lista: níveis em ordem crescente, células em ordem fixa, partículas da célula por índice, e
//! no fim as vizinhas menores por índice. Com um nível só é a grade única de sempre.
//!
//! Uma única tabela de baldes guarda todos os níveis (o nível entra no hash), igual na GPU.

use super::params::*;
use super::view::SlicePtr;
use super::{K_GRID, K_LIQUID, K_NOSELF};
use crate::grid::{HASH_PRIMES, table_size_for};
use glam::Vec3;

/// Máximo de níveis.
pub const MAX_LEVELS: usize = 4;
/// Fator de raio entre níveis consecutivos.
pub const LEVEL_RATIO: f32 = 3.0;
/// Multiplicador do nível no hash do balde.
pub const LEVEL_PRIME: u32 = 2_654_435_761;

/// Célula com nível (`[x, y, z, nível]`).
pub type LevelCell = [i32; 4];

/// Sem célula (partícula fora da grade).
pub const NO_LEVEL_CELL: LevelCell = [i32::MIN, i32::MIN, i32::MIN, -1];

/// Balde de uma célula com nível.
#[inline]
pub fn hash_level_cell(c: LevelCell, mask: u32) -> u32 {
    ((c[0] as u32).wrapping_mul(HASH_PRIMES[0])
        ^ (c[1] as u32).wrapping_mul(HASH_PRIMES[1])
        ^ (c[2] as u32).wrapping_mul(HASH_PRIMES[2])
        ^ (c[3] as u32).wrapping_mul(LEVEL_PRIME))
        & mask
}

/// Parâmetros dos níveis de um passo (os mesmos vão para a GPU).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    /// Quantidade de níveis (1 = grade única).
    pub count: u32,
    /// Raio a partir do qual a partícula está no nível `m + 1` (limiares crescentes).
    pub thr: [f32; MAX_LEVELS],
    /// Lado da célula de cada nível.
    pub cell: [f32; MAX_LEVELS],
    /// Maior raio de cada nível.
    pub rmax: [f32; MAX_LEVELS],
    /// Folga mínima das listas (há partículas que não colidem com o próprio corpo).
    pub folga: f32,
    /// Se o nível tem partículas líquidas (o alcance dos pares com elas inclui o kernel do PBF).
    pub liquid: [bool; MAX_LEVELS],
}

/// Fator de alcance dos pares (sem a folga): o kernel do PBF se um dos dois é líquido.
#[inline]
pub fn reach_factor(liquid: bool) -> f32 {
    if liquid {
        INTERACTION_FACTOR.max(FLUID_KERNEL_FACTOR * 0.5)
    } else {
        INTERACTION_FACTOR
    }
}

impl Levels {
    /// Nível de uma partícula de raio `r`.
    #[inline]
    pub fn level_of(&self, r: f32) -> usize {
        let mut l = 0;
        while l + 1 < self.count as usize && r >= self.thr[l] {
            l += 1;
        }
        l
    }

    /// Maior raio de lista possível entre uma partícula de raio `ri` (líquida ou não) e as do
    /// nível `m` (o mesmo limite de [`super::neighbor_cutoff`] com o maior raio do nível).
    #[inline]
    pub fn reach(&self, ri: f32, liquid_i: bool, m: usize) -> f32 {
        let rs = ri + self.rmax[m];
        rs * reach_factor(liquid_i || self.liquid[m])
            + (NEIGHBOR_MARGIN * ri).max(self.folga)
            + (NEIGHBOR_MARGIN * self.rmax[m]).max(self.folga)
    }

    /// Calcula os níveis para as partículas da grade.
    pub fn compute(radius: &[f32], kind: &[u8]) -> Self {
        let mut r_min = f32::INFINITY;
        for (i, &k) in kind.iter().enumerate() {
            if k & K_GRID != 0 {
                r_min = r_min.min(radius[i]);
            }
        }
        let com_corpo = kind.iter().any(|k| k & K_NOSELF != 0);
        let mut lv = Levels {
            count: 1,
            folga: if com_corpo { BODY_MARGIN } else { 0.0 },
            ..Default::default()
        };
        if !r_min.is_finite() || r_min <= 0.0 {
            lv.cell[0] = 0.1;
            return lv;
        }
        let mut t = r_min;
        for m in 0..MAX_LEVELS {
            t *= LEVEL_RATIO;
            lv.thr[m] = t;
        }
        // níveis usados (o último absorve os maiores)
        let mut used = [false; MAX_LEVELS];
        lv.count = MAX_LEVELS as u32;
        for (i, &k) in kind.iter().enumerate() {
            if k & K_GRID != 0 {
                let l = lv.level_of(radius[i]);
                used[l] = true;
                lv.rmax[l] = lv.rmax[l].max(radius[i]);
                lv.liquid[l] |= k & K_LIQUID != 0;
            }
        }
        // compacta: o último nível usado define a contagem; níveis vazios no meio ficam com
        // raio zero e são pulados nas consultas
        let last = used.iter().rposition(|&u| u).unwrap_or(0);
        lv.count = last as u32 + 1;
        for (m, &u) in used.iter().enumerate().take(last + 1) {
            if !u {
                lv.rmax[m] = 0.0;
            }
            // célula = alcance entre duas partículas do maior raio do nível: as do próprio nível
            // e as menores varrem só 3×3×3 células (uma líquida contra nível sólido pode
            // precisar de mais, com a poda por distância)
            let r = lv.rmax[m].max(1e-6);
            lv.cell[m] = lv.reach(r, false, m).max(1e-4);
        }
        lv
    }
}

/// Célula de um ponto no nível `m`.
#[inline]
pub fn level_cell(p: Vec3, lv: &Levels, m: usize) -> LevelCell {
    let c = crate::grid::cell_coord(p, 1.0 / lv.cell[m]);
    [c[0], c[1], c[2], m as i32]
}

/// Grade de baldes com nível (counting sort, partículas do balde por índice).
#[derive(Clone, Debug, Default)]
pub struct LevelGrid {
    /// Níveis usados na última construção.
    pub levels: Levels,
    planar: bool,
    mask: u32,
    cell_start: Vec<u32>,
    sorted: Vec<u32>,
    sorted_cell: Vec<LevelCell>,
    sorted_pos: Vec<Vec3>,
    cells: Vec<LevelCell>,
    cell_buf: Vec<LevelCell>,
    bucket_buf: Vec<u32>,
    cursor_buf: Vec<u32>,
    ids_buf: Vec<u32>,
    /// Caixa de células ocupadas e partículas de cada nível: a busca de uma partícula grande nos
    /// níveis de pequenas só varre o que está ocupado.
    faixa: [([i32; 3], [i32; 3]); MAX_LEVELS],
    quantas: [u32; MAX_LEVELS],
    /// Dono comum das partículas de cada balde ([`SEM_DONO`] se há mais de um ou nenhum).
    donos: Vec<u32>,
}

/// Balde sem dono único, ou partícula que colide com o próprio corpo.
pub const SEM_DONO: u32 = u32::MAX;

impl LevelGrid {
    /// Dá o dono de cada partícula (o corpo, se ela não colide com ele; senão [`SEM_DONO`]), para a busca
    /// de uma partícula do mesmo corpo pular os baldes que só têm ele. Chame depois de [`Self::build`].
    pub fn marcar_donos(&mut self, dono: impl Fn(usize) -> u32 + Sync + Send) {
        self.donos.resize(self.cell_start.len() - 1, SEM_DONO);
        let (ini, sorted) = (&self.cell_start, &self.sorted);
        super::par_fill(&mut self.donos, super::PAR_LIGHT, |b| {
            let itens = &sorted[ini[b] as usize..ini[b + 1] as usize];
            let Some(&p) = itens.first() else {
                return SEM_DONO;
            };
            let d = dono(p as usize);
            if itens.iter().all(|&q| dono(q as usize) == d) {
                d
            } else {
                SEM_DONO
            }
        });
    }

    /// Alcance da busca de uma partícula nas do nível dela para cima e para baixo: chama `f(j)` para as que
    /// podem ter `(xi, ri)` na lista.
    pub fn em_volta(&self, xi: Vec3, ri: f32, liquid_i: bool, pular: u32, mut f: impl FnMut(u32)) {
        self.candidatas(xi, ri, liquid_i, 0, pular, |j, xj, reach| {
            if (xi - xj).length_squared() < reach * reach {
                f(j);
            }
        });
    }

    /// Reconstrói com as partículas em que `entra` for verdadeiro.
    pub fn build(
        &mut self,
        pos: &[Vec3],
        radius: &[f32],
        lv: Levels,
        planar: bool,
        entra: impl Fn(usize) -> bool,
    ) {
        self.levels = lv;
        self.planar = planar;
        self.donos.clear();
        let mut ids = std::mem::take(&mut self.ids_buf);
        ids.clear();
        ids.extend((0..pos.len() as u32).filter(|&i| entra(i as usize)));
        self.faixa = [([i32::MAX; 3], [i32::MIN; 3]); MAX_LEVELS];
        self.quantas = [0; MAX_LEVELS];
        let table = table_size_for(ids.len());
        self.mask = table - 1;
        self.cells.clear();
        self.cells.resize(pos.len(), NO_LEVEL_CELL);
        self.cell_start.clear();
        self.cell_start.resize(table as usize + 1, 0);
        // célula e balde de cada partícula (em paralelo se forem muitas; mesmo resultado)
        let mut cellv = std::mem::take(&mut self.cell_buf);
        cellv.clear();
        cellv.resize(ids.len(), NO_LEVEL_CELL);
        let mut bucket = std::mem::take(&mut self.bucket_buf);
        bucket.clear();
        bucket.resize(ids.len(), 0);
        let mask = self.mask;
        let one = |((c, b), &i): ((&mut LevelCell, &mut u32), &u32)| {
            let k = i as usize;
            *c = level_cell(pos[k], &lv, lv.level_of(radius[k]));
            *b = hash_level_cell(*c, mask);
        };
        let (cp, bp) = (SlicePtr::new(&mut cellv), SlicePtr::new(&mut bucket));
        super::equipe::cada(ids.len(), super::PAR_LIGHT, 256, |k| {
            // SAFETY: cada índice uma vez.
            unsafe { one(((cp.get(k), bp.get(k)), &ids[k])) }
        });
        for (k, &i) in ids.iter().enumerate() {
            let c = cellv[k];
            self.cells[i as usize] = c;
            let (lo, hi) = &mut self.faixa[c[3] as usize];
            for a in 0..3 {
                lo[a] = lo[a].min(c[a]);
                hi[a] = hi[a].max(c[a]);
            }
            self.quantas[c[3] as usize] += 1;
            self.cell_start[bucket[k] as usize + 1] += 1;
        }
        for k in 1..self.cell_start.len() {
            self.cell_start[k] += self.cell_start[k - 1];
        }
        self.sorted.clear();
        self.sorted.resize(ids.len(), 0);
        self.sorted_cell.clear();
        self.sorted_cell.resize(ids.len(), NO_LEVEL_CELL);
        self.sorted_pos.clear();
        self.sorted_pos.resize(ids.len(), Vec3::ZERO);
        let mut cursor = std::mem::take(&mut self.cursor_buf);
        cursor.clear();
        cursor.extend_from_slice(&self.cell_start[..table as usize]);
        for (k, &i) in ids.iter().enumerate() {
            let b = bucket[k] as usize;
            let s = cursor[b] as usize;
            self.sorted[s] = i;
            self.sorted_cell[s] = cellv[k];
            self.sorted_pos[s] = pos[i as usize];
            cursor[b] += 1;
        }
        self.ids_buf = ids;
        self.cell_buf = cellv;
        self.bucket_buf = bucket;
        self.cursor_buf = cursor;
    }

    /// Partículas da grade na ordem dos baldes.
    pub fn sorted(&self) -> &[u32] {
        &self.sorted
    }

    /// Nível da partícula `i` na última construção (`-1` fora da grade).
    #[inline]
    pub fn level(&self, i: u32) -> i32 {
        self.cells.get(i as usize).map_or(-1, |c| c[3])
    }

    /// Chama `f(j, x_j, alcance)` para as partículas dos níveis `>= from` que podem estar a
    /// menos do alcance de `(xi, ri)`, em ordem fixa: níveis crescentes; em cada nível, as
    /// células do cubo `(2k+1)³` em volta (pulando as mais longe que o alcance) em ordem
    /// `dz, dy, dx`; dentro da célula, por índice. Nos níveis de partículas iguais ou maiores
    /// que `ri` o cubo é 3×3×3 (salvo partícula líquida contra nível sem líquido).
    pub fn for_each_candidate(
        &self,
        xi: Vec3,
        ri: f32,
        liquid_i: bool,
        from: usize,
        f: impl FnMut(u32, Vec3, f32),
    ) {
        self.candidatas(xi, ri, liquid_i, from, SEM_DONO, f);
    }

    /// Como [`Self::for_each_candidate`], pulando os baldes que só têm partículas do dono `pular`.
    pub fn candidatas(
        &self,
        xi: Vec3,
        ri: f32,
        liquid_i: bool,
        from: usize,
        pular: u32,
        mut f: impl FnMut(u32, Vec3, f32),
    ) {
        let pular = if self.donos.is_empty() {
            SEM_DONO
        } else {
            pular
        };
        if self.sorted.is_empty() {
            return;
        }
        let lv = &self.levels;
        for m in from..lv.count as usize {
            if lv.rmax[m] <= 0.0 || self.quantas[m] == 0 {
                continue;
            }
            let cell = lv.cell[m];
            let reach = lv.reach(ri, liquid_i, m);
            // folga contra arredondamento na poda das células
            let reach_p = reach * (1.0 + 1e-5);
            let r2 = reach_p * reach_p;
            let k = ((reach / cell).ceil() as i32).max(1);
            let c = level_cell(xi, lv, m);
            let lo = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * cell;
            let d_lo = (xi - lo).max(Vec3::ZERO);
            let d_hi = ((lo + Vec3::splat(cell)) - xi).max(Vec3::ZERO);
            let axis = |d: i32, a: usize| -> f32 {
                if d < 0 {
                    d_lo[a] + (-d - 1) as f32 * cell
                } else if d > 0 {
                    d_hi[a] + (d - 1) as f32 * cell
                } else {
                    0.0
                }
            };
            // só as células ocupadas do nível
            let (fl, fh) = &self.faixa[m];
            let d0 = |a: usize| (-k).max(fl[a].saturating_sub(c[a]));
            let d1 = |a: usize| k.min(fh[a].saturating_sub(c[a]));
            let (z0, z1) = if self.planar { (0, 0) } else { (d0(2), d1(2)) };
            let (y0, y1, x0, x1) = (d0(1), d1(1), d0(0), d1(0));
            let lado = |a: i32, b: i32| (b as i64 - a as i64 + 1).max(0);
            if lado(x0, x1) * lado(y0, y1) * lado(z0, z1) > 4 * self.sorted.len() as i64 {
                // mais células que partículas: sai mais barato olhar todas (mesmo conjunto)
                for q in 0..self.sorted.len() {
                    let xj = self.sorted_pos[q];
                    if self.sorted_cell[q][3] == m as i32 && (xi - xj).length_squared() < r2 {
                        f(self.sorted[q], xj, reach);
                    }
                }
                continue;
            }
            for dz in z0..=z1 {
                let ez = axis(dz, 2);
                for dy in y0..=y1 {
                    let ey = axis(dy, 1);
                    for dx in x0..=x1 {
                        let ex = axis(dx, 0);
                        if ex * ex + ey * ey + ez * ez >= r2 {
                            continue;
                        }
                        let nc: LevelCell = [c[0] + dx, c[1] + dy, c[2] + dz, m as i32];
                        let b = hash_level_cell(nc, self.mask) as usize;
                        if pular != SEM_DONO && self.donos[b] == pular {
                            continue;
                        }
                        let (s, e) = (self.cell_start[b] as usize, self.cell_start[b + 1] as usize);
                        for q in s..e {
                            if self.sorted_cell[q] == nc {
                                f(self.sorted[q], self.sorted_pos[q], reach);
                            }
                        }
                    }
                }
            }
        }
    }
}
