//! Buffer de logs da engine: guarda as N últimas linhas com nível (o `Engine.GetLogs` do gRPC e
//! o MCP leem daqui) e uma camada `tracing` ([`LogLayer`]) que copia para ele tudo o que a
//! engine registra.
//!
//! O buffer global ([`LogBuffer::global`]) é o padrão: a camada instalada por
//! [`init_tracing`] escreve nele e toda [`crate::Engine`] o usa, então as linhas registradas antes
//! de a engine abrir (montagem do mundo, avisos de material) também aparecem.

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

/// Alvo `tracing` das linhas que já entraram no buffer por [`LogBuffer::push`] (a camada as
/// ignora para não duplicar).
pub const ALVO_JA_REGISTRADO: &str = "evengia::externo";

/// Nível de log, do menos ao mais grave.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    /// Rastreamento fino.
    Trace,
    /// Depuração.
    Debug,
    /// Informação.
    Info,
    /// Aviso.
    Warn,
    /// Erro.
    Error,
}

impl LogLevel {
    /// Nome estável (`trace`, `debug`, `info`, `warn`, `error`).
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Trace => "trace",
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        }
    }

    /// Lê o nome (vazio = `info`; aceita também `warning`, `aviso`, `erro`).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "info" => Some(LogLevel::Info),
            "trace" => Some(LogLevel::Trace),
            "debug" => Some(LogLevel::Debug),
            "warn" | "warning" | "aviso" => Some(LogLevel::Warn),
            "error" | "erro" => Some(LogLevel::Error),
            _ => None,
        }
    }

    fn from_tracing(l: &Level) -> Self {
        match *l {
            Level::TRACE => LogLevel::Trace,
            Level::DEBUG => LogLevel::Debug,
            Level::INFO => LogLevel::Info,
            Level::WARN => LogLevel::Warn,
            _ => LogLevel::Error,
        }
    }
}

/// Uma linha do buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    /// Horário de parede, ms desde 1970 (UTC).
    pub horario_ms: i64,
    /// Nível.
    pub nivel: LogLevel,
    /// Origem (alvo `tracing` ou a fonte informada pelo cliente).
    pub origem: String,
    /// Mensagem.
    pub mensagem: String,
}

impl std::fmt::Display for LogLine {
    /// `HH:MM:SS.mmm NÍVEL origem: mensagem` (horário UTC).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ms_dia = self.horario_ms.rem_euclid(86_400_000);
        let (h, m, s, ms) = (
            ms_dia / 3_600_000,
            (ms_dia / 60_000) % 60,
            (ms_dia / 1000) % 60,
            ms_dia % 1000,
        );
        write!(
            f,
            "{h:02}:{m:02}:{s:02}.{ms:03} {:<5} {}: {}",
            self.nivel.as_str().to_uppercase(),
            self.origem,
            self.mensagem
        )
    }
}

#[derive(Debug)]
struct Interno {
    linhas: VecDeque<LogLine>,
    capacidade: usize,
}

/// Buffer circular das últimas linhas de log (compartilhado: clones apontam para o mesmo).
#[derive(Clone, Debug)]
pub struct LogBuffer {
    interno: Arc<Mutex<Interno>>,
}

impl LogBuffer {
    /// Buffer novo com `capacidade` linhas.
    pub fn new(capacidade: usize) -> Self {
        Self {
            interno: Arc::new(Mutex::new(Interno {
                linhas: VecDeque::with_capacity(capacidade.min(4096)),
                capacidade: capacidade.max(1),
            })),
        }
    }

    /// Buffer do processo (2000 linhas), usado por padrão pela camada e pela engine.
    pub fn global() -> LogBuffer {
        static GLOBAL: OnceLock<LogBuffer> = OnceLock::new();
        GLOBAL.get_or_init(|| LogBuffer::new(2000)).clone()
    }

    /// Acrescenta uma linha.
    pub fn push(&self, nivel: LogLevel, origem: &str, mensagem: &str) {
        let linha = LogLine {
            horario_ms: agora_ms(),
            nivel,
            origem: origem.to_string(),
            mensagem: mensagem.to_string(),
        };
        let mut g = self.interno.lock();
        if g.linhas.len() >= g.capacidade {
            g.linhas.pop_front();
        }
        g.linhas.push_back(linha);
    }

    /// As últimas `max` linhas (0 = 100) com nível pelo menos `minimo`, da mais antiga à mais
    /// nova.
    pub fn lines(&self, max: usize, minimo: LogLevel) -> Vec<LogLine> {
        let max = if max == 0 { 100 } else { max };
        let g = self.interno.lock();
        let mut v: Vec<LogLine> = g
            .linhas
            .iter()
            .rev()
            .filter(|l| l.nivel >= minimo)
            .take(max)
            .cloned()
            .collect();
        v.reverse();
        v
    }

    /// Quantidade de linhas guardadas.
    pub fn len(&self) -> usize {
        self.interno.lock().linhas.len()
    }

    /// Vazio.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Esvazia.
    pub fn clear(&self) {
        self.interno.lock().linhas.clear();
    }
}

fn agora_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Camada `tracing` que copia cada evento para um [`LogBuffer`].
#[derive(Clone, Debug)]
pub struct LogLayer {
    buffer: LogBuffer,
    minimo: LogLevel,
}

impl LogLayer {
    /// Camada sobre o buffer dado, guardando a partir de `minimo`.
    pub fn new(buffer: LogBuffer, minimo: LogLevel) -> Self {
        Self { buffer, minimo }
    }
}

#[derive(Default)]
struct Coletor {
    mensagem: String,
    campos: String,
}

impl Visit for Coletor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.mensagem.push_str(value);
        } else {
            let _ = write!(self.campos, " {}={value}", field.name());
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.mensagem, "{value:?}");
        } else {
            let _ = write!(self.campos, " {}={value:?}", field.name());
        }
    }
}

impl<S: Subscriber> Layer<S> for LogLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        if meta.target() == ALVO_JA_REGISTRADO {
            return;
        }
        let nivel = LogLevel::from_tracing(meta.level());
        if nivel < self.minimo {
            return;
        }
        let mut c = Coletor::default();
        event.record(&mut c);
        let texto = if c.campos.is_empty() {
            c.mensagem
        } else {
            format!("{}{}", c.mensagem, c.campos)
        };
        self.buffer.push(nivel, meta.target(), &texto);
    }
}

/// Instala o assinante `tracing` padrão do processo: saída formatada no terminal (filtro por
/// `RUST_LOG`, padrão `info`) e a cópia para o [`LogBuffer::global`] (`info` de tudo e `debug`
/// dos crates da engine). Não faz nada se já houver um assinante global. Para binários e
/// exemplos; bibliotecas não chamam.
pub fn init_tracing() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let filtro = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let terminal = tracing_subscriber::fmt::layer()
        .with_writer(crate::saida::Saida::nova(std::io::stdout(), None))
        .with_target(true)
        .with_filter(filtro);
    let buffer = LogLayer::new(LogBuffer::global(), LogLevel::Trace).with_filter(
        tracing_subscriber::EnvFilter::new("info,api=debug,world=debug,game=debug"),
    );
    let _ = tracing_subscriber::registry()
        .with(terminal)
        .with(buffer)
        .try_init();
}
