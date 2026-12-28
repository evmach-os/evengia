//! Motor de transições: aplica as regras de [`RuleSet`] às partículas de um [`Sim`].
//!
//! Roda depois de `Sim::step` (o solver já difundiu temperatura e umidade): troca material e
//! fase mantendo a massa (com patamar de calor latente), acende, queima (consome combustível,
//! libera calor, solta fumaça), apaga, seca, evapora, absorve água de vizinhas, irradia calor e
//! dissipa fumaça. Emite `SimEvent::PhaseChange`, `Ignition` e `Extinguish` em `sim.events`.
//! O calor que as chamas mandam longe (radiação e coluna de gases quentes, frações de `Burn`) é
//! juntado durante a passada e entregue no fim dela ([`crate::chama`]).
//!
//! Determinismo: as partículas são visitadas em ordem crescente de índice, as regras na ordem
//! do arquivo, as vizinhas pela ordem fixa da [`SpatialGrid`] própria; partículas removidas e
//! criadas ficam para o fim do passo (removidas em ordem crescente, criadas na ordem da fila
//! de emissões, que é um `BTreeMap` por (fonte, material)). Sorteios só com [`DetRng`].

use crate::def::QueimaDef;
use crate::registry::MaterialRegistry;
use crate::rules::{Action, Condition, RuleSet};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::grid::SpatialGrid;
use sim_core::{
    DetRng, Dim, MaterialId, MaterialParams, MaterialTable, ParticleDesc, ParticleFlags, Particles,
    Phase, Sim, SimEvent, Vec3,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// Constante de Stefan-Boltzmann, W/(m²·K⁴).
const STEFAN_BOLTZMANN: f32 = 5.670_374e-8;
/// 0 °C em kelvin.
const KELVIN: f32 = 273.15;
/// Massa mínima de uma partícula, kg.
const MIN_MASS: f32 = 1e-6;
/// Massa abaixo da qual uma partícula doadora é consumida inteira, kg.
const CONSUME_MASS: f32 = 1e-5;
/// Fração da massa que é água numa partícula com umidade 1 (convenção do `sim-core`: a água
/// contida é `umidade × WATER_MASS_FRACTION × massa`).
pub const WATER_MASS_FRACTION: f32 = sim_core::solver::params::WATER_FRACTION;
/// Rótulo do gerador próprio.
const RNG_LABEL: u64 = 0x7472_616e_7369_7469;
/// Máximo de partículas emitidas por fonte e material num passo.
const MAX_EMIT_PER_STEP: u32 = 8;

/// Contadores do motor (por passo em [`TransitionEngine::last`], acumulados em
/// [`TransitionEngine::total`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TransitionStats {
    /// Trocas de material ou fase.
    pub phase_changes: u64,
    /// Ignições.
    pub ignitions: u64,
    /// Fogos apagados.
    pub extinctions: u64,
    /// Partículas criadas (fumaça, vapor, emissões).
    pub spawned: u64,
    /// Partículas removidas (dissipadas ou absorvidas inteiras).
    pub despawned: u64,
    /// Combustível queimado, kg.
    pub fuel_burned_kg: f64,
    /// Calor liberado pela combustão, J.
    pub heat_released_j: f64,
    /// Parte do calor da combustão perdida para o ar, J.
    pub heat_to_air_j: f64,
    /// Massa que virou partículas de fumaça/emissão, kg.
    pub emitted_kg: f64,
    /// Massa queimada que virou gás invisível, kg.
    pub gas_to_air_kg: f64,
    /// Água evaporada, kg.
    pub evaporated_kg: f64,
    /// Água absorvida de vizinhas, kg.
    pub absorbed_kg: f64,
    /// Massa removida por dissipação, kg.
    pub dissipated_kg: f64,
    /// Calor latente líquido absorvido pelas trocas de fase (negativo = liberado), J.
    pub latent_heat_j: f64,
    /// Calor trocado por radiação, J.
    pub radiated_j: f64,
    /// Calor de fontes/sumidouros externos (`Heat`), J.
    pub external_heat_j: f64,
    /// Calor das chamas recebido a distância (radiação da chama e coluna de gases quentes), J.
    #[serde(default)]
    pub flame_heat_j: f64,
}

impl TransitionStats {
    /// Soma `o` nestes contadores.
    pub fn add(&mut self, o: &TransitionStats) {
        self.phase_changes += o.phase_changes;
        self.ignitions += o.ignitions;
        self.extinctions += o.extinctions;
        self.spawned += o.spawned;
        self.despawned += o.despawned;
        self.fuel_burned_kg += o.fuel_burned_kg;
        self.heat_released_j += o.heat_released_j;
        self.heat_to_air_j += o.heat_to_air_j;
        self.emitted_kg += o.emitted_kg;
        self.gas_to_air_kg += o.gas_to_air_kg;
        self.evaporated_kg += o.evaporated_kg;
        self.absorbed_kg += o.absorbed_kg;
        self.dissipated_kg += o.dissipated_kg;
        self.latent_heat_j += o.latent_heat_j;
        self.radiated_j += o.radiated_j;
        self.external_heat_j += o.external_heat_j;
        self.flame_heat_j += o.flame_heat_j;
    }
}

/// Estado de uma regra numa partícula (tempo acumulado e calor latente em andamento).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleProgress {
    /// Material da partícula quando o estado começou (troca de material zera o estado).
    pub material: MaterialId,
    /// Tempo acumulado com as condições verdadeiras, s.
    pub held_s: f32,
    /// Energia acumulada no patamar de calor latente, J.
    pub latent_j: f32,
}

/// Emissão pendente de uma fonte (massa acumulada até formar partículas inteiras).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PendingEmit {
    /// Massa acumulada, kg.
    pub mass: f32,
    /// Energia térmica acumulada (relativa a 0 °C, calor específico do material emitido), J.
    pub energy: f32,
    /// Massa de cada partícula, kg.
    pub particle_mass: f32,
    /// Raio de cada partícula, m.
    pub radius: f32,
    /// Velocidade de saída para cima, m/s.
    pub speed: f32,
}

#[derive(Clone, Copy, Debug)]
enum Prop {
    Melting,
    Boiling,
    Ignition,
}

#[derive(Clone, Copy, Debug)]
enum TempRef {
    Fixed(f32),
    Rel(Prop, f32),
}

impl TempRef {
    fn resolve(self, p: &MaterialParams) -> f32 {
        match self {
            TempRef::Fixed(v) => v,
            TempRef::Rel(Prop::Melting, d) => p.melting_point + d,
            TempRef::Rel(Prop::Boiling, d) => p.boiling_point + d,
            TempRef::Rel(Prop::Ignition, d) => p.ignition_point + d,
        }
    }
}

#[derive(Clone, Debug)]
enum CCond {
    Above(TempRef),
    Below(TempRef),
    MoistAbove(f32),
    MoistBelow(f32),
    FuelAbove(f32),
    FuelBelow(f32),
    FuelShareBelow(f32),
    DamageAbove(f32),
    DamageBelow(f32),
    Phase(Phase),
    Burning(bool),
    Combustible,
    Near {
        mats: Vec<MaterialId>,
        radius: f32,
        min: u32,
    },
    NotNear {
        mats: Vec<MaterialId>,
        radius: f32,
    },
}

impl CCond {
    fn is_temp(&self) -> bool {
        matches!(self, CCond::Above(_) | CCond::Below(_))
    }

    fn is_near(&self) -> bool {
        matches!(self, CCond::Near { .. } | CCond::NotNear { .. })
    }

    /// A condição vale para a partícula? `None` = depende das vizinhas.
    #[inline]
    fn vale(&self, p: &Particles, par: &MaterialParams, i: usize) -> Option<bool> {
        Some(match self {
            CCond::Above(r) => p.temperature[i] > r.resolve(par),
            CCond::Below(r) => p.temperature[i] < r.resolve(par),
            CCond::MoistAbove(v) => p.moisture[i] > *v,
            CCond::MoistBelow(v) => p.moisture[i] < *v,
            CCond::FuelAbove(v) => p.fuel[i] > *v,
            CCond::FuelBelow(v) => p.fuel[i] < *v,
            CCond::FuelShareBelow(v) => p.fuel[i] * p.inv_mass[i] < *v,
            CCond::DamageAbove(v) => p.damage[i] > *v,
            CCond::DamageBelow(v) => p.damage[i] < *v,
            CCond::Phase(ph) => p.phase[i] == *ph,
            CCond::Burning(b) => p.flags[i].contains(ParticleFlags::BURNING) == *b,
            CCond::Combustible => par.ignition_point.is_finite() && par.heat_value > 0.0,
            CCond::Near { .. } | CCond::NotNear { .. } => return None,
        })
    }
}

#[derive(Clone, Debug)]
enum CAction {
    Become {
        to: MaterialId,
        phase: Option<Phase>,
        latent: f32,
        fuel_fraction: Option<f32>,
        keep_burning: bool,
        resize: bool,
    },
    SetPhase {
        phase: Phase,
        latent: f32,
    },
    Ignite {
        fuel_fraction: f32,
        cap: bool,
    },
    Extinguish,
    CoolWith {
        from: Vec<MaterialId>,
        radius: f32,
        floor: f32,
    },
    Release,
    Burn {
        rate: f32,
        max_t: f32,
        share_radius: f32,
        share_fraction: f32,
        smoke: Option<MaterialId>,
        smoke_fraction: f32,
        smoke_pm: f32,
        smoke_r: f32,
        wet_penalty: f32,
        /// Frações da chama a distância (já reduzidas para caber com `share_fraction`).
        radiant: f32,
        plume: f32,
        reach: f32,
    },
    Replenish {
        target: f32,
        rate: f32,
    },
    DryByHeat {
        boiling: f32,
        latent: f32,
        por_umidade: f32,
        emit: Option<MaterialId>,
        pm: f32,
    },
    Evaporate {
        rate: f32,
        ref_t: f32,
        latent: f32,
        cooling: f32,
        emit: Option<MaterialId>,
    },
    Absorb {
        from: Vec<MaterialId>,
        radius: f32,
        rate: f32,
    },
    Emit {
        mat: MaterialId,
        rate: f32,
        pm: f32,
        radius: f32,
        speed: f32,
        temperature: Option<f32>,
        take: bool,
    },
    Heat(f32),
    Radiate {
        radius: f32,
        emissivity: f32,
    },
    Dissipate,
}

