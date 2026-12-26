//! Controlador de equilíbrio escrito à mão (linha de base antes da IA).
//!
//! - Ponto de equilíbrio (modelo λ): a pose-alvo vira comprimento-alvo de cada músculo
//!   ([`crate::control::equilibrium_activations`]); o solver, que resolve o músculo como
//!   distância ativa com teto de força de Hill, segura a pose sem realimentação ruidosa.
//! - Estratégia de tornozelo: o deslocamento horizontal do centro de massa em relação à base de
//!   apoio (e a sua velocidade) inclina o alvo dos tornozelos das pernas apoiadas.
//! - Estratégia de quadril: o erro de inclinação da raiz (pelve) gira o alvo dos quadris das
//!   pernas apoiadas, levando o tronco de volta à vertical.
//! - Correções em torque (N·m), desligadas por padrão (com o solver atual desestabilizam o
//!   ponto de equilíbrio): PD sobre o erro de pose e compensação de gravidade, distribuídos
//!   pelos braços de momento ([`crate::control::torques_to_activations`]).
//! - Ajuda externa opcional (`assist`, 0 = só músculos): forças virtuais suaves no tronco que o
//!   levam à vertical e o centro de massa sobre a base ("rodinhas" da linha de base, comuns em
//!   personagens físicos; a IA treinada deve dispensá-las).

use crate::control::{
    JointServo, MomentArms, PdGains, PoseTargets, add_tone, clamp_activations,
    equilibrium_activations, gravity_torques, hinge_axis_world, rotate_child_world,
    torques_to_activations,
};
use crate::geom::{clamp_length, horizontal, rotation_vector};
use crate::instance::BodyInstance;
use crate::kinematics::BodyKinematics;
use crate::muscle::MuscleDriver;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::Sim;

/// Diagnóstico do último passo do controlador.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BalanceState {
    /// Deslocamento horizontal do centro de massa em relação à base, m.
    pub com_offset: Vec3,
    /// Centro da base de apoio, m.
    pub support_center: Vec3,
    /// Há contato dos pés com o chão.
    pub grounded: bool,
    /// Inclinação da raiz em relação à vertical-alvo, rad.
    pub tilt: f32,
    /// O corpo caiu (inclinação acima do limite).
    pub fallen: bool,
}

/// Deslocamento horizontal do centro de massa de repouso em relação ao centro dos ossos de
/// apoio, no espaço do corpo.
pub fn rest_com_bias(inst: &BodyInstance) -> Vec3 {
    let mut m = 0.0;
    let mut c = Vec3::ZERO;
    for b in &inst.bones {
        m += b.mass;
        c += b.rest_centroid * b.mass;
    }
    if m <= 0.0 || inst.support_bones.is_empty() {
        return Vec3::ZERO;
    }
    c /= m;
    let s = inst
        .support_bones
        .iter()
        .map(|&b| inst.bones[b].rest_centroid)
        .sum::<Vec3>()
        / inst.support_bones.len() as f32;
    horizontal(c - s, Vec3::Y)
}

/// Controlador de equilíbrio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BalanceController {
    /// Servo PD em torque (correção fina sobre o ponto de equilíbrio).
    pub servo: JointServo,
    /// Pose de pé por articulação (identidade = pose de repouso da definição).
    pub stand_pose: Vec<Quat>,
    /// Co-contração mínima somada a todos os músculos que cruzam articulações.
    pub tone: f32,
    /// Pré-tensão do ponto de equilíbrio (fração da fibra ótima encurtada no alvo).
    pub pretension: f32,
    /// Peso do PD em torque.
    pub torque_feedback: f32,
    /// Peso da compensação de gravidade (torques estáticos da pose atual → ativações).
    pub gravity_compensation: f32,
    /// Inclinação do alvo dos tornozelos por metro de desvio do centro de massa, rad/m.
    pub com_gain: f32,
    /// Inclinação do alvo dos tornozelos por m/s do centro de massa, rad·s/m.
    pub com_vel_gain: f32,
    /// Giro do alvo dos quadris por radiano de inclinação da raiz.
    pub trunk_gain: f32,
    /// Giro do alvo dos quadris por rad/s da raiz, s.
    pub trunk_vel_gain: f32,
    /// Limite das correções de alvo (tornozelo e quadril), rad.
    pub max_correction: f32,
    /// Inclinação a partir da qual o corpo é considerado caído, rad.
    pub fall_tilt: f32,
    /// Ajuda externa, 0 a 1 (padrão 1; 0 = só músculos). Aplicada em [`Self::update`]. Com o
    /// solver atual, só com músculos o humanoide cai de lado em ~1,5 s; com a ajuda fica de pé.
    pub assist: f32,
    /// Ganho da ajuda para o tronco na vertical, 1/s².
    pub assist_upright: f32,
    /// Ganho da ajuda para o centro de massa sobre a base, 1/s².
    pub assist_com: f32,
    /// Amortecimento relativo da ajuda (fração do ganho crítico).
    pub assist_damping: f32,
    /// Posição desejada do centro de massa em relação ao centro da base, no espaço do corpo
    /// (horizontal): a da pose de repouso mais 3,5 cm à frente (× altura/1,75), como numa
    /// pessoa de pé, longe da borda do calcanhar, onde só o tibial anterior (fraco) corrige.
    pub com_bias: Vec3,
    /// Último diagnóstico.
    pub state: BalanceState,
    /// Últimas excitações calculadas.
    pub excitation: Vec<f32>,
    /// Últimos alvos usados (com as correções de equilíbrio).
    pub targets: Vec<Quat>,
    commands: Vec<Vec3>,
}

