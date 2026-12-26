//! Transporte Streamable HTTP (revisões 2025-03-26 em diante), só em 127.0.0.1.
//!
//! - `POST /mcp`: uma mensagem (ou lote, até 2025-03-26). Requisições recebem JSON ou SSE;
//!   notificações e respostas recebem `202 Accepted`.
//! - `GET /mcp`: fluxo SSE das notificações do servidor (um por sessão).
//! - `DELETE /mcp`: encerra a sessão.
//! - A sessão nasce no `initialize` (cabeçalho `Mcp-Session-Id` na resposta) e precisa vir em
//!   toda requisição seguinte; `MCP-Protocol-Version` é conferido.
//! - `Origin` ausente ou de localhost; qualquer outra origem (e `Host` não local) recebe 403,
//!   contra DNS rebinding.

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_stream::Stream;

use crate::error::McpError;
use crate::jsonrpc::{self, RpcError, codigos};
use crate::protocol::{VERSOES_SUPORTADAS, versao_suportada};
use crate::server::{McpServer, Session};

/// Endereço padrão do MCP HTTP (docs/CONTRACTS.md §12).
pub const ENDERECO_PADRAO: &str = "127.0.0.1:47961";
/// Caminho do endpoint MCP.
pub const CAMINHO_MCP: &str = "/mcp";
/// Cabeçalho da sessão (minúsculo, como o HTTP/1.1 normaliza).
pub const CABECALHO_SESSAO: &str = "mcp-session-id";
/// Cabeçalho da revisão do protocolo.
pub const CABECALHO_VERSAO: &str = "mcp-protocol-version";
/// Maior corpo aceito num POST.
const LIMITE_CORPO: usize = 64 * 1024 * 1024;
/// Sessões HTTP sem uso por este tempo (e sem fluxo aberto) são encerradas.
const SESSAO_OCIOSA: Duration = Duration::from_secs(30 * 60);

/// Recusa qualquer endereço que não seja 127.0.0.1 (nada fica exposto na rede).
pub fn validar_endereco(endereco: SocketAddr) -> Result<(), McpError> {
    match endereco {
        SocketAddr::V4(v4) if *v4.ip() == Ipv4Addr::LOCALHOST => Ok(()),
        _ => Err(McpError::EnderecoNaoLocal(endereco)),
    }
}

/// Rotas do MCP (`/mcp`), para quem quiser montar no próprio servidor axum (o editor).
pub fn router(servidor: McpServer) -> Router {
    Router::new()
        .route(CAMINHO_MCP, post(post_mcp).get(get_mcp).delete(delete_mcp))
        .layer(DefaultBodyLimit::max(LIMITE_CORPO))
        .with_state(servidor)
}

/// Servidor HTTP em execução.
pub struct HttpServer {
    endereco: SocketAddr,
    servidor: McpServer,
    parar: Option<oneshot::Sender<()>>,
    tarefa: JoinHandle<std::io::Result<()>>,
    varredura: JoinHandle<()>,
}

impl std::fmt::Debug for HttpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpServer")
            .field("endereco", &self.endereco)
            .finish_non_exhaustive()
    }
}

impl HttpServer {
    /// Sobe o servidor em `endereco` (só 127.0.0.1; porta 0 escolhe uma livre).
    pub async fn iniciar(servidor: McpServer, endereco: SocketAddr) -> Result<Self, McpError> {
        validar_endereco(endereco)?;
        let ouvinte = TcpListener::bind(endereco)
            .await
            .map_err(|e| McpError::Http(format!("não foi possível escutar em {endereco}: {e}")))?;
        let local = ouvinte.local_addr()?;
        let app = router(servidor.clone());
        let (parar, sinal) = oneshot::channel::<()>();
        let tarefa = tokio::spawn(async move {
            axum::serve(ouvinte, app)
                .with_graceful_shutdown(async move {
                    let _ = sinal.await;
                })
                .await
        });
        let s = servidor.clone();
        let varredura = tokio::spawn(async move {
            let mut intervalo = tokio::time::interval(Duration::from_secs(60));
            loop {
                intervalo.tick().await;
                s.varrer_sessoes(SESSAO_OCIOSA);
            }
        });
        tracing::info!("servidor MCP HTTP em http://{local}{CAMINHO_MCP}");
        Ok(Self {
            endereco: local,
            servidor,
            parar: Some(parar),
            tarefa,
            varredura,
        })
    }

