//! Caminhos: busca célula a célula, suavização, e caminho hierárquico pelas regiões quando o
//! destino está numa região só agregada.

use crate::error::NavError;
use crate::folga::SOBRA;
use crate::graph::{Ctx, Goal, Movimento, NodeRef};
use crate::profile::AgentProfile;
use crate::regions::RotaRegioes;
use crate::world::NavWorld;
use serde::{Deserialize, Serialize};
use sim_core::{Dim, Vec3};
use sim_lod::RegionCoord;

/// Caminho encontrado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Path {
    /// Pontos (pés do agente), do início ao fim. Em 2D, `z = plane_z`.
    pub pontos: Vec<Vec3>,
    /// Folga do corpo em cada ponto, m: do eixo ao obstáculo mais próximo (infinita onde não foi medida).
    /// Perto do raio do perfil, o ponto fica num vão estreito: chegue bem perto dele antes de virar.
    pub folgas: Vec<f32>,
    /// Movimento de cada trecho (`pontos[i] → pontos[i + 1]`).
    pub movimentos: Vec<Movimento>,
    /// Custo total (metros ponderados pelos multiplicadores de material, inclinação, água e
    /// fogo; o trecho agregado usa os custos do grafo de regiões).
    pub custo: f32,
    /// Comprimento total, m.
    pub comprimento: f32,
    /// Regiões atravessadas, em ordem.
    pub regioes: Vec<RegionCoord>,
    /// Índice do último ponto vindo das células; depois dele os pontos são centros de regiões
    /// agregadas (refine chamando `find_path` de novo quando elas ficarem ativas).
    pub refinado_ate: usize,
    /// Todo o caminho vem das células (nenhum trecho agregado).
    pub completo: bool,
    /// Nós expandidos na busca.
    pub nos_expandidos: u32,
    /// Revisão do campo usada (ver [`NavWorld::revisao`]).
    pub revisao: u64,
}

impl Path {
    /// Tempo estimado de percurso para o perfil, s.
    pub fn tempo_estimado(&self, perfil: &AgentProfile) -> f32 {
        self.custo / perfil.velocidade.max(1e-3)
    }

    /// O campo mudou depois que este caminho foi calculado.
    pub fn desatualizado(&self, w: &NavWorld) -> bool {
        w.revisao() != self.revisao
    }

    /// Recalcula o comprimento a partir dos pontos.
    pub(crate) fn medir(&mut self) {
        self.comprimento = self.pontos.windows(2).map(|p| (p[1] - p[0]).length()).sum();
    }
}

impl NavWorld {
    /// Caminho de `de` para `para` para o perfil, ou `None` se não houver. Em 3D a busca é A*
    /// na grade 2,5D em camadas; em 2D, sobre os segmentos andáveis com ligações de pulo e
    /// queda. Se o destino está numa região sem campo de células, a rota passa pelo grafo de
    /// regiões e só o trecho até a última região ativa é refinado em células.
    pub fn find_path(&self, de: Vec3, para: Vec3, perfil: &AgentProfile) -> Option<Path> {
        self.try_find_path(de, para, perfil).ok()
    }

    /// Como [`Self::try_find_path`], avisando `contar` a cada tantos nós visitados: quem divide a busca entre
    /// passos sabe até onde ela foi.
    pub fn find_path_contando(
        &self,
        de: Vec3,
        para: Vec3,
        perfil: &AgentProfile,
        contar: &dyn Fn(u32),
    ) -> Result<Path, NavError> {
        self.procurar(de, para, perfil, Some(contar))
    }

    /// Como [`Self::find_path`], com o motivo da falha.
    pub fn try_find_path(
        &self,
        de: Vec3,
        para: Vec3,
        perfil: &AgentProfile,
    ) -> Result<Path, NavError> {
        self.procurar(de, para, perfil, None)
    }