#[derive(Clone, Debug)]
struct CRule {
    hold_s: f32,
    conds: Vec<CCond>,
    actions: Vec<CAction>,
    latent_ref: Option<TempRef>,
    latent_sign: f32,
    /// Pode procurar vizinhas de qualquer material (queima, que reparte calor, ou irradia; e acender,
    /// que põe a regra de queima para rodar na mesma passada).
    vizinhas: bool,
    /// Procura vizinhas dos materiais-fonte.
    fontes: bool,
    /// Só muda água aos poucos (beber, evaporar, repor a seiva): roda na vez do grupo da partícula, com o
    /// tempo todo do rodízio.
    morna: bool,
}

impl CRule {
    fn new(
        hold_s: f32,
        conds: Vec<CCond>,
        actions: Vec<CAction>,
        latent_ref: Option<TempRef>,
        latent_sign: f32,
    ) -> Self {
        let vizinhas = actions.iter().any(|a| {
            matches!(
                a,
                CAction::Burn { .. } | CAction::Radiate { .. } | CAction::Ignite { .. }
            )
        });
        let fontes = conds.iter().any(CCond::is_near)
            || actions
                .iter()
                .any(|a| matches!(a, CAction::Absorb { .. } | CAction::CoolWith { .. }));
        let morna = hold_s <= 0.0
            && latent_ref.is_none()
            && actions.iter().all(|a| {
                matches!(
                    a,
                    CAction::Absorb { .. } | CAction::Evaporate { .. } | CAction::Replenish { .. }
                )
            });
        Self {
            hold_s,
            conds,
            actions,
            latent_ref,
            latent_sign,
            vizinhas,
            fontes,
            morna,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Compiled {
    fingerprint: u64,
    rules: Vec<CRule>,
    by_material: Vec<Vec<u16>>,
    max_radius: f32,
    /// Materiais procurados nas vizinhas (`Absorb.from`, `Near`/`NotNear`), ordenados.
    sources: Vec<MaterialId>,
    /// Fluxo máximo de calor de chama sobre a superfície de cada material, W/m² (índice do
    /// material; `Ignite.flame_flux_max` da primeira regra que acende o material).
    flux_cap: Vec<f32>,
    /// Queima de cada material (índice do material).
    queima: Vec<QueimaDef>,
}

fn temp_ref(c: &Condition) -> Option<TempRef> {
    Some(match c {
        Condition::TemperatureAbove(v) | Condition::TemperatureBelow(v) => TempRef::Fixed(*v),
        Condition::AboveMelting(d) | Condition::BelowMelting(d) => TempRef::Rel(Prop::Melting, *d),
        Condition::AboveBoiling(d) | Condition::BelowBoiling(d) => TempRef::Rel(Prop::Boiling, *d),
        Condition::AboveIgnition(d) | Condition::BelowIgnition(d) => {
            TempRef::Rel(Prop::Ignition, *d)
        }
        _ => return None,
    })
}

fn sign(v: f32) -> f32 {
    if v > 0.0 {
        1.0
    } else if v < 0.0 {
        -1.0
    } else {
        0.0
    }
}

fn compile(rules: &RuleSet, reg: &MaterialRegistry) -> Compiled {
    let ids = |names: &[String], rule: &str| -> Vec<MaterialId> {
        let mut v: Vec<MaterialId> = names
            .iter()
            .filter_map(|n| {
                let id = reg.try_id(n);
                if id.is_none() {
                    tracing::warn!("regra `{rule}`: material `{n}` não existe e foi ignorado");
                }
                id
            })
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    };
    let opt_id = |name: &Option<String>, rule: &str| -> Option<MaterialId> {
        name.as_ref().and_then(|n| {
            let id = reg.try_id(n);
            if id.is_none() {
                tracing::warn!("regra `{rule}`: material `{n}` não existe; emissão desligada");
            }
            id
        })
    };
    let mut out = Compiled {
        fingerprint: reg.fingerprint(),
        rules: Vec::new(),
        by_material: vec![Vec::new(); reg.len()],
        max_radius: 0.0,
        sources: Vec::new(),
        flux_cap: vec![crate::chama::FLUXO_MAX; reg.len()],
        queima: reg.defs().iter().map(|d| d.queima).collect(),
    };
    let mut cap_definido = vec![false; reg.len()];
    for r in rules.rules.iter().filter(|r| r.enabled) {
        if out.rules.len() >= u16::MAX as usize {
            tracing::warn!("mais de {} regras: as excedentes foram ignoradas", u16::MAX);
            break;
        }
        let filter = ids(&r.materials, &r.name);
        if !r.materials.is_empty() && filter.is_empty() {
            continue;
        }
        let mut conds = Vec::new();
        for c in &r.when {
            let cc = match c {
                Condition::TemperatureAbove(_)
                | Condition::AboveMelting(_)
                | Condition::AboveBoiling(_)
                | Condition::AboveIgnition(_) => {
                    CCond::Above(temp_ref(c).unwrap_or(TempRef::Fixed(0.0)))
                }
                Condition::TemperatureBelow(_)
                | Condition::BelowMelting(_)
                | Condition::BelowBoiling(_)
                | Condition::BelowIgnition(_) => {
                    CCond::Below(temp_ref(c).unwrap_or(TempRef::Fixed(0.0)))
                }
                Condition::MoistureAbove(v) => CCond::MoistAbove(*v),
                Condition::MoistureBelow(v) => CCond::MoistBelow(*v),
                Condition::FuelAbove(v) => CCond::FuelAbove(*v),
                Condition::FuelBelow(v) => CCond::FuelBelow(*v),
                Condition::FuelShareBelow(v) => CCond::FuelShareBelow(*v),
                Condition::DamageAbove(v) => CCond::DamageAbove(*v),
                Condition::DamageBelow(v) => CCond::DamageBelow(*v),
                Condition::Phase(p) => CCond::Phase(*p),
                Condition::Burning(b) => CCond::Burning(*b),
                Condition::Combustible => CCond::Combustible,
                Condition::Near {
                    materials,
                    radius,
                    min_count,
                } => CCond::Near {
                    mats: ids(materials, &r.name),
                    radius: *radius,
                    min: (*min_count).max(1),
                },
                Condition::NotNear { materials, radius } => CCond::NotNear {
                    mats: ids(materials, &r.name),
                    radius: *radius,
                },
            };
            out.max_radius = out.max_radius.max(c.radius());
            if let CCond::Near { mats, .. } | CCond::NotNear { mats, .. } = &cc {
                out.sources.extend(mats.iter().copied());
            }
            conds.push(cc);
        }
        let mut actions = Vec::new();
        let mut latent_sign = 0.0;
        let mut ok = true;
        let mut teto_regra: Option<f32> = None;
        for a in &r.then {
            out.max_radius = out.max_radius.max(a.radius());
            let ca = match a {
                Action::Become {
                    material,
                    phase,
                    latent_heat,
                    fuel_fraction,
                    keep_burning,
                    resize,
                } => {
                    let Some(to) = reg.try_id(material) else {
                        tracing::warn!(
                            "regra `{}`: material de destino `{material}` não existe; regra \
                             desligada",
                            r.name
                        );
                        ok = false;
                        break;
                    };
                    if latent_sign == 0.0 {
                        latent_sign = sign(*latent_heat);
                    }
                    CAction::Become {
                        to,
                        phase: *phase,
                        latent: *latent_heat,
                        fuel_fraction: *fuel_fraction,
                        keep_burning: *keep_burning,
                        resize: *resize,
                    }
                }
                Action::SetPhase { phase, latent_heat } => {
                    if latent_sign == 0.0 {
                        latent_sign = sign(*latent_heat);
                    }
                    CAction::SetPhase {
                        phase: *phase,
                        latent: *latent_heat,
                    }
                }
                Action::Ignite {
                    fuel_fraction,
                    cap_fuel,
                    flame_flux_max,
                } => {
                    if teto_regra.is_none() {
                        teto_regra = Some(if *flame_flux_max > 0.0 {
                            *flame_flux_max
                        } else {
                            crate::chama::FLUXO_MAX
                        });
                    }
                    CAction::Ignite {
                        fuel_fraction: *fuel_fraction,
                        cap: *cap_fuel,
                    }
                }
                Action::Extinguish => CAction::Extinguish,
                Action::Release => CAction::Release,
                Action::Burn {
                    rate,
                    max_temperature,
                    share_radius,
                    share_fraction,
                    smoke,
                    smoke_fraction,
                    smoke_particle_mass,
                    smoke_radius,
                    wet_penalty,
                    radiant_fraction,
                    plume_fraction,
                    flame_reach,
                } => {
                    // as frações da chama cabem no que sobra da parte repartida com as vizinhas
                    let share = share_fraction.clamp(0.0, 1.0);
                    let (mut rad, mut plu) = (
                        radiant_fraction.clamp(0.0, 1.0),
                        plume_fraction.clamp(0.0, 1.0),
                    );
                    let livre = 1.0 - share;
                    if rad + plu > livre {
                        let k = livre / (rad + plu);
                        rad *= k;
                        plu *= k;
                    }
                    let reach = if flame_reach.is_finite() {
                        flame_reach.max(0.0)
                    } else {
                        0.0
                    };
                    if reach <= 0.0 {
                        rad = 0.0;
                        plu = 0.0;
                    }
                    CAction::Burn {
                        rate: *rate,
                        max_t: *max_temperature,
                        share_radius: *share_radius,
                        share_fraction: *share_fraction,
                        smoke: opt_id(smoke, &r.name),
                        smoke_fraction: *smoke_fraction,
                        smoke_pm: smoke_particle_mass.max(MIN_MASS),
                        smoke_r: smoke_radius.max(1e-4),
                        wet_penalty: *wet_penalty,
                        radiant: rad,
                        plume: plu,
                        reach,
                    }
                }
                Action::Replenish { target, rate } => CAction::Replenish {
                    target: target.clamp(0.0, 1.0),
                    rate: rate.max(0.0),
                },
                Action::DryByHeat {
                    boiling,
                    latent_heat,
                    latent_per_moisture,
                    emit,
                    particle_mass,
                } => CAction::DryByHeat {
                    boiling: *boiling,
                    latent: latent_heat.max(1.0),
                    por_umidade: latent_per_moisture.max(0.0),
                    emit: opt_id(emit, &r.name),
                    pm: particle_mass.max(MIN_MASS),
                },
                Action::Evaporate {
                    rate,
                    reference_temperature,
                    latent_heat,
                    cooling,
                    emit,
                } => CAction::Evaporate {
                    rate: *rate,
                    ref_t: *reference_temperature,
                    latent: *latent_heat,
                    cooling: *cooling,
                    emit: opt_id(emit, &r.name),
                },
                Action::CoolWith {
                    from,
                    radius,
                    floor,
                } => {
                    let from = ids(from, &r.name);
                    out.sources.extend(from.iter().copied());
                    CAction::CoolWith {
                        from,
                        radius: *radius,
                        floor: *floor,
                    }
                }
                Action::Absorb { from, radius, rate } => {
                    let from = ids(from, &r.name);
                    out.sources.extend(from.iter().copied());
                    CAction::Absorb {
                        from,
                        radius: *radius,
                        rate: *rate,
                    }
                }
                Action::Emit {
                    material,
                    rate,
                    particle_mass,
                    radius,
                    speed,
                    temperature,
                    take_mass,
                } => {
                    let Some(mat) = reg.try_id(material) else {
                        tracing::warn!(
                            "regra `{}`: material emitido `{material}` não existe; emissão \
                             ignorada",
                            r.name
                        );
                        continue;
                    };
                    CAction::Emit {
                        mat,
                        rate: *rate,
                        pm: particle_mass.max(MIN_MASS),
                        radius: radius.max(1e-4),
                        speed: *speed,
                        temperature: *temperature,
                        take: *take_mass,
                    }
                }
                Action::Heat(w) => CAction::Heat(*w),
                Action::Radiate { radius, emissivity } => CAction::Radiate {
                    radius: *radius,
                    emissivity: *emissivity,
                },
                Action::Dissipate => CAction::Dissipate,
            };
            actions.push(ca);
        }
        if !ok || actions.is_empty() {
            continue;
        }
        // teto do fluxo de chama dos materiais que a regra acende (vale a primeira que acende)
        if let Some(teto) = teto_regra {
            let alvo: Vec<usize> = if r.materials.is_empty() {
                (0..reg.len()).collect()
            } else {
                filter.iter().map(|id| id.index()).collect()
            };
            for k in alvo {
                if let (Some(c), Some(d)) = (out.flux_cap.get_mut(k), cap_definido.get_mut(k))
                    && !*d
                {
                    *c = teto;
                    *d = true;
                }
            }
        }
        let idx = out.rules.len() as u16;
        out.rules.push(CRule::new(
            r.hold_s.max(0.0),
            conds,
            actions,
            r.temperature_reference().and_then(temp_ref),
            latent_sign,
        ));
        if r.materials.is_empty() {
            for list in &mut out.by_material {
                list.push(idx);
            }
        } else {
            for id in filter {
                if let Some(list) = out.by_material.get_mut(id.index()) {
                    list.push(idx);
                }
            }
        }
    }
    out.sources.sort_unstable();
    out.sources.dedup();
    out
}

/// Fração da massa que é água para uma umidade (0..1).
pub fn water_fraction(moisture: f32) -> f32 {
    (moisture.max(0.0) * WATER_MASS_FRACTION).min(1.0)
}

/// Umidade correspondente a `water` kg de água numa partícula de `mass` kg.
pub fn moisture_of(water: f32, mass: f32) -> f32 {
    if mass <= 0.0 {
        0.0
    } else {
        (water.max(0.0) / (WATER_MASS_FRACTION * mass)).clamp(0.0, 1.0)
    }
}

/// Massa térmica da partícula: a massa real, ou densidade × volume para partículas fixas.
pub(crate) fn thermal_mass(p: &Particles, table: &MaterialTable, i: usize) -> f32 {
    let w = p.inv_mass[i];
    if w > 0.0 {
        1.0 / w
    } else {
        let r = p.radius[i];
        (table.get(p.material[i]).density * 4.0 / 3.0 * std::f32::consts::PI * r * r * r)
            .max(MIN_MASS)
    }
}

/// Muda a massa (partículas fixas ficam fixas).
fn set_mass(p: &mut Particles, i: usize, m: f32) {
    if p.inv_mass[i] > 0.0 {
        p.inv_mass[i] = 1.0 / m.max(MIN_MASS);
    }
}

/// Deformação em que um torrão de lama seca se parte.
const TORRAO_QUEBRA: f32 = 0.04;
/// Deformação em que uma peça que se formou (gelo, rocha) trinca, se o material não diz.
const PECA_QUEBRA: f32 = 0.08;

/// Resultado de rodar as ações de uma regra.
enum Outcome {
    /// Ações rodaram; o material continua o mesmo.
    Done,
    /// Patamar de calor latente em andamento.
    Pending,
    /// O material mudou (as regras seguintes do material antigo não rodam).
    Changed,
    /// A partícula foi consumida (dissipada).
    Consumed,
}

/// Estado mutável compartilhado durante um `apply`.
struct Ctx<'a> {
    p: &'a mut Particles,
    table: &'a MaterialTable,
    events: &'a mut Vec<SimEvent>,
    grid: &'a SpatialGrid,
    consumed: &'a mut [bool],
    pending: &'a mut BTreeMap<(u32, u16), PendingEmit>,
    stats: &'a mut TransitionStats,
    near: Vec<(u32, f32)>,
    dt: f32,
    /// Só as partículas de materiais-fonte (`Compiled::sources`), para `Absorb`/`Near`/`NotNear`.
    grade_fontes: &'a SpatialGrid,
    /// Teto do fluxo de chama por material, W/m² (`Compiled::flux_cap`).
    flux_cap: &'a [f32],
    /// Chamas do passo (calor a distância, aplicado depois de visitar todas as partículas).
    queima: &'a [QueimaDef],
    flames: &'a mut Vec<crate::chama::FonteChama>,
    /// Partículas que saem do sólido (mudaram de fase ou queimaram até soltar) e as que passam a ser dele.
    soltas: &'a mut Vec<u32>,
    solidificadas: &'a mut Vec<u32>,
    /// Quem solta fumaça da queima neste passo, com o material dela.
    fumegam: &'a mut Vec<(u32, u16)>,
    encolhidas: &'a mut BTreeMap<u32, Encolhida>,
    rng: &'a mut DetRng,
    /// Quem pode beber agora, com a regra.
    bebem: &'a [(u32, u16)],
    regras: &'a [CRule],
}

/// Menor gota que a absorção deixa sobrar, em fração do raio com que a partícula nasceu.
///
/// Uma gota que encolhe sem nunca acabar chega a milímetros, e rápida pede dezenas de subpassos da cena
/// toda. A que ficaria menor que isto é bebida inteira ou fica como está, por sorteio: na média sai a mesma água.
pub const GOTA_MINIMA: f32 = 0.5;

/// Partícula que perdeu parte da massa para uma vizinha, e com ela o tamanho.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Encolhida {
    /// Raio antes de começar a encolher, m.
    pub nasceu: f32,
    /// Raio em que a última passada a deixou, m: se não é mais este, o lugar na lista é de outra.
    pub agora: f32,
}

impl Encolhida {
    /// A partícula que está no lugar com raio `r` ainda é a mesma? O solver também a encolhe um pouco
    /// entre duas passadas (umidade que ela dá ao que molha).
    fn mesma(&self, r: f32) -> bool {
        r <= self.agora * 1.0001 && r >= self.agora * 0.8
    }
}

/// O material nesta fase mantém forma (não é pó, líquido nem gás).
fn forma_peca(m: &MaterialParams, phase: Phase) -> bool {
    phase == Phase::Solid && !m.granular
}

impl Ctx<'_> {
    /// Registra a mudança de comportamento de `i`: `antes` = (mantinha forma, escoava).
    fn mudou(&mut self, i: usize, antes: (bool, bool)) {
        let m = self.params(i);
        let agora = forma_peca(m, self.p.phase[i]);
        let solido = self.p.phase[i] == Phase::Solid;
        if !agora {
            self.soltas.push(i as u32);
        }
        // o que endurece gruda: gelo e rocha viram peça, lama seca vira torrão
        if solido && (antes.1 || (agora && !antes.0)) {
            self.solidificadas.push(i as u32);
        }
    }