impl BalanceController {
    /// Controlador com ganhos padrão para o corpo.
    pub fn new(inst: &BodyInstance) -> Self {
        Self {
            servo: JointServo::with_load_scale(
                inst,
                PdGains {
                    kp: 0.5,
                    kd: 0.05,
                    ki: 0.2,
                    integral_limit: 0.2,
                },
                9.81,
            ),
            stand_pose: vec![Quat::IDENTITY; inst.joints.len()],
            tone: 0.0,
            pretension: 0.01,
            torque_feedback: 0.0,
            gravity_compensation: 0.0,
            com_gain: 2.0,
            com_vel_gain: 0.6,
            trunk_gain: 0.5,
            trunk_vel_gain: 0.08,
            max_correction: 0.4,
            fall_tilt: 1.0,
            assist: 1.0,
            assist_upright: 150.0,
            assist_com: 60.0,
            assist_damping: 1.0,
            com_bias: rest_com_bias(inst) + inst.forward_body * (0.035 * inst.height / 1.75),
            state: BalanceState::default(),
            excitation: vec![0.0; inst.muscles.len()],
            targets: vec![Quat::IDENTITY; inst.joints.len()],
            commands: Vec::new(),
        }
    }

    /// Calcula as excitações dos músculos (0 a 1) para este passo. `overlay` são alvos de pose
    /// vindos da animação (misturados por cima da pose de pé, com o peso de cada articulação).
    pub fn compute(
        &mut self,
        inst: &BodyInstance,
        sim: &Sim,
        kin: &BodyKinematics,
        dt: f32,
        overlay: Option<&PoseTargets>,
    ) -> &[f32] {
        let nj = inst.joints.len();
        self.stand_pose.resize(nj, Quat::IDENTITY);
        let mut targets = match overlay {
            Some(o) => o.over(&self.stand_pose),
            None => self.stand_pose.clone(),
        };
        let mut gain = vec![1.0f32; nj];
        if let Some(o) = overlay {
            for (g, s) in gain.iter_mut().zip(&o.gain_scale) {
                *g = *s;
            }
        }
        let (support, grounded) = kin.support_center(inst);
        let stance: Vec<usize> = inst
            .legs
            .iter()
            .enumerate()
            .filter(|(_, l)| !grounded || kin.contact[l.foot] > 0.0)
            .map(|(i, _)| i)
            .collect();
        let share = 1.0 / stance.len().max(1) as f32;
        for &l in &stance {
            for &j in &inst.legs[l].joints {
                gain[j] *= share;
            }
        }
        let up = inst.spawn.rotation * Vec3::Y;
        // estratégia de tornozelo: inclina o alvo dos tornozelos apoiados
        let d = horizontal(kin.com - support - inst.spawn.rotation * self.com_bias, up);
        let v = horizontal(kin.com_vel, up);
        if grounded {
            let lean = clamp_length(
                up.cross(d * self.com_gain + v * self.com_vel_gain),
                self.max_correction,
            );
            for &l in &stance {
                let leg = &inst.legs[l];
                if leg.joints.len() >= 3 {
                    let j = *leg.joints.last().unwrap_or(&0);
                    targets[j] = rotate_child_world(kin, inst, j, targets[j], lean);
                }
            }
        }
        // estratégia de quadril: tronco na vertical
        let mut root_target = inst.spawn.rotation;
        if let Some(o) = overlay
            && let Some(q) = o.root_rotation
        {
            root_target =
                inst.spawn.rotation * Quat::IDENTITY.slerp(q, o.root_weight.clamp(0.0, 1.0));
        }
        let root = &kin.bones[inst.root];
        let e_trunk = rotation_vector(root_target * root.frame.rotation.inverse());
        let tilt = horizontal(e_trunk, up).length();
        let corr = clamp_length(
            e_trunk * self.trunk_gain - root.angular_velocity * self.trunk_vel_gain,
            self.max_correction,
        );
        for &l in &stance {
            if let Some(&j) = inst.legs[l].joints.first()
                && inst.joints[j].parent == inst.root
            {
                targets[j] = rotate_child_world(kin, inst, j, targets[j], -corr);
            }
        }

        // ponto de equilíbrio + correções em torque
        let mut commands = std::mem::take(&mut self.commands);
        self.servo
            .command(inst, kin, &targets, &gain, dt, &mut commands);
        for c in commands.iter_mut() {
            *c *= self.torque_feedback;
        }
        if self.gravity_compensation > 0.0 {
            let g = if grounded { stance.as_slice() } else { &[] };
            let torques = gravity_torques(inst, kin, sim.config.gravity, g);
            for (c, t) in commands.iter_mut().zip(torques) {
                *c += t * self.gravity_compensation;
            }
        }
        for (j, c) in commands.iter_mut().enumerate() {
            if let Some(k) = hinge_axis_world(inst, kin, j) {
                *c = k * c.dot(k);
            }
        }
        let arms = MomentArms::compute(inst, sim, kin);
        self.excitation.clear();
        self.excitation.resize(inst.muscles.len(), 0.0);
        equilibrium_activations(
            inst,
            sim,
            kin,
            &targets,
            self.pretension,
            &mut self.excitation,
        );
        torques_to_activations(inst, kin, &arms, &commands, &mut self.excitation);
        add_tone(inst, &arms, self.tone, &mut self.excitation);
        clamp_activations(&mut self.excitation);
        self.commands = commands;
        self.targets = targets;
        self.state = BalanceState {
            com_offset: d,
            support_center: support,
            grounded,
            tilt,
            fallen: tilt > self.fall_tilt,
        };
        &self.excitation
    }