    fn procurar(
        &self,
        de: Vec3,
        para: Vec3,
        perfil: &AgentProfile,
        contar: Option<&dyn Fn(u32)>,
    ) -> Result<Path, NavError> {
        let mut ctx = Ctx::new(self, perfil);
        ctx.contar = contar;
        let rs = self.tile_coord(self.grid.coord_of(de));
        let rg = self.tile_coord(self.grid.coord_of(para));
        let Some(start) = self.locate_partida(&mut ctx, de) else {
            if self.tem_regiao(rs) {
                return Err(if self.locate_raw(de).is_some() {
                    NavError::PontoBloqueado(de.x, de.y, de.z, perfil.nome.clone())
                } else {
                    NavError::PartidaForaDaNavegacao(de.x, de.y, de.z)
                });
            }
            // partida numa região agregada: rota só entre regiões
            let rota = self.regioes.rota(rs, rg, perfil, &self.config)?;
            return Ok(self.path_from_route(&rota, de, para, 0));
        };
        if self.tem_regiao(rg) {
            let Some(goal) = self.locate(&mut ctx, para) else {
                return Err(if self.locate_raw(para).is_some() {
                    NavError::PontoBloqueado(para.x, para.y, para.z, perfil.nome.clone())
                } else {
                    NavError::DestinoForaDaNavegacao(para.x, para.y, para.z)
                });
            };
            match ctx.astar(start, &Goal::Node(goal)) {
                Ok(nodes) => return Ok(self.assemble(&mut ctx, &nodes, de, para, true)),
                Err(NavError::Inalcancavel(_)) if rs != rg => {
                    // talvez a ligação passe por regiões não carregadas
                }
                Err(e) => return Err(e),
            }
            let mut ctx = Ctx::new(self, perfil);
            ctx.contar = contar;
            return self.hierarchical(&mut ctx, start, rs, rg, de, para);
        }
        self.hierarchical(&mut ctx, start, rs, rg, de, para)
    }

    /// Rota no nível agregado entre as regiões dos dois pontos.
    pub fn rota_regioes(
        &self,
        de: Vec3,
        para: Vec3,
        perfil: &AgentProfile,
    ) -> Result<RotaRegioes, NavError> {
        let rs = self.tile_coord(self.grid.coord_of(de));
        let rg = self.tile_coord(self.grid.coord_of(para));
        self.regioes.rota(rs, rg, perfil, &self.config)
    }

    fn hierarchical(
        &self,
        ctx: &mut Ctx,
        start: NodeRef,
        rs: RegionCoord,
        rg: RegionCoord,
        de: Vec3,
        para: Vec3,
    ) -> Result<Path, NavError> {
        let rota = self.regioes.rota(rs, rg, ctx.p, &self.config)?;
        let mut last = 0usize;
        while last + 1 < rota.regioes.len() && self.tem_regiao(rota.regioes[last + 1]) {
            last += 1;
        }
        if last + 1 >= rota.regioes.len() {
            return Err(NavError::Inalcancavel(ctx.p.nome.clone()));
        }
        let l = rota.regioes[last];
        let nx = rota.regioes[last + 1];
        let slot = self
            .slot_of(l)
            .ok_or(NavError::Inalcancavel(ctx.p.nome.clone()))?;
        let goal = Goal::Borda {
            slot,
            dx: (nx.x - l.x).signum(),
            dz: (nx.z - l.z).signum(),
        };
        let nodes = ctx.astar(start, &goal)?;
        let mut path = self.assemble(ctx, &nodes, de, para, false);
        let refinado = path.pontos.len() - 1;
        // trecho grosseiro: centros das regiões seguintes e o destino
        for (k, r) in rota.regioes.iter().enumerate().skip(last + 1) {
            let p = if k + 1 == rota.regioes.len() {
                self.ponto_destino_agregado(para, *r)
            } else {
                rota.pontos[k]
            };
            path.pontos.push(p);
            path.folgas.push(f32::INFINITY);
            path.movimentos.push(Movimento::Regiao);
        }
        path.custo += rota.custo - rota.custos_acumulados[last];
        path.regioes = rota.regioes.clone();
        path.refinado_ate = refinado;
        path.completo = false;
        path.medir();
        Ok(path)
    }

    fn ponto_destino_agregado(&self, para: Vec3, r: RegionCoord) -> Vec3 {
        let mut p = para;
        if let Some(s) = self.regioes.resumo(r)
            && !p.y.is_finite()
        {
            p.y = s.elevacao;
        }
        if self.dim == Dim::D2 {
            p.z = self.config.plane_z;
        }
        p
    }