    fn estado(&self, i: usize) -> (bool, bool) {
        (
            forma_peca(self.params(i), self.p.phase[i]),
            self.p.phase[i] == Phase::Liquid,
        )
    }

    fn queima_de(&self, i: usize) -> QueimaDef {
        (self.queima.get(self.p.material[i].index()))
            .copied()
            .unwrap_or_default()
    }

    fn alive(&self, i: usize) -> bool {
        !self.p.flags[i].contains(ParticleFlags::DEAD) && !self.consumed[i]
    }

    fn params(&self, i: usize) -> &MaterialParams {
        self.table.get(self.p.material[i])
    }

    /// Vizinhas vivas com folga entre superfícies de no máximo `gap` (exceto `i`), em ordem
    /// fixa, em `self.near` como (índice, distância entre centros). `so_fontes`: só as de
    /// materiais-fonte.
    fn gather(&mut self, i: usize, gap: f32, so_fontes: bool) {
        self.near.clear();
        let pi = self.p.pos[i];
        let ri = self.p.radius[i];
        let p = &*self.p;
        let consumed = &*self.consumed;
        let near = &mut self.near;
        let grade = if so_fontes {
            self.grade_fontes
        } else {
            self.grid
        };
        grade.for_each_near(pi, |j| {
            let k = j as usize;
            if k == i || k >= p.len() || consumed[k] || p.flags[k].contains(ParticleFlags::DEAD) {
                return;
            }
            let d = (p.pos[k] - pi).length();
            if d - ri - p.radius[k] <= gap {
                near.push((j, d));
            }
        });
    }

    /// Quanta água a partícula ainda bebe, kg.
    fn vaga(&self, i: usize) -> f32 {
        let m = thermal_mass(self.p, self.table, i);
        let cf = self.params(i).water_absorption.clamp(0.0, 1.0) * WATER_MASS_FRACTION;
        if cf >= 1.0 {
            return f32::INFINITY;
        }
        // (água + t) / (f·(m + t)) <= cap, com f = WATER_MASS_FRACTION
        (cf * m - water_fraction(self.p.moisture[i]) * m) / (1.0 - cf)
    }

