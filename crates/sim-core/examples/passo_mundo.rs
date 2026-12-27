//! Tempo de `Sim::step` como o mundo o chama: na GPU inclui preparar, enviar o que mudou, rodar, ler e
//! aplicar. Uma cena e um motor por execução.
//!
//! Uso: `cargo run -p sim-core --release --features gpu --example passo_mundo -- --cena humano|mista
//! [--n 20000] [--motor cpu|gpu] [--placa "1660"] [--modo ilha|global] [--passos 60] [--sono]`
//!
//! - `humano`: o corpo humano do `bodies` em pé sobre solo, com o controlador de equilíbrio
//!   (`--agitado`: músculos em onda no máximo, um caso extremo), 5 mil partículas ao todo.
//!   `ilha`: a cena com 4 subpassos e o corpo com 16 (`Sim::definir_subpassos`); `global`: 16 para todos.
//! - `mista`: areia com 30% de água numa caixa, `--n` partículas, subpassos adaptativos.
//!
//! `--quadro`: um passo a cada 16,7 ms, como no jogo; mede o que o passo prende da thread da simulação
//! (na GPU, sem a parte em que a placa trabalha sozinha).
//!
//! `--fases` separa o tempo por fase (só na CPU).
//!
//! Sem `--sono` ninguém dorme: é o pior caso.

