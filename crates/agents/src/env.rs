//! Interface de agente genérica (sem mundo): especificação de observações e ações, a trait
//! [`AgentEnv`] no estilo Gym e um executor de episódios.
//!
//! Convenções:
//! - observações e ações são vetores `f32` de tamanho fixo, descritos por [`ObservationSpec`] e
//!   [`ActionSpec`] (nomes e faixas);
//! - `reset(seed)` começa um episódio de forma determinística a partir do seed;
//! - `step(ações)` avança um passo fixo e devolve observação, recompensa, `terminou` (fim natural:
//!   queda, morte, objetivo) e `truncado` (limite de tempo);
//! - as políticas ([`Mlp`]) produzem ações normalizadas em `[-1, 1]`, levadas à faixa do ambiente
//!   por [`ActionSpec::from_unit`].

use crate::policy::{Mlp, Scratch};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::collections::BTreeMap;

/// Observação de um agente.
pub type Obs = Vec<f32>;

/// Informações extras de um passo (ordem estável das chaves).
pub type Info = BTreeMap<String, f64>;

/// Erros da interface de agente.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EnvError {
    /// Ambiente não registrado.
    #[error("ambiente desconhecido: \"{0}\" (registrados: {1})")]
    UnknownEnv(String, String),
    /// Parâmetro de criação inválido.
    #[error("parâmetro inválido: {0}")]
    InvalidParam(String),
    /// Vetor com tamanho diferente do especificado.
    #[error("{what} com tamanho {got}, esperado {expected}")]
    Size {
        /// O que veio errado (ações, observações...).
        what: &'static str,
        /// Esperado.
        expected: usize,
        /// Recebido.
        got: usize,
    },
    /// Instâncias de um lote com especificações diferentes.
    #[error("as instâncias do lote têm especificações diferentes: {0}")]
    Mismatch(String),
    /// Operação não suportada por este ambiente.
    #[error("operação não suportada por este ambiente: {0}")]
    Unsupported(&'static str),
    /// Falha ao gravar ou ler o estado (snapshot).
    #[error("estado inválido: {0}")]
    State(String),
    /// Falha do mundo (montar a cena, restaurar, aplicar a ação).
    #[error("mundo: {0}")]
    Mundo(String),
}

/// Observações: um vetor de tamanho fixo, com nome e faixa esperada de cada componente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ObservationSpec {
    /// Nome de cada componente (ex.: `cos_theta`).
    pub names: Vec<String>,
    /// Limite inferior esperado (pode ser `-inf`).
    pub low: Vec<f32>,
    /// Limite superior esperado (pode ser `+inf`).
    pub high: Vec<f32>,
}

impl ObservationSpec {
    /// A partir de `(nome, mínimo, máximo)`.
    pub fn new(entries: &[(&str, f32, f32)]) -> Self {
        Self {
            names: entries.iter().map(|e| e.0.to_string()).collect(),
            low: entries.iter().map(|e| e.1).collect(),
            high: entries.iter().map(|e| e.2).collect(),
        }
    }

    /// Quantidade de componentes.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Sem componentes.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

/// Natureza das ações.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ActionKind {
    /// Valores contínuos na faixa de cada componente (forças, torques).
    #[default]
    Continuous,
    /// Ativação de cada músculo, de 0 a 1.
    MuscleActivation,
}

/// Ações: vetor de tamanho fixo, com nome e faixa de cada componente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionSpec {
    /// Nome de cada componente (ex.: `torque`, `vasti_r`).
    pub names: Vec<String>,
    /// Mínimo de cada componente.
    pub low: Vec<f32>,
    /// Máximo de cada componente.
    pub high: Vec<f32>,
    /// Natureza.
    pub kind: ActionKind,
}

impl ActionSpec {
    /// Ações contínuas a partir de `(nome, mínimo, máximo)`.
    pub fn new(entries: &[(&str, f32, f32)]) -> Self {
        Self {
            names: entries.iter().map(|e| e.0.to_string()).collect(),
            low: entries.iter().map(|e| e.1).collect(),
            high: entries.iter().map(|e| e.2).collect(),
            kind: ActionKind::Continuous,
        }
    }

    /// Ativações musculares (0 a 1), uma por músculo.
    pub fn muscles(names: &[&str]) -> Self {
        Self {
            names: names.iter().map(|n| n.to_string()).collect(),
            low: vec![0.0; names.len()],
            high: vec![1.0; names.len()],
            kind: ActionKind::MuscleActivation,
        }
    }

    /// Quantidade de componentes.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Sem componentes.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Prende cada componente à sua faixa (NaN vira o meio da faixa).
    pub fn clip(&self, action: &mut [f32]) {
        for ((a, lo), hi) in action.iter_mut().zip(&self.low).zip(&self.high) {
            *a = if a.is_nan() {
                0.5 * (lo + hi)
            } else {
                a.clamp(*lo, *hi)
            };
        }
    }

    /// Leva ações normalizadas em `[-1, 1]` (saída de política) à faixa de cada componente.
    pub fn from_unit(&self, unit: &[f32], out: &mut [f32]) {
        for (((o, u), lo), hi) in out.iter_mut().zip(unit).zip(&self.low).zip(&self.high) {
            let u = if u.is_nan() { 0.0 } else { u.clamp(-1.0, 1.0) };
            *o = lo + (u + 1.0) * 0.5 * (hi - lo);
        }
    }

    /// Sorteia uma ação uniforme na faixa.
    pub fn sample(&self, rng: &mut DetRng, out: &mut [f32]) {
        for ((o, lo), hi) in out.iter_mut().zip(&self.low).zip(&self.high) {
            *o = rng.range_f32(*lo, *hi);
        }
    }
}

