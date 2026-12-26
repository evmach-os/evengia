//! Grafo implícito sobre as células: arestas de caminhada (8 vizinhas em 3D, 2 em 2D), quedas,
//! nado e pulos (2D), busca A* com heurística admissível e desempate determinístico.

use crate::error::NavError;
use crate::folga::Vizinhanca;
use crate::memoria::Ligacao;
use crate::memoria::Medida;
use crate::profile::AgentProfile;
use crate::world::NavWorld;
use serde::{Deserialize, Serialize};
use sim_core::Vec3;
use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

/// Referência a uma célula: slot do tile e índice da célula no tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct NodeRef {
    pub slot: u32,
    pub cell: u32,
}

impl NodeRef {
    /// Nenhum nó.
    pub const NONE: Self = Self {
        slot: u32::MAX,
        cell: u32::MAX,
    };
}

/// Como o agente percorre um trecho do caminho.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Movimento {
    /// Andando (inclui rampas e degraus).
    #[default]
    Andar,
    /// Nadando (líquido mais fundo que o vau, só para quem nada).
    Nadar,
    /// Pulando (2D: ligação de pulo entre segmentos andáveis).
    Pular,
    /// Descendo uma borda mais alta que o degrau (queda controlada).
    Cair,
    /// Trecho grosseiro entre regiões sem campo de células (nível agregado).
    Regiao,
}

const F_CLOSED: u8 = 1;
const F_M: u8 = 2;

#[derive(Clone, Copy, Debug)]
pub(crate) struct NodeState {
    pub g: f32,
    pub m: f32,
    pub parent: NodeRef,
    pub flags: u8,
    pub mov: Movimento,
    /// Do centro da célula ao ponto em que o corpo passa, m.
    pub desvio: glam::Vec2,
    /// Folga nesse ponto (medida até o raio mais [`crate::folga::SOBRA`]).
    pub folga: f32,
    /// O que há em volta, em [`Ctx`] (`u32::MAX` = nada, ou não calculado).
    perto: u32,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            g: f32::INFINITY,
            m: f32::INFINITY,
            parent: NodeRef::NONE,
            flags: 0,
            mov: Movimento::Andar,
            desvio: glam::Vec2::ZERO,
            folga: 0.0,
            perto: u32::MAX,
        }
    }
}

/// Aresta saindo (ou chegando, na busca reversa) de um nó.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Edge {
    pub to: NodeRef,
    pub cost: f32,
    pub mov: Movimento,
}

/// Objetivo da busca.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Goal {
    /// Uma célula.
    Node(NodeRef),
    /// Qualquer célula da borda do tile `slot` voltada para a direção (dx, dz).
    Borda { slot: u32, dx: i32, dz: i32 },
}

#[derive(Clone, Copy, Debug)]
struct HeapItem {
    f: f32,
    h: f32,
    n: NodeRef,
}

impl PartialEq for HeapItem {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for HeapItem {}
impl PartialOrd for HeapItem {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for HeapItem {
    /// Ordem invertida (o `BinaryHeap` é de máximo): menor `f`, depois menor `h` (mais perto do
    /// alvo), depois o menor nó — desempate total e determinístico.
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f)
            .then(o.h.total_cmp(&self.h))
            .then(o.n.cmp(&self.n))
    }
}

const DIRS8: [(i32, i32); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (1, -1),
    (-1, 1),
    (-1, -1),
];
/// Custo a mais, em metros, de uma ligação com dobra: só serve onde não há outra passagem perto.
const DOBRA: f32 = 2.0;
const DIRS2: [(i32, i32); 2] = [(1, 0), (-1, 0)];

/// Contexto de uma busca: estado por nó (alocado por tile sob demanda) e memória do custo de
/// cada célula para o perfil.
pub(crate) struct Ctx<'a> {
    pub w: &'a NavWorld,
    pub p: &'a AgentProfile,
    st: Vec<Vec<NodeState>>,
    perto: Vec<Arc<Vizinhanca>>,
    /// O que buscas anteriores já mediram, por slot (`None` = corpo que não se guarda).
    medidas: Vec<Option<Arc<Vec<Medida>>>>,
    pub expandidos: u32,
    /// Avisado a cada [`AVISO`] nós visitados.
    pub contar: Option<&'a dyn Fn(u32)>,
}

