//! Exemplo: transições de material com o `sim-core`.
//!
//! 1. Gelo aquecido vira água (com patamar de calor latente a 0 °C).
//! 2. Madeira seca e madeira molhada perto de uma chapa quente: tempo até a ignição de cada
//!    uma, combustão, brasa e massa de fumaça.
//! 3. Terra recebendo água: absorve, vira lama, e o excesso fica como poça.
//!
//! `cargo run -p materials --example transicoes`

use materials::{MaterialLibrary, TransitionEngine};
use sim_core::{
    Collider, MaterialId, ParticleDesc, ParticleFlags, Phase, Sim, SimConfig, SimEvent,
    StaticCollider, Vec3,
};

fn chao(sim: &mut Sim) {
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: MaterialId::UNKNOWN,
    });
}

fn nova_sim(lib: &MaterialLibrary, dt: f32, troca_com_ambiente: bool) -> Sim {
    let mut sim = Sim::new(SimConfig {
        dt,
        substeps: 2,
        ambient_exchange: if troca_com_ambiente { 1.0 } else { 0.0 },
        ..SimConfig::default()
    });
    lib.sync_table(&mut sim);
    chao(&mut sim);
    sim
}

fn massa(sim: &Sim, i: u32) -> f32 {
    sim.particles.mass(i)
}

fn gelo(lib: &MaterialLibrary) {
    println!("== 1. gelo aquecido (sistema isolado: sem troca com o ar) ==");
    let mut sim = nova_sim(lib, 1.0 / 30.0, false);
    let mut eng = TransitionEngine::from_library(lib);
    let reg = lib.registry();
    let gelo = reg.id("gelo");
    let agua = reg.id("agua");
    let mut ids = Vec::new();
    for x in 0..3 {
        for y in 0..3 {
            for z in 0..3 {
                ids.push(sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x as f32 * 0.04, 0.02 + y as f32 * 0.04, z as f32 * 0.04),
                    radius: 0.02,
                    material: gelo,
                    temperature: -10.0,
                    phase: Phase::Solid,
                    ..ParticleDesc::default()
                }));
            }
        }
    }
    let m_total: f32 = ids.iter().map(|&i| massa(&sim, i)).sum();
    // aquecedor de 400 W/kg sobre o cubo (feito aqui, fora das regras)
    let watts_per_kg = 400.0;
    let mut energia = 0.0f64;
    let mut t_primeira = None;
    let mut t_ultima = None;
    let mut patamar = Vec::new();
    for passo in 0..60_000 {
        let dt = sim.config.dt;
        for &i in &ids {
            if sim.particles.is_alive(i) {
                let c = sim
                    .materials
                    .get(sim.particles.material[i as usize])
                    .specific_heat;
                sim.particles.temperature[i as usize] += watts_per_kg * dt / c;
                energia += (watts_per_kg * dt * massa(&sim, i)) as f64;
            }
        }
        sim.step();
        eng.apply(&mut sim, reg, dt);
        let n_agua = ids
            .iter()
            .filter(|&&i| sim.particles.material[i as usize] == agua)
            .count();
        if n_agua > 0 && t_primeira.is_none() {
            t_primeira = Some(sim.time);
        }
        if passo % 450 == 0 {
            let tm: f32 = ids
                .iter()
                .map(|&i| sim.particles.temperature[i as usize])
                .sum::<f32>()
                / ids.len() as f32;
            patamar.push((sim.time, tm, n_agua));
        }
        if n_agua == ids.len() {
            t_ultima = Some(sim.time);
            break;
        }
    }
    for (t, tm, n) in &patamar {
        println!("  t = {t:>6.1} s  T média = {tm:>6.2} °C  partículas de água = {n:>2}/27");
    }
    let tm: f32 = ids
        .iter()
        .map(|&i| sim.particles.temperature[i as usize])
        .sum::<f32>()
        / ids.len() as f32;
    // energia esperada: aquecer o gelo de -10 a 0, fundir, e aquecer a água até T final
    let esperado = m_total as f64 * (2100.0 * 10.0 + 334_000.0 + 4186.0 * tm as f64);
    println!(
        "  primeira partícula derreteu em {:.1} s, todas em {:.1} s (massa {:.3} kg, T final \
         {:.2} °C)",
        t_primeira.unwrap_or(f64::NAN),
        t_ultima.unwrap_or(f64::NAN),
        m_total,
        tm
    );
    println!(
        "  energia fornecida {:.0} J; esperado (calor sensível + latente de 334 kJ/kg) {:.0} J \
         ({:+.2}%)",
        energia,
        esperado,
        (energia / esperado - 1.0) * 100.0
    );
    println!(
        "  calor latente contabilizado pelo motor: {:.0} J",
        eng.total.latent_heat_j
    );
}

