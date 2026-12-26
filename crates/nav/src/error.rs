//! Erros da navegação.

use sim_lod::RegionCoord;

/// Erro de navegação (configuração, arquivos de custo ou busca de caminho).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum NavError {
    /// Configuração inválida (célula, grade de regiões).
    #[error("configuração de navegação inválida: {0}")]
    Configuracao(String),
    /// O layout de regiões não é suportado (só `Strip` em 2D e `Columns` em 3D).
    #[error("layout de regiões não suportado pela navegação: {0}")]
    LayoutNaoSuportado(String),
    /// Texto RON inválido (tabela de custos).
    #[error("RON inválido na tabela de custos: {0}")]
    Ron(String),
    /// O ponto de partida não está sobre nenhuma célula navegável carregada nem numa região
    /// conhecida do grafo agregado.
    #[error("ponto de partida fora da navegação: ({0:.2}, {1:.2}, {2:.2})")]
    PartidaForaDaNavegacao(f32, f32, f32),
    /// O destino não está sobre nenhuma célula navegável nem numa região conhecida.
    #[error("destino fora da navegação: ({0:.2}, {1:.2}, {2:.2})")]
    DestinoForaDaNavegacao(f32, f32, f32),
    /// O ponto está sobre células carregadas, mas nenhuma passável para o perfil até o raio de
    /// encaixe (fundo de lago para quem não nada, dentro do fogo letal, encosta íngreme).
    #[error("ponto ({0:.2}, {1:.2}, {2:.2}) em área intransponível para o perfil '{3}'")]
    PontoBloqueado(f32, f32, f32, String),
    /// Não há caminho entre os pontos para este perfil de agente.
    #[error("destino inalcançável para o perfil '{0}'")]
    Inalcancavel(String),
    /// Não há rota entre as regiões no nível agregado.
    #[error("sem rota entre as regiões {0} e {1}")]
    SemRotaEntreRegioes(RegionCoord, RegionCoord),
    /// A busca passou do limite de nós expandidos.
    #[error("busca interrompida: passou de {0} nós expandidos")]
    OrcamentoEsgotado(u32),
}
