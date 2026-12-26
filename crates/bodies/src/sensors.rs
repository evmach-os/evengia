//! Sensores do corpo para a interface de agente: propriocepção (ângulos e velocidades das
//! articulações, comprimentos e tensões musculares, orientação do tronco e da cabeça, velocidade
//! do centro de massa), contato por segmento, temperatura e dor.
//!
//! [`BodySensors::to_vec`] devolve um vetor de tamanho fixo para o corpo (normalizado para
//! redes neurais) e [`BodySensors::labels`] os nomes de cada posição.

use crate::instance::BodyInstance;
use crate::kinematics::BodyKinematics;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{Sim, SimEvent};

/// Leituras dos sensores (valores físicos, sem normalização).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodySensors {
    /// Ângulos das articulações por grau de liberdade, rad.
    pub joint_angles: Vec<f32>,
    /// Velocidades angulares por grau de liberdade, rad/s.
    pub joint_velocities: Vec<f32>,
    /// Comprimento de cada músculo / comprimento ótimo.
    pub muscle_lengths: Vec<f32>,
    /// Tensão de cada músculo / força máxima.
    pub muscle_tensions: Vec<f32>,
    /// Ativação de cada músculo.
    pub activations: Vec<f32>,
    /// Orientação do tronco (raiz) em relação ao spawn.
    pub trunk_rotation: Quat,
    /// Orientação da cabeça em relação ao spawn.
    pub head_rotation: Quat,
    /// Velocidade do centro de massa no referencial do spawn, m/s.
    pub com_velocity: Vec3,
    /// Altura do centro de massa acima do ponto mais baixo do corpo, m.
    pub com_height: f32,
    /// Contato por osso (fração das partículas de superfície tocando algo).
    pub contacts: Vec<f32>,
    /// Temperatura média da superfície, °C.
    pub skin_temperature: f32,
    /// Temperatura média do esqueleto (núcleo), °C.
    pub core_temperature: f32,
    /// Dano médio acumulado (0 a 1).
    pub damage: f32,
    /// Dor (0 a 1): dano ponderado + impactos recentes + calor/frio extremos.
    pub pain: f32,
    /// Dor de impactos recentes (decai com o tempo).
    pub impact_pain: f32,
    /// Constante de tempo do decaimento da dor de impacto, s.
    pub pain_decay: f32,
    /// Impulso (N·s por kg de corpo) que dá dor máxima.
    pub pain_impulse: f32,
}

impl Default for BodySensors {
    fn default() -> Self {
        Self {
            joint_angles: Vec::new(),
            joint_velocities: Vec::new(),
            muscle_lengths: Vec::new(),
            muscle_tensions: Vec::new(),
            activations: Vec::new(),
            trunk_rotation: Quat::IDENTITY,
            head_rotation: Quat::IDENTITY,
            com_velocity: Vec3::ZERO,
            com_height: 0.0,
            contacts: Vec::new(),
            skin_temperature: 33.0,
            core_temperature: 37.0,
            damage: 0.0,
            pain: 0.0,
            impact_pain: 0.0,
            pain_decay: 1.5,
            pain_impulse: 0.5,
        }
    }
}

impl BodySensors {
    /// Sensores zerados no tamanho do corpo.
    pub fn new(inst: &BodyInstance) -> Self {
        let nd = inst.dof_count();
        let nm = inst.muscles.len();
        Self {
            joint_angles: vec![0.0; nd],
            joint_velocities: vec![0.0; nd],
            muscle_lengths: vec![1.0; nm],
            muscle_tensions: vec![0.0; nm],
            activations: vec![0.0; nm],
            contacts: vec![0.0; inst.bones.len()],
            ..Self::default()
        }
    }

