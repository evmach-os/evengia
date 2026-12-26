//! Erros do crate `materials`.

use crate::diag::Diagnostic;
use std::path::PathBuf;

/// Erro ao carregar, validar ou observar arquivos de material, composto ou regras.
#[derive(Debug, thiserror::Error)]
pub enum MaterialError {
    /// Falha de leitura ou escrita.
    #[error("não foi possível acessar `{path}`: {source}")]
    Io {
        /// Arquivo ou pasta.
        path: PathBuf,
        /// Erro de origem.
        #[source]
        source: std::io::Error,
    },
    /// O arquivo não passou no validador (sintaxe, esquema ou faixas).
    #[error("`{path}` é inválido: {}", resumo(.diagnostics))]
    Invalid {
        /// Arquivo.
        path: PathBuf,
        /// Diagnósticos (ao menos um erro).
        diagnostics: Vec<Diagnostic>,
    },
    /// Versão do formato mais nova que a suportada por esta engine.
    #[error("`{path}` usa a versão {found} do formato; esta engine entende até a {supported}")]
    UnsupportedVersion {
        /// Arquivo.
        path: PathBuf,
        /// Versão encontrada.
        found: u32,
        /// Versão máxima suportada.
        supported: u32,
    },
    /// Falha ao escrever RON.
    #[error("não foi possível gerar RON: {0}")]
    Serialize(String),
    /// Falha do observador de arquivos (recarga a quente).
    #[error("falha no observador de arquivos: {0}")]
    Watch(#[from] notify::Error),
}

fn resumo(diags: &[Diagnostic]) -> String {
    let erros: Vec<String> = diags
        .iter()
        .filter(|d| d.is_error())
        .map(|d| format!("{}:{}: {}", d.line, d.column, d.message))
        .collect();
    if erros.is_empty() {
        "sem detalhes".to_string()
    } else {
        erros.join("; ")
    }
}