    /// Caminho só com o trecho agregado (partida numa região sem células).
    fn path_from_route(&self, rota: &RotaRegioes, de: Vec3, para: Vec3, nos: u32) -> Path {
        let mut pontos = vec![de];
        let mut movimentos = Vec::new();
        for (k, r) in rota.regioes.iter().enumerate().skip(1) {
            let p = if k + 1 == rota.regioes.len() {
                self.ponto_destino_agregado(para, *r)
            } else {
                rota.pontos[k]
            };
            pontos.push(p);
            movimentos.push(Movimento::Regiao);
        }
        if rota.regioes.len() <= 1 {
            pontos.push(para);
            movimentos.push(Movimento::Regiao);
        }
        let mut p = Path {
            folgas: vec![f32::INFINITY; pontos.len()],
            pontos,
            movimentos,
            custo: rota.custo,
            comprimento: 0.0,
            regioes: rota.regioes.clone(),
            refinado_ate: 0,
            completo: false,
            nos_expandidos: nos,
            revisao: self.revisao,
        };
        p.medir();
        p
    }

    /// Célula em que está quem parte de `p`: o piso mais alto que não passa dos pés mais um degrau, na coluna do ponto
    /// ou, se ali não se passa, na coluna mais próxima em que se passe, até `NavConfig::raio_encaixe`. Só sem nenhum
    /// desses vale um piso acima (a margem, para quem está na água), e nunca do outro lado do que cobre o ponto: quem
    /// está embaixo de um tabuleiro, de um andar ou de uma marquise não parte de cima.
    fn locate_partida(&self, ctx: &mut Ctx, p: Vec3) -> Option<NodeRef> {
        let ate = p.y + ctx.p.altura_passo.max(0.5 * self.cell);
        let (gx, gz) = self.col_of_point(p);
        // o piso daquela coluna, do mais alto para o mais baixo
        let piso = |gx: i32, gz: i32| -> Option<NodeRef> {
            let (slot, c) = self.find_col(gx, gz)?;
            let t = self.tile(slot);
            (t.col_range(c).rev())
                .find(|&k| t.cells[k].piso <= ate)
                .map(|k| NodeRef {
                    slot,
                    cell: k as u32,
                })
        };
        let aqui = piso(gx, gz);
        if let Some(n) = aqui
            && ctx.m(n).is_finite()
        {
            return Some(n);
        }
        let teto = aqui.map_or(f32::INFINITY, |n| self.node_cell(n).teto);
        let cabe = teto - ctx.p.altura;
        self.mais_proxima(ctx, p, |n| {
            let (x, z) = self.node_col(n);
            piso(x, z) == Some(n)
        })
        .or_else(|| {
            self.mais_proxima(ctx, p, |n| {
                let y = self.node_cell(n).piso;
                y > ate && y <= cabe
            })
        })
    }

    /// Célula de destino: a sob o ponto, ou a passável mais próxima até `NavConfig::raio_encaixe`.
    pub(crate) fn locate(&self, ctx: &mut Ctx, p: Vec3) -> Option<NodeRef> {
        let raw = self.locate_raw(p);
        if let Some(n) = raw
            && ctx.m(n).is_finite()
        {
            return Some(n);
        }
        self.mais_proxima(ctx, p, |_| true)
    }

    /// Célula passável mais próxima do ponto, até `NavConfig::raio_encaixe`, entre as que servem.
    fn mais_proxima(
        &self,
        ctx: &mut Ctx,
        p: Vec3,
        serve: impl Fn(NodeRef) -> bool,
    ) -> Option<NodeRef> {
        let (gx, gz) = self.col_of_point(p);
        let k = (self.config.raio_encaixe / self.cell).ceil() as i32;
        let kz = if self.three_d() { k } else { 0 };
        let mut best: Option<(f32, NodeRef)> = None;
        for dz in -kz..=kz {
            for dx in -k..=k {
                let Some((s, c)) = self.find_col(gx + dx, gz + dz) else {
                    continue;
                };
                let t = self.tile(s);
                for idx in t.col_range(c) {
                    let n = NodeRef {
                        slot: s,
                        cell: idx as u32,
                    };
                    let q = self.node_pos(n);
                    let dy = q.y - p.y;
                    if dy.abs() > 2.5 {
                        continue;
                    }
                    let d2 = (q.x - p.x).powi(2)
                        + if self.three_d() {
                            (q.z - p.z).powi(2)
                        } else {
                            0.0
                        }
                        + 0.25 * dy * dy;
                    if d2 > self.config.raio_encaixe.powi(2) + 1e-6 {
                        continue;
                    }
                    if best.is_none_or(|(bd, bn)| d2 < bd || (d2 == bd && n < bn))
                        && serve(n)
                        && ctx.m(n).is_finite()
                    {
                        best = Some((d2, n));
                    }
                }
            }
        }
        best.map(|(_, n)| n)
    }

