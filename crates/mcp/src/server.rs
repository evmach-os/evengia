//! Núcleo do servidor MCP: sessões, despacho JSON-RPC, registro de ferramentas, permissões e
//! histórico. Os transportes ([`crate::stdio`], [`crate::http`]) só levam mensagens até aqui.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value, json};
use tokio::task::AbortHandle;

use crate::criacao_livre::Veredito;
use crate::error::McpError;
use crate::history::{
    AUTOR_CLAUDE, FileHistorySink, HistoryEntry, HistorySink, RecentHistory, ResultadoAcao,
};
use crate::jsonrpc::{self, Mensagem, RpcError};
use crate::permissions::{
    ConfirmDecision, ConfirmHandler, ConfirmRequest, Decisao, HeadlessConfirm, OrigemRegra,
    Permissao, PermissionConfig, PermissionStore, Risco, mensagem_bloqueio,
};
use crate::protocol::{
    LogLevel, VERSAO_REFERENCIA, aceita_lotes, negociar_versao, tem_conteudo_estruturado,
};
use crate::sandbox::{CAMINHOS_PROTEGIDOS_PADRAO, ProjectSandbox};
use crate::schema;
use crate::tool::{
    Content, Outbound, ToolContext, ToolDef, ToolError, ToolOutput, ToolProvider, ToolResult,
    ToolSummary,
};
use crate::util::{iso_utc, novo_id_sessao, resumir_argumentos, unix_ms};

/// Configuração do servidor.
#[derive(Debug, Clone)]
pub struct McpConfig {
    /// Pasta do projeto (raiz da sandbox de arquivos e de `.evengia/`).
    pub projeto: PathBuf,
    /// Nome do servidor no `initialize` (`evengia`).
    pub nome: String,
    /// Título de exibição (`Evengia`).
    pub titulo: String,
    /// Versão do servidor.
    pub versao: String,
    /// Modo informado às ferramentas e ao Claude (`editor` ou `headless`).
    pub modo: String,
    /// Instruções para o Claude no `initialize` (`None` = texto padrão).
    pub instrucoes: Option<String>,
    /// Ferramentas por página em `tools/list`.
    pub itens_por_pagina: usize,
    /// Grava o histórico em `<projeto>/.evengia/mcp-historico.log`.
    pub historico_em_arquivo: bool,
    /// Lê e grava as permissões em `<projeto>/.evengia/mcp-permissoes.ron`.
    pub permissoes_em_arquivo: bool,
    /// Registra as ferramentas de arquivo (grupo "Código e arquivos").
    pub ferramentas_de_arquivo: bool,
    /// Caminhos (relativos ao projeto) que o MCP pode ler mas nunca alterar.
    pub caminhos_protegidos: Vec<String>,
    /// No HTTP, responde por SSE sempre que o cliente aceitar (senão, só quando ele pede
    /// progresso ou só aceita SSE).
    pub preferir_sse: bool,
    /// Quantas entradas recentes do histórico ficam em memória.
    pub historico_em_memoria: usize,
    /// Pasta dos dados do usuário (modo autônomo, teto e gastos). `None` = `%APPDATA%/Evengia/ia`.
    pub dados_usuario: Option<PathBuf>,
    /// Ferramentas na lista de quem não escolhe um perfil no `initialize`.
    pub perfis: crate::Perfis,
}

impl McpConfig {
    /// Configuração padrão para a pasta do projeto.
    pub fn new(projeto: impl Into<PathBuf>) -> Self {
        Self {
            projeto: projeto.into(),
            nome: "evengia".into(),
            titulo: "Evengia".into(),
            versao: env!("CARGO_PKG_VERSION").into(),
            modo: "headless".into(),
            instrucoes: None,
            // tudo numa página: nem todo cliente segue o cursor
            itens_por_pagina: 500,
            historico_em_arquivo: true,
            permissoes_em_arquivo: true,
            ferramentas_de_arquivo: true,
            caminhos_protegidos: CAMINHOS_PROTEGIDOS_PADRAO
                .iter()
                .map(|s| s.to_string())
                .collect(),
            preferir_sse: false,
            historico_em_memoria: 200,
            dados_usuario: None,
            perfis: crate::Perfis::default(),
        }
    }

    /// Define o modo (`editor` ou `headless`).
    pub fn modo(mut self, modo: impl Into<String>) -> Self {
        self.modo = modo.into();
        self
    }
}

struct EstadoSessao {
    versao: Option<String>,
    pronta: bool,
    cliente: Option<String>,
    capacidades_cliente: Value,
    nivel_log: LogLevel,
    /// `None` = o padrão do servidor.
    perfis: Option<crate::Perfis>,
}

/// Uma conexão lógica com um cliente MCP (o processo stdio inteiro, ou um `Mcp-Session-Id`).
pub struct Session {
    id: String,
    transporte: &'static str,
    estado: Mutex<EstadoSessao>,
    saida: Mutex<Option<(u64, Outbound)>>,
    em_andamento: Mutex<BTreeMap<String, AbortHandle>>,
    ultimo_uso: Mutex<Instant>,
    /// Nome no histórico (`Claude`, ou o agente em processo).
    autor: String,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("transporte", &self.transporte)
            .field("versao", &self.versao())
            .finish_non_exhaustive()
    }
}

static PROXIMO_FLUXO: AtomicU64 = AtomicU64::new(1);

impl Session {
    fn new(transporte: &'static str, saida: Option<Outbound>, autor: &str) -> Self {
        Self {
            autor: autor.to_string(),
            id: novo_id_sessao(),
            transporte,
            estado: Mutex::new(EstadoSessao {
                versao: None,
                pronta: false,
                cliente: None,
                capacidades_cliente: Value::Null,
                nivel_log: LogLevel::Info,
                perfis: None,
            }),
            saida: Mutex::new(saida.map(|s| (0, s))),
            em_andamento: Mutex::new(BTreeMap::new()),
            ultimo_uso: Mutex::new(Instant::now()),
        }
    }

    /// Identificador da sessão (no HTTP, o valor de `Mcp-Session-Id`).
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Transporte (`stdio`, `http`...).
    pub fn transporte(&self) -> &str {
        self.transporte
    }

    /// Revisão negociada no `initialize`.
    pub fn versao(&self) -> Option<String> {
        self.estado.lock().versao.clone()
    }

    /// `true` depois do `initialize`.
    pub fn inicializada(&self) -> bool {
        self.estado.lock().versao.is_some()
    }

    /// `true` depois de `notifications/initialized`.
    pub fn pronta(&self) -> bool {
        self.estado.lock().pronta
    }

    /// Nome e versão do cliente.
    pub fn cliente(&self) -> Option<String> {
        self.estado.lock().cliente.clone()
    }