    /// Endereço real de escuta.
    pub fn endereco(&self) -> SocketAddr {
        self.endereco
    }

    /// URL do endpoint (`http://127.0.0.1:47961/mcp`).
    pub fn url(&self) -> String {
        format!("http://{}{CAMINHO_MCP}", self.endereco)
    }

    /// Encerra: fecha as sessões HTTP (e seus fluxos SSE) e espera o servidor parar.
    pub async fn encerrar(mut self) -> Result<(), McpError> {
        self.varredura.abort();
        self.servidor.encerrar_sessoes_do_transporte("http");
        if let Some(parar) = self.parar.take() {
            let _ = parar.send(());
        }
        match tokio::time::timeout(Duration::from_secs(5), &mut self.tarefa).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(e))) => Err(McpError::Io(e)),
            Ok(Err(e)) => Err(McpError::Http(format!(
                "a tarefa do servidor HTTP falhou: {e}"
            ))),
            Err(_) => {
                self.tarefa.abort();
                Ok(())
            }
        }
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.varredura.abort();
        if let Some(parar) = self.parar.take() {
            let _ = parar.send(());
        }
    }
}

fn erro_http(status: StatusCode, codigo: i64, mensagem: impl Into<String>) -> Response {
    let corpo = jsonrpc::resposta_erro(Value::Null, &RpcError::new(codigo, mensagem));
    (status, axum::Json(corpo)).into_response()
}

fn com_sessao(mut resposta: Response, sessao: Option<&str>) -> Response {
    if let Some(id) = sessao
        && let Ok(v) = HeaderValue::from_str(id)
    {
        resposta
            .headers_mut()
            .insert(HeaderName::from_static(CABECALHO_SESSAO), v);
    }
    resposta
}

fn resposta_json(mensagem: Value, sessao: Option<&str>) -> Response {
    com_sessao(
        (StatusCode::OK, axum::Json(mensagem)).into_response(),
        sessao,
    )
}

fn resposta_sse<S>(fluxo: S, sessao: Option<&str>) -> Response
where
    S: Stream<Item = Value> + Send + 'static,
{
    let eventos = tokio_stream::StreamExt::map(fluxo, |msg| {
        Ok::<_, Infallible>(Event::default().event("message").data(msg.to_string()))
    });
    com_sessao(
        Sse::new(eventos)
            .keep_alive(KeepAlive::default())
            .into_response(),
        sessao,
    )
}

