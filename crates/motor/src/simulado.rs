//! Motor simulado em memória, para testar quem conversa com o motor sem abrir nenhum.
//!
//! As respostas saem de um roteiro, uma por geração (de sessão ou avulsa), na ordem.

use crate::assets::{ArquivoGerado, Estimativa, PedidoAsset};
use crate::conversa::{
    Abertura, ChamadaFerramenta, EventoConversa, Mensagem, Motivo, PedidoPergunta, RespostaConversa,
};
use crate::erro::ErroMotor;
use crate::tipos::{Contexto, EstadoMotor, Funcao, ModeloInfo, Recurso, Uso};
use crate::transporte::{Futuro, SessaoTransporte, Transporte, ausente};
use serde_json::Value;
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

/// O que o motor faz numa geração.
#[derive(Clone, Debug)]
pub enum Passo {
    /// Responde.
    Resposta(RespostaConversa),
    /// Manda um pedaço de texto e a conexão cai (a sessão se perde).
    Queda,
    /// Falha com este erro.
    Erro(ErroMotor),
    /// Só termina quando for cancelado.
    AteCancelar,
}

impl Passo {
    /// Resposta de texto.
    pub fn texto(t: &str) -> Self {
        Self::Resposta(RespostaConversa {
            texto: t.into(),
            uso: Uso {
                entrada: 100,
                reusados: 0,
                saida: 20,
            },
            ..Default::default()
        })
    }

    /// Resposta que chama ferramentas.
    pub fn chamadas(cs: &[(&str, Value)]) -> Self {
        Self::Resposta(RespostaConversa {
            motivo: Motivo::Ferramenta,
            chamadas: cs
                .iter()
                .enumerate()
                .map(|(i, (nome, args))| ChamadaFerramenta {
                    id: format!("c{i}"),
                    nome: (*nome).into(),
                    argumentos: args.clone(),
                    ..Default::default()
                })
                .collect(),
            uso: Uso {
                entrada: 100,
                reusados: 0,
                saida: 20,
            },
            ..Default::default()
        })
    }
}

/// O que o motor viu e o que vai responder.
#[derive(Debug, Default)]
struct Interno {
    roteiro: VecDeque<Passo>,
    estado: EstadoMotor,
    estimativa: Option<Estimativa>,
    aberturas: Vec<Abertura>,
    conversa: Vec<Mensagem>,
    perguntas: Vec<PedidoPergunta>,
    gerados: Vec<PedidoAsset>,
}

/// Motor simulado. Clonar compartilha o estado.
#[derive(Clone, Debug, Default)]
pub struct MotorSimulado {
    interno: Arc<Mutex<Interno>>,
}

impl MotorSimulado {
    /// Motor com um roteiro.
    pub fn novo(roteiro: impl IntoIterator<Item = Passo>) -> Self {
        let m = Self::default();
        {
            let mut i = m.trava();
            i.roteiro = roteiro.into_iter().collect();
            i.estado.versao_protocolo = 1000;
            i.estado.versao_motor = "simulado".into();
            i.estado.modelos = vec![ModeloInfo {
                id: "padrao".into(),
                funcoes: [Funcao::Conversa].into(),
                padrao_em: [Funcao::Conversa].into(),
                online: Some(false),
                ..Default::default()
            }];
        }
        m
    }

    fn trava(&self) -> MutexGuard<'_, Interno> {
        self.interno.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Define os modelos anunciados (sem isto, um local chamado `padrao`).
    pub fn com_modelos(self, modelos: Vec<ModeloInfo>) -> Self {
        self.trava().estado.modelos = modelos;
        self
    }

    /// Liga a geração de arquivos, com esta estimativa.
    pub fn com_estimativa(self, e: Estimativa) -> Self {
        self.trava().estimativa = Some(e);
        self
    }

    /// Acrescenta passos ao roteiro.
    pub fn acrescentar(&self, passos: impl IntoIterator<Item = Passo>) {
        self.trava().roteiro.extend(passos);
    }

    /// Passos ainda não usados.
    pub fn restantes(&self) -> usize {
        self.trava().roteiro.len()
    }

    /// Sessões abertas até agora.
    pub fn aberturas(&self) -> Vec<Abertura> {
        self.trava().aberturas.clone()
    }

    /// As mensagens que a última sessão aberta tem no motor.
    pub fn conversa(&self) -> Vec<Mensagem> {
        self.trava().conversa.clone()
    }

    /// Perguntas avulsas recebidas.
    pub fn perguntas(&self) -> Vec<PedidoPergunta> {
        self.trava().perguntas.clone()
    }

    /// Gerações de arquivo recebidas.
    pub fn gerados(&self) -> Vec<PedidoAsset> {
        self.trava().gerados.clone()
    }