    /// Passo completo: cinemática, excitações e dinâmica de ativação aplicada ao `Sim`.
    pub fn update(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        driver: &mut MuscleDriver,
        dt: f32,
        overlay: Option<&PoseTargets>,
    ) -> BalanceState {
        let kin = BodyKinematics::compute(inst, sim);
        self.compute(inst, sim, &kin, dt, overlay);
        driver.drive(inst, sim, &self.excitation, dt);
        if self.assist > 0.0 && !self.state.fallen {
            self.apply_assist(inst, sim, &kin, dt, overlay);
        }
        self.state
    }

    /// Ajuda externa (ver [`assist_upright`]) com os ganhos deste controlador.
    pub fn apply_assist(
        &self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        dt: f32,
        overlay: Option<&PoseTargets>,
    ) {
        let mut root_target = inst.spawn.rotation;
        if let Some(o) = overlay
            && let Some(q) = o.root_rotation
        {
            root_target =
                inst.spawn.rotation * Quat::IDENTITY.slerp(q, o.root_weight.clamp(0.0, 1.0));
        }
        assist_upright(
            inst,
            sim,
            kin,
            dt,
            &AssistGains {
                amount: self.assist,
                upright: self.assist_upright,
                com: self.assist_com,
                damping: self.assist_damping,
            },
            root_target,
            inst.spawn.rotation * self.com_bias,
        );
    }

    /// Torques comandados no último passo, por articulação (N·m, mundo).
    pub fn commands(&self) -> &[Vec3] {
        &self.commands
    }
}

/// Ganhos da ajuda externa.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssistGains {
    /// Intensidade, 0 a 1.
    pub amount: f32,
    /// Ganho do tronco na vertical, 1/s².
    pub upright: f32,
    /// Ganho do centro de massa sobre a base, 1/s² (0 = sem).
    pub com: f32,
    /// Amortecimento relativo (fração do crítico).
    pub damping: f32,
}

