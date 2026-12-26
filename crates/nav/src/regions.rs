//! Nível agregado: grafo de regiões (nós = regiões, arestas = vizinhas) com custo derivado do
//! `RegionSummary` do `sim-lod` (água, fogo, relevo, materiais) ou das células das regiões
//! ativas, e rota A* entre regiões.

use crate::config::NavConfig;
use crate::costs::CustosResolvidos;
use crate::error::NavError;
use crate::profile::AgentProfile;
use serde::{Deserialize, Serialize};
use sim_core::{Phase, Vec3};
use sim_lod::{MaterialClasses, RegionCoord, RegionGrid, RegionLayout, RegionSummary};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap};

/// De onde veio o resumo de uma região.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FonteResumo {
    /// Medido nas células de navegação (região ativa).
    Celulas,
    /// Estimado do `RegionSummary` (região agregada).
    #[default]
    Agregado,
}

/// Resumo de navegação de uma região, independente do perfil.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResumoNavRegiao {
    /// Região.
    pub coord: RegionCoord,
    /// Elevação média do chão, m.
    pub elevacao: f32,
    /// Rugosidade (desvio-padrão da elevação), m.
    pub rugosidade: f32,
    /// Multiplicador médio do custo por material na área seca (≥ 1).
    pub multiplicador: f32,
    /// Profundidade média de água sobre a área toda, m.
    pub profundidade_media: f32,
    /// Fração da área com água mais funda que um vau típico (0,6 m).
    pub fracao_agua_funda: f32,
    /// Fração da área em chamas.
    pub fracao_fogo: f32,
    /// Fração da área intransponível (encostas, materiais bloqueantes, lava).
    pub fracao_bloqueada: f32,
    /// Origem dos números.
    pub fonte: FonteResumo,
}

impl ResumoNavRegiao {
    /// Estima o resumo de uma região agregada: relevo, água (profundidade média), fogo (fração
    /// em chamas) e camadas de materiais que atrasam (neve, lama, areia) pela espessura média.
    pub fn from_summary(
        s: &RegionSummary,
        custos: &CustosResolvidos,
        classes: &MaterialClasses,
    ) -> Self {
        let area = s.area_m2.max(1e-6) as f32;
        let mut mult = 1.0f32;
        for (nome, m) in &s.materials {
            if classes.is_gas(nome) || nome == &classes.water || m.mass <= 0.0 {
                continue;
            }
            let c = custos.por_nome(nome, m.phase, false);
            if c.letal {
                mult +=
                    20.0 * (m.mass as f32 / custos.densidade_por_nome(nome) / area / 0.05).min(1.0);
                continue;
            }
            let espessura = m.mass as f32 / custos.densidade_por_nome(nome) / area;
            let peso = (espessura / 0.1).min(1.0);
            if m.phase != Phase::Gas {
                mult += (c.multiplicador_efetivo() - 1.0) * peso;
            }
        }
        // vegetação densa atrasa um pouco
        mult += (s.biomass as f32 / area / 20.0).min(1.0) * 0.3;
        let prof = s.water_depth_m.max(0.0) as f32;
        Self {
            coord: s.coord,
            elevacao: s.elevation_mean as f32,
            rugosidade: s.roughness.max(0.0) as f32,
            multiplicador: mult.max(1.0),
            profundidade_media: prof,
            fracao_agua_funda: (prof / 1.0).clamp(0.0, 1.0),
            fracao_fogo: s.burning_fraction.clamp(0.0, 1.0) as f32,
            fracao_bloqueada: 0.0,
            fonte: FonteResumo::Agregado,
        }
    }

    /// Multiplicador efetivo da região para o perfil (`None` = intransponível).
    pub fn multiplicador_para(
        &self,
        p: &AgentProfile,
        cfg: &NavConfig,
        tamanho: f32,
    ) -> Option<f32> {
        if self.fracao_bloqueada > 0.85 {
            return None;
        }
        let mut m = self.multiplicador.max(1.0);
        if self.fracao_agua_funda > 0.0 {
            if p.nada {
                m += self.fracao_agua_funda * (cfg.custo_nado - 1.0).max(0.0) * m;
            } else {
                if self.fracao_agua_funda > 0.85 {
                    return None;
                }
                // contornar o lago custa caminho extra
                m += self.fracao_agua_funda * 6.0;
            }
        }
        if self.fracao_fogo > 0.0 && p.tolerancia_calor < 400.0 {
            m += self.fracao_fogo * cfg.custo_fogo;
        }
        m *= 1.0 + (self.rugosidade / (0.1 * tamanho).max(1e-3)).min(1.0) * 0.5;
        m *= 1.0 + self.fracao_bloqueada;
        Some(m)
    }
}

/// Rota entre regiões.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotaRegioes {
    /// Regiões da partida ao destino.
    pub regioes: Vec<RegionCoord>,
    /// Centro de cada região na elevação média.
    pub pontos: Vec<Vec3>,
    /// Custo acumulado até cada região (o primeiro é 0).
    pub custos_acumulados: Vec<f32>,
    /// Custo total.
    pub custo: f32,
    /// Regiões expandidas na busca.
    pub expandidas: u32,
}

#[derive(Clone, Copy, Debug)]
struct Item {
    f: f32,
    h: f32,
    c: RegionCoord,
}
impl PartialEq for Item {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Item {
    fn cmp(&self, o: &Self) -> Ordering {
        o.f.total_cmp(&self.f)
            .then(o.h.total_cmp(&self.h))
            .then(o.c.cmp(&self.c))
    }
}

/// Grafo de regiões: resumos medidos nas células (regiões ativas) têm prioridade sobre os
/// estimados do nível agregado.
#[derive(Clone, Debug)]
pub struct GrafoRegioes {
    grid: RegionGrid,
    celulas: BTreeMap<RegionCoord, ResumoNavRegiao>,
    agregado: BTreeMap<RegionCoord, ResumoNavRegiao>,
}

impl GrafoRegioes {
    /// Grafo vazio.
    pub fn new(grid: RegionGrid) -> Self {
        Self {
            grid,
            celulas: BTreeMap::new(),
            agregado: BTreeMap::new(),
        }
    }

