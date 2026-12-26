//! Agregação (partículas → números por região) e desagregação (números → partículas em
//! posições plausíveis), preservando massa por material, energia (térmica + cinética) e a
//! identidade dos corpos importantes.

use crate::classes::MaterialClasses;
use crate::region::Region;
use crate::summary::{MaterialAggregate, PopulationGroup, PreservedSet, RegionSummary};
use crate::terrain::{FlatTerrain, TerrainHeight, sample_stats};
use materials::MaterialRegistry;
use sim_core::{
    BodyId, DetRng, Dim, MaterialId, NONE_INDEX, ParticleDesc, ParticleFlags, Phase, Sim, Vec3,
};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// Ganchos de população: o `world` (que conhece espécies e o gerador de corpos) diz a espécie de
/// um corpo e recria indivíduos na desagregação.
pub trait PopulationHooks {
    /// Espécie de um corpo não importante (`None` = o corpo vira material solto).
    fn species_of(&self, body: BodyId, sim: &Sim) -> Option<String>;
    /// Recria `count` indivíduos da espécie dentro da região e devolve quantos criou.
    fn spawn(
        &self,
        species: &str,
        count: u32,
        region: &Region,
        sim: &mut Sim,
        rng: &mut DetRng,
    ) -> u32;
}

/// Opções da agregação.
#[derive(Clone, Copy)]
pub struct AggregateOptions<'a> {
    /// Corpos cuja identidade deve ser preservada (além dos marcados `IMPORTANT`).
    pub important_bodies: &'a [BodyId],
    /// Classes de material (estatísticas).
    pub classes: &'a MaterialClasses,
    /// Terreno (elevação média e rugosidade); `None` = 0.
    pub terrain: Option<&'a dyn TerrainHeight>,
    /// Ganchos de população.
    pub population: Option<&'a dyn PopulationHooks>,
    /// Tempo simulado atual, s.
    pub time_s: f64,
    /// Pega todas as partículas do `Sim`, não só as dentro da caixa (`Sim` de região reduzida).
    pub whole_sim: bool,
    /// Área horizontal da região, m².
    pub area_m2: f64,
}

/// Opções da desagregação.
#[derive(Clone, Copy)]
pub struct DisaggregateOptions<'a> {
    /// Terreno onde as camadas assentam.
    pub terrain: &'a dyn TerrainHeight,
    /// Escala do raio das partículas recriadas (1 = original; 2 = reduzido com 8× menos).
    pub radius_scale: f32,
    /// Ganchos de população (`None` = população fica pendente no relatório).
    pub population: Option<&'a dyn PopulationHooks>,
    /// Raio padrão para materiais sem raio registrado, m.
    pub default_radius: f32,
    /// Fração do raio usada como deslocamento aleatório horizontal (0 = grade perfeita).
    pub jitter: f32,
    /// Máximo de partículas soltas criadas (0 = sem limite). Passando disso, o raio das
    /// soltas cresce pelo mesmo fator em todos os materiais até caber, com a massa e a energia
    /// de cada material exatas (uma região que juntou décadas de água e biomassa no agregado
    /// não volta com centenas de milhares de grãos).
    pub max_loose: u32,
}

impl Default for DisaggregateOptions<'_> {
    fn default() -> Self {
        Self {
            terrain: &FlatTerrain(0.0),
            radius_scale: 1.0,
            population: None,
            default_radius: 0.05,
            jitter: 0.15,
            max_loose: 0,
        }
    }
}

/// Relatório da desagregação.
#[derive(Clone, Debug, Default)]
pub struct DisaggregateReport {
    /// Partículas soltas criadas (material, índice, raio original antes da escala).
    pub loose: Vec<(MaterialId, u32, f32)>,
    /// Índices novos das partículas guardadas, na ordem de `RegionSummary::preserved`.
    pub preserved: Vec<u32>,
    /// População que não foi recriada (sem ganchos): guarde e devolva na próxima agregação.
    pub pending_population: BTreeMap<String, PopulationGroup>,
    /// Materiais do resumo que não existem no registro (viraram `desconhecido`).
    pub unknown_materials: Vec<String>,
}

