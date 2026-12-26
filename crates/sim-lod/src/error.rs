//! Erros do crate `sim-lod`.

use std::path::PathBuf;

/// Erro de streaming ou de formato de região.
#[derive(Debug, thiserror::Error)]
pub enum LodError {
    /// Falha de leitura ou escrita.
    #[error("não foi possível acessar `{path}`: {source}")]
    Io {
        /// Arquivo ou pasta.
        path: PathBuf,
        /// Erro de origem.
        #[source]
        source: std::io::Error,
    },
    /// O arquivo não começa com `EVRG`.
    #[error("arquivo de região inválido: cabeçalho `EVRG` ausente")]
    BadMagic,
    /// Versão do formato não suportada.
    #[error(
        "versão {found} do formato de região não suportada (esta engine entende até a {supported})"
    )]
    UnsupportedVersion {
        /// Versão encontrada.
        found: u32,
        /// Versão suportada.
        supported: u32,
    },
    /// Falha ao codificar.
    #[error("falha ao codificar a região: {0}")]
    Encode(String),
    /// Falha ao decodificar.
    #[error("falha ao decodificar a região: {0}")]
    Decode(String),
    /// Erro num arquivo específico.
    #[error("`{path}`: {source}")]
    InFile {
        /// Arquivo.
        path: PathBuf,
        /// Erro.
        #[source]
        source: Box<LodError>,
    },
}
