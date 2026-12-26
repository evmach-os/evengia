//! Cliente do motor-llm: conversa com ferramentas, imagem, 3D, voz, música, efeitos e modelos.
//!
//! Toda IA da Evengia passa por aqui. A API não expõe os tipos gerados do contrato:
//!
//! - [`Motor`]: a fachada (clonável). Guarda a [`Escolha`] de modelo de cada [`Funcao`];
//! - [`Sessao`]: conversa em fluxo com ferramentas, histórico próprio e reconexão;
//! - [`Transporte`]: o que um motor sabe fazer. O gRPC mora só em `traducao/`; recurso que a
//!   versão conectada não tem devolve [`ErroMotor::RecursoAusente`];
//! - [`llm`]: perguntas avulsas (o antigo `agents::llm`).
//!
//! O motor roda nesta máquina, mas o modelo pode ser online: cada resposta traz [`Origem`]
//! (modelo, provedor, onde executou) e [`Custo`], com "não informado" quando o motor não diz.
//!
//! Contrato: docs/CONTRACTS.md.

#![warn(missing_docs)]

mod assets;
mod cancelamento;
mod conexao;
mod conversa;
mod erro;
mod fachada;
mod fiscal;
mod json;
pub mod llm;
mod recuperar;
#[cfg(any(test, feature = "simulado"))]
pub mod simulado;
mod tipos;
mod traducao;
mod transporte;
mod wav;

pub use assets::{
    ArquivoGerado, EMOCOES, Estimativa, Idioma, Lado, PedidoAperfeicoar3d, PedidoAsset,
    PedidoEfeito, PedidoFala, PedidoImagem, PedidoModelo3d, PedidoMusica, PedidoTranscricao,
    Qualidade3d, Transcricao, TrechoTranscrito,
};
pub use cancelamento::Cancelamento;
pub use conexao::{Endereco, OpcoesConexao, PIPE_PADRAO, PORTA_PADRAO, VARIAVEL_ENDERECO};
pub use conversa::{
    Abertura, ChamadaFerramenta, EventoConversa, Ferramenta, Imagem, Mensagem, Motivo,
    OpcoesConversa, Papel, Parte, PedidoPergunta, RespostaConversa, ResultadoFerramenta, Sessao,
};
pub use erro::{CodigoMotor, ErroMotor, MotivoAceite, PedidoAceite};
pub use fachada::{Motor, falta_aceitar};
pub use fiscal::{Acerto, AcertoConversa, Fiscal};
pub use json::{extrair_json, validar_esquema};
pub use recuperar::recuperar_chamadas;
pub use tipos::{
    Aceite, AceitePessoa, Baixaveis, Baixavel, Cabe, Capacidades, ConsentimentoOnline, Contexto,
    Custo, Escolha, Escolhas, EstadoBaixa, EstadoMotor, EstadoReserva, Funcao, Licenca, ModeloInfo,
    Origem, PedidoReserva, Placa, Preco, Progresso, ProvedorOnline, Recurso, Reserva, Residencia,
    Situacao, Uso, UsoComercial,
};
pub use transporte::{Futuro, SessaoTransporte, Transporte};

/// Tipos gerados do contrato, só para motores simulados em testes e exemplos. O resto da engine
/// usa os tipos deste crate.
#[doc(hidden)]
pub use traducao::proto;
