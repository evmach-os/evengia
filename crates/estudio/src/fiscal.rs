//! O [`motor::Fiscal`] do projeto, dentro do `Motor`: tudo o que conversa ou gera passa por aqui,
//! venha do agente, do MCP ou da tela.
//!
//! - **Conversa:** reserva dólares e tokens no livro de gastos ([`mcp::Consentimento`]) antes de cada
//!   resposta, no pior caso, e acerta pelo informado. Modelo sem preço conta só tokens, e exige um
//!   limite deles;
//! - **Geração:** o custo já vem reservado no mesmo livro por quem gera (as ferramentas `asset_*`), em
//!   `Contexto::aceite.custo_max`. Aqui ficam o aceite da pessoa e a vez de cada uma na placa.

use mcp::Consentimento;
use mcp::consentimento::{PedidoGasto, PrecoGasto, Reserva, TipoGasto};
use motor::{
    Acerto, AcertoConversa, Contexto, ErroMotor, Estimativa, Fiscal, Funcao, Futuro, ModeloInfo,
    MotivoAceite, PedidoAceite, Uso, falta_aceitar,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Notify;

/// Tokens de entrada a partir dos quais algum provedor muda de faixa de preço.
const PEDIDO_LONGO: u32 = 200_000;
/// Quanto a mais reservar num pedido longo.
const FOLGA_LONGO: f64 = 2.0;

/// Pergunta a uma pessoa se aceita uma geração.
pub trait Perguntar: Send + Sync {
    /// `true` = aceita. Sem ninguém para responder, devolve `false`.
    fn aceitar<'a>(&'a self, pedido: &'a PedidoAceite) -> mcp::BoxFuture<'a, bool>;
}

struct ConversaAberta {
    reserva: Reserva,
    /// Local: a resposta perdida não foi cobrada por ninguém.
    entrada_local: Option<u32>,
}

#[derive(Default)]
struct Aberto {
    proximo: u64,
    /// Gerações em andamento: `true` = ocupa a placa deste computador.
    geracoes: BTreeMap<u64, bool>,
    conversas: BTreeMap<u64, ConversaAberta>,
    /// Licenças aceitas nesta sessão do editor.
    licencas: BTreeSet<String>,
}

/// Fiscal de um projeto.
pub struct FiscalProjeto {
    gastos: Consentimento,
    perguntar: Option<Arc<dyn Perguntar>>,
    aberto: Mutex<Aberto>,
    liberou: Notify,
}

impl std::fmt::Debug for FiscalProjeto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FiscalProjeto")
            .field("gastos", &self.gastos)
            .finish_non_exhaustive()
    }
}

/// O fiscal sem interface (`evengia-mcp`, linha de comando): mesmo livro e mesmas regras; o que
/// precisa de uma pessoa é recusado.
pub fn fiscal_do_projeto(gastos: Consentimento) -> Arc<dyn Fiscal> {
    Arc::new(FiscalProjeto::novo(gastos, None))
}

impl FiscalProjeto {
    /// Fiscal com quem responde pelos aceites.
    pub fn novo(gastos: Consentimento, perguntar: Option<Arc<dyn Perguntar>>) -> Self {
        Self {
            gastos,
            perguntar,
            aberto: Mutex::default(),
            liberou: Notify::new(),
        }
    }

    fn trava(&self) -> MutexGuard<'_, Aberto> {
        self.aberto.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reserva o pior caso da resposta: contexto mais o teto de saída.
    fn conversa(&self, modelo: Option<&ModeloInfo>, previsto: Uso) -> Result<u64, ErroMotor> {
        let local = modelo.is_some_and(|m| m.online == Some(false));
        let preco = match modelo.and_then(|m| m.preco) {
            _ if local => PrecoGasto::Gratuito,
            None => PrecoGasto::Desconhecido,
            // O preço conhecido é o da faixa comum; há provedor que cobra mais em pedido longo.
            Some(p) if previsto.entrada >= PEDIDO_LONGO => {
                PrecoGasto::Ate(p.custo(&previsto) * FOLGA_LONGO)
            }
            Some(p) => PrecoGasto::Ate(p.custo(&previsto)),
        };
        let nome = modelo.map_or("o modelo padrão do motor", |m| m.id.as_str());
        let reserva = self
            .gastos
            .reservar_gasto(PedidoGasto {
                tipo: TipoGasto::Conversa,
                preco,
                tokens: u64::from(previsto.entrada) + u64::from(previsto.saida),
                descricao: format!("uma resposta de {nome}"),
            })
            .map_err(|e| ErroMotor::ForaDoOrcamento(e.to_string()))?;
        let mut a = self.trava();
        a.proximo += 1;
        let id = a.proximo;
        a.conversas.insert(
            id,
            ConversaAberta {
                reserva,
                entrada_local: local.then_some(previsto.entrada),
            },
        );
        Ok(id)
    }

