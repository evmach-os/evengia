//! Servidor MCP (stdio e HTTP local) para o Claude Code, com permissões por grupo e histórico.
//!
//! O MCP é mais um cliente da engine, igual ao editor e aos scripts: o Claude Code (no terminal
//! ou em `claude -p`) usa as ferramentas registradas aqui para ler e editar o projeto, e, na
//! próxima etapa, para montar cenas, tirar prints e rodar a simulação pela `api`.
//!
//! Peças:
//! - [`McpServer`]: protocolo (JSON-RPC 2.0, revisões 2025-06-18, 2025-03-26, 2025-11-25 e
//!   2024-11-05), sessões, registro de ferramentas, permissões e histórico;
//! - transportes: stdio ([`McpServer::serve_stdio`]) e Streamable HTTP só em 127.0.0.1
//!   ([`http::HttpServer`], [`http::router`]);
//! - [`ToolProvider`]/[`ToolDef`]: como a engine registra as suas ferramentas;
//! - [`PermissionStore`]: permissão por [`ToolGroup`] (`permitir`, `confirmar`, `bloquear`) e
//!   modo somente leitura, em `<projeto>/.evengia/mcp-permissoes.ron`;
//! - [`ConfirmHandler`]: quem aprova as ações que pedem confirmação (o editor mostra um diálogo);
//! - [`HistorySink`]: destino das ações do Claude (padrão: `<projeto>/.evengia/mcp-historico.log`);
//! - [`ProjectSandbox`]: nada é lido ou escrito fora da pasta do projeto;
//! - [`EngineToolsProvider`]: as operações da `api` como ferramentas (Leitura, Visão, Modelagem,
//!   Cena, Jogo, Execução, Validação, IA e projeto), com autor `claude` no desfazer;
//! - [`validacao`]: validação de esquema de todos os RON e dos scripts C# (também usada pelo
//!   `evengia validar`); [`fase`]: rodar uma fase em headless;
//! - [`Catalogo`]: as mesmas ferramentas chamadas no próprio processo (agente do `estudio`);
//! - [`Tarefas`]: trabalhos longos com progresso e cancelamento; [`Desfazer`]: desfazer de
//!   arquivos; [`Consentimento`]: modo autônomo e teto, que só o usuário muda, e o livro de gastos;
//! - [`launcher`]: a lógica do executável `evengia-mcp` (bin no crate `cli`): ponte para o editor
//!   aberto ou engine headless no próprio processo.

pub mod bridge;
pub mod campos;
pub mod catalogo;
pub mod consentimento;
pub mod criacao_livre;
pub mod desfazer;
pub mod editor;
pub mod engine;
pub mod error;
pub mod exemplos;
pub mod fase;
pub mod glob;
pub mod guia;
pub mod history;
pub mod http;
pub mod imagem;
pub mod jogo;
pub mod jsonrpc;
pub mod launcher;
pub mod materiais;
pub mod modelos;
pub mod perfis;
pub mod permissions;
pub mod protocol;
pub mod registro;
pub mod sandbox;
pub mod schema;
pub mod scripts;
pub mod server;
pub mod stdio;
pub mod tarefas;
pub mod tool;
pub mod tools;
mod troca;
mod util;
pub mod validacao;

pub use catalogo::{Catalogo, DescricaoFerramenta, ProgressoChamada};
pub use consentimento::{
    Consentimento, ErroGasto, Gasto, PedidoGasto, PrecoGasto, Reserva, ReservaPendente, Teto,
    TipoGasto,
};
pub use desfazer::{Desfazer, EdicaoAberta, EdicaoArquivos, ErroDesfazer};
#[cfg(feature = "ia")]
pub use engine::construir_rascunho;
pub use engine::{EngineToolsProvider, FonteEngine};
pub use error::McpError;
pub use history::{
    AUTOR_CLAUDE, FileHistorySink, HistoryEntry, HistorySink, RecentHistory, ResultadoAcao,
};
pub use jogo::{JogoAberto, JogoDoProjeto, OpcoesJogo};
pub use launcher::{
    EngineHeadless, FabricaCaptura, FabricaMotor, HeadlessContext, HeadlessFactory, LaunchOptions,
    MinimalHeadless,
};
pub use perfis::{Perfil, Perfis};
pub use permissions::{
    ConfirmDecision, ConfirmHandler, ConfirmRequest, Decisao, HeadlessConfirm, OrigemRegra,
    Permissao, PermissionConfig, PermissionStore, PoliticaSemEditor, Risco,
};
pub use protocol::LogLevel;
pub use sandbox::{ProjectSandbox, SandboxError};
pub use server::{McpConfig, McpServer, Session};
pub use tarefas::{Andamento, EstadoTarefa, FaseTarefa, Tarefas};
pub use tool::{
    BoxFuture, Content, ToolAnnotations, ToolContext, ToolDef, ToolError, ToolGroup, ToolHandler,
    ToolOutput, ToolProvider, ToolResult, ToolSummary,
};
pub use tools::arquivos::FileToolsProvider;
