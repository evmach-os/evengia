//! [`NavWorld`]: campos de navegação por região, construídos do terreno (colisores estáticos) e
//! das partículas do `Sim`, com custo por material e estado avaliado para cada perfil de agente.

use crate::cell::{CellFlags, NavCell};
use crate::column::{self, ColumnScratch, Interval, PInfo, PKind};
use crate::config::NavConfig;
use crate::costs::{CustosResolvidos, TabelaCustos};
use crate::error::NavError;
use crate::graph::NodeRef;
use crate::profile::AgentProfile;
use crate::regions::{FonteResumo, GrafoRegioes, ResumoNavRegiao};
use crate::tile::{ColRect, NO_SLOT, NavTile, TileBins};
use crate::update::collider_bounds;
use materials::MaterialRegistry;
use sim_core::{Aabb, Collider, Dim, MaterialId, ParticleFlags, Phase, Sim, StaticCollider, Vec3};
use sim_lod::{RegionCoord, RegionGrid, RegionLayout};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

/// Água que existe na definição da cena, haja partículas dela ou não: um rio longe do jogador.
#[derive(Clone)]
pub struct AguaDefinida {
    /// Muda quando a definição muda.
    pub chave: u64,
    /// Até onde ela vai (só a horizontal conta).
    pub caixa: Aabb,
    /// Material.
    pub material: MaterialId,
    /// Altura da superfície em (x, z), se há água ali.
    pub nivel: Arc<dyn Fn(f32, f32) -> Option<f32> + Send + Sync>,
}

impl std::fmt::Debug for AguaDefinida {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AguaDefinida")
            .field("chave", &self.chave)
            .field("caixa", &self.caixa)
            .finish()
    }
}

/// Relatório de construção ou atualização do campo de navegação.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelatorioNav {
    /// Regiões (tiles) tocadas, em ordem.
    pub regioes: Vec<RegionCoord>,
    /// Colunas reconstruídas.
    pub colunas: usize,
    /// Colunas cujo conteúdo físico mudou.
    pub colunas_alteradas: usize,
    /// Células nas colunas alteradas (depois da mudança).
    pub celulas_alteradas: usize,
    /// Caixas das áreas alteradas (uma por região), no mundo.
    pub areas_alteradas: Vec<Aabb>,
    /// Partículas examinadas.
    pub particulas: usize,
    /// Tempo gasto, ms.
    pub tempo_ms: f64,
    /// A varredura automática parou pelo orçamento e continua na próxima chamada.
    pub pendente: bool,
}

impl RelatorioNav {
    pub(crate) fn juntar(&mut self, o: RelatorioNav) {
        for r in o.regioes {
            if !self.regioes.contains(&r) {
                self.regioes.push(r);
            }
        }
        self.regioes.sort();
        self.colunas += o.colunas;
        self.colunas_alteradas += o.colunas_alteradas;
        self.celulas_alteradas += o.celulas_alteradas;
        self.areas_alteradas.extend(o.areas_alteradas);
        self.particulas = self.particulas.max(o.particulas);
        self.pendente |= o.pendente;
    }
}

/// Trabalho de reconstrução num tile: retângulo de colunas globais e se os intervalos dos
/// colisores também precisam ser recalculados.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Trabalho {
    pub slot: u32,
    pub rect: ColRect,
    pub colisores: bool,
}

/// Mundo de navegação: tiles alinhados às regiões de um [`RegionGrid`] (2D: faixas em X; 3D:
/// colunas em X e Z), cada um com colunas de células em camadas, e o grafo de regiões para o
/// nível agregado.
#[derive(Clone, Debug)]
pub struct NavWorld {
    pub(crate) grid: RegionGrid,
    pub(crate) dim: Dim,
    pub(crate) config: NavConfig,
    pub(crate) cell: f32,
    pub(crate) n: u32,
    pub(crate) custos: CustosResolvidos,
    /// Compartilhados entre cópias: copiar o mundo de navegação para uma tarefa só duplica os
    /// tiles que ela mudar.
    pub(crate) tiles: Vec<Option<Arc<NavTile>>>,
    livres: Vec<u32>,
    pub(crate) indice: BTreeMap<RegionCoord, u32>,
    pub(crate) colisores: Arc<Vec<StaticCollider>>,
    /// Os colisores com lado, achados por posição.
    pub(crate) obstaculos: Arc<crate::folga::Obstaculos>,
    /// Selo da geometria ao alcance de cada tile, por slot (ver [`crate::memoria`]).
    pub(crate) selos: Vec<u64>,
    pub(crate) memoria: crate::memoria::Memoria,
    pub(crate) sujo: BTreeMap<RegionCoord, ColRect>,
    /// Áreas em que um colisor mudou, ainda não relatadas.
    pub(crate) mudancas: Vec<Aabb>,
    pub(crate) cursor: Option<RegionCoord>,
    pub(crate) aguas: Vec<AguaDefinida>,
    pub(crate) revisao: u64,
    pub(crate) regioes: GrafoRegioes,
}