    /// Reparte `massa` da gota `k` entre os que a tocam e ainda bebem, do mais perto ao mais longe, menos
    /// `menos`. Devolve se coube; se não cabe, nada muda.
    fn repartir(&mut self, k: usize, massa: f32, menos: usize) -> bool {
        let (x, r, mat) = (self.p.pos[k], self.p.radius[k], self.p.material[k]);
        let mut quem: Vec<(f32, u32)> = Vec::new();
        for &(q, ri) in self.bebem {
            let i = q as usize;
            let d = self.p.pos[i].distance(x) - r - self.p.radius[i];
            let alcanca = i != menos
                && !self.consumed[i]
                && self.regras[ri as usize].actions.iter().any(|a| {
                    matches!(a, CAction::Absorb { from, radius, .. }
                        if d <= *radius && from.binary_search(&mat).is_ok())
                });
            if alcanca && quem.iter().all(|v| v.1 != q) {
                quem.push((d, q));
            }
        }
        quem.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let soma: f32 = quem.iter().map(|v| self.vaga(v.1 as usize).max(0.0)).sum();
        if soma < massa {
            return false;
        }
        let (tk, ck) = (self.p.temperature[k], self.params(k).specific_heat.max(1.0));
        let mut falta = massa;
        for (_, q) in quem {
            let i = q as usize;
            let t = self.vaga(i).clamp(0.0, falta);
            if t <= 0.0 {
                continue;
            }
            let m = thermal_mass(self.p, self.table, i);
            let ci = self.params(i).specific_heat.max(1.0);
            let agua = water_fraction(self.p.moisture[i]) * m + t;
            let ti = self.p.temperature[i];
            self.p.temperature[i] = (m * ci * ti + t * ck * tk) / (m * ci + t * ck);
            self.p.moisture[i] = moisture_of(agua, m + t).min(self.params(i).water_absorption);
            set_mass(self.p, i, m + t);
            self.stats.absorbed_kg += t as f64;
            falta -= t;
            if falta <= 0.0 {
                break;
            }
        }
        true
    }

    fn count_near(&self, i: usize, mats: &[MaterialId], gap: f32, enough: u32) -> u32 {
        if mats.is_empty() || self.grade_fontes.is_empty() {
            return 0;
        }
        let pi = self.p.pos[i];
        let ri = self.p.radius[i];
        let mut n = 0;
        self.grade_fontes.for_each_near(pi, |j| {
            let k = j as usize;
            if n >= enough
                || k == i
                || k >= self.p.len()
                || self.consumed[k]
                || self.p.flags[k].contains(ParticleFlags::DEAD)
            {
                return;
            }
            if mats.binary_search(&self.p.material[k]).is_ok()
                && (self.p.pos[k] - pi).length() - ri - self.p.radius[k] <= gap
            {
                n += 1;
            }
        });
        n
    }

    fn eval(&self, c: &CCond, i: usize) -> bool {
        let p = &*self.p;
        let par = self.params(i);
        if let Some(v) = c.vale(p, par, i) {
            return v;
        }
        match c {
            CCond::Near { mats, radius, min } => self.count_near(i, mats, *radius, *min) >= *min,
            CCond::NotNear { mats, radius } => self.count_near(i, mats, *radius, 1) == 0,
            // as outras têm resposta em `vale`
            _ => false,
        }
    }

    /// A partícula está no lado certo do patamar de calor latente da regra.
    fn on_plateau(&self, rule: &CRule, i: usize) -> bool {
        let Some(r) = rule.latent_ref else {
            return false;
        };
        let t_ref = r.resolve(self.params(i));
        let t = self.p.temperature[i];
        if rule.latent_sign > 0.0 {
            t >= t_ref - 1e-3
        } else {
            t <= t_ref + 1e-3
        }
    }

    /// Devolve como calor sensível a energia acumulada num patamar abandonado.
    fn refund(&mut self, rule: &CRule, i: usize, latent_j: f32) {
        let m = thermal_mass(self.p, self.table, i);
        let c = self.params(i).specific_heat.max(1.0);
        self.p.temperature[i] += rule.latent_sign * latent_j / (m * c);
    }

    /// Avança o patamar de calor latente. `Some(t_final_menos_ref)` quando a troca pode
    /// acontecer (com a sobra de energia já convertida em temperatura pelo chamador).
    fn latent(&mut self, rule: &CRule, i: usize, latent: f32, prog: &mut RuleProgress) -> Latent {
        if latent == 0.0 {
            return Latent::Ready {
                t_ref: None,
                leftover: 0.0,
            };
        }
        let m = thermal_mass(self.p, self.table, i);
        let par = *self.params(i);
        let c = par.specific_heat.max(1.0);
        let Some(r) = rule.latent_ref else {
            return Latent::Instant;
        };
        let t_ref = r.resolve(&par);
        if !t_ref.is_finite() {
            return Latent::Instant;
        }
        let t = &mut self.p.temperature[i];
        if latent > 0.0 && *t > t_ref {
            prog.latent_j += m * c * (*t - t_ref);
            *t = t_ref;
        } else if latent < 0.0 && *t < t_ref {
            prog.latent_j += m * c * (t_ref - *t);
            *t = t_ref;
        }
        let need = m * latent.abs();
        if prog.latent_j >= need {
            let leftover = prog.latent_j - need;
            prog.latent_j = 0.0;
            Latent::Ready {
                t_ref: Some(t_ref),
                leftover,
            }
        } else {
            Latent::Pending
        }
    }

    /// Aplica o resultado do patamar depois da troca (calor específico do estado novo).
    fn finish_latent(&mut self, i: usize, l: Latent, latent: f32) {
        let m = thermal_mass(self.p, self.table, i);
        let c = self.params(i).specific_heat.max(1.0);
        match l {
            Latent::Ready {
                t_ref: Some(t_ref),
                leftover,
            } => {
                self.p.temperature[i] = t_ref + latent.signum() * leftover / (m * c);
            }
            Latent::Instant => {
                self.p.temperature[i] -= latent / c;
            }
            _ => {}
        }
        self.stats.latent_heat_j += (m * latent) as f64;
    }

    fn queue_emit(
        &mut self,
        i: usize,
        mat: MaterialId,
        mass: f32,
        temperature: f32,
        pm: f32,
        radius: f32,
        speed: f32,
    ) {
        if mass <= 0.0 {
            return;
        }
        let c = self.table.get(mat).specific_heat.max(1.0);
        let e = self.pending.entry((i as u32, mat.0)).or_default();
        e.mass += mass;
        e.energy += mass * c * temperature;
        e.particle_mass = pm;
        e.radius = radius;
        e.speed = speed;
        self.stats.emitted_kg += mass as f64;
    }

    fn set_burning(&mut self, i: usize, on: bool) {
        let was = self.p.flags[i].contains(ParticleFlags::BURNING);
        if on && !was {
            self.p.flags[i].insert(ParticleFlags::BURNING);
            self.p.flags[i].remove(ParticleFlags::SLEEPING);
            self.events.push(SimEvent::Ignition {
                particle: i as u32,
                pos: self.p.pos[i],
                material: self.p.material[i],
            });
            self.stats.ignitions += 1;
        } else if !on && was {
            self.p.flags[i].remove(ParticleFlags::BURNING);
            self.events.push(SimEvent::Extinguish {
                particle: i as u32,
                pos: self.p.pos[i],
            });
            self.stats.extinctions += 1;
        }
    }

