//! Estado cinemático do corpo calculado a partir das partículas: referenciais e velocidades
//! dos ossos, rotações relativas das articulações, centro de massa e contatos.
//!
//! Calcule uma vez por passo ([`BodyKinematics::compute`]) e passe para os controladores,
//! sensores e animação.

use crate::instance::{BodyInstance, BoneFrame};
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{ParticleFlags, Sim};

/// Estado de um osso.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneState {
    /// Referencial (centroide + rotação).
    pub frame: BoneFrame,
    /// Velocidade do centroide, m/s.
    pub velocity: Vec3,
    /// Velocidade angular, rad/s (mundo).
    pub angular_velocity: Vec3,
}

/// Estado cinemático do corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyKinematics {
    /// Estado de cada osso.
    pub bones: Vec<BoneState>,
    /// Posição atual de cada articulação (média do par de âncoras), m.
    pub joint_pos: Vec<Vec3>,
    /// Rotação relativa de cada articulação (filho no referencial do pai).
    pub joint_rel: Vec<Quat>,
    /// Velocidade angular relativa de cada articulação (filho − pai), mundo, rad/s.
    pub joint_omega: Vec<Vec3>,
    /// Centro de massa, m.
    pub com: Vec3,
    /// Velocidade do centro de massa, m/s.
    pub com_vel: Vec3,
    /// Massa móvel, kg.
    pub mass: f32,
    /// Fração das partículas de superfície de cada osso em contato (0 a 1).
    pub contact: Vec<f32>,
    /// Ponto médio de contato de cada osso (centroide se não houver contato).
    pub contact_point: Vec<Vec3>,
}

impl BodyKinematics {
    /// Calcula o estado atual do corpo.
    pub fn compute(inst: &BodyInstance, sim: &Sim) -> Self {
        let p = &sim.particles;
        let bones: Vec<BoneState> = (0..inst.bones.len())
            .map(|b| {
                let frame = inst.bone_frame(sim, b);
                let bone = &inst.bones[b];
                let ids = &bone.particles[..bone.frame_count()];
                let n = ids.len().max(1) as f32;
                let v = ids.iter().map(|&i| p.vel[i as usize]).sum::<Vec3>() / n;
                let c = ids.iter().map(|&i| p.pos[i as usize]).sum::<Vec3>() / n;
                let mut l = Vec3::ZERO;
                let mut inertia = Mat3::ZERO;
                for &i in ids {
                    let r = p.pos[i as usize] - c;
                    l += r.cross(p.vel[i as usize] - v);
                    inertia += Mat3::from_diagonal(Vec3::splat(r.length_squared()))
                        - crate::geom::outer(r, r);
                }
                let reg = 1e-6 + inertia.x_axis.x.abs() * 1e-4;
                let inertia = inertia + Mat3::from_diagonal(Vec3::splat(reg));
                let w = if inertia.determinant().abs() > 1e-18 {
                    inertia.inverse() * l
                } else {
                    Vec3::ZERO
                };
                BoneState {
                    frame,
                    velocity: v,
                    angular_velocity: if w.is_finite() { w } else { Vec3::ZERO },
                }
            })
            .collect();
        let joint_pos = inst
            .joints
            .iter()
            .map(|j| match j.anchors.first() {
                Some(&[a, c]) => (p.pos[a as usize] + p.pos[c as usize]) * 0.5,
                None => p.pos[j.anchor as usize],
            })
            .collect();
        let joint_rel = inst
            .joints
            .iter()
            .map(|j| {
                (bones[j.parent].frame.rotation.inverse() * bones[j.child].frame.rotation)
                    .normalize()
            })
            .collect();
        let joint_omega = inst
            .joints
            .iter()
            .map(|j| bones[j.child].angular_velocity - bones[j.parent].angular_velocity)
            .collect();
        let mut mass = 0.0f32;
        let mut com = Vec3::ZERO;
        let mut com_vel = Vec3::ZERO;
        for &i in &inst.particles {
            let k = i as usize;
            let w = p.inv_mass[k];
            if w <= 0.0 {
                continue;
            }
            let m = 1.0 / w;
            mass += m;
            com += p.pos[k] * m;
            com_vel += p.vel[k] * m;
        }
        if mass > 0.0 {
            com /= mass;
            com_vel /= mass;
        } else {
            com = inst.spawn.translation;
        }
        let mut contact = Vec::with_capacity(inst.bones.len());
        let mut contact_point = Vec::with_capacity(inst.bones.len());
        for (b, bone) in inst.bones.iter().enumerate() {
            let mut n = 0usize;
            let mut acc = Vec3::ZERO;
            for &i in &bone.contact {
                if particle_touching(inst, sim, i) {
                    n += 1;
                    acc += p.pos[i as usize];
                }
            }
            let total = bone.contact.len().max(1);
            contact.push(n as f32 / total as f32);
            contact_point.push(if n > 0 {
                acc / n as f32
            } else {
                bones[b].frame.centroid
            });
        }
        Self {
            bones,
            joint_pos,
            joint_rel,
            joint_omega,
            com,
            com_vel,
            mass,
            contact,
            contact_point,
        }
    }

    /// Algum osso de apoio está em contato.
    pub fn grounded(&self, inst: &BodyInstance) -> bool {
        inst.support_bones.iter().any(|&b| self.contact[b] > 0.0)
    }

    /// Centro da base de apoio: média dos centroides dos ossos de apoio em contato (todos, se
    /// nenhum tocar o chão) e se há contato. Usa os centroides, não os pontos de contato, para
    /// que a referência não migre para o calcanhar quando o corpo inclina.
    pub fn support_center(&self, inst: &BodyInstance) -> (Vec3, bool) {
        let touching: Vec<usize> = inst
            .support_bones
            .iter()
            .copied()
            .filter(|&b| self.contact[b] > 0.0)
            .collect();
        let grounded = !touching.is_empty();
        let list: &[usize] = if grounded {
            &touching
        } else {
            &inst.support_bones
        };
        if list.is_empty() {
            return (self.com, false);
        }
        let c = list
            .iter()
            .map(|&b| self.bones[b].frame.centroid)
            .sum::<Vec3>()
            / list.len() as f32;
        (c, grounded)
    }
}

/// A partícula `i` do corpo está tocando um colisor estático ou uma partícula de outro corpo.
pub fn particle_touching(inst: &BodyInstance, sim: &Sim, i: u32) -> bool {
    let p = &sim.particles;
    let k = i as usize;
    if !p.is_alive(i) {
        return false;
    }
    let pos = p.pos[k];
    let r = p.radius[k];
    let tol = 0.3 * r + 0.003;
    for col in &sim.colliders {
        let (d, _) = col.shape.signed_distance(pos);
        if d < r + tol {
            return true;
        }
    }
    if sim.grid.is_empty() {
        return false;
    }
    let mut hit = false;
    sim.grid.for_each_near(pos, |j| {
        if hit || inst.contains_particle(j) || !p.is_alive(j) {
            return;
        }
        let jj = j as usize;
        if p.flags[jj].contains(ParticleFlags::NO_COLLIDE) {
            return;
        }
        if (p.pos[jj] - pos).length() < r + p.radius[jj] + tol {
            hit = true;
        }
    });
    hit
}