impl DisaggregateReport {
    /// Todos os índices criados (guardadas + soltas), ordenados.
    pub fn all_indices(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.preserved.clone();
        v.extend(self.loose.iter().map(|l| l.1));
        v.sort_unstable();
        v
    }
}

/// Marca as partículas que participam de alguma restrição.
pub fn constrained_mask(sim: &Sim) -> Vec<bool> {
    let n = sim.particles.len();
    let mut m = vec![false; n];
    let mut set = |i: u32| {
        if i != NONE_INDEX && (i as usize) < n {
            m[i as usize] = true;
        }
    };
    let c = &sim.constraints;
    for d in &c.distance {
        set(d.a);
        set(d.b);
    }
    for v in &c.volume {
        for &i in &v.p {
            set(i);
        }
    }
    for g in &c.shape {
        for &i in &g.particles {
            set(i);
        }
    }
    for x in &c.muscle {
        set(x.a);
        set(x.b);
    }
    for a in &c.angle {
        set(a.a);
        set(a.b);
        set(a.c);
    }
    for p in &c.pins {
        set(p.particle);
    }
    m
}

/// Partículas que precisam ser guardadas integralmente: corpos importantes (inteiros, se o
/// centro de massa estiver na região), partículas `IMPORTANT` soltas, fixas e cinemáticas.
/// Devolve (guardadas, corpos de população por espécie, soltas), todas em ordem crescente.
fn classify_particles(
    region: &Region,
    sim: &Sim,
    opts: &AggregateOptions,
) -> (
    Vec<u32>,
    BTreeMap<String, Vec<(BodyId, Vec<u32>)>>,
    Vec<u32>,
) {
    let p = &sim.particles;
    let inside = |i: u32| opts.whole_sim || region.bounds.contains(p.pos[i as usize]);
    // centro de cada corpo
    let mut centers: BTreeMap<BodyId, (Vec3, f32, Vec3, u32, bool)> = BTreeMap::new();
    for i in p.alive() {
        let k = i as usize;
        let b = p.body[k];
        if !b.is_some() {
            continue;
        }
        let m = if p.inv_mass[k] > 0.0 {
            1.0 / p.inv_mass[k]
        } else {
            0.0
        };
        let e = centers
            .entry(b)
            .or_insert((Vec3::ZERO, 0.0, Vec3::ZERO, 0, false));
        e.0 += p.pos[k] * m;
        e.1 += m;
        e.2 += p.pos[k];
        e.3 += 1;
        e.4 |= p.flags[k].contains(ParticleFlags::IMPORTANT);
    }
    let mut body_inside: BTreeMap<BodyId, (bool, bool)> = BTreeMap::new();
    for (b, (wp, m, sp, n, imp)) in &centers {
        let c = if *m > 0.0 {
            *wp / *m
        } else {
            *sp / (*n).max(1) as f32
        };
        let important = *imp || opts.important_bodies.contains(b);
        body_inside.insert(*b, (opts.whole_sim || region.bounds.contains(c), important));
    }
    let mut preserved = Vec::new();
    let mut loose = Vec::new();
    let mut pop: BTreeMap<String, BTreeMap<BodyId, Vec<u32>>> = BTreeMap::new();
    let mut species_cache: BTreeMap<BodyId, Option<String>> = BTreeMap::new();
    for i in p.alive() {
        let k = i as usize;
        let f = p.flags[k];
        let b = p.body[k];
        if !opts.whole_sim && f.contains(ParticleFlags::MANTIDA) {
            continue;
        }
        if b.is_some() {
            let (in_region, important) = body_inside.get(&b).copied().unwrap_or((false, false));
            if !in_region {
                continue;
            }
            if important {
                preserved.push(i);
                continue;
            }
            if let Some(h) = opts.population {
                let sp = species_cache
                    .entry(b)
                    .or_insert_with(|| h.species_of(b, sim))
                    .clone();
                if let Some(sp) = sp {
                    pop.entry(sp).or_default().entry(b).or_default().push(i);
                    continue;
                }
            }
        } else if !inside(i) {
            continue;
        }
        if f.contains(ParticleFlags::IMPORTANT)
            || f.contains(ParticleFlags::FIXED)
            || f.contains(ParticleFlags::KINEMATIC)
            || p.inv_mass[k] <= 0.0
        {
            preserved.push(i);
        } else if b.is_some() {
            // corpo comum sem espécie: guarda inteiro se tiver restrições (árvore, móvel)
            preserved.push(i);
        } else {
            loose.push(i);
        }
    }
    let pop = pop
        .into_iter()
        .map(|(sp, bodies)| (sp, bodies.into_iter().collect()))
        .collect();
    (preserved, pop, loose)
}