/// Nós entre dois avisos de andamento.
const AVISO: u32 = 128;
/// Nós visitados antes de conferir se o destino tem saída, e quantos a conferência visita.
const SONDA: u32 = 2048;

impl<'a> Ctx<'a> {
    pub fn new(w: &'a NavWorld, p: &'a AgentProfile) -> Self {
        Self {
            w,
            p,
            st: vec![Vec::new(); w.tiles.len()],
            perto: Vec::new(),
            medidas: vec![None; w.tiles.len()],
            expandidos: 0,
            contar: None,
        }
    }

    pub fn st(&mut self, n: NodeRef) -> &mut NodeState {
        let w = self.w;
        let v = &mut self.st[n.slot as usize];
        if v.is_empty() {
            *v = vec![NodeState::default(); w.tile(n.slot).cells.len()];
            self.medidas[n.slot as usize] = w.medidas(n.slot, self.p);
        }
        &mut v[n.cell as usize]
    }

    /// Vetores de estado por slot (para copiar o resultado de um campo de fluxo).
    pub fn into_states(self) -> Vec<Vec<NodeState>> {
        self.st
    }

    /// Multiplicador de custo da célula com a folga do raio (`inf` = bloqueada).
    pub fn m(&mut self, n: NodeRef) -> f32 {
        {
            let s = self.st(n);
            if s.flags & F_M != 0 {
                return s.m;
            }
        }
        let w = self.w;
        let c = *w.node_cell(n);
        let (gx, gz) = w.node_col(n);
        let medir = || w.encaixe(n.slot, gx, gz, &c, self.p);
        let r = w.custo_celula(&c, self.p).and_then(|m| {
            let e = match self.medida(n) {
                Some(g) => g.encaixe.get_or_init(medir).clone(),
                None => medir(),
            };
            Some((m, e?))
        });
        let Some((m, e)) = r else {
            self.st(n).flags |= F_M;
            return f32::INFINITY;
        };
        let mut perto = u32::MAX;
        if let Some(v) = e.perto {
            perto = self.perto.len() as u32;
            self.perto.push(v);
        }
        let s = self.st(n);
        s.m = m;
        s.desvio = e.desvio;
        s.folga = e.folga;
        s.perto = perto;
        s.flags |= F_M;
        m
    }

    fn medida(&self, n: NodeRef) -> Option<&Medida> {
        self.medidas[n.slot as usize]
            .as_ref()
            .map(|v| &v[n.cell as usize])
    }

    /// Onde o corpo passa no nó (pés). Vale depois de [`Self::m`].
    pub fn ponto(&mut self, n: NodeRef) -> Vec3 {
        let v = self.st(n).desvio;
        self.w.node_pos(n) + Vec3::new(v.x, 0.0, v.y)
    }

    /// Folga no ponto do nó. Vale depois de [`Self::m`].
    pub fn folga(&mut self, n: NodeRef) -> f32 {
        self.st(n).folga
    }

    /// O corpo vai do ponto de um nó ao de um vizinho, em linha reta ou com uma dobra ([`Self::dobra`])? Longe
    /// de parede as folgas das pontas bastam; perto, a reta é medida.
    fn passa(&mut self, a: NodeRef, b: NodeRef) -> Ligacao {
        let (sa, sb) = (*self.st(a), *self.st(b));
        // nada em volta de nenhuma das duas: é quase todo o mapa
        if sa.perto == u32::MAX && sb.perto == u32::MAX {
            return Ligacao::Reta;
        }
        let (fa, fb) = (sa.folga, sb.folga);
        let (pa, pb) = (self.ponto(a), self.ponto(b));
        let d = glam::Vec2::new(pb.x - pa.x, pb.z - pa.z).length();
        // a folga muda no máximo um metro por metro andado
        if fa + fb - d >= 2.0 * self.p.raio {
            return Ligacao::Reta;
        }
        // cada reta é pedida dos dois lados e medida sempre no mesmo sentido: a resposta não depende de quem
        // perguntou primeiro
        let (ga, gb) = (self.w.node_col(a), self.w.node_col(b));
        if ga > gb {
            return self.passa(b, a);
        }
        let (dx, dz) = (gb.0 - ga.0, gb.1 - ga.1);
        let dir = DIRS8.iter().position(|q| *q == (dx, dz)).unwrap_or(0) as u32;
        // numa coluna com vários pisos a direção não diz qual é o vizinho
        let unico = self.w.col_unica(a) && self.w.col_unica(b);
        if unico && let Some(ok) = self.medida(a).and_then(|m| m.reta(dir)) {
            return ok;
        }
        let minima = self.p.raio - 0.01;
        let ok = if self.reta(a, b, (pa, pb), minima) {
            Ligacao::Reta
        } else if self.achar_dobra(a, b, minima).is_some() {
            Ligacao::Dobra
        } else {
            Ligacao::Fechada
        };
        if unico && let Some(m) = self.medida(a) {
            m.guardar_reta(dir, ok);
        }
        ok
    }

