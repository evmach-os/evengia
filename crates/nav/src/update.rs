//! Atualização dinâmica: áreas marcadas como sujas, detecção automática de mudanças (colisores
//! e partículas) com orçamento, e sincronização com o `sim-lod` (regiões ativas e agregadas).

use crate::config::Orcamento;
use crate::folga::Obstaculos;
use crate::regions::ResumoNavRegiao;
use crate::tile::ColRect;
use crate::world::{NavWorld, RelatorioNav, Trabalho};
use sim_core::{Aabb, Collider, Sim, StaticCollider, Vec3};
use sim_lod::{AggregateWorld, LodLevel, LodManager, MaterialClasses, RegionCoord, RegionSummary};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

/// Caixa horizontal de um colisor (`None` = ilimitado, como um plano).
pub(crate) fn collider_bounds(c: &Collider) -> Option<Aabb> {
    match c {
        Collider::Plane { .. } => None,
        Collider::Sphere { center, radius } => Some(Aabb::new(
            *center - Vec3::splat(*radius),
            *center + Vec3::splat(*radius),
        )),
        Collider::Capsule { a, b, radius } => Some(Aabb::new(
            a.min(*b) - Vec3::splat(*radius),
            a.max(*b) + Vec3::splat(*radius),
        )),
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            let m = glam::Mat3::from_quat(*rotation);
            let ext = Vec3::new(
                m.x_axis.x.abs() * half.x + m.y_axis.x.abs() * half.y + m.z_axis.x.abs() * half.z,
                m.x_axis.y.abs() * half.x + m.y_axis.y.abs() * half.y + m.z_axis.y.abs() * half.z,
                m.x_axis.z.abs() * half.x + m.y_axis.z.abs() * half.y + m.z_axis.z.abs() * half.z,
            );
            Some(Aabb::new(*center - ext, *center + ext))
        }
        Collider::Heightfield(h) => {
            let w = h.cell * (h.nx.max(1) - 1) as f32;
            let d = h.cell * (h.nz.max(1) - 1) as f32;
            Some(Aabb::new(
                Vec3::new(h.origin.x, -1e9, h.origin.z),
                Vec3::new(h.origin.x + w, 1e9, h.origin.z + d),
            ))
        }
    }
}

/// Área alterada entre duas versões de um colisor (`None` = tudo).
fn changed_area(a: Option<&StaticCollider>, b: Option<&StaticCollider>) -> Option<Aabb> {
    if let (Some(a), Some(b)) = (a, b)
        && let (Collider::Heightfield(ha), Collider::Heightfield(hb)) = (&a.shape, &b.shape)
        && ha.nx == hb.nx
        && ha.nz == hb.nz
        && ha.origin == hb.origin
        && ha.cell == hb.cell
        && a.material == b.material
    {
        // só as amostras que mudaram (com uma amostra de folga pela interpolação)
        let mut lo = (u32::MAX, u32::MAX);
        let mut hi = (0u32, 0u32);
        for z in 0..ha.nz {
            for x in 0..ha.nx {
                let k = (z * ha.nx + x) as usize;
                if ha.heights[k] != hb.heights[k] {
                    lo = (lo.0.min(x), lo.1.min(z));
                    hi = (hi.0.max(x), hi.1.max(z));
                }
            }
        }
        if lo.0 == u32::MAX {
            return Some(Aabb::EMPTY);
        }
        let x0 = ha.origin.x + (lo.0 as f32 - 1.0) * ha.cell;
        let z0 = ha.origin.z + (lo.1 as f32 - 1.0) * ha.cell;
        let x1 = ha.origin.x + (hi.0 as f32 + 1.0) * ha.cell;
        let z1 = ha.origin.z + (hi.1 as f32 + 1.0) * ha.cell;
        return Some(Aabb::new(Vec3::new(x0, -1e9, z0), Vec3::new(x1, 1e9, z1)));
    }
    let ba = match a {
        Some(c) => Some(collider_bounds(&c.shape)?),
        None => None,
    };
    let bb = match b {
        Some(c) => Some(collider_bounds(&c.shape)?),
        None => None,
    };
    match (ba, bb) {
        (Some(x), Some(y)) => {
            let mut u = x;
            u.grow(y.min);
            u.grow(y.max);
            Some(u)
        }
        (Some(x), None) | (None, Some(x)) => Some(x),
        (None, None) => Some(Aabb::EMPTY),
    }
}

