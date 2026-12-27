//! [`LodManager`]: a cada passo do mundo decide o nível de cada região pela distância aos
//! focos, executa as trocas (conferindo massa e energia antes e depois), leva partículas
//! soltas que entraram em regiões não ativas para lá, avança os `Sim` reduzidos e o mundo
//! agregado e faz o streaming de regiões para o disco.

use crate::aggregate::{
    AggregateOptions, DisaggregateOptions, PopulationHooks, aggregate, aggregate_loose,
    disaggregate, particles_of_region,
};
use crate::level::{LodLevel, LodPolicy};
use crate::reduced::{ReducedRegion, loose_mask};
use crate::region::{RegionCoord, RegionGrid};
use crate::separar::separar_soltas;
use crate::store::RegionStore;
use crate::summary::{Ledger, LedgerDiff, PopulationGroup, PreservedSet, RegionSummary};
use crate::terrain::TerrainHeight;
use crate::world::{AggregateWorld, ClimateSource};
use materials::MaterialRegistry;
use sim_core::{BodyId, DetRng, Sim, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// O que o `world` fornece ao gerenciador a cada passo.
#[derive(Clone, Copy)]
pub struct LodContext<'a> {
    /// Registro de materiais (nomes ↔ ids).
    pub registry: &'a MaterialRegistry,
    /// Altura do terreno.
    pub terrain: &'a dyn TerrainHeight,
    /// Clima por região.
    pub climate: &'a dyn ClimateSource,
    /// Corpos cuja identidade é preservada (além dos marcados `IMPORTANT`).
    pub important_bodies: &'a [BodyId],
    /// Ganchos de população.
    pub population: Option<&'a dyn PopulationHooks>,
}

/// Registro de uma troca de nível, com a contabilidade antes e depois.
#[derive(Clone, Debug)]
pub struct TransitionRecord {
    /// Região.
    pub coord: RegionCoord,
    /// Nível anterior.
    pub from: LodLevel,
    /// Nível novo.
    pub to: LodLevel,
    /// Massa e energia antes.
    pub before: Ledger,
    /// Massa e energia depois.
    pub after: Ledger,
    /// Partículas (ou partículas representadas) antes.
    pub particles_before: u64,
    /// Partículas depois.
    pub particles_after: u64,
    /// Corpos preservados integralmente.
    pub preserved_bodies: Vec<BodyId>,
}

impl TransitionRecord {
    /// Comparação antes/depois.
    pub fn diff(&self) -> LedgerDiff {
        self.before.diff(&self.after)
    }
}

/// Resultado de um `update`.
#[derive(Clone, Debug, Default)]
pub struct LodReport {
    /// Trocas de nível feitas.
    pub transitions: Vec<TransitionRecord>,
    /// Partículas soltas levadas para regiões não ativas.
    pub strays_absorbed: usize,
    /// `Sim` reduzidos que avançaram neste passo.
    pub reduced_steps: u32,
    /// Regiões salvas em disco e tiradas da memória.
    pub saved: Vec<RegionCoord>,
    /// Regiões carregadas do disco.
    pub loaded: Vec<RegionCoord>,
    /// Erros de streaming (a região fica na memória).
    pub errors: Vec<String>,
}

/// Gerenciador de níveis de detalhe.
#[derive(Debug)]
pub struct LodManager {
    /// Grade de regiões.
    pub grid: RegionGrid,
    /// Política de níveis.
    pub policy: LodPolicy,
    /// Mundo agregado (regiões agregadas na memória).
    pub aggregate: AggregateWorld,
    levels: BTreeMap<RegionCoord, LodLevel>,
    reduced: BTreeMap<RegionCoord, ReducedRegion>,
    pending_population: BTreeMap<RegionCoord, BTreeMap<String, PopulationGroup>>,
    store: Option<RegionStore>,
    on_disk: BTreeSet<RegionCoord>,
    step: u64,
    rng: DetRng,
    pending_dt: f64,
}

impl LodManager {
    /// Gerenciador novo (sem regiões; sem streaming).
    pub fn new(
        grid: RegionGrid,
        policy: LodPolicy,
        registry: &MaterialRegistry,
        seed: u64,
    ) -> Self {
        let mut aggregate = AggregateWorld::new(grid.clone(), registry);
        aggregate.params.seed = seed;
        Self {
            grid,
            policy,
            aggregate,
            levels: BTreeMap::new(),
            reduced: BTreeMap::new(),
            pending_population: BTreeMap::new(),
            store: None,
            on_disk: BTreeSet::new(),
            step: 0,
            rng: DetRng::new(seed).fork(0x004C_4F44),
            pending_dt: 0.0,
        }
    }