    fn run(&mut self, rule: &CRule, i: usize, prog: &mut RuleProgress) -> Outcome {
        let dt = self.dt;
        for a in &rule.actions {
            if !self.alive(i) {
                return Outcome::Consumed;
            }
            match a {
                CAction::Become {
                    to,
                    phase,
                    latent,
                    fuel_fraction,
                    keep_burning,
                    resize,
                } => {
                    let l = self.latent(rule, i, *latent, prog);
                    if matches!(l, Latent::Pending) {
                        return Outcome::Pending;
                    }
                    let antes = self.estado(i);
                    let from = self.p.material[i];
                    let old = *self.table.get(from);
                    let new = *self.table.get(*to);
                    self.p.material[i] = *to;
                    self.p.phase[i] = phase.unwrap_or(new.default_phase);
                    // mudou de comportamento: não pode continuar dormindo
                    self.p.flags[i].remove(ParticleFlags::SLEEPING);
                    if *resize && new.density > 0.0 {
                        self.p.radius[i] *= (old.density / new.density).cbrt();
                    }
                    self.mudou(i, antes);
                    self.finish_latent(i, l, *latent);
                    if let Some(f) = fuel_fraction {
                        let m = thermal_mass(self.p, self.table, i);
                        self.p.fuel[i] = f * m * (1.0 - water_fraction(self.p.moisture[i]));
                    }
                    if !*keep_burning {
                        self.set_burning(i, false);
                    }
                    self.events.push(SimEvent::PhaseChange {
                        particle: i as u32,
                        pos: self.p.pos[i],
                        from,
                        to: *to,
                    });
                    self.stats.phase_changes += 1;
                }
                CAction::SetPhase { phase, latent } => {
                    if self.p.phase[i] == *phase {
                        continue;
                    }
                    let l = self.latent(rule, i, *latent, prog);
                    if matches!(l, Latent::Pending) {
                        return Outcome::Pending;
                    }
                    let antes = self.estado(i);
                    self.p.phase[i] = *phase;
                    self.p.flags[i].remove(ParticleFlags::SLEEPING);
                    self.mudou(i, antes);
                    self.finish_latent(i, l, *latent);
                    let m = self.p.material[i];
                    self.events.push(SimEvent::PhaseChange {
                        particle: i as u32,
                        pos: self.p.pos[i],
                        from: m,
                        to: m,
                    });
                    self.stats.phase_changes += 1;
                }
                CAction::Ignite { fuel_fraction, cap } => {
                    if self.p.flags[i].contains(ParticleFlags::BURNING) {
                        continue;
                    }
                    let m = thermal_mass(self.p, self.table, i);
                    let seco = fuel_fraction * m * (1.0 - water_fraction(self.p.moisture[i]));
                    if self.p.fuel[i] <= 0.0 {
                        self.p.fuel[i] = seco;
                    } else if *cap {
                        self.p.fuel[i] = self.p.fuel[i].min(seco);
                    }
                    if self.p.fuel[i] > 0.0 {
                        self.set_burning(i, true);
                    }
                }
                CAction::Extinguish => self.set_burning(i, false),
                CAction::CoolWith {
                    from,
                    radius,
                    floor,
                } => {
                    self.gather(i, *radius, true);
                    let near = std::mem::take(&mut self.near);
                    let cap = |s: &Self, k: usize| {
                        thermal_mass(s.p, s.table, k) * s.params(k).specific_heat.max(1.0)
                    };
                    let ci = cap(self, i);
                    for k in near.iter().map(|v| v.0 as usize) {
                        let (ti, tk) = (self.p.temperature[i], self.p.temperature[k]);
                        if from.binary_search(&self.p.material[k]).is_err() || tk >= ti {
                            continue;
                        }
                        // até as duas se igualarem ou a partícula chegar ao piso
                        let ck = cap(self, k);
                        let e = ((ti - tk) * ci * ck / (ci + ck)).min((ti - floor).max(0.0) * ci);
                        self.p.temperature[i] -= e / ci;
                        self.p.temperature[k] += e / ck;
                    }
                    self.near = near;
                }
                CAction::Release => {
                    if self.p.body[i].is_some() {
                        self.soltas.push(i as u32);
                    }
                }
                CAction::Burn {
                    rate,
                    max_t,
                    share_radius,
                    share_fraction,
                    smoke,
                    smoke_fraction,
                    smoke_pm,
                    smoke_r,
                    wet_penalty,
                    radiant,
                    plume,
                    reach,
                } => {
                    if !self.p.flags[i].contains(ParticleFlags::BURNING) {
                        continue;
                    }
                    let par = *self.params(i);
                    if par.heat_value <= 0.0 {
                        continue;
                    }
                    let m = thermal_mass(self.p, self.table, i);
                    let c = par.specific_heat.max(1.0);
                    let wet = (self.p.moisture[i] / par.water_absorption.max(0.01)).clamp(0.0, 1.0);
                    let dry = (1.0 - wet_penalty * wet).max(0.0);
                    // água não queima, e o combustível de uma cena nasce com ela: acima da massa seca, a massa
                    // acabaria antes dele e o fogo não teria fim (vale também para quem vem aceso de um save)
                    let seca = m * (1.0 - water_fraction(self.p.moisture[i]));
                    self.p.fuel[i] = self.p.fuel[i].min(seca);
                    let burn = (rate * m * dry * dt).min(self.p.fuel[i]).max(0.0);
                    if burn <= 0.0 {
                        continue;
                    }
                    self.p.fuel[i] -= burn;
                    let t0 = self.p.temperature[i];
                    let m2 = (m - burn).max(MIN_MASS);
                    if self.p.inv_mass[i] > 0.0 {
                        // queimar encolhe a partícula (densidade mantida)
                        self.p.radius[i] *= (m2 / m).cbrt();
                    }
                    set_mass(self.p, i, m2);
                    // o que queima perde resistência aos poucos: a ligação cede com menos deformação
                    if forma_peca(&par, self.p.phase[i]) {
                        let d = &mut self.p.damage[i];
                        *d = (*d + (1.0 - *d) * burn / m).min(1.0);
                    }
                    let q = burn * par.heat_value;
                    self.stats.fuel_burned_kg += burn as f64;
                    self.stats.heat_released_j += q as f64;
                    // calor a distância (radiação da chama e coluna de gases quentes): aplicado
                    // depois da passada, a partir da posição da chama
                    let far = radiant + plume;
                    if far > 0.0 {
                        // o dano de quem queima é a parte que já queimou: daí sai a massa de quando inteira
                        let inteira = m / (1.0 - self.p.damage[i]).max(0.02);
                        self.flames.push(crate::chama::FonteChama {
                            pos: self.p.pos[i],
                            potencia_w: q / dt,
                            radiante_w: q * radiant / dt,
                            coluna_w: q * plume / dt,
                            alcance: *reach,
                            altura_k: self.queima_de(i).altura_da_chama,
                            tufo: crate::chama::escala_do_tufo(&self.queima_de(i), inteira),
                            t_chama: *max_t,
                        });
                    }
                    // calor na própria partícula, até a temperatura de chama
                    let q_self = q * (1.0 - share_fraction - far).max(0.0);
                    let room = ((max_t - t0).max(0.0)) * m2 * c;
                    let give = q_self.min(room);
                    self.p.temperature[i] = t0 + give / (m2 * c);
                    let mut to_air = q_self - give;
                    // calor repartido com as vizinhas
                    let q_share = q * share_fraction;
                    if q_share > 0.0 && *share_radius > 0.0 {
                        self.gather(i, *share_radius, false);
                        let near = std::mem::take(&mut self.near);
                        let targets: Vec<u32> = near
                            .iter()
                            .map(|n| n.0)
                            .filter(|&j| self.p.phase[j as usize] != Phase::Gas)
                            .collect();
                        if targets.is_empty() {
                            to_air += q_share;
                        } else {
                            let each = q_share / targets.len() as f32;
                            for j in targets {
                                let k = j as usize;
                                let mj = thermal_mass(self.p, self.table, k);
                                let cj = self.params(k).specific_heat.max(1.0);
                                let room = (max_t - self.p.temperature[k]).max(0.0) * mj * cj;
                                // teto do fluxo de chama sobre a superfície da vizinha
                                let teto = crate::chama::teto_fluxo(
                                    self.flux_cap
                                        .get(self.p.material[k].index())
                                        .copied()
                                        .unwrap_or(crate::chama::FLUXO_MAX),
                                    self.p.radius[k],
                                    dt,
                                );
                                let g = each.min(room).min(teto);
                                self.p.temperature[k] += g / (mj * cj);
                                to_air += each - g;
                            }
                        }
                        self.near = near;
                    } else {
                        to_air += q_share;
                    }
                    self.stats.heat_to_air_j += to_air as f64;
                    // fumaça e gases
                    let smoke_mass = match smoke {
                        Some(sm) => {
                            let s = burn * smoke_fraction;
                            self.queue_emit(i, *sm, s, t0, *smoke_pm, *smoke_r, 0.8);
                            // só a que completa partícula neste passo sai, e só ela procura saída
                            if self.pending[&(i as u32, sm.0)].mass >= *smoke_pm {
                                self.fumegam.push((i as u32, sm.0));
                            }
                            s
                        }
                        None => 0.0,
                    };
                    self.stats.gas_to_air_kg += (burn - smoke_mass) as f64;
                }
                CAction::DryByHeat {
                    boiling,
                    latent,
                    por_umidade,
                    emit,
                    pm,
                } => {
                    let latent = &(latent + por_umidade * self.p.moisture[i]);
                    let t = self.p.temperature[i];
                    let moist = self.p.moisture[i];
                    if t <= *boiling || moist <= 0.0 {
                        continue;
                    }
                    let m = thermal_mass(self.p, self.table, i);
                    let c = self.params(i).specific_heat.max(1.0);
                    let water = water_fraction(moist) * m;
                    let excess = m * c * (t - boiling);
                    let evap = (excess / latent).min(water);
                    if evap <= 0.0 {
                        continue;
                    }
                    let m2 = (m - evap).max(MIN_MASS);
                    set_mass(self.p, i, m2);
                    // a umidade que a casca e a seiva dão à folha chega sem massa, e sai levando massa dela: o
                    // combustível cai junto, senão sobraria até a massa acabar e a folha arderia sem fim
                    if *por_umidade > 0.0 && self.p.flags[i].contains(ParticleFlags::BURNING) {
                        self.p.fuel[i] *= m2 / m;
                    }
                    self.p.moisture[i] = moisture_of(water - evap, m2);
                    let rest = (excess - evap * latent).max(0.0);
                    self.p.temperature[i] = boiling + rest / (m2 * c);
                    self.stats.evaporated_kg += evap as f64;
                    self.stats.latent_heat_j += (evap * latent) as f64;
                    if let Some(e) = emit {
                        self.queue_emit(i, *e, evap, *boiling, *pm, 0.03, 0.8);
                    }
                }
                CAction::Evaporate {
                    rate,
                    ref_t,
                    latent,
                    cooling,
                    emit,
                } => {
                    let moist = self.p.moisture[i];
                    if moist <= 0.0 || *rate <= 0.0 {
                        continue;
                    }
                    let t = self.p.temperature[i];
                    let factor = if *ref_t > 0.0 {
                        (t / ref_t).clamp(0.0, 5.0)
                    } else {
                        1.0
                    };
                    if factor <= 0.0 {
                        continue;
                    }
                    let m = thermal_mass(self.p, self.table, i);
                    let c = self.params(i).specific_heat.max(1.0);
                    let water = water_fraction(moist) * m;
                    let evap = water * (1.0 - (-rate * factor * dt).exp());
                    if evap <= 0.0 {
                        continue;
                    }
                    let m2 = (m - evap).max(MIN_MASS);
                    set_mass(self.p, i, m2);
                    self.p.moisture[i] = moisture_of(water - evap, m2);
                    self.p.temperature[i] -= cooling * evap * latent / (m2 * c);
                    self.stats.evaporated_kg += evap as f64;
                    self.stats.latent_heat_j += (cooling * evap * latent) as f64;
                    if let Some(e) = emit {
                        let te = self.p.temperature[i];
                        self.queue_emit(i, *e, evap, te, 0.002, 0.03, 0.3);
                    }
                }
                CAction::Replenish { target, rate } => {
                    let alvo = target.min(self.params(i).water_absorption.max(0.0));
                    let u = self.p.moisture[i];
                    if u < alvo && *rate > 0.0 {
                        self.p.moisture[i] = u + (alvo - u) * (1.0 - (-rate * dt).exp());
                    }
                }
                CAction::Absorb { from, radius, rate } => {
                    let cap = self.params(i).water_absorption;
                    if cap <= 0.0 || from.is_empty() {
                        continue;
                    }
                    let mut m = thermal_mass(self.p, self.table, i);
                    let mut water = water_fraction(self.p.moisture[i]) * m;
                    let room = self.vaga(i);
                    let mut budget = room.min(rate * m * dt);
                    if budget <= 1e-9 {
                        continue;
                    }
                    let mut cabe = room;
                    self.gather(i, *radius, true);
                    let near = std::mem::take(&mut self.near);
                    let ci = self.params(i).specific_heat.max(1.0);
                    for &(j, _) in &near {
                        let k = j as usize;
                        if budget <= 0.0 {
                            break;
                        }
                        if from.binary_search(&self.p.material[k]).is_err()
                            || self.p.inv_mass[k] <= 0.0
                            || self.consumed[k]
                        {
                            continue;
                        }
                        let mj = 1.0 / self.p.inv_mass[k];
                        let mut take = budget.min(mj);
                        if mj - take < CONSUME_MASS {
                            take = mj;
                        }
                        let raio = self.p.radius[k];
                        let mut inteira = false;
                        let nasceu = (self.encolhidas.get(&j))
                            .filter(|e| e.mesma(raio))
                            .map_or(raio, |e| e.nasceu);
                        if raio * ((mj - take) / mj).max(0.0).cbrt() < GOTA_MINIMA * nasceu {
                            // inteira ou nada, com a chance que dá na média a mesma vazão
                            budget -= take;
                            if self.rng.next_f32() * mj >= take {
                                continue;
                            }
                            take = mj.min(cabe.max(0.0));
                            // o que não cabe nesta vai para as outras que tocam a gota
                            if take < mj && !self.repartir(k, mj - take, i) {
                                continue;
                            }
                            inteira = true;
                        } else {
                            budget -= take;
                        }
                        let cj = self.params(k).specific_heat.max(1.0);
                        let ti = self.p.temperature[i];
                        let tj = self.p.temperature[k];
                        self.p.temperature[i] =
                            (m * ci * ti + take * cj * tj) / (m * ci + take * cj);
                        m += take;
                        water += take;
                        cabe -= take;
                        self.stats.absorbed_kg += take as f64;
                        let rest = mj - take;
                        if inteira || rest <= 0.0 {
                            self.consumed[k] = true;
                            self.encolhidas.remove(&j);
                        } else {
                            let agora = raio * (rest / mj).cbrt();
                            self.p.radius[k] = agora;
                            self.p.inv_mass[k] = 1.0 / rest;
                            self.encolhidas.insert(j, Encolhida { nasceu, agora });
                        }
                    }
                    self.near = near;
                    set_mass(self.p, i, m);
                    self.p.moisture[i] = moisture_of(water, m).min(cap.max(0.0));
                }
                CAction::Emit {
                    mat,
                    rate,
                    pm,
                    radius,
                    speed,
                    temperature,
                    take,
                } => {
                    let mut amount = rate * dt;
                    if amount <= 0.0 {
                        continue;
                    }
                    let t = temperature.unwrap_or(self.p.temperature[i]);
                    if *take {
                        let m = thermal_mass(self.p, self.table, i);
                        amount = amount.min(m * 0.5);
                        set_mass(self.p, i, m - amount);
                    }
                    self.queue_emit(i, *mat, amount, t, *pm, *radius, *speed);
                }
                CAction::Heat(w) => {
                    let m = thermal_mass(self.p, self.table, i);
                    let c = self.params(i).specific_heat.max(1.0);
                    let q = w * m * dt;
                    self.p.temperature[i] += q / (m * c);
                    self.stats.external_heat_j += q as f64;
                }
                CAction::Radiate { radius, emissivity } => {
                    self.gather(i, *radius, false);
                    let near = std::mem::take(&mut self.near);
                    let mi = thermal_mass(self.p, self.table, i);
                    let ci = self.params(i).specific_heat.max(1.0);
                    let capi = mi * ci;
                    let ri = self.p.radius[i];
                    for &(j, d) in &near {
                        let k = j as usize;
                        let ti = self.p.temperature[i];
                        let tj = self.p.temperature[k];
                        if tj >= ti {
                            continue;
                        }
                        let rj = self.p.radius[k];
                        let d = d.max(ri + rj).max(1e-4);
                        let tik = ti + KELVIN;
                        let tjk = (tj + KELVIN).max(0.0);
                        let power = emissivity
                            * STEFAN_BOLTZMANN
                            * (tik.powi(4) - tjk.powi(4))
                            * std::f32::consts::PI
                            * ri
                            * ri
                            * rj
                            * rj
                            / (d * d);
                        let mj = thermal_mass(self.p, self.table, k);
                        let capj = mj * self.params(k).specific_heat.max(1.0);
                        // no máximo metade do caminho até o equilíbrio (estável com passo grande)
                        let limit = 0.5 * (ti - tj) * capi * capj / (capi + capj);
                        let e = (power * dt).min(limit).max(0.0);
                        self.p.temperature[i] -= e / capi;
                        self.p.temperature[k] += e / capj;
                        self.stats.radiated_j += e as f64;
                    }
                    self.near = near;
                }
                CAction::Dissipate => {
                    let m = thermal_mass(self.p, self.table, i);
                    self.consumed[i] = true;
                    self.stats.dissipated_kg += m as f64;
                    return Outcome::Consumed;
                }
            }
        }
        if rule
            .actions
            .iter()
            .any(|a| matches!(a, CAction::Become { to, .. } if *to != prog.material))
        {
            Outcome::Changed
        } else {
            Outcome::Done
        }
    }
}

