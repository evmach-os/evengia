//! Ponte stdio ↔ HTTP: o `evengia-mcp` lançado pelo Claude Code repassa cada linha do stdin ao
//! editor aberto (`POST /mcp`) e devolve no stdout as respostas (JSON ou SSE) e as notificações
//! do fluxo `GET /mcp`.
//!
//! Robustez:
//! - sessão perdida (editor reiniciado, `404`): refaz o `initialize` guardado e repete a mensagem;
//! - editor trocando de projeto (conexão recusada, processo vivo): espera ele voltar e segue com o
//!   projeto novo;
//! - editor fechado: atende no próprio processo (modo headless), reaplica o `initialize` e continua,
//!   avisando o cliente com `tools/list_changed`;
//! - editor aberto depois do cliente: passa a atender por ele;
//! - uma chamada que pode ter chegado ao editor antes de a conexão cair nunca é repetida.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode, header};
use hyper::body::Incoming;
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::task::{JoinHandle, JoinSet};
use tokio_stream::StreamExt;

use crate::editor::{self, detectar_editor};
use crate::error::McpError;
use crate::http::{CABECALHO_SESSAO, CABECALHO_VERSAO, CAMINHO_MCP};
use crate::jsonrpc::{self, RpcError, codigos};
use crate::server::{McpServer, Session};
use crate::stdio::{iniciar_escritor, interpretar_linha};
use crate::tool::{BoxFuture, Outbound};

/// Cria o servidor local usado se o editor sumir no meio da sessão.
pub type FabricaLocal =
    Arc<dyn Fn() -> BoxFuture<'static, Result<McpServer, McpError>> + Send + Sync>;

/// De qual editor a ponte vai atrás.
#[derive(Debug, Clone)]
pub enum Seguir {
    /// O que abrir este projeto.
    Projeto(PathBuf),
    /// O aberto por último, seja qual for o projeto.
    Qualquer,
}

/// Como a ponte se liga.
pub struct OpcoesPonte {
    /// Qual editor.
    pub seguir: Seguir,
    /// Pasta dos anúncios ([`editor::pasta_de_editores`]).
    pub editores: PathBuf,
    /// Quem atende enquanto não há editor.
    pub local: FabricaLocal,
    /// Ferramentas na lista do cliente (`None` = a escolha do servidor).
    pub perfis: Option<crate::Perfis>,
    /// Resposta às ferramentas enquanto não há editor (`None` = o servidor local as atende).
    pub sem_editor: Option<String>,
}

/// Quanto esperar por um editor que está trocando de projeto.
const ESPERA_EDITOR: Duration = Duration::from_secs(120);
/// Intervalo entre procuras por um editor, com o servidor local atendendo.
const PROCURA: Duration = Duration::from_millis(1500);

#[derive(Debug)]
enum ErroPonte {
    /// Não deu para falar com o editor (fechado, porta recusada, conexão caiu). `enviada`: a
    /// mensagem pode ter chegado.
    Conexao { motivo: String, enviada: bool },
    /// O editor não conhece mais a sessão (`404`).
    SessaoPerdida,
    /// Outra resposta HTTP de erro.
    Http { status: u16, mensagem: String },
}

impl ErroPonte {
    fn mensagem(&self) -> String {
        match self {
            ErroPonte::Conexao { motivo, .. } => {
                format!("o editor da Evengia não respondeu: {motivo}")
            }
            ErroPonte::SessaoPerdida => {
                "a sessão com o editor da Evengia foi perdida e não pôde ser refeita".to_string()
            }
            ErroPonte::Http { status, mensagem } => {
                format!("o editor da Evengia respondeu HTTP {status}: {mensagem}")
            }
        }
    }
}

struct EstadoPonte {
    sessao: Option<String>,
    versao: Option<String>,
    init: Option<Value>,
    geracao: u64,
}

type Local = Arc<(McpServer, Arc<Session>)>;