impl NavWorld {
    /// Mundo vazio sobre a grade de regiões dada. `Strip` → navegação 2D (plano XY, X
    /// horizontal); `Columns` → 3D (grade 2,5D em camadas sobre o terreno).
    pub fn new(
        grid: RegionGrid,
        config: NavConfig,
        tabela: &TabelaCustos,
        registry: &MaterialRegistry,
    ) -> Result<Self, NavError> {
        let dim = match grid.layout {
            RegionLayout::Strip => Dim::D2,
            RegionLayout::Columns => Dim::D3,
            RegionLayout::Cells => {
                return Err(NavError::LayoutNaoSuportado(
                    "Cells (use Columns em 3D: a grade é 2,5D em camadas)".into(),
                ));
            }
        };
        if !(config.celula.is_finite() && config.celula > 1e-3) {
            return Err(NavError::Configuracao(format!(
                "célula deve ser positiva (veio {})",
                config.celula
            )));
        }
        if !(config.vao_minimo.is_finite() && config.vao_minimo >= 0.0) {
            return Err(NavError::Configuracao("vao_minimo deve ser >= 0".into()));
        }
        let n = (grid.size / config.celula).round().max(1.0) as u32;
        if n > 4096 {
            return Err(NavError::Configuracao(format!(
                "{n} células por lado de região: aumente a célula ou diminua a região"
            )));
        }
        let cell = grid.size / n as f32;
        let regioes = GrafoRegioes::new(grid.clone());
        Ok(Self {
            grid,
            dim,
            config,
            cell,
            n,
            custos: tabela.resolver(registry),
            tiles: Vec::new(),
            livres: Vec::new(),
            indice: BTreeMap::new(),
            colisores: Arc::default(),
            obstaculos: Arc::default(),
            selos: Vec::new(),
            memoria: Default::default(),
            sujo: BTreeMap::new(),
            mudancas: Vec::new(),
            cursor: None,
            aguas: Vec::new(),
            revisao: 0,
            regioes,
        })
    }

    /// Mundo com a grade adequada à simulação (2D → faixas; 3D → colunas) e regiões de
    /// `tamanho_regiao` metros.
    pub fn for_sim(
        sim: &Sim,
        tamanho_regiao: f32,
        mut config: NavConfig,
        tabela: &TabelaCustos,
        registry: &MaterialRegistry,
    ) -> Result<Self, NavError> {
        config.plane_z = sim.config.plane_z;
        Self::new(
            RegionGrid::for_dim(sim.config.dim, tamanho_regiao),
            config,
            tabela,
            registry,
        )
    }

    // ------------------------------------------------------------------ acesso

    /// Grade de regiões.
    pub fn grid(&self) -> &RegionGrid {
        &self.grid
    }

    /// 2D ou 3D.
    pub fn dim(&self) -> Dim {
        self.dim
    }

    /// Lado efetivo da célula, m.
    pub fn celula(&self) -> f32 {
        self.cell
    }

    /// Colunas por lado de região.
    pub fn colunas_por_regiao(&self) -> u32 {
        self.n
    }

    /// Configuração.
    pub fn config(&self) -> &NavConfig {
        &self.config
    }

    /// Configuração mutável (limiares de custo valem na próxima busca; os de construção, na
    /// próxima reconstrução).
    pub fn config_mut(&mut self) -> &mut NavConfig {
        &mut self.config
    }

    /// Custos resolvidos.
    pub fn custos(&self) -> &CustosResolvidos {
        &self.custos
    }

    /// Troca a tabela de custos e marca tudo para reconstruir (o fogo por material é gravado
    /// nas células).
    pub fn set_tabela(&mut self, tabela: &TabelaCustos, registry: &MaterialRegistry) {
        self.custos = tabela.resolver(registry);
        let coords: Vec<RegionCoord> = self.indice.keys().copied().collect();
        for c in coords {
            let b = self.grid.bounds(c);
            self.mark_dirty(b);
        }
        self.revisao += 1;
    }

    /// Revisão do campo (aumenta a cada mudança; caminhos e campos de fluxo antigos podem estar
    /// desatualizados).
    pub fn revisao(&self) -> u64 {
        self.revisao
    }

    /// Regiões com campo de células carregado, em ordem.
    pub fn regioes(&self) -> Vec<RegionCoord> {
        self.indice.keys().copied().collect()
    }

    /// A região tem campo de células.
    pub fn tem_regiao(&self, c: RegionCoord) -> bool {
        self.indice.contains_key(&self.tile_coord(c))
    }

    /// Total de células (pisos) carregadas.
    pub fn quantidade_celulas(&self) -> usize {
        self.tiles.iter().flatten().map(|t| t.cells.len()).sum()
    }

    /// Grafo de regiões (nível agregado).
    pub fn grafo_regioes(&self) -> &GrafoRegioes {
        &self.regioes
    }

    /// Grafo de regiões mutável.
    pub fn grafo_regioes_mut(&mut self) -> &mut GrafoRegioes {
        &mut self.regioes
    }

    /// Células (pisos) da coluna que contém o ponto, de baixo para cima.
    pub fn celulas_em(&self, p: Vec3) -> Vec<NavCell> {
        let (gx, gz) = self.col_of_point(p);
        match self.find_col(gx, gz) {
            Some((s, c)) => self.tile(s).col_cells(c).to_vec(),
            None => Vec::new(),
        }
    }

    /// Célula sob o ponto (o piso mais alto até meio metro acima dos pés).
    pub fn celula_em(&self, p: Vec3) -> Option<NavCell> {
        self.locate_raw(p).map(|n| *self.node_cell(n))
    }

    /// Multiplicador de custo da célula sob o ponto para o perfil (`None` = bloqueada).
    pub fn custo_em(&self, p: Vec3, perfil: &AgentProfile) -> Option<f32> {
        let n = self.locate_raw(p)?;
        let c = self.node_cell(n);
        let m = self.custo_celula(c, perfil)?;
        let (gx, gz) = self.node_col(n);
        self.encaixe(n.slot, gx, gz, c, perfil).map(|_| m)
    }

    /// Troca a água de definição e marca para refazer onde ela mudou.
    pub fn definir_aguas(&mut self, aguas: Vec<AguaDefinida>) {
        let muda = |a: &[AguaDefinida], b: &[AguaDefinida]| -> Vec<Aabb> {
            (a.iter())
                .filter(|x| !b.iter().any(|y| y.chave == x.chave))
                .map(|x| x.caixa)
                .collect()
        };
        let areas = [muda(&self.aguas, &aguas), muda(&aguas, &self.aguas)].concat();
        self.aguas = aguas;
        for a in areas {
            self.mark_dirty(a);
        }
    }