    /// Onde o caminho entre dois nós vizinhos ligados tem de dobrar para não raspar (`None` = vai reto). A
    /// porta estreita pode ter o meio dela bem na divisa de duas células, com o melhor ponto de cada uma já do
    /// lado de fora, um para cada lado: a reta entre eles corta o batente.
    pub fn dobra(&mut self, a: NodeRef, b: NodeRef) -> Option<Vec3> {
        if self.w.node_col(a) > self.w.node_col(b) {
            return self.dobra(b, a);
        }
        let minima = self.p.raio - 0.01;
        let pontas = (self.ponto(a), self.ponto(b));
        if self.reta(a, b, pontas, minima) {
            return None;
        }
        self.achar_dobra(a, b, minima)
    }

    /// Melhor ponto a até 20 cm do meio da reta, para os lados, com os dois trechos livres.
    fn achar_dobra(&mut self, a: NodeRef, b: NodeRef, minima: f32) -> Option<Vec3> {
        if !self.w.three_d() {
            return None;
        }
        let (pa, pb) = (self.ponto(a), self.ponto(b));
        let lado = Vec3::new(pa.z - pb.z, 0.0, pb.x - pa.x).normalize_or_zero();
        let alcance = self.p.raio + 0.5 * self.w.cell;
        let mut melhor: Option<(f32, Vec3)> = None;
        for k in [1.0f32, -1.0, 2.0, -2.0, 3.0, -3.0, 4.0, -4.0] {
            let q = 0.5 * (pa + pb) + lado * (0.05 * k);
            // fora das células conferidas pode não haver piso
            let (gx, gz) = self.w.col_of_point(q);
            let (ca, cb) = (self.w.node_col(a), self.w.node_col(b));
            if (gx != ca.0 && gx != cb.0) || (gz != ca.1 && gz != cb.1) {
                continue;
            }
            let f = self.w.folga(a.slot, q.x, q.z, q.y, self.p, alcance);
            if f >= self.p.raio
                && melhor.is_none_or(|(m, _)| f > m)
                && self.reta(a, b, (pa, q), minima)
                && self.reta(a, b, (q, pb), minima)
            {
                melhor = Some((f, q));
            }
        }
        melhor.map(|(_, q)| q)
    }

    fn reta(&mut self, a: NodeRef, b: NodeRef, pontas: (Vec3, Vec3), minima: f32) -> bool {
        let (ia, ib) = (self.st(a).perto, self.st(b).perto);
        let perto = [ia, ib].map(|i| self.perto.get(i as usize).map(|v| &**v));
        self.w.reta_livre(a.slot, pontas, perto, self.p, minima)
    }