struct Ponte {
    opcoes: OpcoesPonte,
    /// Muda quando o servidor local abre outro projeto.
    seguir: Mutex<Seguir>,
    saida: Outbound,
    estado: Mutex<EstadoPonte>,
    /// Editor em uso (endereço e PID).
    destino: Mutex<Option<(SocketAddr, Option<u32>)>>,
    /// Servidor do próprio processo, quando não há editor.
    local: Mutex<Option<Local>>,
    /// Uma troca de destino por vez.
    troca: tokio::sync::Mutex<()>,
    procurado: Mutex<Option<Instant>>,
    tarefa_get: Mutex<Option<JoinHandle<()>>>,
}

/// Liga um leitor/escritor (stdin/stdout) ao editor ou, sem ele, ao servidor local, até o leitor
/// fechar. Troca de um para o outro no meio da sessão conforme o editor abre e fecha.
pub async fn executar_ponte<R, W>(
    opcoes: OpcoesPonte,
    leitor: R,
    escritor: W,
) -> Result<(), McpError>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (saida, escritora) = iniciar_escritor(escritor);
    let ponte = Arc::new(Ponte {
        seguir: Mutex::new(opcoes.seguir.clone()),
        opcoes,
        saida: saida.clone(),
        estado: Mutex::new(EstadoPonte {
            sessao: None,
            versao: None,
            init: None,
            geracao: 0,
        }),
        destino: Mutex::new(None),
        local: Mutex::new(None),
        troca: tokio::sync::Mutex::new(()),
        procurado: Mutex::new(None),
        tarefa_get: Mutex::new(None),
    });

    let mut leitor = BufReader::new(leitor);
    let mut tarefas = JoinSet::new();
    let mut buffer = Vec::new();
    let resultado = loop {
        buffer.clear();
        match leitor.read_until(b'\n', &mut buffer).await {
            Ok(0) => break Ok(()),
            Ok(_) => {}
            Err(e) => break Err(McpError::Io(e)),
        }
        while tarefas.try_join_next().is_some() {}
        let Some(valor) = interpretar_linha(&buffer, &saida) else {
            continue;
        };
        if jsonrpc::eh_initialize(&valor) || !jsonrpc::contem_requisicao(&valor) {
            ponte.encaminhar(valor).await;
        } else {
            let p = ponte.clone();
            tarefas.spawn(async move { p.encaminhar(valor).await });
        }
    };
    while tarefas.join_next().await.is_some() {}
    ponte.encerrar().await;
    drop(ponte);
    drop(saida);
    let _ = tokio::time::timeout(Duration::from_secs(2), escritora).await;
    resultado
}

impl Ponte {
    async fn encaminhar(self: &Arc<Self>, mut valor: Value) {
        let eh_init = jsonrpc::eh_initialize(&valor);
        if eh_init {
            if let Some(p) = &self.opcoes.perfis {
                p.no_initialize(&mut valor);
            }
            self.estado.lock().init = Some(valor.clone());
        } else if self.estado.lock().init.is_none() {
            // Sem sessão ainda não há o que repassar: responde como o servidor responderia.
            responder_sem_sessao(&self.saida, &valor);
            return;
        }
        if let Err(e) = self.escolher(eh_init).await {
            responder_erro(&self.saida, &valor, &e.to_string());
            return;
        }
        // a conexão pode cair e o destino mudar; mais que isso é defeito, não troca de projeto
        for _ in 0..3 {
            let local = self.local.lock().clone();
            if let Some(l) = local {
                self.atender_local(&l, valor).await;
                return;
            }
            let sessao_usada = self.estado.lock().sessao.clone();
            let erro = match self.postar(&valor, true).await {
                Ok(()) => return,
                Err(ErroPonte::SessaoPerdida) if !eh_init => {
                    match self.reconectar(sessao_usada).await {
                        Ok(()) => continue,
                        Err(e) => e,
                    }
                }
                Err(e) => e,
            };
            let ErroPonte::Conexao { enviada, .. } = &erro else {
                tracing::error!("{}", erro.mensagem());
                responder_erro(&self.saida, &valor, &erro.mensagem());
                return;
            };
            let enviada =
                *enviada && valor.get("method").and_then(Value::as_str) == Some("tools/call");
            let troca = self.perdeu_editor(&erro.mensagem(), eh_init).await;
            if let Err(e) = troca {
                responder_erro(&self.saida, &valor, &e.to_string());
                return;
            }
            if enviada {
                responder_erro(
                    &self.saida,
                    &valor,
                    "a conexão com o editor caiu durante esta chamada, que pode ter sido feita. Confira o resultado antes de repetir.",
                );
                return;
            }
        }
        responder_erro(
            &self.saida,
            &valor,
            "o editor da Evengia não se mantém no ar; veja a janela dele",
        );
    }