/// Resultado de um passo sem alocação (a observação vai para o buffer de quem chamou).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StepOutcome {
    /// Recompensa do passo.
    pub reward: f32,
    /// Fim natural do episódio.
    pub terminated: bool,
    /// Fim por limite de tempo.
    pub truncated: bool,
}

impl StepOutcome {
    /// O episódio acabou (terminou ou truncou).
    pub fn done(&self) -> bool {
        self.terminated || self.truncated
    }
}

/// Resultado de um passo, no estilo Gym.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StepResult {
    /// Observação depois do passo.
    pub obs: Obs,
    /// Recompensa do passo.
    pub reward: f32,
    /// Fim natural do episódio.
    pub terminated: bool,
    /// Fim por limite de tempo.
    pub truncated: bool,
    /// Informações extras.
    pub info: Info,
}

/// Um ambiente de agente (uma instância). Os métodos obrigatórios trabalham sem alocação, com
/// buffers de quem chama; `reset`/`step` no estilo Gym vêm prontos em cima deles.
///
/// Determinismo: o mesmo seed e as mesmas ações devem dar exatamente as mesmas observações e
/// recompensas.
pub trait AgentEnv: Send {
    /// Nome registrado (ex.: `pendulo`).
    fn name(&self) -> &str;

    /// Especificação das observações.
    fn observation_spec(&self) -> &ObservationSpec;

    /// Especificação das ações.
    fn action_spec(&self) -> &ActionSpec;

    /// Começa um episódio e escreve a primeira observação em `obs`.
    fn reset_into(&mut self, seed: u64, obs: &mut [f32]);

    /// Avança um passo com `action` e escreve a nova observação em `obs`.
    fn step_into(&mut self, action: &[f32], obs: &mut [f32]) -> StepOutcome;

    /// Informações extras do último passo (vazio por padrão).
    fn info(&self) -> Info {
        Info::new()
    }

    /// Começa um episódio (estilo Gym).
    fn reset(&mut self, seed: u64) -> Obs {
        let mut obs = vec![0.0; self.observation_spec().len()];
        self.reset_into(seed, &mut obs);
        obs
    }

    /// Avança um passo (estilo Gym).
    fn step(&mut self, action: &[f32]) -> StepResult {
        let mut obs = vec![0.0; self.observation_spec().len()];
        let r = self.step_into(action, &mut obs);
        StepResult {
            obs,
            reward: r.reward,
            terminated: r.terminated,
            truncated: r.truncated,
            info: self.info(),
        }
    }

    /// Grava o estado completo (para repetir um episódio a partir daqui).
    fn save_state(&self) -> Result<Vec<u8>, EnvError> {
        Err(EnvError::Unsupported("save_state"))
    }

    /// Restaura um estado gravado por [`AgentEnv::save_state`].
    fn load_state(&mut self, _data: &[u8]) -> Result<(), EnvError> {
        Err(EnvError::Unsupported("load_state"))
    }
}

/// Resumo de um episódio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EpisodeSummary {
    /// Soma das recompensas.
    pub total_reward: f32,
    /// Passos dados.
    pub steps: u32,
    /// Terminou por fim natural (e não por limite de tempo).
    pub terminated: bool,
}

/// Roda um episódio com a política (ações normalizadas em `[-1, 1]`), até terminar, truncar ou
/// `max_steps` (se dado). Reaproveita os buffers de `buffers` entre chamadas.
pub fn run_episode(
    env: &mut dyn AgentEnv,
    policy: &Mlp,
    seed: u64,
    max_steps: Option<u32>,
    buffers: &mut EpisodeBuffers,
) -> EpisodeSummary {
    let od = env.observation_spec().len();
    let ad = env.action_spec().len();
    buffers.ensure(od, ad);
    let EpisodeBuffers {
        obs,
        unit,
        action,
        scratch,
    } = buffers;
    env.reset_into(seed, &mut obs[..od]);
    let mut s = EpisodeSummary::default();
    let limit = max_steps.unwrap_or(u32::MAX);
    while s.steps < limit {
        policy.forward(&obs[..od], &mut unit[..ad], scratch);
        env.action_spec().from_unit(&unit[..ad], &mut action[..ad]);
        let r = env.step_into(&action[..ad], &mut obs[..od]);
        s.total_reward += r.reward;
        s.steps += 1;
        if r.done() {
            s.terminated = r.terminated;
            break;
        }
    }
    s
}

/// Retorno médio de `episodes` episódios, com seeds derivados de `seed` (determinístico).
pub fn mean_return(env: &mut dyn AgentEnv, policy: &Mlp, seed: u64, episodes: u32) -> f32 {
    let mut buffers = EpisodeBuffers::default();
    let mut rng = DetRng::new(seed);
    let n = episodes.max(1);
    let mut total = 0.0f64;
    for _ in 0..n {
        total += run_episode(env, policy, rng.next_u64(), None, &mut buffers).total_reward as f64;
    }
    (total / n as f64) as f32
}

/// Buffers reaproveitados por [`run_episode`].
#[derive(Clone, Debug, Default)]
pub struct EpisodeBuffers {
    obs: Vec<f32>,
    unit: Vec<f32>,
    action: Vec<f32>,
    scratch: Scratch,
}

impl EpisodeBuffers {
    fn ensure(&mut self, od: usize, ad: usize) {
        if self.obs.len() < od {
            self.obs.resize(od, 0.0);
        }
        if self.unit.len() < ad {
            self.unit.resize(ad, 0.0);
            self.action.resize(ad, 0.0);
        }
    }
}