    /// Aresta de caminhada `de → para` (colunas vizinhas a distância horizontal `d`).
    fn walk(&mut self, de: NodeRef, para: NodeRef, d: f32) -> Option<(f32, Movimento)> {
        let w = self.w;
        let p = self.p;
        let cf = *w.node_cell(de);
        let ct = *w.node_cell(para);
        let dh = ct.piso - cf.piso;
        if dh > p.subida_max(d) + 1e-4 || -dh > p.descida_max(d) + 1e-4 {
            return None;
        }
        if cf.teto.min(ct.teto) - cf.piso.max(ct.piso) < p.altura {
            return None;
        }
        let mf = self.m(de);
        let mt = self.m(para);
        if !(mf.is_finite() && mt.is_finite()) {
            return None;
        }
        let extra = match self.passa(de, para) {
            Ligacao::Fechada => return None,
            Ligacao::Reta => 0.0,
            Ligacao::Dobra => DOBRA,
        };
        let len = (d * d + dh * dh).sqrt() + extra;
        let mov = if ct.agua > p.profundidade_vau {
            Movimento::Nadar
        } else if -dh > p.subida_max(d) + 1e-4 {
            Movimento::Cair
        } else {
            Movimento::Andar
        };
        Some((len * 0.5 * (mf + mt), mov))
    }

    /// A coluna (gx, gz) tem uma célula passável ligada por caminhada à altura `h` (canto de um
    /// passo diagonal).
    fn corner_ok(&mut self, slot: u32, gx: i32, gz: i32, h: f32) -> bool {
        let w = self.w;
        let p = self.p;
        let Some((s, first, cells)) = w.col_cells_from(slot, gx, gz) else {
            return false;
        };
        let lim = p.subida_max(w.cell);
        for (k, c) in cells.iter().enumerate() {
            if (c.piso - h).abs() <= lim + 1e-4 && c.teto - c.piso.max(h) >= p.altura {
                let n = NodeRef {
                    slot: s,
                    cell: first + k as u32,
                };
                if self.m(n).is_finite() {
                    return true;
                }
            }
        }
        false
    }

    /// O canto de um passo diagonal deixa passar: é andável; ou tem piso, mas o corpo não cabe nele; ou é
    /// parede. Nos dois últimos quem decide é a folga medida na reta. Buraco e degrau alto não deixam.
    fn canto(&mut self, slot: u32, gx: i32, gz: i32, h: f32) -> bool {
        if self.corner_ok(slot, gx, gz, h) {
            return true;
        }
        self.w.three_d()
            && self
                .w
                .col_cells_from(slot, gx, gz)
                .is_some_and(|(_, _, cells)| {
                    let lim = self.p.subida_max(self.w.cell);
                    NavWorld::obstrui(cells, h, self.p)
                        || cells.iter().any(|c| {
                            (c.piso - h).abs() <= lim + 1e-4
                                && c.teto - c.piso.max(h) >= self.p.altura
                                && self.w.custo_celula(c, self.p).is_some()
                        })
                })
    }

    /// Arestas do nó `a` às vizinhas ainda abertas. Com `reverse`, devolve os predecessores (arestas que chegam em `a`,
    /// com o custo de quem sai).
    pub fn edges(&mut self, a: NodeRef, reverse: bool, out: &mut Vec<Edge>) {
        out.clear();
        let w = self.w;
        if !self.m(a).is_finite() {
            return;
        }
        let ca = *w.node_cell(a);
        let (gx, gz) = w.node_col(a);
        let three = w.three_d();
        let dirs: &[(i32, i32)] = if three { &DIRS8 } else { &DIRS2 };
        for &(dx, dz) in dirs {
            let diag = dx != 0 && dz != 0;
            let d = if diag {
                w.cell * std::f32::consts::SQRT_2
            } else {
                w.cell
            };
            let Some((s_viz, first, cells)) = w.col_cells_from(a.slot, gx + dx, gz + dz) else {
                continue;
            };
            // quem já foi fechado não muda mais: medir a ligação com ele seria à toa
            let fechada = |s: &mut Self, k: usize| {
                let b = NodeRef {
                    slot: s_viz,
                    cell: first + k as u32,
                };
                s.st(b).flags & F_CLOSED != 0
            };
            if (0..cells.len()).all(|k| fechada(self, k)) {
                continue;
            }
            if diag
                && !(self.canto(a.slot, gx + dx, gz, ca.piso)
                    && self.canto(a.slot, gx, gz + dz, ca.piso))
            {
                continue;
            }
            for k in 0..cells.len() {
                if fechada(self, k) {
                    continue;
                }
                let b = NodeRef {
                    slot: s_viz,
                    cell: first + k as u32,
                };
                let r = if reverse {
                    self.walk(b, a, d)
                } else {
                    self.walk(a, b, d)
                };
                if let Some((cost, mov)) = r {
                    out.push(Edge { to: b, cost, mov });
                }
            }
        }
        if !three && self.p.pulo_distancia > 0.0 {
            self.jumps(a, gx, reverse, out);
        }
    }