    async fn atender_local(&self, l: &Local, valor: Value) {
        if let Some(m) = &self.opcoes.sem_editor
            && valor.get("method").and_then(Value::as_str) == Some("tools/call")
            && let Some(id) = valor.get("id")
            && !valor
                .pointer("/params/name")
                .and_then(Value::as_str)
                .is_some_and(|n| n == "guia")
        {
            let _ = self.saida.send(jsonrpc::resposta(
                id.clone(),
                json!({ "content": [{ "type": "text", "text": m }], "isError": true }),
            ));
            return;
        }
        let (servidor, sessao) = &**l;
        if let Some(r) = servidor
            .processar(sessao, valor, Some(self.saida.clone()))
            .await
        {
            let _ = self.saida.send(r);
        }
    }

    /// Editor que serve a esta ponte agora.
    async fn procurar(&self) -> Option<(SocketAddr, Option<u32>)> {
        let seguir = self.seguir.lock().clone();
        match seguir {
            Seguir::Projeto(p) => detectar_editor(&p).await,
            Seguir::Qualquer => {
                for e in editor::editores_abertos(&self.opcoes.editores) {
                    if editor::responde(e.mcp_http).await {
                        return Some((e.mcp_http, Some(e.pid)));
                    }
                }
                None
            }
        }
    }

    /// Decide quem atende a próxima mensagem: o editor em uso, um que acabou de abrir ou o servidor
    /// local.
    async fn escolher(self: &Arc<Self>, eh_init: bool) -> Result<(), McpError> {
        if self.destino.lock().is_some() {
            return Ok(());
        }
        let _guarda = self.troca.lock().await;
        if self.destino.lock().is_some() {
            return Ok(());
        }
        self.trocar_de_projeto();
        let local = self.local.lock().clone();
        if let Some(l) = &local {
            let cedo = self.procurado.lock().is_some_and(|t| t.elapsed() < PROCURA);
            // com mudanças por salvar, jogo aberto ou tarefa em curso aqui, trocar perderia trabalho
            if cedo || l.0.em_uso() {
                return Ok(());
            }
        }
        *self.procurado.lock() = Some(Instant::now());
        if let Some(achado) = self.procurar().await {
            tracing::info!("ligado ao editor em {}", achado.0);
            if self
                .assumir_editor(achado, eh_init, "o editor da Evengia abriu")
                .await
            {
                return Ok(());
            }
        }
        if local.is_none() {
            self.ativar_local(eh_init, None).await?;
        }
        Ok(())
    }

    /// `projeto_abrir` no servidor local: o do outro projeto assume a sessão. As chamadas em andamento
    /// terminam no antigo.
    fn trocar_de_projeto(&self) {
        let mut local = self.local.lock();
        let Some(l) = local.as_ref() else { return };
        let Some(novo) = l.0.tomar_sucessor() else {
            return;
        };
        let sessao = novo.criar_sessao("stdio", Some(self.saida.clone()));
        sessao.continuar(&l.1);
        *self.seguir.lock() = Seguir::Projeto(novo.sandbox().raiz().to_path_buf());
        novo.notificar_ferramentas_alteradas();
        *local = Some(Arc::new((novo, sessao)));
    }

    /// Passa a atender pelo editor. `false` = ele não aceitou a sessão.
    async fn assumir_editor(
        self: &Arc<Self>,
        editor: (SocketAddr, Option<u32>),
        eh_init: bool,
        motivo: &str,
    ) -> bool {
        *self.destino.lock() = Some(editor);
        self.estado.lock().sessao = None;
        if eh_init {
            // o próprio `initialize` do cliente segue para ele
            if let Some(l) = self.local.lock().take() {
                l.0.encerrar_sessao(l.1.id());
            }
            return true;
        }
        if let Err(e) = self.refazer_sessao().await {
            tracing::warn!("{}", e.mensagem());
            *self.destino.lock() = None;
            return false;
        }
        if let Some(l) = self.local.lock().take() {
            l.0.encerrar_sessao(l.1.id());
        }
        self.avisar(motivo);
        true
    }

