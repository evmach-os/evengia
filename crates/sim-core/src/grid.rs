//! Grade espacial uniforme para achar vizinhos de forma determinística.
//!
//! A grade é reconstruída a cada subpasso por *counting sort*: cada partícula cai num balde
//! (hash da célula inteira, tabela de tamanho potência de dois); os baldes são contados, somados
//! em prefixo e preenchidos em ordem crescente de índice. O resultado (baldes em ordem de hash,
//! partículas de cada balde em ordem crescente de índice) é exatamente o que o porte GPU produz
//! (contagem por atomics inteiros + ordenação dentro do balde), então a ordem de iteração dos
//! vizinhos é a mesma nos dois lados e não depende de threads.
//!
//! Colisões de hash são filtradas comparando a célula guardada de cada partícula com a célula
//! visitada, de modo que cada vizinho aparece uma única vez.

use glam::Vec3;
use std::sync::OnceLock;

/// Coordenada inteira de célula.
pub type CellCoord = [i32; 3];

/// Marcador de "partícula fora da grade" em [`SpatialGrid::cell_of`].
pub const NO_CELL: CellCoord = [i32::MIN, i32::MIN, i32::MIN];

/// Multiplicadores do hash espacial (Teschner et al. 2003); os mesmos no WGSL.
pub const HASH_PRIMES: [u32; 3] = [73_856_093, 19_349_663, 83_492_791];

/// Tamanho mínimo da tabela de baldes.
pub const MIN_TABLE: u32 = 1024;

/// Tamanho máximo da tabela de baldes.
pub const MAX_TABLE: u32 = 1 << 24;

/// Grade espacial por ordenação de baldes.
///
/// A montagem pode ser adiada ([`SpatialGrid::adiar`]): ela acontece na primeira consulta, de qualquer
/// thread, e nunca se ninguém perguntar.
#[derive(Clone, Debug, Default)]
pub struct SpatialGrid {
    /// Lado da célula, m.
    pub cell: f32,
    inv_cell: f32,
    planar: bool,
    /// Posições e partículas da montagem adiada.
    fonte: (Vec<Vec3>, Vec<u32>),
    adiada: bool,
    /// `Particles::versao` na montagem.
    pub(crate) versao: u64,
    pronta: OnceLock<Baldes>,
    /// Buffers da montagem anterior, reaproveitados.
    sobra: Mutex<Baldes>,
}

/// Dados montados da grade.
#[derive(Clone, Debug, Default)]
struct Baldes {
    mask: u32,
    /// Início de cada balde em `sorted` (tamanho `tabela + 1`).
    cell_start: Vec<u32>,
    /// Partículas ordenadas por (balde, índice).
    sorted: Vec<u32>,
    /// Célula de cada entrada de `sorted` (comparação sequencial na busca).
    sorted_cells: Vec<CellCoord>,
    /// Posição (na construção) de cada entrada de `sorted` (acesso sequencial na busca).
    sorted_pos: Vec<Vec3>,
    /// Célula de cada slot de partícula no momento da construção (`NO_CELL` = fora da grade).
    cells: Vec<CellCoord>,
    /// Buffers de trabalho da construção (reaproveitados).
    bucket_buf: Vec<u32>,
    cursor_buf: Vec<u32>,
    cell_buf: Vec<CellCoord>,
}

/// Trava com estado reconstruível: o envenenamento não importa.
#[derive(Debug, Default)]
struct Mutex<T>(std::sync::Mutex<T>);

impl<T: Default> Clone for Mutex<T> {
    fn clone(&self) -> Self {
        Self::default()
    }
}

/// Célula do ponto `p` para o inverso do lado `inv_cell`.
#[inline]
pub fn cell_coord(p: Vec3, inv_cell: f32) -> CellCoord {
    let f = |v: f32| -> i32 {
        let c = (v * inv_cell).floor();
        c.clamp(-1.0e9, 1.0e9) as i32
    };
    [f(p.x), f(p.y), f(p.z)]
}