    /// Liga o streaming para a pasta dada (regiões já salvas lá passam a ser conhecidas).
    pub fn set_store(&mut self, store: RegionStore) {
        if let Ok(list) = store.list() {
            for c in list {
                if let std::collections::btree_map::Entry::Vacant(e) = self.levels.entry(c) {
                    e.insert(LodLevel::Agregado);
                    self.on_disk.insert(c);
                }
            }
        }
        self.store = Some(store);
    }

    /// Pasta de streaming.
    pub fn store(&self) -> Option<&RegionStore> {
        self.store.as_ref()
    }

    /// Nível atual da região (desconhecida = agregada).
    pub fn level(&self, c: RegionCoord) -> LodLevel {
        self.levels.get(&c).copied().unwrap_or(LodLevel::Agregado)
    }

    /// Níveis de todas as regiões conhecidas.
    pub fn levels(&self) -> &BTreeMap<RegionCoord, LodLevel> {
        &self.levels
    }

    /// Região reduzida.
    pub fn reduced(&self, c: RegionCoord) -> Option<&ReducedRegion> {
        self.reduced.get(&c)
    }

    /// Regiões que estão só em disco.
    pub fn on_disk(&self) -> &BTreeSet<RegionCoord> {
        &self.on_disk
    }

    /// Passos dados.
    pub fn steps(&self) -> u64 {
        self.step
    }

    /// Declara que o conteúdo da região está no `Sim` principal (nível ativo).
    pub fn register_active(&mut self, c: RegionCoord) {
        self.levels.insert(c, LodLevel::Ativo);
    }

    /// Declara uma região agregada (ex.: gerada pelo mundo sem nunca ter tido partículas).
    pub fn register_aggregated(&mut self, s: RegionSummary) {
        self.levels.insert(s.coord, LodLevel::Agregado);
        self.on_disk.remove(&s.coord);
        self.aggregate.insert(s);
    }

    /// Registra como ativas todas as regiões que têm partículas no `Sim` principal.
    pub fn adopt_sim(&mut self, sim: &Sim) {
        for i in sim.particles.alive() {
            let c = self.grid.coord_of(sim.particles.pos[i as usize]);
            self.levels.entry(c).or_insert(LodLevel::Ativo);
        }
    }

    fn agg_opts<'a>(&'a self, ctx: &LodContext<'a>, whole_sim: bool) -> AggregateOptions<'a> {
        AggregateOptions {
            important_bodies: ctx.important_bodies,
            classes: &self.aggregate.classes,
            terrain: Some(ctx.terrain),
            population: ctx.population,
            time_s: self.aggregate.time_s,
            whole_sim,
            area_m2: self.grid.area(),
        }
    }

    /// Tira o resumo agregado da região (da memória ou do disco, já alcançando o tempo do
    /// mundo). Região sem nada vira um resumo vazio.
    fn take_summary(&mut self, c: RegionCoord, ctx: &LodContext) -> RegionSummary {
        if let Some(s) = self.aggregate.remove(c) {
            return s;
        }
        if self.on_disk.contains(&c)
            && let Some(store) = &self.store
            && let Ok(Some(mut s)) = store.load(c)
        {
            self.on_disk.remove(&c);
            self.aggregate.catch_up(&mut s, ctx.climate);
            return s;
        }
        let b = self.grid.bounds(c);
        let mut s = RegionSummary::new(c, b, self.grid.area());
        s.time_s = self.aggregate.time_s;
        s
    }

    fn add_pending(&mut self, c: RegionCoord, s: &mut RegionSummary) {
        if let Some(pop) = self.pending_population.remove(&c) {
            for (sp, g) in pop {
                s.population.entry(sp).or_default().merge(&g);
            }
        }
    }

