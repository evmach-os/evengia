//! Tarefas longas do motor: imagem, 3D, som e download. As três primeiras têm a mesma forma (criar e
//! acompanhar, cancelar por RPC, buscar os arquivos), traduzida aqui para [`Tarefa`].
//!
//! Fechar o fluxo não cancela nada no motor. Por isso: cancelar pelo contexto chama o RPC de
//! cancelar, abandonar o futuro também, e fluxo que cai volta a ser acompanhado por consulta.

use super::{Grpc, proto, traduzir};
use crate::erro::{CodigoMotor, ErroMotor};
use crate::tipos::{Contexto, Custo, Progresso};
use std::time::Duration;
use tonic::Streaming;
use tonic::transport::Channel;

type Cliente = proto::motor_client::MotorClient<Channel>;

/// Espera pelo estado final depois de cancelar.
const PRAZO_CANCELAR: Duration = Duration::from_secs(20);
/// Intervalo das consultas quando o fluxo caiu.
const CONSULTA: Duration = Duration::from_secs(2);
/// Consultas seguidas sem resposta até desistir.
const CONSULTAS_PERDIDAS: u32 = 15;

/// Qual família de tarefa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tipo {
    Imagem,
    Tresd,
    Som,
}

impl Tipo {
    fn nome(self) -> &'static str {
        match self {
            Tipo::Imagem => "imagem",
            Tipo::Tresd => "3d",
            Tipo::Som => "som",
        }
    }
}

/// Uma tarefa, de qualquer família.
#[derive(Clone, Debug, Default)]
pub(super) struct Tarefa {
    pub id: String,
    pub modelo: String,
    pub provedor: String,
    pub estado: String,
    pub progresso: Option<f32>,
    pub etapa: String,
    pub erro: String,
    pub motivo: String,
    pub arquivos: Vec<String>,
    pub semente: Option<u64>,
    pub custo_usd: Option<f64>,
    pub inicio_ms: i64,
    pub fim_ms: i64,
    pub pode_aperfeicoar: bool,
}

impl From<proto::TarefaImagem> for Tarefa {
    fn from(t: proto::TarefaImagem) -> Self {
        Self {
            id: t.id,
            modelo: t.modelo,
            estado: t.estado,
            progresso: Some(t.progresso),
            etapa: t.etapa,
            erro: t.erro,
            motivo: t.motivo,
            arquivos: t.imagens,
            semente: Some(t.semente.into()),
            inicio_ms: t.criada_unix_ms,
            fim_ms: t.fim_unix_ms,
            ..Default::default()
        }
    }
}

impl From<proto::Tarefa3d> for Tarefa {
    fn from(t: proto::Tarefa3d) -> Self {
        Self {
            id: t.id,
            modelo: t.modelo,
            // O cobrado, se o provedor disse; senão, o que ele estimou.
            custo_usd: t
                .custo
                .and_then(|c| c.usd)
                .or(t.estimativa.and_then(|c| c.usd)),
            provedor: t.provedor,
            estado: t.estado,
            progresso: t.progresso,
            etapa: t.etapa,
            erro: t.erro,
            motivo: t.motivo,
            arquivos: t.arquivos,
            inicio_ms: t.criada_unix_ms,
            fim_ms: t.fim_unix_ms,
            pode_aperfeicoar: t.pode_aperfeicoar,
            ..Default::default()
        }
    }
}

impl From<proto::TarefaSom> for Tarefa {
    fn from(t: proto::TarefaSom) -> Self {
        Self {
            id: t.id,
            modelo: t.modelo,
            estado: t.estado,
            progresso: Some(t.progresso),
            etapa: t.etapa,
            erro: t.erro,
            motivo: t.motivo,
            arquivos: t.arquivos,
            semente: Some(t.semente.into()),
            inicio_ms: t.criada_unix_ms,
            fim_ms: t.fim_unix_ms,
            ..Default::default()
        }
    }
}

impl Tarefa {
    fn terminou(&self) -> bool {
        matches!(
            self.estado.as_str(),
            "pronta" | "erro" | "cancelada" | "interrompida"
        )
    }

    fn concluir(self) -> Result<Self, ErroMotor> {
        match self.estado.as_str() {
            "pronta" => Ok(self),
            "cancelada" => {
                if !self.erro.is_empty() {
                    tracing::info!("tarefa {} cancelada: {}", self.id, self.erro);
                }
                Err(ErroMotor::Cancelado)
            }
            _ => Err(ErroMotor::Motor {
                codigo: codigo_do_motivo(&self.motivo).unwrap_or(CodigoMotor::Interno),
                mensagem: if self.erro.is_empty() {
                    format!("a tarefa terminou como `{}`", self.estado)
                } else {
                    self.erro
                },
            }),
        }
    }