/// `Host` local: `localhost`, `127.0.0.1` ou `[::1]`, com ou sem porta.
fn host_local(host_porta: &str) -> bool {
    let host = if let Some(resto) = host_porta.strip_prefix('[') {
        resto.split(']').next().unwrap_or("")
    } else {
        match host_porta.rsplit_once(':') {
            Some((h, porta)) if porta.chars().all(|c| c.is_ascii_digit()) => h,
            _ => host_porta,
        }
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

/// `Origin` local: `http(s)://localhost|127.0.0.1|[::1][:porta]`.
fn origem_local(origem: &str) -> bool {
    let Some((esquema, resto)) = origem.split_once("://") else {
        return false;
    };
    if !matches!(esquema.to_ascii_lowercase().as_str(), "http" | "https") {
        return false;
    }
    let autoridade = resto.split('/').next().unwrap_or("");
    !autoridade.contains('@') && host_local(autoridade)
}

/// Proteção contra DNS rebinding: `Origin` (se houver) e `Host` precisam ser locais.
fn validar_origem(cabecalhos: &HeaderMap) -> Result<(), Response> {
    // o navegador marca o pedido feito por outro site, mesmo quando não manda `Origin`
    if let Some(site) = cabecalhos.get("sec-fetch-site") {
        let texto = site.to_str().unwrap_or("");
        if !matches!(texto, "same-origin" | "none") {
            tracing::warn!("requisição MCP recusada: veio de outro site ({texto})");
            return Err(erro_http(
                StatusCode::FORBIDDEN,
                codigos::INVALID_REQUEST,
                "pedido de página web recusado: o servidor MCP só atende programas locais",
            ));
        }
    }
    if let Some(origem) = cabecalhos.get(header::ORIGIN) {
        let texto = origem.to_str().unwrap_or("");
        if !origem_local(texto) {
            tracing::warn!("requisição MCP recusada: Origin `{texto}` não é local");
            return Err(erro_http(
                StatusCode::FORBIDDEN,
                codigos::INVALID_REQUEST,
                format!(
                    "origem `{texto}` recusada: o servidor MCP só aceita requisições locais (proteção contra DNS rebinding)"
                ),
            ));
        }
    }
    if let Some(host) = cabecalhos.get(header::HOST) {
        let texto = host.to_str().unwrap_or("");
        if !host_local(texto) {
            tracing::warn!("requisição MCP recusada: Host `{texto}` não é local");
            return Err(erro_http(
                StatusCode::FORBIDDEN,
                codigos::INVALID_REQUEST,
                format!("Host `{texto}` recusado: use 127.0.0.1 ou localhost"),
            ));
        }
    }
    Ok(())
}

struct Aceita {
    json: bool,
    sse: bool,
    sse_explicito: bool,
}

fn aceita(cabecalhos: &HeaderMap) -> Aceita {
    let Some(valor) = cabecalhos.get(header::ACCEPT).and_then(|v| v.to_str().ok()) else {
        return Aceita {
            json: true,
            sse: true,
            sse_explicito: false,
        };
    };
    let mut a = Aceita {
        json: false,
        sse: false,
        sse_explicito: false,
    };
    for parte in valor.split(',') {
        let tipo = parte
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match tipo.as_str() {
            "application/json" | "application/*" => a.json = true,
            "text/event-stream" => {
                a.sse = true;
                a.sse_explicito = true;
            }
            "text/*" => a.sse = true,
            "*/*" => {
                a.json = true;
                a.sse = true;
            }
            _ => {}
        }
    }
    a
}

fn corpo_json(cabecalhos: &HeaderMap) -> bool {
    cabecalhos
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .eq_ignore_ascii_case("application/json")
        })
        .unwrap_or(false)
}

fn sessao_do_cabecalho(
    servidor: &McpServer,
    cabecalhos: &HeaderMap,
) -> Result<Arc<Session>, Response> {
    let Some(id) = cabecalhos.get(CABECALHO_SESSAO) else {
        return Err(erro_http(
            StatusCode::BAD_REQUEST,
            codigos::INVALID_REQUEST,
            "falta o cabeçalho Mcp-Session-Id (envie `initialize` primeiro)",
        ));
    };
    let id = id.to_str().unwrap_or("");
    servidor
        .sessao(id)
        .filter(|s| s.transporte() == "http")
        .ok_or_else(|| {
            erro_http(
                StatusCode::NOT_FOUND,
                codigos::SESSAO_NAO_ENCONTRADA,
                "sessão MCP desconhecida ou encerrada; envie `initialize` de novo",
            )
        })
}

fn validar_versao(sessao: &Session, cabecalhos: &HeaderMap) -> Result<(), Response> {
    let Some(valor) = cabecalhos.get(CABECALHO_VERSAO) else {
        return Ok(());
    };
    let versao = valor.to_str().unwrap_or("");
    if !versao_suportada(versao) {
        return Err(erro_http(
            StatusCode::BAD_REQUEST,
            codigos::INVALID_REQUEST,
            format!(
                "MCP-Protocol-Version `{versao}` não suportada (suportadas: {})",
                VERSOES_SUPORTADAS.join(", ")
            ),
        ));
    }
    if let Some(negociada) = sessao.versao()
        && negociada != versao
    {
        return Err(erro_http(
            StatusCode::BAD_REQUEST,
            codigos::INVALID_REQUEST,
            format!(
                "MCP-Protocol-Version `{versao}` difere da revisão negociada nesta sessão (`{negociada}`)"
            ),
        ));
    }
    Ok(())
}

