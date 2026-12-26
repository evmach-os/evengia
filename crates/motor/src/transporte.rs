//! O que um motor sabe fazer, sem falar em protocolo.
//!
//! Acrescentar um recurso novo do motor é implementar o método correspondente em `traducao/` e
//! incluí-lo em [`Transporte::recursos`]. Enquanto isso, o padrão responde
//! [`ErroMotor::RecursoAusente`].

use crate::assets::{ArquivoGerado, Estimativa, PedidoAsset, PedidoTranscricao, Transcricao};
use crate::conversa::{Abertura, EventoConversa, Mensagem, PedidoPergunta, RespostaConversa};
use crate::erro::ErroMotor;
use crate::tipos::{
    AceitePessoa, Baixaveis, ConsentimentoOnline, Contexto, Custo, EstadoMotor, Funcao, ModeloInfo,
    PedidoReserva, Recurso, Reserva, Residencia,
};
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Futuro devolvido pelos métodos do transporte.
pub type Futuro<'a, T> = Pin<Box<dyn Future<Output = Result<T, ErroMotor>> + Send + 'a>>;

/// Conexão com um motor.
///
/// Cancelar pelo [`Contexto`] tem que parar o trabalho no motor, e não só a espera: gerações de
/// imagem e 3D continuam se apenas o fluxo for fechado.
pub trait Transporte: Send + Sync {
    /// Recursos que esta conexão atende (vazio antes de conectar).
    fn recursos(&self) -> BTreeSet<Recurso>;

    /// Versão do protocolo do motor (0 antes de conectar).
    fn protocolo(&self) -> u32;

    /// Endereço conectado.
    fn endereco(&self) -> Option<String>;

    /// Retrato do motor. Conecta, se preciso.
    fn estado(&self) -> Futuro<'_, EstadoMotor>;

    /// Modelos conhecidos: de uma função, ou de todas.
    fn modelos(&self, funcao: Option<Funcao>) -> Futuro<'_, Vec<ModeloInfo>>;

    /// Abre uma sessão de conversa.
    fn abrir(&self, abertura: Abertura, ctx: Contexto) -> Futuro<'_, Box<dyn SessaoTransporte>>;

    /// Pergunta avulsa, sem sessão.
    fn perguntar<'a>(
        &'a self,
        pedido: PedidoPergunta,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa>;

    /// Carrega um modelo na memória.
    fn carregar(&self, _modelo: String, _onde: Residencia, _ctx: Contexto) -> Futuro<'_, ()> {
        ausente(Recurso::Memoria, self.protocolo())
    }

    /// Tira um modelo da memória.
    fn descarregar(&self, _modelo: String) -> Futuro<'_, ()> {
        ausente(Recurso::Memoria, self.protocolo())
    }

    /// Consentimento dos modelos online.
    fn consentimento(&self) -> Futuro<'_, ConsentimentoOnline> {
        ausente(Recurso::ConsentimentoOnline, self.protocolo())
    }

    /// Aceita (com o aceite de uma pessoa) ou revoga o consentimento.
    fn decidir_consentimento(
        &self,
        _aceite: Option<AceitePessoa>,
    ) -> Futuro<'_, ConsentimentoOnline> {
        ausente(Recurso::ConsentimentoOnline, self.protocolo())
    }

    /// Modelos que dá para baixar.
    fn baixaveis(&self, _funcao: Option<Funcao>) -> Futuro<'_, Baixaveis> {
        ausente(Recurso::Baixar, self.protocolo())
    }

    /// Baixa um modelo e espera terminar. Soltar o futuro deixa o download seguindo no motor.
    fn baixar(
        &self,
        _funcao: Funcao,
        _id: String,
        _aceite: Option<AceitePessoa>,
        _ctx: Contexto,
    ) -> Futuro<'_, ()> {
        ausente(Recurso::Baixar, self.protocolo())
    }

    /// Reserva memória para o jogo enquanto a [`Reserva`] existir.
    fn reservar(self: Arc<Self>, _pedido: PedidoReserva) -> Futuro<'static, Reserva> {
        ausente(Recurso::ReservaPlaca, self.protocolo())
    }

    /// Modelo, custo, licença e memória de um pedido, antes de gerar.
    fn estimar<'a>(
        &'a self,
        _modelo: Option<String>,
        pedido: &'a PedidoAsset,
    ) -> Futuro<'a, Estimativa> {
        ausente(pedido.recurso(), self.protocolo())
    }

    /// O que uma tarefa custou (`None` = ainda não terminou).
    fn custo_da_tarefa(&self, tarefa: String) -> Futuro<'_, Option<Custo>> {
        Box::pin(async move {
            Err(ErroMotor::PedidoInvalido(format!(
                "este motor não consulta a tarefa `{tarefa}`"
            )))
        })
    }

    /// Gera um arquivo.
    fn gerar(
        &self,
        _modelo: Option<String>,
        pedido: PedidoAsset,
        _ctx: Contexto,
    ) -> Futuro<'_, ArquivoGerado> {
        ausente(pedido.recurso(), self.protocolo())
    }

    /// Transcreve um áudio.
    fn transcrever(
        &self,
        _modelo: Option<String>,
        _pedido: PedidoTranscricao,
        _ctx: Contexto,
    ) -> Futuro<'_, Transcricao> {
        ausente(Recurso::Transcricao, self.protocolo())
    }
}

/// Futuro que falha com [`ErroMotor::RecursoAusente`].
pub(crate) fn ausente<'a, T: Send + 'a>(recurso: Recurso, protocolo: u32) -> Futuro<'a, T> {
    Box::pin(async move { Err(ErroMotor::RecursoAusente { recurso, protocolo }) })
}

/// Sessão aberta no motor. Perdida a conexão, ela não serve mais: a [`crate::Sessao`] abre outra.
pub trait SessaoTransporte: Send {
    /// Modelo que atende a sessão, como o motor informou.
    fn modelo(&self) -> &str;

    /// Acrescenta mensagens sem gerar.
    fn adicionar(&mut self, mensagens: Vec<Mensagem>, ctx: Contexto) -> Futuro<'_, ()>;

    /// Acrescenta mensagens e gera a resposta.
    fn gerar<'a>(
        &'a mut self,
        mensagens: Vec<Mensagem>,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa>;

    /// Fecha a sessão no motor.
    fn fechar(&mut self) -> Futuro<'_, ()>;
}
