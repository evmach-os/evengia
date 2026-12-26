//! `evengia-mcp`: servidor MCP da Evengia para o Claude Code.
//!
//! Registrado no `.mcp.json` do projeto (transporte stdio). Se o editor estiver aberto
//! (`<projeto>/.evengia/editor.json`), faz a ponte stdio ↔ HTTP com ele; senão abre a engine em
//! modo headless no próprio processo, com prints por render headless. Com `--http`, sobe o
//! servidor HTTP local (só 127.0.0.1). O protocolo vai só no stdout; os logs vão no stderr (nível
//! em `EVENGIA_LOG`).

use std::process::ExitCode;

use clap::Parser;
use cli::servidor_mcp::{ArgsMcp, executar};

/// Servidor MCP da Evengia (stdio; ponte para o editor aberto ou engine headless).
#[derive(Debug, Parser)]
#[command(name = "evengia-mcp", version = world::ENGINE_VERSION)]
struct Argumentos {
    #[command(flatten)]
    mcp: ArgsMcp,
}

fn main() -> ExitCode {
    let _log = api::saida::EsvaziarNoFim;
    cli::logs::iniciar_logs("info");
    tracing::info!("dados do usuário em {}", pastas::pastas());
    executar(Argumentos::parse().mcp)
}
