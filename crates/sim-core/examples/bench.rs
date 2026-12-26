//! Benchmark de partículas por segundo na CPU (e na GPU, com a feature `gpu`) para tamanhos
//! crescentes. O tempo é medido aqui, fora da simulação (a simulação não usa relógio).
//!
//! Uso:
//! `cargo run -p sim-core --release --example bench -- [--sizes 10000,50000] [--steps 60]
//!  [--liquid 0.3] [--cpu-only] [--gpu-only] [--json saida.json]`
//!
//! "Partículas por segundo" = partículas × passos de 1/60 s simulados por segundo de relógio.
//! A meta de orçamento está em `crates/sim-core/ORCAMENTO.md`.

use sim_core::scenes;
use std::time::Instant;

/// Uma linha da tabela.
#[derive(Clone, Debug, serde::Serialize)]
struct Row {
    backend: String,
    particles: u32,
    steps: u32,
    seconds: f64,
    steps_per_second: f64,
    particles_per_second: f64,
    ms_per_step: f64,
    substeps_last: u32,
}

fn arg<T: std::str::FromStr>(args: &[String], name: &str) -> Option<T> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
}

fn cpu_row(n: u32, steps: u32, liquid: f32, warmup: u32) -> Row {
    let mut s = scenes::bench(n, liquid);
    s.sim.step_n(warmup);
    let t0 = Instant::now();
    s.sim.step_n(steps);
    let secs = t0.elapsed().as_secs_f64();
    let m = s.sim.metrics();
    if m.non_finite {
        eprintln!("aviso: valores não finitos na cena de {n} partículas");
    }
    row("cpu", m.particles, steps, secs, m.substeps)
}

fn row(backend: &str, particles: u32, steps: u32, secs: f64, substeps: u32) -> Row {
    let sps = steps as f64 / secs.max(1e-9);
    Row {
        backend: backend.into(),
        particles,
        steps,
        seconds: secs,
        steps_per_second: sps,
        particles_per_second: sps * particles as f64,
        ms_per_step: 1000.0 * secs / steps.max(1) as f64,
        substeps_last: substeps,
    }
}

#[cfg(feature = "gpu")]
fn gpu_row(
    gpu: &mut sim_core::gpu::GpuSolver,
    n: u32,
    steps: u32,
    liquid: f32,
    warmup: u32,
) -> Result<Row, sim_core::gpu::GpuError> {
    let mut s = scenes::bench(n, liquid);
    if let Some(m) = std::env::var("BENCH_MAXSUB")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        s.sim.config.max_substeps = m;
    }
    gpu.upload(&s.sim)?;
    gpu.step(warmup)?;
    gpu.finish()?;
    let t0 = Instant::now();
    gpu.step(steps)?;
    let enc = t0.elapsed().as_secs_f64();
    gpu.finish()?;
    let secs = t0.elapsed().as_secs_f64();
    if std::env::var("BENCH_DETALHE").is_ok() {
        eprintln!(
            "  gpu: codificação+envio {:.2} ms/passo, total {:.2} ms/passo",
            1000.0 * enc / steps as f64,
            1000.0 * secs / steps as f64
        );
    }
    if std::env::var("BENCH_FASES").is_ok() {
        let mut f = gpu.medir_fases()?;
        f.sort_by(|a, b| b.1.total_cmp(&a.1));
        let total: f64 = f.iter().map(|x| x.1).sum();
        println!("  fases na placa, um passo: {total:.2} ms");
        for (nome, ms, vezes) in f.iter().take(14) {
            println!("    {nome:<18} {ms:7.2} ms em {vezes} chamadas");
        }
    }
    gpu.download(&mut s.sim)?;
    let m = s.sim.metrics();
    if m.non_finite {
        eprintln!("aviso: valores não finitos (GPU) na cena de {n} partículas");
    }
    Ok(row("gpu", m.particles, steps, secs, m.substeps))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let sizes: Vec<u32> = arg::<String>(&args, "--sizes")
        .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_else(|| vec![10_000, 50_000, 100_000, 200_000, 500_000]);
    let steps: u32 = arg(&args, "--steps").unwrap_or(30);
    let liquid: f32 = arg(&args, "--liquid").unwrap_or(0.3);
    let warmup: u32 = arg(&args, "--warmup").unwrap_or(10);
    let json: Option<String> = arg(&args, "--json");
    let cpu = !args.iter().any(|a| a == "--gpu-only");
    #[allow(unused_variables)]
    let gpu = !args.iter().any(|a| a == "--cpu-only");
    let mut rows: Vec<Row> = Vec::new();
    println!(
        "cena: areia + {:.0}% água numa caixa 3D, {steps} passos de 1/60 s após {warmup} de aquecimento",
        liquid * 100.0
    );
    println!("threads rayon: {}", rayon::current_num_threads());
    println!(
        "{:<8} {:>10} {:>10} {:>12} {:>16} {:>6}",
        "backend", "partículas", "ms/passo", "passos/s", "partículas/s", "sub"
    );
    let print = |r: &Row| {
        println!(
            "{:<8} {:>10} {:>10.2} {:>12.1} {:>16.3e} {:>6}",
            r.backend,
            r.particles,
            r.ms_per_step,
            r.steps_per_second,
            r.particles_per_second,
            r.substeps_last
        );
    };
    #[cfg(feature = "gpu")]
    let mut gpu_solver = if gpu {
        // carimbos de tempo por fase, se pedidos
        let ctx = sim_core::gpu::Contexto::novo(sim_core::gpu::OpcoesContexto {
            placa: arg(&args, "--placa"),
            recursos: sim_core::gpu::GpuSolver::RECURSOS_FASES,
            ..Default::default()
        });
        match ctx.and_then(|c| sim_core::gpu::GpuSolver::com_contexto(&c)) {
            Ok(g) => {
                println!("GPU: {}", g.adapter_name());
                Some(g)
            }
            Err(e) => {
                eprintln!("GPU indisponível: {e}");
                None
            }
        }
    } else {
        None
    };
    #[cfg(not(feature = "gpu"))]
    if gpu && !cpu {
        eprintln!("compilado sem a feature `gpu`: rode com `--features gpu`");
    }
    for &n in &sizes {
        if cpu {
            let r = cpu_row(n, steps, liquid, warmup);
            print(&r);
            rows.push(r);
        }
        #[cfg(feature = "gpu")]
        if let Some(g) = gpu_solver.as_mut() {
            match gpu_row(g, n, steps, liquid, warmup) {
                Ok(r) => {
                    print(&r);
                    rows.push(r);
                }
                Err(e) => eprintln!("GPU falhou com {n} partículas: {e}"),
            }
        }
    }
    if let Some(path) = json {
        match serde_json::to_string_pretty(&rows) {
            Ok(txt) => match std::fs::write(&path, txt) {
                Ok(()) => println!("resultado gravado em {path}"),
                Err(e) => eprintln!("não foi possível gravar {path}: {e}"),
            },
            Err(e) => eprintln!("falha ao gerar JSON: {e}"),
        }
    }
}