    /// Capacidades declaradas pelo cliente.
    pub fn capacidades_cliente(&self) -> Value {
        self.estado.lock().capacidades_cliente.clone()
    }

    /// Continua, num servidor novo, a conversa já inicializada de outro.
    pub(crate) fn continuar(&self, outra: &Session) {
        let de = outra.estado.lock();
        let mut para = self.estado.lock();
        para.versao = de.versao.clone();
        para.pronta = de.pronta;
        para.cliente = de.cliente.clone();
        para.capacidades_cliente = de.capacidades_cliente.clone();
        para.nivel_log = de.nivel_log;
        para.perfis = de.perfis.clone();
    }

    pub(crate) fn aceita_log(&self, nivel: LogLevel) -> bool {
        let estado = self.estado.lock();
        estado.versao.is_some() && nivel >= estado.nivel_log
    }

    /// Envia pela saída da sessão (stdio ou fluxo GET do HTTP). `false` se não houver saída.
    pub(crate) fn enviar(&self, msg: Value) -> bool {
        let mut saida = self.saida.lock();
        match saida.as_ref() {
            Some((_, canal)) => {
                if canal.send(msg).is_ok() {
                    true
                } else {
                    *saida = None;
                    false
                }
            }
            None => false,
        }
    }

    /// Abre o fluxo de notificações (GET do HTTP). `None` se já houver um aberto.
    pub(crate) fn abrir_fluxo(&self, canal: Outbound) -> Option<u64> {
        let mut saida = self.saida.lock();
        if let Some((_, atual)) = saida.as_ref()
            && !atual.is_closed()
        {
            return None;
        }
        let token = PROXIMO_FLUXO.fetch_add(1, Ordering::Relaxed);
        *saida = Some((token, canal));
        Some(token)
    }

    /// Fecha o fluxo `token`, se ainda for o atual.
    pub(crate) fn fechar_fluxo(&self, token: u64) {
        let mut saida = self.saida.lock();
        if saida.as_ref().is_some_and(|(t, _)| *t == token) {
            *saida = None;
        }
    }

    pub(crate) fn tem_fluxo(&self) -> bool {
        self.saida
            .lock()
            .as_ref()
            .is_some_and(|(_, c)| !c.is_closed())
    }

    pub(crate) fn tocar(&self) {
        *self.ultimo_uso.lock() = Instant::now();
    }

    fn ocioso_ha(&self) -> Duration {
        self.ultimo_uso.lock().elapsed()
    }

    fn registrar_tarefa(&self, chave: String, tarefa: AbortHandle) {
        self.em_andamento.lock().insert(chave, tarefa);
    }

    fn concluir_tarefa(&self, chave: &str) {
        self.em_andamento.lock().remove(chave);
    }

    fn cancelar(&self, chave: &str) -> bool {
        match self.em_andamento.lock().remove(chave) {
            Some(tarefa) => {
                tarefa.abort();
                true
            }
            None => false,
        }
    }

    fn encerrar(&self) {
        for (_, tarefa) in std::mem::take(&mut *self.em_andamento.lock()) {
            tarefa.abort();
        }
        *self.saida.lock() = None;
    }
}

struct Registro {
    provedores: Vec<(String, Vec<Arc<ToolDef>>)>,
}

impl Registro {
    fn buscar(&self, nome: &str) -> Option<Arc<ToolDef>> {
        self.provedores
            .iter()
            .flat_map(|(_, ts)| ts.iter())
            .find(|t| t.nome == nome)
            .cloned()
    }

    fn todas(&self) -> Vec<Arc<ToolDef>> {
        self.provedores
            .iter()
            .flat_map(|(_, ts)| ts.iter().cloned())
            .collect()
    }
}

struct Inner {
    config: McpConfig,
    sandbox: Arc<ProjectSandbox>,
    registro: RwLock<Registro>,
    permissoes: Arc<PermissionStore>,
    confirmacao: RwLock<Arc<dyn ConfirmHandler>>,
    historico: RwLock<Vec<Arc<dyn HistorySink>>>,
    recentes: Arc<RecentHistory>,
    sessoes: Mutex<BTreeMap<String, Arc<Session>>>,
    tarefas: crate::Tarefas,
    desfazer: crate::Desfazer,
    jogo: crate::JogoDoProjeto,
    trocar_projeto: RwLock<Option<TrocarProjeto>>,
    sucessor: Mutex<Option<McpServer>>,
}

/// Quem hospeda o servidor troca de projeto e devolve uma mensagem para o cliente.
pub type TrocarProjeto =
    Arc<dyn Fn(PathBuf) -> crate::BoxFuture<'static, Result<String, String>> + Send + Sync>;

/// Servidor MCP da Evengia. Barato de clonar (as cópias compartilham o estado).
#[derive(Clone)]
pub struct McpServer {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for McpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpServer")
            .field("projeto", &self.inner.sandbox.raiz_exibicao())
            .field("modo", &self.inner.config.modo)
            .finish_non_exhaustive()
    }
}

/// Referência fraca ao servidor (para provedores e ouvintes que não devem mantê-lo vivo).
#[derive(Clone)]
pub(crate) struct ServidorFraco(Weak<Inner>);

impl ServidorFraco {
    pub(crate) fn obter(&self) -> Option<McpServer> {
        self.0.upgrade().map(|inner| McpServer { inner })
    }
}