/// Soma partículas soltas nos totais por material do resumo e devolve a área em chamas (m²).
fn accumulate_loose(
    s: &mut RegionSummary,
    sim: &Sim,
    registry: &MaterialRegistry,
    loose: &[u32],
) -> f64 {
    let p = &sim.particles;
    let mut burning_area = 0.0f64;
    let mut fresh: BTreeMap<String, MaterialAggregate> = BTreeMap::new();
    let mut dmg: BTreeMap<String, f64> = BTreeMap::new();
    let mut phase_mass: BTreeMap<String, [f64; 3]> = BTreeMap::new();
    for &i in loose {
        let k = i as usize;
        if p.inv_mass[k] <= 0.0 {
            continue;
        }
        let m = 1.0 / p.inv_mass[k] as f64;
        let mid = p.material[k];
        let name = registry.name(mid).to_string();
        let c = sim.materials.get(mid).specific_heat as f64;
        let a = fresh
            .entry(name.clone())
            .or_insert_with(|| MaterialAggregate::empty(c, p.phase[k], 0.0, 0.0));
        a.mass += m;
        a.thermal_energy += m * c * p.temperature[k] as f64;
        a.particles += 1;
        a.particle_mass += m;
        a.radius += p.radius[k] as f64;
        a.water += crate::summary::water_of(p.moisture[k] as f64, m);
        a.fuel += p.fuel[k] as f64;
        *dmg.entry(name.clone()).or_insert(0.0) += p.damage[k] as f64 * m;
        phase_mass.entry(name).or_insert([0.0; 3])[p.phase[k] as usize] += m;
        if p.flags[k].contains(ParticleFlags::BURNING) {
            a.burning_mass += m;
            let r = p.radius[k] as f64;
            burning_area += std::f64::consts::PI * r * r;
        }
        s.kinetic_energy += 0.5 * m * p.vel[k].length_squared() as f64;
    }
    for (name, a) in fresh.iter_mut() {
        if a.particles > 0 {
            a.particle_mass /= a.particles as f64;
            a.radius /= a.particles as f64;
        }
        if a.mass > 0.0 {
            a.damage = dmg.get(name).copied().unwrap_or(0.0) / a.mass;
        }
        if let Some(pm) = phase_mass.get(name) {
            let k = (0..3)
                .max_by(|&x, &y| pm[x].total_cmp(&pm[y]).then(y.cmp(&x)))
                .unwrap_or(0);
            a.phase = match k {
                1 => Phase::Liquid,
                2 => Phase::Gas,
                _ => Phase::Solid,
            };
        }
    }
    for (name, a) in fresh {
        match s.materials.get_mut(&name) {
            Some(m) => {
                let total = m.mass + a.mass;
                if total > 0.0 {
                    m.radius = (m.radius * m.mass + a.radius * a.mass) / total;
                    m.particle_mass = (m.particle_mass * m.mass + a.particle_mass * a.mass) / total;
                    m.damage = (m.damage * m.mass + a.damage * a.mass) / total;
                }
                m.mass = total;
                m.thermal_energy += a.thermal_energy;
                m.particles += a.particles;
                m.water += a.water;
                m.fuel += a.fuel;
                m.burning_mass += a.burning_mass;
            }
            None => {
                s.materials.insert(name, a);
            }
        }
    }
    burning_area
}

