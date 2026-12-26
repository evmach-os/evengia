//! Ferramentas MCP: grupos de permissão, definição, resultado, contexto de execução e provedores.

use std::fmt;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::permissions::{Permissao, Risco};
use crate::protocol::LogLevel;
use crate::sandbox::{ProjectSandbox, SandboxError};
use crate::server::Session;

/// Futuro encaixotado e `Send`, usado pelos manipuladores e pelas traits de extensão.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Canal de saída de mensagens JSON-RPC para o cliente.
pub(crate) type Outbound = tokio::sync::mpsc::UnboundedSender<Value>;

/// Grupo de permissão de uma ferramenta (o editor libera ou bloqueia por grupo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolGroup {
    /// Consultar estado, entidades, cena, logs.
    Leitura,
    /// Prints e imagens.
    Visao,
    /// Gerar e editar formas, materiais e corpos.
    Modelagem,
    /// Montar e alterar a cena (compositor).
    Cena,
    /// Regras de jogo, variáveis, objetivos.
    Jogo,
    /// Criar, ler e editar arquivos do projeto.
    Codigo,
    /// Rodar e controlar a simulação e o jogo.
    Execucao,
    /// Build, formatação, lint e validação de esquema.
    Validacao,
    /// Construção por IA, eras, empacotamento e projeto.
    IaProjeto,
}

impl ToolGroup {
    /// Todos os grupos, na ordem de exibição.
    pub const TODOS: [ToolGroup; 9] = [
        ToolGroup::Leitura,
        ToolGroup::Visao,
        ToolGroup::Modelagem,
        ToolGroup::Cena,
        ToolGroup::Jogo,
        ToolGroup::Codigo,
        ToolGroup::Execucao,
        ToolGroup::Validacao,
        ToolGroup::IaProjeto,
    ];

    /// Nome de exibição em português ("Código e arquivos", "IA e projeto"...).
    pub fn nome_exibicao(self) -> &'static str {
        match self {
            ToolGroup::Leitura => "Leitura",
            ToolGroup::Visao => "Visão",
            ToolGroup::Modelagem => "Modelagem",
            ToolGroup::Cena => "Cena",
            ToolGroup::Jogo => "Jogo",
            ToolGroup::Codigo => "Código e arquivos",
            ToolGroup::Execucao => "Execução",
            ToolGroup::Validacao => "Validação",
            ToolGroup::IaProjeto => "IA e projeto",
        }
    }

    /// Chave estável usada no arquivo de permissões (`leitura`, `ia_projeto`...).
    pub fn chave(self) -> &'static str {
        match self {
            ToolGroup::Leitura => "leitura",
            ToolGroup::Visao => "visao",
            ToolGroup::Modelagem => "modelagem",
            ToolGroup::Cena => "cena",
            ToolGroup::Jogo => "jogo",
            ToolGroup::Codigo => "codigo",
            ToolGroup::Execucao => "execucao",
            ToolGroup::Validacao => "validacao",
            ToolGroup::IaProjeto => "ia_projeto",
        }
    }

    /// Interpreta a chave do arquivo de permissões.
    pub fn de_chave(chave: &str) -> Option<Self> {
        Self::TODOS.into_iter().find(|g| g.chave() == chave)
    }

    /// Grupos que passam no modo somente leitura: Leitura, Visão e Validação.
    pub fn passa_em_somente_leitura(self) -> bool {
        matches!(
            self,
            ToolGroup::Leitura | ToolGroup::Visao | ToolGroup::Validacao
        )
    }
}

impl fmt::Display for ToolGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.nome_exibicao())
    }
}

/// Dicas de comportamento da ferramenta (`annotations` do MCP). Campos `None` não são enviados.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    /// Título para exibição (repetido aqui para clientes da revisão 2025-03-26).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// A ferramenta não altera nada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
    /// A ferramenta pode apagar ou sobrescrever dados.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    /// Repetir com os mesmos argumentos não muda mais nada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    /// A ferramenta fala com o mundo externo (rede etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_world_hint: Option<bool>,
}

