//! Pêndulo invertido sobre o `sim-core`: uma partícula fixa (pivô), uma móvel (massa) e uma
//! [`DistanceConstraint`] rígida entre elas, no modo 2D. A ação é o torque no pivô.
//!
//! Mesma tarefa do `Pendulum-v1` do Gymnasium (levantar o pêndulo e equilibrá-lo em pé), mas com
//! a física da engine: gravidade, restrição XPBD e limite de velocidade do solver.
//!
//! - Ângulo `θ` medido a partir da vertical para cima (θ = 0 em pé), positivo no sentido horário
//!   (a massa fica em `L·(sen θ, cos θ)` em relação ao pivô).
//! - Observação: `[cos θ, sen θ, θ̇]`.
//! - Ação: `[torque]` em `[-torque_max, torque_max]` N·m, aplicado como força tangencial na massa.
//!   O padrão de 4 N·m dá, com a massa pontual, a mesma razão torque/gravidade do `Pendulum-v1`
//!   (que é uma barra: inércia `m·l²/3`): não dá para subir direto, é preciso balançar.
//! - Recompensa: `-(θ² + 0,1·θ̇² + 0,001·torque²)`, com θ normalizado em `[-π, π]`.
//! - Episódio: truncado em `passos_max` passos; nunca termina antes.

use super::{EnvParams, ParamReader};
use crate::env::{ActionSpec, AgentEnv, EnvError, Info, ObservationSpec, StepOutcome};
use serde::{Deserialize, Serialize};
use sim_core::{
    DetRng, Dim, DistanceConstraint, ParticleDesc, ParticleFlags, Sim, SimConfig, Vec3,
};
use std::f32::consts::PI;

/// Parâmetros do pêndulo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PenduloConfig {
    /// Comprimento da haste, m.
    pub length: f32,
    /// Massa na ponta, kg.
    pub mass: f32,
    /// Gravidade, m/s².
    pub gravity: f32,
    /// Passo de controle, s.
    pub dt: f32,
    /// Subpassos do solver por passo.
    pub substeps: u32,
    /// Torque máximo, N·m.
    pub max_torque: f32,
    /// Velocidade angular máxima, rad/s.
    pub max_speed: f32,
    /// Passos por episódio.
    pub max_steps: u32,
    /// Ângulo inicial sorteado em `[-ângulo, ângulo]`, rad.
    pub start_angle: f32,
    /// Velocidade inicial sorteada em `[-vel, vel]`, rad/s.
    pub start_speed: f32,
}

impl Default for PenduloConfig {
    fn default() -> Self {
        Self {
            length: 1.0,
            mass: 1.0,
            gravity: 9.81,
            dt: 0.05,
            substeps: 8,
            max_torque: 4.0,
            max_speed: 8.0,
            max_steps: 200,
            start_angle: PI,
            start_speed: 1.0,
        }
    }
}

impl PenduloConfig {
    /// Lê os parâmetros do registro: `comprimento`, `massa`, `gravidade`, `dt`, `subpassos`,
    /// `torque_max`, `vel_max`, `passos_max`, `angulo_inicial`, `vel_inicial`.
    pub fn from_params(p: &EnvParams) -> Result<Self, EnvError> {
        let mut c = Self::default();
        let mut r = ParamReader::new(p);
        r.positive("comprimento", &mut c.length)?;
        r.positive("massa", &mut c.mass)?;
        r.non_negative("gravidade", &mut c.gravity)?;
        r.positive("dt", &mut c.dt)?;
        r.count("subpassos", &mut c.substeps)?;
        r.positive("torque_max", &mut c.max_torque)?;
        r.positive("vel_max", &mut c.max_speed)?;
        r.count("passos_max", &mut c.max_steps)?;
        r.non_negative("angulo_inicial", &mut c.start_angle)?;
        r.non_negative("vel_inicial", &mut c.start_speed)?;
        r.finish()?;
        Ok(c)
    }
}