impl NavWorld {
    /// Marca uma área do mundo para reconstruir (desabamento, enchente, parede destruída,
    /// construção nova). Só as colunas dentro dela (nas regiões carregadas) são refeitas em
    /// [`Self::rebuild_dirty`] ou [`Self::update_from_sim`].
    pub fn mark_dirty(&mut self, area: Aabb) {
        if area.min.x > area.max.x {
            return;
        }
        let r = self.rect_of_aabb(&area);
        self.mark_rect(r);
    }

    fn mark_rect(&mut self, r: ColRect) {
        let coords: Vec<RegionCoord> = self.indice.keys().copied().collect();
        for c in coords {
            let Some(s) = self.slot_of(c) else {
                continue;
            };
            let tr = self.tile_rect(self.tile(s));
            let i = r.intersect(&tr);
            if i.is_empty() {
                continue;
            }
            let e = self.sujo.entry(c).or_insert(i);
            *e = e.union(&i);
        }
    }

    fn mark_all(&mut self) {
        let coords: Vec<RegionCoord> = self.indice.keys().copied().collect();
        for c in coords {
            if let Some(s) = self.slot_of(c) {
                let tr = self.tile_rect(self.tile(s));
                self.sujo.insert(c, tr);
            }
        }
    }

    /// Há áreas marcadas esperando reconstrução.
    pub fn tem_area_suja(&self) -> bool {
        !self.sujo.is_empty()
    }

    /// Compara os colisores estáticos com a última versão vista e marca as áreas que mudaram
    /// (terreno escavado, rocha nova, chão removido).
    pub(crate) fn detect_collider_changes(&mut self, sim: &Sim) -> bool {
        if *self.colisores == sim.colliders {
            return false;
        }
        let old = std::mem::take(&mut self.colisores);
        let n = old.len().max(sim.colliders.len());
        let mut tudo = false;
        let mut areas = Vec::new();
        for i in 0..n {
            let a = old.get(i);
            let b = sim.colliders.get(i);
            if a == b {
                continue;
            }
            match changed_area(a, b) {
                Some(area) => areas.push(area),
                None => tudo = true,
            }
        }
        if tudo {
            self.mark_all();
            self.esquecer_todas_as_folgas();
        } else {
            for a in areas {
                if a.min.x <= a.max.x {
                    self.esquecer_folgas(self.rect_of_aabb(&a));
                }
                self.mark_dirty(a);
                self.mudancas.push(a);
            }
        }
        // a folga muda mesmo que nenhuma coluna mude (porta fina entre dois centros)
        self.revisao += 1;
        self.colisores = Arc::new(sim.colliders.clone());
        self.obstaculos = Arc::new(Obstaculos::novo(&self.colisores));
        true
    }

    /// Reconstrói só as áreas marcadas, a partir do estado atual do `Sim`.
    pub fn rebuild_dirty(&mut self, sim: &Sim) -> RelatorioNav {
        let t0 = Instant::now();
        self.detect_collider_changes(sim);
        let sujo = std::mem::take(&mut self.sujo);
        let mut work = Vec::with_capacity(sujo.len());
        for (c, rect) in sujo {
            if let Some(slot) = self.slot_of(c) {
                work.push(Trabalho {
                    slot,
                    rect,
                    colisores: true,
                });
            }
        }
        let mut rel = self.rebuild(sim, &work, true, None);
        rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
        rel
    }

    /// Refaz as colunas das caixas pelas partículas de agora, sem medir de novo os colisores: os que mudam são
    /// vistos em [`Self::update_from_sim`] e [`Self::rebuild_dirty`].
    pub fn refazer_particulas(&mut self, sim: &Sim, caixas: &[Aabb]) -> RelatorioNav {
        let t0 = Instant::now();
        let mut por: BTreeMap<u32, ColRect> = BTreeMap::new();
        for b in caixas {
            let r = self.rect_of_aabb(b);
            for &slot in self.indice.values() {
                let i = r.intersect(&self.tile_rect(self.tile(slot)));
                if !i.is_empty() {
                    let e = por.entry(slot).or_insert(i);
                    *e = e.union(&i);
                }
            }
        }
        let work: Vec<Trabalho> = (por.into_iter())
            .map(|(slot, rect)| Trabalho {
                slot,
                rect,
                colisores: false,
            })
            .collect();
        let mut rel = self.rebuild(sim, &work, true, None);
        rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
        rel
    }