    /// Há, nas regiões carregadas, água que o perfil não atravessa a vau.
    pub fn tem_agua_funda(&self, p: &AgentProfile) -> bool {
        (self.tiles.iter().flatten()).any(|t| t.agua_max > p.profundidade_vau)
    }

    // ------------------------------------------------------------------ geometria

    pub(crate) fn tile_coord(&self, c: RegionCoord) -> RegionCoord {
        match self.dim {
            Dim::D2 => RegionCoord::new(c.x, 0, 0),
            Dim::D3 => RegionCoord::new(c.x, 0, c.z),
        }
    }

    pub(crate) fn three_d(&self) -> bool {
        self.dim == Dim::D3
    }

    /// Coluna global do ponto.
    pub(crate) fn col_of_point(&self, p: Vec3) -> (i32, i32) {
        let gx = ((p.x - self.grid.origin.x) / self.cell).floor() as i32;
        let gz = if self.three_d() {
            ((p.z - self.grid.origin.z) / self.cell).floor() as i32
        } else {
            0
        };
        (gx, gz)
    }

    /// Centro (x, z) da coluna global.
    pub(crate) fn col_center(&self, gx: i32, gz: i32) -> (f32, f32) {
        let x = self.grid.origin.x + (gx as f32 + 0.5) * self.cell;
        let z = if self.three_d() {
            self.grid.origin.z + (gz as f32 + 0.5) * self.cell
        } else {
            self.config.plane_z
        };
        (x, z)
    }

    /// Região da coluna global.
    pub(crate) fn tile_of_col(&self, gx: i32, gz: i32) -> RegionCoord {
        let n = self.n as i32;
        if self.three_d() {
            RegionCoord::new(gx.div_euclid(n), 0, gz.div_euclid(n))
        } else {
            RegionCoord::new(gx.div_euclid(n), 0, 0)
        }
    }

    /// Retângulo de colunas globais de uma caixa do mundo.
    pub(crate) fn rect_of_aabb(&self, b: &Aabb) -> ColRect {
        let o = self.grid.origin;
        let fx = |v: f32| ((v - o.x) / self.cell).floor().clamp(-1e9, 1e9) as i32;
        let fz = |v: f32| ((v - o.z) / self.cell).floor().clamp(-1e9, 1e9) as i32;
        if self.three_d() {
            ColRect {
                x0: fx(b.min.x),
                z0: fz(b.min.z),
                x1: fx(b.max.x) + 1,
                z1: fz(b.max.z) + 1,
            }
        } else {
            ColRect {
                x0: fx(b.min.x),
                z0: 0,
                x1: fx(b.max.x) + 1,
                z1: 1,
            }
        }
    }

    /// Retângulo de colunas de um tile.
    pub(crate) fn tile_rect(&self, t: &NavTile) -> ColRect {
        ColRect {
            x0: t.gx0,
            z0: t.gz0,
            x1: t.gx0 + t.nx as i32,
            z1: t.gz0 + t.nz as i32,
        }
    }

    /// Caixa do mundo de um retângulo de colunas.
    pub(crate) fn aabb_of_rect(&self, r: &ColRect, y0: f32, y1: f32) -> Aabb {
        let o = self.grid.origin;
        let (z0, z1) = if self.three_d() {
            (o.z + r.z0 as f32 * self.cell, o.z + r.z1 as f32 * self.cell)
        } else {
            (self.config.plane_z, self.config.plane_z)
        };
        Aabb::new(
            Vec3::new(o.x + r.x0 as f32 * self.cell, y0, z0),
            Vec3::new(o.x + r.x1 as f32 * self.cell, y1, z1),
        )
    }

    pub(crate) fn tile(&self, slot: u32) -> &NavTile {
        self.tiles[slot as usize]
            .as_ref()
            .expect("slot de tile válido")
    }

    pub(crate) fn tile_mut(&mut self, slot: u32) -> &mut NavTile {
        self.tiles[slot as usize]
            .as_mut()
            .map(Arc::make_mut)
            .expect("slot de tile válido")
    }

    pub(crate) fn slot_of(&self, c: RegionCoord) -> Option<u32> {
        self.indice.get(&self.tile_coord(c)).copied()
    }

    /// (slot, coluna local) da coluna global.
    pub(crate) fn find_col(&self, gx: i32, gz: i32) -> Option<(u32, u32)> {
        if !self.three_d() && gz != 0 {
            return None;
        }
        let s = *self.indice.get(&self.tile_of_col(gx, gz))?;
        let c = self.tile(s).local(gx, gz)?;
        Some((s, c))
    }

    /// Como [`Self::find_col`], partindo do tile `slot` (usa o cache de vizinhos).
    pub(crate) fn find_col_from(&self, slot: u32, gx: i32, gz: i32) -> Option<(u32, u32)> {
        let t = self.tile(slot);
        if let Some(c) = t.local(gx, gz) {
            return Some((slot, c));
        }
        if !self.three_d() && gz != 0 {
            return None;
        }
        let n = self.n as i32;
        let dx = (gx - t.gx0).div_euclid(n);
        let dz = (gz - t.gz0).div_euclid(n);
        if (-1..=1).contains(&dx) && (-1..=1).contains(&dz) {
            let s = t.viz[((dz + 1) * 3 + dx + 1) as usize];
            if s == NO_SLOT {
                return None;
            }
            return self.tile(s).local(gx, gz).map(|c| (s, c));
        }
        self.find_col(gx, gz)
    }