    /// Uma geração por vez na placa: imagem, 3D, música e efeitos têm picos de 4 a 10 GB, que
    /// variam com o pedido. O motor já enfileira cada tipo, mas não um com o outro.
    fn ocupar(&self, placa: bool) -> Option<u64> {
        let mut a = self.trava();
        if placa && a.geracoes.values().any(|p| *p) {
            return None;
        }
        a.proximo += 1;
        let id = a.proximo;
        a.geracoes.insert(id, placa);
        Some(id)
    }

    async fn geracao(
        &self,
        funcao: Funcao,
        estimativa: &Estimativa,
        ctx: &Contexto,
    ) -> Result<u64, ErroMotor> {
        let licenca = estimativa.licenca.as_ref().map(|l| l.nome.clone());
        let mut aceite = ctx.aceite;
        aceite.licenca |= licenca
            .as_ref()
            .is_some_and(|l| self.trava().licencas.contains(l));
        if let Some(p) = falta_aceitar(funcao, estimativa, &aceite) {
            // Custo sem reserva não é pergunta para a pessoa: quem gera tem que reservar antes.
            if p.motivos.contains(&MotivoAceite::Custo) {
                return Err(ErroMotor::AceiteNecessario(Box::new(p)));
            }
            let aceitou = match &self.perguntar {
                Some(q) => tokio::select! {
                    r = q.aceitar(&p) => r,
                    _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
                },
                None => false,
            };
            if !aceitou {
                return Err(ErroMotor::AceiteNecessario(Box::new(p)));
            }
            if let Some(l) = licenca.filter(|_| p.motivos.contains(&MotivoAceite::Licenca)) {
                self.trava().licencas.insert(l);
            }
        }
        let placa = estimativa.origem.online != Some(true)
            && matches!(
                funcao,
                Funcao::Imagem | Funcao::Modelo3d | Funcao::Musica | Funcao::Efeitos
            );
        loop {
            let mudou = self.liberou.notified();
            tokio::pin!(mudou);
            mudou.as_mut().enable();
            if let Some(id) = self.ocupar(placa) {
                return Ok(id);
            }
            ctx.informar(motor::Progresso {
                etapa: "esperando a placa de vídeo".into(),
                ..Default::default()
            });
            tokio::select! {
                _ = mudou => {}
                _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
            }
        }
    }
}

impl Fiscal for FiscalProjeto {
    fn reservar<'a>(
        &'a self,
        funcao: Funcao,
        estimativa: &'a Estimativa,
        ctx: &'a Contexto,
    ) -> Futuro<'a, u64> {
        Box::pin(self.geracao(funcao, estimativa, ctx))
    }

    fn acertar(&self, reserva: u64, _acerto: Acerto) {
        self.trava().geracoes.remove(&reserva);
        self.liberou.notify_waiters();
    }

    fn reservar_conversa<'a>(
        &'a self,
        modelo: Option<&'a ModeloInfo>,
        previsto: Uso,
    ) -> Futuro<'a, u64> {
        Box::pin(async move { self.conversa(modelo, previsto) })
    }

    fn acertar_conversa(&self, reserva: u64, acerto: AcertoConversa) {
        let Some(c) = self.trava().conversas.remove(&reserva) else {
            return;
        };
        let r = match (acerto, c.entrada_local) {
            (AcertoConversa::Respondida(u, custo), _) => {
                c.reserva.concluir_com(custo.dolares(), Some(u.cobraveis()))
            }
            (AcertoConversa::NaoEnviada, _) => c.reserva.nada_enviado(),
            (AcertoConversa::Incerta, Some(entrada)) => {
                c.reserva.concluir_com(Some(0.0), Some(entrada.into()))
            }
            // Pode ter sido cobrada: vale o reservado.
            (AcertoConversa::Incerta, None) => c.reserva.concluir_com(None, None),
        };
        if let Err(e) = r {
            tracing::error!("uso da conversa não registrado: {e}");
        }
    }
}