    /// Atualização automática: reconstrói as áreas marcadas, detecta mudança dos colisores e
    /// varre as regiões carregadas em rodízio comparando as colunas com o estado das partículas
    /// (o que mudou de altura, ocupação, água ou calor é trocado). O orçamento limita a varredura;
    /// o que faltar continua na próxima chamada (`pendente`).
    pub fn update_from_sim(&mut self, sim: &Sim, orcamento: Orcamento) -> RelatorioNav {
        let t0 = Instant::now();
        self.detect_collider_changes(sim);
        let mut rel = if self.sujo.is_empty() {
            RelatorioNav::default()
        } else {
            self.rebuild_dirty(sim)
        };
        rel.areas_alteradas.append(&mut self.mudancas);
        let coords: Vec<RegionCoord> = self.indice.keys().copied().collect();
        if coords.is_empty() {
            rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
            return rel;
        }
        // ordem de rodízio a partir do cursor
        let start = match self.cursor {
            Some(c) => coords.iter().position(|&k| k > c).unwrap_or(0),
            None => 0,
        };
        let ordem: Vec<RegionCoord> = coords[start..]
            .iter()
            .chain(coords[..start].iter())
            .copied()
            .collect();
        let ncols = self.tile(self.slot_of(ordem[0]).unwrap_or(0)).ncols();
        let n_tiles = match orcamento.colunas_max {
            Some(m) => (m / ncols.max(1)).clamp(1, ordem.len()),
            None => ordem.len(),
        };
        let escolhidos: Vec<RegionCoord> = ordem[..n_tiles].to_vec();
        let slots: Vec<u32> = escolhidos.iter().filter_map(|c| self.slot_of(*c)).collect();
        let (bins, examined) = self.bin_particles(sim, &slots);
        rel.particulas = rel.particulas.max(examined);
        let mut feitos = 0usize;
        for (k, &slot) in slots.iter().enumerate() {
            if let Some(tmax) = orcamento.tempo_max
                && k > 0
                && t0.elapsed() >= tmax
            {
                break;
            }
            let rect = self.tile_rect(self.tile(slot));
            let w = [Trabalho {
                slot,
                rect,
                colisores: false,
            }];
            let r = self.rebuild(sim, &w, true, Some((&slots, &bins)));
            rel.juntar(r);
            self.cursor = Some(self.tile(slot).coord);
            feitos += 1;
        }
        rel.pendente = feitos < ordem.len();
        rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
        rel
    }

    /// Define o resumo agregado de uma região (estimado do `RegionSummary`).
    pub fn definir_resumo_agregado(&mut self, s: &RegionSummary, classes: &MaterialClasses) {
        let r = ResumoNavRegiao::from_summary(s, &self.custos, classes);
        let r = ResumoNavRegiao {
            coord: self.tile_coord(r.coord),
            ..r
        };
        self.regioes.definir_agregado(r);
    }

    /// Atualiza os resumos de todas as regiões do mundo agregado.
    pub fn atualizar_agregado(&mut self, agg: &AggregateWorld) {
        for s in agg.regions.values() {
            self.definir_resumo_agregado(s, &agg.classes);
        }
    }

    /// Sincroniza com o gerenciador de níveis: constrói o campo das regiões que ficaram ativas,
    /// descarta o das que saíram do nível ativo (ficam só no grafo agregado) e atualiza os
    /// resumos agregados.
    pub fn sincronizar_lod(&mut self, sim: &Sim, lod: &LodManager) -> RelatorioNav {
        let t0 = Instant::now();
        let mut ativas = Vec::new();
        for (c, nivel) in lod.levels() {
            if *nivel == LodLevel::Ativo {
                ativas.push(self.tile_coord(*c));
            }
        }
        ativas.sort();
        ativas.dedup();
        let carregadas = self.regioes();
        for c in &carregadas {
            if ativas.binary_search(c).is_err() {
                self.remove_region(*c);
            }
        }
        let novas: Vec<RegionCoord> = ativas
            .iter()
            .filter(|c| !self.tem_regiao(**c))
            .copied()
            .collect();
        let mut rel = if novas.is_empty() {
            RelatorioNav::default()
        } else {
            self.build_regions(sim, &novas)
        };
        self.atualizar_agregado(&lod.aggregate);
        rel.tempo_ms = t0.elapsed().as_secs_f64() * 1e3;
        rel
    }
}