    /// Monta o `Path` a partir dos nós da busca: suaviza (3D: linha de visada; 2D: funde
    /// trechos colineares) e encaixa a partida e o destino nos pontos pedidos.
    fn assemble(
        &self,
        ctx: &mut Ctx,
        nodes: &[(NodeRef, f32, Movimento)],
        de: Vec3,
        para: Vec3,
        ate_destino: bool,
    ) -> Path {
        let n = nodes.len();
        let mut keep: Vec<usize> = (0..n).collect();
        let mut seg_cost: Vec<f32> = (1..n).map(|i| nodes[i].1 - nodes[i - 1].1).collect();
        if self.config.suavizar && self.three_d() && n > 2 {
            let (k, c) = self.string_pull(ctx, nodes);
            keep = k;
            seg_cost = c;
        }
        let mut pontos: Vec<Vec3> = keep.iter().map(|&i| ctx.ponto(nodes[i].0)).collect();
        let mut folgas: Vec<f32> = keep.iter().map(|&i| ctx.folga(nodes[i].0)).collect();
        let mut movimentos: Vec<Movimento> = keep
            .windows(2)
            .map(|w| {
                // trecho suavizado: o movimento "mais exigente" dos nós que ele cobre
                nodes[w[0] + 1..=w[1]]
                    .iter()
                    .map(|x| x.2)
                    .max()
                    .unwrap_or(Movimento::Andar)
            })
            .collect();
        if self.three_d() {
            // entre dois nós vizinhos o caminho pode ter de dobrar num batente
            for k in (1..keep.len()).rev() {
                let (a, b) = (keep[k - 1], keep[k]);
                if b == a + 1
                    && let Some(q) = ctx.dobra(nodes[a].0, nodes[b].0)
                {
                    pontos.insert(k, q);
                    folgas.insert(k, self.folga_do_no(ctx, nodes[a].0, q));
                    movimentos.insert(k, movimentos[k - 1]);
                    seg_cost.insert(k, 0.0);
                }
            }
        }
        // encaixa partida e destino no ponto pedido quando estão na mesma coluna
        let (c0x, c0z) = self.node_col(nodes[0].0);
        if self.col_of_point(de) == (c0x, c0z) && !pontos.is_empty() {
            let q = self.no_ponto(pontos[0], de);
            if self.encaixa(ctx, nodes[0].0, q, pontos.get(1).copied()) {
                pontos[0] = q;
            } else {
                // direto dali rasparia numa quina: passa antes pelo ponto da célula
                pontos.insert(0, q);
                folgas.insert(0, self.folga_do_no(ctx, nodes[0].0, q));
                movimentos.insert(0, Movimento::Andar);
                seg_cost.insert(0, 0.0);
            }
        }
        if ate_destino {
            let (cnx, cnz) = self.node_col(nodes[n - 1].0);
            if self.col_of_point(para) == (cnx, cnz)
                && let Some(&fim) = pontos.last()
            {
                let k = pontos.len() - 1;
                let q = self.no_ponto(fim, para);
                let antes = (k > 0).then(|| pontos[k - 1]);
                if self.encaixa(ctx, nodes[n - 1].0, q, antes) {
                    pontos[k] = q;
                } else {
                    pontos.push(q);
                    folgas.push(self.folga_do_no(ctx, nodes[n - 1].0, q));
                    movimentos.push(Movimento::Andar);
                    seg_cost.push(0.0);
                }
            }
        }
        if self.dim == Dim::D2 {
            for p in &mut pontos {
                p.z = self.config.plane_z;
            }
            if self.config.suavizar {
                merge_collinear(&mut pontos, &mut folgas, &mut movimentos);
            }
        } else if self.config.suavizar {
            merge_collinear(&mut pontos, &mut folgas, &mut movimentos);
        }
        let mut regioes: Vec<RegionCoord> = Vec::new();
        for (nr, _, _) in nodes {
            let c = self.tile(nr.slot).coord;
            if regioes.last() != Some(&c) {
                regioes.push(c);
            }
        }
        let refinado_ate = pontos.len().saturating_sub(1);
        let mut p = Path {
            pontos,
            folgas,
            movimentos,
            custo: seg_cost.iter().sum(),
            comprimento: 0.0,
            regioes,
            refinado_ate,
            completo: ate_destino,
            nos_expandidos: ctx.expandidos,
            revisao: self.revisao,
        };
        p.medir();
        p
    }

