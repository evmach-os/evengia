//! Corpo instanciado na simulação: mapa osso → partículas, articulações, músculos e consultas
//! de pose. Serializável (vai no snapshot junto com o `Sim`).

use crate::def::{JointKind, Species};
use crate::geom::{extract_rotation, outer, rotation_vector, twist_angle};
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, Sim, Transform};

/// Osso instanciado: grupo rígido de partículas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneInstance {
    /// Nome do osso (o mesmo da definição).
    pub name: String,
    /// Osso pai.
    pub parent: Option<usize>,
    /// Partículas do grupo rígido (estações do osso, partículas compartilhadas das
    /// articulações, marcadores de limite e pontos de músculo).
    pub particles: Vec<u32>,
    /// Posição de repouso de cada partícula do grupo no espaço do corpo (já escalado).
    pub rest_body: Vec<Vec3>,
    /// Centroide (média simples) das posições de repouso, espaço do corpo.
    pub rest_centroid: Vec3,
    /// Início do osso, espaço do corpo.
    pub head_body: Vec3,
    /// Fim do osso, espaço do corpo.
    pub tail_body: Vec3,
    /// Raio externo (osso + carne), m.
    pub outer_radius: f32,
    /// Massa do segmento (osso + carne), kg.
    pub mass: f32,
    /// Três índices em `particles` usados como palpite inicial da rotação.
    pub frame: [usize; 3],
    /// As primeiras `stations` partículas do grupo são as estações do osso (não recebem forças
    /// diretas de músculos nem de articulações): o referencial do osso sai delas.
    #[serde(default)]
    pub stations: usize,
    /// Partículas de carne presas a este osso.
    pub flesh: Vec<u32>,
    /// Partículas de superfície usadas para detectar contato.
    pub contact: Vec<u32>,
}

impl BoneInstance {
    /// Quantas partículas do grupo definem o referencial (as estações; todas, se não houver).
    pub fn frame_count(&self) -> usize {
        if self.stations >= 3 && self.stations <= self.particles.len() {
            self.stations
        } else {
            self.particles.len()
        }
    }
}

/// Articulação instanciada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointInstance {
    /// Nome.
    pub name: String,
    /// Osso pai.
    pub parent: usize,
    /// Osso filho.
    pub child: usize,
    /// Tipo (eixo normalizado no espaço do corpo; limites em rad).
    pub kind: JointKind,
    /// Ponto da articulação, espaço do corpo.
    pub anchor_body: Vec3,
    /// Âncora do lado do pai no ponto da articulação.
    pub anchor: u32,
    /// Pares de âncoras coincidentes (pai, filho) ligados por distância de comprimento zero.
    pub anchors: Vec<[u32; 2]>,
    /// Partículas (a, vértice, c) das restrições de ângulo dos limites.
    pub limits: Vec<[u32; 3]>,
    /// Ligamentos (cápsula articular): pares (pai, filho) ligados por cabos que só resistem à
    /// tração, frouxos dentro da amplitude da articulação.
    #[serde(default)]
    pub ligaments: Vec<[u32; 2]>,
}

impl JointInstance {
    /// Graus de liberdade: dobradiça 1, esférica 3, solda 0.
    pub fn dof(&self) -> usize {
        match self.kind {
            JointKind::Hinge { .. } => 1,
            JointKind::Ball { .. } => 3,
            JointKind::Fixed => 0,
        }
    }

    /// Eixo da dobradiça (espaço do corpo), se for dobradiça.
    pub fn hinge_axis(&self) -> Option<Vec3> {
        match self.kind {
            JointKind::Hinge { axis, .. } => Some(axis),
            _ => None,
        }
    }
}

/// Ponto de um músculo instanciado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusclePointInstance {
    /// Osso.
    pub bone: usize,
    /// Partícula (no grupo rígido do osso).
    pub particle: u32,
    /// Posição de repouso, espaço do corpo.
    pub body: Vec3,
}

/// Trecho do caminho do músculo que cruza articulações (vira uma `MuscleConstraint`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MuscleSegment {
    /// Partícula de origem do trecho.
    pub a: u32,
    /// Partícula de inserção do trecho.
    pub b: u32,
    /// Índice do ponto de origem em `MuscleInstance::points`.
    pub from: usize,
    /// Índice do ponto de inserção em `MuscleInstance::points`.
    pub to: usize,
    /// Índice em `sim.constraints.muscle` (cache; ver [`BodyInstance::rebind`]).
    pub constraint: usize,
}