/// Partículas que pertencem à região: soltas pela posição, de corpos pelo centro do corpo. As
/// [`ParticleFlags::MANTIDA`] não pertencem a nenhuma.
pub fn particles_of_region(region: &Region, sim: &Sim) -> Vec<u32> {
    let p = &sim.particles;
    let mut centers: BTreeMap<BodyId, (Vec3, u32)> = BTreeMap::new();
    for i in p.alive() {
        let k = i as usize;
        if p.body[k].is_some() {
            let e = centers.entry(p.body[k]).or_insert((Vec3::ZERO, 0));
            e.0 += p.pos[k];
            e.1 += 1;
        }
    }
    p.alive()
        .filter(|&i| {
            let k = i as usize;
            let b = p.body[k];
            let at = if b.is_some() {
                centers
                    .get(&b)
                    .map(|(s, n)| *s / (*n).max(1) as f32)
                    .unwrap_or(p.pos[k])
            } else {
                p.pos[k]
            };
            !p.flags[k].contains(ParticleFlags::MANTIDA) && region.bounds.contains(at)
        })
        .collect()
}

/// Agrega só as partículas soltas dadas (ex.: que entraram numa região agregada depois) num
/// resumo novo e as remove do `Sim`.
pub fn aggregate_loose(
    region: &Region,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    ids: &[u32],
    area_m2: f64,
    classes: &MaterialClasses,
    time_s: f64,
) -> RegionSummary {
    let mut s = RegionSummary::new(region.coord, region.bounds, area_m2);
    s.time_s = time_s;
    accumulate_loose(&mut s, sim, registry, ids);
    s.refresh_stats(classes);
    sim.despawn_particles(ids);
    s
}

/// Agrega a região: tira do `Sim` todas as partículas dela e devolve o resumo. Partículas
/// soltas viram totais por material; corpos importantes, fixas e corpos com restrições são
/// guardados integralmente; corpos de população (via ganchos) viram contagens por espécie.
pub fn aggregate(
    region: &Region,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    opts: &AggregateOptions,
) -> RegionSummary {
    let (preserved_ids, pop_bodies, loose) = classify_particles(region, sim, opts);
    let mut s = RegionSummary::new(region.coord, region.bounds, opts.area_m2);
    s.time_s = opts.time_s;
    let burning_area = accumulate_loose(&mut s, sim, registry, &loose);
    let p = &sim.particles;
    // população
    let mut pop_ids: Vec<u32> = Vec::new();
    for (sp, bodies) in &pop_bodies {
        let mut g = PopulationGroup::default();
        for (_, ids) in bodies {
            let mut mass = 0.0;
            let mut cap = 0.0;
            let mut e = 0.0;
            for &i in ids {
                let k = i as usize;
                if p.inv_mass[k] <= 0.0 {
                    continue;
                }
                let m = 1.0 / p.inv_mass[k] as f64;
                let c = sim.materials.get(p.material[k]).specific_heat as f64;
                mass += m;
                cap += m * c;
                e += m * c * p.temperature[k] as f64;
                s.kinetic_energy += 0.5 * m * p.vel[k].length_squared() as f64;
            }
            let one = PopulationGroup {
                count: 1.0,
                mass_per_individual: mass,
                specific_heat: if mass > 0.0 { cap / mass } else { 3500.0 },
                temperature: if cap > 0.0 { e / cap } else { 37.0 },
            };
            g.merge(&one);
            pop_ids.extend(ids.iter().copied());
        }
        s.population.insert(sp.clone(), g);
    }
    s.preserved = PreservedSet::capture(sim, registry, &preserved_ids);
    // terreno
    if let Some(t) = opts.terrain {
        let b = region.bounds;
        let two_d = sim.config.dim == Dim::D2;
        let z = if two_d { sim.config.plane_z } else { b.min.z };
        let (mean, std) = sample_stats(t, b.min.x, b.max.x, z, b.max.z, 8, two_d);
        s.elevation_mean = mean;
        s.elevation_initial = mean;
        s.roughness = std;
    }
    s.burning_fraction = (burning_area / s.area_m2.max(1e-9)).min(1.0);
    s.refresh_stats(opts.classes);
    // tira tudo do Sim
    let mut all: Vec<u32> = preserved_ids;
    all.extend(loose);
    all.extend(pop_ids);
    all.sort_unstable();
    sim.despawn_particles(&all);
    s
}

