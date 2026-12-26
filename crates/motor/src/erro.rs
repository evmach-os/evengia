//! Erros do cliente do motor.

use crate::assets::Estimativa;
use crate::tipos::{Funcao, Recurso};
use std::time::Duration;

/// Código de recusa do motor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodigoMotor {
    /// Sem código conhecido.
    Desconhecido,
    /// Pedido mal formado.
    PedidoInvalido,
    /// Modelo que o motor não conhece.
    ModeloInexistente,
    /// O modelo existe, mas não carregou.
    ModeloIndisponivel,
    /// O modelo não aceita essa mídia.
    SemSuporteAMidia,
    /// Faltou memória.
    SemMemoria,
    /// A conversa passou do contexto do modelo.
    ContextoExcedido,
    /// O motor não tem mais a sessão.
    SessaoInexistente,
    /// Cancelado.
    Cancelado,
    /// Esquema JSON inválido.
    EsquemaInvalido,
    /// Mídia que não abre.
    MidiaInvalida,
    /// Falha interna.
    Interno,
    /// Modelo online sem o consentimento do usuário no motor.
    ConsentimentoOnline,
    /// O provedor online recusou ou falhou (chave, cota, fora do ar).
    ProvedorOnline,
    /// O modelo necessário não está baixado.
    ModeloAusente,
    /// A licença do modelo ainda não foi aceita por uma pessoa.
    LicencaNaoAceita,
    /// Falta espaço em disco.
    SemDisco,
    /// Conteúdo que o motor não gera.
    ConteudoRecusado,
}

/// Por que o usuário precisa aceitar antes.
#[derive(Clone, Debug, PartialEq)]
pub enum MotivoAceite {
    /// Custa mais do que o já aceito.
    Custo,
    /// É online ou de origem não informada, e o preço não é conhecido.
    PrecoDesconhecido,
    /// A licença do modelo tem termos a aceitar.
    Licenca,
}

/// O que falta aceitar antes de uma geração.
#[derive(Clone, Debug, PartialEq)]
pub struct PedidoAceite {
    /// Função.
    pub funcao: Funcao,
    /// Tudo o que falta.
    pub motivos: Vec<MotivoAceite>,
    /// Estimativa mostrada ao usuário.
    pub estimativa: Estimativa,
}

/// Erros do cliente do motor-llm.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ErroMotor {
    /// O motor não está aberto, não respondeu ou a conexão caiu.
    #[error("motor-llm indisponível: {0}")]
    MotorIndisponivel(String),
    /// Endereço mal escrito ou fora da máquina.
    #[error("endereço do motor-llm inválido: {0}")]
    EnderecoInvalido(String),
    /// O motor recusou o pedido.
    #[error("o motor-llm recusou o pedido ({codigo:?}): {mensagem}")]
    Motor {
        /// Código.
        codigo: CodigoMotor,
        /// Frase do motor.
        mensagem: String,
    },
    /// O motor conectado não tem o recurso.
    #[error(
        "o motor-llm aberto fala o protocolo {protocolo} e {recurso} precisa do {} ou mais novo; atualize o motor-llm", .recurso.protocolo_minimo()
    )]
    RecursoAusente {
        /// Recurso pedido.
        recurso: Recurso,
        /// Versão do protocolo do motor (0 = não conectado).
        protocolo: u32,
    },
    /// O usuário precisa aceitar custo ou licença antes.
    #[error("é preciso aceitar antes de gerar {}: {}", .0.funcao, .0.estimativa)]
    AceiteNecessario(Box<PedidoAceite>),
    /// O teto de gasto do projeto não deixa (a frase diz qual e quem muda).
    #[error("{0}")]
    ForaDoOrcamento(String),
    /// O prazo venceu.
    #[error("o motor-llm não respondeu em {0:?}")]
    TempoEsgotado(Duration),
    /// Cancelado por quem pediu.
    #[error("pedido cancelado")]
    Cancelado,
    /// Pedido recusado antes de sair daqui.
    #[error("pedido inválido: {0}")]
    PedidoInvalido(String),
    /// A resposta não é o JSON pedido.
    #[error("a resposta não é o JSON esperado: {erro} — resposta: {resposta}")]
    Json {
        /// O que falhou.
        erro: String,
        /// O texto recebido.
        resposta: String,
    },
    /// Outro erro do transporte.
    #[error("erro do gRPC: {0}")]
    Rpc(String),
    /// Falha ao criar o runtime do cliente bloqueante.
    #[error("runtime do cliente: {0}")]
    Runtime(String),
    /// Arquivo de preferências.
    #[error("preferências de IA: {0}")]
    Preferencias(String),
}

impl ErroMotor {
    /// A conexão ou a sessão do motor se perdeu: vale reabrir e repetir.
    pub fn perdeu_sessao(&self) -> bool {
        matches!(
            self,
            Self::MotorIndisponivel(_)
                | Self::Motor {
                    codigo: CodigoMotor::SessaoInexistente,
                    ..
                }
        )
    }

    /// A conversa não cabe no contexto do modelo.
    pub fn contexto_excedido(&self) -> bool {
        matches!(
            self,
            Self::Motor {
                codigo: CodigoMotor::ContextoExcedido,
                ..
            }
        )
    }
}