    /// Ligações de pulo do modo 2D (para os dois lados, até a distância de pulo).
    fn jumps(&mut self, a: NodeRef, gx: i32, reverse: bool, out: &mut Vec<Edge>) {
        let w = self.w;
        let p = self.p;
        let kmax = (p.pulo_distancia / w.cell + 1e-4).floor() as i32;
        for side in [1i32, -1] {
            for k in 1..=kmax {
                let gb = gx + side * k;
                let Some((s, first, cells)) = w.col_cells_from(a.slot, gb, 0) else {
                    break;
                };
                for i in 0..cells.len() {
                    let b = NodeRef {
                        slot: s,
                        cell: first + i as u32,
                    };
                    let (de, para, gde, sgn) = if reverse {
                        (b, a, gb, -side)
                    } else {
                        (a, b, gx, side)
                    };
                    if k == 1 && self.walk_geom(de, para, w.cell) {
                        continue;
                    }
                    if let Some(cost) = self.jump(de, para, gde, sgn, k) {
                        out.push(Edge {
                            to: b,
                            cost,
                            mov: Movimento::Pular,
                        });
                    }
                }
            }
        }
    }

    /// Só a parte geométrica da caminhada (degrau, queda e vão).
    fn walk_geom(&self, de: NodeRef, para: NodeRef, d: f32) -> bool {
        let w = self.w;
        let p = self.p;
        let cf = w.node_cell(de);
        let ct = w.node_cell(para);
        let dh = ct.piso - cf.piso;
        dh <= p.subida_max(d) + 1e-4
            && -dh <= p.descida_max(d) + 1e-4
            && cf.teto.min(ct.teto) - cf.piso.max(ct.piso) >= p.altura
    }

    /// Pulo `de → para` em 2D, `k` colunas no sentido `sgn`: altura e distância do perfil e
    /// trajetória livre (subida até um ápice acima do ponto mais alto e descida até o pouso).
    fn jump(&mut self, de: NodeRef, para: NodeRef, gde: i32, sgn: i32, k: i32) -> Option<f32> {
        let w = self.w;
        let p = self.p;
        let d = k as f32 * w.cell;
        if d > p.pulo_distancia + 1e-4 {
            return None;
        }
        let cf = *w.node_cell(de);
        let ct = *w.node_cell(para);
        let dh = ct.piso - cf.piso;
        if dh > p.pulo_altura + 1e-4 || -dh > p.queda_max + 1e-4 {
            return None;
        }
        let folga = 0.25;
        let apice = cf.piso.max(ct.piso) + folga;
        if cf.teto < apice + p.altura * 0.75 {
            return None;
        }
        for j in 1..k {
            let t = j as f32 / k as f32;
            let y = if t <= 0.5 {
                cf.piso + (apice - cf.piso) * (t / 0.5)
            } else {
                apice + (ct.piso - apice) * ((t - 0.5) / 0.5)
            };
            if let Some((_, _, cells)) = w.col_cells_from(de.slot, gde + sgn * j, 0) {
                let lo = y + 0.05;
                let hi = y + p.altura;
                if cells.iter().any(|c| c.base < hi && c.piso > lo) {
                    return None;
                }
            }
        }
        let mf = self.m(de);
        let mt = self.m(para);
        if !(mf.is_finite() && mt.is_finite()) {
            return None;
        }
        let len = (d * d + dh * dh).sqrt();
        Some(len * w.config.custo_pulo.max(1.0) * 0.5 * (mf + mt) + w.config.custo_pulo_fixo)
    }