impl McpServer {
    /// Cria o servidor: abre a sandbox do projeto, carrega as permissões e registra as
    /// ferramentas internas (`mcp_permissoes`, `mcp_historico`) e, se configurado, as de arquivo.
    pub fn new(config: McpConfig) -> Result<Self, McpError> {
        let sandbox =
            ProjectSandbox::com_protegidos(&config.projeto, config.caminhos_protegidos.iter())?;
        let consentimento = match &config.dados_usuario {
            Some(p) => crate::Consentimento::em(p, sandbox.raiz()),
            None => crate::Consentimento::do_projeto(sandbox.raiz()),
        };
        let sandbox = Arc::new(match consentimento.arquivo().parent() {
            Some(p) => sandbox.sem_gravar_em(p),
            None => sandbox,
        });
        let permissoes = if config.permissoes_em_arquivo {
            PermissionStore::carregar(sandbox.raiz())
        } else {
            PermissionStore::em_memoria(sandbox.raiz(), PermissionConfig::default())
        };
        let permissoes = Arc::new(permissoes.com_consentimento(consentimento));
        let desfazer = crate::Desfazer::new(sandbox.clone());
        let recentes = Arc::new(RecentHistory::new(config.historico_em_memoria));
        let mut destinos: Vec<Arc<dyn HistorySink>> = vec![recentes.clone()];
        if config.historico_em_arquivo {
            destinos.push(Arc::new(FileHistorySink::new(
                FileHistorySink::caminho_no_projeto(sandbox.raiz()),
            )));
        }
        let ferramentas_de_arquivo = config.ferramentas_de_arquivo;
        let servidor = Self {
            inner: Arc::new(Inner {
                confirmacao: RwLock::new(Arc::new(HeadlessConfirm::new(permissoes.clone()))),
                config,
                sandbox,
                registro: RwLock::new(Registro {
                    provedores: Vec::new(),
                }),
                permissoes,
                historico: RwLock::new(destinos),
                recentes,
                sessoes: Mutex::new(BTreeMap::new()),
                tarefas: crate::Tarefas::default(),
                desfazer: desfazer.clone(),
                jogo: crate::JogoDoProjeto::default(),
                trocar_projeto: RwLock::new(None),
                sucessor: Mutex::new(None),
            }),
        };

        let fraco = servidor.fraco();
        servidor.inner.permissoes.ao_alterar(move |config| {
            if let Some(s) = fraco.obter() {
                s.log(
                    LogLevel::Notice,
                    "permissoes",
                    json!({
                        "mensagem": "as permissões do MCP foram alteradas",
                        "permissoes": config,
                    }),
                );
            }
        });

        servidor.adicionar_provedor(Arc::new(crate::tools::interno::ProvedorInterno::new(
            servidor.fraco(),
        )))?;
        if ferramentas_de_arquivo {
            servidor.adicionar_provedor(Arc::new(
                crate::tools::arquivos::FileToolsProvider::new(servidor.inner.sandbox.clone())
                    .com_desfazer(desfazer),
            ))?;
        }
        Ok(servidor)
    }

    pub(crate) fn fraco(&self) -> ServidorFraco {
        ServidorFraco(Arc::downgrade(&self.inner))
    }

    /// Registra um provedor (estilo construtor). Em caso de conflito de nomes o erro é
    /// registrado no log e o provedor é ignorado; use [`Self::adicionar_provedor`] para tratar.
    pub fn with_provider(self, provedor: impl ToolProvider + 'static) -> Self {
        if let Err(e) = self.adicionar_provedor(Arc::new(provedor)) {
            tracing::error!("provedor de ferramentas ignorado: {e}");
        }
        self
    }

    /// Troca quem decide as confirmações (o editor mostra um diálogo).
    pub fn with_confirm_handler(self, handler: Arc<dyn ConfirmHandler>) -> Self {
        self.definir_confirmacao(handler);
        self
    }

    /// Acrescenta um destino de histórico (o editor mostra as ações do Claude).
    pub fn with_history_sink(self, destino: Arc<dyn HistorySink>) -> Self {
        self.adicionar_historico(destino);
        self
    }

    /// Registra um provedor em tempo de execução e avisa os clientes (`tools/list_changed`).
    pub fn adicionar_provedor(&self, provedor: Arc<dyn ToolProvider>) -> Result<(), McpError> {
        let nome_provedor = provedor.nome().to_string();
        let ferramentas: Vec<Arc<ToolDef>> =
            provedor.ferramentas().into_iter().map(Arc::new).collect();
        {
            let mut registro = self.inner.registro.write();
            if registro.provedores.iter().any(|(n, _)| *n == nome_provedor) {
                return Err(McpError::ProvedorDuplicado(nome_provedor));
            }
            let mut vistos = std::collections::BTreeSet::new();
            for f in &ferramentas {
                if !nome_valido(&f.nome) {
                    return Err(McpError::NomeInvalido(f.nome.clone()));
                }
                if !vistos.insert(f.nome.clone()) {
                    return Err(McpError::FerramentaDuplicada {
                        nome: f.nome.clone(),
                        provedor: nome_provedor.clone(),
                        existente: nome_provedor.clone(),
                    });
                }
                if let Some((existente, _)) = registro
                    .provedores
                    .iter()
                    .find(|(_, ts)| ts.iter().any(|t| t.nome == f.nome))
                {
                    return Err(McpError::FerramentaDuplicada {
                        nome: f.nome.clone(),
                        provedor: nome_provedor.clone(),
                        existente: existente.clone(),
                    });
                }
            }
            registro.provedores.push((nome_provedor, ferramentas));
        }
        if let Some(fonte) = provedor.engine() {
            self.inner.desfazer.ligar_engine(fonte);
        }
        self.notificar_ferramentas_alteradas();
        Ok(())
    }

    /// Remove um provedor e avisa os clientes. `false` se não existia.
    pub fn remover_provedor(&self, nome: &str) -> bool {
        let removido = {
            let mut registro = self.inner.registro.write();
            let antes = registro.provedores.len();
            registro.provedores.retain(|(n, _)| n != nome);
            registro.provedores.len() != antes
        };
        if removido {
            self.notificar_ferramentas_alteradas();
        }
        removido
    }

    /// Troca quem decide as confirmações em tempo de execução.
    pub fn definir_confirmacao(&self, handler: Arc<dyn ConfirmHandler>) {
        *self.inner.confirmacao.write() = handler;
    }

    /// Acrescenta um destino de histórico em tempo de execução.
    pub fn adicionar_historico(&self, destino: Arc<dyn HistorySink>) {
        self.inner.historico.write().push(destino);
    }

    /// Configuração do servidor.
    pub fn config(&self) -> &McpConfig {
        &self.inner.config
    }

    /// Sandbox do projeto.
    pub fn sandbox(&self) -> &Arc<ProjectSandbox> {
        &self.inner.sandbox
    }

    /// Permissões vivas (o editor altera por aqui).
    pub fn permissoes(&self) -> &Arc<PermissionStore> {
        &self.inner.permissoes
    }

    /// Últimas `n` ações registradas.
    pub fn historico_recente(&self, n: usize) -> Vec<HistoryEntry> {
        self.inner.recentes.ultimas(n)
    }

    /// Ferramentas registradas, na ordem de registro.
    pub fn ferramentas(&self) -> Vec<ToolSummary> {
        let registro = self.inner.registro.read();
        registro
            .provedores
            .iter()
            .flat_map(|(provedor, ts)| {
                ts.iter().map(move |t| ToolSummary {
                    nome: t.nome.clone(),
                    grupo: t.grupo,
                    titulo: t.titulo.clone(),
                    provedor: provedor.clone(),
                    somente_leitura: t.eh_somente_leitura(),
                })
            })
            .collect()
    }

    /// Avalia a permissão de uma ferramenta agora (para o editor exibir).
    pub fn decisao(&self, ferramenta: &str) -> Option<Decisao> {
        let def = self.inner.registro.read().buscar(ferramenta)?;
        Some(self.inner.permissoes.avaliar(&def))
    }

