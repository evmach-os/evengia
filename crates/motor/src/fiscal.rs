//! Quem autoriza conversas e gerações: orçamento, aceite do usuário e memória da placa.
//!
//! Com um [`Fiscal`] instalado, toda resposta de conversa e toda geração do [`crate::Motor`] passam por ele, venham da
//! interface, do MCP ou do estúdio. Quem chama a geração não consegue contorná-lo.

use crate::assets::Estimativa;
use crate::tipos::{Contexto, Custo, Funcao, ModeloInfo, Origem, Uso};
use crate::transporte::Futuro;
use std::sync::Arc;

/// Recusa de um `Motor` sem [`Fiscal`]: só passa o que com certeza roda neste computador.
pub(crate) fn sem_livro(modelo: Option<&str>) -> crate::ErroMotor {
    crate::ErroMotor::ForaDoOrcamento(format!(
        "{} não roda comprovadamente neste computador, e esta ligação com o motor-llm não tem o livro de gastos do projeto. Modelos online ou pagos só rodam com ele.",
        modelo.map_or_else(
            || "o modelo que atenderia o pedido".to_string(),
            |m| format!("`{m}`")
        )
    ))
}

/// Como uma geração autorizada terminou.
#[derive(Clone, Debug, PartialEq)]
pub enum Acerto {
    /// Terminou, com quem respondeu e o custo informado.
    Concluida(Origem, Custo),
    /// O motor recusou ou falhou: nada foi entregue.
    Falhou,
    /// Cancelada ou perdida no meio: pode ter sido cobrada.
    Incerta,
}

/// Como uma resposta de conversa autorizada terminou.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AcertoConversa {
    /// Respondida, com o uso e o custo informados.
    Respondida(Uso, Custo),
    /// Recusada antes de chegar a um modelo.
    NaoEnviada,
    /// Cancelada ou perdida no meio: pode ter sido cobrada.
    Incerta,
}

/// Autoriza e acerta.
///
/// Cada pedido tem uma reserva só, e um dono só: a da **conversa** é feita aqui; a de uma **geração**
/// já vem feita por quem a pediu, com o valor em `Contexto::aceite.custo_max`, e aqui só é conferida.
/// Sem fiscal, o `Motor` recusa tudo o que não roda comprovadamente neste computador.
pub trait Fiscal: Send + Sync {
    /// Reserva custo e memória antes de começar; pode esperar (memória, resposta do usuário).
    /// Devolve o id da reserva, ou o erro que impede a geração.
    fn reservar<'a>(
        &'a self,
        funcao: Funcao,
        estimativa: &'a Estimativa,
        ctx: &'a Contexto,
    ) -> Futuro<'a, u64>;

    /// Encerra a reserva. Chamado exatamente uma vez por reserva concedida.
    fn acertar(&self, reserva: u64, acerto: Acerto);

    /// Autoriza uma resposta de conversa. `modelo` é `None` se o motor não disse qual atende;
    /// `previsto` traz a entrada estimada e o teto de saída.
    fn reservar_conversa<'a>(
        &'a self,
        modelo: Option<&'a ModeloInfo>,
        previsto: Uso,
    ) -> Futuro<'a, u64>;

    /// Encerra uma resposta de conversa. Chamado exatamente uma vez por reserva concedida.
    fn acertar_conversa(&self, reserva: u64, acerto: AcertoConversa);
}

/// Acerta como perdida se a resposta for abandonada.
pub(crate) struct GuardaConversa {
    fiscal: Arc<dyn Fiscal>,
    reserva: Option<u64>,
}

impl GuardaConversa {
    pub(crate) async fn abrir(
        fiscal: Option<Arc<dyn Fiscal>>,
        modelo: Option<&ModeloInfo>,
        previsto: Uso,
    ) -> Result<Option<Self>, crate::ErroMotor> {
        let Some(fiscal) = fiscal else {
            return match modelo {
                Some(m) if m.online == Some(false) => Ok(None),
                m => Err(sem_livro(m.map(|m| m.id.as_str()))),
            };
        };
        let r = fiscal.reservar_conversa(modelo, previsto).await?;
        Ok(Some(Self {
            fiscal,
            reserva: Some(r),
        }))
    }

    pub(crate) fn acertar(mut self, r: Result<(Uso, Custo), &crate::ErroMotor>) {
        use crate::{CodigoMotor as C, ErroMotor as E};
        let acerto = match r {
            Ok((u, c)) => AcertoConversa::Respondida(u, c),
            Err(
                E::Motor {
                    codigo:
                        C::PedidoInvalido
                        | C::ModeloInexistente
                        | C::ModeloIndisponivel
                        | C::ModeloAusente
                        | C::SemSuporteAMidia
                        | C::SemMemoria
                        | C::ContextoExcedido
                        | C::SessaoInexistente
                        | C::EsquemaInvalido
                        | C::MidiaInvalida
                        | C::ConsentimentoOnline,
                    ..
                }
                | E::PedidoInvalido(_)
                | E::RecursoAusente { .. },
            ) => AcertoConversa::NaoEnviada,
            Err(_) => AcertoConversa::Incerta,
        };
        if let Some(r) = self.reserva.take() {
            self.fiscal.acertar_conversa(r, acerto);
        }
    }
}

impl Drop for GuardaConversa {
    fn drop(&mut self) {
        if let Some(r) = self.reserva.take() {
            self.fiscal.acertar_conversa(r, AcertoConversa::Incerta);
        }
    }
}

/// Acerta como incerta se a geração for abandonada no meio.
pub(crate) struct Guarda {
    fiscal: Arc<dyn Fiscal>,
    reserva: Option<u64>,
}

impl Guarda {
    pub(crate) fn nova(fiscal: Arc<dyn Fiscal>, reserva: u64) -> Self {
        Self {
            fiscal,
            reserva: Some(reserva),
        }
    }

    pub(crate) fn acertar(mut self, acerto: Acerto) {
        if let Some(r) = self.reserva.take() {
            self.fiscal.acertar(r, acerto);
        }
    }
}

impl Drop for Guarda {
    fn drop(&mut self) {
        if let Some(r) = self.reserva.take() {
            self.fiscal.acertar(r, Acerto::Incerta);
        }
    }
}