    /// Lê os sensores depois de um passo da simulação (`dt` = duração do passo).
    pub fn update(&mut self, inst: &BodyInstance, sim: &Sim, kin: &BodyKinematics, dt: f32) {
        let inv_spawn = inst.spawn.rotation.inverse();
        self.joint_angles.clear();
        self.joint_velocities.clear();
        for (j, jt) in inst.joints.iter().enumerate() {
            crate::instance::push_dofs(jt, kin.joint_rel[j], &mut self.joint_angles);
            let rp = kin.bones[jt.parent].frame.rotation;
            let w = rp.inverse() * kin.joint_omega[j];
            match jt.dof() {
                1 => self
                    .joint_velocities
                    .push(w.dot(jt.hinge_axis().unwrap_or(Vec3::X))),
                3 => self.joint_velocities.extend([w.x, w.y, w.z]),
                _ => {}
            }
        }
        let lengths = inst.muscle_lengths(sim);
        let tensions = inst.muscle_tensions(sim);
        self.activations = inst.activations(sim);
        self.muscle_lengths = inst
            .muscles
            .iter()
            .zip(&lengths)
            .map(|(m, l)| l / m.optimal_length.max(1e-6))
            .collect();
        self.muscle_tensions = inst
            .muscles
            .iter()
            .zip(&tensions)
            .map(|(m, t)| t / m.max_force.max(1e-6))
            .collect();
        self.trunk_rotation = (inv_spawn * kin.bones[inst.root].frame.rotation).normalize();
        let hb = inst.head_bone.unwrap_or(inst.root);
        self.head_rotation = (inv_spawn * kin.bones[hb].frame.rotation).normalize();
        self.com_velocity = inv_spawn * kin.com_vel;
        let up = inst.spawn.rotation * Vec3::Y;
        let low = inst
            .particles
            .iter()
            .map(|&i| {
                let p = sim.particles.pos[i as usize];
                p.dot(up) - sim.particles.radius[i as usize]
            })
            .fold(f32::INFINITY, f32::min);
        self.com_height = if low.is_finite() {
            kin.com.dot(up) - low
        } else {
            0.0
        };
        self.contacts = kin.contact.clone();

        // temperatura e dano
        let p = &sim.particles;
        let (mut ts, mut ns, mut td, mut nd) = (0.0f32, 0usize, 0.0f32, 0usize);
        let mut damage = 0.0f32;
        let mut nskin = 0usize;
        for b in &inst.bones {
            for &i in &b.contact {
                ts += p.temperature[i as usize];
                ns += 1;
                damage += p.damage[i as usize];
                nskin += 1;
            }
            for &i in &b.particles {
                td += p.temperature[i as usize];
                nd += 1;
            }
        }
        if ns > 0 {
            self.skin_temperature = ts / ns as f32;
        }
        if nd > 0 {
            self.core_temperature = td / nd as f32;
        }
        let new_damage = if nskin > 0 {
            damage / nskin as f32
        } else {
            0.0
        };
        let damage_rise = (new_damage - self.damage).max(0.0);
        self.damage = new_damage;

        // impactos e rasgos neste passo
        self.impact_pain *= (-dt.max(0.0) / self.pain_decay.max(1e-3)).exp();
        let mass = inst.total_mass.max(1e-3);
        let (lo, hi) = body_bounds(inst, sim);
        for ev in &sim.events {
            match ev {
                SimEvent::Impact { pos, impulse, .. } => {
                    if pos.cmpge(lo).all() && pos.cmple(hi).all() && near_surface(inst, sim, *pos) {
                        self.impact_pain += impulse / (mass * self.pain_impulse.max(1e-4));
                    }
                }
                SimEvent::Break { a, b, .. }
                    if inst.contains_particle(*a) || inst.contains_particle(*b) =>
                {
                    self.impact_pain += 0.15;
                }
                _ => {}
            }
        }
        self.impact_pain = self.impact_pain.min(2.0);
        let thermal = ((self.skin_temperature - 45.0) / 15.0).max(0.0)
            + ((10.0 - self.skin_temperature) / 20.0).max(0.0);
        self.pain =
            (self.damage * 2.0 + damage_rise * 20.0 + self.impact_pain + thermal).clamp(0.0, 1.0);
    }