    /// Envia uma mensagem de log a todas as sessões (`notifications/message`), respeitando o
    /// nível de cada uma, e também ao log local (stderr).
    pub fn log(&self, nivel: LogLevel, logger: &str, dados: Value) {
        match nivel {
            LogLevel::Debug => tracing::debug!(logger, "{dados}"),
            LogLevel::Info | LogLevel::Notice => tracing::info!(logger, "{dados}"),
            LogLevel::Warning => tracing::warn!(logger, "{dados}"),
            _ => tracing::error!(logger, "{dados}"),
        }
        let msg = jsonrpc::notificacao(
            "notifications/message",
            Some(json!({ "level": nivel.nome(), "logger": logger, "data": dados })),
        );
        for sessao in self.sessoes() {
            if sessao.aceita_log(nivel) {
                sessao.enviar(msg.clone());
            }
        }
    }

    /// Avisa as sessões prontas que a lista de ferramentas mudou.
    pub fn notificar_ferramentas_alteradas(&self) {
        let msg = jsonrpc::notificacao("notifications/tools/list_changed", None);
        for sessao in self.sessoes() {
            if sessao.pronta() {
                sessao.enviar(msg.clone());
            }
        }
    }

    /// Quantidade de sessões abertas.
    pub fn sessoes_ativas(&self) -> usize {
        self.inner.sessoes.lock().len()
    }

    /// Encerra uma sessão (cancela as chamadas em andamento e fecha o fluxo de notificações).
    pub fn encerrar_sessao(&self, id: &str) -> bool {
        let sessao = self.inner.sessoes.lock().remove(id);
        match sessao {
            Some(s) => {
                s.encerrar();
                true
            }
            None => false,
        }
    }

    /// Encerra todas as sessões (usado ao desligar o servidor HTTP).
    pub fn encerrar_todas_sessoes(&self) {
        let sessoes = std::mem::take(&mut *self.inner.sessoes.lock());
        for (_, s) in sessoes {
            s.encerrar();
        }
    }

    /// Encerra as sessões de um transporte (`http`, `stdio`).
    pub fn encerrar_sessoes_do_transporte(&self, transporte: &str) {
        let ids: Vec<String> = self
            .inner
            .sessoes
            .lock()
            .values()
            .filter(|s| s.transporte == transporte)
            .map(|s| s.id.clone())
            .collect();
        for id in ids {
            self.encerrar_sessao(&id);
        }
    }

    fn sessoes(&self) -> Vec<Arc<Session>> {
        self.inner.sessoes.lock().values().cloned().collect()
    }

    pub(crate) fn criar_sessao(
        &self,
        transporte: &'static str,
        saida: Option<Outbound>,
    ) -> Arc<Session> {
        let sessao = Arc::new(Session::new(transporte, saida, AUTOR_CLAUDE));
        self.inner
            .sessoes
            .lock()
            .insert(sessao.id.clone(), sessao.clone());
        sessao
    }

    /// Sessão de um cliente no próprio processo ([`crate::Catalogo`]), já pronta para uso.
    pub(crate) fn criar_sessao_interna(&self, autor: &str) -> Arc<Session> {
        let sessao = Arc::new(Session::new("processo", None, autor));
        {
            let mut e = sessao.estado.lock();
            e.versao = Some(VERSAO_REFERENCIA.to_string());
            e.pronta = true;
            e.cliente = Some(autor.to_string());
        }
        self.inner
            .sessoes
            .lock()
            .insert(sessao.id.clone(), sessao.clone());
        sessao
    }

    /// Definições completas das ferramentas registradas.
    pub(crate) fn definicoes(&self) -> Vec<Arc<ToolDef>> {
        self.inner.registro.read().todas()
    }

    /// Tarefas longas do servidor.
    pub fn tarefas(&self) -> &crate::Tarefas {
        &self.inner.tarefas
    }

    /// Desfazer das edições de arquivo (compartilhado com o editor).
    pub fn desfazer(&self) -> &crate::Desfazer {
        &self.inner.desfazer
    }

    /// Jogo aberto do projeto (compartilhado com o editor).
    pub fn jogo(&self) -> &crate::JogoDoProjeto {
        &self.inner.jogo
    }

    /// Define como `projeto_abrir` troca de projeto (o editor abre o outro projeto na janela).
    pub fn definir_troca_de_projeto(&self, f: TrocarProjeto) {
        *self.inner.trocar_projeto.write() = Some(f);
    }

    pub(crate) async fn abrir_projeto(&self, pasta: PathBuf) -> Result<String, ToolError> {
        let f = self.inner.trocar_projeto.read().clone().ok_or_else(|| {
            ToolError::new(
                "este servidor não troca de projeto; abra o outro no editor ou reinicie o `evengia-mcp` com `--projeto`",
            )
        })?;
        f(pasta).await.map_err(ToolError::new)
    }

    /// Servidor que assume a conexão stdio a partir da próxima mensagem.
    pub(crate) fn definir_sucessor(&self, novo: McpServer) {
        *self.inner.sucessor.lock() = Some(novo);
    }

    /// Há algo aqui que se perderia com o servidor: cena por salvar, jogo aberto ou tarefa em curso.
    pub(crate) fn em_uso(&self) -> bool {
        let engine = self.inner.desfazer.engine_aberta();
        engine.is_some_and(|h| h.painel().sujo)
            || self.inner.jogo.atual().is_some_and(|j| j.vivo())
            || self
                .inner
                .tarefas
                .listar()
                .iter()
                .any(|t| !t.fase.terminou())
    }

    pub(crate) fn tomar_sucessor(&self) -> Option<McpServer> {
        self.inner.sucessor.lock().take()
    }

    /// Modo autônomo, teto e livro de gastos do projeto. Só o usuário muda os dois primeiros.
    pub fn consentimento(&self) -> &crate::Consentimento {
        self.inner.permissoes.consentimento()
    }

    pub(crate) fn sessao(&self, id: &str) -> Option<Arc<Session>> {
        self.inner.sessoes.lock().get(id).cloned()
    }

    /// Remove sessões HTTP ociosas há mais de `limite` e sem fluxo de notificações aberto.
    pub(crate) fn varrer_sessoes(&self, limite: Duration) {
        let expiradas: Vec<String> = self
            .inner
            .sessoes
            .lock()
            .values()
            .filter(|s| s.transporte == "http" && !s.tem_fluxo() && s.ocioso_ha() > limite)
            .map(|s| s.id.clone())
            .collect();
        for id in expiradas {
            tracing::info!("sessão MCP {id} expirada por inatividade");
            self.encerrar_sessao(&id);
        }
    }