    /// Grade de regiões.
    pub fn grid(&self) -> &RegionGrid {
        &self.grid
    }

    /// Resumo usado para a região (células, se ativa; senão agregado).
    pub fn resumo(&self, c: RegionCoord) -> Option<&ResumoNavRegiao> {
        self.celulas.get(&c).or_else(|| self.agregado.get(&c))
    }

    /// Define o resumo agregado de uma região.
    pub fn definir_agregado(&mut self, r: ResumoNavRegiao) {
        self.agregado.insert(r.coord, r);
    }

    /// Remove o resumo agregado.
    pub fn remover_agregado(&mut self, c: RegionCoord) {
        self.agregado.remove(&c);
    }

    pub(crate) fn definir_celulas(&mut self, r: ResumoNavRegiao) {
        self.celulas.insert(r.coord, r);
    }

    pub(crate) fn remover_celulas(&mut self, c: RegionCoord) {
        self.celulas.remove(&c);
    }

    /// Regiões conhecidas, em ordem.
    pub fn regioes(&self) -> Vec<RegionCoord> {
        let mut v: Vec<RegionCoord> = self
            .celulas
            .keys()
            .chain(self.agregado.keys())
            .copied()
            .collect();
        v.sort();
        v.dedup();
        v
    }

    fn centro(&self, c: RegionCoord) -> Vec3 {
        let mut p = self.grid.center(c);
        if let Some(r) = self.resumo(c) {
            p.y = r.elevacao;
        }
        p
    }

    /// Custo de ir do centro de `a` ao centro de `b` (vizinhas) para o perfil.
    pub fn custo_aresta(
        &self,
        a: RegionCoord,
        b: RegionCoord,
        p: &AgentProfile,
        cfg: &NavConfig,
    ) -> Option<f32> {
        let ra = self.resumo(a)?;
        let rb = self.resumo(b)?;
        let size = self.grid.size;
        let ma = ra.multiplicador_para(p, cfg, size)?;
        let mb = rb.multiplicador_para(p, cfg, size)?;
        let ca = self.grid.center(a);
        let cb = self.grid.center(b);
        let d = match self.grid.layout {
            RegionLayout::Strip => (cb.x - ca.x).abs(),
            _ => ((cb.x - ca.x).powi(2) + (cb.z - ca.z).powi(2)).sqrt(),
        };
        let dh = rb.elevacao - ra.elevacao;
        let incl = (dh.abs() / d.max(1e-3)).atan();
        let imax = p.inclinacao_max.max(1e-3);
        if incl > imax {
            return None;
        }
        let t = incl / imax;
        let m = 0.5 * (ma + mb) * (1.0 + cfg.custo_inclinacao * t * t);
        Some((d * d + dh * dh).sqrt() * m)
    }

    /// Rota A* entre duas regiões (heurística: distância entre centros, admissível porque todo
    /// multiplicador é ≥ 1; desempate por coordenada).
    pub fn rota(
        &self,
        de: RegionCoord,
        para: RegionCoord,
        p: &AgentProfile,
        cfg: &NavConfig,
    ) -> Result<RotaRegioes, NavError> {
        if self.resumo(de).is_none() || self.resumo(para).is_none() {
            return Err(NavError::SemRotaEntreRegioes(de, para));
        }
        let cp = self.grid.center(para);
        let h = |c: RegionCoord| {
            let q = self.grid.center(c);
            ((q.x - cp.x).powi(2) + (q.z - cp.z).powi(2)).sqrt()
        };
        let mut g: BTreeMap<RegionCoord, (f32, Option<RegionCoord>)> = BTreeMap::new();
        let mut fechado: std::collections::BTreeSet<RegionCoord> = Default::default();
        let mut heap = BinaryHeap::new();
        g.insert(de, (0.0, None));
        heap.push(Item {
            f: h(de),
            h: h(de),
            c: de,
        });
        let mut expandidas = 0u32;
        while let Some(Item { c, .. }) = heap.pop() {
            if !fechado.insert(c) {
                continue;
            }
            expandidas += 1;
            if c == para {
                let mut regs = vec![c];
                let mut cur = c;
                while let Some(&(_, Some(prev))) = g.get(&cur) {
                    regs.push(prev);
                    cur = prev;
                }
                regs.reverse();
                let custos_acumulados: Vec<f32> = regs.iter().map(|r| g[r].0).collect();
                let pontos = regs.iter().map(|r| self.centro(*r)).collect();
                return Ok(RotaRegioes {
                    custo: *custos_acumulados.last().unwrap_or(&0.0),
                    regioes: regs,
                    pontos,
                    custos_acumulados,
                    expandidas,
                });
            }
            let gc = g[&c].0;
            for n in self.grid.neighbors(c) {
                if fechado.contains(&n) {
                    continue;
                }
                let Some(cost) = self.custo_aresta(c, n, p, cfg) else {
                    continue;
                };
                let ng = gc + cost;
                let melhor = g.get(&n).is_none_or(|(old, _)| ng < *old - 1e-6);
                if melhor {
                    g.insert(n, (ng, Some(c)));
                    let hn = h(n);
                    heap.push(Item {
                        f: ng + hn,
                        h: hn,
                        c: n,
                    });
                }
            }
        }
        Err(NavError::SemRotaEntreRegioes(de, para))
    }
}