/// Balde de uma célula numa tabela de máscara `mask` (tamanho potência de dois menos um).
#[inline]
pub fn hash_cell(c: CellCoord, mask: u32) -> u32 {
    ((c[0] as u32).wrapping_mul(HASH_PRIMES[0])
        ^ (c[1] as u32).wrapping_mul(HASH_PRIMES[1])
        ^ (c[2] as u32).wrapping_mul(HASH_PRIMES[2]))
        & mask
}

/// Tamanho da tabela de baldes para `count` partículas (a potência de dois acima, entre
/// [`MIN_TABLE`] e [`MAX_TABLE`]).
pub fn table_size_for(count: usize) -> u32 {
    let want = (count as u64).clamp(MIN_TABLE as u64, MAX_TABLE as u64);
    (want as u32).next_power_of_two().min(MAX_TABLE)
}

impl SpatialGrid {
    /// Nova grade com o lado de célula dado.
    pub fn new(cell: f32) -> Self {
        let cell = cell.max(1e-4);
        Self {
            cell,
            inv_cell: 1.0 / cell,
            ..Self::default()
        }
    }

    /// Troca o lado da célula (a grade precisa ser reconstruída depois).
    pub fn set_cell(&mut self, cell: f32) {
        self.cell = cell.max(1e-4);
        self.inv_cell = 1.0 / self.cell;
    }

    /// Modo plano (2D): a busca de vizinhos visita só as 9 células do plano.
    pub fn set_planar(&mut self, planar: bool) {
        self.planar = planar;
    }

    /// Está em modo plano.
    pub fn planar(&self) -> bool {
        self.planar
    }

    /// Inverso do lado da célula.
    pub fn inv_cell(&self) -> f32 {
        self.inv_cell
    }

    /// Reconstrói a grade com as partículas `ids` (em ordem crescente) nas posições `pos`.
    pub fn build(&mut self, pos: &[Vec3], ids: impl Iterator<Item = u32>) {
        self.reciclar();
        self.fonte.1.clear();
        self.fonte.1.extend(ids);
        self.adiada = false;
        let mut b = std::mem::take(&mut *self.sobra.0.lock().unwrap_or_else(|e| e.into_inner()));
        b.montar(pos, &self.fonte.1, self.inv_cell);
        let _ = self.pronta.set(b);
    }

    /// Guarda as posições e quem entra na grade; a montagem fica para a primeira consulta.
    pub fn adiar(&mut self, pos: &[Vec3], entra: impl Iterator<Item = bool>) {
        self.reciclar();
        self.fonte.0.clear();
        self.fonte.0.extend_from_slice(pos);
        self.fonte.1.clear();
        let ids = entra.enumerate().filter(|e| e.1).map(|e| e.0 as u32);
        self.fonte.1.extend(ids);
        self.adiada = true;
    }

    fn reciclar(&mut self) {
        if self.inv_cell <= 0.0 || !self.inv_cell.is_finite() {
            self.set_cell(self.cell);
        }
        if let Some(b) = self.pronta.take() {
            *self.sobra.0.get_mut().unwrap_or_else(|e| e.into_inner()) = b;
        }
    }

    /// Dados montados (monta agora se a montagem foi adiada).
    #[inline]
    fn d(&self) -> &Baldes {
        if self.pronta.get().is_none() {
            self.montar_agora();
        }
        self.pronta.get_or_init(Baldes::default)
    }

    /// Monta a grade adiada. Quem vai consultar de dentro de um laço paralelo chama antes dele, senão cada thread monta
    /// a sua.
    ///
    /// A montagem usa o rayon e por isso fica fora da trava do `OnceLock`: esperando por ela com a trava na mão, uma
    /// thread do rayon pegaria outro pedaço do laço que consulta a grade, pediria a mesma trava e pararia para sempre,
    /// com todas as outras atrás.
    #[cold]
    pub(crate) fn montar_agora(&self) {
        if self.pronta.get().is_none() {
            let mut b =
                std::mem::take(&mut *self.sobra.0.lock().unwrap_or_else(|e| e.into_inner()));
            let ids: &[u32] = if self.adiada { &self.fonte.1 } else { &[] };
            b.montar(&self.fonte.0, ids, self.inv_cell);
            // duas threads que chegaram juntas montaram a mesma grade: fica a primeira
            let _ = self.pronta.set(b);
        }
    }