use bodies::{
    BalanceController, BodyInstance, BodyParams, MuscleDriver, SpawnOptions, ensure_body_materials,
    generate, recommended_sim_config, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::{BodyId, Collider, Motor, Sim, StaticCollider, StepPhase, Transform, Vec3, scenes};
use std::time::Instant;

fn arg(args: &[String], nome: &str) -> Option<String> {
    let i = args.iter().position(|a| a == nome)?;
    args.get(i + 1).cloned()
}

fn humano(global: bool) -> (Sim, BodyInstance) {
    let mut registry = MaterialRegistry::builtin();
    ensure_body_materials(&mut registry);
    let def = generate(&BodyParams::default(), 7);
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registry.table();
    let terra = registry.id("terra");
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, -1.5),
        (Vec3::NEG_X, -1.5),
        (Vec3::Z, -1.5),
        (Vec3::NEG_Z, -1.5),
    ] {
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane { normal, offset },
            material: terra,
        });
    }
    let inst = spawn_body(
        &def,
        &mut sim,
        &registry,
        &Transform::from_translation(Vec3::Y * 0.205),
        BodyId(1),
        &SpawnOptions::default(),
    );
    // solo de 5 cm até completar 5 mil partículas
    let faltam = 5000usize.saturating_sub(sim.particles.alive_count());
    let camadas = (faltam / 900).max(1) as u32;
    let t = particle_of(&sim, terra, BodyId::NONE);
    let r = 0.05;
    let y = 0.2 - 2.0 * r * camadas as f32 + r;
    if let Collider::Plane { offset, .. } = &mut sim.colliders[0].shape {
        *offset = y - r;
    }
    let ini = Vec3::new(-1.45, y, -1.45);
    spawn_lattice(&mut sim, ini, [30, camadas, 30], r, t, 0.0);
    if !global {
        sim.config.substeps = 4;
        sim.config.adaptive_substeps = true;
        sim.definir_subpassos(BodyId(1), 16);
    }
    (sim, inst)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cena = arg(&args, "--cena").unwrap_or("humano".into());
    let n: u32 = arg(&args, "--n")
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let passos: usize = arg(&args, "--passos")
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let gpu = arg(&args, "--motor").is_some_and(|m| m == "gpu");
    let global = arg(&args, "--modo").is_some_and(|m| m == "global");
    let agitado = args.iter().any(|a| a == "--agitado");
    let (mut sim, inst) = if cena == "humano" {
        let (s, i) = humano(global);
        (s, Some(i))
    } else {
        (scenes::bench(n, 0.3).sim, None)
    };
    let mut equilibrio = inst
        .as_ref()
        .map(|i| (BalanceController::new(i), MuscleDriver::for_body(i)));
    sim.config.sono = args.iter().any(|a| a == "--sono");
    #[cfg_attr(not(feature = "gpu"), allow(unused_mut))]
    let mut placa = "CPU".to_string();
    if gpu {
        #[cfg(feature = "gpu")]
        {
            use sim_core::gpu::{Contexto, OpcoesContexto, enable_shared};
            let ctx = Contexto::novo(OpcoesContexto {
                placa: arg(&args, "--placa"),
                ..Default::default()
            })
            .expect("placa");
            Contexto::definir_compartilhado(ctx);
            placa = enable_shared(true).expect("solver na GPU");
        }
        #[cfg(not(feature = "gpu"))]
        panic!("compile com --features gpu");
    }
    sim.definir_motor(if gpu { Motor::Gpu } else { Motor::Cpu });
    let mut fases = std::collections::BTreeMap::<StepPhase, f64>::new();
    let mut k = 0u32;
    let mut um = |sim: &mut Sim| {
        if agitado {
            scenes::muscle_wave(sim, k as f32 / 60.0);
        } else if let (Some(i), Some((e, m))) = (&inst, &mut equilibrio) {
            let dt = sim.config.dt;
            e.update(i, sim, m, dt, None);
        }
        k += 1;
        let t = Instant::now();
        let mut atual: Option<(StepPhase, Instant)> = None;
        sim.step_observed(&mut |f| {
            let agora = Instant::now();
            if let Some((p, t0)) = atual.replace((f, agora)) {
                *fases.entry(p).or_default() += (agora - t0).as_secs_f64() * 1000.0;
            }
        });
        t.elapsed().as_secs_f64() * 1000.0
    };
    let quadro = args.iter().any(|a| a == "--quadro");
    let mut inicio = Instant::now();
    let mut t = Vec::new();
    for q in 0..passos + 20 {
        if quadro {
            // espera o próximo quadro de 60 Hz: na GPU o passo lançado roda nesse intervalo
            let alvo = std::time::Duration::from_micros(16_667);
            while inicio.elapsed() < alvo {
                std::thread::sleep(std::time::Duration::from_micros(500));
            }
            inicio = Instant::now();
        }
        let ms = um(&mut sim);
        if q >= 20 {
            t.push(ms);
        }
    }
    let media = t.iter().sum::<f64>() / t.len() as f64;
    t.sort_by(f64::total_cmp);
    let m = sim.metrics();
    println!(
        "{cena} | {placa} | {} partículas, {} restrições, {} cores | subpassos {} / {} | média {media:.2} \
         ms, mediana {:.2}, p99 {:.2} | grades {} | estouro {} | dormindo {}{}",
        m.particles,
        m.constraints,
        m.colors,
        m.substeps,
        m.subpassos_ilhas,
        t[t.len() / 2],
        t[(t.len() * 99 / 100).min(t.len() - 1)],
        m.grid_builds,
        m.estouro_vizinhos,
        m.sleeping,
        if m.non_finite { " | NÃO FINITO" } else { "" }
    );
    let p = &sim.particles;
    let mut v: Vec<(f32, u32)> = p.alive().map(|i| (p.vel[i as usize].length(), i)).collect();
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!(
        "  velocidades: mediana {:.2} m/s, mais rápidas:",
        v[v.len() / 2].0
    );
    for (s, i) in v.iter().take(4) {
        let i = *i as usize;
        println!(
            "    {s:.2} m/s raio {:.4} fase {:?} material {} corpo {} em {:.2?}",
            p.radius[i], p.phase[i], p.material[i].0, p.body[i].0, p.pos[i]
        );
    }
    if args.iter().any(|a| a == "--fases") {
        let q = (passos + 20) as f64;
        let l: Vec<String> = fases
            .iter()
            .map(|(f, t)| format!("{f:?} {:.2}", t / q))
            .collect();
        println!("  fases (ms): {}", l.join(", "));
    }
    assert_eq!(m.motor, sim.motor.motor, "motor trocado: {:?}", sim.avisos);
}