    /// A conexão com o editor caiu: espera ele voltar, se o processo continua vivo (está trocando de
    /// projeto), ou passa para o servidor local.
    async fn perdeu_editor(self: &Arc<Self>, motivo: &str, eh_init: bool) -> Result<(), McpError> {
        let antes = *self.destino.lock();
        let _guarda = self.troca.lock().await;
        if *self.destino.lock() != antes || self.local.lock().is_some() {
            // outra mensagem já resolveu
            return Ok(());
        }
        if let Some(pid) = antes.and_then(|d| d.1) {
            let fim = Instant::now() + ESPERA_EDITOR;
            while Instant::now() < fim && editor::processo_vivo(pid) == Some(true) {
                let achado = editor::editores_abertos(&self.opcoes.editores)
                    .into_iter()
                    .find(|e| e.pid == pid);
                if let Some(e) = achado
                    && editor::responde(e.mcp_http).await
                {
                    let aviso = format!("o editor está com o projeto {}", e.projeto.display());
                    if self
                        .assumir_editor((e.mcp_http, Some(pid)), eh_init, &aviso)
                        .await
                    {
                        return Ok(());
                    }
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        }
        *self.destino.lock() = None;
        self.ativar_local(eh_init, Some(motivo)).await
    }

    fn avisar(&self, motivo: &str) {
        let _ = self.saida.send(jsonrpc::notificacao(
            "notifications/message",
            Some(json!({ "level": "warning", "logger": "evengia-mcp", "data": motivo })),
        ));
        let _ = self.saida.send(jsonrpc::notificacao(
            "notifications/tools/list_changed",
            None,
        ));
    }

    /// Envia uma mensagem ao editor e repassa (ou não) o que voltar ao cliente.
    async fn postar(self: &Arc<Self>, valor: &Value, repassar: bool) -> Result<(), ErroPonte> {
        let eh_init = jsonrpc::eh_initialize(valor);
        let (sessao, versao) = {
            let e = self.estado.lock();
            (e.sessao.clone(), e.versao.clone())
        };
        let (sessao, versao) = if eh_init {
            (None, None)
        } else {
            (sessao, versao)
        };
        let destino = self.destino.lock().map(|d| d.0).ok_or(ErroPonte::Conexao {
            motivo: "nenhum editor aberto".into(),
            enviada: false,
        })?;
        let resposta = requisicao_http(
            destino,
            Method::POST,
            Some(valor.to_string()),
            sessao.as_deref(),
            versao.as_deref(),
        )
        .await
        .map_err(|(motivo, enviada)| ErroPonte::Conexao { motivo, enviada })?;
        let status = resposta.status();
        let nova_sessao = resposta
            .headers()
            .get(CABECALHO_SESSAO)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let sse = eh_sse(&resposta);
        match status {
            // sem resposta a um pedido: o editor fechou a sessão com ele em curso
            StatusCode::ACCEPTED if valor.get("id").is_some() && valor.get("method").is_some() => {
                Err(ErroPonte::Conexao {
                    motivo: "o editor encerrou a sessão".into(),
                    enviada: true,
                })
            }
            StatusCode::ACCEPTED => Ok(()),
            StatusCode::NOT_FOUND if !eh_init => Err(ErroPonte::SessaoPerdida),
            s if s.is_success() => {
                let mut versao_negociada = None;
                // a resposta de cada pedido tem de chegar: sem ela o cliente esperaria para sempre
                let esperado = valor.get("id").filter(|_| valor.get("method").is_some());
                let mut respondido = esperado.is_none();
                let corpo = resposta.into_body();
                let mut tratar = |msg: Value| {
                    respondido |= msg.get("id") == esperado && msg.get("method").is_none();
                    if eh_init
                        && let Some(v) = msg
                            .get("result")
                            .and_then(|r| r.get("protocolVersion"))
                            .and_then(Value::as_str)
                    {
                        versao_negociada = Some(v.to_string());
                    }
                    if repassar {
                        let _ = self.saida.send(msg);
                    }
                };
                if sse {
                    ler_sse(corpo, &mut tratar).await;
                } else {
                    let bytes = axum::body::to_bytes(Body::new(corpo), usize::MAX)
                        .await
                        .map_err(|e| ErroPonte::Conexao {
                            motivo: e.to_string(),
                            enviada: true,
                        })?;
                    if !bytes.is_empty() {
                        match serde_json::from_slice::<Value>(&bytes) {
                            Ok(msg) => tratar(msg),
                            Err(e) => {
                                return Err(ErroPonte::Http {
                                    status: s.as_u16(),
                                    mensagem: format!("resposta não é JSON: {e}"),
                                });
                            }
                        }
                    }
                }
                if !respondido {
                    return Err(ErroPonte::Conexao {
                        motivo: "a resposta não veio até o fim".into(),
                        enviada: true,
                    });
                }
                if eh_init && let Some(id) = nova_sessao {
                    let geracao = {
                        let mut e = self.estado.lock();
                        e.sessao = Some(id);
                        e.versao = versao_negociada;
                        e.geracao += 1;
                        e.geracao
                    };
                    let p = self.clone();
                    let tarefa = tokio::spawn(async move { p.fluxo_get(geracao).await });
                    if let Some(antiga) = self.tarefa_get.lock().replace(tarefa) {
                        antiga.abort();
                    }
                }
                Ok(())
            }
            s => {
                let bytes = axum::body::to_bytes(Body::new(resposta.into_body()), 1024 * 1024)
                    .await
                    .unwrap_or_default();
                let mensagem = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| {
                        v.get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).trim().to_string());
                Err(ErroPonte::Http {
                    status: s.as_u16(),
                    mensagem,
                })
            }
        }
    }

    /// Refaz a sessão com o editor (depois de um `404`), se ninguém já tiver refeito.
    async fn reconectar(self: &Arc<Self>, sessao_falha: Option<String>) -> Result<(), ErroPonte> {
        let _guarda = self.troca.lock().await;
        if self.estado.lock().sessao != sessao_falha {
            return Ok(());
        }
        tracing::warn!("a sessão com o editor foi perdida; refazendo o initialize");
        self.refazer_sessao().await?;
        let _ = self.saida.send(jsonrpc::notificacao(
            "notifications/tools/list_changed",
            None,
        ));
        Ok(())
    }

    /// Repete o `initialize` do cliente no editor atual.
    async fn refazer_sessao(self: &Arc<Self>) -> Result<(), ErroPonte> {
        let init = self.estado.lock().init.clone();
        let init = init.ok_or(ErroPonte::SessaoPerdida)?;
        self.postar(&init, false).await?;
        let pronta = jsonrpc::notificacao("notifications/initialized", None);
        self.postar(&pronta, false).await
    }

    /// Sobe o servidor no próprio processo; se o cliente já se apresentou, repete o `initialize` dele.
    async fn ativar_local(
        self: &Arc<Self>,
        eh_init: bool,
        motivo: Option<&str>,
    ) -> Result<(), McpError> {
        let servidor = (self.opcoes.local)().await?;
        let sessao = servidor.criar_sessao("stdio", Some(self.saida.clone()));
        let init = self.estado.lock().init.clone();
        if !eh_init && let Some(init) = init {
            servidor.processar(&sessao, init, None).await;
            let pronta = jsonrpc::notificacao("notifications/initialized", None);
            servidor.processar(&sessao, pronta, None).await;
        }
        {
            let mut e = self.estado.lock();
            e.geracao += 1;
            e.sessao = None;
        }
        if let Some(t) = self.tarefa_get.lock().take() {
            t.abort();
        }
        *self.local.lock() = Some(Arc::new((servidor, sessao)));
        if let Some(m) = motivo {
            tracing::warn!("{m}; continuando sem editor");
            self.avisar(&format!("{m}; continuando sem editor"));
        }
        Ok(())
    }

    /// Fluxo `GET /mcp`: repassa as notificações do editor enquanto a sessão for a mesma.
    async fn fluxo_get(self: Arc<Self>, geracao: u64) {
        let mut espera = Duration::from_millis(500);
        loop {
            let (sessao, versao) = {
                let e = self.estado.lock();
                if e.geracao != geracao {
                    return;
                }
                (e.sessao.clone(), e.versao.clone())
            };
            let (Some(sessao), Some((destino, _))) = (sessao, *self.destino.lock()) else {
                return;
            };
            match requisicao_http(destino, Method::GET, None, Some(&sessao), versao.as_deref())
                .await
            {
                Ok(resposta) if resposta.status() == StatusCode::OK => {
                    espera = Duration::from_millis(500);
                    let saida = self.saida.clone();
                    ler_sse(resposta.into_body(), &mut |msg| {
                        let _ = saida.send(msg);
                    })
                    .await;
                }
                Ok(resposta)
                    if matches!(
                        resposta.status(),
                        StatusCode::METHOD_NOT_ALLOWED
                            | StatusCode::NOT_FOUND
                            | StatusCode::BAD_REQUEST
                            | StatusCode::CONFLICT
                    ) =>
                {
                    tracing::debug!(
                        "fluxo de notificações do editor indisponível (HTTP {})",
                        resposta.status()
                    );
                    return;
                }
                Ok(_) | Err(_) => {}
            }
            tokio::time::sleep(espera).await;
            espera = (espera * 2).min(Duration::from_secs(5));
        }
    }

    async fn encerrar(&self) {
        self.estado.lock().geracao += 1;
        if let Some(t) = self.tarefa_get.lock().take() {
            t.abort();
        }
        if let Some(l) = self.local.lock().take() {
            l.0.encerrar_sessao(l.1.id());
            return;
        }
        let (sessao, versao) = {
            let e = self.estado.lock();
            (e.sessao.clone(), e.versao.clone())
        };
        let destino = self.destino.lock().map(|d| d.0);
        if let (Some(sessao), Some(destino)) = (sessao, destino) {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                requisicao_http(
                    destino,
                    Method::DELETE,
                    None,
                    Some(&sessao),
                    versao.as_deref(),
                ),
            )
            .await;
        }
    }
}

