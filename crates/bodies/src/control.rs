//! Núcleo dos controladores: erro de pose por articulação, braços de momento e as formas de
//! transformar uma intenção em ativações:
//!
//! - [`equilibrium_activations`]: ponto de equilíbrio (modelo λ) — a pose-alvo, por cinemática
//!   direta, dá o comprimento-alvo de cada músculo e a ativação correspondente. É o caminho
//!   principal: estável no solver, que resolve o músculo como distância ativa.
//! - [`torques_to_activations`]: torques desejados (N·m) → ativações por mínimos quadrados
//!   sobre os braços de momento (`c = F·r`); pares agonista/antagonista saem da geometria.
//! - [`allocate`]: comandos normalizados (módulo até 1) → ativações proporcionais ao braço.
//! - [`JointServo`]: PD(+I) sobre o erro de pose, normalizado ou em N·m ([`joint_load_scale`]).
//! - [`gravity_torques`]: torques estáticos contra a gravidade (transposta do Jacobiano).

use crate::def::JointKind;
use crate::geom::{clamp_length, rotation_vector};
use crate::instance::BodyInstance;
use crate::kinematics::BodyKinematics;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::Sim;

/// Ganhos PD (+ integral) normalizados: comando = kp·erro(rad) + ki·∫erro − kd·ω(rad/s).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PdGains {
    /// Ganho proporcional, 1/rad.
    pub kp: f32,
    /// Ganho derivativo, s/rad.
    pub kd: f32,
    /// Ganho integral, 1/(rad·s).
    pub ki: f32,
    /// Limite do termo integral (rad·s).
    pub integral_limit: f32,
}

impl Default for PdGains {
    fn default() -> Self {
        Self {
            kp: 3.0,
            kd: 0.35,
            ki: 1.5,
            integral_limit: 0.3,
        }
    }
}

/// Alvos de pose por articulação (rotação relativa filho/pai; identidade = repouso).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseTargets {
    /// Rotação-alvo por articulação.
    pub rotation: Vec<Quat>,
    /// Peso do alvo por articulação (0 = o controlador usa a sua pose padrão).
    pub weight: Vec<f32>,
    /// Multiplicador do ganho por articulação.
    pub gain_scale: Vec<f32>,
    /// Rotação-alvo da raiz em relação ao spawn (inclinação do tronco), se houver.
    pub root_rotation: Option<Quat>,
    /// Peso do alvo da raiz.
    pub root_weight: f32,
}

impl PoseTargets {
    /// Pose de repouso com peso total.
    pub fn rest(inst: &BodyInstance) -> Self {
        let n = inst.joints.len();
        Self {
            rotation: vec![Quat::IDENTITY; n],
            weight: vec![1.0; n],
            gain_scale: vec![1.0; n],
            root_rotation: None,
            root_weight: 0.0,
        }
    }

    /// Sem alvo nenhum (peso zero em tudo).
    pub fn none(inst: &BodyInstance) -> Self {
        let mut t = Self::rest(inst);
        t.weight.iter_mut().for_each(|w| *w = 0.0);
        t
    }

    /// Mistura estes alvos por cima de uma pose base (`base` por articulação).
    pub fn over(&self, base: &[Quat]) -> Vec<Quat> {
        base.iter()
            .enumerate()
            .map(|(j, &b)| {
                let w = self.weight.get(j).copied().unwrap_or(0.0).clamp(0.0, 1.0);
                let t = self.rotation.get(j).copied().unwrap_or(Quat::IDENTITY);
                if w <= 0.0 {
                    b
                } else if w >= 1.0 {
                    t
                } else {
                    b.slerp(t, w).normalize()
                }
            })
            .collect()
    }
}

/// Eixo da dobradiça no mundo (rotacionado pelo pai).
pub fn hinge_axis_world(inst: &BodyInstance, kin: &BodyKinematics, j: usize) -> Option<Vec3> {
    let jt = &inst.joints[j];
    jt.hinge_axis()
        .map(|a| (kin.bones[jt.parent].frame.rotation * a).normalize_or(a))
}

/// Restringe um vetor (torque ou rotação, mundo) aos graus de liberdade da articulação.
pub fn constrain_to_dof(inst: &BodyInstance, kin: &BodyKinematics, j: usize, v: Vec3) -> Vec3 {
    match inst.joints[j].kind {
        JointKind::Hinge { .. } => {
            let k = hinge_axis_world(inst, kin, j).unwrap_or(Vec3::X);
            k * v.dot(k)
        }
        JointKind::Ball { .. } => v,
        JointKind::Fixed => Vec3::ZERO,
    }
}