    fn heuristic(&self, n: NodeRef, goal: &Goal) -> f32 {
        let w = self.w;
        let pn = w.node_pos(n);
        match *goal {
            Goal::Node(g) => {
                let pg = w.node_pos(g);
                let dx = (pn.x - pg.x).abs();
                if w.three_d() {
                    let dz = (pn.z - pg.z).abs();
                    dx.max(dz) + (std::f32::consts::SQRT_2 - 1.0) * dx.min(dz)
                } else {
                    dx
                }
            }
            Goal::Borda { slot, dx, dz } => {
                let t = w.tile(slot);
                let (bx, bz) = w.col_center(
                    if dx > 0 {
                        t.gx0 + t.nx as i32 - 1
                    } else {
                        t.gx0
                    },
                    if dz > 0 {
                        t.gz0 + t.nz as i32 - 1
                    } else {
                        t.gz0
                    },
                );
                if dx > 0 {
                    (bx - pn.x).max(0.0)
                } else if dx < 0 {
                    (pn.x - bx).max(0.0)
                } else if dz > 0 {
                    (bz - pn.z).max(0.0)
                } else {
                    (pn.z - bz).max(0.0)
                }
            }
        }
    }

    fn is_goal(&self, n: NodeRef, goal: &Goal) -> bool {
        match *goal {
            Goal::Node(g) => n == g,
            Goal::Borda { slot, dx, dz } => {
                if n.slot != slot {
                    return false;
                }
                let t = self.w.tile(slot);
                let col = t.cell_col[n.cell as usize];
                let lx = (col % t.nx) as i32;
                let lz = (col / t.nx) as i32;
                (dx > 0 && lx == t.nx as i32 - 1)
                    || (dx < 0 && lx == 0)
                    || (dz > 0 && lz == t.nz as i32 - 1)
                    || (dz < 0 && lz == 0)
            }
        }
    }

    /// A*: devolve os nós do caminho (partida → objetivo) com o custo acumulado e o movimento
    /// que chega a cada um.
    pub fn astar(
        &mut self,
        start: NodeRef,
        goal: &Goal,
    ) -> Result<Vec<(NodeRef, f32, Movimento)>, NavError> {
        let max = self.w.config.max_nos;
        let mut heap = BinaryHeap::new();
        let mut buf = Vec::with_capacity(32);
        {
            let s = self.st(start);
            s.g = 0.0;
        }
        let h0 = self.heuristic(start, goal);
        heap.push(HeapItem {
            f: h0,
            h: h0,
            n: start,
        });
        while let Some(HeapItem { n, .. }) = heap.pop() {
            let (g, closed) = {
                let s = self.st(n);
                (s.g, s.flags & F_CLOSED != 0)
            };
            if closed {
                continue;
            }
            self.st(n).flags |= F_CLOSED;
            self.expandidos += 1;
            if self.expandidos.is_multiple_of(AVISO)
                && let Some(c) = self.contar
            {
                c(AVISO);
            }
            // antes de varrer o mapa todo: o destino pode estar numa sala fechada
            if self.expandidos == SONDA
                && let Goal::Node(alvo) = *goal
                && self.sem_saida(start, alvo)
            {
                break;
            }
            if self.expandidos > max {
                return Err(NavError::OrcamentoEsgotado(max));
            }
            if self.is_goal(n, goal) {
                let mut out = Vec::new();
                let mut cur = n;
                while cur != NodeRef::NONE {
                    let s = *self.st(cur);
                    out.push((cur, s.g, s.mov));
                    cur = s.parent;
                }
                out.reverse();
                return Ok(out);
            }
            self.edges(n, false, &mut buf);
            for e in buf.iter().copied() {
                let ng = g + e.cost;
                let better = {
                    let ts = self.st(e.to);
                    if ts.flags & F_CLOSED != 0 || ng >= ts.g - 1e-6 {
                        false
                    } else {
                        ts.g = ng;
                        ts.parent = n;
                        ts.mov = e.mov;
                        true
                    }
                };
                if better {
                    let h = self.heuristic(e.to, goal);
                    heap.push(HeapItem {
                        f: ng + h,
                        h,
                        n: e.to,
                    });
                }
            }
        }
        Err(NavError::Inalcancavel(self.p.nome.clone()))
    }

