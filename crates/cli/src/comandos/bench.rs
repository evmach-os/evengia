//! `evengia bench`: mede o solver do `sim-core` na CPU e na GPU, a latência da API (em processo e
//! por gRPC), aplicar/desfazer operações de cena e o tempo de um print por render headless, e
//! grava o resultado em JSON (`docs/benchmarks/bench-<data>.json`).

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context as _;
use api::{
    CaptureRequest, EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode,
    ServerConfig,
};
use clap::Args;
use serde_json::{Value, json};
use sim_core::Dim;
use sim_core::scenes;
use world::{Author, SceneOp};

use super::gravar_json;
use crate::captura::CapturaRender;

/// `evengia bench`.
#[derive(Debug, Clone, Args)]
pub struct ArgsBench {
    /// Pasta onde gravar o JSON.
    #[arg(long, default_value = "docs/benchmarks")]
    pub saida: PathBuf,
    /// Passos medidos por cena do solver.
    #[arg(long, default_value_t = 120)]
    pub passos: u32,
    /// Chamadas medidas na latência da API.
    #[arg(long, default_value_t = 2000)]
    pub chamadas: u32,
    /// Projeto para medir a API (padrão: um projeto novo do modelo, numa pasta temporária).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Não mede a GPU.
    #[arg(long)]
    pub sem_gpu: bool,
    /// Não mede o print (render headless).
    #[arg(long)]
    pub sem_render: bool,
}

fn estatisticas(mut amostras: Vec<f64>) -> Value {
    if amostras.is_empty() {
        return Value::Null;
    }
    amostras.sort_by(f64::total_cmp);
    let n = amostras.len();
    let media = amostras.iter().sum::<f64>() / n as f64;
    let pct = |p: f64| amostras[((n as f64 - 1.0) * p).round() as usize];
    json!({ "n": n, "media": media, "p50": pct(0.5), "p99": pct(0.99), "max": amostras[n - 1] })
}

fn cenas() -> Vec<(&'static str, scenes::Scene)> {
    vec![
        ("pilha 3D 12³", scenes::pile(Dim::D3, 12)),
        ("líquido 3D 16", scenes::liquid_box(Dim::D3, 16)),
        (
            "coluna granular 3D",
            scenes::granular_column(Dim::D3, false),
        ),
        ("corpo mole 3D", scenes::soft_body(Dim::D3)),
        ("corda 3D", scenes::rope(Dim::D3)),
    ]
}

fn medir_cpu(passos: u32) -> Vec<Value> {
    let mut out = Vec::new();
    for (nome, mut s) in cenas() {
        let n = s.sim.particles.alive_count();
        s.sim.step_n(10);
        let t = Instant::now();
        s.sim.step_n(passos);
        let ms = t.elapsed().as_secs_f64() * 1000.0 / passos as f64;
        println!("  CPU {nome:<22} {n:>7} partículas  {ms:>8.3} ms/passo");
        out.push(json!({ "cena": nome, "particulas": n, "ms_por_passo": ms, "passos": passos }));
    }
    out
}

fn medir_gpu(passos: u32) -> Value {
    let mut gpu = match sim_core::gpu::GpuSolver::new() {
        Ok(g) => g,
        Err(e) => {
            println!("  GPU indisponível: {e}");
            return json!({ "disponivel": false, "erro": e.to_string() });
        }
    };
    let adaptador = gpu.adapter_name().to_string();
    println!("  GPU: {adaptador}");
    let mut cenas_gpu = Vec::new();
    for (nome, mut s) in cenas() {
        let n = s.sim.particles.alive_count();
        let r = (|| -> Result<f64, sim_core::gpu::GpuError> {
            gpu.upload(&s.sim)?;
            gpu.step(10)?;
            gpu.download(&mut s.sim)?;
            let t = Instant::now();
            gpu.step(passos)?;
            gpu.download(&mut s.sim)?;
            Ok(t.elapsed().as_secs_f64() * 1000.0 / passos as f64)
        })();
        match r {
            Ok(ms) => {
                println!("  GPU {nome:<22} {n:>7} partículas  {ms:>8.3} ms/passo");
                cenas_gpu.push(
                    json!({ "cena": nome, "particulas": n, "ms_por_passo": ms, "passos": passos }),
                );
            }
            Err(e) => {
                println!("  GPU {nome:<22} falhou: {e}");
                cenas_gpu.push(json!({ "cena": nome, "erro": e.to_string() }));
            }
        }
    }
    json!({ "disponivel": true, "adaptador": adaptador, "cenas": cenas_gpu })
}

