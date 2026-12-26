//! Campo de fluxo: custo até um alvo e próxima célula para cada célula alcançável, calculado
//! uma vez (Dijkstra reverso) e consultado por muitos NPCs indo ao mesmo lugar.

use crate::error::NavError;
use crate::graph::{Ctx, NodeRef};
use crate::profile::AgentProfile;
use crate::world::NavWorld;
use sim_core::Vec3;
use sim_lod::RegionCoord;
use std::time::Instant;

#[derive(Clone, Debug)]
struct TileFlow {
    coord: RegionCoord,
    revisao: u64,
    custo: Vec<f32>,
    prox: Vec<NodeRef>,
    /// Do centro da célula ao ponto em que o corpo passa, m.
    desvio: Vec<glam::Vec2>,
}

/// Campo de fluxo para um alvo e um perfil.
#[derive(Clone, Debug)]
pub struct FlowField {
    alvo: Vec3,
    perfil: AgentProfile,
    revisao: u64,
    tiles: Vec<Option<TileFlow>>,
    alcancadas: usize,
    tempo_ms: f64,
}

impl FlowField {
    /// Calcula o campo até `alvo` (opcionalmente só até `raio_max` metros dele).
    pub fn build(
        w: &NavWorld,
        alvo: Vec3,
        perfil: &AgentProfile,
        raio_max: Option<f32>,
    ) -> Result<Self, NavError> {
        let t0 = Instant::now();
        let mut ctx = Ctx::new(w, perfil);
        let goal = w
            .locate(&mut ctx, alvo)
            .ok_or(NavError::DestinoForaDaNavegacao(alvo.x, alvo.y, alvo.z))?;
        let alcancadas = ctx.dijkstra_reverso(goal, raio_max);
        let states = ctx.into_states();
        let mut tiles = Vec::with_capacity(states.len());
        for (slot, st) in states.into_iter().enumerate() {
            if st.is_empty() {
                tiles.push(None);
                continue;
            }
            let t = w.tile(slot as u32);
            tiles.push(Some(TileFlow {
                coord: t.coord,
                revisao: t.revisao,
                custo: st.iter().map(|s| s.g).collect(),
                prox: st.iter().map(|s| s.parent).collect(),
                desvio: st.iter().map(|s| s.desvio).collect(),
            }));
        }
        Ok(Self {
            alvo,
            perfil: perfil.clone(),
            revisao: w.revisao(),
            tiles,
            alcancadas,
            tempo_ms: t0.elapsed().as_secs_f64() * 1e3,
        })
    }

    /// Alvo.
    pub fn alvo(&self) -> Vec3 {
        self.alvo
    }

    /// Perfil usado.
    pub fn perfil(&self) -> &AgentProfile {
        &self.perfil
    }

    /// Células que alcançam o alvo.
    pub fn celulas_alcancadas(&self) -> usize {
        self.alcancadas
    }

    /// Tempo de cálculo, ms.
    pub fn tempo_ms(&self) -> f64 {
        self.tempo_ms
    }

    /// O campo de navegação mudou desde o cálculo (recalcule com [`FlowField::build`]).
    pub fn desatualizado(&self, w: &NavWorld) -> bool {
        w.revisao() != self.revisao
    }

    fn valid(&self, w: &NavWorld, n: NodeRef) -> Option<&TileFlow> {
        let tf = self.tiles.get(n.slot as usize)?.as_ref()?;
        let t = w.tiles.get(n.slot as usize)?.as_ref()?;
        (t.coord == tf.coord && t.revisao == tf.revisao && (n.cell as usize) < tf.custo.len())
            .then_some(tf)
    }

    fn cost_of(&self, w: &NavWorld, n: NodeRef) -> f32 {
        self.valid(w, n)
            .map_or(f32::INFINITY, |tf| tf.custo[n.cell as usize])
    }