/// Coluna de assentamento da desagregação.
struct Column {
    x: f32,
    z: f32,
    top: f32,
}

/// Monta as colunas de assentamento cobrindo a caixa da região.
fn columns(
    region: &Region,
    cell: f32,
    two_d: bool,
    plane_z: f32,
    t: &dyn TerrainHeight,
) -> Vec<Column> {
    let b = region.bounds;
    let nx = ((b.size().x / cell).floor() as i32).max(1);
    let nz = if two_d {
        1
    } else {
        ((b.size().z / cell).floor() as i32).max(1)
    };
    let dx = b.size().x / nx as f32;
    let dz = if two_d { 0.0 } else { b.size().z / nz as f32 };
    let mut out = Vec::with_capacity((nx * nz) as usize);
    for iz in 0..nz {
        for ix in 0..nx {
            let x = b.min.x + (ix as f32 + 0.5) * dx;
            let z = if two_d {
                plane_z
            } else {
                b.min.z + (iz as f32 + 0.5) * dz
            };
            let mut top = t.height_at(x, z);
            if region.bounds.min.y > -1.0e3 {
                top = top.max(region.bounds.min.y);
            }
            out.push(Column { x, z, top });
        }
    }
    out
}

/// Desagrega: recria as partículas guardadas (idênticas) e gera partículas soltas por material
/// em camadas plausíveis (sólidos e granulares assentam no terreno por densidade, líquidos
/// enchem primeiro as depressões, gases ficam por cima), com massa total exata por material e
/// temperaturas ajustadas para que a energia térmica + a cinética agregada batam.
pub fn disaggregate(
    summary: &RegionSummary,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    rng: &mut DetRng,
    opts: &DisaggregateOptions,
) -> DisaggregateReport {
    let mut rep = DisaggregateReport {
        preserved: summary.preserved.restore(sim, registry),
        ..DisaggregateReport::default()
    };
    let region = Region {
        coord: summary.coord,
        bounds: summary.bounds,
    };
    let two_d = sim.config.dim == Dim::D2;
    let plane_z = sim.config.plane_z;
    let scale = opts.radius_scale.max(0.01);
    // materiais com massa, na ordem de assentamento
    struct Plan {
        name: String,
        id: MaterialId,
        agg: MaterialAggregate,
        radius: f32,
        base_radius: f32,
        count: u32,
        each: f32,
        density: f32,
        phase: Phase,
    }
    let mut plans: Vec<Plan> = Vec::new();
    let mut total_cap = 0.0f64;
    for (name, a) in &summary.materials {
        if a.mass <= 0.0 {
            continue;
        }
        let id = match registry.try_id(name) {
            Some(id) => id,
            None => {
                rep.unknown_materials.push(name.clone());
                MaterialId::UNKNOWN
            }
        };
        let par = *sim.materials.get(id);
        let base_radius = if a.radius > 0.0 {
            a.radius as f32
        } else {
            opts.default_radius
        };
        let radius = base_radius * scale;
        let ref_mass = if a.particle_mass > 0.0 {
            a.particle_mass
        } else {
            let r = base_radius as f64;
            par.density as f64 * 4.0 / 3.0 * std::f64::consts::PI * r * r * r
        };
        let big = ref_mass * (scale as f64).powi(3);
        let count = ((a.mass / big.max(1e-12)).round() as u64).clamp(1, 5_000_000) as u32;
        let phase = if par.default_phase == a.phase {
            par.default_phase
        } else {
            a.phase
        };
        total_cap += a.mass * par.specific_heat.max(1.0) as f64;
        plans.push(Plan {
            name: name.clone(),
            id,
            agg: a.clone(),
            radius,
            base_radius,
            count,
            each: (a.mass / count as f64) as f32,
            density: par.density,
            phase,
        });
    }
    // orçamento de partículas soltas: raio maior (mesmo fator para todos), massa exata
    let total: u64 = plans.iter().map(|p| p.count as u64).sum();
    if opts.max_loose > 0 && total > opts.max_loose as u64 {
        let f = (total as f64 / opts.max_loose as f64).cbrt();
        for p in &mut plans {
            let n = ((p.count as f64) / (f * f * f)).round().max(1.0) as u32;
            p.count = n;
            p.each = (p.agg.mass / n as f64) as f32;
            p.radius *= f as f32;
            p.base_radius *= f as f32;
        }
    }
    // energia cinética agregada vira calor, repartida pela capacidade térmica
    let ke_per_cap = if total_cap > 0.0 {
        summary.kinetic_energy / total_cap
    } else {
        0.0
    };
    let rank = |p: &Plan| -> u8 {
        if p.phase == Phase::Gas {
            2
        } else if p.phase == Phase::Liquid {
            1
        } else {
            0
        }
    };
    plans.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then(b.density.total_cmp(&a.density))
            .then(a.name.cmp(&b.name))
    });
    let cell = plans
        .iter()
        .map(|p| p.radius * 2.0)
        .fold(0.0f32, f32::max)
        .max(1e-3);
    let mut cols = columns(&region, cell, two_d, plane_z, opts.terrain);
    let ncols = cols.len();
    for plan in &plans {
        let par = *sim.materials.get(plan.id);
        let c = par.specific_heat.max(1.0) as f64;
        let t = (plan.agg.thermal_energy / (plan.agg.mass * c) + ke_per_cap) as f32;
        let moisture = plan.agg.moisture() as f32;
        // combustível em chamas: a fração da massa que queimava ou a fração da área em chamas
        // do agregado (o que for maior)
        let combustible = par.heat_value > 0.0 && par.ignition_point.is_finite();
        let mut burning = if plan.agg.mass > 0.0 {
            plan.agg.burning_mass / plan.agg.mass
        } else {
            0.0
        };
        if combustible {
            burning = burning.max(summary.burning_fraction);
        }
        let burning_n = (burning.clamp(0.0, 1.0) * plan.count as f64).round() as u32;
        let mut fuel_each = (plan.agg.fuel / plan.count as f64) as f32;
        if combustible && fuel_each <= 0.0 {
            let wf = (moisture * materials::WATER_MASS_FRACTION).clamp(0.0, 1.0);
            fuel_each = 0.8 * plan.each * (1.0 - wf);
        }
        let r = plan.radius;
        let d = 2.0 * r;
        // vagas por camada numa coluna
        let per_side = ((cell / d).floor() as u32).max(1);
        let per_layer = if two_d { per_side } else { per_side * per_side };
        let slot_pos = |col: &Column, slot: u32, rng: &mut DetRng| -> (f32, f32) {
            let sx = slot % per_side;
            let sz = slot / per_side;
            let off = |s: u32| (s as f32 + 0.5) * d - per_side as f32 * d * 0.5;
            let j = opts.jitter * r;
            let jx = rng.range_f32(-j, j);
            let jz = if two_d { 0.0 } else { rng.range_f32(-j, j) };
            let x = col.x + off(sx) + jx;
            let z = if two_d { col.z } else { col.z + off(sz) + jz };
            (x, z)
        };
        let mut placed = 0u32;
        let spawn = |pos: Vec3, sim: &mut Sim, rep: &mut DisaggregateReport, k: u32| {
            let mut flags = ParticleFlags::NONE;
            if k < burning_n {
                flags.insert(ParticleFlags::BURNING);
            }
            let idx = sim.spawn_particle(ParticleDesc {
                pos,
                vel: Vec3::ZERO,
                mass: plan.each,
                radius: r,
                material: plan.id,
                temperature: t,
                moisture,
                fuel: fuel_each,
                phase: plan.phase,
                body: BodyId::NONE,
                flags,
            });
            sim.particles.damage[idx as usize] = plan.agg.damage as f32;
            rep.loose.push((plan.id, idx, plan.base_radius));
        };
        match plan.phase {
            Phase::Liquid => {
                // enche primeiro a coluna mais baixa (fundo das depressões)
                let mut heap: BinaryHeap<Reverse<(i64, usize)>> = BinaryHeap::new();
                let key = |top: f32| (top as f64 * 1.0e4).round() as i64;
                for (k, col) in cols.iter().enumerate() {
                    heap.push(Reverse((key(col.top), k)));
                }
                let mut fill = vec![0u32; ncols];
                while placed < plan.count {
                    let Some(Reverse((_, k))) = heap.pop() else {
                        break;
                    };
                    let take = (per_layer - fill[k]).min(plan.count - placed);
                    for s in 0..take {
                        let slot = fill[k] + s;
                        let (x, z) = slot_pos(&cols[k], slot, rng);
                        let y = cols[k].top + r;
                        spawn(Vec3::new(x, y, z), sim, &mut rep, placed);
                        placed += 1;
                    }
                    fill[k] += take;
                    if fill[k] >= per_layer {
                        fill[k] = 0;
                        cols[k].top += d;
                    }
                    heap.push(Reverse((key(cols[k].top), k)));
                }
                for (k, f) in fill.iter().enumerate() {
                    if *f > 0 {
                        cols[k].top += d;
                    }
                }
            }
            Phase::Gas => {
                // nuvem acima do ponto mais alto
                let top = cols.iter().map(|c| c.top).fold(f32::NEG_INFINITY, f32::max) + 4.0 * r;
                let mut layer = 0u32;
                while placed < plan.count {
                    for col in cols.iter() {
                        for slot in 0..per_layer {
                            if placed >= plan.count {
                                break;
                            }
                            let (x, z) = slot_pos(col, slot, rng);
                            let y = top + r + layer as f32 * d * 1.5;
                            spawn(Vec3::new(x, y, z), sim, &mut rep, placed);
                            placed += 1;
                        }
                    }
                    layer += 1;
                }
            }
            Phase::Solid => {
                // camadas uniformes acompanhando o terreno
                while placed < plan.count {
                    let remaining = plan.count - placed;
                    let full = remaining >= per_layer * ncols as u32;
                    // camada incompleta: começa pelas colunas mais baixas
                    let mut order: Vec<usize> = (0..ncols).collect();
                    if !full {
                        order.sort_by(|&a, &b| cols[a].top.total_cmp(&cols[b].top).then(a.cmp(&b)));
                    }
                    let mut used = vec![false; ncols];
                    'outer: for slot in 0..per_layer {
                        for &k in &order {
                            if placed >= plan.count {
                                break 'outer;
                            }
                            let (x, z) = slot_pos(&cols[k], slot, rng);
                            let y = cols[k].top + r;
                            spawn(Vec3::new(x, y, z), sim, &mut rep, placed);
                            used[k] = true;
                            placed += 1;
                        }
                    }
                    for (k, u) in used.iter().enumerate() {
                        if *u {
                            cols[k].top += d;
                        }
                    }
                }
            }
        }
    }
    // população
    for (sp, g) in &summary.population {
        let n = g.count.round().max(0.0) as u32;
        match opts.population {
            Some(h) if n > 0 => {
                let made = h.spawn(sp, n, &region, sim, rng);
                if made < n {
                    let mut rest = g.clone();
                    rest.count = (n - made) as f64;
                    rep.pending_population.insert(sp.clone(), rest);
                }
            }
            _ => {
                if g.count > 0.0 {
                    rep.pending_population.insert(sp.clone(), g.clone());
                }
            }
        }
    }
    rep
}