/// Bloco de conteúdo de um resultado de ferramenta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Content {
    /// Texto.
    Text {
        /// O texto.
        text: String,
    },
    /// Imagem em base64.
    Image {
        /// Bytes da imagem em base64.
        data: String,
        /// Tipo MIME (`image/png`).
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

impl Content {
    /// Bloco de texto.
    pub fn texto(texto: impl Into<String>) -> Self {
        Content::Text { text: texto.into() }
    }

    /// Bloco de imagem a partir dos bytes (codifica em base64).
    pub fn imagem(bytes: &[u8], mime_type: impl Into<String>) -> Self {
        Content::Image {
            data: base64::engine::general_purpose::STANDARD.encode(bytes),
            mime_type: mime_type.into(),
        }
    }

    /// Bloco de imagem PNG.
    pub fn png(bytes: &[u8]) -> Self {
        Self::imagem(bytes, "image/png")
    }
}

/// Resultado bem-sucedido de uma ferramenta.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolOutput {
    /// Blocos de conteúdo (texto, imagem).
    pub conteudo: Vec<Content>,
    /// Resultado estruturado (`structuredContent`, revisão 2025-06-18 em diante).
    pub estruturado: Option<Value>,
}

impl ToolOutput {
    /// Só texto.
    pub fn texto(texto: impl Into<String>) -> Self {
        Self {
            conteudo: vec![Content::texto(texto)],
            estruturado: None,
        }
    }

    /// Texto legível mais o resultado estruturado.
    pub fn texto_e_json(texto: impl Into<String>, estruturado: Value) -> Self {
        Self {
            conteudo: vec![Content::texto(texto)],
            estruturado: Some(estruturado),
        }
    }

    /// Resultado estruturado, também serializado em texto (compatibilidade com clientes antigos).
    pub fn json(estruturado: Value) -> Self {
        let texto = serde_json::to_string_pretty(&estruturado).unwrap_or_default();
        Self::texto_e_json(texto, estruturado)
    }

    /// Imagem PNG com uma legenda opcional.
    pub fn png(bytes: &[u8], legenda: Option<String>) -> Self {
        let mut conteudo = Vec::new();
        if let Some(l) = legenda {
            conteudo.push(Content::texto(l));
        }
        conteudo.push(Content::png(bytes));
        Self {
            conteudo,
            estruturado: None,
        }
    }

    /// Acrescenta um bloco de conteúdo.
    pub fn com(mut self, bloco: Content) -> Self {
        self.conteudo.push(bloco);
        self
    }
}

/// Erro de execução da ferramenta: vira um resultado com `isError: true`, que o Claude lê e
/// pode corrigir (diferente de um erro de protocolo).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolError {
    /// Mensagem para o Claude.
    pub mensagem: String,
    /// `true` se foi uma recusa por regra de segurança (fora do projeto, área protegida); no
    /// histórico aparece como "recusado", e não como "erro".
    pub recusa: bool,
}

impl ToolError {
    /// Cria o erro com a mensagem.
    pub fn new(mensagem: impl Into<String>) -> Self {
        Self {
            mensagem: mensagem.into(),
            recusa: false,
        }
    }

    /// Cria uma recusa por regra de segurança.
    pub fn recusa(mensagem: impl Into<String>) -> Self {
        Self {
            mensagem: mensagem.into(),
            recusa: true,
        }
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.mensagem)
    }
}

impl std::error::Error for ToolError {}

impl From<SandboxError> for ToolError {
    fn from(e: SandboxError) -> Self {
        match e {
            SandboxError::ForaDoProjeto { .. } | SandboxError::Protegido { .. } => {
                Self::recusa(e.to_string())
            }
            outro => Self::new(outro.to_string()),
        }
    }
}

impl From<String> for ToolError {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

impl From<&str> for ToolError {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

/// Resultado de um manipulador de ferramenta.
pub type ToolResult = Result<ToolOutput, ToolError>;

/// Manipulador assíncrono: recebe os argumentos (já validados contra o esquema) e o contexto.
pub type ToolHandler =
    Arc<dyn Fn(Value, ToolContext) -> BoxFuture<'static, ToolResult> + Send + Sync>;

/// Definição de uma ferramenta MCP.
#[derive(Clone)]
pub struct ToolDef {
    /// Nome (`arquivo_ler`); único no servidor.
    pub nome: String,
    /// Grupo de permissão.
    pub grupo: ToolGroup,
    /// Título para exibição.
    pub titulo: String,
    /// Descrição para o Claude (o que faz, quando usar).
    pub descricao: String,
    /// JSON Schema dos argumentos (objeto).
    pub input_schema: Value,
    /// JSON Schema do resultado estruturado, se houver.
    pub output_schema: Option<Value>,
    /// Dicas de comportamento.
    pub annotations: ToolAnnotations,
    /// Permissão mínima própria da ferramenta (ex.: `arquivo_remover` pede confirmação mesmo
    /// com o grupo liberado). O arquivo de permissões pode trocar por ferramenta.
    pub permissao_padrao: Option<Permissao>,
    /// Diz, pelos argumentos, se a chamada pede um cuidado a mais ([`Risco`]).
    pub risco: Option<fn(&Value) -> Risco>,
    /// Manipulador.
    pub handler: ToolHandler,
}

impl fmt::Debug for ToolDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolDef")
            .field("nome", &self.nome)
            .field("grupo", &self.grupo)
            .field("titulo", &self.titulo)
            .field("annotations", &self.annotations)
            .field("permissao_padrao", &self.permissao_padrao)
            .finish_non_exhaustive()
    }
}

