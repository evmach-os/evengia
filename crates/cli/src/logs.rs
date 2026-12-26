//! Logs dos executáveis: texto no stderr (o stdout fica livre para o protocolo do MCP e para a
//! saída dos comandos) e cópia no `api::LogBuffer` global (lido pela ferramenta `logs_ler` e
//! pelo `GetLogs` do gRPC).

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Instala os logs. O nível do terminal vem de `EVENGIA_LOG` (ou `RUST_LOG`), senão `padrao`.
pub fn iniciar_logs(padrao: &str) {
    let filtro = EnvFilter::try_from_env("EVENGIA_LOG")
        .or_else(|_| EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| EnvFilter::new(padrao));
    let terminal = tracing_subscriber::fmt::layer()
        .with_writer(api::saida::Saida::nova(std::io::stderr(), None))
        .with_ansi(false)
        .with_target(false)
        .with_filter(filtro);
    let buffer = api::LogLayer::new(api::LogBuffer::global(), api::LogLevel::Trace).with_filter(
        EnvFilter::new("info,api=debug,world=debug,game=debug,mcp=info"),
    );
    let _ = tracing_subscriber::registry()
        .with(terminal)
        .with(buffer)
        .try_init();
}