    /// Força a troca de nível de uma região e devolve o registro (None se já está no nível).
    pub fn set_level(
        &mut self,
        c: RegionCoord,
        to: LodLevel,
        sim: &mut Sim,
        ctx: &LodContext,
    ) -> Option<TransitionRecord> {
        let from = self.level(c);
        if from == to {
            return None;
        }
        let region = self.grid.region(c);
        let registry = ctx.registry;
        let pending_ledger = |m: &Self| {
            m.pending_population
                .get(&c)
                .map(Ledger::of_population)
                .unwrap_or_default()
        };
        let rec = match (from, to) {
            (LodLevel::Ativo, LodLevel::Agregado) => {
                let ids = particles_of_region(&region, sim);
                let n = ids.len() as u64;
                let total0 = Ledger::of_sim(sim, registry);
                let pending = pending_ledger(self);
                let opts = self.agg_opts(ctx, false);
                let mut s = aggregate(&region, sim, registry, &opts);
                self.add_pending(c, &mut s);
                s.refresh_stats(&self.aggregate.classes);
                let mut before = total0.sub(&Ledger::of_sim(sim, registry));
                before.add(&pending);
                let after = Ledger::of_summary(&s);
                let bodies = s.preserved.bodies.clone();
                self.aggregate.insert(s);
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n,
                    particles_after: 0,
                    preserved_bodies: bodies,
                }
            }
            (LodLevel::Agregado, LodLevel::Ativo) => {
                let s = self.take_summary(c, ctx);
                let before = Ledger::of_summary(&s);
                let opts = DisaggregateOptions {
                    terrain: ctx.terrain,
                    radius_scale: 1.0,
                    population: ctx.population,
                    ..DisaggregateOptions::default()
                };
                let rep = disaggregate(&s, sim, registry, &mut self.rng, &opts);
                let ids = rep.all_indices();
                let mut after = Ledger::of_particles(sim, registry, ids.iter().copied());
                after.add(&Ledger::of_population(&rep.pending_population));
                if !rep.pending_population.is_empty() {
                    self.pending_population.insert(c, rep.pending_population);
                }
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: 0,
                    particles_after: ids.len() as u64,
                    preserved_bodies: s.preserved.bodies.clone(),
                }
            }
            (LodLevel::Ativo, LodLevel::Reduzido) => {
                let ids = particles_of_region(&region, sim);
                let mut before = Ledger::of_particles(sim, registry, ids.iter().copied());
                before.add(&pending_ledger(self));
                let captured = PreservedSet::capture(sim, registry, &ids);
                sim.despawn_particles(&ids);
                let mut red = ReducedRegion::from_captured(
                    c,
                    sim,
                    &captured,
                    registry,
                    self.policy.reduced_every,
                    self.policy.merge_factor,
                );
                red.pending_population = self.pending_population.remove(&c).unwrap_or_default();
                let mut after = Ledger::of_sim(&red.sim, registry);
                after.add(&Ledger::of_population(&red.pending_population));
                let rec = TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: ids.len() as u64,
                    particles_after: red.sim.particles.alive_count() as u64,
                    preserved_bodies: captured.bodies.clone(),
                };
                self.reduced.insert(c, red);
                rec
            }
            (LodLevel::Reduzido, LodLevel::Ativo) => {
                let Some(red) = self.reduced.remove(&c) else {
                    self.levels.insert(c, to);
                    return None;
                };
                let mut before = Ledger::of_sim(&red.sim, registry);
                before.add(&Ledger::of_population(&red.pending_population));
                let n0 = red.sim.particles.alive_count() as u64;
                let (set, red, andaram) = red.into_captured(registry);
                let ids = set.restore(sim, registry);
                let voltaram: Vec<_> = ids.iter().copied().zip(andaram).collect();
                separar_soltas(sim, &voltaram);
                let mut after = Ledger::of_particles(sim, registry, ids.iter().copied());
                after.add(&Ledger::of_population(&red.pending_population));
                if !red.pending_population.is_empty() {
                    self.pending_population.insert(c, red.pending_population);
                }
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n0,
                    particles_after: ids.len() as u64,
                    preserved_bodies: set.bodies,
                }
            }
            (LodLevel::Reduzido, LodLevel::Agregado) => {
                let Some(mut red) = self.reduced.remove(&c) else {
                    self.levels.insert(c, to);
                    return None;
                };
                let mut before = Ledger::of_sim(&red.sim, registry);
                before.add(&Ledger::of_population(&red.pending_population));
                let n0 = red.sim.particles.alive_count() as u64;
                red.split_in_place();
                let opts = self.agg_opts(ctx, true);
                let mut s = aggregate(&region, &mut red.sim, registry, &opts);
                for (sp, g) in std::mem::take(&mut red.pending_population) {
                    s.population.entry(sp).or_default().merge(&g);
                }
                s.refresh_stats(&self.aggregate.classes);
                let after = Ledger::of_summary(&s);
                let bodies = s.preserved.bodies.clone();
                self.aggregate.insert(s);
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n0,
                    particles_after: 0,
                    preserved_bodies: bodies,
                }
            }
            (LodLevel::Agregado, LodLevel::Reduzido) => {
                let s = self.take_summary(c, ctx);
                let before = Ledger::of_summary(&s);
                let mut red = ReducedRegion::empty(c, sim, self.policy.reduced_every);
                let scale = self.policy.merge_factor.max(1.0);
                let opts = DisaggregateOptions {
                    terrain: ctx.terrain,
                    radius_scale: scale,
                    population: None,
                    ..DisaggregateOptions::default()
                };
                let rep = disaggregate(&s, &mut red.sim, registry, &mut self.rng, &opts);
                red.mark_scaled(&rep.loose, scale);
                red.pending_population = rep.pending_population;
                let mut after = Ledger::of_sim(&red.sim, registry);
                after.add(&Ledger::of_population(&red.pending_population));
                let rec = TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: 0,
                    particles_after: red.sim.particles.alive_count() as u64,
                    preserved_bodies: s.preserved.bodies.clone(),
                };
                self.reduced.insert(c, red);
                rec
            }
            _ => return None,
        };
        self.levels.insert(c, to);
        Some(rec)
    }

    /// Leva partículas soltas do `Sim` principal que estão em regiões reduzidas ou agregadas
    /// para lá; regiões desconhecidas com partículas passam a ser ativas.
    fn absorb_strays(&mut self, sim: &mut Sim, ctx: &LodContext) -> usize {
        let mask = loose_mask(sim);
        let mut by: BTreeMap<RegionCoord, Vec<u32>> = BTreeMap::new();
        for i in sim.particles.alive() {
            let c = self.grid.coord_of(sim.particles.pos[i as usize]);
            match self.levels.get(&c) {
                None => {
                    self.levels.insert(c, LodLevel::Ativo);
                }
                Some(LodLevel::Ativo) => {}
                Some(_) if mask[i as usize] => by.entry(c).or_default().push(i),
                Some(_) => {}
            }
        }
        let mut n = 0;
        for (c, ids) in by {
            n += ids.len();
            match self.level(c) {
                LodLevel::Agregado => {
                    let region = self.grid.region(c);
                    let mini = aggregate_loose(
                        &region,
                        sim,
                        ctx.registry,
                        &ids,
                        self.grid.area(),
                        &self.aggregate.classes,
                        self.aggregate.time_s,
                    );
                    let mut s = self.take_summary(c, ctx);
                    s.merge(mini, &self.aggregate.classes);
                    self.aggregate.insert(s);
                }
                LodLevel::Reduzido => {
                    let Some(red) = self.reduced.get_mut(&c) else {
                        n -= ids.len();
                        continue;
                    };
                    let set = PreservedSet::capture(sim, ctx.registry, &ids);
                    sim.despawn_particles(&ids);
                    let new_ids = set.restore(&mut red.sim, ctx.registry);
                    for k in new_ids {
                        red.merged.remove(&k);
                    }
                }
                LodLevel::Ativo => {}
            }
        }
        n
    }

    /// Carrega do disco as regiões que voltaram a ficar perto.
    fn stream_in(&mut self, foci: &[Vec3], ctx: &LodContext, rep: &mut LodReport) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let near: Vec<RegionCoord> = self
            .on_disk
            .iter()
            .copied()
            .filter(|&c| {
                self.policy
                    .wants_loaded(self.grid.distance_to_foci(c, foci), false)
            })
            .collect();
        for c in near {
            match store.load(c) {
                Ok(Some(mut s)) => {
                    self.aggregate.catch_up(&mut s, ctx.climate);
                    self.aggregate.insert(s);
                    self.on_disk.remove(&c);
                    rep.loaded.push(c);
                }
                Ok(None) => {
                    self.on_disk.remove(&c);
                }
                Err(e) => rep.errors.push(e.to_string()),
            }
        }
    }

    /// Salva em disco e tira da memória as regiões agregadas que ficaram longe.
    fn stream_out(&mut self, foci: &[Vec3], rep: &mut LodReport) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let far: Vec<RegionCoord> = self
            .aggregate
            .regions
            .keys()
            .copied()
            .filter(|&c| {
                self.level(c) == LodLevel::Agregado
                    && !self
                        .policy
                        .wants_loaded(self.grid.distance_to_foci(c, foci), true)
            })
            .collect();
        for c in far {
            let Some(s) = self.aggregate.regions.get(&c) else {
                continue;
            };
            match store.save(s) {
                Ok(_) => {
                    self.aggregate.remove(c);
                    self.on_disk.insert(c);
                    rep.saved.push(c);
                }
                Err(e) => rep.errors.push(e.to_string()),
            }
        }
    }

    /// Um passo do mundo: streaming de entrada, trocas de nível pelos focos (câmeras ativas,
    /// jogador), partículas perdidas, `Sim` reduzidos, mundo agregado (`dt` do `Sim`) e
    /// streaming de saída.
    pub fn update(&mut self, sim: &mut Sim, foci: &[Vec3], ctx: &LodContext) -> LodReport {
        let mut rep = LodReport::default();
        self.step += 1;
        self.stream_in(foci, ctx, &mut rep);
        // candidatas: conhecidas + perto dos focos que existam no agregado/disco
        let mut cands: BTreeSet<RegionCoord> = self.levels.keys().copied().collect();
        let reach = self.policy.reduced_radius + self.policy.hysteresis;
        for c in self.grid.regions_near(foci, reach) {
            if self.aggregate.regions.contains_key(&c) || self.on_disk.contains(&c) {
                cands.insert(c);
            }
        }
        for c in cands {
            let cur = self.level(c);
            let want = self
                .policy
                .desired(self.grid.distance_to_foci(c, foci), cur);
            if want != cur
                && let Some(r) = self.set_level(c, want, sim, ctx)
            {
                rep.transitions.push(r);
            }
        }
        if self.policy.stray_check_every > 0
            && self
                .step
                .is_multiple_of(self.policy.stray_check_every as u64)
        {
            rep.strays_absorbed = self.absorb_strays(sim, ctx);
        }
        for red in self.reduced.values_mut() {
            if red.tick() {
                rep.reduced_steps += 1;
            }
        }
        self.pending_dt += sim.config.dt as f64;
        if self.pending_dt >= self.policy.aggregate_interval_s.max(0.0) as f64 {
            let dt = std::mem::take(&mut self.pending_dt);
            self.aggregate.advance(dt, ctx.climate);
        }
        self.stream_out(foci, &mut rep);
        rep
    }

    /// Leva todas as regiões ativas e reduzidas ao agregado (antes de um avanço de eras).
    pub fn aggregate_all(&mut self, sim: &mut Sim, ctx: &LodContext) -> Vec<TransitionRecord> {
        let coords: Vec<RegionCoord> = self
            .levels
            .iter()
            .filter(|(_, l)| **l != LodLevel::Agregado)
            .map(|(c, _)| *c)
            .collect();
        coords
            .into_iter()
            .filter_map(|c| self.set_level(c, LodLevel::Agregado, sim, ctx))
            .collect()
    }

    /// Avanço de eras: agrega tudo e avança o mundo agregado `dt_s` segundos (regiões em disco
    /// alcançam o tempo quando voltarem). O próximo `update` traz o detalhe de volta perto dos
    /// focos.
    pub fn fast_forward(
        &mut self,
        dt_s: f64,
        sim: &mut Sim,
        ctx: &LodContext,
    ) -> Vec<TransitionRecord> {
        let recs = self.aggregate_all(sim, ctx);
        let dt = dt_s + std::mem::take(&mut self.pending_dt);
        self.aggregate.advance(dt, ctx.climate);
        recs
    }

    /// Contabilidade de tudo que o gerenciador conhece: `Sim` principal, reduzidos, agregado
    /// na memória e população pendente (regiões em disco ficam de fora).
    pub fn totals(&self, sim: &Sim, registry: &MaterialRegistry) -> Ledger {
        let mut l = Ledger::of_sim(sim, registry);
        for r in self.reduced.values() {
            l.add(&Ledger::of_sim(&r.sim, registry));
            l.add(&Ledger::of_population(&r.pending_population));
        }
        l.add(&self.aggregate.totals());
        for p in self.pending_population.values() {
            l.add(&Ledger::of_population(p));
        }
        l
    }
}