    /// Processa uma mensagem (ou lote) recebida numa sessão. Devolve a resposta, se houver.
    /// `relacionado` recebe as notificações ligadas a esta requisição (progresso, log).
    pub(crate) async fn processar(
        &self,
        sessao: &Arc<Session>,
        mensagem: Value,
        relacionado: Option<Outbound>,
    ) -> Option<Value> {
        sessao.tocar();
        match mensagem {
            Value::Array(itens) => {
                if itens.is_empty() {
                    return Some(jsonrpc::resposta_erro(
                        Value::Null,
                        &RpcError::requisicao_invalida("lote JSON-RPC vazio"),
                    ));
                }
                let versao = sessao.versao();
                if !versao.as_deref().is_some_and(aceita_lotes) {
                    let detalhe = match versao {
                        Some(v) => format!(
                            "lotes JSON-RPC não são aceitos na revisão {v} do MCP (só até 2025-03-26)"
                        ),
                        None => "lotes JSON-RPC só são aceitos depois do `initialize`, e só até a revisão 2025-03-26".to_string(),
                    };
                    return Some(jsonrpc::resposta_erro(
                        Value::Null,
                        &RpcError::requisicao_invalida(detalhe),
                    ));
                }
                let mut respostas = Vec::new();
                for item in itens {
                    if jsonrpc::eh_initialize(&item) {
                        let id = item.get("id").cloned().unwrap_or(Value::Null);
                        respostas.push(jsonrpc::resposta_erro(
                            id,
                            &RpcError::requisicao_invalida(
                                "`initialize` não pode fazer parte de um lote",
                            ),
                        ));
                        continue;
                    }
                    if let Some(r) = self.processar_um(sessao, item, relacionado.clone()).await {
                        respostas.push(r);
                    }
                }
                (!respostas.is_empty()).then_some(Value::Array(respostas))
            }
            unica => self.processar_um(sessao, unica, relacionado).await,
        }
    }

    async fn processar_um(
        &self,
        sessao: &Arc<Session>,
        mensagem: Value,
        relacionado: Option<Outbound>,
    ) -> Option<Value> {
        match jsonrpc::classificar(&mensagem) {
            Mensagem::Invalida { id, erro } => Some(jsonrpc::resposta_erro(id, &erro)),
            Mensagem::Resposta => {
                tracing::debug!("resposta do cliente ignorada: {mensagem}");
                None
            }
            Mensagem::Notificacao { metodo, params } => {
                self.notificacao(sessao, &metodo, params);
                None
            }
            Mensagem::Requisicao { id, metodo, params } => {
                if metodo == "initialize" {
                    return Some(match self.inicializar(sessao, params) {
                        Ok(r) => jsonrpc::resposta(id, r),
                        Err(e) => jsonrpc::resposta_erro(id, &e),
                    });
                }
                if metodo == "ping" {
                    return Some(jsonrpc::resposta(id, json!({})));
                }
                if !sessao.inicializada() {
                    return Some(jsonrpc::resposta_erro(
                        id,
                        &RpcError::requisicao_invalida(
                            "a sessão ainda não foi inicializada: envie `initialize` primeiro",
                        ),
                    ));
                }
                // Cada requisição roda numa tarefa própria: pode ser cancelada
                // (`notifications/cancelled`) e um pânico vira erro interno, não queda.
                let chave = id.to_string();
                let servidor = self.clone();
                let s = sessao.clone();
                let id_tarefa = id.clone();
                let nome_metodo = metodo.clone();
                let tarefa = tokio::spawn(async move {
                    servidor
                        .despachar(&s, id_tarefa, &nome_metodo, params, relacionado)
                        .await
                });
                sessao.registrar_tarefa(chave.clone(), tarefa.abort_handle());
                let resultado = tarefa.await;
                sessao.concluir_tarefa(&chave);
                match resultado {
                    Ok(resposta) => Some(resposta),
                    Err(e) if e.is_cancelled() => None,
                    Err(_) => Some(jsonrpc::resposta_erro(
                        id,
                        &RpcError::interno(format!("falha interna ao processar `{metodo}`")),
                    )),
                }
            }
        }
    }

    fn notificacao(&self, sessao: &Arc<Session>, metodo: &str, params: Option<Value>) {
        match metodo {
            "notifications/initialized" => {
                sessao.estado.lock().pronta = true;
                tracing::info!(
                    "sessão MCP {} pronta ({}, cliente {})",
                    sessao.id,
                    sessao.transporte,
                    sessao.cliente().unwrap_or_else(|| "desconhecido".into())
                );
            }
            "notifications/cancelled" => {
                if let Some(id) = params.as_ref().and_then(|p| p.get("requestId"))
                    && sessao.cancelar(&id.to_string())
                {
                    tracing::info!("requisição {id} cancelada pelo cliente");
                }
            }
            outro => tracing::debug!("notificação ignorada: {outro}"),
        }
    }

    fn inicializar(&self, sessao: &Arc<Session>, params: Option<Value>) -> Result<Value, RpcError> {
        let Some(Value::Object(params)) = params else {
            return Err(RpcError::parametros_invalidos(
                "`initialize` precisa de parâmetros (objeto com `protocolVersion`)",
            ));
        };
        let Some(pedida) = params.get("protocolVersion").and_then(Value::as_str) else {
            return Err(RpcError::parametros_invalidos(
                "falta `protocolVersion` (texto) nos parâmetros do `initialize`",
            ));
        };
        let versao = negociar_versao(pedida);
        let cliente = params.get("clientInfo").map(|c| {
            let nome = c.get("name").and_then(Value::as_str).unwrap_or("?");
            match c.get("version").and_then(Value::as_str) {
                Some(v) => format!("{nome} {v}"),
                None => nome.to_string(),
            }
        });
        {
            let mut estado = sessao.estado.lock();
            if estado.versao.is_some() {
                return Err(RpcError::requisicao_invalida(
                    "a sessão já foi inicializada",
                ));
            }
            estado.versao = Some(versao.to_string());
            estado.cliente = cliente.clone();
            estado.perfis = crate::Perfis::do_initialize(&params);
            estado.capacidades_cliente = params.get("capabilities").cloned().unwrap_or(json!({}));
        }
        tracing::info!(
            "initialize: cliente {}, revisão pedida {pedida}, negociada {versao}",
            cliente.as_deref().unwrap_or("desconhecido")
        );
        let config = &self.inner.config;
        let mut info = json!({ "name": config.nome, "version": config.versao });
        if tem_conteudo_estruturado(versao) {
            info["title"] = json!(config.titulo);
        }
        let instrucoes = config
            .instrucoes
            .clone()
            .unwrap_or_else(|| self.instrucoes_padrao());
        Ok(json!({
            "protocolVersion": versao,
            "capabilities": {
                "tools": { "listChanged": true },
                "logging": {},
            },
            "serverInfo": info,
            "instructions": instrucoes,
        }))
    }

