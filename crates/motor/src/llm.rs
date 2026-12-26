//! Perguntas avulsas ao motor-llm: texto, JSON validado e a versão síncrona para a engine.
//!
//! Para conversa com ferramentas, use [`crate::Motor::conversar`]. Sem o motor aberto, as chamadas
//! devolvem [`ErroMotor::MotorIndisponivel`] rapidamente. O motor é local, mas o modelo padrão dele
//! pode ser online: [`Resposta::origem`] diz quem respondeu. As ferramentas internas do motor (busca
//! na web inclusive) ficam sempre desligadas.

use crate::conversa::{EventoConversa, Mensagem, Motivo, OpcoesConversa, PedidoPergunta};
use crate::fachada::Motor;
use crate::tipos::{Contexto, Custo, EstadoMotor, ModeloInfo, Origem};
use serde::de::DeserializeOwned;
use std::fmt;
use std::time::{Duration, Instant};

pub use crate::cancelamento::Cancelamento;
pub use crate::conexao::{Endereco, OpcoesConexao, PIPE_PADRAO, PORTA_PADRAO, VARIAVEL_ENDERECO};
pub use crate::erro::ErroMotor;
/// Nome antigo de [`ErroMotor`].
pub use crate::erro::ErroMotor as ErroLlm;
pub use crate::json::{extrair_json, validar_esquema};
#[doc(hidden)]
pub use crate::traducao::proto;

/// Teto de tokens quando [`OpcoesPergunta::max_tokens`] não diz (o padrão do motor, 256, corta).
const MAX_TOKENS: u32 = 2048;

/// Opções das perguntas.
#[derive(Clone, Debug, PartialEq)]
pub struct OpcoesPergunta {
    /// Modelo (vazio = o padrão do motor).
    pub modelo: Option<String>,
    /// Teto de tokens gerados.
    pub max_tokens: Option<u32>,
    /// Temperatura (0 = guloso, reprodutível).
    pub temperatura: Option<f32>,
    /// Corte top-k.
    pub top_k: Option<u32>,
    /// Corte top-p.
    pub top_p: Option<f32>,
    /// Semente do sorteio.
    pub semente: Option<u64>,
    /// Liga o raciocínio do modelo (quando ele tem).
    pub pensar: Option<bool>,
    /// Textos que encerram a geração.
    pub parar_em: Vec<String>,
    /// Prioridade na fila do motor (maior sai antes).
    pub prioridade: i32,
    /// Prazo total do pedido.
    pub prazo: Duration,
    /// Tentativas de [`MotorLlm::perguntar_json`] quando a resposta não valida.
    pub tentativas_json: u32,
}

impl Default for OpcoesPergunta {
    fn default() -> Self {
        Self {
            modelo: None,
            max_tokens: None,
            temperatura: None,
            top_k: None,
            top_p: None,
            semente: None,
            pensar: None,
            parar_em: Vec::new(),
            prioridade: 0,
            prazo: Duration::from_secs(120),
            tentativas_json: 2,
        }
    }
}

impl OpcoesPergunta {
    /// Resposta curta e reprodutível (temperatura 0, até `max_tokens`).
    pub fn curta(max_tokens: u32) -> Self {
        Self {
            max_tokens: Some(max_tokens),
            temperatura: Some(0.0),
            ..Self::default()
        }
    }
}

/// Resposta completa de uma pergunta.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resposta {
    /// O texto (sem o raciocínio).
    pub texto: String,
    /// O raciocínio, se o modelo pensou.
    pub pensamento: String,
    /// Por que parou.
    pub motivo: Motivo,
    /// Tokens gerados.
    pub tokens_gerados: u32,
    /// Tempo total no motor, ms.
    pub ms_total: f64,
    /// Quem respondeu e onde executou.
    pub origem: Origem,
    /// Custo.
    pub custo: Custo,
}

/// Cliente assíncrono de perguntas avulsas.
pub struct MotorLlm {
    motor: Motor,
    cache: Duration,
    disponibilidade: std::sync::Mutex<Option<(Instant, bool)>>,
}

impl fmt::Debug for MotorLlm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MotorLlm")
            .field("motor", &self.motor)
            .finish()
    }
}

impl Default for MotorLlm {
    fn default() -> Self {
        Self::new()
    }
}

impl MotorLlm {
    /// Cliente com a resolução padrão de endereço (variável, pipe, TCP).
    pub fn new() -> Self {
        Self::com_opcoes(None, OpcoesConexao::default())
    }