/// Articulação cruzada por um trecho de músculo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MuscleCrossing {
    /// Índice do trecho em `MuscleInstance::segments`.
    pub segment: usize,
    /// Articulação.
    pub joint: usize,
    /// O ponto distal (lado do filho) é o `b` do trecho.
    pub distal_is_b: bool,
}

/// Músculo instanciado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MuscleInstance {
    /// Nome.
    pub name: String,
    /// Pontos do caminho (origem, passagens, inserção).
    pub points: Vec<MusclePointInstance>,
    /// Trechos que cruzam articulações.
    pub segments: Vec<MuscleSegment>,
    /// Articulações cruzadas.
    pub crossings: Vec<MuscleCrossing>,
    /// Força máxima ao longo do tendão, N.
    pub max_force: f32,
    /// Comprimento ótimo (fibra + tendão), m.
    pub optimal_length: f32,
    /// Folga do tendão, m.
    pub tendon_slack: f32,
    /// Contração máxima relativa da fibra.
    pub max_contraction: f32,
    /// Comprimento do caminho na pose de repouso, m.
    pub rest_length: f32,
    /// Velocidade máxima de contração, comprimentos ótimos de fibra por segundo.
    pub max_contraction_velocity: f32,
}

/// Cadeia de uma perna: do quadril até o osso de apoio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegChain {
    /// Osso de apoio (pé ou ponta da pata).
    pub foot: usize,
    /// Articulações do quadril até a última (ordem proximal → distal).
    pub joints: Vec<usize>,
    /// Lado: +1 esquerdo (+X), -1 direito, 0 centro.
    pub side: f32,
    /// Posição longitudinal do apoio (z no espaço do corpo).
    pub front: f32,
}

/// Referencial de um osso no mundo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoneFrame {
    /// Centroide atual das partículas do grupo.
    pub centroid: Vec3,
    /// Rotação do espaço do corpo para o mundo (na pose de repouso é a rotação do spawn).
    pub rotation: Quat,
}

impl BoneFrame {
    /// Leva um ponto do espaço do corpo (preso a este osso) para o mundo.
    pub fn to_world(&self, bone: &BoneInstance, x_body: Vec3) -> Vec3 {
        self.centroid + self.rotation * (x_body - bone.rest_centroid)
    }
}

/// Corpo instanciado na simulação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyInstance {
    /// Id do corpo nas partículas e restrições.
    pub id: BodyId,
    /// Nome da definição.
    pub name: String,
    /// Espécie.
    pub species: Species,
    /// Transformação do spawn.
    pub spawn: Transform,
    /// Escala uniforme equivalente do spawn.
    pub scale: f32,
    /// Ossos.
    pub bones: Vec<BoneInstance>,
    /// Articulações (as da definição e, depois, soldas criadas para ossos sem articulação).
    pub joints: Vec<JointInstance>,
    /// Músculos, na ordem da definição.
    pub muscles: Vec<MuscleInstance>,
    /// Osso raiz (tronco/pelve).
    pub root: usize,
    /// Articulação cujo filho é cada osso.
    pub parent_joint: Vec<Option<usize>>,
    /// Osso da cabeça.
    pub head_bone: Option<usize>,
    /// Partículas da cabeça (marcadas como `IMPORTANT`).
    pub head_particles: Vec<u32>,
    /// Posição dos olhos, espaço do corpo (escalado).
    pub eye_body: Vec3,
    /// Ossos de apoio (pés).
    pub support_bones: Vec<usize>,
    /// Pernas detectadas.
    pub legs: Vec<LegChain>,
    /// Massa total, kg.
    pub total_mass: f32,
    /// Altura do corpo em repouso (do ponto mais baixo ao mais alto), m.
    pub height: f32,
    /// Frente do corpo no espaço do corpo (+Z).
    pub forward_body: Vec3,
    /// Todas as partículas do corpo, em ordem crescente (sem repetição).
    pub particles: Vec<u32>,
}

impl BodyInstance {
    /// Índice do osso pelo nome.
    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// Índice da articulação pelo nome.
    pub fn joint_index(&self, name: &str) -> Option<usize> {
        self.joints.iter().position(|j| j.name == name)
    }

