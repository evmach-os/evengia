//! Erros do renderer.

/// Erro do renderer.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// Nenhum adaptador de GPU atende ao pedido (modo headless).
    #[error("nenhum adaptador de GPU disponível: {0}")]
    SemAdaptador(String),
    /// O adaptador recusou criar o dispositivo.
    #[error("falha ao criar o dispositivo de GPU: {0}")]
    Dispositivo(String),
    /// Largura ou altura zero, ou maior que o limite da GPU.
    #[error("tamanho de imagem inválido: {largura}×{altura} (limite {limite})")]
    TamanhoInvalido {
        /// Largura pedida, px.
        largura: u32,
        /// Altura pedida, px.
        altura: u32,
        /// Maior lado aceito pela GPU, px.
        limite: u32,
    },
    /// Falha ao mapear ou ler a imagem renderizada de volta para a CPU.
    #[error("falha ao ler a imagem da GPU: {0}")]
    Leitura(String),
    /// Falha ao codificar a imagem em PNG.
    #[error("falha ao codificar PNG: {0}")]
    Png(String),
    /// O formato do alvo não pode receber a saída do renderer.
    #[error("formato de saída não suportado: {0:?}")]
    FormatoNaoSuportado(wgpu::TextureFormat),
}