fn madeira(lib: &MaterialLibrary) {
    println!();
    println!("== 2. madeira seca x molhada perto de uma chapa a 900 °C ==");
    let mut sim = nova_sim(lib, 1.0 / 30.0, true);
    let mut eng = TransitionEngine::from_library(lib);
    let reg = lib.registry();
    let ferro = reg.id("ferro");
    let madeira = reg.id("madeira");
    let fumaca = reg.id("fumaca");
    let brasa = reg.id("brasa");
    let cinza = reg.id("cinza");
    let r = 0.025;
    let mut chapa = Vec::new();
    for ix in -2..=2 {
        for iz in -2..=2 {
            chapa.push(sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(ix as f32 * 2.0 * r, r, iz as f32 * 2.0 * r),
                radius: r,
                material: ferro,
                temperature: 900.0,
                flags: ParticleFlags::FIXED,
                ..ParticleDesc::default()
            }));
        }
    }
    let graveto = |x0: f32, umidade: f32, sim: &mut Sim| -> Vec<u32> {
        let mut v = Vec::new();
        for ix in 0..3 {
            for iz in -1..=1 {
                v.push(sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(
                        x0 + ix as f32 * 2.0 * r * x0.signum(),
                        r,
                        iz as f32 * 2.0 * r,
                    ),
                    radius: r,
                    material: madeira,
                    temperature: 20.0,
                    moisture: umidade,
                    ..ParticleDesc::default()
                }));
            }
        }
        v
    };
    let seca = graveto(0.18, 0.08, &mut sim);
    let molhada = graveto(-0.18, 0.45, &mut sim);
    let m0_seca: f32 = seca.iter().map(|&i| massa(&sim, i)).sum();
    let m0_molhada: f32 = molhada.iter().map(|&i| massa(&sim, i)).sum();
    let mut ign_seca = None;
    let mut ign_molhada = None;
    let mut max_fumaca = 0.0f32;
    let mut relatorio = Vec::new();
    let dt = sim.config.dt;
    let limite = 1500.0;
    while sim.time < limite {
        for &i in &chapa {
            sim.particles.temperature[i as usize] = 900.0;
        }
        sim.step();
        eng.apply(&mut sim, reg, dt);
        for e in &sim.events {
            if let SimEvent::Ignition { particle, .. } = e {
                if seca.contains(particle) && ign_seca.is_none() {
                    ign_seca = Some(sim.time);
                }
                if molhada.contains(particle) && ign_molhada.is_none() {
                    ign_molhada = Some(sim.time);
                }
            }
        }
        let fum: f32 = sim
            .particles
            .alive()
            .filter(|&i| sim.particles.material[i as usize] == fumaca)
            .map(|i| massa(&sim, i))
            .sum();
        let fum = fum + 0.0;
        max_fumaca = max_fumaca.max(fum);
        if sim.step_index.is_multiple_of((60.0 / dt) as u64) {
            let est = |ids: &[u32]| {
                let vivas: Vec<u32> = ids
                    .iter()
                    .copied()
                    .filter(|&i| sim.particles.is_alive(i))
                    .collect();
                let t = vivas
                    .iter()
                    .map(|&i| sim.particles.temperature[i as usize])
                    .sum::<f32>()
                    / vivas.len().max(1) as f32;
                let u = vivas
                    .iter()
                    .map(|&i| sim.particles.moisture[i as usize])
                    .sum::<f32>()
                    / vivas.len().max(1) as f32;
                let fogo = vivas
                    .iter()
                    .filter(|&&i| sim.particles.flags[i as usize].contains(ParticleFlags::BURNING))
                    .count();
                let br = vivas
                    .iter()
                    .filter(|&&i| sim.particles.material[i as usize] == brasa)
                    .count();
                let ci = vivas
                    .iter()
                    .filter(|&&i| sim.particles.material[i as usize] == cinza)
                    .count();
                (t, u, fogo, br, ci)
            };
            relatorio.push((sim.time, est(&seca), est(&molhada), fum));
        }
        let terminou = ign_seca.is_some()
            && ign_molhada.is_some()
            && seca
                .iter()
                .chain(molhada.iter())
                .all(|&i| !sim.particles.flags[i as usize].contains(ParticleFlags::BURNING));
        if terminou {
            break;
        }
    }
    println!("  (T °C, umidade, em chamas, brasas, cinzas) por minuto:");
    for (t, s, m, f) in &relatorio {
        println!(
            "  t = {:>5.0} s  seca: {:>5.0} °C u={:.2} fogo={} brasa={} cinza={}  |  molhada: {:>5.0} \
             °C u={:.2} fogo={} brasa={} cinza={}  | fumaça no ar {:.4} kg",
            t, s.0, s.1, s.2, s.3, s.4, m.0, m.1, m.2, m.3, m.4, f
        );
    }
    let fmt = |o: Option<f64>| match o {
        Some(t) => format!("{t:.1} s"),
        None => format!("não acendeu em {limite:.0} s"),
    };
    println!(
        "  ignição: seca em {}, molhada em {}",
        fmt(ign_seca),
        fmt(ign_molhada)
    );
    let m_seca: f32 = seca
        .iter()
        .filter(|&&i| sim.particles.is_alive(i))
        .map(|&i| massa(&sim, i))
        .sum();
    let m_molhada: f32 = molhada
        .iter()
        .filter(|&&i| sim.particles.is_alive(i))
        .map(|&i| massa(&sim, i))
        .sum();
    println!(
        "  massa: seca {:.3} → {:.3} kg, molhada {:.3} → {:.3} kg",
        m0_seca, m_seca, m0_molhada, m_molhada
    );
    let t = &eng.total;
    println!(
        "  combustível queimado {:.3} kg, calor liberado {:.2} MJ, água evaporada {:.3} kg",
        t.fuel_burned_kg,
        t.heat_released_j / 1e6,
        t.evaporated_kg
    );
    println!(
        "  fumaça emitida {:.4} kg (pico no ar {:.4} kg, dissipada {:.4} kg), gás invisível \
         {:.4} kg, partículas criadas {}, ignições {}, apagadas {}",
        t.emitted_kg,
        max_fumaca,
        t.dissipated_kg,
        t.gas_to_air_kg,
        t.spawned,
        t.ignitions,
        t.extinctions
    );
}