/// Estado do patamar de calor latente.
#[derive(Clone, Copy, Debug)]
enum Latent {
    /// Pode trocar; `t_ref` = temperatura do patamar (None = sem calor latente).
    Ready { t_ref: Option<f32>, leftover: f32 },
    /// Sem patamar: o calor latente é descontado de uma vez.
    Instant,
    /// Ainda acumulando energia.
    Pending,
}

/// Motor de transições de material (determinístico, serializável para o snapshot).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TransitionEngine {
    rules: RuleSet,
    progress: BTreeMap<(u32, u16), RuleProgress>,
    pending: BTreeMap<(u32, u16), PendingEmit>,
    rng: Option<DetRng>,
    /// Contadores do último `apply`.
    pub last: TransitionStats,
    /// Contadores acumulados.
    pub total: TransitionStats,
    #[serde(skip)]
    compiled: Option<Compiled>,
    #[serde(skip)]
    grid: SpatialGrid,
    /// Grade do que cerca quem solta fumaça (cache).
    #[serde(skip)]
    grade_saida: SpatialGrid,
    /// Grade grossa das partículas que recebem calor das chamas (cache).
    #[serde(skip)]
    flame_grid: SpatialGrid,
    /// Grade fina das vizinhas que fazem sombra ao calor das chamas (cache).
    #[serde(skip)]
    shade_grid: SpatialGrid,
    /// Chamas do último passo (buffer reaproveitado).
    #[serde(skip)]
    flames: Vec<crate::chama::FonteChama>,
    /// Contadores da última passada dos ligantes (fora do snapshot).
    #[serde(skip)]
    ligantes: crate::ligante::LiganteStats,
    /// Partículas consumidas na passada (buffer reaproveitado).
    #[serde(skip)]
    consumidas: Vec<bool>,
    /// Grade só das partículas de materiais-fonte (cache).
    #[serde(skip)]
    grade_fontes: SpatialGrid,
    /// Avalia todas as partículas, sem triagem (ver [`TransitionEngine::avaliar_todas`]).
    #[serde(skip)]
    todas: bool,
    #[serde(skip)]
    avaliadas: usize,
    #[serde(skip)]
    custo: CustoTransicoes,
    /// Gotas que já perderam massa. Quem guarda o motor guarda isto à parte
    /// ([`TransitionEngine::encolhidas`]): o formato dele não muda.
    #[serde(skip)]
    encolhidas: BTreeMap<u32, Encolhida>,
    /// Passo do rodízio (ver [`TransitionEngine::apply_no_passo`]).
    #[serde(skip)]
    vez: Option<Vez>,
}

/// Tempo de parede da última passada, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CustoTransicoes {
    /// Achar quem pode mudar, com as grades de vizinhas.
    pub triagem_ms: f64,
    /// Aplicar as regras, as chamas e as emissões.
    pub regras_ms: f64,
    /// Ligantes das construções.
    pub ligantes_ms: f64,
}

/// Volta do rodízio de quem só bebe, evapora ou repõe seiva, s: cada partícula é avaliada uma vez por volta e
/// recebe o tempo dela toda. É tempo, e não número de passos, para a água andar igual em qualquer passo.
pub const VOLTA: f32 = 1.0 / 15.0;

/// Passo da simulação e em quantos grupos o rodízio se divide.
#[derive(Clone, Copy, Debug)]
struct Vez {
    passo: u64,
    grupos: u64,
}

impl Vez {
    fn nova(passo: u64, dt: f32) -> Self {
        Self {
            passo,
            grupos: (VOLTA / dt.max(1e-4)).round().max(1.0) as u64,
        }
    }

    /// É a vez da partícula? Em blocos, para as vizinhas de memória irem juntas.
    fn de(&self, i: u32) -> bool {
        (u64::from(i) / 64 + self.passo).is_multiple_of(self.grupos)
    }
}

fn da_vez(vez: Option<Vez>, i: u32) -> bool {
    vez.is_none_or(|v| v.de(i))
}

/// Quanto falta de umidade para [`CAction::Replenish`] dar o trabalho por feito: abaixo disto a reposição
/// de uma passada some no arredondamento.
const REPOSTO: f32 = 1.0e-4;

/// O que a triagem achou num trecho de partículas, em ordem de índice.
#[derive(Default)]
struct Triagem {
    /// Alguma regra pode agir agora.
    ativas: Vec<u32>,
    /// Só agem se houver um material-fonte encostado.
    se_perto: Vec<u32>,
    /// Partículas de materiais-fonte.
    fontes: Vec<u32>,
    /// Quem ainda bebe água, com a regra, mesmo fora da vez.
    bebem: Vec<(u32, u16)>,
    rmax: f32,
    /// Caixa das que podem procurar vizinhas de qualquer material.
    quentes: Option<(Vec3, Vec3)>,
    /// Alguma ativa pode procurar materiais-fonte.
    procura: bool,
}

/// Uma ação que, no estado de agora, não mudaria nada.
fn sem_efeito(a: &CAction, p: &Particles, table: &MaterialTable, i: usize) -> bool {
    let par = table.get(p.material[i]);
    match a {
        CAction::Replenish { target, rate } => {
            *rate <= 0.0 || target.min(par.water_absorption.max(0.0)) - p.moisture[i] < REPOSTO
        }
        CAction::Absorb { from, .. } => {
            let cap = par.water_absorption;
            if cap <= 0.0 || from.is_empty() {
                return true;
            }
            // encharcada: o mesmo teste da ação
            let m = thermal_mass(p, table, i);
            let cf = cap.min(1.0) * WATER_MASS_FRACTION;
            cf < 1.0 && (cf * m - water_fraction(p.moisture[i]) * m) / (1.0 - cf) <= 1e-9
        }
        _ => false,
    }
}

fn unir(a: Option<(Vec3, Vec3)>, b: Option<(Vec3, Vec3)>) -> Option<(Vec3, Vec3)> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, b) => a.or(b),
    }
}