/// Antes do `initialize`: `ping` responde vazio; lotes e outras requisições recebem o mesmo
/// erro que o servidor daria; notificações e respostas são descartadas.
fn responder_sem_sessao(saida: &Outbound, valor: &Value) {
    if valor.is_array() {
        let _ = saida.send(jsonrpc::resposta_erro(
            Value::Null,
            &RpcError::requisicao_invalida(
                "lotes JSON-RPC só são aceitos depois do `initialize`, e só até a revisão 2025-03-26",
            ),
        ));
        return;
    }
    match jsonrpc::classificar(valor) {
        jsonrpc::Mensagem::Requisicao { id, metodo, .. } if metodo == "ping" => {
            let _ = saida.send(jsonrpc::resposta(id, json!({})));
        }
        jsonrpc::Mensagem::Requisicao { id, .. } => {
            let _ = saida.send(jsonrpc::resposta_erro(
                id,
                &RpcError::requisicao_invalida(
                    "a sessão ainda não foi inicializada: envie `initialize` primeiro",
                ),
            ));
        }
        jsonrpc::Mensagem::Invalida { id, erro } => {
            let _ = saida.send(jsonrpc::resposta_erro(id, &erro));
        }
        jsonrpc::Mensagem::Notificacao { .. } | jsonrpc::Mensagem::Resposta => {}
    }
}