    fn instrucoes_padrao(&self) -> String {
        let config = &self.inner.config;
        format!(
            "Evengia: engine de jogos com simulação de materiais, corpos e clima (modo: {modo}). Projeto: {raiz}.\n\
Comece por `guia` (sem argumentos): fluxo de criação, convenções e referências de formatos, regras e C#. Não adivinhe um campo: `guia` com `busca`.\n\
Fluxo: `projeto_info` → `projeto_criar` com um modelo → cena, materiais, prefabs, `ui_escrever`, C# por `arquivo_escrever` → `projeto_validar`, `scripts_validar` → `cena_salvar` → `jogo_abrir`, `jogo_entrada`, `jogo_print`, `jogo_erros`, `jogo_desempenho` → `jogo_roteiro` que vence e que perde → `jogo_exportar`.\n\
- Olhe o resultado: `print` mostra a cena, `jogo_print` o jogo com HUD.\n\
- Personagens, plantas, casas e luzes prontos: `kit_listar`. Assets novos: `asset_*` (motor-llm) e `blender_*`. Tarefas longas devolvem um id: `tarefa_estado` acompanha, `tarefa_cancelar` para.\n\
- Metros, quilos, segundos, °C; Y para cima; a frente é -Z. Caminhos relativos ao projeto, com `/`. `.evengia/`, `.claude/`, `.git/` e `.mcp.json` não são alterados.\n\
- Ferramenta recusada por permissão: repasse a mensagem ao usuário e não contorne. Modo autônomo e teto de gasto são dele.\n\
- Tudo o que você muda entra no desfazer como \"claude\".",
            modo = config.modo,
            raiz = self.inner.sandbox.raiz_exibicao(),
        )
    }

    async fn despachar(
        &self,
        sessao: &Arc<Session>,
        id: Value,
        metodo: &str,
        params: Option<Value>,
        relacionado: Option<Outbound>,
    ) -> Value {
        let resultado = match metodo {
            "tools/list" => self.listar(sessao, params),
            "tools/call" => self.chamar(sessao, params, relacionado).await,
            "logging/setLevel" => self.definir_nivel(sessao, params),
            outro => Err(RpcError::metodo_nao_encontrado(outro)),
        };
        match resultado {
            Ok(r) => jsonrpc::resposta(id, r),
            Err(e) => jsonrpc::resposta_erro(id, &e),
        }
    }

