//! Claude/MCP no editor: o servidor MCP HTTP embutido (127.0.0.1:47961, anunciado em
//! `<projeto>/.evengia/editor.json`), o diálogo de confirmação ([`ConfirmacaoEditor`],
//! `ConfirmHandler` do grupo "Confirmar") e o histórico das ações do Claude
//! ([`HistoricoEditor`], `HistorySink`).

use api::EngineHandle;
use mcp::editor::AnuncioEditor;
use mcp::http::HttpServer;
use mcp::{
    BoxFuture, ConfirmDecision, ConfirmHandler, ConfirmRequest, HistoryEntry, HistorySink,
    McpConfig, McpServer,
};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

/// Porta padrão do MCP HTTP (docs/CONTRACTS.md §12).
pub const PORTA_MCP: u16 = 47961;

/// Prazo de um pedido de confirmação sem resposta.
pub const PRAZO_CONFIRMACAO: Duration = Duration::from_secs(300);

/// Tempo entre responder ao `projeto_abrir` e trocar de projeto.
const ESPERA_TROCA: Duration = Duration::from_millis(700);

/// Entradas do histórico do MCP guardadas para o painel.
const MAX_HISTORICO: usize = 500;

/// Pedido de confirmação esperando o usuário.
pub struct PedidoConfirmacao {
    /// Pedido.
    pub pedido: ConfirmRequest,
    /// Quando chegou.
    pub recebido: Instant,
    resposta: Option<oneshot::Sender<ConfirmDecision>>,
}

impl PedidoConfirmacao {
    /// Responde (aprovar ou recusar).
    pub fn responder(mut self, d: ConfirmDecision) {
        if let Some(tx) = self.resposta.take() {
            let _ = tx.send(d);
        }
    }
}

/// Canal entre o servidor MCP (threads do tokio) e a interface.
#[derive(Default)]
pub struct CanalClaude {
    pendentes: Mutex<VecDeque<PedidoConfirmacao>>,
    historico: Mutex<VecDeque<HistoryEntry>>,
    ctx: Mutex<Option<egui::Context>>,
    /// Projeto que o Claude pediu para abrir (`projeto_abrir`) e quando.
    projeto: Mutex<Option<(PathBuf, Instant)>>,
    /// Aprova sozinho os pedidos (roteiros de automação).
    pub aprovar_automatico: Mutex<bool>,
}

impl CanalClaude {
    /// Canal novo.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Guarda o contexto do egui (para pedir um quadro novo quando algo chega).
    pub fn definir_ctx(&self, ctx: egui::Context) {
        *self.ctx.lock() = Some(ctx);
    }

    /// Pede um quadro novo.
    pub fn acordar(&self) {
        if let Some(c) = self.ctx.lock().as_ref() {
            c.request_repaint();
        }
    }

    /// Projeto pedido, depois de dar tempo de a resposta chegar ao cliente: abrir outro projeto
    /// fecha este servidor.
    pub fn tomar_projeto(&self) -> Option<PathBuf> {
        let mut p = self.projeto.lock();
        p.take_if(|(_, t)| t.elapsed() > ESPERA_TROCA)
            .map(|(p, _)| p)
    }

    /// Há um projeto pedido.
    pub fn projeto_pedido(&self) -> bool {
        self.projeto.lock().is_some()
    }

    /// Tira o pedido de confirmação mais antigo.
    pub fn proximo_pedido(&self) -> Option<PedidoConfirmacao> {
        self.pendentes.lock().pop_front()
    }

    /// Pedidos esperando.
    pub fn pedidos_pendentes(&self) -> usize {
        self.pendentes.lock().len()
    }

    /// Ações do Claude (mais antigas primeiro).
    pub fn historico(&self) -> Vec<HistoryEntry> {
        self.historico.lock().iter().cloned().collect()
    }

    /// Limpa o histórico mostrado.
    pub fn limpar_historico(&self) {
        self.historico.lock().clear();
    }
}

/// `ConfirmHandler` do editor: os pedidos vão para a fila do diálogo.
pub struct ConfirmacaoEditor(pub Arc<CanalClaude>);

impl ConfirmHandler for ConfirmacaoEditor {
    fn confirmar(&self, pedido: ConfirmRequest) -> BoxFuture<'static, ConfirmDecision> {
        // um roteiro não responde pelo usuário no que roda código livre ou sai do projeto
        if *self.0.aprovar_automatico.lock()
            && crate::paineis::consentimento::sempre_pergunta(&pedido.origem)
        {
            return Box::pin(async {
                ConfirmDecision::Recusar {
                    motivo: "o editor roda um roteiro, sem usuário para confirmar código livre ou o que age fora do projeto"
                        .into(),
                }
            });
        }
        if *self.0.aprovar_automatico.lock() {
            tracing::info!(
                "MCP: '{}' aprovado automaticamente (roteiro)",
                pedido.ferramenta
            );
            return Box::pin(async { ConfirmDecision::Aprovar });
        }
        let (tx, rx) = oneshot::channel();
        tracing::info!(
            "MCP: o Claude pede confirmação para '{}' ({})",
            pedido.ferramenta,
            pedido.resumo_argumentos
        );
        self.0.pendentes.lock().push_back(PedidoConfirmacao {
            pedido,
            recebido: Instant::now(),
            resposta: Some(tx),
        });
        self.0.acordar();
        Box::pin(async move {
            match tokio::time::timeout(PRAZO_CONFIRMACAO, rx).await {
                Ok(Ok(d)) => d,
                Ok(Err(_)) => ConfirmDecision::Recusar {
                    motivo: "o editor fechou sem responder ao pedido de confirmação".into(),
                },
                Err(_) => ConfirmDecision::Recusar {
                    motivo: format!(
                        "ninguém respondeu no editor em {} s",
                        PRAZO_CONFIRMACAO.as_secs()
                    ),
                },
            }
        })
    }
}

