//! Perfil de desempenho do solver na CPU (e na GPU, com `--features gpu`): ms por passo e por
//! fase em cenas de jogo — pilha de 20k partículas, líquido de 20k, areia + água de 20k, a cena
//! mista (fogo + tecido + água) e um corpo sintético equivalente ao humano do `bodies` sobre
//! 5k partículas de solo, e esse corpo com terreno de partículas grossas e chuva (raios de 6 mm
//! a 10 cm na mesma cena, como nas cenas do `world`) — com 16 subpassos × 3 iterações (o
//! `recommended_sim_config` do `bodies`) e com 8 × 1.
//!
//! O relógio fica aqui no exemplo: a simulação só avisa o início de cada fase
//! (`Sim::step_observed`), o que não muda o resultado.
//!
//! Uso: `cargo run -p sim-core --release --example perfil -- [--passos 20] [--cena nome]
//! [--so 16x3|8x1] [--rep 3] [--gpu]` (mede `--rep` janelas e mostra a mais rápida)

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::scenes::{self, Scene};
use sim_core::{BodyId, Dim, Sim, StepPhase};
use std::collections::BTreeMap;
use std::time::Instant;

fn arg<T: std::str::FromStr>(args: &[String], name: &str) -> Option<T> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
}

/// Tempo acumulado por fase.
#[derive(Default)]
struct Perfil {
    fases: BTreeMap<StepPhase, f64>,
    atual: Option<(StepPhase, Instant)>,
}

impl Perfil {
    fn marcar(&mut self, f: StepPhase) {
        let agora = Instant::now();
        if let Some((p, t0)) = self.atual.take() {
            *self.fases.entry(p).or_insert(0.0) += (agora - t0).as_secs_f64();
        }
        if f != StepPhase::Done {
            self.atual = Some((f, agora));
        }
    }
}

fn cenas() -> Vec<(&'static str, Box<dyn Fn() -> Scene>)> {
    vec![
        ("pilha 20k", Box::new(|| scenes::pile(Dim::D3, 27))),
        ("líquido 20k", Box::new(|| scenes::liquid_box(Dim::D3, 22))),
        ("areia+água 20k", Box::new(|| scenes::bench(20_000, 0.3))),
        (
            "mista (fogo/tecido/água)",
            Box::new(|| scenes::mixed(Dim::D3)),
        ),
        ("corpo + solo 5k", Box::new(|| scenes::creature(Dim::D3))),
        ("corpo + terreno grosso + chuva", Box::new(corpo_chuva)),
    ]
}

/// O corpo sintético com um trecho de terreno de partículas de 10 cm ao lado do solo fino.
fn corpo_chuva() -> Scene {
    let mut s = scenes::creature(Dim::D3);
    let terra = particle_of(&s.sim, s.mats.soil, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::new(2.7, 0.1, -2.3),
        [40, 1, 24],
        0.1,
        terra,
        0.0,
    );
    s
}

/// Chuva: 6 gotas de 6 mm por passo, a 6 m/s, em posições fixas por passo (determinístico).
fn chover(s: &mut Scene, passo: u32) {
    let mut gota = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    gota.radius = 0.006;
    gota.vel = Vec3::new(0.0, -6.0, 0.0);
    for k in 0..6u32 {
        let h = (passo.wrapping_mul(2_654_435_761) ^ k.wrapping_mul(40_503)).wrapping_mul(97);
        let fx = (h & 0xffff) as f32 / 65535.0;
        let fz = (h >> 16) as f32 / 65535.0;
        gota.pos = Vec3::new(-2.4 + 10.0 * fx, 2.5, -2.0 + 4.0 * fz);
        s.sim.spawn_particle(gota);
    }
}

/// Ações por passo das cenas com corpo (músculos e chuva).
fn acoes(nome: &str, s: &mut Scene, passo: u32) {
    if nome.starts_with("corpo") {
        scenes::muscle_wave(&mut s.sim, passo as f32 / 60.0);
    }
    if nome.contains("chuva") {
        chover(s, passo);
    }
}

fn configurar(sim: &mut Sim, sub: u32, it: u32) {
    sim.config.substeps = sub;
    sim.config.iterations = it;
    sim.config.adaptive_substeps = false;
}

