//! Exemplo: troca de nível de detalhe de uma região com água, terra e um corpo importante.
//!
//! 1. Agregação e desagregação diretas (ativo → agregado → ativo): massa por material e
//!    energia antes/depois e identidade do corpo importante.
//! 2. `LodManager` com o foco se afastando e voltando: ativo → reduzido → agregado → ativo,
//!    com a contabilidade de cada troca.
//!
//! `cargo run -p sim-lod --example lod_troca`

use materials::MaterialRegistry;
use sim_core::{
    BodyId, Collider, DetRng, DistanceConstraint, MaterialId, ParticleDesc, ParticleFlags, Phase,
    Sim, SimConfig, StaticCollider, Vec3,
};
use sim_lod::{
    AggregateOptions, ConstantClimate, DisaggregateOptions, FlatTerrain, Ledger, LedgerDiff,
    LodContext, LodLevel, LodManager, LodPolicy, MaterialClasses, PreservedSet, RegionClimate,
    RegionCoord, RegionGrid, aggregate, disaggregate,
};

const CORPO: BodyId = BodyId(7);

/// Estado completo de uma partícula, com o material pelo nome (os índices mudam na volta).
#[derive(Clone, Debug, PartialEq)]
struct Estado {
    pos: Vec3,
    prev: Vec3,
    vel: Vec3,
    inv_mass: f32,
    radius: f32,
    material: String,
    temperature: f32,
    moisture: f32,
    fuel: f32,
    phase: Phase,
    damage: f32,
    body: BodyId,
    flags: ParticleFlags,
}

impl Estado {
    fn of(sim: &Sim, reg: &MaterialRegistry, i: u32) -> Self {
        let p = &sim.particles;
        let k = i as usize;
        Self {
            pos: p.pos[k],
            prev: p.prev[k],
            vel: p.vel[k],
            inv_mass: p.inv_mass[k],
            radius: p.radius[k],
            material: reg.name(p.material[k]).to_string(),
            temperature: p.temperature[k],
            moisture: p.moisture[k],
            fuel: p.fuel[k],
            phase: p.phase[k],
            damage: p.damage[k],
            body: p.body[k],
            flags: p.flags[k],
        }
    }

    fn from_saved(set: &PreservedSet) -> Vec<Self> {
        set.particles
            .iter()
            .map(|sp| Self {
                pos: sp.pos,
                prev: sp.prev,
                vel: sp.vel,
                inv_mass: sp.inv_mass,
                radius: sp.radius,
                material: set
                    .palette
                    .get(sp.material as usize)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                temperature: sp.temperature,
                moisture: sp.moisture,
                fuel: sp.fuel,
                phase: sp.phase,
                damage: sp.damage,
                body: sp.body,
                flags: sp.flags,
            })
            .collect()
    }
}

fn cena(reg: &MaterialRegistry) -> Sim {
    let mut sim = Sim::new(SimConfig {
        substeps: 4,
        ..SimConfig::default()
    });
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: MaterialId::UNKNOWN,
    });
    let terra = reg.id("terra");
    let agua = reg.id("agua");
    let carvalho = reg.id("carvalho");
    // camada de terra 18 × 18
    for ix in 0..18 {
        for iz in 0..18 {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(0.2 + ix as f32 * 0.2, 0.1, 0.2 + iz as f32 * 0.2),
                radius: 0.1,
                material: terra,
                temperature: 12.0,
                moisture: 0.1,
                ..ParticleDesc::default()
            });
        }
    }
    // bloco de água caindo
    for ix in 0..10 {
        for iy in 0..3 {
            for iz in 0..10 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(
                        1.0 + ix as f32 * 0.16,
                        0.6 + iy as f32 * 0.16,
                        1.0 + iz as f32 * 0.16,
                    ),
                    vel: Vec3::new(0.3, 0.0, 0.0),
                    radius: 0.08,
                    material: agua,
                    temperature: 16.0,
                    phase: Phase::Liquid,
                    ..ParticleDesc::default()
                });
            }
        }
    }
    // corpo importante: baú de carvalho 2×2×2 com ligações entre todas as partículas
    let mut ids = Vec::new();
    for ix in 0..2 {
        for iy in 0..2 {
            for iz in 0..2 {
                ids.push(sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(
                        2.8 + ix as f32 * 0.2,
                        1.2 + iy as f32 * 0.2,
                        2.8 + iz as f32 * 0.2,
                    ),
                    vel: Vec3::new(0.0, -0.5, 0.2),
                    radius: 0.1,
                    material: carvalho,
                    temperature: 25.0,
                    moisture: 0.12,
                    body: CORPO,
                    flags: ParticleFlags::IMPORTANT,
                    ..ParticleDesc::default()
                }));
            }
        }
    }
    for a in 0..ids.len() {
        for b in a + 1..ids.len() {
            let pa = sim.particles.pos[ids[a] as usize];
            let pb = sim.particles.pos[ids[b] as usize];
            sim.add_distance(DistanceConstraint::new(
                ids[a],
                ids[b],
                (pa - pb).length(),
                0.0,
            ));
        }
    }
    sim
}