    async fn responder(
        &self,
        ctx: &Contexto,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) -> Result<RespostaConversa, ErroMotor> {
        let passo = self.trava().roteiro.pop_front();
        match passo {
            Some(Passo::Resposta(r)) => {
                if !r.texto.is_empty() {
                    eventos(EventoConversa::Texto(r.texto.clone()));
                }
                for c in &r.chamadas {
                    eventos(EventoConversa::Chamada(c.clone()));
                }
                Ok(r)
            }
            Some(Passo::Queda) => {
                eventos(EventoConversa::Texto("pedaço perdi".into()));
                Err(ErroMotor::MotorIndisponivel("queda simulada".into()))
            }
            Some(Passo::Erro(e)) => Err(e),
            Some(Passo::AteCancelar) => {
                ctx.cancelar.esperar().await;
                Err(ErroMotor::Cancelado)
            }
            None => Err(ErroMotor::Rpc("o roteiro do motor simulado acabou".into())),
        }
    }
}

impl Transporte for MotorSimulado {
    fn recursos(&self) -> BTreeSet<Recurso> {
        let mut r = BTreeSet::from([Recurso::Conversa]);
        if self.trava().estimativa.is_some() {
            r.extend([
                Recurso::Imagem,
                Recurso::Modelo3d,
                Recurso::Aperfeicoar3d,
                Recurso::Voz,
                Recurso::Musica,
                Recurso::Efeitos,
            ]);
        }
        r
    }

    fn protocolo(&self) -> u32 {
        self.trava().estado.versao_protocolo
    }

    fn endereco(&self) -> Option<String> {
        Some("simulado".into())
    }

    fn estado(&self) -> Futuro<'_, EstadoMotor> {
        Box::pin(async move { Ok(self.trava().estado.clone()) })
    }

    fn modelos(&self, _funcao: Option<Funcao>) -> Futuro<'_, Vec<ModeloInfo>> {
        Box::pin(async move { Ok(self.trava().estado.modelos.clone()) })
    }

    fn abrir(&self, abertura: Abertura, _ctx: Contexto) -> Futuro<'_, Box<dyn SessaoTransporte>> {
        Box::pin(async move {
            let mut i = self.trava();
            let padrao = || {
                let ms = &i.estado.modelos;
                ms.iter()
                    .find(|m| m.padrao_em.contains(&Funcao::Conversa))
                    .map(|m| m.id.clone())
                    .unwrap_or_default()
            };
            let modelo = abertura.modelo.clone().unwrap_or_else(padrao);
            i.aberturas.push(abertura);
            i.conversa.clear();
            Ok(Box::new(SessaoSimulada {
                motor: self.clone(),
                modelo,
            }) as Box<dyn SessaoTransporte>)
        })
    }

    fn perguntar<'a>(
        &'a self,
        pedido: PedidoPergunta,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa> {
        Box::pin(async move {
            self.trava().perguntas.push(pedido);
            self.responder(&ctx, eventos).await
        })
    }

    fn estimar<'a>(
        &'a self,
        _modelo: Option<String>,
        pedido: &'a PedidoAsset,
    ) -> Futuro<'a, Estimativa> {
        match self.trava().estimativa.clone() {
            Some(e) => Box::pin(async move { Ok(e) }),
            None => ausente(pedido.recurso(), 1000),
        }
    }

    fn gerar(
        &self,
        _modelo: Option<String>,
        pedido: PedidoAsset,
        _ctx: Contexto,
    ) -> Futuro<'_, ArquivoGerado> {
        Box::pin(async move {
            let mut i = self.trava();
            let e = i.estimativa.clone().unwrap_or_default();
            i.gerados.push(pedido);
            Ok(ArquivoGerado {
                dados: b"simulado".to_vec(),
                mime: "application/octet-stream".into(),
                extensao: "bin".into(),
                origem: e.origem,
                custo: e.custo,
                licenca: e.licenca,
                ..Default::default()
            })
        })
    }
}

struct SessaoSimulada {
    motor: MotorSimulado,
    modelo: String,
}

impl SessaoTransporte for SessaoSimulada {
    fn modelo(&self) -> &str {
        &self.modelo
    }

    fn adicionar(&mut self, mensagens: Vec<Mensagem>, _ctx: Contexto) -> Futuro<'_, ()> {
        Box::pin(async move {
            self.motor.trava().conversa.extend(mensagens);
            Ok(())
        })
    }

    fn gerar<'a>(
        &'a mut self,
        mensagens: Vec<Mensagem>,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa> {
        Box::pin(async move {
            self.motor.trava().conversa.extend(mensagens);
            let mut r = self.motor.responder(&ctx, eventos).await?;
            if r.origem.modelo.is_empty() {
                r.origem.modelo = self.modelo.clone();
            }
            Ok(r)
        })
    }

    fn fechar(&mut self) -> Futuro<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}