    fn definir_nivel(
        &self,
        sessao: &Arc<Session>,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let nome = params
            .as_ref()
            .and_then(|p| p.get("level"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::parametros_invalidos("falta `level` (texto)"))?;
        let nivel = LogLevel::de_nome(nome).ok_or_else(|| {
            RpcError::parametros_invalidos(format!(
                "nível de log desconhecido: `{nome}` (use debug, info, notice, warning, error, critical, alert ou emergency)"
            ))
        })?;
        sessao.estado.lock().nivel_log = nivel;
        Ok(json!({}))
    }

    fn listar(&self, sessao: &Arc<Session>, params: Option<Value>) -> Result<Value, RpcError> {
        let versao = sessao.versao().unwrap_or_else(|| VERSAO_REFERENCIA.into());
        let inicio = match params.as_ref().and_then(|p| p.get("cursor")) {
            None | Some(Value::Null) => 0,
            Some(Value::String(c)) => decodificar_cursor(c)
                .ok_or_else(|| RpcError::parametros_invalidos("cursor de paginação inválido"))?,
            Some(_) => {
                return Err(RpcError::parametros_invalidos(
                    "o cursor de paginação deve ser texto",
                ));
            }
        };
        let perfis = sessao.estado.lock().perfis.clone();
        let perfis = perfis.as_ref().unwrap_or(&self.inner.config.perfis);
        let mut todas = self.inner.registro.read().todas();
        todas.retain(|t| perfis.levam(t));
        if inicio > todas.len() {
            return Err(RpcError::parametros_invalidos(
                "cursor de paginação inválido (a lista mudou?)",
            ));
        }
        let fim = (inicio + self.inner.config.itens_por_pagina.max(1)).min(todas.len());
        let ferramentas: Vec<Value> = todas[inicio..fim]
            .iter()
            .map(|t| ferramenta_json(t, &versao))
            .collect();
        let mut resultado = json!({ "tools": ferramentas });
        if fim < todas.len() {
            resultado["nextCursor"] = json!(codificar_cursor(fim));
        }
        Ok(resultado)
    }

    async fn chamar(
        &self,
        sessao: &Arc<Session>,
        params: Option<Value>,
        relacionado: Option<Outbound>,
    ) -> Result<Value, RpcError> {
        let Some(Value::Object(params)) = params else {
            return Err(RpcError::parametros_invalidos(
                "`tools/call` precisa de parâmetros (objeto com `name`)",
            ));
        };
        let nome = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::parametros_invalidos("falta `name` (texto)"))?
            .to_string();
        let argumentos = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v @ Value::Object(_)) => v.clone(),
            // há modelos que mandam o objeto como texto
            Some(Value::String(s)) if serde_json::from_str::<Map<String, Value>>(s).is_ok() => {
                serde_json::from_str(s).unwrap_or_else(|_| json!({}))
            }
            Some(_) => {
                return Err(RpcError::parametros_invalidos(
                    "`arguments` deve ser um objeto",
                ));
            }
        };
        // a intermediária dos perfis vira a própria chamada: permissão, histórico e esquema são os da outra
        let (nome, argumentos) = if nome == crate::perfis::USAR {
            let Some(alvo) = argumentos.get("nome").and_then(Value::as_str) else {
                return Err(RpcError::parametros_invalidos(
                    "falta `nome`: a ferramenta a chamar (veja `guia` com `topico: \"ferramentas\"`)",
                ));
            };
            let args = match argumentos.get("argumentos") {
                None | Some(Value::Null) => json!({}),
                Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!(s)),
                Some(v) => v.clone(),
            };
            (alvo.to_string(), args)
        } else {
            (nome, argumentos)
        };
        let progress_token = params
            .get("_meta")
            .and_then(|m| m.get("progressToken"))
            .filter(|t| t.is_string() || t.is_number())
            .cloned();
        let ferramenta = self.inner.registro.read().buscar(&nome).ok_or_else(|| {
            RpcError::parametros_invalidos(format!(
                "ferramenta desconhecida: `{nome}` (use `tools/list`)"
            ))
        })?;
        let versao = sessao.versao().unwrap_or_else(|| VERSAO_REFERENCIA.into());
        let cliente = sessao.cliente().unwrap_or_default();
        let r = self
            .executar(sessao, ferramenta, argumentos, relacionado, progress_token)
            .await;
        Ok(match r {
            Ok(s) => resultado_ferramenta(s, false, &versao, &cliente),
            Err(e) => resultado_ferramenta(ToolOutput::texto(e.mensagem), true, &versao, &cliente),
        })
    }

    /// Executa uma ferramenta: permissão, confirmação, esquema, manipulador e histórico. É o
    /// único caminho, para clientes MCP e para o agente em processo.
    pub(crate) async fn executar(
        &self,
        sessao: &Arc<Session>,
        ferramenta: Arc<ToolDef>,
        mut argumentos: Value,
        relacionado: Option<Outbound>,
        progress_token: Option<Value>,
    ) -> ToolResult {
        let nome = ferramenta.nome.clone();
        schema::acomodar(&ferramenta.input_schema, &mut argumentos);
        let mut registro = RegistroPendente::new(self, sessao, &ferramenta, &argumentos);
        let mut dispensada = false;
        let mut por_que_pergunta = None;
        let mut trocas = Vec::new();
        let (saida, resultado) = 'chamada: {
            let risco = ferramenta.risco.map_or(Risco::Nenhum, |f| f(&argumentos));
            let mut decisao = risco.aplicar(
                self.inner.permissoes.avaliar(&ferramenta),
                self.consentimento().autonomo(),
            );
            let erros = schema::validar(&ferramenta.input_schema, &argumentos);
            // antes de pedir confirmação: ninguém precisa aprovar uma chamada que não vai dar certo
            if !erros.is_empty() && !matches!(decisao, Decisao::Bloquear(_)) {
                let mut mensagem = format!(
                    "Argumentos inválidos para `{nome}`:\n- {}",
                    erros.join("\n- ")
                );
                if let Some(e) = crate::exemplos::exemplo(&nome) {
                    mensagem.push_str(&format!("\nExemplo que funciona: {e}"));
                }
                break 'chamada (
                    Err(ToolError::new(mensagem.clone())),
                    ResultadoAcao::Erro { mensagem },
                );
            }
            // o primeiro projeto numa pasta vazia. Só no lugar da pergunta do grupo: bloqueio e somente leitura já
            // decidiram, e quem escreveu uma regra para esta ferramenta quer ser perguntado
            if nome == crate::engine::PROJETO_CRIAR
                && matches!(decisao, Decisao::Confirmar(_))
                && matches!(
                    self.inner.permissoes.config().ferramentas.get(&nome),
                    None | Some(Permissao::Permitir)
                )
                && self.inner.permissoes.caminho().is_some()
            {
                match crate::criacao_livre::avaliar(
                    self.inner.sandbox.raiz(),
                    &argumentos,
                    &crate::criacao_livre::PastasDoSistema::atuais(),
                ) {
                    Veredito::NaoSeAplica => {}
                    Veredito::Livre(_) => dispensada = true,
                    // sem a exceção, vale a pergunta de sempre: quem confirma ainda pode permitir
                    Veredito::Recusa(motivo) => por_que_pergunta = Some(motivo),
                }
            }
            // trocar o que a pessoa fez por um modelo pergunta sempre, e a pergunta diz o que sai
            if nome == crate::engine::PROJETO_CRIAR && !matches!(decisao, Decisao::Bloquear(_)) {
                let (sandbox, args) = (self.inner.sandbox.clone(), argumentos.clone());
                let desfazer = self.inner.desfazer.clone();
                let previa = tokio::task::spawn_blocking(move || {
                    let v = crate::troca::previa(&sandbox, &args)?;
                    crate::troca::cena_por_salvar(&desfazer, &v)?;
                    Ok(v)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                match previa {
                    Ok(v) => trocas = v,
                    Err(mensagem) => {
                        break 'chamada (
                            Err(ToolError::new(mensagem.clone())),
                            ResultadoAcao::Erro { mensagem },
                        );
                    }
                }
                if !trocas.is_empty() {
                    dispensada = false;
                    decisao = Decisao::Confirmar(OrigemRegra::TrocaArquivos);
                    por_que_pergunta = Some(format!(
                        "Arquivos que seriam trocados ({}): {}.",
                        trocas.len(),
                        crate::troca::listar(&trocas)
                    ));
                }
            }
            match decisao {
                Decisao::Permitir => {}
                Decisao::Confirmar(_) if dispensada => {}
                Decisao::Bloquear(origem) => {
                    let motivo = mensagem_bloqueio(
                        &ferramenta,
                        &origem,
                        &self.inner.permissoes.descricao_arquivo(),
                    );
                    break 'chamada (
                        Err(ToolError::recusa(motivo.clone())),
                        ResultadoAcao::Recusado { motivo },
                    );
                }
                Decisao::Confirmar(origem) => {
                    let handler = self.inner.confirmacao.read().clone();
                    let pedido = ConfirmRequest {
                        ferramenta: ferramenta.nome.clone(),
                        titulo: ferramenta.titulo.clone(),
                        grupo: ferramenta.grupo,
                        resumo_argumentos: registro.resumo.clone(),
                        argumentos: argumentos.clone(),
                        origem,
                        sessao: sessao.id.clone(),
                        cliente: crate::permissions::nome_do_cliente(
                            sessao.estado.lock().cliente.as_deref(),
                        ),
                        descricao: if trocas.is_empty() {
                            crate::permissions::primeira_frase(&ferramenta.descricao)
                        } else {
                            format!(
                                "Troca {} arquivo(s) deste projeto pelos de um modelo de jogo: {}. Antes, guarda uma cópia deles em .evengia/desfazer/copias.",
                                trocas.len(),
                                crate::troca::listar(&trocas)
                            )
                        },
                        arquivos: trocas.clone(),
                    };
                    if let ConfirmDecision::Recusar { motivo } = handler.confirmar(pedido).await {
                        let motivo = match por_que_pergunta {
                            Some(p) => format!("{p}\n{motivo}"),
                            None => motivo,
                        };
                        break 'chamada (
                            Err(ToolError::recusa(motivo.clone())),
                            ResultadoAcao::Recusado { motivo },
                        );
                    }
                }
            }
            let contexto = ToolContext {
                servidor: self.clone(),
                sessao: sessao.clone(),
                relacionado,
                progress_token,
                ferramenta: nome.clone(),
                dispensada,
                trocas,
            };
            let tarefa = tokio::spawn((ferramenta.handler)(argumentos.clone(), contexto));
            let _abortar = AbortarAoSoltar(tarefa.abort_handle());
            match tarefa.await {
                Ok(Ok(saida)) => (Ok(saida), ResultadoAcao::Sucesso),
                Ok(Err(e)) if e.recusa => (
                    Err(e.clone()),
                    ResultadoAcao::Recusado { motivo: e.mensagem },
                ),
                Ok(Err(e)) => (
                    Err(e.clone()),
                    ResultadoAcao::Erro {
                        mensagem: e.mensagem,
                    },
                ),
                Err(e) => {
                    let mensagem = if e.is_panic() {
                        format!(
                            "erro interno na ferramenta `{nome}` (pânico); veja o log do servidor"
                        )
                    } else {
                        format!("a execução de `{nome}` foi cancelada")
                    };
                    (
                        Err(ToolError::new(mensagem.clone())),
                        ResultadoAcao::Erro { mensagem },
                    )
                }
            }
        };
        registro.concluir(resultado);
        saida
    }

    fn registrar_historico(&self, entrada: HistoryEntry) {
        tracing::info!("histórico: {}", entrada.linha_legivel());
        let destinos = self.inner.historico.read().clone();
        for destino in destinos {
            destino.registrar(&entrada);
        }
    }
}