    /// Células de uma coluna global a partir de um tile.
    pub(crate) fn col_cells_from(
        &self,
        slot: u32,
        gx: i32,
        gz: i32,
    ) -> Option<(u32, u32, &[NavCell])> {
        let (s, c) = self.find_col_from(slot, gx, gz)?;
        let t = self.tile(s);
        Some((s, t.col_start[c as usize], t.col_cells(c)))
    }

    pub(crate) fn node_cell(&self, n: NodeRef) -> &NavCell {
        &self.tile(n.slot).cells[n.cell as usize]
    }

    pub(crate) fn node_col(&self, n: NodeRef) -> (i32, i32) {
        let t = self.tile(n.slot);
        t.global(t.cell_col[n.cell as usize])
    }

    /// A coluna do nó tem um piso só.
    pub(crate) fn col_unica(&self, n: NodeRef) -> bool {
        let t = self.tile(n.slot);
        t.col_range(t.cell_col[n.cell as usize]).len() == 1
    }

    /// Posição (pés) do nó: centro da coluna na altura do piso.
    pub(crate) fn node_pos(&self, n: NodeRef) -> Vec3 {
        let (gx, gz) = self.node_col(n);
        let (x, z) = self.col_center(gx, gz);
        Vec3::new(x, self.node_cell(n).piso, z)
    }

    /// Nó sob o ponto: o piso mais alto até meio metro acima dos pés; se o ponto está abaixo
    /// de todos, o mais baixo.
    pub(crate) fn locate_raw(&self, p: Vec3) -> Option<NodeRef> {
        let (gx, gz) = self.col_of_point(p);
        let (s, c) = self.find_col(gx, gz)?;
        let t = self.tile(s);
        let r = t.col_range(c);
        if r.is_empty() {
            return None;
        }
        let mut best = None;
        for k in r.clone() {
            if t.cells[k].piso <= p.y + 0.5 {
                best = Some(k);
            }
        }
        let k = best.unwrap_or(r.start);
        Some(NodeRef {
            slot: s,
            cell: k as u32,
        })
    }

    // ------------------------------------------------------------------ custos

    /// Multiplicador de custo por metro da célula para o perfil (≥ 1), ou `None` se ela é
    /// intransponível (vão baixo, encosta íngreme, material bloqueante, líquido letal ou fundo
    /// demais). Não inclui a folga lateral do raio (ver [`Self::custo_em`]).
    pub fn custo_celula(&self, c: &NavCell, p: &AgentProfile) -> Option<f32> {
        let cfg = &self.config;
        if c.teto - c.piso < p.altura {
            return None;
        }
        let imax = p.inclinacao_max.max(1e-3);
        if c.inclinacao > imax + 1e-4 {
            return None;
        }
        let mc = self.custos.get(c.material);
        if mc.bloqueia || mc.letal {
            return None;
        }
        let mut m = mc.multiplicador_efetivo();
        let t = (c.inclinacao / imax).min(1.0);
        m *= 1.0 + cfg.custo_inclinacao * t * t;
        if c.agua > cfg.agua_minima {
            let lc = self.custos.get(c.liquido);
            if lc.letal || lc.bloqueia {
                return None;
            }
            let lm = lc.multiplicador_efetivo();
            if c.agua > p.profundidade_vau {
                if lc.nadavel && p.nada {
                    m = m.max(lm) * cfg.custo_nado.max(1.0);
                } else {
                    return None;
                }
            } else {
                m = m.max(lm) * (1.0 + c.agua / p.profundidade_vau.max(0.05));
            }
        }
        if c.flags.contains(CellFlags::FOGO) && p.tolerancia_calor < 400.0
            || c.calor > p.tolerancia_calor
        {
            m += cfg.custo_fogo;
        } else if c.flags.contains(CellFlags::FOGO_PROXIMO) && p.tolerancia_calor < 400.0
            || c.calor_proximo > p.tolerancia_calor
        {
            m += cfg.custo_vizinhanca_fogo;
        }
        if c.calor_gas > p.tolerancia_calor.max(cfg.limiar_gas_quente) {
            m += cfg.custo_gas_quente;
        }
        Some(m)
    }

    /// A coluna obstrui o corpo de quem está num piso de altura `h` (há sólido entre o degrau e a
    /// cabeça).
    pub(crate) fn obstrui(cells: &[NavCell], h: f32, p: &AgentProfile) -> bool {
        let lo = h + p.altura_passo;
        let hi = h + p.altura;
        cells.iter().any(|c| c.base < hi && c.piso > lo)
    }

    /// Folga lateral no modo 2D: nenhuma coluna a menos de `raio` do centro obstrui o corpo.
    pub(crate) fn livre(&self, slot: u32, gx: i32, gz: i32, h: f32, p: &AgentProfile) -> bool {
        let rc = p.raio / self.cell;
        let k = (rc - 0.5).ceil() as i32;
        if k <= 0 {
            return true;
        }
        let kz = if self.three_d() { k } else { 0 };
        let r2 = rc * rc;
        for dz in -kz..=kz {
            for dx in -k..=k {
                if dx == 0 && dz == 0 {
                    continue;
                }
                let ex = (dx.abs() as f32 - 0.5).max(0.0);
                let ez = (dz.abs() as f32 - 0.5).max(0.0);
                if ex * ex + ez * ez > r2 {
                    continue;
                }
                if let Some((_, _, cells)) = self.col_cells_from(slot, gx + dx, gz + dz)
                    && Self::obstrui(cells, h, p)
                {
                    return false;
                }
            }
        }
        true
    }

    // ------------------------------------------------------------------ tiles

