//! O servidor do `evengia-mcp` com uma pasta de dados do usuário própria, para exercitar o modo
//! autônomo com um cliente de verdade sem tocar nas decisões do usuário em `%APPDATA%/Evengia`.
//! Não vai na instalação.
//!
//! cargo run -p cli --example mcp_de_teste -- <projeto> <pasta de dados> [--http <endereço>] [--autonomo]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use mcp::launcher::{HeadlessContext, HeadlessFactory};
use mcp::{Consentimento, McpConfig, McpServer};

async fn servir(
    projeto: &Path,
    dados: PathBuf,
    http: Option<SocketAddr>,
    autonomo: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    Consentimento::em(&dados, projeto).definir_autonomo(autonomo)?;
    let mut config = McpConfig::new(projeto).modo("headless");
    config.dados_usuario = Some(dados);
    let servidor = McpServer::new(config)?;
    let contexto = HeadlessContext {
        projeto: servidor.sandbox().raiz().to_path_buf(),
        sandbox: servidor.sandbox().clone(),
    };
    let fabrica = cli::servidor_mcp::fabrica_headless(None, true);
    for provedor in fabrica.provedores(&contexto).await? {
        servidor.adicionar_provedor(provedor)?;
    }
    for provedor in fabrica.extras() {
        servidor.adicionar_provedor(provedor)?;
    }
    match http {
        Some(endereco) => {
            let http = mcp::http::HttpServer::iniciar(servidor, endereco).await?;
            eprintln!("servindo em {}", http.url());
            tokio::signal::ctrl_c().await?;
            http.encerrar().await?;
        }
        None => servidor.serve_stdio().await?,
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut soltos = Vec::new();
    let (mut http, mut autonomo) = (None, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--autonomo" => autonomo = true,
            "--http" => http = args.next().and_then(|e| e.parse().ok()),
            _ => soltos.push(PathBuf::from(a)),
        }
    }
    let [projeto, dados] = soltos.as_slice() else {
        eprintln!("uso: mcp_de_teste <projeto> <pasta de dados> [--http <endereço>] [--autonomo]");
        return ExitCode::from(2);
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("runtime assíncrono: {e}");
            return ExitCode::FAILURE;
        }
    };
    let r = runtime.block_on(servir(projeto, dados.clone(), http, autonomo));
    runtime.shutdown_background();
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mcp_de_teste: {e}");
            ExitCode::FAILURE
        }
    }
}