    /// Calcula a cinemática e lê os sensores.
    pub fn read(&mut self, inst: &BodyInstance, sim: &Sim, dt: f32) {
        let kin = BodyKinematics::compute(inst, sim);
        self.update(inst, sim, &kin, dt);
    }

    /// Tamanho do vetor de observação para o corpo.
    pub fn len_for(inst: &BodyInstance) -> usize {
        2 * inst.dof_count() + 3 * inst.muscles.len() + 4 + 4 + 3 + 1 + inst.bones.len() + 4
    }

    /// Vetor de observação normalizado, de tamanho fixo ([`Self::len_for`]): ângulos (rad),
    /// velocidades (rad/s ÷ 10), comprimentos (÷ ótimo), tensões (÷ máxima), ativações,
    /// quatérnio do tronco, quatérnio da cabeça, velocidade do centro de massa (m/s), altura do
    /// centro de massa (m), contatos, temperaturas ((°C − 37) ÷ 10), dano e dor.
    pub fn to_vec(&self) -> Vec<f32> {
        let mut v = Vec::with_capacity(
            2 * self.joint_angles.len() + 3 * self.muscle_lengths.len() + self.contacts.len() + 16,
        );
        v.extend(&self.joint_angles);
        v.extend(self.joint_velocities.iter().map(|w| w / 10.0));
        v.extend(&self.muscle_lengths);
        v.extend(&self.muscle_tensions);
        v.extend(&self.activations);
        let q = self.trunk_rotation;
        v.extend([q.x, q.y, q.z, q.w]);
        let q = self.head_rotation;
        v.extend([q.x, q.y, q.z, q.w]);
        v.extend([
            self.com_velocity.x,
            self.com_velocity.y,
            self.com_velocity.z,
        ]);
        v.push(self.com_height);
        v.extend(&self.contacts);
        v.push((self.skin_temperature - 37.0) / 10.0);
        v.push((self.core_temperature - 37.0) / 10.0);
        v.push(self.damage);
        v.push(self.pain);
        v.iter()
            .map(|x| if x.is_finite() { *x } else { 0.0 })
            .collect()
    }

    /// Nomes de cada posição de [`Self::to_vec`] para o corpo.
    pub fn labels(inst: &BodyInstance) -> Vec<String> {
        let dofs = inst.dof_labels();
        let mut l = Vec::with_capacity(Self::len_for(inst));
        l.extend(dofs.iter().map(|d| format!("angulo:{d}")));
        l.extend(dofs.iter().map(|d| format!("velocidade:{d}")));
        for prefix in ["comprimento", "tensao", "ativacao"] {
            l.extend(inst.muscles.iter().map(|m| format!("{prefix}:{}", m.name)));
        }
        for part in ["tronco", "cabeca"] {
            for c in ["qx", "qy", "qz", "qw"] {
                l.push(format!("{part}.{c}"));
            }
        }
        l.extend(["cm.vx", "cm.vy", "cm.vz", "cm.altura"].map(String::from));
        l.extend(inst.bones.iter().map(|b| format!("contato:{}", b.name)));
        l.extend(["temperatura.pele", "temperatura.nucleo", "dano", "dor"].map(String::from));
        l
    }
}

fn body_bounds(inst: &BodyInstance, sim: &Sim) -> (Vec3, Vec3) {
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for b in &inst.bones {
        for &i in &b.contact {
            let p = sim.particles.pos[i as usize];
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    (lo - Vec3::splat(0.1), hi + Vec3::splat(0.1))
}

fn near_surface(inst: &BodyInstance, sim: &Sim, pos: Vec3) -> bool {
    inst.bones.iter().any(|b| {
        b.contact.iter().any(|&i| {
            let k = i as usize;
            (sim.particles.pos[k] - pos).length() < sim.particles.radius[k] * 1.5 + 0.02
        })
    })
}