/// Quem pode mudar nesta passada. Lê só os campos que as regras comparam, sem procurar vizinhas: custa
/// alguns nanossegundos por partícula, e nenhuma mudança de temperatura, umidade ou fogo passa sem ser
/// vista, venha de onde vier. A avaliação de verdade é de [`TransitionEngine::apply`].
fn triar(
    c: &Compiled,
    p: &Particles,
    table: &MaterialTable,
    todas: bool,
    vez: Option<Vez>,
) -> Triagem {
    const TRECHO: usize = 2048;
    let n = p.len();
    let trecho = |k: usize| {
        let mut t = Triagem::default();
        for i in k * TRECHO..((k + 1) * TRECHO).min(n) {
            if p.flags[i].contains(ParticleFlags::DEAD) {
                continue;
            }
            let mat = p.material[i];
            t.rmax = t.rmax.max(p.radius[i]);
            if c.sources.binary_search(&mat).is_ok() {
                t.fontes.push(i as u32);
            }
            let par = table.get(mat);
            let (mut ativa, mut perto) = (todas, false);
            for &ri in c
                .by_material
                .get(mat.index())
                .map_or(&[][..], Vec::as_slice)
            {
                let r = &c.rules[ri as usize];
                if !r.conds.iter().all(|x| x.vale(p, par, i).unwrap_or(true)) {
                    continue;
                }
                if r.hold_s <= 0.0 && r.actions.iter().all(|a| sem_efeito(a, p, table, i)) {
                    continue;
                }
                if r.actions
                    .iter()
                    .any(|a| matches!(a, CAction::Absorb { .. }))
                {
                    t.bebem.push((i as u32, ri));
                }
                if r.morna && !da_vez(vez, i as u32) {
                    continue;
                }
                let so_absorve = r.hold_s <= 0.0
                    && r.actions
                        .iter()
                        .all(|a| matches!(a, CAction::Absorb { .. }));
                if so_absorve {
                    perto = true;
                } else {
                    ativa = true;
                    t.procura |= r.fontes;
                }
                if r.vizinhas {
                    t.quentes = unir(t.quentes, Some((p.pos[i], p.pos[i])));
                }
            }
            t.procura |= perto;
            if ativa {
                t.ativas.push(i as u32);
            } else if perto {
                t.se_perto.push(i as u32);
            }
        }
        t
    };
    let partes: Vec<Triagem> = if n <= TRECHO {
        (0..n.div_ceil(TRECHO)).map(trecho).collect()
    } else {
        (0..n.div_ceil(TRECHO))
            .into_par_iter()
            .map(trecho)
            .collect()
    };
    let mut out = Triagem::default();
    for t in partes {
        out.ativas.extend(t.ativas);
        out.se_perto.extend(t.se_perto);
        out.fontes.extend(t.fontes);
        out.rmax = out.rmax.max(t.rmax);
        out.bebem.extend(t.bebem);
        out.quentes = unir(out.quentes, t.quentes);
        out.procura |= t.procura;
    }
    out
}