    /// Índice do músculo pelo nome.
    pub fn muscle_index(&self, name: &str) -> Option<usize> {
        self.muscles.iter().position(|m| m.name == name)
    }

    /// A partícula pertence ao corpo.
    pub fn contains_particle(&self, i: u32) -> bool {
        self.particles.binary_search(&i).is_ok()
    }

    /// Referencial atual do osso `bone` (centroide + rotação ótima do grupo rígido).
    pub fn bone_frame(&self, sim: &Sim, bone: usize) -> BoneFrame {
        let pos = &sim.particles.pos;
        self.bone_frame_with(bone, |i| pos[i as usize])
    }

    /// Como [`Self::bone_frame`], lendo a posição de cada partícula por `pos` (ex.: posições
    /// interpoladas entre dois passos para o desenho).
    pub fn bone_frame_with(&self, bone: usize, pos: impl Fn(u32) -> Vec3) -> BoneFrame {
        let b = &self.bones[bone];
        let n = b.frame_count();
        let ids = &b.particles[..n];
        let rest = &b.rest_body[..n];
        let rest_c = rest.iter().copied().sum::<Vec3>() / n.max(1) as f32;
        let mut c = Vec3::ZERO;
        for &i in ids {
            c += pos(i);
        }
        c /= n.max(1) as f32;
        let rs = self.spawn.rotation;
        let mut a = Mat3::ZERO;
        for (k, &i) in ids.iter().enumerate() {
            a += outer(pos(i) - c, rs * (rest[k] - rest_c));
        }
        let guess = self.frame_guess_with(bone, &pos);
        let rot = (extract_rotation(&a, guess, 12) * rs).normalize();
        BoneFrame {
            // centroide de todas as partículas na pose de repouso, levado pelo referencial
            centroid: c + rot * (b.rest_centroid - rest_c),
            rotation: rot,
        }
    }

    /// Referenciais de todos os ossos, lendo as posições por `pos`.
    pub fn bone_frames_with(&self, pos: impl Fn(u32) -> Vec3) -> Vec<BoneFrame> {
        (0..self.bones.len())
            .map(|b| self.bone_frame_with(b, &pos))
            .collect()
    }

    /// Palpite de rotação a partir de três partículas do grupo (base ortonormal).
    fn frame_guess_with(&self, bone: usize, pos: &impl Fn(u32) -> Vec3) -> Quat {
        let b = &self.bones[bone];
        if b.particles.len() < 3 {
            return Quat::IDENTITY;
        }
        let rs = self.spawn.rotation;
        let p = |k: usize| pos(b.particles[b.frame[k]]);
        let r = |k: usize| rs * b.rest_body[b.frame[k]];
        let basis = |a: Vec3, c: Vec3| -> Option<Mat3> {
            let x = a.normalize_or_zero();
            let z = a.cross(c).normalize_or_zero();
            if x == Vec3::ZERO || z == Vec3::ZERO {
                return None;
            }
            Some(Mat3::from_cols(x, z.cross(x), z))
        };
        match (
            basis(p(1) - p(0), p(2) - p(0)),
            basis(r(1) - r(0), r(2) - r(0)),
        ) {
            (Some(cur), Some(rest)) => Quat::from_mat3(&(cur * rest.transpose())).normalize(),
            _ => Quat::IDENTITY,
        }
    }

    /// Pose do osso: posição do início do osso (`head`) no mundo e rotação do espaço do corpo
    /// para o mundo (igual à rotação do spawn na pose de repouso).
    pub fn bone_pose(&self, sim: &Sim, bone: usize) -> (Vec3, Quat) {
        let f = self.bone_frame(sim, bone);
        (
            f.to_world(&self.bones[bone], self.bones[bone].head_body),
            f.rotation,
        )
    }

    /// Pose da câmera de cabeça: posição dos olhos e rotação do osso da cabeça. A câmera olha
    /// para `rotação * +Z` com `rotação * +Y` para cima. Sem osso de cabeça, usa a raiz.
    pub fn head_eye_pose(&self, sim: &Sim) -> (Vec3, Quat) {
        let bone = self.head_bone.unwrap_or(self.root);
        let f = self.bone_frame(sim, bone);
        (f.to_world(&self.bones[bone], self.eye_body), f.rotation)
    }