    fn insert_tile(&mut self, c: RegionCoord) -> u32 {
        let c = self.tile_coord(c);
        if let Some(s) = self.indice.get(&c) {
            return *s;
        }
        let n = self.n;
        let (gx0, gz0, nz) = if self.three_d() {
            (c.x * n as i32, c.z * n as i32, n)
        } else {
            (c.x * n as i32, 0, 1)
        };
        let t = NavTile::new(c, gx0, gz0, n, nz);
        let slot = match self.livres.pop() {
            Some(s) => {
                self.tiles[s as usize] = Some(Arc::new(t));
                s
            }
            None => {
                self.tiles.push(Some(Arc::new(t)));
                (self.tiles.len() - 1) as u32
            }
        };
        self.indice.insert(c, slot);
        self.refresh_viz(c);
        self.esquecer_folgas(self.tile_rect(self.tile(slot)));
        slot
    }

    /// Remove o campo de células de uma região (ela volta a ser vista só pelo grafo agregado).
    pub fn remove_region(&mut self, c: RegionCoord) -> bool {
        let c = self.tile_coord(c);
        let Some(slot) = self.indice.remove(&c) else {
            return false;
        };
        let rect = self.tile_rect(self.tile(slot));
        self.esquecer_folgas(rect);
        self.tiles[slot as usize] = None;
        self.livres.push(slot);
        self.sujo.remove(&c);
        self.refresh_viz(c);
        self.regioes.remover_celulas(c);
        self.revisao += 1;
        true
    }

    /// Atualiza o cache de vizinhos da região e das 8 em volta.
    fn refresh_viz(&mut self, c: RegionCoord) {
        let zr = if self.three_d() { 1 } else { 0 };
        for dz in -zr..=zr {
            for dx in -1..=1 {
                let k = RegionCoord::new(c.x + dx, 0, c.z + dz);
                let Some(&s) = self.indice.get(&k) else {
                    continue;
                };
                let mut viz = [NO_SLOT; 9];
                for ez in -1..=1i32 {
                    for ex in -1..=1i32 {
                        let q = RegionCoord::new(k.x + ex, 0, k.z + ez);
                        if let Some(&qs) = self.indice.get(&q) {
                            viz[((ez + 1) * 3 + ex + 1) as usize] = qs;
                        }
                    }
                }
                self.tile_mut(s).viz = viz;
            }
        }
    }

    /// Constrói (ou reconstrói por inteiro) o campo das regiões dadas a partir do `Sim`.
    pub fn build_regions(&mut self, sim: &Sim, regioes: &[RegionCoord]) -> RelatorioNav {
        let t0 = Instant::now();
        self.detect_collider_changes(sim);
        let mut coords: Vec<RegionCoord> = regioes.iter().map(|c| self.tile_coord(*c)).collect();
        coords.sort();
        coords.dedup();
        let mut work = Vec::with_capacity(coords.len());
        for c in coords {
            let slot = self.insert_tile(c);
            let rect = self.tile_rect(self.tile(slot));
            self.sujo.remove(&c);
            work.push(Trabalho {
                slot,
                rect,
                colisores: true,
            });
        }
        let mut rel = self.rebuild(sim, &work, false, None);
        rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
        rel
    }

    /// Constrói as regiões que tocam a caixa.
    pub fn build_area(&mut self, sim: &Sim, area: Aabb) -> RelatorioNav {
        let regs = self.regions_in(&area);
        self.build_regions(sim, &regs)
    }

    /// Regiões (no layout da navegação) que tocam a caixa.
    pub fn regions_in(&self, area: &Aabb) -> Vec<RegionCoord> {
        let r = self.rect_of_aabb(area);
        let n = self.n as i32;
        let mut out = Vec::new();
        let (tz0, tz1) = if self.three_d() {
            (r.z0.div_euclid(n), (r.z1 - 1).div_euclid(n))
        } else {
            (0, 0)
        };
        for tz in tz0..=tz1 {
            for tx in r.x0.div_euclid(n)..=(r.x1 - 1).div_euclid(n) {
                out.push(RegionCoord::new(tx, 0, tz));
            }
        }
        out
    }

    /// Papel de uma partícula na navegação (ou `None` se é ignorada).
    fn classify(&self, sim: &Sim, i: usize) -> Option<PInfo> {
        let p = &sim.particles;
        let f = p.flags[i];
        if f.contains(ParticleFlags::DEAD) || f.contains(ParticleFlags::NO_COLLIDE) {
            return None;
        }
        if !self.config.ignorar_corpos.is_empty()
            && p.body[i].is_some()
            && self.config.ignorar_corpos.contains(&p.body[i])
        {
            return None;
        }
        let mat = p.material[i];
        let kind = match p.phase[i] {
            // granular encharcado (lama) escoa: atravessa-se a vau, não se pisa em cima
            _ if p.escoa(i as u32) => PKind::Liquido,
            Phase::Liquid => PKind::Liquido,
            Phase::Gas => PKind::Gas,
            Phase::Solid => {
                let w = p.inv_mass[i];
                let pesado = w <= 0.0
                    || 1.0 / w >= self.config.massa_minima_obstaculo
                    || p.body[i].is_some() && self.config.corpos_de_apoio.contains(&p.body[i]);
                if f.contains(ParticleFlags::FIXED)
                    || f.contains(ParticleFlags::KINEMATIC)
                    || pesado
                    || sim.materials.get(mat).granular
                {
                    PKind::Obstaculo
                } else {
                    PKind::Leve
                }
            }
        };
        let pos = p.pos[i];
        Some(PInfo {
            x: pos.x,
            z: pos.z,
            y: pos.y,
            r: p.radius[i],
            kind,
            mat,
            temp: p.temperature[i],
            fire: f.contains(ParticleFlags::BURNING),
        })
    }