fn linha(rotulo: &str, l: &Ledger) {
    println!(
        "  {rotulo:<8} massa {:>10.4} kg  térmica {:>14.2} J  cinética {:>9.4} J  total {:>14.2} J",
        l.total_mass,
        l.thermal_energy,
        l.kinetic_energy,
        l.total_energy()
    );
    let mats: Vec<String> = l
        .mass_by_material
        .iter()
        .map(|(k, v)| format!("{k}={v:.4}"))
        .collect();
    println!("           por material: {}", mats.join(", "));
}

fn conferir(d: &LedgerDiff) {
    println!(
        "  erro relativo: massa {:.2e}, energia {:.2e}, pior material `{}` {:.2e} → {}",
        d.mass_rel_error,
        d.energy_rel_error,
        if d.worst_material.is_empty() {
            "-"
        } else {
            &d.worst_material
        },
        d.worst_material_rel_error,
        if d.is_conserved(1e-5) {
            "conservado"
        } else {
            "NÃO conservado"
        }
    );
}

/// Ordem canônica (os índices das partículas mudam na volta: os slots livres são reusados).
fn canonico(mut v: Vec<Estado>) -> Vec<Estado> {
    v.sort_by_key(|e| (e.pos.x.to_bits(), e.pos.y.to_bits(), e.pos.z.to_bits()));
    v
}

/// Estado do corpo importante, em ordem canônica.
fn corpo(sim: &Sim, reg: &MaterialRegistry) -> Vec<Estado> {
    let p = &sim.particles;
    canonico(
        p.alive()
            .filter(|&i| p.body[i as usize] == CORPO)
            .map(|i| Estado::of(sim, reg, i))
            .collect(),
    )
}