/// `true` se alguma requisição do corpo pede progresso (`_meta.progressToken`).
fn pede_progresso(mensagem: &Value) -> bool {
    match mensagem {
        Value::Array(itens) => itens.iter().any(pede_progresso),
        outro => outro
            .get("params")
            .and_then(|p| p.get("_meta"))
            .and_then(|m| m.get("progressToken"))
            .is_some(),
    }
}

async fn post_mcp(
    State(servidor): State<McpServer>,
    axum::extract::RawQuery(consulta): axum::extract::RawQuery,
    cabecalhos: HeaderMap,
    corpo: Bytes,
) -> Response {
    if let Err(r) = validar_origem(&cabecalhos) {
        return r;
    }
    if !corpo_json(&cabecalhos) {
        return erro_http(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            codigos::INVALID_REQUEST,
            "use `Content-Type: application/json`",
        );
    }
    let aceita = aceita(&cabecalhos);
    if !aceita.json && !aceita.sse {
        return erro_http(
            StatusCode::NOT_ACCEPTABLE,
            codigos::INVALID_REQUEST,
            "o cliente precisa aceitar application/json ou text/event-stream",
        );
    }
    let mensagem: Value = match serde_json::from_slice(&corpo) {
        Ok(v) => v,
        Err(e) => {
            return erro_http(
                StatusCode::BAD_REQUEST,
                codigos::PARSE_ERROR,
                format!("JSON inválido: {e}"),
            );
        }
    };

    if jsonrpc::eh_initialize(&mensagem) {
        let mut mensagem = mensagem;
        // `/mcp?perfil=cena,jogo`
        if let Some(p) = consulta
            .as_deref()
            .into_iter()
            .flat_map(|c| c.split('&'))
            .find_map(|c| c.strip_prefix("perfil="))
        {
            match p
                .replace("%2C", ",")
                .replace("%2c", ",")
                .parse::<crate::Perfis>()
            {
                Ok(p) => p.no_initialize(&mut mensagem),
                Err(e) => {
                    return erro_http(StatusCode::BAD_REQUEST, codigos::INVALID_REQUEST, e);
                }
            }
        }
        let sessao = servidor.criar_sessao("http", None);
        let resposta = servidor.processar(&sessao, mensagem, None).await;
        let id_sessao = if sessao.inicializada() {
            Some(sessao.id().to_string())
        } else {
            servidor.encerrar_sessao(sessao.id());
            None
        };
        let Some(resposta) = resposta else {
            return StatusCode::ACCEPTED.into_response();
        };
        return if aceita.json {
            resposta_json(resposta, id_sessao.as_deref())
        } else {
            resposta_sse(tokio_stream::iter([resposta]), id_sessao.as_deref())
        };
    }
    if let Value::Array(itens) = &mensagem
        && itens.iter().any(jsonrpc::eh_initialize)
    {
        return erro_http(
            StatusCode::BAD_REQUEST,
            codigos::INVALID_REQUEST,
            "`initialize` não pode fazer parte de um lote",
        );
    }

    let sessao = match sessao_do_cabecalho(&servidor, &cabecalhos) {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = validar_versao(&sessao, &cabecalhos) {
        return r;
    }

    if !jsonrpc::contem_requisicao(&mensagem) {
        return match servidor.processar(&sessao, mensagem, None).await {
            Some(resposta) => resposta_json(resposta, None),
            None => StatusCode::ACCEPTED.into_response(),
        };
    }
    let usar_sse = aceita.sse
        && (!aceita.json
            || servidor.config().preferir_sse
            || (aceita.sse_explicito && pede_progresso(&mensagem)));
    if usar_sse {
        let (tx, rx) = mpsc::unbounded_channel();
        let s = servidor.clone();
        let sess = sessao.clone();
        tokio::spawn(async move {
            if let Some(resposta) = s.processar(&sess, mensagem, Some(tx.clone())).await {
                let _ = tx.send(resposta);
            }
        });
        return resposta_sse(
            FluxoPost {
                rx,
                terminado: false,
            },
            None,
        );
    }
    match servidor.processar(&sessao, mensagem, None).await {
        Some(resposta) => resposta_json(resposta, None),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

async fn get_mcp(State(servidor): State<McpServer>, cabecalhos: HeaderMap) -> Response {
    if let Err(r) = validar_origem(&cabecalhos) {
        return r;
    }
    if !aceita(&cabecalhos).sse {
        return erro_http(
            StatusCode::NOT_ACCEPTABLE,
            codigos::INVALID_REQUEST,
            "o fluxo de notificações exige `Accept: text/event-stream`",
        );
    }
    let sessao = match sessao_do_cabecalho(&servidor, &cabecalhos) {
        Ok(s) => s,
        Err(r) => return r,
    };
    if let Err(r) = validar_versao(&sessao, &cabecalhos) {
        return r;
    }
    sessao.tocar();
    let (tx, rx) = mpsc::unbounded_channel();
    let Some(token) = sessao.abrir_fluxo(tx) else {
        return erro_http(
            StatusCode::CONFLICT,
            codigos::INVALID_REQUEST,
            "já existe um fluxo de notificações aberto nesta sessão",
        );
    };
    resposta_sse(FluxoSessao { rx, sessao, token }, None)
}

async fn delete_mcp(State(servidor): State<McpServer>, cabecalhos: HeaderMap) -> Response {
    if let Err(r) = validar_origem(&cabecalhos) {
        return r;
    }
    let sessao = match sessao_do_cabecalho(&servidor, &cabecalhos) {
        Ok(s) => s,
        Err(r) => return r,
    };
    servidor.encerrar_sessao(sessao.id());
    tracing::info!("sessão MCP {} encerrada pelo cliente", sessao.id());
    StatusCode::NO_CONTENT.into_response()
}

/// Fluxo SSE de um POST: termina logo depois de enviar a resposta.
struct FluxoPost {
    rx: mpsc::UnboundedReceiver<Value>,
    terminado: bool,
}

impl Stream for FluxoPost {
    type Item = Value;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Value>> {
        let este = self.get_mut();
        if este.terminado {
            return Poll::Ready(None);
        }
        match este.rx.poll_recv(cx) {
            Poll::Ready(Some(msg)) => {
                if jsonrpc::eh_resposta(&msg) {
                    este.terminado = true;
                }
                Poll::Ready(Some(msg))
            }
            outro => outro,
        }
    }
}

/// Fluxo SSE do GET: notificações da sessão; ao cair, libera a vaga para outro GET.
struct FluxoSessao {
    rx: mpsc::UnboundedReceiver<Value>,
    sessao: Arc<Session>,
    token: u64,
}

impl Stream for FluxoSessao {
    type Item = Value;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Value>> {
        self.get_mut().rx.poll_recv(cx)
    }
}

impl Drop for FluxoSessao {
    fn drop(&mut self) {
        self.sessao.fechar_fluxo(self.token);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn passa(pares: &[(&'static str, &str)]) -> bool {
        let mut c = HeaderMap::new();
        for (k, v) in pares {
            c.insert(*k, v.parse().unwrap());
        }
        validar_origem(&c).is_ok()
    }

    #[test]
    fn pagina_web_nao_fala_com_o_mcp() {
        let local = ("host", "127.0.0.1:47961");
        assert!(passa(&[local]));
        assert!(passa(&[local, ("origin", "http://localhost:3000")]));
        for origem in [
            "https://exemplo.com",
            "null",
            "http://127.0.0.1.exemplo.com",
            "http://localhost@exemplo.com",
        ] {
            assert!(!passa(&[local, ("origin", origem)]), "{origem}");
        }
        // DNS trocado para 127.0.0.1: o Host entrega
        assert!(!passa(&[("host", "exemplo.com:47961")]));
        // GET de outro site não traz Origin, mas traz isto
        assert!(!passa(&[local, ("sec-fetch-site", "cross-site")]));
        assert!(!passa(&[local, ("sec-fetch-site", "same-site")]));
        assert!(passa(&[local, ("sec-fetch-site", "none")]));
    }
}