    /// Distribui as partículas vivas pelas colunas dos tiles pedidos.
    pub(crate) fn bin_particles(&self, sim: &Sim, slots: &[u32]) -> (Vec<TileBins>, usize) {
        if slots.is_empty() {
            return (Vec::new(), 0);
        }
        let n = self.n as i32;
        let (mut tx0, mut tz0, mut tx1, mut tz1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for &s in slots {
            let c = self.tile(s).coord;
            tx0 = tx0.min(c.x);
            tx1 = tx1.max(c.x);
            tz0 = tz0.min(c.z);
            tz1 = tz1.max(c.z);
        }
        let w = (tx1 - tx0 + 1) as usize;
        let h = (tz1 - tz0 + 1) as usize;
        let mut lookup = vec![0u32; w * h];
        for (k, &s) in slots.iter().enumerate() {
            let c = self.tile(s).coord;
            lookup[(c.z - tz0) as usize * w + (c.x - tx0) as usize] = k as u32 + 1;
        }
        let mut pairs: Vec<Vec<(u32, PInfo)>> = vec![Vec::new(); slots.len()];
        let o = self.grid.origin;
        let inv = 1.0 / self.cell;
        let three = self.three_d();
        let mut examined = 0usize;
        let p = &sim.particles;
        for i in 0..p.len() {
            if p.flags[i].contains(ParticleFlags::DEAD) {
                continue;
            }
            let pos = p.pos[i];
            let re = p.radius[i] * 0.7;
            let gxa = ((pos.x - re - o.x) * inv).floor() as i32;
            let gxb = ((pos.x + re - o.x) * inv).floor() as i32;
            let txa = gxa.div_euclid(n);
            let txb = gxb.div_euclid(n);
            if txb < tx0 || txa > tx1 {
                continue;
            }
            let (gza, gzb) = if three {
                (
                    ((pos.z - re - o.z) * inv).floor() as i32,
                    ((pos.z + re - o.z) * inv).floor() as i32,
                )
            } else {
                (0, 0)
            };
            if three && (gzb.div_euclid(n) < tz0 || gza.div_euclid(n) > tz1) {
                continue;
            }
            let Some(info) = self.classify(sim, i) else {
                continue;
            };
            examined += 1;
            for gz in gza..=gzb {
                let tz = gz.div_euclid(n);
                if tz < tz0 || tz > tz1 {
                    continue;
                }
                for gx in gxa..=gxb {
                    let tx = gx.div_euclid(n);
                    if tx < tx0 || tx > tx1 {
                        continue;
                    }
                    let k = lookup[(tz - tz0) as usize * w + (tx - tx0) as usize];
                    if k == 0 {
                        continue;
                    }
                    let t = self.tile(slots[k as usize - 1]);
                    if let Some(col) = t.local(gx, gz) {
                        pairs[k as usize - 1].push((col, info));
                    }
                }
            }
        }
        let bins = slots
            .iter()
            .zip(pairs.iter())
            .map(|(&s, pr)| TileBins::from_pairs(self.tile(s).ncols(), pr))
            .collect();
        (bins, examined)
    }

    /// Intervalos dos colisores estáticos na coluna global.
    fn collider_ivs(
        &self,
        colliders: &[&StaticCollider],
        gx: i32,
        gz: i32,
        out: &mut Vec<Interval>,
    ) {
        out.clear();
        let (x, z) = self.col_center(gx, gz);
        for c in colliders {
            if let Some((lo, hi)) = column::collider_interval(&c.shape, x, z) {
                out.push(Interval {
                    lo,
                    hi,
                    mat: c.material,
                    terreno: match c.shape {
                        Collider::Heightfield(_) | Collider::Plane { .. } => hi,
                        _ => f32::NEG_INFINITY,
                    },
                });
            }
        }
    }

    /// Reconstrói os retângulos pedidos. Com `comparar`, só troca as colunas cujo conteúdo
    /// mudou (e conta as mudanças); sem, troca tudo. `limite` corta a quantidade de colunas.
    pub(crate) fn rebuild(
        &mut self,
        sim: &Sim,
        work: &[Trabalho],
        comparar: bool,
        bins_prontos: Option<(&[u32], &[TileBins])>,
    ) -> RelatorioNav {
        let mut rel = RelatorioNav::default();
        if work.is_empty() {
            return rel;
        }
        let mut slots: Vec<u32> = work.iter().map(|w| w.slot).collect();
        slots.sort_unstable();
        slots.dedup();
        let proprios;
        let (bin_slots, bins): (&[u32], &[TileBins]) = match bins_prontos {
            Some(b) => b,
            None => {
                let (b, examined) = self.bin_particles(sim, &slots);
                rel.particulas = examined;
                proprios = b;
                (&slots, &proprios)
            }
        };
        let mut scratch = ColumnScratch::default();
        let mut ivbuf = Vec::new();
        let mut derived: Vec<ColRect> = Vec::new();
        let colliders = &sim.colliders;
        for w in work {
            let slot = w.slot;
            let Some(bi) = bin_slots.iter().position(|&s| s == slot) else {
                continue;
            };
            let tbins = &bins[bi];
            let trect = self.tile_rect(self.tile(slot));
            let r = w.rect.intersect(&trect);
            if r.is_empty() {
                continue;
            }
            let coord = self.tile(slot).coord;
            let mut cols = Vec::with_capacity(r.area());
            for gz in r.z0..r.z1 {
                for gx in r.x0..r.x1 {
                    if let Some(c) = self.tile(slot).local(gx, gz) {
                        cols.push(c);
                    }
                }
            }
            if w.colisores {
                // uma cena grande tem milhares de colisores, e poucos tocam cada tile
                let area = self.aabb_of_rect(&r, 0.0, 0.0);
                let toca = |b: &Aabb| {
                    b.min.x <= area.max.x + 0.1
                        && b.max.x >= area.min.x - 0.1
                        && (!self.three_d()
                            || b.min.z <= area.max.z + 0.1 && b.max.z >= area.min.z - 0.1)
                };
                let perto: Vec<&StaticCollider> = (colliders.iter())
                    .filter(|c| collider_bounds(&c.shape).is_none_or(|b| toca(&b)))
                    .collect();
                let aguas: Vec<&AguaDefinida> =
                    self.aguas.iter().filter(|a| toca(&a.caixa)).collect();
                let mut novos = Vec::with_capacity(cols.len());
                let mut niveis = Vec::with_capacity(cols.len());
                for &c in &cols {
                    let (gx, gz) = self.tile(slot).global(c);
                    self.collider_ivs(&perto, gx, gz, &mut ivbuf);
                    novos.push(ivbuf.clone());
                    let (x, z) = self.col_center(gx, gz);
                    niveis.push(
                        (aguas.iter())
                            .filter_map(|a| Some(((a.nivel)(x, z)?, a.material)))
                            .max_by(|a, b| a.0.total_cmp(&b.0)),
                    );
                }
                let t = self.tile_mut(slot);
                t.replace_ivs(&cols, &novos);
                t.trocar_nivel(&cols, &niveis);
            }
            let mut troca_cols = Vec::new();
            let mut troca = Vec::new();
            let mut changed = ColRect {
                x0: 0,
                z0: 0,
                x1: 0,
                z1: 0,
            };
            {
                let t = self.tile(slot);
                for &c in &cols {
                    let mut novas = Vec::new();
                    let centro = self.three_d().then(|| {
                        let (gx, gz) = t.global(c);
                        self.col_center(gx, gz)
                    });
                    column::build_column(
                        t.col_ivs(c),
                        t.col_nivel(c),
                        tbins.col(c),
                        centro,
                        &self.config,
                        &self.custos,
                        &mut scratch,
                        &mut novas,
                    );
                    let mudou = if comparar {
                        let velhas = t.col_cells(c);
                        velhas.len() != novas.len()
                            || velhas.iter().zip(novas.iter()).any(|(a, b)| a.difere(b))
                    } else {
                        true
                    };
                    if mudou {
                        let (gx, gz) = t.global(c);
                        changed = changed.union(&ColRect {
                            x0: gx,
                            z0: gz,
                            x1: gx + 1,
                            z1: gz + 1,
                        });
                        rel.celulas_alteradas += novas.len();
                        troca_cols.push(c);
                        troca.push(novas);
                    }
                }
            }
            // as partículas-obstáculo acompanham o que foi examinado: a folga é medida por elas
            if !(comparar && self.tile(slot).mesmos_pontos(&cols, tbins)) {
                self.tile_mut(slot).trocar_pontos(&cols, tbins);
                self.esquecer_folgas(r);
            }
            rel.colunas += cols.len();
            rel.colunas_alteradas += troca_cols.len();
            if !troca_cols.is_empty() {
                self.revisao += 1;
                let rev = self.revisao;
                let t = self.tile_mut(slot);
                t.replace_columns(&troca_cols, &troca);
                t.revisao = rev;
                t.terreno_max = (t.cells.iter())
                    .map(|c| c.terreno)
                    .fold(f32::NEG_INFINITY, f32::max);
                t.agua_max = t.cells.iter().map(|c| c.agua).fold(0.0, f32::max);
                self.esquecer_folgas(changed);
                derived.push(changed);
                let (y0, y1) = self.tile_y_range(slot);
                rel.areas_alteradas
                    .push(self.aabb_of_rect(&changed, y0, y1));
            }
            if !rel.regioes.contains(&coord) {
                rel.regioes.push(coord);
            }
        }
        rel.regioes.sort();
        if !derived.is_empty() {
            // inclinação e calor da vizinhança dependem das colunas em volta: refaz cada área
            // alterada com uma margem (por tile, para não varrer o espaço entre tiles distantes)
            let margem = (self.config.raio_calor / self.cell).ceil() as i32 + 1;
            for r in derived {
                self.recompute_derived(r.grow(margem, self.three_d()));
            }
            for c in rel.regioes.clone() {
                if let Some(s) = self.slot_of(c) {
                    let resumo = self.resumo_do_tile(s);
                    self.regioes.definir_celulas(resumo);
                }
            }
        }
        rel
    }

    fn tile_y_range(&self, slot: u32) -> (f32, f32) {
        let t = self.tile(slot);
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for c in &t.cells {
            lo = lo.min(c.piso);
            hi = hi.max(c.piso + c.agua);
        }
        if lo > hi { (0.0, 0.0) } else { (lo, hi) }
    }

    /// Recalcula inclinação e calor da vizinhança nas colunas do retângulo.
    pub(crate) fn recompute_derived(&mut self, rect: ColRect) {
        let three = self.three_d();
        let cell = self.cell;
        let limite = cell * 75f32.to_radians().tan();
        let k = (self.config.raio_calor / cell).ceil() as i32;
        let kz = if three { k } else { 0 };
        let raio2 = self.config.raio_calor * self.config.raio_calor;
        let alt = self.config.altura_calor;
        // células quentes na área ampliada (grade densa)
        let big = rect.grow(k, three);
        let bw = (big.x1 - big.x0).max(0) as usize;
        let bh = (big.z1 - big.z0).max(0) as usize;
        let mut quentes: Vec<Vec<(f32, f32, bool)>> = Vec::new();
        let mut tem_quente = false;
        {
            for gz in big.z0..big.z1 {
                for gx in big.x0..big.x1 {
                    if let Some((s, c)) = self.find_col(gx, gz) {
                        for cell in self.tile(s).col_cells(c) {
                            if cell.em_chamas() || cell.calor > 40.0 {
                                if quentes.is_empty() {
                                    quentes = vec![Vec::new(); bw * bh];
                                }
                                tem_quente = true;
                                quentes[(gz - big.z0) as usize * bw + (gx - big.x0) as usize]
                                    .push((cell.piso, cell.calor, cell.em_chamas()));
                            }
                        }
                    }
                }
            }
        }
        let mut updates: Vec<(u32, usize, f32, f32, bool)> = Vec::new();
        for gz in rect.z0..rect.z1 {
            for gx in rect.x0..rect.x1 {
                let Some((s, c)) = self.find_col(gx, gz) else {
                    continue;
                };
                let t = self.tile(s);
                for idx in t.col_range(c) {
                    let cl = &t.cells[idx];
                    let h = cl.piso;
                    // inclinação: menor das diferenças laterais em cada eixo (ignora bordas e
                    // paredes, que são degraus e não rampas)
                    let lado = |dx: i32, dz: i32| -> Option<f32> {
                        let (_, _, cs) = self.col_cells_from(s, gx + dx, gz + dz)?;
                        cs.iter()
                            .map(|o| o.piso - h)
                            .filter(|d| d.abs() <= limite)
                            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                    };
                    let eixo = |a: Option<f32>, b: Option<f32>| match (a, b) {
                        (Some(a), Some(b)) => a.abs().min(b.abs()) / cell,
                        (Some(a), None) | (None, Some(a)) => a.abs() / cell,
                        (None, None) => 0.0,
                    };
                    let sx = eixo(lado(1, 0), lado(-1, 0));
                    let sz = if three {
                        eixo(lado(0, 1), lado(0, -1))
                    } else {
                        0.0
                    };
                    let incl = (sx * sx + sz * sz).sqrt().atan();
                    let mut prox = cl.calor;
                    let mut fogo_prox = false;
                    if tem_quente {
                        for dz in -kz..=kz {
                            for dx in -k..=k {
                                let d2 = ((dx * dx + dz * dz) as f32) * cell * cell;
                                if d2 > raio2 {
                                    continue;
                                }
                                let qx = gx + dx - big.x0;
                                let qz = gz + dz - big.z0;
                                if qx < 0 || qz < 0 || qx >= bw as i32 || qz >= bh as i32 {
                                    continue;
                                }
                                for &(piso, calor, fogo) in &quentes[qz as usize * bw + qx as usize]
                                {
                                    if (piso - h).abs() <= alt {
                                        prox = prox.max(calor);
                                        fogo_prox |= fogo;
                                    }
                                }
                            }
                        }
                    }
                    updates.push((s, idx, incl, prox, fogo_prox));
                }
            }
        }
        for (s, idx, incl, prox, fogo) in updates {
            let c = &mut self.tile_mut(s).cells[idx];
            c.inclinacao = incl;
            c.calor_proximo = prox;
            if fogo {
                c.flags.insert(CellFlags::FOGO_PROXIMO);
            } else {
                c.flags.remove(CellFlags::FOGO_PROXIMO);
            }
        }
    }

    /// Resumo de navegação de um tile para o grafo de regiões (independente de perfil).
    pub(crate) fn resumo_do_tile(&self, slot: u32) -> ResumoNavRegiao {
        let t = self.tile(slot);
        let ref_vau = 0.6f32;
        let mut soma = 0.0f64;
        let mut soma2 = 0.0f64;
        let mut n = 0usize;
        let mut mult = 0.0f64;
        let mut n_mult = 0usize;
        let mut funda = 0usize;
        let mut fogo = 0usize;
        let mut bloq = 0usize;
        let mut prof = 0.0f64;
        let incl_ref = 45f32.to_radians();
        for col in 0..t.ncols() as u32 {
            let cs = t.col_cells(col);
            // superfície: o piso de céu aberto (o mais alto)
            let Some(c) = cs.last() else {
                bloq += 1;
                continue;
            };
            n += 1;
            soma += c.piso as f64;
            soma2 += (c.piso as f64) * (c.piso as f64);
            if c.em_chamas() {
                fogo += 1;
            }
            let mc = self.custos.get(c.material);
            if mc.bloqueia || mc.letal || c.inclinacao > incl_ref {
                bloq += 1;
                continue;
            }
            if c.agua > self.config.agua_minima {
                prof += c.agua as f64;
                let lc = self.custos.get(c.liquido);
                if lc.letal {
                    bloq += 1;
                    continue;
                }
                if c.agua > ref_vau {
                    funda += 1;
                    continue;
                }
                mult += (mc.multiplicador_efetivo().max(lc.multiplicador_efetivo())
                    * (1.0 + c.agua / ref_vau)) as f64;
            } else {
                mult += mc.multiplicador_efetivo() as f64;
            }
            n_mult += 1;
        }
        let total = t.ncols().max(1) as f64;
        let media = if n > 0 { soma / n as f64 } else { 0.0 };
        let var = if n > 0 {
            (soma2 / n as f64 - media * media).max(0.0)
        } else {
            0.0
        };
        ResumoNavRegiao {
            coord: t.coord,
            elevacao: media as f32,
            rugosidade: var.sqrt() as f32,
            multiplicador: if n_mult > 0 {
                (mult / n_mult as f64) as f32
            } else {
                1.0
            },
            profundidade_media: (prof / total) as f32,
            fracao_agua_funda: (funda as f64 / total) as f32,
            fracao_fogo: (fogo as f64 / total) as f32,
            fracao_bloqueada: (bloq as f64 / total) as f32,
            fonte: FonteResumo::Celulas,
        }
    }
}