/// Mede e grava.
pub fn executar(a: ArgsBench) -> anyhow::Result<ExitCode> {
    let inicio = Instant::now();
    println!("Solver (sim-core), {} passos por cena:", a.passos);
    let cpu = medir_cpu(a.passos);
    let gpu = if a.sem_gpu {
        json!({ "disponivel": false, "erro": "pulado (--sem-gpu)" })
    } else {
        medir_gpu(a.passos)
    };

    // Projeto da medição da API.
    let temporario;
    let raiz = match &a.projeto {
        Some(p) => super::pasta_do_projeto(Some(p.clone()))?,
        None => {
            temporario = std::env::temp_dir().join(format!("evengia-bench-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&temporario);
            world::Project::create(&temporario, "Bench")?;
            temporario.clone()
        }
    };
    println!("API sobre {}:", raiz.display());
    let mut cfg = EngineConfig::new(&raiz, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    if !a.sem_render {
        cfg = cfg.with_capture(Box::new(CapturaRender::new()));
    }
    let t = Instant::now();
    let handle = EngineHandle::open(cfg).map_err(|e| anyhow::anyhow!("a engine não abriu: {e}"))?;
    let abrir_ms = t.elapsed().as_secs_f64() * 1000.0;
    let particulas = handle.with(|e| e.state().particulas);
    println!("  abrir a engine: {abrir_ms:.0} ms ({particulas} partículas)");

    let mut em_processo = Vec::with_capacity(a.chamadas as usize);
    for _ in 0..a.chamadas {
        let t = Instant::now();
        let s = handle.with(|e| e.state());
        std::hint::black_box(s);
        em_processo.push(t.elapsed().as_secs_f64() * 1e6);
    }
    let em_processo = estatisticas(em_processo);
    println!(
        "  estado em processo: média {:.1} µs, p99 {:.1} µs",
        em_processo["media"].as_f64().unwrap_or(0.0),
        em_processo["p99"].as_f64().unwrap_or(0.0)
    );

    let mut ops = Vec::new();
    for i in 0..100 {
        let t = Instant::now();
        handle
            .with_mut(|e| {
                e.apply_ops(
                    vec![SceneOp::DefinirPropriedade {
                        id: None,
                        caminho: "descricao".into(),
                        valor: Some(world::Value::Text(format!("bench {i}"))),
                    }],
                    Author::Claude,
                    true,
                )?;
                e.undo().map(|_| ())
            })
            .map_err(|e| anyhow::anyhow!("aplicar/desfazer: {e}"))?;
        ops.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let ops = estatisticas(ops);
    println!(
        "  aplicar + desfazer operação de cena: média {:.2} ms",
        ops["media"].as_f64().unwrap_or(0.0)
    );

    let grpc = GrpcServer::start(
        handle.clone(),
        ServerConfig {
            endereco: "127.0.0.1:0".parse()?,
            iniciar_scripts: false,
            publicar: false,
        },
    )
    .map_err(|e| anyhow::anyhow!("gRPC: {e}"))?;
    let (uri, chave) = (grpc.http_uri(), grpc.chave());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let chamadas = a.chamadas;
    let grpc_lat = runtime.block_on(async move {
        let canal = tonic::transport::Channel::from_shared(uri)?
            .connect()
            .await
            .map_err(|e| anyhow::anyhow!("conectar no gRPC: {e}"))?;
        let mut cliente =
            api::proto::simulation_client::SimulationClient::with_interceptor(canal, chave);
        for _ in 0..20 {
            let _ = cliente.get_state(api::proto::Empty {}).await;
        }
        let mut v = Vec::with_capacity(chamadas as usize);
        for _ in 0..chamadas {
            let t = Instant::now();
            cliente
                .get_state(api::proto::Empty {})
                .await
                .map_err(|e| anyhow::anyhow!("GetState: {e}"))?;
            v.push(t.elapsed().as_secs_f64() * 1e6);
        }
        Ok::<_, anyhow::Error>(v)
    })?;
    runtime.shutdown_timeout(Duration::from_secs(2));
    drop(grpc);
    let grpc_lat = estatisticas(grpc_lat);
    println!(
        "  GetState por gRPC: média {:.0} µs, p99 {:.0} µs",
        grpc_lat["media"].as_f64().unwrap_or(0.0),
        grpc_lat["p99"].as_f64().unwrap_or(0.0)
    );

    let print = if a.sem_render {
        Value::Null
    } else {
        let req = CaptureRequest {
            camera: String::new(),
            largura: 960,
            altura: 540,
            visualizacao: String::new(),
        };
        let t = Instant::now();
        let primeiro = handle.with(|e| e.screenshot(req.clone()));
        let primeiro_ms = t.elapsed().as_secs_f64() * 1000.0;
        match primeiro {
            Ok(_) => {
                let mut v = Vec::new();
                for _ in 0..10 {
                    let t = Instant::now();
                    let _ = handle.with(|e| e.screenshot(req.clone()));
                    v.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                let s = estatisticas(v);
                println!(
                    "  print 960×540: primeiro {primeiro_ms:.0} ms (com a GPU iniciando), aquecido média {:.0} ms",
                    s["media"].as_f64().unwrap_or(0.0)
                );
                json!({ "largura": 960, "altura": 540, "primeiro_ms": primeiro_ms, "aquecido_ms": s })
            }
            Err(e) => {
                println!("  print indisponível: {e}");
                json!({ "erro": e.to_string() })
            }
        }
    };
    handle.shutdown();

    let agora = mcp::history::horario_iso(SystemTime::now());
    let resultado = json!({
        "data": agora,
        "versao": env!("CARGO_PKG_VERSION"),
        "perfil": if cfg!(debug_assertions) { "debug" } else { "release" },
        "sistema": { "so": std::env::consts::OS, "arquitetura": std::env::consts::ARCH, "nucleos": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) },
        "solver_cpu": cpu,
        "solver_gpu": gpu,
        "api": {
            "projeto_particulas": particulas,
            "abrir_engine_ms": abrir_ms,
            "estado_em_processo_us": em_processo,
            "aplicar_e_desfazer_ms": ops,
            "grpc_get_state_us": grpc_lat,
        },
        "print": print,
        "duracao_s": inicio.elapsed().as_secs_f64(),
    });
    let nome = format!("bench-{}.json", agora.replace([':', '.'], "-"));
    let arquivo = a.saida.join(nome);
    gravar_json(&arquivo, &resultado).context("gravar o resultado")?;
    println!("Resultado em {}", arquivo.display());
    if a.projeto.is_none() {
        let _ = std::fs::remove_dir_all(&raiz);
    }
    Ok(ExitCode::SUCCESS)
}
