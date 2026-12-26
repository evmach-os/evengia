//! Erros da `api` e o mapeamento para status gRPC (`INVALID_ARGUMENT`, `NOT_FOUND`,
//! `FAILED_PRECONDITION`, `PERMISSION_DENIED`).

use game::GameError;
use world::WorldError;

/// Erro de uma chamada da API (em processo ou por gRPC).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    /// Argumento inválido (JSON mal formado, operação que não se aplica, valor fora da faixa).
    #[error("argumento inválido: {0}")]
    InvalidArgument(String),
    /// Algo citado não existe (entidade, câmera, variável, snapshot, arquivo).
    #[error("não encontrado: {0}")]
    NotFound(String),
    /// O estado atual não permite a chamada (nada para desfazer, sem corpo, gravando replay,
    /// sem capturador de tela).
    #[error("pré-condição não atendida: {0}")]
    FailedPrecondition(String),
    /// Recusado por segurança (caminho fora do projeto, endereço que não é local).
    #[error("permissão negada: {0}")]
    PermissionDenied(String),
    /// Falha interna (E/S, formato corrompido).
    #[error("erro interno: {0}")]
    Internal(String),
    /// A engine já foi desligada.
    #[error("a engine foi desligada")]
    Shutdown,
}

/// Resultado da API.
pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    /// Atalho para [`ApiError::InvalidArgument`].
    pub fn invalid(msg: impl Into<String>) -> Self {
        ApiError::InvalidArgument(msg.into())
    }

    /// Atalho para [`ApiError::NotFound`].
    pub fn not_found(msg: impl Into<String>) -> Self {
        ApiError::NotFound(msg.into())
    }

    /// Atalho para [`ApiError::FailedPrecondition`].
    pub fn precondition(msg: impl Into<String>) -> Self {
        ApiError::FailedPrecondition(msg.into())
    }

    /// Atalho para [`ApiError::PermissionDenied`].
    pub fn denied(msg: impl Into<String>) -> Self {
        ApiError::PermissionDenied(msg.into())
    }

    /// Atalho para [`ApiError::Internal`].
    pub fn internal(msg: impl Into<String>) -> Self {
        ApiError::Internal(msg.into())
    }

    /// Mensagem sem o prefixo do tipo (vai no `message` do status gRPC).
    pub fn detail(&self) -> String {
        match self {
            ApiError::InvalidArgument(m)
            | ApiError::NotFound(m)
            | ApiError::FailedPrecondition(m)
            | ApiError::PermissionDenied(m)
            | ApiError::Internal(m) => m.clone(),
            ApiError::Shutdown => "a engine foi desligada".into(),
        }
    }

    /// Status gRPC correspondente.
    pub fn to_status(&self) -> tonic::Status {
        let m = self.detail();
        match self {
            ApiError::InvalidArgument(_) => tonic::Status::invalid_argument(m),
            ApiError::NotFound(_) => tonic::Status::not_found(m),
            ApiError::FailedPrecondition(_) => tonic::Status::failed_precondition(m),
            ApiError::PermissionDenied(_) => tonic::Status::permission_denied(m),
            ApiError::Internal(_) => tonic::Status::internal(m),
            ApiError::Shutdown => tonic::Status::unavailable(m),
        }
    }
}

impl From<ApiError> for tonic::Status {
    fn from(e: ApiError) -> Self {
        e.to_status()
    }
}

/// Mensagens do `world` que indicam "não existe".
fn parece_inexistente(m: &str) -> bool {
    m.contains("não existe") || m.contains("não está no mundo") || m.contains("não encontrad")
}

impl From<WorldError> for ApiError {
    fn from(e: WorldError) -> Self {
        let texto = e.to_string();
        match e {
            WorldError::Io { fonte, .. } if fonte.kind() == std::io::ErrorKind::NotFound => {
                ApiError::NotFound(texto)
            }
            WorldError::Io { .. } => ApiError::Internal(texto),
            WorldError::Caminho(_) => ApiError::PermissionDenied(texto),
            WorldError::Ron(_)
            | WorldError::Validacao(_)
            | WorldError::Valor(_)
            | WorldError::Prefab(_)
            | WorldError::Versao { .. }
            | WorldError::Formato(_) => ApiError::InvalidArgument(texto),
            WorldError::Edicao(m) | WorldError::Mundo(m) | WorldError::Projeto(m) => {
                if parece_inexistente(&m) {
                    ApiError::NotFound(texto)
                } else {
                    ApiError::InvalidArgument(texto)
                }
            }
            WorldError::Replay(_) => ApiError::FailedPrecondition(texto),
        }
    }
}

impl From<GameError> for ApiError {
    fn from(e: GameError) -> Self {
        let texto = e.to_string();
        match e {
            GameError::Condicao(_) | GameError::OpcaoInvalida(_) => {
                ApiError::InvalidArgument(texto)
            }
            GameError::NaoExiste(..) => ApiError::NotFound(texto),
            GameError::Indisponivel(_)
            | GameError::SemDialogo
            | GameError::SemRespawn
            | GameError::SemRuntime => ApiError::FailedPrecondition(texto),
            GameError::Mundo(m) | GameError::Outro(m) => {
                if parece_inexistente(&m) {
                    ApiError::NotFound(texto)
                } else {
                    ApiError::InvalidArgument(texto)
                }
            }
        }
    }
}