fn ligacoes(sim: &Sim) -> usize {
    let p = &sim.particles;
    sim.constraints
        .distance
        .iter()
        .filter(|d| p.body[d.a as usize] == CORPO && p.body[d.b as usize] == CORPO)
        .count()
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let classes = MaterialClasses::default();
    let grid = RegionGrid::new_columns(4.0);
    let coord = RegionCoord::new(0, 0, 0);
    let region = grid.region(coord);
    let terreno = FlatTerrain(0.0);

    println!("== 1. agregar e desagregar diretamente ==");
    let mut sim = cena(&reg);
    sim.step_n(30);
    let antes = Ledger::of_sim(&sim, &reg);
    let corpo_antes = corpo(&sim, &reg);
    let lig_antes = ligacoes(&sim);
    println!(
        "  {} partículas na região, corpo importante com {} partículas e {} ligações",
        sim.particles.alive_count(),
        corpo_antes.len(),
        lig_antes
    );
    linha("antes", &antes);
    let opts = AggregateOptions {
        important_bodies: &[],
        classes: &classes,
        terrain: Some(&terreno),
        population: None,
        time_s: sim.time,
        whole_sim: false,
        area_m2: grid.area(),
    };
    let resumo = aggregate(&region, &mut sim, &reg, &opts);
    let meio = Ledger::of_summary(&resumo);
    println!(
        "  agregado: {} partículas restantes no Sim; resumo com {} materiais, água {:.3} kg, \
         biomassa {:.3} kg, T média {:.2} °C, umidade média {:.3}, cinética {:.4} J, corpos \
         preservados {:?}",
        sim.particles.alive_count(),
        resumo.materials.len(),
        resumo.water_mass,
        resumo.biomass,
        resumo.mean_temperature,
        resumo.mean_moisture,
        resumo.kinetic_energy,
        resumo.preserved.bodies
    );
    linha("resumo", &meio);
    conferir(&antes.diff(&meio));
    let mut rng = DetRng::new(42);
    let rep = disaggregate(
        &resumo,
        &mut sim,
        &reg,
        &mut rng,
        &DisaggregateOptions {
            terrain: &terreno,
            ..DisaggregateOptions::default()
        },
    );
    let depois = Ledger::of_sim(&sim, &reg);
    println!(
        "  desagregado: {} partículas soltas + {} guardadas",
        rep.loose.len(),
        rep.preserved.len()
    );
    linha("depois", &depois);
    conferir(&antes.diff(&depois));
    let corpo_depois = corpo(&sim, &reg);
    println!(
        "  corpo importante idêntico (todos os campos, bit a bit): {}; ligações {} → {}",
        !corpo_antes.is_empty() && corpo_antes == corpo_depois,
        lig_antes,
        ligacoes(&sim)
    );
    // camadas: água no fundo? (terreno plano: a água fica por cima da terra)
    let alt = |m: MaterialId| {
        let v: Vec<f32> = sim
            .particles
            .alive()
            .filter(|&i| sim.particles.material[i as usize] == m)
            .map(|i| sim.particles.pos[i as usize].y)
            .collect();
        (
            v.iter().copied().fold(f32::INFINITY, f32::min),
            v.iter().copied().fold(f32::NEG_INFINITY, f32::max),
        )
    };
    let (t0, t1) = alt(reg.id("terra"));
    let (a0, a1) = alt(reg.id("agua"));
    println!("  camadas: terra y ∈ [{t0:.2}, {t1:.2}] m, água y ∈ [{a0:.2}, {a1:.2}] m");

    println!();
    println!("== 2. LodManager: o foco se afasta e volta ==");
    let mut sim = cena(&reg);
    sim.step_n(30);
    let total0 = Ledger::of_sim(&sim, &reg);
    let policy = LodPolicy {
        active_radius: 8.0,
        reduced_radius: 30.0,
        hysteresis: 2.0,
        reduced_every: 4,
        merge_factor: 2.0,
        ..LodPolicy::default()
    };
    let mut man = LodManager::new(grid.clone(), policy, &reg, 7);
    man.adopt_sim(&sim);
    let clima = ConstantClimate(RegionClimate {
        air_temperature: 15.0,
        precipitation_mm_day: 0.0,
        ..RegionClimate::default()
    });
    let ctx = LodContext {
        registry: &reg,
        terrain: &terreno,
        climate: &clima,
        important_bodies: &[],
        population: None,
    };
    let trajeto = [
        (Vec3::new(2.0, 1.0, 2.0), 20),
        (Vec3::new(25.0, 1.0, 2.0), 40),
        (Vec3::new(80.0, 1.0, 2.0), 20),
        (Vec3::new(2.0, 1.0, 2.0), 20),
    ];
    let mut corpo_no_resumo = None;
    for (foco, passos) in trajeto {
        println!(
            "  foco em ({:.0}, {:.0}, {:.0}) por {passos} passos",
            foco.x, foco.y, foco.z
        );
        for _ in 0..passos {
            sim.step();
            if man.level(coord) == LodLevel::Agregado
                && let Some(s) = man.aggregate.get(coord)
            {
                corpo_no_resumo = Some(canonico(Estado::from_saved(&s.preserved)));
            }
            let rep = man.update(&mut sim, &[foco], &ctx);
            for r in &rep.transitions {
                println!(
                    "  troca {} {} → {}: partículas {} → {} (corpos preservados {:?})",
                    r.coord,
                    r.from,
                    r.to,
                    r.particles_before,
                    r.particles_after,
                    r.preserved_bodies
                );
                linha("antes", &r.before);
                linha("depois", &r.after);
                conferir(&r.diff());
                if r.from == LodLevel::Agregado && r.to == LodLevel::Ativo {
                    let guardado = corpo_no_resumo.clone().unwrap_or_default();
                    let agora = corpo(&sim, &reg);
                    println!(
                        "  corpo importante voltou idêntico ao estado guardado no agregado: {} \
                         ({} partículas, {} ligações)",
                        !guardado.is_empty() && guardado == agora,
                        agora.len(),
                        ligacoes(&sim)
                    );
                }
                if let Some(red) = man.reduced(coord)
                    && r.to == LodLevel::Reduzido
                {
                    println!(
                        "  reduzido: {} partículas no Sim da região (representam {}), dt {:.4} s",
                        red.sim.particles.alive_count(),
                        red.represented_count(),
                        red.sim.config.dt
                    );
                }
            }
        }
    }
    let total1 = man.totals(&sim, &reg);
    println!(
        "  nível final {}; massa total {:.4} → {:.4} kg (o agregado troca calor com o clima; a \
         água perdeu a velocidade, que virou calor)",
        man.level(coord),
        total0.total_mass,
        total1.total_mass
    );
}
