//! `evengia servidor`: engine + API gRPC local (127.0.0.1:47960) e, com `--mcp`, também o servidor
//! MCP HTTP (127.0.0.1:47961) com as ferramentas da engine, anunciado em
//! `<projeto>/.evengia/editor.json` (o `evengia-mcp` em stdio faz a ponte com ele, como faria com
//! o editor); com `--modbridge [endereço]`, o adaptador do ModBridge (127.0.0.1:47910). Os corpos
//! com controlador `ia:<arquivo.onnx>` andam pelas políticas. Roda até Ctrl+C.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context as _;
use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig};
use clap::{Args, ValueEnum};
use mcp::{EngineToolsProvider, McpConfig, McpServer};

use super::pasta_do_projeto;
use crate::captura::CapturaRender;
use crate::servidor_mcp::motor_do_projeto;

/// Modo da engine do servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Modo {
    /// Sem janela nem scripts, começa pausada.
    Headless,
    /// Como o editor: pausada, voltar no tempo, recarga a quente, host de scripts.
    Editor,
    /// Como o jogo: tocando, host de scripts.
    Runtime,
}

/// `evengia servidor`.
#[derive(Debug, Clone, Args)]
pub struct ArgsServidor {
    /// Pasta do projeto (padrão: a atual ou acima).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Cena (padrão: a cena inicial).
    #[arg(long)]
    pub cena: Option<String>,
    /// Endereço da API gRPC (só loopback).
    #[arg(long, default_value = "127.0.0.1:47960")]
    pub endereco: SocketAddr,
    /// Modo da engine.
    #[arg(long, value_enum, default_value_t = Modo::Headless)]
    pub modo: Modo,
    /// Também serve o MCP HTTP com as ferramentas da engine e publica `editor.json`.
    #[arg(long)]
    pub mcp: bool,
    /// Endereço do MCP HTTP (só 127.0.0.1).
    #[arg(long, default_value = mcp::http::ENDERECO_PADRAO)]
    pub mcp_endereco: SocketAddr,
    /// Sem render (prints indisponíveis).
    #[arg(long)]
    pub sem_render: bool,
    /// Também sobe o adaptador do ModBridge (Control API) neste endereço (só loopback; sem
    /// endereço: `EVENGIA_MODBRIDGE` ou 127.0.0.1:47910). Também liga com `EVENGIA_MODBRIDGE`
    /// definida ou com `configuracoes: {"modbridge": true}` no projeto.
    #[arg(long, value_name = "ENDEREÇO", num_args = 0..=1, default_missing_value = "")]
    pub modbridge: Option<String>,
}

/// Sobe tudo e espera Ctrl+C.
pub fn executar(a: ArgsServidor) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.projeto.clone())?;
    let modo = match a.modo {
        Modo::Headless => EngineMode::Headless,
        Modo::Editor => EngineMode::Editor,
        Modo::Runtime => EngineMode::Runtime,
    };
    let mut cfg = EngineConfig::new(&raiz, modo);
    if modo == EngineMode::Headless {
        cfg.scripts = ScriptHostMode::Off;
        cfg.voltar_no_tempo = Some((120, 30));
    }
    if let Some(c) = &a.cena {
        cfg = cfg.with_scene(c);
    }
    if !a.sem_render {
        cfg = cfg.with_capture(Box::new(CapturaRender::new()));
    }
    // políticas ONNX dos corpos com controlador `ia:<arquivo.onnx>`
    cfg = cfg.with_extension_factory(agents::politicas::fabrica());
    let handle = EngineHandle::open(cfg).map_err(|e| anyhow::anyhow!("a engine não abriu: {e}"))?;
    let grpc = GrpcServer::start(
        handle.clone(),
        ServerConfig {
            endereco: a.endereco,
            iniciar_scripts: modo != EngineMode::Headless,
            publicar: true,
        },
    )
    .map_err(|e| anyhow::anyhow!("gRPC: {e}"))?;
    let info = handle.with(|e| e.info());
    println!(
        "Engine \"{}\" cena {} ({}) · API gRPC em {}",
        info.projeto,
        info.cena,
        info.modo.as_str(),
        grpc.uri()
    );
    if let Some(r) = handle.with(|e| agents::politicas::resumo(e.world())) {
        println!("Políticas ONNX: {r}");
    }
    let configuracoes = handle.with(|e| e.project().manifesto.configuracoes.clone());
    let modbridge = api::modbridge::start_requested(
        &handle,
        a.modbridge.as_deref(),
        Some(&configuracoes),
        Some(grpc.uri()),
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    if let Some(m) = &modbridge {
        println!(
            "ModBridge (Control API) em {} (host C#: MODBRIDGE_CONTROL={})",
            m.uri(),
            m.uri()
        );
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("runtime assíncrono")?;
    let r = runtime.block_on(async {
        let mcp_http = if a.mcp {
            let servidor = McpServer::new(McpConfig::new(&raiz).modo("servidor"))?;
            // `fase_rodar_headless` abre o seu mundo com as mesmas políticas ONNX
            let motor = motor_do_projeto(&raiz);
            let (livro, m) = (servidor.consentimento().clone(), motor.clone());
            tokio::spawn(async move {
                if let Err(e) = livro.conciliar_pendentes(&m).await {
                    tracing::warn!("conciliar gastos: {e}");
                }
            });
            servidor.adicionar_provedor(Arc::new(
                EngineToolsProvider::new(handle.clone(), servidor.sandbox().clone())
                    .com_extensoes(agents::politicas::fabrica())
                    .com_motor(motor),
            ))?;
            let http = mcp::http::HttpServer::iniciar(servidor.clone(), a.mcp_endereco).await?;
            let anuncio =
                mcp::editor::AnuncioEditor::publicar(servidor.sandbox().raiz(), http.endereco())?;
            println!(
                "MCP HTTP em {} (anunciado em .evengia/editor.json)",
                http.url()
            );
            Some((http, anuncio))
        } else {
            None
        };
        println!("Ctrl+C encerra.");
        tokio::signal::ctrl_c().await?;
        if let Some((http, anuncio)) = mcp_http {
            drop(anuncio);
            http.encerrar().await?;
        }
        Ok::<_, anyhow::Error>(())
    });
    runtime.shutdown_background();
    drop(modbridge);
    drop(grpc);
    handle.shutdown();
    r?;
    println!("Servidor encerrado.");
    Ok(ExitCode::SUCCESS)
}