fn lama(lib: &MaterialLibrary) {
    println!();
    println!("== 3. terra recebendo chuva ==");
    let mut sim = nova_sim(lib, 1.0 / 60.0, true);
    let mut eng = TransitionEngine::from_library(lib);
    let reg = lib.registry();
    let terra = reg.id("terra");
    let lama = reg.id("lama");
    let agua = reg.id("agua");
    let r = 0.04;
    for ix in 0..8 {
        for iz in 0..8 {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(ix as f32 * 2.0 * r, r, iz as f32 * 2.0 * r),
                radius: r,
                material: terra,
                temperature: 18.0,
                moisture: 0.05,
                ..ParticleDesc::default()
            });
        }
    }
    // chuva: 16 gotas grandes caindo sobre a metade de cá do canteiro
    for k in 0..16 {
        let ix = k % 4;
        let iz = k / 4;
        sim.spawn_particle(ParticleDesc {
            pos: Vec3::new(
                (1 + 2 * ix) as f32 * 2.0 * r * 0.5 + 0.01,
                0.4,
                (1 + 2 * iz) as f32 * 2.0 * r * 0.5 - 0.01,
            ),
            radius: r,
            material: agua,
            temperature: 15.0,
            phase: Phase::Liquid,
            ..ParticleDesc::default()
        });
    }
    let total0: f32 = sim.particles.alive().map(|i| massa(&sim, i)).sum();
    let dt = sim.config.dt;
    for passo in 0..=7200 {
        if passo > 0 {
            sim.step();
            eng.apply(&mut sim, reg, dt);
        }
        if passo % 600 == 0 {
            let conta = |m| {
                sim.particles
                    .alive()
                    .filter(|&i| sim.particles.material[i as usize] == m)
                    .count()
            };
            let solo: Vec<u32> = sim
                .particles
                .alive()
                .filter(|&i| {
                    let m = sim.particles.material[i as usize];
                    m == terra || m == lama
                })
                .collect();
            let u = solo
                .iter()
                .map(|&i| sim.particles.moisture[i as usize])
                .sum::<f32>()
                / solo.len().max(1) as f32;
            let total: f32 = sim.particles.alive().map(|i| massa(&sim, i)).sum();
            println!(
                "  t = {:>4.1} s  terra {:>2}  lama {:>2}  água livre (poça) {:>3}  umidade média \
                 do solo {:.3}  massa total {:.3} kg (+ evaporada {:.4} kg)",
                sim.time,
                conta(terra),
                conta(lama),
                conta(agua),
                u,
                total,
                eng.total.evaporated_kg
            );
        }
    }
    let total: f32 = sim.particles.alive().map(|i| massa(&sim, i)).sum();
    println!(
        "  água absorvida {:.3} kg; massa inicial {:.3} kg, final + evaporada {:.3} kg; trocas \
         de material {}",
        eng.total.absorbed_kg,
        total0,
        total as f64 + eng.total.evaporated_kg,
        eng.total.phase_changes
    );
}

fn main() {
    let lib = MaterialLibrary::builtin();
    gelo(&lib);
    madeira(&lib);
    lama(&lib);
}