impl ToolDef {
    /// Cria a ferramenta. `input_schema` deve ser um esquema de objeto; o manipulador é uma
    /// função assíncrona `(argumentos, contexto) -> ToolResult`.
    ///
    /// Por padrão a ferramenta é "mundo fechado" (`openWorldHint: false`); use os métodos
    /// encadeados para marcar somente leitura, destrutiva, idempotente etc.
    pub fn new<F, Fut>(
        nome: impl Into<String>,
        grupo: ToolGroup,
        titulo: impl Into<String>,
        descricao: impl Into<String>,
        input_schema: Value,
        handler: F,
    ) -> Self
    where
        F: Fn(Value, ToolContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        let titulo = titulo.into();
        Self {
            nome: nome.into(),
            grupo,
            annotations: ToolAnnotations {
                title: Some(titulo.clone()),
                open_world_hint: Some(false),
                ..ToolAnnotations::default()
            },
            titulo,
            descricao: descricao.into(),
            input_schema,
            output_schema: None,
            permissao_padrao: None,
            risco: None,
            handler: Arc::new(move |args, ctx| Box::pin(handler(args, ctx))),
        }
    }

    /// Marca como somente leitura (não altera nada; passa no modo somente leitura).
    pub fn somente_leitura(mut self) -> Self {
        self.annotations.read_only_hint = Some(true);
        self.annotations.destructive_hint = Some(false);
        self.annotations.idempotent_hint = Some(true);
        self
    }

    /// Marca como destrutiva (pode apagar ou sobrescrever).
    pub fn destrutiva(mut self) -> Self {
        self.annotations.read_only_hint = Some(false);
        self.annotations.destructive_hint = Some(true);
        self
    }

    /// Marca como alteração não destrutiva (só acrescenta).
    pub fn aditiva(mut self) -> Self {
        self.annotations.read_only_hint = Some(false);
        self.annotations.destructive_hint = Some(false);
        self
    }

    /// Marca como idempotente.
    pub fn idempotente(mut self) -> Self {
        self.annotations.idempotent_hint = Some(true);
        self
    }

    /// Marca como "mundo aberto" (fala com algo fora do projeto).
    pub fn mundo_aberto(mut self) -> Self {
        self.annotations.open_world_hint = Some(true);
        self
    }

    /// Define o esquema do resultado estruturado.
    pub fn com_saida(mut self, output_schema: Value) -> Self {
        self.output_schema = Some(output_schema);
        self
    }

    /// Define a permissão mínima própria da ferramenta.
    pub fn com_permissao_padrao(mut self, permissao: Permissao) -> Self {
        self.permissao_padrao = Some(permissao);
        self
    }

    /// Define o risco de uma chamada pelos argumentos.
    pub fn com_risco(mut self, f: fn(&Value) -> Risco) -> Self {
        self.risco = Some(f);
        self
    }

    /// `true` se a ferramenta se declara somente leitura.
    pub fn eh_somente_leitura(&self) -> bool {
        self.annotations.read_only_hint == Some(true)
    }
}

/// Resumo de uma ferramenta registrada (para o editor montar listas e diálogos).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSummary {
    /// Nome.
    pub nome: String,
    /// Grupo.
    pub grupo: ToolGroup,
    /// Título.
    pub titulo: String,
    /// Provedor que registrou.
    pub provedor: String,
    /// Somente leitura.
    pub somente_leitura: bool,
}