    /// Cliente para um endereço explícito.
    pub fn com_endereco(endereco: Endereco) -> Self {
        Self::com_opcoes(Some(endereco), OpcoesConexao::default())
    }

    /// Cliente com endereço (opcional) e opções.
    pub fn com_opcoes(endereco: Option<Endereco>, opcoes: OpcoesConexao) -> Self {
        let cache = opcoes.cache_disponibilidade;
        Self {
            cache,
            ..Self::com_motor(Motor::com_opcoes(endereco, opcoes))
        }
    }

    /// Cliente sobre um [`Motor`] existente, com as escolhas de modelo dele.
    pub fn com_motor(motor: Motor) -> Self {
        Self {
            motor,
            cache: OpcoesConexao::default().cache_disponibilidade,
            disponibilidade: std::sync::Mutex::new(None),
        }
    }

    /// O cliente completo.
    pub fn motor(&self) -> &Motor {
        &self.motor
    }

    /// Onde está conectado (ou `None` antes da primeira conexão).
    pub fn endereco(&self) -> Option<String> {
        self.motor.endereco()
    }

    /// O motor está no ar? Resultado reaproveitado por alguns segundos (barato de chamar sempre).
    pub async fn disponivel(&self) -> bool {
        let guardado = *self
            .disponibilidade
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((quando, v)) = guardado
            && quando.elapsed() < self.cache
        {
            return v;
        }
        let ok = self.saude().await.is_ok();
        *self
            .disponibilidade
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), ok));
        ok
    }

    /// Retrato do motor: versão, modelos, clientes, fila, memória e placas.
    pub async fn saude(&self) -> Result<EstadoMotor, ErroLlm> {
        self.motor.estado().await
    }

    /// Os modelos que o motor conhece.
    pub async fn modelos(&self) -> Result<Vec<ModeloInfo>, ErroLlm> {
        self.motor.modelos().await
    }

    /// Pergunta avulsa; devolve só o texto.
    pub async fn perguntar(
        &self,
        sistema: &str,
        prompt: &str,
        opcoes: &OpcoesPergunta,
    ) -> Result<String, ErroLlm> {
        Ok(self
            .perguntar_com(sistema, prompt, opcoes, None)
            .await?
            .texto)
    }

    /// Pergunta avulsa com cancelamento opcional; devolve a resposta completa.
    pub async fn perguntar_com(
        &self,
        sistema: &str,
        prompt: &str,
        opcoes: &OpcoesPergunta,
        cancelar: Option<&Cancelamento>,
    ) -> Result<Resposta, ErroLlm> {
        self.gerar(sistema, prompt, opcoes, None, cancelar).await
    }

    /// Resposta estruturada: pede JSON (com o esquema imposto pelo motor, se `esquema` não for
    /// `null`), valida contra o esquema e desserializa em `T`. Se não validar, pergunta de novo
    /// (até `opcoes.tentativas_json` vezes) mostrando o erro ao modelo.
    pub async fn perguntar_json<T: DeserializeOwned>(
        &self,
        sistema: &str,
        prompt: &str,
        esquema: &serde_json::Value,
        opcoes: &OpcoesPergunta,
    ) -> Result<T, ErroLlm> {
        let imposto = (!esquema.is_null()).then(|| esquema.clone());
        let sistema = if sistema.trim().is_empty() {
            "Responda somente com um JSON válido, sem texto antes ou depois.".to_string()
        } else {
            format!("{sistema}\n\nResponda somente com um JSON válido, sem texto antes ou depois.")
        };
        let mut pedido = prompt.to_string();
        let mut ultimo = None;
        for _ in 0..opcoes.tentativas_json.max(1) {
            let r = self
                .gerar(&sistema, &pedido, opcoes, imposto.clone(), None)
                .await?;
            let erro = match extrair_json(&r.texto) {
                Some(valor) => match validar_esquema(&valor, esquema, "$") {
                    Ok(()) => match serde_json::from_value::<T>(valor) {
                        Ok(t) => return Ok(t),
                        Err(e) => e.to_string(),
                    },
                    Err(e) => e,
                },
                None => "nenhum JSON na resposta".to_string(),
            };
            pedido = format!(
                "{prompt}\n\nSua resposta anterior foi recusada ({erro}). Responda de novo, só com o JSON."
            );
            ultimo = Some(ErroLlm::Json {
                erro,
                resposta: r.texto,
            });
        }
        Err(ultimo.unwrap_or(ErroLlm::Json {
            erro: "nenhuma tentativa".into(),
            resposta: String::new(),
        }))
    }

    async fn gerar(
        &self,
        sistema: &str,
        prompt: &str,
        opcoes: &OpcoesPergunta,
        esquema: Option<serde_json::Value>,
        cancelar: Option<&Cancelamento>,
    ) -> Result<Resposta, ErroLlm> {
        let pedido = PedidoPergunta {
            modelo: opcoes.modelo.clone(),
            sistema: sistema.to_string(),
            mensagens: vec![Mensagem::usuario(prompt)],
            opcoes: OpcoesConversa {
                max_tokens: opcoes.max_tokens.unwrap_or(MAX_TOKENS),
                temperatura: opcoes.temperatura,
                top_k: opcoes.top_k,
                top_p: opcoes.top_p,
                semente: opcoes.semente,
                pensar: opcoes.pensar,
                parar_em: opcoes.parar_em.clone(),
                prioridade: opcoes.prioridade,
            },
            esquema,
        };
        let ctx = Contexto::com_cancelamento(cancelar.cloned().unwrap_or_default());
        let ignorar = |_: EventoConversa| {};
        // Soltar o futuro no prazo fecha o fluxo, e o motor cancela a geração.
        let r = tokio::time::timeout(opcoes.prazo, self.motor.perguntar(pedido, &ctx, &ignorar))
            .await
            .map_err(|_| ErroLlm::TempoEsgotado(opcoes.prazo))??;
        Ok(Resposta {
            texto: r.texto,
            pensamento: r.pensamento,
            motivo: r.motivo,
            tokens_gerados: r.uso.saida,
            ms_total: r.ms,
            origem: r.origem,
            custo: r.custo,
        })
    }
}