/// Estado gravado por [`AgentEnv::save_state`] (mesma ordem de campos que [`PenduloStateRef`]).
#[derive(Deserialize)]
struct PenduloState {
    sim: Sim,
    steps: u32,
    last_torque: f32,
    last_cost: f32,
}

/// Vista emprestada do estado, para gravar sem clonar a simulação.
#[derive(Serialize)]
struct PenduloStateRef<'a> {
    sim: &'a Sim,
    steps: u32,
    last_torque: f32,
    last_cost: f32,
}

/// Pêndulo invertido (ver o módulo).
pub struct Pendulo {
    config: PenduloConfig,
    sim: Sim,
    bob: u32,
    steps: u32,
    last_torque: f32,
    last_cost: f32,
    obs_spec: ObservationSpec,
    act_spec: ActionSpec,
}

impl std::fmt::Debug for Pendulo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pendulo")
            .field("config", &self.config)
            .field("passos", &self.steps)
            .field("theta", &self.theta())
            .finish()
    }
}

/// Ângulo levado a `[-π, π]`.
fn wrap_angle(a: f32) -> f32 {
    (a + PI).rem_euclid(2.0 * PI) - PI
}

impl Pendulo {
    /// Novo pêndulo (já em repouso em pé; chame `reset` para sortear o início).
    pub fn new(config: PenduloConfig) -> Self {
        let sim_config = SimConfig {
            dim: Dim::D2,
            dt: config.dt,
            substeps: config.substeps.max(1),
            iterations: 1,
            gravity: Vec3::new(0.0, -config.gravity, 0.0),
            max_velocity: config.max_speed * config.length,
            seed: 0,
            thermal: false,
            bounds: None,
            // Subpassos fixos (o mesmo custo em todo passo) e vácuo, como no Pendulum-v1.
            adaptive_substeps: false,
            air_density: 0.0,
            ..SimConfig::default()
        };
        let mut sim = Sim::new(sim_config);
        let pivot = sim.spawn_particle(ParticleDesc {
            pos: Vec3::ZERO,
            radius: 0.02,
            flags: ParticleFlags::FIXED.with(ParticleFlags::NO_COLLIDE),
            ..ParticleDesc::default()
        });
        let bob = sim.spawn_particle(ParticleDesc {
            pos: Vec3::new(0.0, config.length, 0.0),
            mass: config.mass,
            radius: 0.05,
            flags: ParticleFlags::NO_COLLIDE,
            ..ParticleDesc::default()
        });
        sim.add_distance(DistanceConstraint::new(pivot, bob, config.length, 0.0));
        let obs_spec = ObservationSpec::new(&[
            ("cos_theta", -1.0, 1.0),
            ("sen_theta", -1.0, 1.0),
            ("theta_ponto", -config.max_speed, config.max_speed),
        ]);
        let act_spec = ActionSpec::new(&[("torque", -config.max_torque, config.max_torque)]);
        Self {
            config,
            sim,
            bob,
            steps: 0,
            last_torque: 0.0,
            last_cost: 0.0,
            obs_spec,
            act_spec,
        }
    }

    /// Os parâmetros.
    pub fn config(&self) -> &PenduloConfig {
        &self.config
    }

    /// A simulação por baixo (leitura).
    pub fn sim(&self) -> &Sim {
        &self.sim
    }

    /// Ângulo atual, rad, em `[-π, π]` (0 = em pé).
    pub fn theta(&self) -> f32 {
        let p = self.sim.particles.pos[self.bob as usize];
        p.x.atan2(p.y)
    }

    /// Velocidade angular atual, rad/s.
    pub fn theta_dot(&self) -> f32 {
        let p = self.sim.particles.pos[self.bob as usize];
        let v = self.sim.particles.vel[self.bob as usize];
        let r2 = (p.x * p.x + p.y * p.y).max(1e-9);
        (p.y * v.x - p.x * v.y) / r2
    }

