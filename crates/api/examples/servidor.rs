//! Sobe a engine com a API gRPC sobre a cena 3D do modelo de projeto (`cenas/inicial.scene.ron`,
//! num projeto temporário) e fica tocando por N segundos ou até Ctrl+C.
//!
//! ```text
//! cargo run -p api --example servidor -- [--segundos 30] [--porta 47960] [--projeto <pasta>]
//!     [--cena cenas/inicial.scene.ron] [--modo editor|runtime|headless] [--sem-scripts]
//! ```
//!
//! Com o servidor no ar, outros processos conectam em `tcp://127.0.0.1:<porta>`: o exemplo
//! `cliente_grpc -- --endereco tcp://127.0.0.1:47960`, o host de scripts C#
//! (`evengia-scripthost --engine tcp://127.0.0.1:47960 --scripts <pasta>`) ou o `grpcurl`.

mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    api::init_tracing();
    let segundos: u64 = comum::opcao("--segundos")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(30);
    let modo = match comum::opcao("--modo").as_deref() {
        None | Some("editor") => EngineMode::Editor,
        Some("runtime") => EngineMode::Runtime,
        Some("headless") => EngineMode::Headless,
        Some(m) => return Err(format!("modo desconhecido '{m}'").into()),
    };
    let temporario;
    let projeto = match comum::opcao("--projeto") {
        Some(p) => std::path::PathBuf::from(p),
        None => {
            temporario = comum::ProjetoTemporario::novo("servidor")?;
            temporario.raiz().to_path_buf()
        }
    };
    let mut cfg = EngineConfig::new(&projeto, modo);
    cfg.cena = Some(comum::opcao("--cena").unwrap_or_else(|| "cenas/inicial.scene.ron".into()));
    if comum::tem("--sem-scripts") {
        cfg.scripts = ScriptHostMode::Off;
    }
    let t0 = Instant::now();
    let handle = EngineHandle::open(cfg)?;
    println!(
        "engine aberta em {:.2} s: {:?}",
        t0.elapsed().as_secs_f64(),
        handle.with(|e| e.state())
    );
    let mut scfg = ServerConfig::from_env()?;
    if let Some(p) = comum::opcao("--porta") {
        scfg.endereco.set_port(p.parse()?);
    }
    let mut servidor = GrpcServer::start(handle.clone(), scfg)?;
    println!("API gRPC em {} (Ctrl+C para sair)", servidor.uri());
    handle.with_mut(|e| e.play());

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let fim = tokio::time::sleep(Duration::from_secs(segundos));
        tokio::pin!(fim);
        let mut relogio = tokio::time::interval(Duration::from_secs(5));
        loop {
            tokio::select! {
                _ = &mut fim => { println!("{segundos} s se passaram"); break; }
                _ = tokio::signal::ctrl_c() => { println!("Ctrl+C"); break; }
                _ = relogio.tick() => {
                    let (s, m, h) = handle.with(|e| (e.state(), e.metrics(), e.script_status()));
                    println!(
                        "passo {} t={:.2} s, {} partículas, passo {:.2} ms (média {:.2}), assinantes {}, scripts '{}' {:?}",
                        s.passo, s.tempo_s, s.particulas, m.passo_ms, m.passo_ms_medio,
                        handle.events().len(), h.estado, h.scripts
                    );
                }
            }
        }
    });
    servidor.stop();
    handle.shutdown();
    println!("desligado: {:?}", handle.with(|e| e.state()));
    Ok(())
}