/// Conjunto de ferramentas registrado de uma vez (arquivos, engine, editor...).
///
/// A engine implementa esta trait para expor as operações da `api` como ferramentas; o servidor
/// cuida de permissões, validação de argumentos e histórico.
pub trait ToolProvider: Send + Sync {
    /// Nome único do provedor (`arquivos`, `engine`...).
    fn nome(&self) -> &str;
    /// Ferramentas oferecidas. Chamado uma vez, ao registrar o provedor.
    fn ferramentas(&self) -> Vec<ToolDef>;
    /// Engine do provedor: as edições de arquivo passam a entrar no histórico dela.
    fn engine(&self) -> Option<Arc<crate::FonteEngine>> {
        None
    }
}

/// Contexto entregue ao manipulador de uma chamada.
pub struct ToolContext {
    pub(crate) servidor: crate::McpServer,
    pub(crate) sessao: Arc<Session>,
    pub(crate) relacionado: Option<Outbound>,
    pub(crate) progress_token: Option<Value>,
    pub(crate) ferramenta: String,
    /// A chamada passou sem confirmação por [`crate::criacao_livre`]: só pode fazer o que ela deixa.
    pub(crate) dispensada: bool,
    /// Arquivos que o usuário deixou trocar (`crate::troca`): nenhum outro pode ser trocado.
    pub(crate) trocas: Vec<String>,
}

impl fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolContext")
            .field("ferramenta", &self.ferramenta)
            .field("sessao", &self.sessao.id())
            .finish_non_exhaustive()
    }
}

impl ToolContext {
    /// O servidor, para uma ferramenta que usa outras (por um [`crate::Catalogo`], com as permissões
    /// de sempre).
    pub fn servidor(&self) -> &crate::McpServer {
        &self.servidor
    }

    /// Sandbox do projeto (para resolver caminhos com segurança).
    pub fn sandbox(&self) -> &Arc<ProjectSandbox> {
        self.servidor.sandbox()
    }

    /// Raiz canônica do projeto.
    pub fn projeto(&self) -> &Path {
        self.servidor.sandbox().raiz()
    }

    /// Tarefas longas do servidor.
    pub fn tarefas(&self) -> &crate::Tarefas {
        self.servidor.tarefas()
    }

    /// Desfazer de arquivos.
    pub fn desfazer(&self) -> &crate::Desfazer {
        self.servidor.desfazer()
    }

    /// Livro de gastos do projeto.
    pub fn consentimento(&self) -> &crate::Consentimento {
        self.servidor.consentimento()
    }

    /// Jogo aberto do projeto.
    pub fn jogo(&self) -> &crate::JogoDoProjeto {
        self.servidor.jogo()
    }

    /// Pede a quem hospeda o servidor para trocar de projeto.
    pub async fn abrir_projeto(&self, pasta: std::path::PathBuf) -> Result<String, ToolError> {
        self.servidor.abrir_projeto(pasta).await
    }

    /// Nome da ferramenta em execução.
    pub fn ferramenta(&self) -> &str {
        &self.ferramenta
    }

    /// Identificador da sessão MCP.
    pub fn id_sessao(&self) -> &str {
        self.sessao.id()
    }

    /// Revisão do protocolo negociada na sessão.
    pub fn versao_protocolo(&self) -> Option<String> {
        self.sessao.versao()
    }

    /// Envia uma mensagem de log ao cliente (`notifications/message`), respeitando o nível
    /// pedido pela sessão em `logging/setLevel`.
    pub fn log(&self, nivel: LogLevel, mensagem: impl Into<String>) {
        if !self.sessao.aceita_log(nivel) {
            return;
        }
        let msg = crate::jsonrpc::notificacao(
            "notifications/message",
            Some(json!({
                "level": nivel.nome(),
                "logger": self.ferramenta,
                "data": mensagem.into(),
            })),
        );
        self.enviar(msg);
    }

    /// Informa o progresso (`notifications/progress`) se o cliente pediu, com `progressToken`.
    pub fn progresso(&self, progresso: f64, total: Option<f64>, mensagem: Option<&str>) {
        let Some(token) = &self.progress_token else {
            return;
        };
        let mut params = json!({ "progressToken": token, "progress": progresso });
        if let Some(t) = total {
            params["total"] = json!(t);
        }
        if let Some(m) = mensagem {
            params["message"] = json!(m);
        }
        self.enviar(crate::jsonrpc::notificacao(
            "notifications/progress",
            Some(params),
        ));
    }

    fn enviar(&self, msg: Value) {
        match &self.relacionado {
            Some(canal) => {
                if canal.send(msg.clone()).is_err() {
                    self.sessao.enviar(msg);
                }
            }
            None => {
                self.sessao.enviar(msg);
            }
        }
    }
}