/// Cliente síncrono: o [`MotorLlm`] com um runtime tokio próprio (para a engine, que é síncrona).
pub struct MotorLlmBloqueante {
    rt: tokio::runtime::Runtime,
    motor: MotorLlm,
}

impl fmt::Debug for MotorLlmBloqueante {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MotorLlmBloqueante")
            .field("motor", &self.motor)
            .finish()
    }
}

impl MotorLlmBloqueante {
    /// Cliente com a resolução padrão de endereço.
    pub fn new() -> Result<Self, ErroLlm> {
        Self::com(MotorLlm::new())
    }

    /// Envolve um cliente assíncrono.
    pub fn com(motor: MotorLlm) -> Result<Self, ErroLlm> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("motor-llm")
            .enable_all()
            .build()
            .map_err(|e| ErroLlm::Runtime(e.to_string()))?;
        Ok(Self { rt, motor })
    }

    /// O cliente assíncrono.
    pub fn motor(&self) -> &MotorLlm {
        &self.motor
    }

    /// Ver [`MotorLlm::disponivel`].
    pub fn disponivel(&self) -> bool {
        self.rt.block_on(self.motor.disponivel())
    }

    /// Ver [`MotorLlm::endereco`].
    pub fn endereco(&self) -> Option<String> {
        self.motor.endereco()
    }

    /// Ver [`MotorLlm::saude`].
    pub fn saude(&self) -> Result<EstadoMotor, ErroLlm> {
        self.rt.block_on(self.motor.saude())
    }

    /// Ver [`MotorLlm::modelos`].
    pub fn modelos(&self) -> Result<Vec<ModeloInfo>, ErroLlm> {
        self.rt.block_on(self.motor.modelos())
    }

    /// Ver [`MotorLlm::perguntar`].
    pub fn perguntar(
        &self,
        sistema: &str,
        prompt: &str,
        opcoes: &OpcoesPergunta,
    ) -> Result<String, ErroLlm> {
        self.rt
            .block_on(self.motor.perguntar(sistema, prompt, opcoes))
    }

    /// Ver [`MotorLlm::perguntar_com`].
    pub fn perguntar_com(
        &self,
        sistema: &str,
        prompt: &str,
        opcoes: &OpcoesPergunta,
        cancelar: Option<&Cancelamento>,
    ) -> Result<Resposta, ErroLlm> {
        self.rt
            .block_on(self.motor.perguntar_com(sistema, prompt, opcoes, cancelar))
    }

    /// Ver [`MotorLlm::perguntar_json`].
    pub fn perguntar_json<T: DeserializeOwned>(
        &self,
        sistema: &str,
        prompt: &str,
        esquema: &serde_json::Value,
        opcoes: &OpcoesPergunta,
    ) -> Result<T, ErroLlm> {
        self.rt
            .block_on(self.motor.perguntar_json(sistema, prompt, esquema, opcoes))
    }
}