    fn write_obs(&self, obs: &mut [f32]) {
        let th = self.theta();
        obs[0] = th.cos();
        obs[1] = th.sin();
        obs[2] = self.theta_dot();
    }

    /// Coloca a massa no ângulo e na velocidade angular dados.
    pub fn set_state(&mut self, theta: f32, theta_dot: f32) {
        let l = self.config.length;
        let (s, c) = theta.sin_cos();
        let pos = Vec3::new(l * s, l * c, 0.0);
        let vel = Vec3::new(l * theta_dot * c, -l * theta_dot * s, 0.0);
        let b = self.bob as usize;
        let p = &mut self.sim.particles;
        p.pos[b] = pos;
        p.prev[b] = pos;
        p.vel[b] = vel;
    }
}

impl AgentEnv for Pendulo {
    fn name(&self) -> &str {
        "pendulo"
    }

    fn observation_spec(&self) -> &ObservationSpec {
        &self.obs_spec
    }

    fn action_spec(&self) -> &ActionSpec {
        &self.act_spec
    }

    fn reset_into(&mut self, seed: u64, obs: &mut [f32]) {
        let mut rng = DetRng::new(seed);
        let th = rng.range_f32(-self.config.start_angle, self.config.start_angle);
        let w = rng.range_f32(-self.config.start_speed, self.config.start_speed);
        self.sim.rng = rng;
        self.sim.time = 0.0;
        self.sim.step_index = 0;
        self.sim.events.clear();
        self.set_state(th, w);
        self.steps = 0;
        self.last_torque = 0.0;
        self.last_cost = 0.0;
        self.write_obs(obs);
    }

    fn step_into(&mut self, action: &[f32], obs: &mut [f32]) -> StepOutcome {
        let a = action.first().copied().unwrap_or(0.0);
        let torque = if a.is_nan() {
            0.0
        } else {
            a.clamp(-self.config.max_torque, self.config.max_torque)
        };
        let th = self.theta();
        let w = self.theta_dot();
        let cost = wrap_angle(th).powi(2) + 0.1 * w * w + 0.001 * torque * torque;
        // Torque como força tangencial constante durante o passo (impulso no início).
        let l = self.config.length;
        let tangent = Vec3::new(th.cos(), -th.sin(), 0.0);
        let dv = torque / (l * self.config.mass) * self.config.dt;
        self.sim.particles.vel[self.bob as usize] += tangent * dv;
        self.sim.step();
        self.steps += 1;
        self.last_torque = torque;
        self.last_cost = cost;
        self.write_obs(obs);
        StepOutcome {
            reward: -cost,
            terminated: false,
            truncated: self.steps >= self.config.max_steps,
        }
    }

    fn info(&self) -> Info {
        let mut i = Info::new();
        i.insert("theta".into(), self.theta() as f64);
        i.insert("theta_ponto".into(), self.theta_dot() as f64);
        i.insert("torque".into(), self.last_torque as f64);
        i.insert("custo".into(), self.last_cost as f64);
        i.insert("passo".into(), self.steps as f64);
        i
    }

    fn save_state(&self) -> Result<Vec<u8>, EnvError> {
        let st = PenduloStateRef {
            sim: &self.sim,
            steps: self.steps,
            last_torque: self.last_torque,
            last_cost: self.last_cost,
        };
        postcard::to_allocvec(&st).map_err(|e| EnvError::State(e.to_string()))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), EnvError> {
        let st: PenduloState =
            postcard::from_bytes(data).map_err(|e| EnvError::State(e.to_string()))?;
        if st.sim.particles.len() <= self.bob as usize {
            return Err(EnvError::State("estado de outro ambiente".into()));
        }
        self.sim = st.sim;
        self.steps = st.steps;
        self.last_torque = st.last_torque;
        self.last_cost = st.last_cost;
        Ok(())
    }
}