    fn informar(&self, tipo: Tipo, ctx: &Contexto) {
        let na_fila = self.estado == "na_fila";
        ctx.informar(Progresso {
            etapa: if !self.etapa.is_empty() {
                self.etapa.clone()
            } else if na_fila {
                "na fila do motor".into()
            } else {
                self.estado.clone()
            },
            fracao: self.progresso.filter(|_| !na_fila),
            posicao_fila: None,
            tarefa: Some(format!("{}:{}", tipo.nome(), self.id)),
        });
    }
}

/// Código de um `motivo` do contrato.
pub(super) fn codigo_do_motivo(motivo: &str) -> Option<CodigoMotor> {
    Some(match motivo {
        "consentimento_online" => CodigoMotor::ConsentimentoOnline,
        "sem_chave" | "chave_invalida" | "cota" | "limite_taxa" | "tempo_esgotado"
        | "provedor_fora" | "recusado" | "rede" | "provedor" => CodigoMotor::ProvedorOnline,
        "modelo_inexistente" => CodigoMotor::ModeloInexistente,
        "modelo_ausente" | "voz_indisponivel" => CodigoMotor::ModeloAusente,
        "licenca_nao_aceita" => CodigoMotor::LicencaNaoAceita,
        "sem_disco" => CodigoMotor::SemDisco,
        "sem_memoria" => CodigoMotor::SemMemoria,
        "sem_placa" => CodigoMotor::ModeloIndisponivel,
        "conteudo_recusado" => CodigoMotor::ConteudoRecusado,
        "pedido_recusado" => CodigoMotor::PedidoInvalido,
        _ => return None,
    })
}

async fn pedir_cancelamento(mut c: Cliente, tipo: Tipo, id: String) {
    let r = match tipo {
        Tipo::Imagem => c.cancelar_imagem(proto::PedidoTarefasImagem { id }).await,
        Tipo::Tresd => c.cancelar3d(proto::PedidoTarefas3d { id }).await,
        Tipo::Som => c.cancelar_som(proto::PedidoTarefasSom { id }).await,
    };
    if let Err(e) = r {
        tracing::warn!("o motor não aceitou o cancelamento: {}", e.message());
    }
}

/// Cancela a tarefa no motor se quem a pediu desistir (soltar o futuro).
struct CancelarAoSoltar {
    cliente: Cliente,
    tipo: Tipo,
    id: Option<String>,
}

impl Drop for CancelarAoSoltar {
    fn drop(&mut self) {
        if let Some(id) = self.id.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(pedir_cancelamento(self.cliente.clone(), self.tipo, id));
        }
    }
}

impl Grpc {
    async fn consultar(
        mut c: Cliente,
        tipo: Tipo,
        id: String,
    ) -> Result<Option<Tarefa>, tonic::Status> {
        Ok(match tipo {
            Tipo::Imagem => c
                .tarefas_imagem(proto::PedidoTarefasImagem { id })
                .await?
                .into_inner()
                .tarefas
                .into_iter()
                .next()
                .map(Into::into),
            Tipo::Tresd => c
                .tarefas3d(proto::PedidoTarefas3d { id })
                .await?
                .into_inner()
                .tarefas
                .into_iter()
                .next()
                .map(Into::into),
            Tipo::Som => c
                .tarefas_som(proto::PedidoTarefasSom { id })
                .await?
                .into_inner()
                .tarefas
                .into_iter()
                .next()
                .map(Into::into),
        })
    }

    /// Acompanha até o fim. Cancelar pede o cancelamento e espera a confirmação do motor.
    pub(super) async fn acompanhar<T: Into<Tarefa>>(
        &self,
        cliente: Cliente,
        tipo: Tipo,
        mut fluxo: Streaming<T>,
        ctx: &Contexto,
    ) -> Result<Tarefa, ErroMotor> {
        let mut guarda = CancelarAoSoltar {
            cliente: cliente.clone(),
            tipo,
            id: None,
        };
        let mut cancelando = false;
        let prazo = tokio::time::sleep(Duration::MAX / 4);
        tokio::pin!(prazo);
        loop {
            tokio::select! {
                m = fluxo.message() => match m {
                    Ok(Some(t)) => {
                        let t: Tarefa = t.into();
                        if t.terminou() {
                            guarda.id = None;
                            return if cancelando { Err(ErroMotor::Cancelado) } else { t.concluir() };
                        }
                        t.informar(tipo, ctx);
                        if guarda.id.is_none() {
                            guarda.id = Some(t.id.clone());
                            // O cancelamento chegou antes do id.
                            if cancelando {
                                pedir_cancelamento(cliente.clone(), tipo, t.id).await;
                            }
                        }
                    }
                    r => {
                        let Some(id) = guarda.id.clone() else {
                            return Err(match r {
                                Err(s) => self.falhou(s).await,
                                _ => ErroMotor::MotorIndisponivel(
                                    "o motor encerrou o pedido sem criar a tarefa".into(),
                                ),
                            });
                        };
                        if cancelando {
                            return Err(ErroMotor::Cancelado);
                        }
                        let r = self.reencontrar(tipo, id, ctx).await;
                        if !matches!(r, Err(ErroMotor::MotorIndisponivel(_))) {
                            guarda.id = None;
                        }
                        return r;
                    }
                },
                _ = ctx.cancelar.esperar(), if !cancelando => {
                    cancelando = true;
                    prazo.as_mut().reset(tokio::time::Instant::now() + PRAZO_CANCELAR);
                    if let Some(id) = guarda.id.clone() {
                        pedir_cancelamento(cliente.clone(), tipo, id).await;
                    }
                }
                _ = &mut prazo, if cancelando => {
                    guarda.id = None;
                    tracing::warn!("o motor não confirmou o cancelamento a tempo");
                    return Err(ErroMotor::Cancelado);
                }
            }
        }
    }

