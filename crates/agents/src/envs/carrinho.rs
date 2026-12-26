//! Carrinho com haste (o CartPole clássico de Barto, Sutton e Anderson), com força contínua.
//!
//! Dinâmica analítica (integração de Euler explícita, como no `CartPole-v1` do Gymnasium); serve
//! para validar terminação e reinício automático, que o pêndulo não tem.
//!
//! - Observação: `[x, ẋ, θ, θ̇]` (θ = 0 com a haste em pé).
//! - Ação: `[força]` em `[-1, 1]`, multiplicada por `forca_max` N.
//! - Recompensa: 1 por passo em pé.
//! - Termina quando `|x| > x_limite` ou `|θ| > theta_limite`; trunca em `passos_max`.

use super::{EnvParams, ParamReader};
use crate::env::{ActionSpec, AgentEnv, EnvError, Info, ObservationSpec, StepOutcome};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Parâmetros do carrinho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CarrinhoConfig {
    /// Gravidade, m/s².
    pub gravity: f32,
    /// Massa do carrinho, kg.
    pub cart_mass: f32,
    /// Massa da haste, kg.
    pub pole_mass: f32,
    /// Metade do comprimento da haste, m.
    pub half_length: f32,
    /// Força máxima, N.
    pub max_force: f32,
    /// Passo, s.
    pub dt: f32,
    /// Limite de posição do carrinho, m.
    pub x_limit: f32,
    /// Limite de inclinação da haste, rad.
    pub theta_limit: f32,
    /// Passos por episódio.
    pub max_steps: u32,
    /// Amplitude do estado inicial sorteado em `[-a, a]`.
    pub start_noise: f32,
}

impl Default for CarrinhoConfig {
    fn default() -> Self {
        Self {
            gravity: 9.8,
            cart_mass: 1.0,
            pole_mass: 0.1,
            half_length: 0.5,
            max_force: 10.0,
            dt: 0.02,
            x_limit: 2.4,
            theta_limit: 12.0f32.to_radians(),
            max_steps: 500,
            start_noise: 0.05,
        }
    }
}

impl CarrinhoConfig {
    /// Lê os parâmetros do registro: `gravidade`, `massa_carrinho`, `massa_haste`,
    /// `meio_comprimento`, `forca_max`, `dt`, `x_limite`, `theta_limite`, `passos_max`,
    /// `ruido_inicial`.
    pub fn from_params(p: &EnvParams) -> Result<Self, EnvError> {
        let mut c = Self::default();
        let mut r = ParamReader::new(p);
        r.non_negative("gravidade", &mut c.gravity)?;
        r.positive("massa_carrinho", &mut c.cart_mass)?;
        r.positive("massa_haste", &mut c.pole_mass)?;
        r.positive("meio_comprimento", &mut c.half_length)?;
        r.positive("forca_max", &mut c.max_force)?;
        r.positive("dt", &mut c.dt)?;
        r.positive("x_limite", &mut c.x_limit)?;
        r.positive("theta_limite", &mut c.theta_limit)?;
        r.count("passos_max", &mut c.max_steps)?;
        r.non_negative("ruido_inicial", &mut c.start_noise)?;
        r.finish()?;
        Ok(c)
    }
}

/// Estado dinâmico.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct CartState {
    x: f32,
    x_dot: f32,
    theta: f32,
    theta_dot: f32,
    steps: u32,
    last_force: f32,
}

/// Carrinho com haste (ver o módulo).
#[derive(Clone, Debug)]
pub struct Carrinho {
    config: CarrinhoConfig,
    state: CartState,
    obs_spec: ObservationSpec,
    act_spec: ActionSpec,
}

impl Carrinho {
    /// Novo carrinho parado no centro com a haste em pé.
    pub fn new(config: CarrinhoConfig) -> Self {
        let obs_spec = ObservationSpec::new(&[
            ("x", -2.0 * config.x_limit, 2.0 * config.x_limit),
            ("x_ponto", f32::NEG_INFINITY, f32::INFINITY),
            ("theta", -2.0 * config.theta_limit, 2.0 * config.theta_limit),
            ("theta_ponto", f32::NEG_INFINITY, f32::INFINITY),
        ]);
        let act_spec = ActionSpec::new(&[("forca", -1.0, 1.0)]);
        Self {
            config,
            state: CartState::default(),
            obs_spec,
            act_spec,
        }
    }

    /// Os parâmetros.
    pub fn config(&self) -> &CarrinhoConfig {
        &self.config
    }

    fn write_obs(&self, obs: &mut [f32]) {
        let s = &self.state;
        obs[0] = s.x;
        obs[1] = s.x_dot;
        obs[2] = s.theta;
        obs[3] = s.theta_dot;
    }
}

impl AgentEnv for Carrinho {
    fn name(&self) -> &str {
        "carrinho"
    }

    fn observation_spec(&self) -> &ObservationSpec {
        &self.obs_spec
    }

    fn action_spec(&self) -> &ActionSpec {
        &self.act_spec
    }

    fn reset_into(&mut self, seed: u64, obs: &mut [f32]) {
        let mut rng = DetRng::new(seed);
        let a = self.config.start_noise;
        self.state = CartState {
            x: rng.range_f32(-a, a),
            x_dot: rng.range_f32(-a, a),
            theta: rng.range_f32(-a, a),
            theta_dot: rng.range_f32(-a, a),
            steps: 0,
            last_force: 0.0,
        };
        self.write_obs(obs);
    }

    fn step_into(&mut self, action: &[f32], obs: &mut [f32]) -> StepOutcome {
        let c = &self.config;
        let a = action.first().copied().unwrap_or(0.0);
        let u = if a.is_nan() { 0.0 } else { a.clamp(-1.0, 1.0) };
        let force = u * c.max_force;
        let s = &mut self.state;
        let total_mass = c.cart_mass + c.pole_mass;
        let pole_ml = c.pole_mass * c.half_length;
        let (sin, cos) = s.theta.sin_cos();
        let temp = (force + pole_ml * s.theta_dot * s.theta_dot * sin) / total_mass;
        let theta_acc = (c.gravity * sin - cos * temp)
            / (c.half_length * (4.0 / 3.0 - c.pole_mass * cos * cos / total_mass));
        let x_acc = temp - pole_ml * theta_acc * cos / total_mass;
        s.x += c.dt * s.x_dot;
        s.x_dot += c.dt * x_acc;
        s.theta += c.dt * s.theta_dot;
        s.theta_dot += c.dt * theta_acc;
        s.steps += 1;
        s.last_force = force;
        let terminated = s.x.abs() > c.x_limit || s.theta.abs() > c.theta_limit;
        let truncated = !terminated && s.steps >= c.max_steps;
        self.write_obs(obs);
        StepOutcome {
            reward: 1.0,
            terminated,
            truncated,
        }
    }

    fn info(&self) -> Info {
        let mut i = Info::new();
        i.insert("forca".into(), self.state.last_force as f64);
        i.insert("passo".into(), self.state.steps as f64);
        i
    }

    fn save_state(&self) -> Result<Vec<u8>, EnvError> {
        postcard::to_allocvec(&self.state).map_err(|e| EnvError::State(e.to_string()))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), EnvError> {
        self.state = postcard::from_bytes(data).map_err(|e| EnvError::State(e.to_string()))?;
        Ok(())
    }
}
