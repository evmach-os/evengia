//! Onde o motor-llm está e como abrir o canal: named pipe ou TCP, sempre nesta máquina.
//!
//! O motor roda aqui, mas pode usar provedores online: o endereço local não diz onde o modelo
//! executa. Quem diz é a [`crate::Origem`] de cada resposta.

use crate::erro::ErroMotor;
use std::fmt;
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;
#[cfg(windows)]
use tonic::transport::Uri;
use tonic::transport::{Channel, Endpoint};

/// Nome do pipe padrão do motor.
pub const PIPE_PADRAO: &str = "motor-llm";
/// Porta TCP padrão do motor.
pub const PORTA_PADRAO: u16 = 47950;
/// Variável de ambiente que troca o endereço.
pub const VARIAVEL_ENDERECO: &str = "MOTORLLM_ENDERECO";

/// Onde o motor está.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Endereco {
    /// Named pipe local (`\\.\pipe\<nome>`).
    Pipe(String),
    /// TCP local.
    Tcp {
        /// Host (só da própria máquina).
        host: String,
        /// Porta.
        porta: u16,
    },
}

impl fmt::Display for Endereco {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Endereco::Pipe(n) => write!(f, "pipe://{n}"),
            Endereco::Tcp { host, porta } => write!(f, "tcp://{host}:{porta}"),
        }
    }
}

fn host_local(host: &str) -> bool {
    let h = host.trim_matches(|c| c == '[' || c == ']');
    h.eq_ignore_ascii_case("localhost")
        || h.parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

impl Endereco {
    /// O pipe padrão (`\\.\pipe\motor-llm`).
    pub fn pipe_padrao() -> Self {
        Endereco::Pipe(PIPE_PADRAO.into())
    }

    /// O TCP padrão (`127.0.0.1:47950`).
    pub fn tcp_padrao() -> Self {
        Endereco::Tcp {
            host: "127.0.0.1".into(),
            porta: PORTA_PADRAO,
        }
    }

    /// Lê `pipe://nome` ou `tcp://host:porta`. Hosts fora da máquina são recusados.
    pub fn ler(texto: &str) -> Result<Self, ErroMotor> {
        let s = texto.trim();
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("pipe://") {
            let nome = s["pipe://".len()..].trim_matches(|c| c == '/' || c == '\\' || c == ' ');
            if nome.is_empty() {
                return Err(ErroMotor::EnderecoInvalido(format!(
                    "\"{s}\" sem nome de pipe"
                )));
            }
            Ok(Endereco::Pipe(nome.to_string()))
        } else if lower.starts_with("tcp://") {
            let resto = s["tcp://".len()..].trim_end_matches('/');
            let (host, porta) = resto
                .rsplit_once(':')
                .ok_or_else(|| ErroMotor::EnderecoInvalido(format!("\"{s}\" sem porta")))?;
            let porta: u16 =
                porta.parse().ok().filter(|&p| p > 0).ok_or_else(|| {
                    ErroMotor::EnderecoInvalido(format!("porta inválida em \"{s}\""))
                })?;
            if !host_local(host) {
                return Err(ErroMotor::EnderecoInvalido(format!(
                    "\"{host}\" não é desta máquina (o motor-llm só é usado localmente)"
                )));
            }
            Ok(Endereco::Tcp {
                host: host.trim_matches(|c| c == '[' || c == ']').to_string(),
                porta,
            })
        } else {
            Err(ErroMotor::EnderecoInvalido(format!(
                "\"{s}\" (use pipe://nome ou tcp://host:porta)"
            )))
        }
    }

    /// O endereço de `MOTORLLM_ENDERECO`, se a variável existir.
    pub fn do_ambiente() -> Option<Result<Self, ErroMotor>> {
        std::env::var(VARIAVEL_ENDERECO)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(|v| Self::ler(&v))
    }
}

/// Opções de conexão.
#[derive(Clone, Debug, PartialEq)]
pub struct OpcoesConexao {
    /// Prazo para conectar e confirmar a saúde do motor.
    pub prazo_conexao: Duration,
    /// Prazo do TCP de recuo (quando nenhum endereço foi dado).
    pub prazo_tcp_recuo: Duration,
    /// Por quanto tempo o resultado de [`crate::llm::MotorLlm::disponivel`] é reaproveitado.
    pub cache_disponibilidade: Duration,
}

impl Default for OpcoesConexao {
    fn default() -> Self {
        Self {
            prazo_conexao: Duration::from_secs(2),
            prazo_tcp_recuo: Duration::from_millis(500),
            cache_disponibilidade: Duration::from_secs(5),
        }
    }
}

/// O pipe existe? Lista `\\.\pipe\` sem conectar (conectar e soltar incomodaria o servidor).
#[cfg(windows)]
pub(crate) fn pipe_existe(nome: &str) -> bool {
    match std::fs::read_dir(r"\\.\pipe\") {
        Ok(it) => it
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(nome)),
        Err(_) => true,
    }
}

#[cfg(not(windows))]
pub(crate) fn pipe_existe(_nome: &str) -> bool {
    false
}

#[cfg(windows)]
pub(crate) async fn canal_pipe(nome: &str, prazo: Duration) -> Result<Channel, ErroMotor> {
    use hyper_util::rt::TokioIo;
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERRO_PIPE_OCUPADO: i32 = 231;
    let caminho = format!(r"\\.\pipe\{nome}");
    let conector = tower::service_fn(move |_: Uri| {
        let caminho = caminho.clone();
        async move {
            let inicio = Instant::now();
            loop {
                match ClientOptions::new().open(&caminho) {
                    Ok(c) => return Ok::<_, std::io::Error>(TokioIo::new(c)),
                    Err(e) if e.raw_os_error() == Some(ERRO_PIPE_OCUPADO) => {
                        if inicio.elapsed() >= prazo {
                            return Err(e);
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    });
    Endpoint::from_static("http://motor-llm.pipe")
        .connect_timeout(prazo)
        .connect_with_connector(conector)
        .await
        .map_err(|e| ErroMotor::MotorIndisponivel(format!("pipe://{nome}: {e}")))
}

#[cfg(not(windows))]
pub(crate) async fn canal_pipe(nome: &str, _prazo: Duration) -> Result<Channel, ErroMotor> {
    Err(ErroMotor::MotorIndisponivel(format!(
        "pipe://{nome}: named pipes só existem no Windows"
    )))
}

pub(crate) async fn canal_tcp(
    host: &str,
    porta: u16,
    prazo: Duration,
) -> Result<Channel, ErroMotor> {
    let alvo = if host.contains(':') {
        format!("http://[{host}]:{porta}")
    } else {
        format!("http://{host}:{porta}")
    };
    let ep = Endpoint::from_shared(alvo)
        .map_err(|e| ErroMotor::EnderecoInvalido(e.to_string()))?
        .connect_timeout(prazo)
        .tcp_nodelay(true);
    match tokio::time::timeout(prazo, ep.connect()).await {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => Err(ErroMotor::MotorIndisponivel(format!(
            "tcp://{host}:{porta}: {e}"
        ))),
        Err(_) => Err(ErroMotor::MotorIndisponivel(format!(
            "tcp://{host}:{porta}: sem resposta em {prazo:?}"
        ))),
    }
}
