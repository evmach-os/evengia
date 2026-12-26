//! Erros da camada de jogo.

use crate::cond::CondError;

/// Erro de uma operação de jogo (interação, diálogo, renascimento, comando da `api`).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum GameError {
    /// Condição inválida.
    #[error("condição inválida: {0}")]
    Condicao(#[from] CondError),
    /// Algo citado não existe.
    #[error("{0} '{1}' não existe")]
    NaoExiste(&'static str, String),
    /// Interação fora de alcance ou com a pré-condição falsa.
    #[error("interação indisponível: {0}")]
    Indisponivel(String),
    /// Não há diálogo ativo.
    #[error("nenhum diálogo ativo")]
    SemDialogo,
    /// Opção de diálogo inválida.
    #[error("opção {0} inválida no diálogo ativo")]
    OpcaoInvalida(usize),
    /// Sem checkpoint nem ponto de nascimento.
    #[error("sem checkpoint nem ponto de nascimento para o jogador")]
    SemRespawn,
    /// O mundo não tem o runtime de jogo.
    #[error("o runtime de jogo (extensão 'jogo') não está no mundo")]
    SemRuntime,
    /// Erro do mundo.
    #[error("mundo: {0}")]
    Mundo(String),
    /// Outro.
    #[error("{0}")]
    Outro(String),
}
