//! Modelo de Hill (curvas de referência) e dinâmica de ativação dos músculos.
//!
//! O solver do `sim-core` resolve cada `MuscleConstraint` como distância ativa: comprimento-alvo
//! `L* = (L₀ − Lₜ)(1 − a·c) + Lₜ` e força limitada por `a · F_max · f_l · f_v`. Aqui ficam as
//! mesmas curvas (para sensores, depuração e exemplos) e a dinâmica excitação → ativação
//! (Thelen 2003), que o controlador ou a IA usam para comandar os músculos.

use crate::instance::BodyInstance;
use serde::{Deserialize, Serialize};
use sim_core::{MuscleConstraint, Sim};

/// Largura da curva ativa força-comprimento (mesma constante do solver).
pub const FL_WIDTH: f32 = 0.45;
/// Deformação da fibra em que a força passiva vale a isométrica máxima.
pub const PASSIVE_STRAIN: f32 = 0.6;
/// Fator exponencial da curva passiva.
pub const PASSIVE_SHAPE: f32 = 4.0;
/// Constante de curvatura da curva força-velocidade concêntrica (Hill).
pub const FV_CURVATURE: f32 = 0.25;
/// Força excêntrica máxima relativa.
pub const FV_ECCENTRIC_MAX: f32 = 1.8;
/// Velocidade máxima de encurtamento usada pelo solver, fibras ótimas por segundo.
pub const SOLVER_VMAX: f32 = 10.0;

/// Curva ativa força-comprimento: `exp(−((l̃ − 1)/w)²)`, com `l̃` = fibra / fibra ótima.
pub fn active_force_length(l_norm: f32) -> f32 {
    let x = (l_norm - 1.0) / FL_WIDTH;
    (-x * x).exp()
}

/// Curva passiva força-comprimento (zero abaixo do comprimento ótimo).
pub fn passive_force_length(l_norm: f32) -> f32 {
    if l_norm <= 1.0 {
        return 0.0;
    }
    let x = ((l_norm - 1.0) / PASSIVE_STRAIN).min(3.0);
    ((PASSIVE_SHAPE * x).exp() - 1.0) / (PASSIVE_SHAPE.exp() - 1.0)
}

/// Curva força-velocidade; `v_norm` = velocidade da fibra / velocidade máxima
/// (negativa = encurtando). Concêntrica: hipérbole de Hill; excêntrica: satura em 1,8.
pub fn force_velocity(v_norm: f32) -> f32 {
    if v_norm <= 0.0 {
        let v = v_norm.max(-1.0);
        ((1.0 + v) / (1.0 - v / FV_CURVATURE)).max(0.0)
    } else {
        1.0 + (FV_ECCENTRIC_MAX - 1.0) * v_norm / (v_norm + 0.18)
    }
}

/// Força total da fibra (ativa + passiva), N.
pub fn hill_force(max_force: f32, activation: f32, l_norm: f32, v_norm: f32) -> f32 {
    max_force
        * (activation.clamp(0.0, 1.0) * active_force_length(l_norm) * force_velocity(v_norm)
            + passive_force_length(l_norm))
}

/// Comprimento-alvo do músculo para a ativação dada (mesma fórmula do solver).
pub fn target_length(m: &MuscleConstraint, activation: f32) -> f32 {
    (m.optimal_length - m.tendon_slack) * (1.0 - activation.clamp(0.0, 1.0) * m.max_contraction)
        + m.tendon_slack
}

/// Ativação que faz o comprimento-alvo valer `length` (0 a 1).
pub fn activation_for_length(m: &MuscleConstraint, length: f32) -> f32 {
    let fiber = (m.optimal_length - m.tendon_slack).max(1e-6);
    let c = m.max_contraction.max(1e-6);
    ((1.0 - (length - m.tendon_slack) / fiber) / c).clamp(0.0, 1.0)
}