    /// Centro de massa do corpo (partículas móveis), m.
    pub fn center_of_mass(&self, sim: &Sim) -> Vec3 {
        let p = &sim.particles;
        let mut m = 0.0f64;
        let mut acc = [0.0f64; 3];
        for &i in &self.particles {
            let k = i as usize;
            let w = p.inv_mass[k];
            if w <= 0.0 {
                continue;
            }
            let mi = 1.0 / w as f64;
            m += mi;
            acc[0] += mi * p.pos[k].x as f64;
            acc[1] += mi * p.pos[k].y as f64;
            acc[2] += mi * p.pos[k].z as f64;
        }
        if m <= 0.0 {
            return self.spawn.translation;
        }
        Vec3::new(
            (acc[0] / m) as f32,
            (acc[1] / m) as f32,
            (acc[2] / m) as f32,
        )
    }

    /// Velocidade do centro de massa, m/s.
    pub fn com_velocity(&self, sim: &Sim) -> Vec3 {
        let p = &sim.particles;
        let mut m = 0.0f64;
        let mut acc = [0.0f64; 3];
        for &i in &self.particles {
            let k = i as usize;
            let w = p.inv_mass[k];
            if w <= 0.0 {
                continue;
            }
            let mi = 1.0 / w as f64;
            m += mi;
            acc[0] += mi * p.vel[k].x as f64;
            acc[1] += mi * p.vel[k].y as f64;
            acc[2] += mi * p.vel[k].z as f64;
        }
        if m <= 0.0 {
            return Vec3::ZERO;
        }
        Vec3::new(
            (acc[0] / m) as f32,
            (acc[1] / m) as f32,
            (acc[2] / m) as f32,
        )
    }

    /// Rotação relativa de cada articulação (filho no referencial do pai; identidade na pose
    /// de repouso).
    pub fn joint_rotations(&self, sim: &Sim) -> Vec<Quat> {
        let frames: Vec<BoneFrame> = (0..self.bones.len())
            .map(|b| self.bone_frame(sim, b))
            .collect();
        self.joints
            .iter()
            .map(|j| (frames[j.parent].rotation.inverse() * frames[j.child].rotation).normalize())
            .collect()
    }

    /// Ângulos das articulações, achatados por grau de liberdade: dobradiça → 1 valor (ângulo
    /// em torno do eixo), esférica → 3 (vetor de rotação no referencial do pai), solda → 0.
    pub fn joint_angles(&self, sim: &Sim) -> Vec<f32> {
        let rots = self.joint_rotations(sim);
        let mut out = Vec::with_capacity(self.dof_count());
        for (j, q) in self.joints.iter().zip(rots) {
            push_dofs(j, q, &mut out);
        }
        out
    }

    /// Total de graus de liberdade das articulações.
    pub fn dof_count(&self) -> usize {
        self.joints.iter().map(|j| j.dof()).sum()
    }

