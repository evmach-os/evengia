//! Erros do crate `world`.

use crate::diag::Diagnostic;
use crate::project::paths::PathError;
use crate::value::ValueError;
use std::path::PathBuf;

/// Erro do `world` (arquivos, formatos, edição, projeto).
#[derive(Debug, thiserror::Error)]
pub enum WorldError {
    /// Falha de entrada/saída num arquivo.
    #[error("erro de arquivo em '{caminho}': {fonte}")]
    Io {
        /// Caminho envolvido.
        caminho: PathBuf,
        /// Erro original.
        #[source]
        fonte: std::io::Error,
    },
    /// Texto RON inválido (com posição).
    #[error("{0}")]
    Ron(Diagnostic),
    /// Arquivo com erros de validação.
    #[error("{} erro(s) de validação; primeiro: {}", .0.iter().filter(|d| d.is_error()).count(), .0.iter().find(|d| d.is_error()).map(|d| d.to_string()).unwrap_or_default())]
    Validacao(Vec<Diagnostic>),
    /// Formato binário inválido (cabeçalho, corpo corrompido).
    #[error("formato inválido: {0}")]
    Formato(String),
    /// Versão de formato não suportada.
    #[error("versão {versao} do formato {formato} não suportada (esta engine lê até {suportada})")]
    Versao {
        /// Nome do formato.
        formato: &'static str,
        /// Versão encontrada.
        versao: u32,
        /// Versão mais nova suportada.
        suportada: u32,
    },
    /// Caminho recusado (fora do projeto, absoluto, link que escapa).
    #[error(transparent)]
    Caminho(#[from] PathError),
    /// Erro de valor dinâmico.
    #[error(transparent)]
    Valor(#[from] ValueError),
    /// Operação de edição inválida.
    #[error("edição: {0}")]
    Edicao(String),
    /// Erro de prefab (parâmetros, ciclo, condição).
    #[error("prefab: {0}")]
    Prefab(String),
    /// Erro na construção ou execução do mundo.
    #[error("mundo: {0}")]
    Mundo(String),
    /// Erro de replay.
    #[error("replay: {0}")]
    Replay(String),
    /// Erro de projeto.
    #[error("projeto: {0}")]
    Projeto(String),
}

impl WorldError {
    /// Atalho para erro de E/S com caminho.
    pub fn io(caminho: impl Into<PathBuf>, fonte: std::io::Error) -> Self {
        WorldError::Io {
            caminho: caminho.into(),
            fonte,
        }
    }
}

/// Resultado do `world`.
pub type WorldResult<T> = Result<T, WorldError>;
