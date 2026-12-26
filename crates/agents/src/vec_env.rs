//! Lote de N instâncias de um ambiente, passo em paralelo (rayon), com buffers planos prontos
//! para memória compartilhada.
//!
//! Buffers (todos linha a linha, instância `i` na linha `i`):
//! - observações `N × obs_dim` (`f32`);
//! - ações `N × act_dim` (`f32`), escritas por quem controla antes de [`VecEnv::step`];
//! - recompensas `N` (`f32`), `terminou` e `truncado` `N` (`u8`, 0 ou 1);
//! - observações finais `N × obs_dim`: a última observação do episódio que acabou neste passo
//!   (antes do reinício automático), como o `final_observation` do Gymnasium.
//!
//! Reinício automático: quando uma instância termina ou trunca, ela recomeça no mesmo passo com
//! o próximo seed da sua sequência, e a observação devolvida já é a do episódio novo.
//! Seeds: a instância `i` usa a sequência de `DetRng::new(seed).fork(i)`; o resultado não
//! depende da quantidade de fios.

use crate::env::{ActionSpec, AgentEnv, EnvError, EpisodeSummary, ObservationSpec};
use rayon::prelude::*;
use sim_core::DetRng;

/// Estado por instância que não vai para os buffers planos.
#[derive(Clone, Debug)]
struct Slot {
    seeds: DetRng,
    episode_return: f64,
    episode_steps: u32,
    episodes: u64,
    finished: Option<EpisodeSummary>,
}

impl Slot {
    fn new(base: &DetRng, index: usize) -> Self {
        Self {
            seeds: base.fork(index as u64),
            episode_return: 0.0,
            episode_steps: 0,
            episodes: 0,
            finished: None,
        }
    }
}

/// N instâncias de um ambiente, avançadas juntas.
pub struct VecEnv {
    envs: Vec<Box<dyn AgentEnv>>,
    slots: Vec<Slot>,
    obs_spec: ObservationSpec,
    act_spec: ActionSpec,
    obs_dim: usize,
    act_dim: usize,
    obs: Vec<f32>,
    final_obs: Vec<f32>,
    actions: Vec<f32>,
    rewards: Vec<f32>,
    terminated: Vec<u8>,
    truncated: Vec<u8>,
    auto_reset: bool,
    seed: u64,
    steps: u64,
}

impl std::fmt::Debug for VecEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VecEnv")
            .field("instancias", &self.envs.len())
            .field("obs_dim", &self.obs_dim)
            .field("act_dim", &self.act_dim)
            .field("passos", &self.steps)
            .finish()
    }
}

impl VecEnv {
    /// Lote a partir de instâncias já criadas (todas com as mesmas especificações).
    pub fn new(envs: Vec<Box<dyn AgentEnv>>, seed: u64) -> Result<Self, EnvError> {
        let first = envs
            .first()
            .ok_or_else(|| EnvError::InvalidParam("lote sem instâncias".into()))?;
        let obs_spec = first.observation_spec().clone();
        let act_spec = first.action_spec().clone();
        for (i, e) in envs.iter().enumerate() {
            if e.observation_spec() != &obs_spec || e.action_spec() != &act_spec {
                return Err(EnvError::Mismatch(format!(
                    "a instância {i} ({}) difere da instância 0",
                    e.name()
                )));
            }
        }
        let n = envs.len();
        let (od, ad) = (obs_spec.len(), act_spec.len());
        let base = DetRng::new(seed);
        Ok(Self {
            slots: (0..n).map(|i| Slot::new(&base, i)).collect(),
            envs,
            obs_spec,
            act_spec,
            obs_dim: od,
            act_dim: ad,
            obs: vec![0.0; n * od],
            final_obs: vec![0.0; n * od],
            actions: vec![0.0; n * ad],
            rewards: vec![0.0; n],
            terminated: vec![0; n],
            truncated: vec![0; n],
            auto_reset: true,
            seed,
            steps: 0,
        })
    }

    /// Lote de `n` instâncias criadas por `factory(i)`.
    pub fn from_factory(
        n: usize,
        seed: u64,
        mut factory: impl FnMut(usize) -> Result<Box<dyn AgentEnv>, EnvError>,
    ) -> Result<Self, EnvError> {
        let envs = (0..n).map(&mut factory).collect::<Result<Vec<_>, _>>()?;
        Self::new(envs, seed)
    }

    /// Lote de `n` instâncias de um ambiente registrado (ver [`crate::envs::make`]).
    pub fn make(
        name: &str,
        n: usize,
        params: &crate::envs::EnvParams,
        seed: u64,
    ) -> Result<Self, EnvError> {
        Self::from_factory(n, seed, |_| crate::envs::make(name, params))
    }

    /// Liga ou desliga o reinício automático (ligado por padrão).
    pub fn set_auto_reset(&mut self, on: bool) {
        self.auto_reset = on;
    }

    /// Quantidade de instâncias.
    pub fn len(&self) -> usize {
        self.envs.len()
    }

    /// Sem instâncias (nunca, depois de criado).
    pub fn is_empty(&self) -> bool {
        self.envs.is_empty()
    }

    /// Componentes da observação.
    pub fn obs_dim(&self) -> usize {
        self.obs_dim
    }

    /// Componentes da ação.
    pub fn act_dim(&self) -> usize {
        self.act_dim
    }

