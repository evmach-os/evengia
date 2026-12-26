//! Erros da biblioteca do servidor MCP.

use std::net::SocketAddr;
use std::path::PathBuf;

use thiserror::Error;

use crate::sandbox::SandboxError;

/// Erros do servidor MCP fora do protocolo (configuração, E/S, transporte).
///
/// Erros de protocolo viram respostas JSON-RPC ([`crate::jsonrpc::RpcError`]) e erros de
/// ferramenta viram resultados com `isError` ([`crate::tool::ToolError`]); este tipo cobre o que
/// impede o servidor de subir ou de continuar.
#[derive(Debug, Error)]
pub enum McpError {
    /// Falha de entrada/saída (arquivos, sockets, stdio).
    #[error("erro de E/S: {0}")]
    Io(#[from] std::io::Error),
    /// Caminho recusado pela sandbox do projeto.
    #[error(transparent)]
    Sandbox(#[from] SandboxError),
    /// Endereço de escuta diferente de 127.0.0.1.
    #[error("endereço {0} recusado: o servidor MCP só escuta em 127.0.0.1")]
    EnderecoNaoLocal(SocketAddr),
    /// Nome de ferramenta repetido entre provedores.
    #[error(
        "ferramenta duplicada: `{nome}` do provedor `{provedor}` já foi registrada pelo provedor `{existente}`"
    )]
    FerramentaDuplicada {
        /// Nome da ferramenta.
        nome: String,
        /// Provedor que tentou registrar.
        provedor: String,
        /// Provedor que registrou primeiro.
        existente: String,
    },
    /// Provedor com o mesmo nome de outro já registrado.
    #[error("provedor de ferramentas duplicado: `{0}`")]
    ProvedorDuplicado(String),
    /// Nome de ferramenta fora do padrão aceito pelo MCP.
    #[error(
        "nome de ferramenta inválido: `{0}` (use de 1 a 128 caracteres entre letras ASCII, dígitos, `_`, `-` e `.`)"
    )]
    NomeInvalido(String),
    /// Arquivo de permissões ilegível ou com formato errado.
    #[error("arquivo de permissões inválido ({caminho}): {motivo}")]
    Permissoes {
        /// Caminho do arquivo.
        caminho: PathBuf,
        /// Motivo legível.
        motivo: String,
    },
    /// JSON malformado.
    #[error("JSON inválido: {0}")]
    Json(#[from] serde_json::Error),
    /// Falha de transporte HTTP (servidor ou ponte).
    #[error("falha no HTTP: {0}")]
    Http(String),
    /// Outro erro, com mensagem pronta.
    #[error("{0}")]
    Outro(String),
}