    /// Andando para trás a partir do alvo, tudo acaba em menos de [`SONDA`] nós sem passar pela partida?
    fn sem_saida(&self, partida: NodeRef, alvo: NodeRef) -> bool {
        let mut c = Ctx::new(self.w, self.p);
        let mut fila = vec![alvo];
        let mut buf = Vec::with_capacity(32);
        c.st(alvo).flags |= F_CLOSED;
        let mut k = 0;
        while let Some(&n) = fila.get(k) {
            k += 1;
            if n == partida || k as u32 >= SONDA {
                break;
            }
            c.edges(n, true, &mut buf);
            for e in &buf {
                c.st(e.to).flags |= F_CLOSED;
                fila.push(e.to);
            }
        }
        if let Some(f) = self.contar {
            f(k as u32);
        }
        k == fila.len() && !fila.contains(&partida)
    }

    /// Dijkstra reverso a partir do alvo (campo de fluxo): ao fim, `g` é o custo até o alvo e
    /// `parent` é o próximo nó rumo a ele. `raio` limita a distância horizontal ao alvo.
    pub fn dijkstra_reverso(&mut self, alvo: NodeRef, raio: Option<f32>) -> usize {
        let w = self.w;
        let pa = w.node_pos(alvo);
        let r2 = raio.map(|r| r * r);
        let mut heap = BinaryHeap::new();
        let mut buf = Vec::with_capacity(32);
        self.st(alvo).g = 0.0;
        heap.push(HeapItem {
            f: 0.0,
            h: 0.0,
            n: alvo,
        });
        let mut alcancados = 0usize;
        while let Some(HeapItem { n, .. }) = heap.pop() {
            let (g, closed) = {
                let s = self.st(n);
                (s.g, s.flags & F_CLOSED != 0)
            };
            if closed {
                continue;
            }
            self.st(n).flags |= F_CLOSED;
            alcancados += 1;
            self.edges(n, true, &mut buf);
            for e in buf.iter().copied() {
                if let Some(r2) = r2 {
                    let q = w.node_pos(e.to);
                    let dx = q.x - pa.x;
                    let dz = q.z - pa.z;
                    if dx * dx + dz * dz > r2 {
                        continue;
                    }
                }
                let ng = g + e.cost;
                let ts = self.st(e.to);
                if ts.flags & F_CLOSED == 0 && ng < ts.g - 1e-6 {
                    ts.g = ng;
                    ts.parent = n;
                    ts.mov = e.mov;
                    heap.push(HeapItem {
                        f: ng,
                        h: 0.0,
                        n: e.to,
                    });
                }
            }
        }
        alcancados
    }

    /// O trecho `p0 → p1`, que passa pela célula `n`, tem folga de pelo menos `minima`.
    fn trecho_folgado(&mut self, n: NodeRef, p0: Vec3, p1: Vec3, minima: f32) -> bool {
        let perto = self.st(n).perto;
        if perto == u32::MAX {
            // nada ao alcance da célula
            return true;
        }
        let (c, f) = (self.ponto(n), self.folga(n));
        let longe = (p0 - c)
            .with_y(0.0)
            .length()
            .max((p1 - c).with_y(0.0).length());
        // a folga muda no máximo um metro por metro
        f - longe >= minima || {
            let piso = self.w.node_cell(n).piso;
            self.w
                .trecho_livre(&self.perto[perto as usize], p0, p1, piso, self.p, minima)
        }
    }

    /// A reta entre os pontos de dois nós passa com folga de sobra: atalho não raspa no batente. Sem isso
    /// ficam os pontos das células, que já procuram o meio do vão.
    pub fn reta_folgada(
        &mut self,
        a: NodeRef,
        b: NodeRef,
        trechos: &mut Vec<(NodeRef, f32, f32)>,
    ) -> bool {
        trechos.clear();
        if self
            .segment_cost(a, b, f32::INFINITY, Some(&mut *trechos))
            .is_none()
        {
            return false;
        }
        let (pa, pb) = (self.ponto(a), self.ponto(b));
        let minima = (self.p.raio + 0.06).min(self.folga(a)).min(self.folga(b)) - 0.01;
        trechos
            .iter()
            .all(|&(n, t0, t1)| self.trecho_folgado(n, pa.lerp(pb, t0), pa.lerp(pb, t1), minima))
    }