    /// Célula guardada da partícula `i` na última construção (`NO_CELL` se ficou fora).
    #[inline]
    pub fn cell_of(&self, i: u32) -> CellCoord {
        self.d().cells.get(i as usize).copied().unwrap_or(NO_CELL)
    }

    /// A partícula `i` entrou na última construção.
    #[inline]
    pub fn contains(&self, i: u32) -> bool {
        self.cell_of(i) != NO_CELL
    }

    /// Chama `f(j)` para cada partícula nas 27 (3D) ou 9 (2D) células em volta de `p`, em ordem
    /// fixa: `dz`, depois `dy`, depois `dx` de -1 a 1; dentro da célula, índice crescente.
    #[inline]
    pub fn for_each_near(&self, p: Vec3, f: impl FnMut(u32)) {
        self.for_each_near_cell(cell_coord(p, self.inv_cell), f);
    }

    /// Como [`Self::for_each_near`], a partir de uma célula.
    #[inline]
    pub fn for_each_near_cell(&self, c: CellCoord, mut f: impl FnMut(u32)) {
        if self.is_empty() {
            return;
        }
        let zr = if self.planar { 0 } else { 1 };
        for dz in -zr..=zr {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nc = [c[0] + dx, c[1] + dy, c[2] + dz];
                    self.for_each_in_cell(nc, &mut f);
                }
            }
        }
    }

    /// Chama `f(j)` para cada partícula exatamente na célula `c`, em ordem crescente.
    #[inline]
    pub fn for_each_in_cell(&self, c: CellCoord, f: &mut impl FnMut(u32)) {
        let g = self.d();
        let b = hash_cell(c, g.mask) as usize;
        let (s, e) = (g.cell_start[b] as usize, g.cell_start[b + 1] as usize);
        for k in s..e {
            if g.sorted_cells[k] == c {
                f(g.sorted[k]);
            }
        }
    }

    /// Quantidade de entradas.
    pub fn len(&self) -> usize {
        self.fonte.1.len()
    }

    /// Sem entradas.
    pub fn is_empty(&self) -> bool {
        self.fonte.1.is_empty()
    }

    /// Tamanho da tabela de baldes.
    pub fn table_size(&self) -> u32 {
        self.d().mask + 1
    }

    /// Partículas ordenadas por (balde, índice) — mesma ordem do porte GPU.
    pub fn sorted(&self) -> &[u32] {
        &self.d().sorted
    }

    /// Início de cada balde em [`Self::sorted`] (tamanho `tabela + 1`).
    pub fn bucket_starts(&self) -> &[u32] {
        &self.d().cell_start
    }
}

impl SpatialGrid {
    /// Chama `f(j, x_j)` para cada partícula nas células vizinhas de `c` (mesma ordem de
    /// [`SpatialGrid::for_each_near_cell`]), com a posição guardada na construção (acesso
    /// sequencial à memória).
    #[inline]
    pub fn for_each_near_cell_pos(&self, c: CellCoord, mut f: impl FnMut(u32, Vec3)) {
        if self.is_empty() {
            return;
        }
        let g = self.d();
        let zr = if self.planar { 0 } else { 1 };
        for dz in -zr..=zr {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let nc = [c[0] + dx, c[1] + dy, c[2] + dz];
                    let b = hash_cell(nc, g.mask) as usize;
                    let (s, e) = (g.cell_start[b] as usize, g.cell_start[b + 1] as usize);
                    for k in s..e {
                        if g.sorted_cells[k] == nc {
                            f(g.sorted[k], g.sorted_pos[k]);
                        }
                    }
                }
            }
        }
    }
}