impl TransitionEngine {
    /// Motor com as regras dadas.
    pub fn new(rules: RuleSet) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }

    /// Motor com as regras da biblioteca.
    pub fn from_library(lib: &crate::MaterialLibrary) -> Self {
        Self::new(lib.rules().clone())
    }

    /// Regras atuais.
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// Troca as regras (recarga a quente); o estado por partícula é mantido.
    pub fn set_rules(&mut self, rules: RuleSet) {
        self.rules = rules;
        self.compiled = None;
        self.progress.clear();
    }

    /// Liga ou desliga a avaliação de todas as partículas, sem triagem: a referência com que a triagem é
    /// conferida. Muito mais lenta.
    pub fn avaliar_todas(&mut self, sim: bool) {
        self.todas = sim;
    }

    /// Como [`Self::apply`], num passo de um jogo: o que só muda água aos poucos roda em rodízio, uma
    /// parte das partículas em cada passo, com uma volta a cada [`VOLTA`]. Fogo, gelo, vapor e trocas de material rodam sempre: a chama
    /// aquece na passada e esfria entre elas, e a cor piscaria. `passo` é o da simulação: replay e snapshot
    /// repetem o mesmo rodízio.
    pub fn apply_no_passo(
        &mut self,
        sim: &mut Sim,
        registry: &MaterialRegistry,
        dt: f32,
        passo: u64,
    ) -> &TransitionStats {
        self.vez = Some(Vez::nova(passo, sim.config.dt));
        self.apply(sim, registry, dt);
        self.vez = None;
        &self.last
    }

    /// Gotas que já perderam massa, para o snapshot.
    pub fn encolhidas(&self) -> &BTreeMap<u32, Encolhida> {
        &self.encolhidas
    }

    /// Devolve o que [`TransitionEngine::encolhidas`] deu.
    pub fn restaurar_encolhidas(&mut self, e: BTreeMap<u32, Encolhida>) {
        self.encolhidas = e;
    }

    /// Quanto custou a última passada.
    pub fn custo(&self) -> CustoTransicoes {
        self.custo
    }

    /// Partículas avaliadas na última passada.
    pub fn avaliadas(&self) -> usize {
        self.avaliadas
    }

    /// Contadores da última passada dos ligantes ([`crate::aplicar_ligantes`]).
    pub fn ligantes_ultimo(&self) -> &crate::ligante::LiganteStats {
        &self.ligantes
    }

    /// Quantidade de pares (partícula, regra) com estado em andamento.
    pub fn progress_count(&self) -> usize {
        self.progress.len()
    }

    /// Estado de uma regra (pelo índice compilado) numa partícula.
    pub fn progress(&self, particle: u32, rule: u16) -> Option<&RuleProgress> {
        self.progress.get(&(particle, rule))
    }

    /// Massa total ainda esperando para virar partícula emitida, kg.
    pub fn pending_emission_mass(&self) -> f64 {
        self.pending.values().map(|p| p.mass as f64).sum()
    }

    /// Limpa todo o estado por partícula (cena nova).
    pub fn reset_state(&mut self) {
        self.progress.clear();
        self.pending.clear();
        self.rng = None;
        self.last = TransitionStats::default();
        self.total = TransitionStats::default();
    }

    fn ensure_compiled(&mut self, registry: &MaterialRegistry) {
        let fp = registry.fingerprint();
        let stale = match &self.compiled {
            Some(c) => {
                c.fingerprint != fp
                    || c.by_material.len() != registry.len()
                    || !(c.queima.iter()).eq(registry.defs().iter().map(|d| &d.queima))
            }
            None => true,
        };
        if stale {
            self.compiled = Some(compile(&self.rules, registry));
        }
    }

    /// Aplica as regras a todas as partículas vivas por `dt` segundos e devolve os contadores
    /// do passo. A tabela física usada é `sim.materials` (mantenha-a em sincronia com o
    /// registro: `MaterialLibrary::sync_table`); o registro dá os nomes das regras. No fim roda
    /// a passada dos ligantes de construção ([`crate::aplicar_ligantes`]).
    pub fn apply(
        &mut self,
        sim: &mut Sim,
        registry: &MaterialRegistry,
        dt: f32,
    ) -> &TransitionStats {
        self.last = TransitionStats::default();
        if !(dt > 0.0 && dt.is_finite()) {
            return &self.last;
        }
        self.ensure_compiled(registry);
        let Some(compiled) = self.compiled.take() else {
            return &self.last;
        };
        if self.rng.is_none() {
            self.rng = Some(DetRng::new(sim.config.seed).fork(RNG_LABEL));
        }
        let n = sim.particles.len();
        let mut consumed = std::mem::take(&mut self.consumidas);
        consumed.clear();
        consumed.resize(n, false);
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        let t0 = Instant::now();
        // quem pode mudar: a triagem, mais quem tem regra em andamento (tempo ou patamar de calor)
        let mut t = triar(
            &compiled,
            &sim.particles,
            &sim.materials,
            self.todas,
            self.vez,
        );
        // folgas são entre superfícies: a célula cobre a folga + dois raios máximos
        let cell = (compiled.max_radius + 2.0 * t.rmax).max(1e-3);
        for g in [&mut self.grid, &mut self.grade_fontes] {
            if (g.cell - cell).abs() > 1e-6 {
                // mesma grade, outra célula: os buffers continuam
                g.set_cell(cell);
            }
        }
        let pos = &sim.particles.pos;
        let fontes = if t.procura || self.todas || !self.progress.is_empty() {
            std::mem::take(&mut t.fontes)
        } else {
            Vec::new()
        };
        self.grade_fontes.build(pos, fontes.into_iter());
        if !self.grade_fontes.is_empty() {
            let grade = &self.grade_fontes;
            let perto = |i: &u32| {
                let mut achou = false;
                grade.for_each_near(pos[*i as usize], |_| achou = true);
                achou
            };
            if t.se_perto.len() > 512 {
                t.ativas
                    .par_extend(t.se_perto.par_iter().copied().filter(|i| perto(i)));
            } else {
                t.ativas
                    .extend(t.se_perto.iter().copied().filter(|i| perto(i)));
            }
        }
        t.ativas.extend(self.progress.keys().map(|k| k.0));
        t.ativas.sort_unstable();
        t.ativas.dedup();
        self.avaliadas = t.ativas.len();
        // vizinhas de qualquer material só com fogo ou brasa
        if let Some((a, b)) = t.quentes {
            // só o que está ao alcance de alguma delas
            let (a, b) = (a - Vec3::splat(cell), b + Vec3::splat(cell));
            let dentro = |i: &u32| {
                let x = pos[*i as usize];
                x.cmpge(a).all() && x.cmple(b).all()
            };
            self.grid.build(pos, sim.particles.alive().filter(dentro));
        } else {
            self.grid.build(pos, std::iter::empty());
        }
        self.custo.triagem_ms = ms(t0);
        let t0 = Instant::now();
        let mut old = std::mem::take(&mut self.progress);
        let mut fresh = BTreeMap::new();
        let mut stats = TransitionStats::default();
        let mut flames = std::mem::take(&mut self.flames);
        flames.clear();
        let (mut soltas, mut solidificadas) = (Vec::new(), Vec::new());
        let mut fumegam: Vec<(u32, u16)> = Vec::new();
        let vez = self.vez;
        let dt_morna = dt * vez.map_or(1.0, |v| v.grupos as f32);
        {
            let mut ctx = Ctx {
                p: &mut sim.particles,
                table: &sim.materials,
                events: &mut sim.events,
                grid: &self.grid,
                consumed: &mut consumed,
                pending: &mut self.pending,
                stats: &mut stats,
                near: Vec::new(),
                dt,
                grade_fontes: &self.grade_fontes,
                flux_cap: &compiled.flux_cap,
                queima: &compiled.queima,
                flames: &mut flames,
                soltas: &mut soltas,
                solidificadas: &mut solidificadas,
                fumegam: &mut fumegam,
                encolhidas: &mut self.encolhidas,
                rng: self.rng.get_or_insert_with(|| DetRng::new(1)),
                bebem: &t.bebem,
                regras: &compiled.rules,
            };
            for i in t.ativas.iter().map(|&i| i as usize).filter(|&i| i < n) {
                if !ctx.alive(i) {
                    continue;
                }
                let mat = ctx.p.material[i];
                let Some(list) = compiled.by_material.get(mat.index()) else {
                    continue;
                };
                for &ri in list {
                    if !ctx.alive(i) || ctx.p.material[i] != mat {
                        break;
                    }
                    let rule = &compiled.rules[ri as usize];
                    if rule.morna && !da_vez(vez, i as u32) {
                        continue;
                    }
                    ctx.dt = if rule.morna { dt_morna } else { dt };
                    let key = (i as u32, ri);
                    let mut prog =
                        old.remove(&key)
                            .filter(|p| p.material == mat)
                            .unwrap_or(RuleProgress {
                                material: mat,
                                ..RuleProgress::default()
                            });
                    let mut ok = rule.conds.iter().all(|c| ctx.eval(c, i));
                    if !ok && prog.latent_j > 0.0 {
                        ok = ctx.on_plateau(rule, i)
                            && rule
                                .conds
                                .iter()
                                .filter(|c| !c.is_temp())
                                .all(|c| ctx.eval(c, i));
                    }
                    if !ok {
                        if prog.latent_j > 0.0 {
                            ctx.refund(rule, i, prog.latent_j);
                        }
                        continue;
                    }
                    prog.held_s += dt;
                    if prog.held_s + 1e-6 < rule.hold_s {
                        fresh.insert(key, prog);
                        continue;
                    }
                    match ctx.run(rule, i, &mut prog) {
                        Outcome::Pending => {
                            fresh.insert(key, prog);
                        }
                        Outcome::Changed | Outcome::Consumed => break,
                        Outcome::Done => {
                            if rule.hold_s > 0.0 {
                                prog.held_s = rule.hold_s;
                                prog.latent_j = 0.0;
                                fresh.insert(key, prog);
                            }
                        }
                    }
                }
            }
        }
        self.progress = fresh;
        // calor das chamas a distância (radiação e coluna de gases quentes)
        crate::chama::aplicar_chamas(
            sim,
            &flames,
            &consumed,
            &compiled.flux_cap,
            &compiled.queima,
            &mut self.flame_grid,
            &mut self.shade_grid,
            dt,
            &mut stats,
        );
        self.compiled = Some(compiled);
        self.flames = flames;
        // emissões: partículas inteiras saem; fontes mortas soltam o resto de uma vez
        let dim = sim.config.dim;
        fumegam.sort_unstable();
        // grade à parte: a das vizinhas não muda por causa da fumaça, nem em cena que só ferve
        crate::fumaca::vizinhanca(&mut self.grade_saida, cell, &sim.particles, &fumegam);
        let saida = crate::fumaca::Saida::nova(sim, &self.grade_saida, &fumegam);
        let mut spawns: Vec<ParticleDesc> = Vec::new();
        let rng = self.rng.get_or_insert_with(|| DetRng::new(1));
        let mut done: Vec<(u32, u16)> = Vec::new();
        for (&(src, mat), e) in self.pending.iter_mut() {
            let s = src as usize;
            let gone =
                s >= n || consumed[s] || sim.particles.flags[s].contains(ParticleFlags::DEAD);
            let mid = MaterialId(mat);
            let par = sim.materials.get(mid);
            let c = par.specific_heat.max(1.0);
            let (count, each) = if gone {
                (u32::from(e.mass > 0.0), e.mass)
            } else {
                let k = ((e.mass / e.particle_mass).floor() as u32).min(MAX_EMIT_PER_STEP);
                (k, e.particle_mass)
            };
            for _ in 0..count {
                let t = if e.mass > 0.0 {
                    e.energy / (e.mass * c)
                } else {
                    20.0
                };
                let (base, rsrc, vsrc) = if s < n {
                    (
                        sim.particles.pos[s],
                        sim.particles.radius[s],
                        sim.particles.vel[s],
                    )
                } else {
                    (Vec3::ZERO, 0.0, Vec3::ZERO)
                };
                let jx = rng.range_f32(-0.5, 0.5) * rsrc.max(e.radius);
                let jz = if dim == Dim::D3 {
                    rng.range_f32(-0.5, 0.5) * rsrc.max(e.radius)
                } else {
                    0.0
                };
                let vj = rng.range_f32(-0.1, 0.1);
                let nasce = base + Vec3::new(jx, rsrc + e.radius, jz);
                let pos = if fumegam.binary_search(&(src, mat)).is_ok() {
                    saida.da_fonte(s, nasce, e.radius)
                } else {
                    nasce
                };
                spawns.push(ParticleDesc {
                    pos,
                    vel: vsrc * 0.5 + Vec3::new(vj, e.speed, 0.0),
                    mass: each,
                    radius: e.radius,
                    material: mid,
                    temperature: t,
                    phase: par.default_phase,
                    ..ParticleDesc::default()
                });
                e.energy -= each * c * t;
                e.mass -= each;
            }
            if gone || e.mass <= 1e-9 {
                done.push((src, mat));
            }
        }
        for k in done {
            self.pending.remove(&k);
        }
        // quem virou pó, líquido ou gás sai do sólido; quem endureceu gruda nos vizinhos
        let viva = |i: &u32| !consumed[*i as usize];
        soltas.retain(viva);
        solidificadas.retain(viva);
        if !soltas.is_empty() {
            let p = &sim.particles;
            let presa = |i: &u32| p.body[*i as usize].is_some();
            let c = &sim.constraints;
            // pó, água e fumaça soltos não têm de onde sair
            if soltas.iter().any(presa) || !c.distance.is_empty() || !c.shape.is_empty() {
                sim.soltar_particulas(&soltas);
            }
        }
        if !solidificadas.is_empty() {
            let mats = sim.materials.clone();
            sim.ligar_solidas(&solidificadas, |m| {
                let m = mats.get(m);
                let quebra = if m.tear_resistance.is_finite() {
                    m.tear_resistance
                } else if m.granular {
                    TORRAO_QUEBRA
                } else {
                    PECA_QUEBRA
                };
                let mole = 1.0 - m.stiffness.clamp(0.0, 1.0);
                Some((1.0e-7 + 1.0e-4 * mole * mole, quebra))
            });
        }
        // remoções em ordem crescente, depois criações na ordem da fila
        for (i, &dead) in consumed.iter().enumerate() {
            if dead && sim.particles.is_alive(i as u32) {
                sim.despawn_particle(i as u32);
                stats.despawned += 1;
            }
        }
        if stats.despawned > 0 {
            self.progress
                .retain(|k, _| !consumed.get(k.0 as usize).copied().unwrap_or(false));
        }
        let mut born: Vec<u32> = Vec::with_capacity(spawns.len());
        for d in spawns {
            born.push(sim.spawn_particle(d));
            stats.spawned += 1;
        }
        if !born.is_empty() {
            // slot reaproveitado não herda estado de regra
            born.sort_unstable();
            self.progress
                .retain(|k, _| born.binary_search(&k.0).is_err());
        }
        // estado de partículas que morreram por fora (limites do mundo)
        let parts = &sim.particles;
        self.progress.retain(|k, _| parts.is_alive(k.0));
        self.encolhidas
            .retain(|k, e| parts.is_alive(*k) && e.mesma(parts.radius[*k as usize]));
        self.consumidas = consumed;
        // ligantes entre peças de construção: calor, queima da peça, umidade, esmagamento
        self.custo.regras_ms = ms(t0);
        let t0 = Instant::now();
        self.ligantes = crate::ligante::aplicar_ligantes(sim, registry, dt);
        self.custo.ligantes_ms = ms(t0);
        self.total.add(&stats);
        self.last = stats;
        &self.last
    }
}

/// Junta à vizinha do mesmo material as gotas minúsculas que um save antigo traz (ver [`GOTA_MINIMA`]): lá não
/// se sabe com que raio elas nasceram, então minúscula é a de raio abaixo de um quarto do mediano do material.
/// Massa, água, calor e movimento passam à que recebe. Devolve quantas sumiram.
pub fn juntar_minusculas(sim: &mut Sim) -> usize {
    let p = &sim.particles;
    let mut por: BTreeMap<MaterialId, Vec<u32>> = BTreeMap::new();
    for i in p.alive() {
        let k = i as usize;
        if p.phase[k] == Phase::Liquid && p.inv_mass[k] > 0.0 {
            por.entry(p.material[k]).or_default().push(i);
        }
    }
    let mut somem = Vec::new();
    for ids in por.values() {
        let mut raios: Vec<f32> = ids.iter().map(|&i| p.radius[i as usize]).collect();
        raios.sort_by(f32::total_cmp);
        let limite = 0.25 * raios[raios.len() / 2];
        let (gotas, cheias): (Vec<u32>, Vec<u32>) =
            ids.iter().partition(|&&i| p.radius[i as usize] < limite);
        for g in gotas {
            let x = p.pos[g as usize];
            let perto = cheias.iter().min_by(|a, b| {
                let d = |i: u32| p.pos[i as usize].distance_squared(x);
                d(**a).total_cmp(&d(**b)).then(a.cmp(b))
            });
            if let Some(&c) = perto {
                somem.push((g, c));
            }
        }
    }
    let p = &mut sim.particles;
    for &(g, c) in &somem {
        let (g, c) = (g as usize, c as usize);
        let (mg, mc) = (1.0 / p.inv_mass[g], 1.0 / p.inv_mass[c]);
        let m = mg + mc;
        let f = mg / m;
        p.vel[c] = p.vel[c].lerp(p.vel[g], f);
        p.temperature[c] += (p.temperature[g] - p.temperature[c]) * f;
        p.moisture[c] += (p.moisture[g] - p.moisture[c]) * f;
        p.radius[c] *= (m / mc).cbrt();
        p.inv_mass[c] = 1.0 / m;
    }
    for &(g, _) in &somem {
        sim.despawn_particle(g);
    }
    somem.len()
}