    /// Custo do segmento reto entre dois nós (3D), percorrendo as colunas cortadas pela reta
    /// (sem cortar cantos), ou `None` se a reta não é andável para o perfil ou custa mais que `limite`.
    /// `trechos` recebe as células cortadas, com o começo e o fim de cada uma na reta (0 a 1).
    pub fn segment_cost(
        &mut self,
        a: NodeRef,
        b: NodeRef,
        limite: f32,
        mut trechos: Option<&mut Vec<(NodeRef, f32, f32)>>,
    ) -> Option<f32> {
        let w = self.w;
        let p = self.p;
        let (ga, za) = w.node_col(a);
        let (gb, zb) = w.node_col(b);
        let du = (gb - ga) as f32;
        let dv = (zb - za) as f32;
        let len_h = (du * du + dv * dv).sqrt() * w.cell;
        if len_h <= 0.0 {
            return Some(0.0);
        }
        let su = (gb - ga).signum();
        let sv = (zb - za).signum();
        let tdu = if du != 0.0 {
            1.0 / du.abs()
        } else {
            f32::INFINITY
        };
        let tdv = if dv != 0.0 {
            1.0 / dv.abs()
        } else {
            f32::INFINITY
        };
        let mut tmu = 0.5 * tdu;
        let mut tmv = 0.5 * tdv;
        let (mut gx, mut gz) = (ga, za);
        let mut cur = a;
        let mut h = w.node_cell(a).piso;
        let mut m_cur = self.m(a);
        if !m_cur.is_finite() {
            return None;
        }
        let mut t_prev = 0.0f32;
        let mut dh_pend = 0.0f32;
        let mut cost = 0.0f32;
        let lim = p.subida_max(w.cell);
        let guard = 4 * ((gb - ga).abs() + (zb - za).abs()) + 8;
        let mut it = 0;
        while (gx, gz) != (gb, zb) {
            it += 1;
            if it > guard {
                return None;
            }
            let t;
            if tmu < tmv - 1e-6 {
                t = tmu;
                gx += su;
                tmu += tdu;
            } else if tmv < tmu - 1e-6 {
                t = tmv;
                gz += sv;
                tmv += tdv;
            } else {
                t = tmu;
                if !(self.canto(cur.slot, gx + su, gz, h) && self.canto(cur.slot, gx, gz + sv, h)) {
                    return None;
                }
                gx += su;
                gz += sv;
                tmu += tdu;
                tmv += tdv;
            }
            let seg = (t - t_prev) * len_h;
            cost += (seg * seg + dh_pend * dh_pend).sqrt() * m_cur;
            if cost > limite {
                return None;
            }
            if let Some(v) = trechos.as_deref_mut() {
                v.push((cur, t_prev, t));
            }
            t_prev = t;
            let (s, first, cells) = w.col_cells_from(cur.slot, gx, gz)?;
            let ccur = *w.node_cell(cur);
            let mut best: Option<(f32, NodeRef)> = None;
            for (k, c) in cells.iter().enumerate() {
                let dh = c.piso - h;
                if dh.abs() > lim + 1e-4 {
                    continue;
                }
                if ccur.teto.min(c.teto) - ccur.piso.max(c.piso) < p.altura {
                    continue;
                }
                let n = NodeRef {
                    slot: s,
                    cell: first + k as u32,
                };
                if best.is_none_or(|(bd, _)| dh.abs() < bd) {
                    best = Some((dh.abs(), n));
                }
            }
            let (_, n) = best?;
            let mn = self.m(n);
            if !mn.is_finite() {
                return None;
            }
            dh_pend = w.node_cell(n).piso - h;
            h = w.node_cell(n).piso;
            cur = n;
            m_cur = mn;
        }
        if cur != b {
            return None;
        }
        if let Some(v) = trechos {
            v.push((b, t_prev, 1.0));
        }
        let seg = (1.0 - t_prev) * len_h;
        cost += (seg * seg + dh_pend * dh_pend).sqrt() * m_cur;
        Some(cost)
    }
}