/// Erro de rotação da articulação `j` rumo a `target` (vetor de rotação no mundo).
pub fn joint_error(inst: &BodyInstance, kin: &BodyKinematics, j: usize, target: Quat) -> Vec3 {
    let rp = kin.bones[inst.joints[j].parent].frame.rotation;
    let e = rotation_vector(target * kin.joint_rel[j].inverse());
    constrain_to_dof(inst, kin, j, rp * e)
}

/// Braços de momento atuais: para cada músculo, as articulações que ele cruza e o vetor
/// `r` (m) tal que a tensão `T` produz o torque `T·r` no filho em relação ao pai.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MomentArms {
    /// (músculo, articulação, braço no mundo já restrito aos graus de liberdade).
    pub entries: Vec<(usize, usize, Vec3)>,
    /// Maior braço por articulação (normalizador), m.
    pub joint_max: Vec<f32>,
}

impl MomentArms {
    /// Calcula os braços na pose atual.
    pub fn compute(inst: &BodyInstance, sim: &Sim, kin: &BodyKinematics) -> Self {
        let pos = &sim.particles.pos;
        let mut entries = Vec::new();
        let mut joint_max = vec![0.0f32; inst.joints.len()];
        for (mi, m) in inst.muscles.iter().enumerate() {
            for c in &m.crossings {
                let seg = &m.segments[c.segment];
                let (d, p) = if c.distal_is_b {
                    (pos[seg.b as usize], pos[seg.a as usize])
                } else {
                    (pos[seg.a as usize], pos[seg.b as usize])
                };
                let u = (p - d).normalize_or_zero();
                if u == Vec3::ZERO {
                    continue;
                }
                let r = (d - kin.joint_pos[c.joint]).cross(u);
                let r = constrain_to_dof(inst, kin, c.joint, r);
                if let Some(e) = entries
                    .iter_mut()
                    .find(|e: &&mut (usize, usize, Vec3)| e.0 == mi && e.1 == c.joint)
                {
                    e.2 += r;
                } else {
                    entries.push((mi, c.joint, r));
                }
            }
        }
        for e in &entries {
            joint_max[e.1] = joint_max[e.1].max(e.2.length());
        }
        for m in &mut joint_max {
            *m = m.max(1e-4);
        }
        Self { entries, joint_max }
    }

    /// Soma dos braços de um músculo (vetor) numa articulação.
    pub fn arm(&self, muscle: usize, joint: usize) -> Vec3 {
        self.entries
            .iter()
            .filter(|e| e.0 == muscle && e.1 == joint)
            .map(|e| e.2)
            .sum()
    }

    /// Torque máximo que o conjunto de músculos produz na direção `dir` (mundo) da articulação,
    /// N·m, com as forças máximas dadas.
    pub fn capacity(&self, inst: &BodyInstance, joint: usize, dir: Vec3) -> f32 {
        let d = dir.normalize_or_zero();
        self.entries
            .iter()
            .filter(|e| e.1 == joint)
            .map(|e| (e.2.dot(d)).max(0.0) * inst.muscles[e.0].max_force)
            .sum()
    }
}