    fn next_of(&self, w: &NavWorld, n: NodeRef) -> Option<NodeRef> {
        let tf = self.valid(w, n)?;
        let p = tf.prox[n.cell as usize];
        (p != NodeRef::NONE).then_some(p)
    }

    /// Onde o corpo passa no nó.
    fn ponto(&self, w: &NavWorld, n: NodeRef) -> Vec3 {
        let v = self
            .valid(w, n)
            .map_or(glam::Vec2::ZERO, |tf| tf.desvio[n.cell as usize]);
        w.node_pos(n) + Vec3::new(v.x, 0.0, v.y)
    }

    /// Célula alcançada mais próxima do ponto (a sob ele ou uma vizinha).
    fn node_near(&self, w: &NavWorld, p: Vec3) -> Option<NodeRef> {
        if let Some(n) = w.locate_raw(p)
            && self.cost_of(w, n).is_finite()
        {
            return Some(n);
        }
        let (gx, gz) = w.col_of_point(p);
        let kz = if w.three_d() { 1 } else { 0 };
        let mut best: Option<(f32, NodeRef)> = None;
        for dz in -kz..=kz {
            for dx in -1..=1 {
                let Some((s, c)) = w.find_col(gx + dx, gz + dz) else {
                    continue;
                };
                for idx in w.tile(s).col_range(c) {
                    let n = NodeRef {
                        slot: s,
                        cell: idx as u32,
                    };
                    let cost = self.cost_of(w, n);
                    if !cost.is_finite() {
                        continue;
                    }
                    let q = w.node_pos(n);
                    if (q.y - p.y).abs() > 1.5 {
                        continue;
                    }
                    let d = (q - p).length() + cost * 1e-6;
                    if best.is_none_or(|(bd, bn)| d < bd || (d == bd && n < bn)) {
                        best = Some((d, n));
                    }
                }
            }
        }
        best.map(|(_, n)| n)
    }

    /// Custo restante até o alvo a partir do ponto (`None` = não alcança).
    pub fn custo(&self, w: &NavWorld, p: Vec3) -> Option<f32> {
        let n = self.node_near(w, p)?;
        Some(self.cost_of(w, n))
    }

    /// Próximo ponto rumo ao alvo (centro da próxima célula; o alvo quando já está nele).
    pub fn proximo_ponto(&self, w: &NavWorld, p: Vec3) -> Option<Vec3> {
        let n = self.node_near(w, p)?;
        match self.next_of(w, n) {
            Some(nx) => Some(self.ponto(w, nx)),
            None => Some(self.alvo),
        }
    }

    /// Direção horizontal unitária rumo ao alvo, olhando duas células à frente (menos
    /// zigue-zague). `None` se o ponto não alcança o alvo ou já está nele.
    pub fn direcao(&self, w: &NavWorld, p: Vec3) -> Option<Vec3> {
        let n = self.node_near(w, p)?;
        let mut alvo = match self.next_of(w, n) {
            Some(a) => a,
            None => {
                let d = Vec3::new(self.alvo.x - p.x, 0.0, self.alvo.z - p.z);
                return (d.length() > 1e-3).then(|| d.normalize());
            }
        };
        if let Some(b) = self.next_of(w, alvo) {
            alvo = b;
        }
        let q = self.ponto(w, alvo);
        let mut d = q - p;
        d.y = 0.0;
        if !w.three_d() {
            d.z = 0.0;
        }
        (d.length() > 1e-4).then(|| d.normalize())
    }

    /// Segue o campo a partir do ponto (até `max` pontos).
    pub fn caminho(&self, w: &NavWorld, p: Vec3, max: usize) -> Vec<Vec3> {
        let mut out = Vec::new();
        let Some(mut n) = self.node_near(w, p) else {
            return out;
        };
        out.push(self.ponto(w, n));
        while out.len() < max {
            match self.next_of(w, n) {
                Some(nx) => {
                    n = nx;
                    out.push(self.ponto(w, n));
                }
                None => break,
            }
        }
        out
    }
}