    /// Rótulos dos graus de liberdade, na ordem de [`Self::joint_angles`].
    pub fn dof_labels(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.dof_count());
        for j in &self.joints {
            match j.dof() {
                1 => out.push(j.name.clone()),
                3 => {
                    for c in ["x", "y", "z"] {
                        out.push(format!("{}.{c}", j.name));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Nomes dos músculos, na ordem das ativações.
    pub fn muscle_names(&self) -> Vec<&str> {
        self.muscles.iter().map(|m| m.name.as_str()).collect()
    }

    /// Índice atual da restrição do trecho `seg` (usa o cache e, se a lista foi compactada,
    /// procura pelo par de partículas e pelo corpo).
    fn find_constraint(&self, sim: &Sim, seg: &MuscleSegment) -> Option<usize> {
        let list = &sim.constraints.muscle;
        if let Some(c) = list.get(seg.constraint)
            && c.a == seg.a
            && c.b == seg.b
            && c.body == self.id
        {
            return Some(seg.constraint);
        }
        list.iter()
            .position(|c| c.a == seg.a && c.b == seg.b && c.body == self.id)
    }

    /// Reencontra os índices das restrições de músculo (depois de compactações do `Sim`).
    pub fn rebind(&mut self, sim: &Sim) {
        let mut found = Vec::new();
        for m in &self.muscles {
            for s in &m.segments {
                found.push(self.find_constraint(sim, s));
            }
        }
        let mut k = 0;
        for m in &mut self.muscles {
            for s in &mut m.segments {
                if let Some(i) = found[k] {
                    s.constraint = i;
                }
                k += 1;
            }
        }
    }

    /// Escreve as ativações (0 a 1, uma por músculo) nas restrições do `Sim`.
    pub fn set_activations(&self, sim: &mut Sim, activations: &[f32]) {
        for (m, a) in self.muscles.iter().zip(activations) {
            let a = if a.is_finite() {
                a.clamp(0.0, 1.0)
            } else {
                0.0
            };
            for s in &m.segments {
                if let Some(i) = self.find_constraint(sim, s) {
                    sim.constraints.muscle[i].activation = a;
                }
            }
        }
    }

    /// Ativações atuais lidas do `Sim`.
    pub fn activations(&self, sim: &Sim) -> Vec<f32> {
        self.muscles
            .iter()
            .map(|m| {
                m.segments
                    .first()
                    .and_then(|s| self.find_constraint(sim, s))
                    .map(|i| sim.constraints.muscle[i].activation)
                    .unwrap_or(0.0)
            })
            .collect()
    }

    /// Comprimento atual do caminho de cada músculo (soma dos trechos entre os pontos), m.
    pub fn muscle_lengths(&self, sim: &Sim) -> Vec<f32> {
        let pos = &sim.particles.pos;
        self.muscles
            .iter()
            .map(|m| {
                m.points
                    .windows(2)
                    .map(|w| (pos[w[1].particle as usize] - pos[w[0].particle as usize]).length())
                    .sum()
            })
            .collect()
    }

    /// Tensão de cada músculo no último passo (média dos trechos), N.
    pub fn muscle_tensions(&self, sim: &Sim) -> Vec<f32> {
        self.muscles
            .iter()
            .map(|m| {
                let mut t = 0.0;
                let mut n = 0;
                for s in &m.segments {
                    if let Some(i) = self.find_constraint(sim, s) {
                        t += sim.constraints.muscle[i].tension;
                        n += 1;
                    }
                }
                if n > 0 { t / n as f32 } else { 0.0 }
            })
            .collect()
    }

    /// Aplica um impulso (N·s) distribuído pelas partículas dos ossos dados (ou do corpo
    /// todo), como mudança de velocidade uniforme.
    pub fn apply_impulse(&self, sim: &mut Sim, impulse: Vec3, bones: Option<&[usize]>) {
        let mut ids: Vec<u32> = match bones {
            Some(list) => list
                .iter()
                .filter(|&&b| b < self.bones.len())
                .flat_map(|&b| {
                    self.bones[b]
                        .particles
                        .iter()
                        .chain(self.bones[b].flesh.iter())
                        .copied()
                })
                .collect(),
            None => self.particles.clone(),
        };
        ids.sort_unstable();
        ids.dedup();
        let p = &mut sim.particles;
        let mass: f32 = ids
            .iter()
            .map(|&i| p.inv_mass[i as usize])
            .filter(|&w| w > 0.0)
            .map(|w| 1.0 / w)
            .sum();
        if mass <= 0.0 {
            return;
        }
        let dv = impulse / mass;
        for i in ids {
            if p.inv_mass[i as usize] > 0.0 {
                p.vel[i as usize] += dv;
            }
        }
    }

    /// Ponto mais baixo do corpo (fundo das partículas), m.
    pub fn lowest_point(&self, sim: &Sim) -> f32 {
        self.particles
            .iter()
            .map(|&i| sim.particles.pos[i as usize].y - sim.particles.radius[i as usize])
            .fold(f32::INFINITY, f32::min)
    }

    /// Remove o corpo da simulação: as partículas e todas as restrições que as usam.
    pub fn despawn(&self, sim: &mut Sim) {
        sim.despawn_particles(&self.particles);
        let id = self.id;
        sim.constraints.muscle.retain(|m| m.body != id);
        sim.manter_grupos(|g| g.body != id);
    }
}

/// Acrescenta os graus de liberdade de uma articulação a partir da rotação relativa.
pub(crate) fn push_dofs(j: &JointInstance, q: Quat, out: &mut Vec<f32>) {
    match j.kind {
        JointKind::Hinge { axis, .. } => out.push(twist_angle(q, axis)),
        JointKind::Ball { .. } => {
            let v = rotation_vector(q);
            out.extend([v.x, v.y, v.z]);
        }
        JointKind::Fixed => {}
    }
}