/// Prende as ativações em [0, 1] (valores não finitos viram 0).
pub fn clamp_activations(a: &mut [f32]) {
    for x in a {
        *x = if x.is_finite() {
            x.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

/// Soma a co-contração mínima `tone` aos músculos que cruzam alguma articulação.
pub fn add_tone(inst: &BodyInstance, arms: &MomentArms, tone: f32, out: &mut [f32]) {
    let mut crosses = vec![false; inst.muscles.len()];
    for &(m, _, _) in &arms.entries {
        crosses[m] = true;
    }
    for (x, c) in out.iter_mut().zip(crosses) {
        if c {
            *x += tone;
        }
    }
}

/// Distribui os comandos das articulações (normalizados, mundo) entre os músculos.
/// `tone` é a co-contração mínima dos músculos que cruzam alguma articulação comandada.
pub fn allocate(
    inst: &BodyInstance,
    arms: &MomentArms,
    commands: &[Vec3],
    tone: f32,
    out: &mut Vec<f32>,
) {
    out.clear();
    out.resize(inst.muscles.len(), 0.0);
    let mut crosses = vec![false; inst.muscles.len()];
    for &(m, j, r) in &arms.entries {
        let c = commands.get(j).copied().unwrap_or(Vec3::ZERO);
        out[m] += c.dot(r) / arms.joint_max[j];
        crosses[m] = true;
    }
    for (m, x) in out.iter_mut().enumerate() {
        let base = if crosses[m] { tone } else { 0.0 };
        let v = base + *x;
        *x = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

/// Torques estáticos (N·m, mundo, no filho em relação ao pai) que seguram a pose atual contra a
/// gravidade (quase estática, transposta do Jacobiano):
///
/// - fora das pernas de apoio, a articulação sustenta o peso da subárvore do filho;
/// - nas pernas de apoio (`stance`, índices em `inst.legs`), o peso do corpo é dividido entre
///   os pés como reação do chão, aplicada sob o centro de massa (deslocada do centro de cada pé
///   pelo desvio do centro de massa em relação à base), e cada articulação equilibra essa
///   reação mais o peso dos segmentos abaixo dela.
pub fn gravity_torques(
    inst: &BodyInstance,
    kin: &BodyKinematics,
    gravity: Vec3,
    stance: &[usize],
) -> Vec<Vec3> {
    let nb = inst.bones.len();
    let nj = inst.joints.len();
    let mut in_subtree = vec![vec![false; nb]; nj];
    for (j, jt) in inst.joints.iter().enumerate() {
        for (b, slot) in in_subtree[j].iter_mut().enumerate() {
            let mut x = b;
            for _ in 0..=nb {
                if x == jt.child {
                    *slot = true;
                    break;
                }
                match inst.bones[x].parent {
                    Some(p) => x = p,
                    None => break,
                }
            }
        }
    }
    // perna de apoio de cada articulação e ponto de aplicação da reação de cada pé
    let mut leg_of = vec![None; nj];
    let total: f32 = inst.bones.iter().map(|b| b.mass).sum();
    let n = stance.len().max(1) as f32;
    let up = -gravity.normalize_or(-Vec3::Y);
    let feet_center = if stance.is_empty() {
        kin.com
    } else {
        stance
            .iter()
            .map(|&l| kin.bones[inst.legs[l].foot].frame.centroid)
            .sum::<Vec3>()
            / n
    };
    let shift = crate::geom::horizontal(kin.com - feet_center, up);
    let reaction = -gravity * (total / n);
    for &l in stance {
        for &j in &inst.legs[l].joints {
            leg_of[j] = Some(l);
        }
    }
    let mut out = vec![Vec3::ZERO; nj];
    for j in 0..nj {
        if inst.joints[j].dof() == 0 {
            continue;
        }
        let p = kin.joint_pos[j];
        // peso dos segmentos distais (do lado do filho)
        let mut g = Vec3::ZERO;
        for (b, &distal) in in_subtree[j].iter().enumerate() {
            if distal {
                g += (kin.bones[b].frame.centroid - p).cross(gravity * inst.bones[b].mass);
            }
        }
        let t = match leg_of[j] {
            Some(l) => {
                let foot = kin.bones[inst.legs[l].foot].frame.centroid;
                let cop = foot + shift;
                -(cop - p).cross(reaction) - g
            }
            None => -g,
        };
        out[j] = constrain_to_dof(inst, kin, j, t);
    }
    out
}

/// Soma às ativações a parcela que produz os torques dados (N·m, mundo), pela solução de
/// mínima norma por articulação: com `cₘ = Fₘ rₘ` (torque por unidade de ativação),
/// `a = 2·cₘ·(Σ c cᵀ)⁻¹ τ` (o fator 2 compensa o antagonista cortado em zero).
pub fn torques_to_activations(
    inst: &BodyInstance,
    kin: &BodyKinematics,
    arms: &MomentArms,
    torques: &[Vec3],
    out: &mut [f32],
) {
    let nj = inst.joints.len();
    let mut mats = vec![glam::Mat3::ZERO; nj];
    for &(m, j, r) in &arms.entries {
        let c = r * inst.muscles[m].max_force;
        mats[j] += crate::geom::outer(c, c);
    }
    let solved: Vec<Vec3> = (0..nj)
        .map(|j| {
            let t = torques.get(j).copied().unwrap_or(Vec3::ZERO);
            if t == Vec3::ZERO {
                return Vec3::ZERO;
            }
            if let Some(k) = hinge_axis_world(inst, kin, j) {
                let a = k.dot(mats[j] * k);
                return if a > 1e-9 {
                    k * (t.dot(k) / a)
                } else {
                    Vec3::ZERO
                };
            }
            let m = mats[j];
            let reg = 1e-3 * (m.x_axis.x + m.y_axis.y + m.z_axis.z).max(1e-9);
            let m = m + glam::Mat3::from_diagonal(Vec3::splat(reg));
            if m.determinant().abs() < 1e-18 {
                Vec3::ZERO
            } else {
                m.inverse() * t
            }
        })
        .collect();
    for &(m, j, r) in &arms.entries {
        if let Some(x) = out.get_mut(m) {
            *x += 2.0 * inst.muscles[m].max_force * r.dot(solved[j]);
        }
    }
}

/// Ativações de ponto de equilíbrio (modelo λ): para cada músculo, a ativação cujo
/// comprimento-alvo `L*` é o comprimento que o músculo teria na pose-alvo (cinemática direta a
/// partir da raiz atual), encurtado de `pretension` × fibra ótima para manter os antagonistas
/// tensos. O solver, que resolve o músculo como distância ativa, segura a pose sozinho; o
/// controlador só move a pose-alvo. `targets` são rotações relativas por articulação; nas
/// dobradiças só conta a componente em torno do eixo.
pub fn equilibrium_activations(
    inst: &BodyInstance,
    sim: &Sim,
    kin: &BodyKinematics,
    targets: &[Quat],
    pretension: f32,
    out: &mut [f32],
) {
    let rot: Vec<Quat> = inst
        .joints
        .iter()
        .enumerate()
        .map(|(j, jt)| {
            let q = targets.get(j).copied().unwrap_or(Quat::IDENTITY);
            match jt.kind {
                JointKind::Hinge { axis, .. } => {
                    Quat::from_axis_angle(axis, crate::geom::twist_angle(q, axis))
                }
                JointKind::Ball { .. } => q,
                JointKind::Fixed => kin.joint_rel[j],
            }
        })
        .collect();
    let root = kin.bones[inst.root].frame;
    let frames = crate::anim::forward_kinematics(inst, kin, root.centroid, root.rotation, &rot);
    for (m, muscle) in inst.muscles.iter().enumerate() {
        let mut acc = 0.0;
        let mut n = 0;
        for seg in &muscle.segments {
            let Some(c) = sim
                .constraints
                .muscle
                .get(seg.constraint)
                .filter(|c| c.a == seg.a && c.b == seg.b)
                .or_else(|| {
                    sim.constraints
                        .muscle
                        .iter()
                        .find(|c| c.a == seg.a && c.b == seg.b && c.body == inst.id)
                })
            else {
                continue;
            };
            let pa = &muscle.points[seg.from];
            let pb = &muscle.points[seg.to];
            let wa = frames[pa.bone].to_world(&inst.bones[pa.bone], pa.body);
            let wb = frames[pb.bone].to_world(&inst.bones[pb.bone], pb.body);
            let fiber = (c.optimal_length - c.tendon_slack).max(1e-6);
            let l = (wb - wa).length() - pretension * fiber;
            // contração nominal do músculo (a do `Sim` muda com o comando de postura)
            let c0 = muscle.max_contraction.max(1e-6);
            acc += ((1.0 - (l - c.tendon_slack) / fiber) / c0).clamp(0.0, 1.0);
            n += 1;
        }
        if let Some(x) = out.get_mut(m) {
            *x += if n > 0 { acc / n as f32 } else { 0.0 };
        }
    }
}

/// Aplica uma rotação dada no mundo (vetor de rotação) ao filho da articulação `j`, sobre a
/// rotação relativa `q` (resultado no referencial do pai).
pub fn rotate_child_world(
    kin: &BodyKinematics,
    inst: &BodyInstance,
    j: usize,
    q: Quat,
    w: Vec3,
) -> Quat {
    let rp = kin.bones[inst.joints[j].parent].frame.rotation;
    (crate::geom::from_rotation_vector(rp.inverse() * w) * q).normalize()
}

/// Escala de carga de cada articulação, N·m/rad: peso × braço da parte mais pesada que ela
/// sustenta na pose de repouso (a subárvore do filho ou o resto do corpo). Um ganho
/// proporcional de 1 dá a rigidez "gravitacional" `m·g·d` da articulação.
pub fn joint_load_scale(inst: &BodyInstance, gravity: f32) -> Vec<f32> {
    let nb = inst.bones.len();
    let total: f32 = inst.bones.iter().map(|b| b.mass).sum();
    let mut out = Vec::with_capacity(inst.joints.len());
    for jt in &inst.joints {
        let mut in_sub = vec![false; nb];
        for (b, slot) in in_sub.iter_mut().enumerate() {
            let mut x = b;
            for _ in 0..=nb {
                if x == jt.child {
                    *slot = true;
                    break;
                }
                match inst.bones[x].parent {
                    Some(p) => x = p,
                    None => break,
                }
            }
        }
        let (mut m_sub, mut c_sub, mut c_rest) = (0.0f32, Vec3::ZERO, Vec3::ZERO);
        for (b, bone) in inst.bones.iter().enumerate() {
            if in_sub[b] {
                m_sub += bone.mass;
                c_sub += bone.rest_centroid * bone.mass;
            } else {
                c_rest += bone.rest_centroid * bone.mass;
            }
        }
        let m_rest = (total - m_sub).max(0.0);
        let d_sub = if m_sub > 0.0 {
            (c_sub / m_sub - jt.anchor_body).length()
        } else {
            0.0
        };
        let d_rest = if m_rest > 0.0 {
            (c_rest / m_rest - jt.anchor_body).length()
        } else {
            0.0
        };
        let s = gravity * (m_sub * d_sub).max(m_rest * d_rest);
        out.push(s.max(0.05 * gravity * total * 0.01));
    }
    out
}

/// Servo PD(+I) de articulações: transforma alvos de pose em comandos de torque.
///
/// O comando é `escala · (kp·erro + ki·∫erro − kd·ω)`, com o termo entre parênteses limitado a
/// `max_command`. Com `scale` vazia o comando fica normalizado (sem unidade); com a escala de
/// [`joint_load_scale`] sai em N·m.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointServo {
    /// Ganhos.
    pub gains: PdGains,
    /// Módulo máximo do comando antes da escala.
    pub max_command: f32,
    /// Escala por articulação (N·m/rad); vazia = comando normalizado.
    pub scale: Vec<f32>,
    /// Constante de tempo do filtro passa-baixa da velocidade angular, s (0 = sem filtro).
    pub velocity_filter: f32,
    /// Termo integral por articulação (mundo).
    pub integral: Vec<Vec3>,
    /// Velocidade angular filtrada por articulação (mundo).
    #[serde(default)]
    pub omega: Vec<Vec3>,
}

impl JointServo {
    /// Novo servo para o corpo, com comandos normalizados.
    pub fn new(inst: &BodyInstance, gains: PdGains) -> Self {
        Self {
            gains,
            max_command: 1.0,
            scale: Vec::new(),
            velocity_filter: 0.04,
            integral: vec![Vec3::ZERO; inst.joints.len()],
            omega: vec![Vec3::ZERO; inst.joints.len()],
        }
    }

    /// Novo servo com comandos em N·m (escala de carga de cada articulação).
    pub fn with_load_scale(inst: &BodyInstance, gains: PdGains, gravity: f32) -> Self {
        let mut s = Self::new(inst, gains);
        s.scale = joint_load_scale(inst, gravity);
        s
    }

    /// Comandos PD para os alvos (`targets` por articulação) e multiplicadores de ganho.
    pub fn command(
        &mut self,
        inst: &BodyInstance,
        kin: &BodyKinematics,
        targets: &[Quat],
        gain_scale: &[f32],
        dt: f32,
        out: &mut Vec<Vec3>,
    ) {
        let n = inst.joints.len();
        self.integral.resize(n, Vec3::ZERO);
        self.omega.resize(n, Vec3::ZERO);
        out.clear();
        out.resize(n, Vec3::ZERO);
        let g = self.gains;
        let alpha = if self.velocity_filter > 0.0 {
            dt / (self.velocity_filter + dt)
        } else {
            1.0
        };
        for (j, slot) in out.iter_mut().enumerate() {
            if inst.joints[j].dof() == 0 {
                continue;
            }
            let t = targets.get(j).copied().unwrap_or(Quat::IDENTITY);
            let e = joint_error(inst, kin, j, t);
            let w_raw = constrain_to_dof(inst, kin, j, kin.joint_omega[j]);
            let w = self.omega[j] + (w_raw - self.omega[j]) * alpha;
            self.omega[j] = w;
            if g.ki > 0.0 {
                self.integral[j] = clamp_length(self.integral[j] + e * dt, g.integral_limit);
            }
            let s = gain_scale.get(j).copied().unwrap_or(1.0);
            let c = (e * g.kp + self.integral[j] * g.ki - w * g.kd) * s;
            *slot = clamp_length(c, self.max_command) * self.scale.get(j).copied().unwrap_or(1.0);
        }
    }

    /// Escala de uma articulação (1 se o servo é normalizado).
    pub fn scale_of(&self, j: usize) -> f32 {
        self.scale.get(j).copied().unwrap_or(1.0)
    }

    /// Zera o termo integral e o filtro de velocidade.
    pub fn reset(&mut self) {
        self.integral.iter_mut().for_each(|v| *v = Vec3::ZERO);
        self.omega.iter_mut().for_each(|v| *v = Vec3::ZERO);
    }
}