/// Ajuda externa ("rodinhas"): muda a velocidade das partículas dos ossos fora das pernas para
/// levar a inclinação da raiz à de `root_target` (só frente e lado: a guinada fica livre para a
/// curva) e o centro de massa do corpo todo para cima do centro da base mais `com_offset`
/// (mundo), como um PD amortecido. É força virtual, fora da física dos músculos; a IA treinada
/// deve dispensá-la (`amount = 0`).
pub fn assist_upright(
    inst: &BodyInstance,
    sim: &mut Sim,
    kin: &BodyKinematics,
    dt: f32,
    gains: &AssistGains,
    root_target: Quat,
    com_offset: Vec3,
) {
    assist_impl(inst, sim, kin, dt, gains, root_target, com_offset, None);
}

/// [`assist_upright`] com pesos separados para a inclinação para a frente (`pitch`) e para o
/// lado (`roll`), pela frente `forward_body` (espaço do corpo) do corpo; sem empurrar o centro
/// de massa. Bípedes sagitais (sem abdução do quadril, como o modelo 2D do OpenSim) não têm como
/// se equilibrar de lado: `pitch = 0, roll = 1` deixa a frente-trás inteira com os músculos.
#[allow(clippy::too_many_arguments)]
pub fn assist_upright_axes(
    inst: &BodyInstance,
    sim: &mut Sim,
    kin: &BodyKinematics,
    dt: f32,
    gains: &AssistGains,
    root_target: Quat,
    forward_body: Vec3,
    pitch: f32,
    roll: f32,
) {
    let g = AssistGains { com: 0.0, ..*gains };
    assist_impl(
        inst,
        sim,
        kin,
        dt,
        &g,
        root_target,
        Vec3::ZERO,
        Some((forward_body, pitch, roll)),
    );
}

#[allow(clippy::too_many_arguments)]
fn assist_impl(
    inst: &BodyInstance,
    sim: &mut Sim,
    kin: &BodyKinematics,
    dt: f32,
    gains: &AssistGains,
    root_target: Quat,
    com_offset: Vec3,
    axes: Option<(Vec3, f32, f32)>,
) {
    let a = gains.amount.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let mut in_leg = vec![false; inst.bones.len()];
    for leg in &inst.legs {
        for &j in &leg.joints {
            in_leg[inst.joints[j].child] = true;
        }
    }
    let mut ids: Vec<u32> = Vec::new();
    for (b, bone) in inst.bones.iter().enumerate() {
        if !in_leg[b] {
            ids.extend(bone.particles.iter().chain(bone.flesh.iter()));
        }
    }
    ids.sort_unstable();
    ids.dedup();
    let p = &mut sim.particles;
    let (mut m_up, mut c_up) = (0.0f32, Vec3::ZERO);
    for &i in &ids {
        let w = p.inv_mass[i as usize];
        if w > 0.0 {
            m_up += 1.0 / w;
            c_up += p.pos[i as usize] / w;
        }
    }
    if m_up <= 0.0 {
        return;
    }
    c_up /= m_up;
    let up = inst.spawn.rotation * Vec3::Y;
    let root = &kin.bones[inst.root];
    // só a inclinação (frente e lado): a guinada fica livre, senão o corpo não faz curva
    let e = horizontal(
        rotation_vector(root_target * root.frame.rotation.inverse()),
        up,
    );
    let w = horizontal(root.angular_velocity, up);
    // pesos por eixo: rolamento em torno da frente, arfagem em torno do lado
    let (e, w) = match axes {
        Some((f_body, pitch, roll)) => {
            let fwd = horizontal(root.frame.rotation * f_body, up).normalize_or_zero();
            let lat = up.cross(fwd);
            let split = |v: Vec3| fwd * (v.dot(fwd) * roll) + lat * (v.dot(lat) * pitch);
            (split(e), split(w))
        }
        None => (e, w),
    };
    let ku = gains.upright * a;
    let alpha = e * ku - w * (2.0 * gains.damping * ku.sqrt());
    let dw = alpha * dt;
    let (support, grounded) = kin.support_center(inst);
    let mut dv = Vec3::ZERO;
    if grounded && gains.com > 0.0 {
        let d = horizontal(kin.com - support - com_offset, up);
        let v = horizontal(kin.com_vel, up);
        let kc = gains.com * a;
        let acc = -d * kc - v * (2.0 * gains.damping * kc.sqrt());
        dv = acc * dt * (kin.mass / m_up);
    }
    for &i in &ids {
        let k = i as usize;
        if p.inv_mass[k] > 0.0 {
            p.vel[k] += dv + dw.cross(p.pos[k] - c_up);
        }
    }
}