/// Responde com erro a cada requisição contida na mensagem (notificações não têm resposta).
fn responder_erro(saida: &Outbound, valor: &Value, mensagem: &str) {
    let erro = RpcError::new(codigos::INTERNAL_ERROR, mensagem);
    let itens: Vec<&Value> = match valor {
        Value::Array(itens) => itens.iter().collect(),
        outro => vec![outro],
    };
    let respostas: Vec<Value> = itens
        .into_iter()
        .filter(|v| v.get("method").is_some())
        .filter_map(|v| v.get("id").filter(|id| jsonrpc::id_valido(id)).cloned())
        .map(|id| jsonrpc::resposta_erro(id, &erro))
        .collect();
    match (valor, respostas.len()) {
        (_, 0) => {}
        (Value::Array(_), _) => {
            let _ = saida.send(Value::Array(respostas));
        }
        _ => {
            for r in respostas {
                let _ = saida.send(r);
            }
        }
    }
}

fn eh_sse(resposta: &Response<Incoming>) -> bool {
    resposta
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("text/event-stream"))
}

/// Faz uma requisição HTTP/1.1 ao servidor MCP local (uma conexão por requisição). O erro diz se o
/// pedido pode ter chegado.
async fn requisicao_http(
    destino: SocketAddr,
    metodo: Method,
    corpo: Option<String>,
    sessao: Option<&str>,
    versao: Option<&str>,
) -> Result<Response<Incoming>, (String, bool)> {
    let fluxo = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::net::TcpStream::connect(destino),
    )
    .await
    .map_err(|_| ("tempo esgotado ao conectar".to_string(), false))?
    .map_err(|e| (e.to_string(), false))?;
    let _ = fluxo.set_nodelay(true);
    let (mut envio, conexao) = hyper::client::conn::http1::handshake(TokioIo::new(fluxo))
        .await
        .map_err(|e| (e.to_string(), false))?;
    tokio::spawn(async move {
        if let Err(e) = conexao.await {
            tracing::debug!("conexão com o editor encerrada: {e}");
        }
    });
    let aceita = if metodo == Method::GET {
        "text/event-stream"
    } else {
        "application/json, text/event-stream"
    };
    let mut req = Request::builder()
        .method(metodo)
        .uri(CAMINHO_MCP)
        .header(header::HOST, destino.to_string())
        .header(header::ACCEPT, aceita);
    if corpo.is_some() {
        req = req.header(header::CONTENT_TYPE, "application/json");
    }
    if let Some(s) = sessao {
        req = req.header(CABECALHO_SESSAO, s);
    }
    if let Some(v) = versao {
        req = req.header(CABECALHO_VERSAO, v);
    }
    let req = req
        .body(Body::from(corpo.unwrap_or_default()))
        .map_err(|e| (e.to_string(), false))?;
    envio
        .send_request(req)
        .await
        .map_err(|e| (e.to_string(), true))
}