    /// Especificação das observações.
    pub fn observation_spec(&self) -> &ObservationSpec {
        &self.obs_spec
    }

    /// Especificação das ações.
    pub fn action_spec(&self) -> &ActionSpec {
        &self.act_spec
    }

    /// Passos dados pelo lote desde a criação.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Seed base.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Recomeça a sequência de seeds a partir de `seed` e reinicia todas as instâncias.
    pub fn reseed(&mut self, seed: u64) -> &[f32] {
        self.seed = seed;
        let base = DetRng::new(seed);
        for (i, s) in self.slots.iter_mut().enumerate() {
            *s = Slot::new(&base, i);
        }
        self.reset()
    }

    /// Reinicia todas as instâncias (próximo seed de cada uma) e devolve as observações.
    pub fn reset(&mut self) -> &[f32] {
        let od = self.obs_dim;
        self.envs
            .par_iter_mut()
            .zip(self.slots.par_iter_mut())
            .zip(self.obs.par_chunks_mut(od))
            .for_each(|((env, slot), obs)| {
                let seed = slot.seeds.next_u64();
                env.reset_into(seed, obs);
                slot.episode_return = 0.0;
                slot.episode_steps = 0;
                slot.finished = None;
            });
        self.rewards.fill(0.0);
        self.terminated.fill(0);
        self.truncated.fill(0);
        &self.obs
    }

    /// Ações para escrever antes de [`VecEnv::step`] (`N × act_dim`).
    pub fn actions_mut(&mut self) -> &mut [f32] {
        &mut self.actions
    }

    /// Ações atuais.
    pub fn actions(&self) -> &[f32] {
        &self.actions
    }

    /// Copia as ações e avança um passo.
    pub fn step_with(&mut self, actions: &[f32]) -> Result<(), EnvError> {
        if actions.len() != self.actions.len() {
            return Err(EnvError::Size {
                what: "ações do lote",
                expected: self.actions.len(),
                got: actions.len(),
            });
        }
        self.actions.copy_from_slice(actions);
        self.step();
        Ok(())
    }

    /// Avança todas as instâncias um passo com as ações de [`VecEnv::actions_mut`], em paralelo.
    pub fn step(&mut self) {
        let (od, ad) = (self.obs_dim, self.act_dim);
        let auto_reset = self.auto_reset;
        self.envs
            .par_iter_mut()
            .zip(self.slots.par_iter_mut())
            .zip(self.obs.par_chunks_mut(od))
            .zip(self.final_obs.par_chunks_mut(od))
            .zip(self.actions.par_chunks(ad))
            .zip(self.rewards.par_iter_mut())
            .zip(self.terminated.par_iter_mut())
            .zip(self.truncated.par_iter_mut())
            .for_each(|(((((((env, slot), obs), fin), act), rew), term), trunc)| {
                let r = env.step_into(act, obs);
                *rew = r.reward;
                *term = r.terminated as u8;
                *trunc = r.truncated as u8;
                slot.episode_return += r.reward as f64;
                slot.episode_steps += 1;
                slot.finished = None;
                if r.done() {
                    fin.copy_from_slice(obs);
                    slot.finished = Some(EpisodeSummary {
                        total_reward: slot.episode_return as f32,
                        steps: slot.episode_steps,
                        terminated: r.terminated,
                    });
                    slot.episodes += 1;
                    if auto_reset {
                        let seed = slot.seeds.next_u64();
                        env.reset_into(seed, obs);
                        slot.episode_return = 0.0;
                        slot.episode_steps = 0;
                    }
                }
            });
        self.steps += 1;
    }

    /// Observações (`N × obs_dim`).
    pub fn observations(&self) -> &[f32] {
        &self.obs
    }

    /// Observação da instância `i`.
    pub fn observation(&self, i: usize) -> &[f32] {
        &self.obs[i * self.obs_dim..(i + 1) * self.obs_dim]
    }

    /// Observações finais dos episódios que acabaram no último passo (`N × obs_dim`; só valem
    /// nas linhas com `terminou` ou `truncado`).
    pub fn final_observations(&self) -> &[f32] {
        &self.final_obs
    }

    /// Recompensas do último passo.
    pub fn rewards(&self) -> &[f32] {
        &self.rewards
    }

    /// `terminou` do último passo (0 ou 1).
    pub fn terminated(&self) -> &[u8] {
        &self.terminated
    }

    /// `truncado` do último passo (0 ou 1).
    pub fn truncated(&self) -> &[u8] {
        &self.truncated
    }

    /// Episódios que acabaram no último passo: `(instância, resumo)`, em ordem de instância.
    pub fn finished_episodes(&self) -> impl Iterator<Item = (usize, EpisodeSummary)> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.finished.map(|f| (i, f)))
    }

    /// Episódios completos por instância.
    pub fn episodes(&self, i: usize) -> u64 {
        self.slots[i].episodes
    }

    /// Retorno acumulado do episódio em curso da instância `i`.
    pub fn running_return(&self, i: usize) -> f64 {
        self.slots[i].episode_return
    }

    /// Acesso direto a uma instância (ex.: gravar estado).
    pub fn env(&self, i: usize) -> &dyn AgentEnv {
        self.envs[i].as_ref()
    }

    /// Acesso mutável a uma instância.
    pub fn env_mut(&mut self, i: usize) -> &mut dyn AgentEnv {
        self.envs[i].as_mut()
    }
}