fn rodar_cpu(nome: &str, s: &mut Scene, passos: u32, aquecer: u32, reps: u32) {
    for k in 0..aquecer {
        acoes(nome, s, k);
        s.sim.step();
    }
    // melhor de `reps` janelas (a máquina pode estar ocupada com outros processos)
    let mut melhor: Option<(f64, Perfil)> = None;
    let mut passo = aquecer;
    for _ in 0..reps.max(1) {
        let mut perf = Perfil::default();
        let t0 = Instant::now();
        for _ in 0..passos {
            acoes(nome, s, passo);
            passo += 1;
            s.sim.step_observed(&mut |f| perf.marcar(f));
        }
        let total = t0.elapsed().as_secs_f64() * 1000.0 / passos as f64;
        if melhor.as_ref().is_none_or(|(t, _)| total < *t) {
            melhor = Some((total, perf));
        }
    }
    let Some((total, perf)) = melhor else {
        return;
    };
    let m = s.sim.metrics();
    let fases: Vec<String> = perf
        .fases
        .iter()
        .map(|(f, t)| format!("{f:?}={:.1}", t * 1000.0 / passos as f64))
        .collect();
    println!(
        "  cpu {:>8.1} ms/passo ({:>5.1} passos/s) n={} restr={} cores={} grades/passo={} | {}{}",
        total,
        1000.0 / total,
        m.particles,
        m.constraints,
        m.colors,
        m.grid_builds,
        fases.join(" "),
        if m.non_finite { " !! NÃO FINITO" } else { "" }
    );
}

#[cfg(feature = "gpu")]
fn rodar_gpu(gpu: &mut sim_core::gpu::GpuSolver, s: &mut Scene, passos: u32, aquecer: u32) {
    let r = (|| -> Result<(f64, f64), sim_core::gpu::GpuError> {
        gpu.upload(&s.sim)?;
        gpu.step(aquecer)?;
        gpu.finish()?;
        let t0 = Instant::now();
        gpu.step(passos)?;
        let enc = t0.elapsed().as_secs_f64();
        gpu.finish()?;
        let tot = t0.elapsed().as_secs_f64();
        gpu.download(&mut s.sim)?;
        Ok((enc, tot))
    })();
    match r {
        Ok((enc, tot)) => println!(
            "  gpu {:>8.1} ms/passo ({:>5.1} passos/s), codificação {:.1} ms/passo",
            tot * 1000.0 / passos as f64,
            passos as f64 / tot,
            enc * 1000.0 / passos as f64
        ),
        Err(e) => println!("  gpu: erro {e}"),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let passos: u32 = arg(&args, "--passos").unwrap_or(20);
    let aquecer: u32 = arg(&args, "--aquecer").unwrap_or(10);
    let reps: u32 = arg(&args, "--rep").unwrap_or(3);
    let filtro: Option<String> = arg(&args, "--cena");
    let so: Option<String> = arg(&args, "--so");
    let usar_gpu = args.iter().any(|a| a == "--gpu");
    println!(
        "threads rayon: {} | {passos} passos medidos após {aquecer} de aquecimento",
        rayon::current_num_threads()
    );
    #[cfg(feature = "gpu")]
    let mut gpu = if usar_gpu {
        match sim_core::gpu::GpuSolver::new() {
            Ok(g) => {
                println!("GPU: {}", g.adapter_name());
                Some(g)
            }
            Err(e) => {
                println!("GPU indisponível: {e}");
                None
            }
        }
    } else {
        None
    };
    #[cfg(not(feature = "gpu"))]
    if usar_gpu {
        println!("compilado sem a feature `gpu`");
    }
    for (nome, fazer) in cenas() {
        if filtro.as_ref().is_some_and(|f| !nome.contains(f.as_str())) {
            continue;
        }
        for (sub, it) in [(16u32, 3u32), (8, 1)] {
            let tag = format!("{sub}x{it}");
            if so.as_ref().is_some_and(|s| *s != tag) {
                continue;
            }
            println!("{nome} — {sub} subpassos × {it} iterações");
            let mut s = fazer();
            configurar(&mut s.sim, sub, it);
            #[cfg(feature = "gpu")]
            let base = s.clone();
            rodar_cpu(nome, &mut s, passos, aquecer, reps);
            #[cfg(feature = "gpu")]
            if let Some(g) = gpu.as_mut() {
                let mut sg = base;
                rodar_gpu(g, &mut sg, passos, aquecer);
            }
        }
    }
}