    /// O ponto pedido, na altura do nó.
    fn no_ponto(&self, no: Vec3, pedido: Vec3) -> Vec3 {
        let z = if self.three_d() { pedido.z } else { no.z };
        Vec3::new(pedido.x, no.y, z)
    }

    fn folga_do_no(&self, ctx: &Ctx, n: NodeRef, q: Vec3) -> f32 {
        self.folga(n.slot, q.x, q.z, q.y, ctx.p, ctx.p.raio + SOBRA)
    }

    /// A reta de `q` ao ponto vizinho do caminho está livre (sem vizinho, não há o que raspar).
    fn encaixa(&self, ctx: &Ctx, n: NodeRef, q: Vec3, vizinho: Option<Vec3>) -> bool {
        !self.three_d()
            || vizinho.is_none_or(|v| {
                self.reta_livre(n.slot, (q, v), [None; 2], ctx.p, ctx.p.raio - 0.01)
            })
    }

    /// Puxa o barbante: de cada âncora, avança até o nó mais distante ligado por uma reta
    /// andável que não custa mais que o trecho original. Devolve os índices mantidos e o custo
    /// de cada trecho.
    fn string_pull(
        &self,
        ctx: &mut Ctx,
        nodes: &[(NodeRef, f32, Movimento)],
    ) -> (Vec<usize>, Vec<f32>) {
        let n = nodes.len();
        let mut keep = vec![0usize];
        let mut costs = Vec::new();
        let (mut candidatos, mut trechos) = (Vec::new(), Vec::new());
        let mut i = 0usize;
        while i < n - 1 {
            let mut best = i + 1;
            let mut best_cost = nodes[i + 1].1 - nodes[i].1;
            let mut falhas = 0;
            candidatos.clear();
            let mut j = i + 2;
            while j < n {
                let mov = nodes[j].2;
                if !matches!(mov, Movimento::Andar | Movimento::Nadar) {
                    break;
                }
                let orig = nodes[j].1 - nodes[i].1;
                match ctx.segment_cost(nodes[i].0, nodes[j].0, orig + 1e-3, None) {
                    Some(c) if c <= orig + 1e-3 => {
                        candidatos.push((j, c));
                        falhas = 0;
                    }
                    _ => {
                        falhas += 1;
                        if falhas > 8 {
                            break;
                        }
                    }
                }
                j += 1;
            }
            // medir a folga é o caro: do mais longe para o mais perto, para no primeiro que passa
            while let Some((j, c)) = candidatos.pop() {
                if ctx.reta_folgada(nodes[i].0, nodes[j].0, &mut trechos) {
                    (best, best_cost) = (j, c);
                    break;
                }
            }
            keep.push(best);
            costs.push(best_cost);
            i = best;
        }
        (keep, costs)
    }
}

/// Funde pontos intermediários de trechos retos com o mesmo movimento.
fn merge_collinear(pontos: &mut Vec<Vec3>, folgas: &mut Vec<f32>, movimentos: &mut Vec<Movimento>) {
    if pontos.len() < 3 {
        return;
    }
    let mut out_p = vec![pontos[0]];
    let mut out_f = vec![folgas[0]];
    let mut out_m: Vec<Movimento> = Vec::new();
    for k in 1..pontos.len() - 1 {
        let a = *out_p.last().unwrap_or(&pontos[0]);
        let b = pontos[k];
        let c = pontos[k + 1];
        let m_ab = movimentos[k - 1];
        let m_bc = movimentos[k];
        let ab = b - a;
        let ac = c - a;
        let colinear = m_ab == m_bc
            && matches!(m_ab, Movimento::Andar | Movimento::Nadar)
            && ab.cross(ac).length() <= 1e-3 * ac.length().max(1e-3) * ab.length().max(1e-3)
            && ab.dot(c - b) > 0.0;
        if !colinear {
            out_p.push(b);
            out_f.push(folgas[k]);
            out_m.push(m_ab);
        }
    }
    out_p.push(*pontos.last().unwrap_or(&Vec3::ZERO));
    out_m.push(*movimentos.last().unwrap_or(&Movimento::Andar));
    out_f.push(folgas[folgas.len() - 1]);
    *pontos = out_p;
    *folgas = out_f;
    *movimentos = out_m;
}