/// Dinâmica de ativação: excitação (comando neural, 0 a 1) → ativação (0 a 1) com constantes
/// de tempo diferentes para ativar e desativar (Thelen 2003).
///
/// **Postura e força separadas.** O solver resolve o músculo como distância ativa com
/// comprimento-alvo `L* = fibra·(1 − a·c) + folga`: no modelo λ puro a ativação `a` dá ao mesmo
/// tempo a postura (`L*`) e o teto de força (`a·F`), então segurar uma articulação dobrada sob
/// carga (joelho agachado: extensor comprido) dá ativação baixa justamente no músculo que
/// precisa de força. Se a excitação vier com `2n` valores (`n` músculos), a segunda metade é o
/// **comando de postura** `λ` (a ativação que o modelo λ usaria para a pose-alvo) e a primeira a
/// **força** (excitação → ativação, teto `a·F`); [`MuscleDriver::apply`] ajusta a contração
/// máxima `c` de cada trecho para `c₀·λ/a`, de modo que `L*` seja o da postura com a força que a
/// ativação dá. Com `n` valores, `c = c₀` (modelo λ puro, como as ações externas e a IA usam).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MuscleDriver {
    /// Última excitação recebida, por músculo.
    pub excitation: Vec<f32>,
    /// Ativação atual, por músculo.
    pub activation: Vec<f32>,
    /// Comando de postura por músculo (vazio = modelo λ puro).
    pub posture: Vec<f32>,
    /// Constante de tempo de ativação, s.
    pub tau_activation: f32,
    /// Constante de tempo de desativação, s.
    pub tau_deactivation: f32,
}

impl Default for MuscleDriver {
    fn default() -> Self {
        Self::new(0)
    }
}

impl MuscleDriver {
    /// Novo driver para `n` músculos, todos relaxados.
    pub fn new(n: usize) -> Self {
        Self {
            excitation: vec![0.0; n],
            activation: vec![0.0; n],
            posture: Vec::new(),
            tau_activation: 0.015,
            tau_deactivation: 0.05,
        }
    }

    /// Driver com um canal por músculo do corpo.
    pub fn for_body(inst: &BodyInstance) -> Self {
        Self::new(inst.muscles.len())
    }

    /// Integra a ativação por `dt` segundos rumo às excitações dadas (solução exata do
    /// sistema de 1ª ordem no passo, com a constante de tempo dependente da ativação). Com `2n`
    /// valores, a segunda metade é o comando de postura (ver o tipo).
    pub fn step(&mut self, excitation: &[f32], dt: f32) {
        let n = self.activation.len();
        self.excitation.resize(n, 0.0);
        if n > 0 && excitation.len() >= 2 * n {
            self.posture.clear();
            self.posture.extend(excitation[n..2 * n].iter().map(|&x| {
                if x.is_finite() {
                    x.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }));
        } else {
            self.posture.clear();
        }
        for k in 0..n {
            let u = excitation.get(k).copied().unwrap_or(0.0);
            let u = if u.is_finite() {
                u.clamp(0.0, 1.0)
            } else {
                0.0
            };
            self.excitation[k] = u;
            let a = self.activation[k];
            let tau = if u > a {
                self.tau_activation * (0.5 + 1.5 * a)
            } else {
                self.tau_deactivation / (0.5 + 1.5 * a)
            };
            let alpha = 1.0 - (-dt.max(0.0) / tau.max(1e-4)).exp();
            self.activation[k] = (a + (u - a) * alpha).clamp(0.0, 1.0);
        }
    }

    /// Escreve as ativações atuais no `Sim` e a contração máxima de cada trecho (`c₀·λ/a` com
    /// comando de postura; `c₀` sem).
    pub fn apply(&self, inst: &BodyInstance, sim: &mut Sim) {
        inst.set_activations(sim, &self.activation);
        let list = &mut sim.constraints.muscle;
        for (m, mi) in inst.muscles.iter().enumerate() {
            let c0 = mi.max_contraction;
            let c = match (self.posture.get(m), self.activation.get(m)) {
                (Some(&lam), Some(&a)) => (c0 * lam / a.max(1e-3)).clamp(0.0, 0.95),
                _ => c0,
            };
            for seg in &mi.segments {
                let k = if list
                    .get(seg.constraint)
                    .is_some_and(|x| x.a == seg.a && x.b == seg.b && x.body == inst.id)
                {
                    Some(seg.constraint)
                } else {
                    list.iter()
                        .position(|x| x.a == seg.a && x.b == seg.b && x.body == inst.id)
                };
                if let Some(k) = k {
                    list[k].max_contraction = c;
                }
            }
        }
    }

    /// `step` seguido de `apply`.
    pub fn drive(&mut self, inst: &BodyInstance, sim: &mut Sim, excitation: &[f32], dt: f32) {
        self.step(excitation, dt);
        self.apply(inst, sim);
    }

    /// Zera excitações e ativações.
    pub fn relax(&mut self) {
        self.excitation.iter_mut().for_each(|x| *x = 0.0);
        self.activation.iter_mut().for_each(|x| *x = 0.0);
        self.posture.clear();
    }
}