/// Garante a entrada no histórico mesmo se a chamada for cancelada no meio.
struct RegistroPendente {
    servidor: McpServer,
    entrada: Option<HistoryEntry>,
    inicio: Instant,
    resumo: String,
}

impl RegistroPendente {
    fn new(servidor: &McpServer, sessao: &Session, ferramenta: &ToolDef, args: &Value) -> Self {
        let agora = unix_ms(SystemTime::now());
        let resumo = resumir_argumentos(args);
        Self {
            servidor: servidor.clone(),
            entrada: Some(HistoryEntry {
                autor: sessao.autor.clone(),
                ferramenta: ferramenta.nome.clone(),
                grupo: ferramenta.grupo,
                resumo_argumentos: resumo.clone(),
                resultado: ResultadoAcao::Erro {
                    mensagem: "chamada cancelada pelo cliente".into(),
                },
                horario: iso_utc(agora),
                horario_unix_ms: agora,
                duracao_ms: 0.0,
                sessao: sessao.id.clone(),
                cliente: sessao.cliente(),
            }),
            inicio: Instant::now(),
            resumo,
        }
    }

    fn concluir(&mut self, resultado: ResultadoAcao) {
        if let Some(e) = self.entrada.as_mut() {
            e.resultado = resultado;
        }
    }
}

impl Drop for RegistroPendente {
    fn drop(&mut self) {
        if let Some(mut entrada) = self.entrada.take() {
            entrada.duracao_ms = self.inicio.elapsed().as_secs_f64() * 1000.0;
            self.servidor.registrar_historico(entrada);
        }
    }
}

struct AbortarAoSoltar(AbortHandle);

impl Drop for AbortarAoSoltar {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Nomes aceitos pelo MCP: 1 a 128 caracteres entre letras ASCII, dígitos, `_`, `-` e `.`.
fn nome_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome.len() <= 128
        && nome
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn codificar_cursor(posicao: usize) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!("evengia:{posicao}"))
}

fn decodificar_cursor(cursor: &str) -> Option<usize> {
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(cursor)
        .ok()?;
    String::from_utf8(bytes)
        .ok()?
        .strip_prefix("evengia:")?
        .parse()
        .ok()
}

/// Definição de ferramenta como vai no `tools/list`, conforme a revisão da sessão.
fn ferramenta_json(t: &ToolDef, versao: &str) -> Value {
    let mut o = Map::new();
    o.insert("name".into(), json!(t.nome));
    o.insert("description".into(), json!(t.descricao));
    o.insert("inputSchema".into(), crate::exemplos::esquema(t));
    o.insert(
        "annotations".into(),
        serde_json::to_value(&t.annotations).unwrap_or_else(|_| json!({})),
    );
    if tem_conteudo_estruturado(versao) {
        o.insert("title".into(), json!(t.titulo));
        if let Some(s) = &t.output_schema {
            o.insert("outputSchema".into(), s.clone());
        }
        o.insert(
            "_meta".into(),
            json!({ "evengia/grupo": t.grupo.chave(), "evengia/grupoNome": t.grupo.nome_exibicao() }),
        );
    }
    Value::Object(o)
}

/// Resultado de `tools/call` conforme a revisão da sessão e o que o cliente aguenta.
fn resultado_ferramenta(saida: ToolOutput, erro: bool, versao: &str, cliente: &str) -> Value {
    let mut conteudo = crate::imagem::para_o_cliente(saida.conteudo);
    let mut estruturado = saida.estruturado;
    // há clientes que, com `structuredContent`, só mostram ele ao modelo: a imagem sumiria
    if conteudo.iter().any(|c| matches!(c, Content::Image { .. }))
        && let Some(v) = estruturado.take()
    {
        // quando o texto já traz os dados em JSON, repetir só pesa
        let ja_tem = conteudo.iter().any(
            |c| matches!(c, Content::Text { text } if text.lines().any(|l| l.starts_with('{'))),
        );
        if !ja_tem {
            conteudo.push(Content::texto(v.to_string()));
        }
    }
    let limite = limite_de_texto(cliente);
    cortar_texto(&mut conteudo, limite);
    if estruturado
        .as_ref()
        .is_some_and(|v| v.to_string().len() > limite)
    {
        estruturado = None;
    }
    let mut o = Map::new();
    o.insert(
        "content".into(),
        serde_json::to_value(conteudo).unwrap_or_else(|_| json!([])),
    );
    if let Some(estruturado) = estruturado
        && tem_conteudo_estruturado(versao)
    {
        let objeto = if estruturado.is_object() {
            estruturado
        } else {
            json!({ "valor": estruturado })
        };
        o.insert("structuredContent".into(), objeto);
    }
    o.insert("isError".into(), json!(erro));
    Value::Object(o)
}

/// Bytes de texto que o cliente mostra ao modelo sem cortar. O Grok corta em 20 mil bytes; o Claude
/// Code passa para arquivo o que vai além de 50 mil caracteres.
fn limite_de_texto(cliente: &str) -> usize {
    if cliente.to_lowercase().contains("grok") {
        18_000
    } else {
        45_000
    }
}

/// Corta o texto que passa de `limite`, dizendo que cortou: um corte do cliente seria mudo.
fn cortar_texto(conteudo: &mut [Content], limite: usize) {
    let mut resta = limite;
    for c in conteudo {
        let Content::Text { text } = c else { continue };
        if text.len() > resta {
            let mut fim = resta;
            while !text.is_char_boundary(fim) {
                fim -= 1;
            }
            let total = text.len();
            text.truncate(fim);
            text.push_str(&format!(
                "\n(cortado: {fim} de {total} bytes. Peça menos de uma vez: filtre, use `limite` ou leia por partes.)"
            ));
        }
        resta = resta.saturating_sub(text.len());
    }
}
