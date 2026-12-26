//! Exemplo: servidor MCP com um provedor próprio, como a engine fará na próxima etapa.
//!
//! - `demo_print` (grupo Visão): gera um PNG e devolve como imagem;
//! - `demo_simular` (grupo Execução): "avança passos" informando progresso
//!   (`notifications/progress`) e log (`notifications/message`);
//! - um `HistorySink` próprio que imprime cada ação do Claude no stderr.
//!
//! Uso:
//! ```text
//! cargo run -p mcp --example servidor_exemplo -- <pasta-do-projeto>             # stdio
//! cargo run -p mcp --example servidor_exemplo -- <pasta-do-projeto> --http 127.0.0.1:0
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use mcp::http::HttpServer;
use mcp::{
    HistoryEntry, HistorySink, LogLevel, McpConfig, McpServer, ToolDef, ToolError, ToolGroup,
    ToolOutput, ToolProvider,
};
use serde_json::{Value, json};

/// Provedor de demonstração.
struct ProvedorDemo;

impl ToolProvider for ProvedorDemo {
    fn nome(&self) -> &str {
        "demo"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "demo_print",
                ToolGroup::Visao,
                "Print de demonstração",
                "Gera uma imagem PNG (gradiente com um círculo) do tamanho pedido e devolve como imagem.",
                json!({
                    "type": "object",
                    "properties": {
                        "largura": { "type": "integer", "minimum": 8, "maximum": 4096 },
                        "altura": { "type": "integer", "minimum": 8, "maximum": 4096 }
                    },
                    "additionalProperties": false
                }),
                |args: Value, _ctx| async move {
                    let largura = args.get("largura").and_then(Value::as_u64).unwrap_or(640) as u32;
                    let altura = args.get("altura").and_then(Value::as_u64).unwrap_or(360) as u32;
                    let png = gerar_png(largura, altura)
                        .map_err(|e| ToolError::new(format!("falha ao gerar o PNG: {e}")))?;
                    Ok(ToolOutput::png(
                        &png,
                        Some(format!("Print {largura}x{altura} ({} bytes).", png.len())),
                    ))
                },
            )
            .somente_leitura(),
            ToolDef::new(
                "demo_simular",
                ToolGroup::Execucao,
                "Simulação de demonstração",
                "Avança N passos de uma simulação fictícia, informando o progresso.",
                json!({
                    "type": "object",
                    "properties": {
                        "passos": { "type": "integer", "minimum": 1, "maximum": 1000 }
                    },
                    "required": ["passos"],
                    "additionalProperties": false
                }),
                |args: Value, ctx| async move {
                    let passos = args.get("passos").and_then(Value::as_u64).unwrap_or(1);
                    ctx.log(LogLevel::Info, format!("simulando {passos} passos"));
                    let mut energia = 100.0f64;
                    for passo in 1..=passos {
                        energia *= 0.99;
                        ctx.progresso(passo as f64, Some(passos as f64), None);
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    Ok(ToolOutput::texto_e_json(
                        format!("{passos} passos simulados; energia final {energia:.3} J."),
                        json!({ "passos": passos, "energia": energia }),
                    ))
                },
            )
            .aditiva(),
        ]
    }
}

/// Histórico no stderr (o editor faria o mesmo na interface).
struct HistoricoNoStderr;

impl HistorySink for HistoricoNoStderr {
    fn registrar(&self, entrada: &HistoryEntry) {
        eprintln!("[histórico] {}", entrada.linha_legivel());
    }
}

/// Gera um PNG RGB: gradiente com um círculo no meio.
fn gerar_png(largura: u32, altura: u32) -> Result<Vec<u8>, png::EncodingError> {
    let mut dados = Vec::with_capacity((largura * altura * 3) as usize);
    let (cx, cy) = (largura as f32 / 2.0, altura as f32 / 2.0);
    let raio = largura.min(altura) as f32 / 4.0;
    for y in 0..altura {
        for x in 0..largura {
            let dentro = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() < raio;
            if dentro {
                dados.extend_from_slice(&[230, 120, 40]);
            } else {
                dados.extend_from_slice(&[
                    (x * 255 / largura.max(1)) as u8,
                    (y * 255 / altura.max(1)) as u8,
                    160,
                ]);
            }
        }
    }
    let mut saida = Vec::new();
    let mut codificador = png::Encoder::new(&mut saida, largura, altura);
    codificador.set_color(png::ColorType::Rgb);
    codificador.set_depth(png::BitDepth::Eight);
    let mut escritor = codificador.write_header()?;
    escritor.write_image_data(&dados)?;
    escritor.finish()?;
    Ok(saida)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .init();
    let mut args = std::env::args().skip(1);
    let projeto = PathBuf::from(
        args.next()
            .context("uso: servidor_exemplo <pasta-do-projeto> [--http 127.0.0.1:0]")?,
    );
    let http = match (args.next().as_deref(), args.next()) {
        (Some("--http"), Some(endereco)) => Some(endereco.parse().context("endereço inválido")?),
        (Some("--http"), None) => Some(mcp::http::ENDERECO_PADRAO.parse()?),
        _ => None,
    };

    let servidor = McpServer::new(McpConfig::new(&projeto).modo("exemplo"))?
        .with_provider(ProvedorDemo)
        .with_history_sink(Arc::new(HistoricoNoStderr));

    match http {
        Some(endereco) => {
            let http = HttpServer::iniciar(servidor, endereco).await?;
            eprintln!("escutando em {} (Ctrl+C encerra)", http.url());
            tokio::signal::ctrl_c().await?;
            http.encerrar().await?;
        }
        None => servidor.serve_stdio().await?,
    }
    Ok(())
}
