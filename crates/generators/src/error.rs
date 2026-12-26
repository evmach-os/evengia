//! Erros dos geradores.

use thiserror::Error;

/// Erro ao gerar ou validar um asset.
#[derive(Debug, Error)]
pub enum GenError {
    /// Parâmetro fora do domínio aceito.
    #[error("parâmetro inválido: {0}")]
    InvalidParam(String),
    /// A forma SDF não tem limites finitos e nenhum limite foi dado.
    #[error("forma SDF ilimitada (ex.: plano sozinho): informe `limites` nas opções")]
    UnboundedSdf,
    /// A grade pedida passa do limite de células.
    #[error("volume grande demais: {cells} células (limite {limit}); aumente o espaçamento")]
    TooLarge {
        /// Células pedidas.
        cells: u64,
        /// Limite configurado.
        limit: u64,
    },
    /// Versão de formato mais nova que a suportada.
    #[error("versão {found} do formato não suportada (máxima {max})")]
    UnsupportedVersion {
        /// Versão encontrada no arquivo.
        found: u32,
        /// Versão máxima que este código entende.
        max: u32,
    },
    /// Texto RON inválido.
    #[error("erro ao ler RON: {0}")]
    Ron(String),
    /// Asset com índices inconsistentes.
    #[error("asset inválido: {0}")]
    InvalidAsset(String),
}