/// Lê um corpo SSE e entrega cada mensagem JSON (eventos `message` ou sem tipo).
async fn ler_sse(corpo: Incoming, tratar: &mut (dyn FnMut(Value) + Send)) {
    let mut fluxo = Body::new(corpo).into_data_stream();
    let mut buffer: Vec<u8> = Vec::new();
    while let Some(pedaco) = fluxo.next().await {
        let Ok(bytes) = pedaco else {
            break;
        };
        buffer.extend_from_slice(&bytes);
        while let Some((fim, separador)) = fim_de_evento(&buffer) {
            let evento: Vec<u8> = buffer.drain(..fim + separador).collect();
            let texto = String::from_utf8_lossy(&evento[..fim]);
            if let Some(dados) = dados_do_evento(&texto) {
                match serde_json::from_str::<Value>(&dados) {
                    Ok(msg) => tratar(msg),
                    Err(e) => tracing::warn!("evento SSE com JSON inválido ignorado: {e}"),
                }
            }
        }
    }
}

/// Posição e tamanho do primeiro separador de evento (`\n\n` ou `\r\n\r\n`).
fn fim_de_evento(buffer: &[u8]) -> Option<(usize, usize)> {
    let lf = buffer.windows(2).position(|w| w == b"\n\n").map(|p| (p, 2));
    let crlf = buffer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| (p, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (a, b) => a.or(b),
    }
}

/// Junta as linhas `data:` de um evento SSE (ignora comentários e eventos de outro tipo).
fn dados_do_evento(texto: &str) -> Option<String> {
    let mut dados = Vec::new();
    let mut tipo = None;
    for linha in texto.lines() {
        if linha.is_empty() || linha.starts_with(':') {
            continue;
        }
        let (campo, valor) = match linha.split_once(':') {
            Some((c, v)) => (c, v.strip_prefix(' ').unwrap_or(v)),
            None => (linha, ""),
        };
        match campo {
            "data" => dados.push(valor),
            "event" => tipo = Some(valor),
            _ => {}
        }
    }
    if dados.is_empty() || tipo.is_some_and(|t| t != "message") {
        None
    } else {
        Some(dados.join("\n"))
    }
}