/// Partículas vivas do `Sim` dentro da caixa (ou todas), separadas por região de uma grade
/// em 2D/colunas/células (usado para achar partículas que entraram em regiões não ativas).
pub fn particles_by_region(
    sim: &Sim,
    grid: &crate::region::RegionGrid,
) -> BTreeMap<crate::region::RegionCoord, Vec<u32>> {
    let mut out: BTreeMap<crate::region::RegionCoord, Vec<u32>> = BTreeMap::new();
    for i in sim.particles.alive() {
        let c = grid.coord_of(sim.particles.pos[i as usize]);
        out.entry(c).or_default().push(i);
    }
    out
}

/// Conjunto ordenado de corpos com alguma partícula `IMPORTANT`.
pub fn important_bodies_in(sim: &Sim) -> BTreeSet<BodyId> {
    let p = &sim.particles;
    p.alive()
        .filter(|&i| {
            let k = i as usize;
            p.body[k].is_some() && p.flags[k].contains(ParticleFlags::IMPORTANT)
        })
        .map(|i| p.body[i as usize])
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::region::RegionCoord;
    use sim_core::Quat;

    /// Cubo de oito partículas em `c`, já virado quase de cabeça para baixo, com a rotação dele no grupo.
    fn cubo_virado(sim: &mut Sim, material: MaterialId, c: Vec3) -> Vec<u32> {
        let q = Quat::from_rotation_z(3.1);
        let ids: Vec<u32> = (0..8u32)
            .map(|k| {
                let d = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32) - 0.5;
                sim.spawn_particle(ParticleDesc {
                    pos: c + d * 0.1,
                    radius: 0.05,
                    body: BodyId(900),
                    material,
                    ..Default::default()
                })
            })
            .collect();
        sim.add_shape_group(&ids, 1.0, false);
        for &i in &ids {
            let k = i as usize;
            sim.particles.pos[k] = c + q * (sim.particles.pos[k] - c);
            sim.particles.prev[k] = sim.particles.pos[k];
        }
        *sim.shape_rotations.last_mut().expect("grupo") = q;
        ids
    }

    /// Quanto o cubo se mexe em `n` passos sem gravidade (nada o empurra), m.
    fn mexe(sim: &mut Sim, ids: &[u32], n: u32) -> f32 {
        let antes: Vec<Vec3> = ids.iter().map(|&i| sim.particles.pos[i as usize]).collect();
        sim.config.gravity = Vec3::ZERO;
        sim.config.air_density = 0.0;
        sim.step_n(n);
        ids.iter()
            .zip(antes)
            .map(|(&i, a)| sim.particles.pos[i as usize].distance(a))
            .fold(0.0, f32::max)
    }

    /// Agregar uma região tira os grupos dela; os que ficam guardam a própria rotação.
    #[test]
    fn agregar_nao_troca_a_rotacao_dos_que_ficam() {
        let reg = MaterialRegistry::builtin();
        let mut sim = Sim::new(Default::default());
        sim.materials = reg.table();
        let m = reg.id("madeira");
        let saem: Vec<u32> = (0..2)
            .map(|k| {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(k as f32 * 0.1, 5.0, 0.0),
                    radius: 0.05,
                    material: m,
                    ..Default::default()
                })
            })
            .collect();
        sim.add_shape_group(&saem, 1.0, false);
        let cubo = cubo_virado(&mut sim, m, Vec3::Y);
        let giro = sim.shape_rotations[1];
        let regiao = Region {
            coord: RegionCoord::default(),
            bounds: sim_core::Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)),
        };
        let classes = MaterialClasses::default();
        aggregate_loose(&regiao, &mut sim, &reg, &saem, 1.0, &classes, 0.0);
        let certa = sim.shape_rotations.first() == Some(&giro);
        let d = mexe(&mut sim, &cubo, 1);
        println!("o cubo andou {d:.4} m num passo");
        assert!(certa, "rotação de outro grupo; o cubo andou {d} m");
        assert!(d < 1e-3, "{d}");
    }
}