    /// O fluxo caiu, mas a tarefa segue no motor: acompanha por consulta.
    async fn reencontrar(
        &self,
        tipo: Tipo,
        id: String,
        ctx: &Contexto,
    ) -> Result<Tarefa, ErroMotor> {
        let mut perdidas = 0;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(CONSULTA) => {}
                _ = ctx.cancelar.esperar() => {
                    if let Ok(c) = self.cliente().await {
                        pedir_cancelamento(c, tipo, id).await;
                    }
                    return Err(ErroMotor::Cancelado);
                }
            }
            let r = match self.cliente().await {
                Ok(c) => match Self::consultar(c, tipo, id.clone()).await {
                    Ok(t) => Ok(t),
                    Err(s) => Err(self.falhou(s).await),
                },
                Err(e) => Err(e),
            };
            match r {
                Ok(Some(t)) if t.terminou() => return t.concluir(),
                Ok(Some(t)) => {
                    perdidas = 0;
                    t.informar(tipo, ctx);
                }
                Ok(None) => {
                    return Err(ErroMotor::Motor {
                        codigo: CodigoMotor::Interno,
                        mensagem: "o motor não tem mais a tarefa".into(),
                    });
                }
                Err(e) => {
                    perdidas += 1;
                    if perdidas >= CONSULTAS_PERDIDAS {
                        return Err(e);
                    }
                }
            }
        }
    }

    /// Custo de uma tarefa pelo nome dado no progresso (`3d:<id>`).
    pub(super) async fn custo_de(&self, tarefa: &str) -> Result<Option<Custo>, ErroMotor> {
        let achada = tarefa.split_once(':').and_then(|(t, id)| {
            let tipo = [Tipo::Imagem, Tipo::Tresd, Tipo::Som]
                .into_iter()
                .find(|x| x.nome() == t)?;
            Some((tipo, id.to_string()))
        });
        let desconhecida =
            || ErroMotor::PedidoInvalido(format!("o motor não conhece a tarefa `{tarefa}`"));
        let (tipo, id) = achada.ok_or_else(desconhecida)?;
        let c = self.cliente().await?;
        let t = match Self::consultar(c, tipo, id).await {
            Ok(t) => t.ok_or_else(desconhecida)?,
            Err(s) => return Err(self.falhou(s).await),
        };
        if !t.terminou() {
            return Ok(None);
        }
        Ok(Some(match t.provedor.as_str() {
            "" | "local" => Custo::Dolares(0.0),
            _ => t.custo_usd.map_or(Custo::Desconhecido, Custo::Dolares),
        }))
    }

    /// Baixa um arquivo de uma tarefa pronta.
    pub(super) async fn arquivo(
        &self,
        mut c: Cliente,
        tipo: Tipo,
        id: &str,
        nome: &str,
    ) -> Result<Vec<u8>, ErroMotor> {
        let (id, nome) = (id.to_string(), nome.to_string());
        let r = match tipo {
            Tipo::Imagem => {
                c.arquivo_imagem(proto::PedidoArquivoImagem { id, nome })
                    .await
            }
            Tipo::Tresd => c.arquivo3d(proto::PedidoArquivo3d { id, nome }).await,
            Tipo::Som => c.arquivo_som(proto::PedidoArquivoSom { id, nome }).await,
        };
        let mut fluxo = r.map_err(|s| traduzir(&s))?.into_inner();
        let (mut dados, mut total) = (Vec::new(), 0);
        while let Some(p) = fluxo.message().await.map_err(|s| traduzir(&s))? {
            total = p.total;
            dados.extend(p.dados);
        }
        if dados.is_empty() || dados.len() as u64 != total {
            return Err(ErroMotor::MotorIndisponivel(format!(
                "arquivo incompleto: {} de {total} bytes",
                dados.len()
            )));
        }
        Ok(dados)
    }
}