impl SpatialGrid {
    /// Como [`SpatialGrid::for_each_near_cell_pos`], pulando as células vizinhas cuja caixa
    /// fica a mais de `reach` de `p` (nenhuma partícula delas pode estar a menos de `reach`).
    /// `p` deve estar na célula `c`. A ordem das partículas visitadas é a mesma.
    #[inline]
    pub fn for_each_within_reach(
        &self,
        p: Vec3,
        c: CellCoord,
        reach: f32,
        mut f: impl FnMut(u32, Vec3),
    ) {
        if self.is_empty() {
            return;
        }
        let r2 = reach * reach;
        // distância de `p` às faces da própria célula, por eixo e lado
        let lo = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.cell;
        let d_lo = p - lo;
        let d_hi = (lo + Vec3::splat(self.cell)) - p;
        let axis = |d: i32, a: usize| -> f32 {
            match d {
                -1 => d_lo[a].max(0.0),
                1 => d_hi[a].max(0.0),
                _ => 0.0,
            }
        };
        let g = self.d();
        let zr = if self.planar { 0 } else { 1 };
        for dz in -zr..=zr {
            let ez = axis(dz, 2);
            for dy in -1..=1 {
                let ey = axis(dy, 1);
                for dx in -1..=1 {
                    let ex = axis(dx, 0);
                    if ex * ex + ey * ey + ez * ez >= r2 {
                        continue;
                    }
                    let nc = [c[0] + dx, c[1] + dy, c[2] + dz];
                    let b = hash_cell(nc, g.mask) as usize;
                    let (s, e) = (g.cell_start[b] as usize, g.cell_start[b + 1] as usize);
                    for k in s..e {
                        if g.sorted_cells[k] == nc {
                            f(g.sorted[k], g.sorted_pos[k]);
                        }
                    }
                }
            }
        }
    }
}

impl Baldes {
    fn montar(&mut self, pos: &[Vec3], ids: &[u32], inv: f32) {
        let table = table_size_for(ids.len());
        self.mask = table - 1;
        self.cells.clear();
        self.cells.resize(pos.len(), NO_CELL);
        self.cell_start.clear();
        self.cell_start.resize(table as usize + 1, 0);
        // célula e balde de cada partícula (em paralelo se forem muitas; mesmo resultado)
        self.cell_buf.clear();
        self.cell_buf.resize(ids.len(), NO_CELL);
        self.bucket_buf.clear();
        self.bucket_buf.resize(ids.len(), 0);
        let mask = self.mask;
        let one = |((c, b), &i): ((&mut CellCoord, &mut u32), &u32)| {
            *c = cell_coord(pos[i as usize], inv);
            *b = hash_cell(*c, mask);
        };
        if ids.len() >= 4096 {
            use rayon::prelude::*;
            self.cell_buf
                .par_iter_mut()
                .zip(self.bucket_buf.par_iter_mut())
                .zip(ids.par_iter())
                .with_min_len(1024)
                .for_each(one);
        } else {
            self.cell_buf
                .iter_mut()
                .zip(self.bucket_buf.iter_mut())
                .zip(ids.iter())
                .for_each(one);
        }
        for (k, &i) in ids.iter().enumerate() {
            self.cells[i as usize] = self.cell_buf[k];
            self.cell_start[self.bucket_buf[k] as usize + 1] += 1;
        }
        // soma de prefixo (exclusiva) → início de cada balde
        for k in 1..self.cell_start.len() {
            self.cell_start[k] += self.cell_start[k - 1];
        }
        // espalhamento em ordem crescente de índice (ordem dentro do balde = índice)
        self.sorted.clear();
        self.sorted.resize(ids.len(), 0);
        self.sorted_cells.clear();
        self.sorted_cells.resize(ids.len(), NO_CELL);
        self.sorted_pos.clear();
        self.sorted_pos.resize(ids.len(), Vec3::ZERO);
        self.cursor_buf.clear();
        self.cursor_buf
            .extend_from_slice(&self.cell_start[..table as usize]);
        for (k, &i) in ids.iter().enumerate() {
            let c = &mut self.cursor_buf[self.bucket_buf[k] as usize];
            let s = *c as usize;
            *c += 1;
            self.sorted[s] = i;
            self.sorted_cells[s] = self.cell_buf[k];
            self.sorted_pos[s] = pos[i as usize];
        }
    }
}