/// `HistorySink` do editor: as ações do Claude aparecem no painel.
pub struct HistoricoEditor(pub Arc<CanalClaude>);

impl HistorySink for HistoricoEditor {
    fn registrar(&self, entrada: &HistoryEntry) {
        let mut h = self.0.historico.lock();
        h.push_back(entrada.clone());
        while h.len() > MAX_HISTORICO {
            h.pop_front();
        }
        drop(h);
        self.0.acordar();
    }
}

/// Servidor MCP HTTP do editor.
pub struct McpEditor {
    /// Servidor (permissões, ferramentas, histórico).
    pub servidor: McpServer,
    http: Option<HttpServer>,
    anuncio: Option<AnuncioEditor>,
    /// O mesmo, na pasta do usuário: por ele o `evengia-mcp` segue a troca de projeto.
    do_usuario: Option<mcp::editor::AnuncioDoUsuario>,
    /// Endereço de escuta.
    pub endereco: SocketAddr,
    /// URL do endpoint.
    pub url: String,
    /// Provedores de ferramentas registrados além dos internos.
    pub provedores: Vec<String>,
}

impl McpEditor {
    /// Sobe o servidor HTTP em 127.0.0.1 (porta dada; ocupada = uma livre) e publica o
    /// anúncio do editor no projeto.
    pub fn iniciar(
        rt: &tokio::runtime::Runtime,
        projeto: &Path,
        handle: &EngineHandle,
        canal: Arc<CanalClaude>,
        porta: u16,
        motor: &motor::Motor,
    ) -> anyhow::Result<McpEditor> {
        let cfg = McpConfig::new(projeto).modo("editor");
        let servidor = McpServer::new(cfg)?
            .with_confirm_handler(Arc::new(ConfirmacaoEditor(canal.clone())))
            .with_history_sink(Arc::new(HistoricoEditor(canal.clone())));
        let h = handle.clone();
        servidor.definir_troca_de_projeto(Arc::new(move |pasta: PathBuf| {
            let r = if h.painel().sujo {
                Err("a cena aberta tem mudanças por salvar: salve antes de abrir outro projeto"
                    .to_string())
            } else {
                *canal.projeto.lock() = Some((pasta.clone(), Instant::now()));
                canal.acordar();
                Ok(format!(
                    "o editor está abrindo {}; esta conexão fecha e a nova é anunciada em .evengia/editor.json daquele projeto",
                    pasta.display()
                ))
            };
            Box::pin(async move { r })
        }));
        let provedores = registrar_provedores(&servidor, handle, motor);
        let endereco = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, porta));
        let http = match rt.block_on(HttpServer::iniciar(servidor.clone(), endereco)) {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!("MCP HTTP: {e}; usando uma porta livre (anunciada no editor.json)");
                let livre = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0));
                rt.block_on(HttpServer::iniciar(servidor.clone(), livre))?
            }
        };
        let endereco = http.endereco();
        let url = http.url();
        let anuncio = match AnuncioEditor::publicar(projeto, endereco) {
            Ok(a) => Some(a),
            Err(e) => {
                tracing::warn!("não foi possível publicar o editor.json: {e}");
                None
            }
        };
        let do_usuario = mcp::editor::AnuncioDoUsuario::publicar(
            &mcp::editor::pasta_de_editores(),
            projeto,
            endereco,
        )
        .map_err(|e| tracing::warn!("anúncio do editor para o usuário: {e}"))
        .ok();
        tracing::info!("MCP do editor em {url}");
        Ok(McpEditor {
            servidor,
            http: Some(http),
            anuncio,
            do_usuario,
            endereco,
            url,
            provedores,
        })
    }

    /// Encerra o servidor HTTP e apaga o anúncio.
    pub fn encerrar(mut self, rt: &tokio::runtime::Runtime) {
        if let Some(h) = self.http.take()
            && let Err(e) = rt.block_on(h.encerrar())
        {
            tracing::warn!("MCP HTTP: {e}");
        }
        self.anuncio = None;
        self.do_usuario = None;
    }
}

/// Registra as ferramentas da engine (`mcp::EngineToolsProvider` sobre o `EngineHandle` do
/// editor: as alterações entram no desfazer com o autor Claude). As de arquivo já vêm do
/// servidor. Devolve os nomes dos provedores registrados.
fn registrar_provedores(
    servidor: &McpServer,
    handle: &EngineHandle,
    motor: &motor::Motor,
) -> Vec<String> {
    // `fase_rodar_headless` abre o seu mundo com as mesmas políticas ONNX da sessão
    let provedor = mcp::EngineToolsProvider::new(handle.clone(), servidor.sandbox().clone())
        .com_extensoes(agents::politicas::fabrica())
        .com_motor(motor.clone());
    let mut nomes = Vec::new();
    match servidor.adicionar_provedor(Arc::new(provedor)) {
        Ok(()) => nomes.push("engine".to_string()),
        Err(e) => tracing::warn!("MCP: ferramentas da engine não registradas: {e}"),
    }
    // partidas, verificação e plano: os mesmos do agente do chat
    for p in estudio::provedores() {
        let nome = p.nome().to_string();
        match servidor.adicionar_provedor(p) {
            Ok(()) => nomes.push(nome),
            Err(e) => tracing::warn!("MCP: `{nome}` não registrado: {e}"),
        }
    }
    tracing::info!(
        "MCP: {} ferramentas registradas ({})",
        servidor.ferramentas().len(),
        nomes.join(", ")
    );
    nomes
}
