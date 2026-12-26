//! Spawn de um [`BodyDef`] na simulação: ossos como grupos rígidos de partículas, articulações
//! por partículas compartilhadas (+ limites de ângulo e ligamentos da cápsula articular),
//! músculos como `MuscleConstraint` e carne em camadas presa aos ossos, preenchendo o volume da
//! pele ([`crate::skin`]: malha do MakeHuman no humanoide, procedural nos demais).

use crate::def::{BodyDef, JointKind};
use crate::file::{BodyError, validate_body};
use crate::geom::perpendicular;
use crate::instance::{
    BodyInstance, BoneInstance, JointInstance, LegChain, MuscleCrossing, MuscleInstance,
    MusclePointInstance, MuscleSegment,
};
use glam::{Quat, Vec3};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{
    AngleConstraint, BodyId, DistanceConstraint, DistanceKind, MaterialId, MuscleConstraint,
    ParticleDesc, ParticleFlags, Phase, ShapeMatchGroup, Sim, Transform,
};
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Opções do spawn de um corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpawnOptions {
    /// Gera a carne (se a definição tiver `flesh`).
    pub flesh: bool,
    /// Espaçamento da carne, m (substitui o da definição).
    pub flesh_spacing: Option<f32>,
    /// Frequência natural da carne presa ao osso, Hz (padrão: 8 + 40 × rigidez da carne).
    pub flesh_frequency: Option<f32>,
    /// Deformação relativa em que a carne rasga (`INFINITY` = nunca).
    pub flesh_break_strain: f32,
    /// Rigidez do shape matching dos ossos (1 = rígido).
    pub bone_stiffness: f32,
    /// Reforça cada osso com uma malha de distâncias rígidas (redundante com o shape
    /// matching, mantém o esqueleto articulado mesmo num solver só de distâncias).
    pub bone_bracing: bool,
    /// Cria os limites de ângulo das articulações.
    pub joint_limits: bool,
    /// Compliance dos limites de ângulo.
    pub limit_compliance: f32,
    /// Fração da massa de cada segmento que fica no osso quando há carne (o resto vai para a
    /// carne, presa de forma elástica; mais massa no osso = articulações e músculos mais firmes).
    pub bone_mass_fraction: f32,
    /// A carne dos ossos de apoio (pés, pontas das patas) entra no grupo rígido do osso, como
    /// a estrutura do pé real: o peso do corpo não afunda a sola nem a faz rolar. (Com
    /// subpassos adaptativos o grupo rígido no chão "pula"; use [`crate::recommended_sim_config`].)
    pub rigid_support: bool,
    /// Multiplicador da frequência natural da carne dos ossos de apoio quando não é rígida.
    pub support_stiffening: f32,
    /// Contração máxima relativa das fibras musculares.
    pub max_contraction: f32,
    /// Amortecimento passivo dos músculos, N·s/m. O solver aplica o amortecimento implícito a
    /// cada iteração; valores altos com várias iterações sobrecorrigem, então mantenha baixo.
    pub muscle_damping: f32,
    /// Largura do pé como fração do comprimento (a carne dos pés vira elipse).
    pub foot_width_ratio: f32,
    /// Temperatura inicial, °C.
    pub temperature: f32,
    /// Velocidade inicial, m/s.
    pub velocity: Vec3,
    /// Ossos presos no lugar (partículas do esqueleto com `FIXED`).
    pub fixed_bones: Vec<usize>,
    /// A carne preenche o volume da pele ([`crate::skin::skin_for_def`]: entre o osso e a
    /// malha, camadas pela profundidade); falso = cápsulas em volta dos ossos (mais barato).
    pub flesh_from_skin: bool,
    /// Ligamentos nas articulações (cápsula articular): anel de cabos entre pai e filho,
    /// frouxos dentro da amplitude da articulação, que seguram a articulação inteira em quedas
    /// e pancadas.
    pub ligaments: bool,
    /// Compliance dos ligamentos, m/N.
    pub ligament_compliance: f32,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            flesh: true,
            flesh_spacing: None,
            flesh_frequency: None,
            flesh_break_strain: f32::INFINITY,
            bone_stiffness: 1.0,
            bone_bracing: true,
            joint_limits: true,
            limit_compliance: 1e-7,
            bone_mass_fraction: 0.6,
            rigid_support: true,
            support_stiffening: 3.0,
            max_contraction: 0.5,
            muscle_damping: 0.5,
            foot_width_ratio: 0.38,
            temperature: 36.5,
            velocity: Vec3::ZERO,
            fixed_bones: Vec::new(),
            flesh_from_skin: true,
            ligaments: true,
            ligament_compliance: 2e-6,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Station,
    Joint,
    Marker,
    MusclePoint,
    Flesh,
}

#[derive(Clone, Debug)]
struct Staged {
    pos: Vec3,
    radius: f32,
    material: MaterialId,
    role: Role,
    owner: usize,
    weight: f32,
    mass: f32,
    flags: ParticleFlags,
    shell: usize,
}

#[derive(Clone, Copy, Debug)]
struct BoneGeom {
    head: Vec3,
    tail: Vec3,
    u: Vec3,
    len: f32,
    e1: Vec3,
    e2: Vec3,
    r_bone: f32,
    outer: f32,
    widen: f32,
}

impl BoneGeom {
    fn far_end_from(&self, p: Vec3) -> Vec3 {
        if (self.tail - p).length_squared() >= (self.head - p).length_squared() {
            self.tail
        } else {
            self.head
        }
    }

    fn center(&self) -> Vec3 {
        (self.head + self.tail) * 0.5
    }
}

/// Articulação já validada (da definição ou solda automática).
#[derive(Clone, Debug)]
struct JointPlan {
    name: String,
    parent: usize,
    child: usize,
    anchor: Vec3,
    kind: JointKind,
}

fn ellipse_perimeter(a: f32, b: f32) -> f32 {
    PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).max(0.0).sqrt())
}

fn has_cycle(parent: &[Option<usize>], start: usize) -> bool {
    let mut x = start;
    for _ in 0..=parent.len() {
        match parent[x] {
            Some(p) if p == start => return true,
            Some(p) => x = p,
            None => return false,
        }
    }
    true
}

/// Valida a definição e faz o spawn; erro se a definição for inválida.
pub fn try_spawn_body(
    def: &BodyDef,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    xf: &Transform,
    id: BodyId,
    opts: &SpawnOptions,
) -> Result<BodyInstance, BodyError> {
    validate_body(def)?;
    Ok(spawn_body(def, sim, registry, xf, id, opts))
}

/// Cria o corpo na simulação e devolve a instância.
///
/// Ossos viram grupos rígidos (`ShapeMatchGroup`, `NO_SELF_COLLIDE`); articulações são pares
/// de âncoras coincidentes (uma em cada osso) ligadas por distância `Joint` de comprimento zero
/// (1 par na esférica, 3 no eixo da dobradiça, 3 na solda) com `AngleConstraint` nos limites e
/// um anel de 6 ligamentos (`Tether`) em volta da articulação, frouxos na amplitude dela (os do
/// pescoço e da cabeça, nucais, esticados já em repouso: seguram a cabeça); músculos viram
/// `MuscleConstraint` nos trechos do caminho que cruzam articulações; a carne preenche o volume
/// da pele entre o osso e a malha, por camadas de profundidade (ou cápsulas em volta dos ossos
/// com `flesh_from_skin = false`).
/// As massas dos segmentos são reescaladas para somar `params.mass` (× escala³ do spawn).
/// Referências inválidas da definição são ignoradas (use [`try_spawn_body`] para validar).
pub fn spawn_body(
    def: &BodyDef,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    xf: &Transform,
    id: BodyId,
    opts: &SpawnOptions,
) -> BodyInstance {
    let sc = xf.scale;
    let mut s = (sc.x * sc.y * sc.z).abs().cbrt();
    if !s.is_finite() || s <= 0.0 {
        s = 1.0;
    }
    let rs = xf.rotation.normalize();
    let to_body = |p: Vec3| p * sc;
    let to_world = |p: Vec3| xf.translation + rs * p;
    let nb = def.bones.len();

    // ---- árvore: articulações válidas e soldas automáticas ----
    let mut tree_parent: Vec<Option<usize>> = vec![None; nb];
    let mut plans: Vec<JointPlan> = Vec::new();
    let mut joint_of: Vec<Option<usize>> = vec![None; nb];
    for j in &def.joints {
        if j.parent >= nb || j.child >= nb || j.parent == j.child || joint_of[j.child].is_some() {
            continue;
        }
        tree_parent[j.child] = Some(j.parent);
        if has_cycle(&tree_parent, j.child) {
            tree_parent[j.child] = None;
            continue;
        }
        let kind = match j.kind {
            JointKind::Hinge { axis, min, max } => JointKind::Hinge {
                axis: axis.normalize_or(Vec3::X),
                min: min.min(max),
                max: max.max(min),
            },
            JointKind::Ball { cone } => JointKind::Ball {
                cone: if cone.is_finite() {
                    cone.clamp(0.01, PI)
                } else {
                    PI
                },
            },
            JointKind::Fixed => JointKind::Fixed,
        };
        joint_of[j.child] = Some(plans.len());
        plans.push(JointPlan {
            name: j.name.clone(),
            parent: j.parent,
            child: j.child,
            anchor: to_body(j.anchor),
            kind,
        });
    }
    for b in 0..nb {
        if joint_of[b].is_some() {
            continue;
        }
        let Some(p) = def.bones[b].parent.filter(|&p| p < nb && p != b) else {
            continue;
        };
        tree_parent[b] = Some(p);
        if has_cycle(&tree_parent, b) {
            tree_parent[b] = None;
            continue;
        }
        joint_of[b] = Some(plans.len());
        plans.push(JointPlan {
            name: format!("solda_{}", def.bones[b].name),
            parent: p,
            child: b,
            anchor: to_body(def.bones[b].head),
            kind: JointKind::Fixed,
        });
    }
    let root = (0..nb).find(|&b| tree_parent[b].is_none()).unwrap_or(0);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); nb];
    for (b, tp) in tree_parent.iter().enumerate() {
        if let Some(p) = *tp {
            children[p].push(b);
        }
    }

    // ---- geometria dos ossos ----
    let flesh_def = def.flesh.as_ref().filter(|_| opts.flesh);
    let mut geoms: Vec<BoneGeom> = def
        .bones
        .iter()
        .map(|b| {
            let head = to_body(b.head);
            let tail = to_body(b.tail);
            let d = tail - head;
            let len = d.length();
            let u = if len > 1e-4 { d / len } else { Vec3::Y };
            let e1 = perpendicular(u);
            let e2 = u.cross(e1);
            let r_bone = (b.radius * s).max(0.003);
            let thick = flesh_def
                .map(|f| (f.thickness_of(&b.name) * s).max(0.0))
                .unwrap_or(0.0);
            BoneGeom {
                head,
                tail,
                u,
                len: if len > 1e-4 { len } else { 0.0 },
                e1,
                e2,
                r_bone,
                outer: r_bone + thick,
                widen: 1.0,
            }
        })
        .collect();
    let ground = geoms
        .iter()
        .map(|g| g.head.y.min(g.tail.y) - g.outer)
        .fold(f32::INFINITY, f32::min);
    let top = geoms
        .iter()
        .map(|g| g.head.y.max(g.tail.y) + g.outer)
        .fold(f32::NEG_INFINITY, f32::max);
    let height = if nb > 0 {
        (top - ground).max(1e-3)
    } else {
        0.0
    };
    let support: Vec<usize> = (0..nb)
        .filter(|&b| {
            let g = &geoms[b];
            children[b].is_empty() && g.head.y.min(g.tail.y) - g.outer <= ground + 0.08 * height
        })
        .collect();
    for &b in &support {
        let g = &mut geoms[b];
        if g.len > 0.0 && g.u.y.abs() < 0.5 && g.outer > g.r_bone {
            let half_width = opts.foot_width_ratio * (g.len + 2.0 * g.outer) * 0.5;
            g.widen = (half_width / g.outer).max(1.0);
            // eixo lateral = X do corpo projetado
            let lat = (Vec3::X - g.u * g.u.dot(Vec3::X)).normalize_or(g.e1);
            g.e1 = lat;
            g.e2 = g.u.cross(lat);
        }
    }

    let bone_mat: Vec<MaterialId> = def.bones.iter().map(|b| registry.id(&b.material)).collect();
    let base_flags = ParticleFlags::NO_SELF_COLLIDE;
    let internal = base_flags.with(ParticleFlags::NO_COLLIDE);

    // ---- estágio: partículas do esqueleto ----
    let mut st: Vec<Staged> = Vec::new();
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); nb];
    let mut stations: Vec<Vec<usize>> = vec![Vec::new(); nb];
    let mut frames: Vec<[usize; 3]> = vec![[0, 0, 0]; nb];
    for b in 0..nb {
        let g = geoms[b];
        let r_ring = (g.r_bone * 0.6).max(0.003);
        let n_s = if g.len > 0.0 {
            ((g.len / (2.5 * g.r_bone)).ceil() as usize + 1).clamp(2, 6)
        } else {
            2
        };
        for k in 0..n_s {
            let center = if g.len > 0.0 {
                g.head + g.u * (g.len * k as f32 / (n_s - 1) as f32)
            } else {
                g.head + g.u * (r_ring * (k as f32 - 0.5))
            };
            for jj in 0..3 {
                let phi = TAU * jj as f32 / 3.0 + k as f32 * PI / 3.0;
                let pos = center + (g.e1 * phi.cos() + g.e2 * phi.sin()) * r_ring;
                let idx = st.len();
                st.push(Staged {
                    pos,
                    radius: (g.r_bone * 0.55).max(0.006 * s),
                    material: bone_mat[b],
                    role: Role::Station,
                    owner: b,
                    weight: 1.0,
                    mass: 0.0,
                    flags: base_flags.with(ParticleFlags::IMPORTANT),
                    shell: 0,
                });
                groups[b].push(idx);
                stations[b].push(idx);
            }
        }
        frames[b] = [0, 1, 3 * (n_s - 1)];
    }

    // ---- articulações: âncoras coincidentes, uma em cada osso ----
    struct JointStage {
        pairs: Vec<(usize, usize)>,
        limits: Vec<([usize; 3], f32, f32)>,
        /// (pai, filho, comprimento de repouso, postural)
        ligaments: Vec<(usize, usize, f32, bool)>,
    }
    let mut jstages: Vec<JointStage> = Vec::with_capacity(plans.len());
    for jp in &plans {
        let (p, c) = (jp.parent, jp.child);
        let gp = geoms[p];
        let gc = geoms[c];
        let a = jp.anchor;
        let small = (0.55 * gp.r_bone.min(gc.r_bone)).max(0.006 * s);
        let add_point = |st: &mut Vec<Staged>,
                         groups: &mut Vec<Vec<usize>>,
                         bone: usize,
                         pos: Vec3,
                         role: Role,
                         weight: f32|
         -> usize {
            let idx = st.len();
            st.push(Staged {
                pos,
                radius: small,
                material: bone_mat[bone],
                role,
                owner: bone,
                weight,
                mass: 0.0,
                flags: internal.with(ParticleFlags::IMPORTANT),
                shell: 0,
            });
            groups[bone].push(idx);
            idx
        };
        let add_pair = |st: &mut Vec<Staged>, groups: &mut Vec<Vec<usize>>, pos: Vec3| {
            (
                add_point(st, groups, p, pos, Role::Joint, 6.0),
                add_point(st, groups, c, pos, Role::Joint, 6.0),
            )
        };
        let mut pairs = vec![add_pair(&mut st, &mut groups, a)];
        let ell = (0.3 * gc.len.max(gc.r_bone * 2.0)).clamp(0.03 * s, 0.15 * s);
        let mut limits = Vec::new();
        match jp.kind {
            JointKind::Ball { cone } => {
                let d = (gc.far_end_from(a) - a).normalize_or(-Vec3::Y);
                let ma = add_point(&mut st, &mut groups, p, a - d * ell, Role::Marker, 3.0);
                let mc = add_point(&mut st, &mut groups, c, a + d * ell, Role::Marker, 3.0);
                if cone < PI - 1e-3 {
                    limits.push(([ma, pairs[0].0, mc], PI - cone, PI));
                }
            }
            JointKind::Hinge { axis, min, max } => {
                // meia largura da dobradiça: ~12% do segmento menor (côndilos, maléolos)
                let seg = gp.len.min(gc.len).max(gc.r_bone * 2.0);
                let w = (0.12 * seg)
                    .max(gc.r_bone.max(gp.r_bone.min(gc.r_bone)) * 1.5)
                    .clamp(0.01 * s, 0.05 * s);
                pairs.push(add_pair(&mut st, &mut groups, a - axis * w));
                pairs.push(add_pair(&mut st, &mut groups, a + axis * w));
                let v = gp.far_end_from(a) - a;
                let da = (v - axis * v.dot(axis)).normalize_or(perpendicular(axis));
                // um limite por extremo: o extremo fica a 90° do marcador do pai, longe da
                // ambiguidade do ângulo sem sinal (vale até 90° além do limite)
                let ma = add_point(&mut st, &mut groups, p, a + da * ell, Role::Marker, 3.0);
                let lo_c = Quat::from_axis_angle(axis, FRAC_PI_2 - min) * da;
                let m_lo = add_point(&mut st, &mut groups, c, a + lo_c * ell, Role::Marker, 3.0);
                limits.push(([ma, pairs[0].0, m_lo], FRAC_PI_2, PI));
                let hi_c = Quat::from_axis_angle(axis, FRAC_PI_2 - max) * da;
                let m_hi = add_point(&mut st, &mut groups, c, a + hi_c * ell, Role::Marker, 3.0);
                limits.push(([ma, pairs[0].0, m_hi], 0.0, FRAC_PI_2));
            }
            JointKind::Fixed => {
                let w = (gc.r_bone.max(0.01 * s)) * 1.5;
                let e1 = perpendicular(gc.u);
                let e2 = gc.u.cross(e1);
                pairs.push(add_pair(&mut st, &mut groups, a + e1 * w));
                pairs.push(add_pair(&mut st, &mut groups, a + e2 * w));
            }
        }
        let mut ligaments = Vec::new();
        // pescoço e cabeça: ligamento nucal, esticado já na pose de repouso (sem folga) e mais
        // elástico: segura a cabeça de pé sem músculo (tônus passivo)
        let postural = def
            .head_bone
            .filter(|&h| h < nb)
            .is_some_and(|h| c == h || def.bones[h].parent == Some(c));
        if opts.ligaments && !matches!(jp.kind, JointKind::Fixed) {
            let u = (gc.far_end_from(a) - a).normalize_or(-Vec3::Y);
            let rho = (1.6 * gp.r_bone.max(gc.r_bone)).clamp(0.012 * s, 0.06 * s);
            let delta = rho * 0.6;
            let e1 = perpendicular(u);
            let e2 = u.cross(e1);
            // rotações permitidas do filho em torno da âncora (amostras da amplitude)
            let mut rots: Vec<Quat> = vec![Quat::IDENTITY];
            match jp.kind {
                JointKind::Ball { cone } => {
                    let c = cone.min(2.2);
                    for k in 0..8 {
                        let phi = TAU * k as f32 / 8.0;
                        let eixo = e1 * phi.cos() + e2 * phi.sin();
                        for f in [0.5, 1.0] {
                            rots.push(Quat::from_axis_angle(eixo, c * f));
                        }
                    }
                    for t in [-0.6f32, 0.6] {
                        rots.push(Quat::from_axis_angle(u, t));
                    }
                }
                JointKind::Hinge { axis, min, max } => {
                    for k in 0..=8 {
                        let ang = min + (max - min) * k as f32 / 8.0;
                        rots.push(Quat::from_axis_angle(axis, ang));
                    }
                }
                JointKind::Fixed => {}
            }
            for k in 0..6 {
                let phi = TAU * k as f32 / 6.0 + 0.3;
                let d = (e1 * phi.cos() + e2 * phi.sin()) * rho;
                let pp = a - u * delta + d;
                let pc = a + u * delta + d;
                let comp = if postural {
                    (pc - pp).length()
                } else {
                    rots.iter()
                        .map(|q| (a + *q * (pc - a) - pp).length())
                        .fold(0.0f32, f32::max)
                        * 1.03
                };
                let ip = add_point(&mut st, &mut groups, p, pp, Role::Marker, 1.0);
                let ic = add_point(&mut st, &mut groups, c, pc, Role::Marker, 1.0);
                ligaments.push((ip, ic, comp, postural));
            }
        }
        jstages.push(JointStage {
            pairs,
            limits,
            ligaments,
        });
    }

    // ---- pontos dos músculos ----
    struct MuscleStage {
        points: Vec<(usize, usize)>, // (osso, índice no estágio)
    }
    let mut mstages: Vec<MuscleStage> = Vec::with_capacity(def.muscles.len());
    for m in &def.muscles {
        let mut points = Vec::new();
        for pt in std::iter::once(&m.origin)
            .chain(m.via.iter())
            .chain(std::iter::once(&m.insertion))
        {
            if pt.bone >= nb {
                continue;
            }
            let idx = st.len();
            st.push(Staged {
                pos: to_body(pt.pos),
                radius: (geoms[pt.bone].r_bone * 0.55).max(0.006 * s),
                material: bone_mat[pt.bone],
                role: Role::MusclePoint,
                owner: pt.bone,
                weight: 10.0,
                mass: 0.0,
                flags: internal.with(ParticleFlags::IMPORTANT),
                shell: 0,
            });
            groups[pt.bone].push(idx);
            points.push((pt.bone, idx));
        }
        mstages.push(MuscleStage { points });
    }

    // ---- carne ----
    let mut flesh_of: Vec<Vec<usize>> = vec![Vec::new(); nb];
    let spacing = flesh_def
        .map(|f| (opts.flesh_spacing.unwrap_or(f.spacing) * s).max(0.005))
        .unwrap_or(0.04);
    let amostras_pele = match flesh_def {
        Some(_) if opts.flesh_from_skin => {
            let pele = crate::skin::skin_for_def(def, &crate::skin::SkinOptions::default());
            let pos: Vec<Vec3> = pele.positions.iter().map(|&p| to_body(p)).collect();
            let segs: Vec<(Vec3, Vec3)> = geoms.iter().map(|g| (g.head, g.tail)).collect();
            let raios: Vec<f32> = geoms.iter().map(|g| g.r_bone).collect();
            crate::skin::flesh_samples(&pos, &pele.triangles, &pele.weights, &segs, &raios, spacing)
        }
        _ => Vec::new(),
    };
    if let Some(fd) = flesh_def
        && !amostras_pele.is_empty()
    {
        for a in &amostras_pele {
            if a.bone >= nb {
                continue;
            }
            // profundidade da face externa da partícula
            let mat = registry.id(fd.layer_material((a.depth - spacing * 0.5).max(0.0)));
            let idx = st.len();
            st.push(Staged {
                pos: a.pos,
                radius: spacing * 0.5,
                material: mat,
                role: Role::Flesh,
                owner: a.bone,
                weight: registry.get(mat).physics.density.max(1.0),
                mass: 0.0,
                flags: base_flags,
                shell: a.shell,
            });
            flesh_of[a.bone].push(idx);
        }
    } else if let Some(fd) = flesh_def {
        for b in 0..nb {
            let g = geoms[b];
            if g.outer - g.r_bone <= 0.0005 {
                continue;
            }
            for (pos, shell, depth) in flesh_points(&g, spacing) {
                let mat = registry.id(fd.layer_material(depth));
                let idx = st.len();
                st.push(Staged {
                    pos,
                    radius: spacing * 0.5,
                    material: mat,
                    role: Role::Flesh,
                    owner: b,
                    weight: registry.get(mat).physics.density.max(1.0),
                    mass: 0.0,
                    flags: base_flags,
                    shell,
                });
                flesh_of[b].push(idx);
            }
        }
    }

    // carne rígida nos ossos de apoio
    let mut rigid_flesh = vec![false; nb];
    if opts.rigid_support {
        for &b in &support {
            rigid_flesh[b] = !flesh_of[b].is_empty();
            let list = flesh_of[b].clone();
            groups[b].extend(list);
        }
    }

    // ---- massas ----
    let sum_def: f32 = def.bones.iter().map(|b| b.mass.max(0.0)).sum();
    let target = if def.params.mass > 0.0 {
        def.params.mass
    } else {
        sum_def
    };
    let s3 = s * s * s;
    let seg_mass: Vec<f32> = def
        .bones
        .iter()
        .map(|b| {
            let m = if sum_def > 0.0 {
                b.mass.max(0.0) / sum_def * target
            } else {
                target.max(1.0) / nb as f32
            };
            m.max(0.01) * s3
        })
        .collect();
    let mut skel_w = vec![0.0f32; nb];
    let mut flesh_w = vec![0.0f32; nb];
    for p in &st {
        if p.role == Role::Flesh {
            flesh_w[p.owner] += p.weight;
        } else {
            skel_w[p.owner] += p.weight;
        }
    }
    let frac = opts.bone_mass_fraction.clamp(0.05, 1.0);
    for p in &mut st {
        let b = p.owner;
        let f = if flesh_w[b] > 0.0 { frac } else { 1.0 };
        p.mass = if p.role == Role::Flesh {
            seg_mass[b] * (1.0 - f) * p.weight / flesh_w[b]
        } else {
            seg_mass[b] * f * p.weight / skel_w[b].max(1e-6)
        };
    }
    for &b in &opts.fixed_bones {
        if b < nb {
            for &k in &groups[b] {
                st[k].flags.insert(ParticleFlags::FIXED);
            }
        }
    }
    let head_bone = def.head_bone.filter(|&h| h < nb);
    if let Some(h) = head_bone {
        for &k in groups[h].iter().chain(flesh_of[h].iter()) {
            st[k].flags.insert(ParticleFlags::IMPORTANT);
        }
    }

    // ---- partículas na simulação ----
    let sim_idx: Vec<u32> = st
        .iter()
        .map(|p| {
            sim.spawn_particle(ParticleDesc {
                pos: to_world(p.pos),
                vel: opts.velocity,
                mass: p.mass.max(1e-6),
                radius: p.radius,
                material: p.material,
                temperature: opts.temperature,
                moisture: 0.0,
                fuel: 0.0,
                phase: Phase::Solid,
                body: id,
                flags: p.flags,
            })
        })
        .collect();

    // ---- grupos rígidos e reforço ----
    for group in &groups {
        let mut msum = 0.0f32;
        let mut com = Vec3::ZERO;
        for &k in group {
            msum += st[k].mass;
            com += to_world(st[k].pos) * st[k].mass;
        }
        com /= msum.max(1e-9);
        sim.constraints.shape.push(ShapeMatchGroup {
            particles: group.iter().map(|&k| sim_idx[k]).collect(),
            rest_offsets: group.iter().map(|&k| to_world(st[k].pos) - com).collect(),
            stiffness: opts.bone_stiffness.clamp(0.0, 1.0),
            body: id,
            allow_fracture: false,
        });
    }
    if opts.bone_bracing {
        for b in 0..nb {
            let sts = &stations[b];
            for (x, &i) in sts.iter().enumerate() {
                for &j in &sts[x + 1..] {
                    let rest = (st[i].pos - st[j].pos).length();
                    sim.add_distance(DistanceConstraint::new(sim_idx[i], sim_idx[j], rest, 0.0));
                }
            }
            for &k in &groups[b] {
                if st[k].role == Role::Station {
                    continue;
                }
                for j in nearest(&st, sts, st[k].pos, 4) {
                    let rest = (st[k].pos - st[j].pos).length();
                    sim.add_distance(DistanceConstraint::new(sim_idx[k], sim_idx[j], rest, 0.0));
                }
            }
        }
    }

    // ---- articulações: distância rígida de comprimento zero entre as âncoras ----
    for js in &jstages {
        for &(pa, pc) in &js.pairs {
            let mut c = DistanceConstraint::new(sim_idx[pa], sim_idx[pc], 0.0, 0.0);
            c.kind = DistanceKind::Joint;
            sim.add_distance(c);
        }
    }

    // ---- ligamentos: cabos (só tração) frouxos dentro da amplitude ----
    for js in &jstages {
        for &(ip, ic, comp, postural) in &js.ligaments {
            let compliance = opts.ligament_compliance.max(0.0) * if postural { 30.0 } else { 1.0 };
            let mut c = DistanceConstraint::new(sim_idx[ip], sim_idx[ic], comp, compliance);
            c.kind = DistanceKind::Tether;
            sim.add_distance(c);
        }
    }

    // ---- limites das articulações ----
    if opts.joint_limits {
        for js in &jstages {
            for &(tri, lo, hi) in &js.limits {
                sim.constraints.angle.push(AngleConstraint {
                    a: sim_idx[tri[0]],
                    b: sim_idx[tri[1]],
                    c: sim_idx[tri[2]],
                    min_angle: lo.clamp(0.0, PI),
                    max_angle: hi.clamp(0.0, PI),
                    compliance: opts.limit_compliance.max(0.0),
                });
            }
        }
    }

    // ---- ligações da carne ----
    if let Some(fd) = flesh_def {
        let freq = opts
            .flesh_frequency
            .unwrap_or(8.0 + 40.0 * fd.stiffness.clamp(0.0, 1.0))
            .max(0.1);
        let thr = 1.45 * spacing;
        for b in 0..nb {
            let fl = &flesh_of[b];
            if fl.is_empty() || rigid_flesh[b] {
                continue;
            }
            let f_b = if support.contains(&b) {
                freq * opts.support_stiffening.max(0.1)
            } else {
                freq
            };
            let omega2 = (TAU * f_b) * (TAU * f_b);
            let cell = thr;
            let key = |p: Vec3| {
                (
                    (p.x / cell).floor() as i32,
                    (p.y / cell).floor() as i32,
                    (p.z / cell).floor() as i32,
                )
            };
            let mut grid: BTreeMap<(i32, i32, i32), Vec<usize>> = BTreeMap::new();
            for &k in fl {
                grid.entry(key(st[k].pos)).or_default().push(k);
            }
            for &i in fl {
                let c = key(st[i].pos);
                let mut cand: Vec<(f32, usize)> = Vec::new();
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        for dz in -1..=1 {
                            if let Some(list) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) {
                                for &j in list {
                                    if j <= i {
                                        continue;
                                    }
                                    let d = (st[i].pos - st[j].pos).length();
                                    if d < thr && d > 1e-6 {
                                        cand.push((d, j));
                                    }
                                }
                            }
                        }
                    }
                }
                cand.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
                for &(d, j) in cand.iter().take(6) {
                    let m = 0.5 * (st[i].mass + st[j].mass);
                    let mut c = DistanceConstraint::new(
                        sim_idx[i],
                        sim_idx[j],
                        d,
                        1.0 / (m * omega2 * 6.0),
                    );
                    c.break_strain = opts.flesh_break_strain;
                    sim.add_distance(c);
                }
                for j in nearest(&st, &stations[b], st[i].pos, 3) {
                    let d = (st[i].pos - st[j].pos).length();
                    let mut c = DistanceConstraint::new(
                        sim_idx[i],
                        sim_idx[j],
                        d,
                        1.0 / (st[i].mass * omega2 * 3.0),
                    );
                    c.kind = DistanceKind::Attachment;
                    c.break_strain = opts.flesh_break_strain;
                    sim.add_distance(c);
                }
            }
        }
    }

    // ---- músculos ----
    let depth_of = |b: usize| {
        let mut d = 0;
        let mut x = b;
        while let Some(p) = tree_parent[x] {
            d += 1;
            x = p;
            if d > nb {
                break;
            }
        }
        d
    };
    let mut muscles: Vec<MuscleInstance> = Vec::with_capacity(def.muscles.len());
    for (m, ms) in def.muscles.iter().zip(&mstages) {
        let points: Vec<MusclePointInstance> = ms
            .points
            .iter()
            .map(|&(bone, k)| MusclePointInstance {
                bone,
                particle: sim_idx[k],
                body: st[k].pos,
            })
            .collect();
        let rest_length: f32 = ms
            .points
            .windows(2)
            .map(|w| (st[w[1].1].pos - st[w[0].1].pos).length())
            .sum();
        let l0 = ((m.optimal_fiber_length + m.tendon_slack_length) * s).max(1e-4);
        let ts = (m.tendon_slack_length * s).clamp(0.0, l0 * 0.95);
        let fiber = l0 - ts;
        let cross_total: f32 = ms
            .points
            .windows(2)
            .filter(|w| w[0].0 != w[1].0)
            .map(|w| (st[w[1].1].pos - st[w[0].1].pos).length())
            .sum();
        let max_force = (m.max_isometric_force * m.pennation.cos().max(0.0) * s * s).max(0.0);
        let mut segments = Vec::new();
        let mut crossings = Vec::new();
        for (k, w) in ms.points.windows(2).enumerate() {
            let ((ba, ka), (bb, kb)) = (w[0], w[1]);
            if ba == bb {
                continue;
            }
            let li = (st[kb].pos - st[ka].pos).length().max(1e-4);
            let share = if cross_total > 0.0 {
                li / cross_total
            } else {
                1.0
            };
            let l0_i = if rest_length > 0.0 {
                li * l0 / rest_length
            } else {
                l0
            };
            let ts_i = (l0_i - share * fiber).clamp(0.0, l0_i * 0.95);
            let seg_index = segments.len();
            let constraint = sim.constraints.muscle.len();
            sim.constraints.muscle.push(MuscleConstraint {
                a: sim_idx[ka],
                b: sim_idx[kb],
                optimal_length: l0_i,
                tendon_slack: ts_i,
                max_force,
                max_contraction: opts.max_contraction.clamp(0.0, 0.95),
                activation: 0.0,
                damping: opts.muscle_damping.max(0.0),
                body: id,
                tension: 0.0,
                length: li,
            });
            segments.push(MuscleSegment {
                a: sim_idx[ka],
                b: sim_idx[kb],
                from: k,
                to: k + 1,
                constraint,
            });
            // articulações no caminho da árvore entre os dois ossos
            let (mut x, mut y) = (ba, bb);
            let (mut dx, mut dy) = (depth_of(x), depth_of(y));
            let mut guard = 0;
            while x != y && guard <= 2 * nb {
                guard += 1;
                if dx >= dy {
                    if let Some(j) = joint_of[x] {
                        crossings.push(MuscleCrossing {
                            segment: seg_index,
                            joint: j,
                            distal_is_b: false,
                        });
                    }
                    match tree_parent[x] {
                        Some(p) => {
                            x = p;
                            dx -= 1;
                        }
                        None => break,
                    }
                } else {
                    if let Some(j) = joint_of[y] {
                        crossings.push(MuscleCrossing {
                            segment: seg_index,
                            joint: j,
                            distal_is_b: true,
                        });
                    }
                    match tree_parent[y] {
                        Some(p) => {
                            y = p;
                            dy -= 1;
                        }
                        None => break,
                    }
                }
            }
        }
        muscles.push(MuscleInstance {
            name: m.name.clone(),
            points,
            segments,
            crossings,
            max_force,
            optimal_length: l0,
            tendon_slack: ts,
            max_contraction: opts.max_contraction.clamp(0.0, 0.95),
            rest_length,
            max_contraction_velocity: m.max_contraction_velocity,
        });
    }

    sim.invalidate_topology();

    // ---- instância ----
    let bones: Vec<BoneInstance> = (0..nb)
        .map(|b| {
            let rest_body: Vec<Vec3> = groups[b].iter().map(|&k| st[k].pos).collect();
            let n = rest_body.len().max(1) as f32;
            let rest_centroid = rest_body.iter().copied().sum::<Vec3>() / n;
            let flesh: Vec<u32> = flesh_of[b].iter().map(|&k| sim_idx[k]).collect();
            // contato: a camada de fora da carne; se a carne do osso tiver poucas partículas
            // (a carne tirada da malha da pele deixa canelas de patas com 1 ou 2) ou nenhuma na
            // metade de baixo do osso, as estações do osso também contam (senão o pé apoiado
            // pelas estações fica com contato 0: reflexos, equilíbrio, `body.step` e sensores
            // mudos)
            let outer: Vec<usize> = flesh_of[b]
                .iter()
                .copied()
                .filter(|&k| st[k].shell == 0)
                .collect();
            let g = &geoms[b];
            let mid_y = 0.5 * (g.head.y + g.tail.y);
            let low_y = g.head.y.min(g.tail.y);
            let covers_bottom = outer
                .iter()
                .any(|&k| st[k].pos.y <= mid_y.min(low_y + 0.5 * g.outer));
            let mut contact: Vec<u32> = outer.iter().map(|&k| sim_idx[k]).collect();
            if outer.len() < 6 || !covers_bottom {
                contact.extend(stations[b].iter().map(|&k| sim_idx[k]));
                contact.sort_unstable();
                contact.dedup();
            }
            BoneInstance {
                name: def.bones[b].name.clone(),
                parent: tree_parent[b],
                particles: groups[b].iter().map(|&k| sim_idx[k]).collect(),
                rest_body,
                rest_centroid,
                head_body: geoms[b].head,
                tail_body: geoms[b].tail,
                outer_radius: geoms[b].outer,
                mass: seg_mass[b],
                frame: frames[b],
                stations: stations[b].len(),
                flesh,
                contact,
            }
        })
        .collect();
    let joints: Vec<JointInstance> = plans
        .iter()
        .zip(&jstages)
        .map(|(jp, js)| JointInstance {
            name: jp.name.clone(),
            parent: jp.parent,
            child: jp.child,
            kind: jp.kind.clone(),
            anchor_body: jp.anchor,
            anchor: sim_idx[js.pairs[0].0],
            anchors: js
                .pairs
                .iter()
                .map(|&(pa, pc)| [sim_idx[pa], sim_idx[pc]])
                .collect(),
            limits: js
                .limits
                .iter()
                .map(|(t, _, _)| [sim_idx[t[0]], sim_idx[t[1]], sim_idx[t[2]]])
                .collect(),
            ligaments: js
                .ligaments
                .iter()
                .map(|&(a, b, _, _)| [sim_idx[a], sim_idx[b]])
                .collect(),
        })
        .collect();
    let mut parent_joint = vec![None; nb];
    for (j, jp) in plans.iter().enumerate() {
        parent_joint[jp.child] = Some(j);
    }
    let legs = detect_legs(
        &support,
        &tree_parent,
        &children,
        &parent_joint,
        &geoms,
        root,
    );
    let mut particles = sim_idx.clone();
    particles.sort_unstable();
    particles.dedup();
    let head_particles: Vec<u32> = head_bone
        .map(|h| {
            groups[h]
                .iter()
                .chain(flesh_of[h].iter())
                .map(|&k| sim_idx[k])
                .collect()
        })
        .unwrap_or_default();
    let eye_body = if head_bone.is_some() {
        to_body(def.eye_offset)
    } else if nb > 0 {
        geoms[root].center()
    } else {
        Vec3::ZERO
    };
    BodyInstance {
        id,
        name: def.name.clone(),
        species: def.params.species,
        spawn: Transform {
            translation: xf.translation,
            rotation: rs,
            scale: xf.scale,
        },
        scale: s,
        bones,
        joints,
        muscles,
        root,
        parent_joint,
        head_bone,
        head_particles,
        eye_body,
        support_bones: support,
        legs,
        total_mass: seg_mass.iter().sum(),
        height,
        forward_body: Vec3::Z,
        particles,
    }
}

/// Os `k` índices de `among` mais próximos de `p` (desempate pelo índice).
fn nearest(st: &[Staged], among: &[usize], p: Vec3, k: usize) -> Vec<usize> {
    let mut v: Vec<(f32, usize)> = among
        .iter()
        .map(|&j| ((st[j].pos - p).length_squared(), j))
        .filter(|&(d, _)| d > 1e-12)
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    v.into_iter().take(k).map(|(_, j)| j).collect()
}

/// Pontos da carne de um osso: (posição, camada de partículas, profundidade da face externa).
fn flesh_points(g: &BoneGeom, sp: f32) -> Vec<(Vec3, usize, f32)> {
    let rp = sp * 0.5;
    let mut shells = Vec::new();
    let mut k = 0;
    loop {
        let rho = g.outer - rp - k as f32 * sp;
        if rho < g.r_bone + 0.25 * rp {
            break;
        }
        shells.push(rho);
        k += 1;
    }
    if shells.is_empty() {
        shells.push((g.outer - rp).max(g.r_bone * 0.5).max(rp * 0.5));
    }
    let mut out = Vec::new();
    for (k, &rho) in shells.iter().enumerate() {
        let depth = (g.outer - rho - rp).max(0.0);
        let rx = rho * g.widen;
        let n_around = ((ellipse_perimeter(rx, rho) / sp).round() as usize).max(3);
        let step = TAU / n_around as f32;
        let n_along = if g.len > 0.0 {
            ((g.len / sp).round() as usize).max(1)
        } else {
            0
        };
        for j in 0..=n_along {
            let t = if n_along > 0 {
                g.len * j as f32 / n_along as f32
            } else {
                0.0
            };
            let off = ((j % 2) as f32 * 0.5 + k as f32 * 0.25) * step;
            for i in 0..n_around {
                let phi = step * i as f32 + off;
                let p = g.head + g.u * t + g.e1 * (rx * phi.cos()) + g.e2 * (rho * phi.sin());
                out.push((p, k, depth));
            }
        }
        let n_pol = ((FRAC_PI_2 * rho / sp).round() as usize).max(1);
        for (end, dir) in [(g.head, -g.u), (g.tail, g.u)] {
            for i in 0..n_pol {
                let theta = FRAC_PI_2 * i as f32 / n_pol as f32;
                let ring = rho * theta.sin();
                let count = if i == 0 {
                    1
                } else {
                    ((ellipse_perimeter(ring * g.widen, ring) / sp).round() as usize).max(3)
                };
                let st = TAU / count as f32;
                for c in 0..count {
                    let phi = st * c as f32 + (i % 2) as f32 * 0.5 * st;
                    let p = end
                        + dir * (rho * theta.cos())
                        + g.e1 * (ring * g.widen * phi.cos())
                        + g.e2 * (ring * phi.sin());
                    out.push((p, k, depth));
                }
            }
        }
    }
    out
}

fn detect_legs(
    support: &[usize],
    tree_parent: &[Option<usize>],
    children: &[Vec<usize>],
    parent_joint: &[Option<usize>],
    geoms: &[BoneGeom],
    root: usize,
) -> Vec<LegChain> {
    let mut legs = Vec::new();
    for &foot in support {
        let mut joints = Vec::new();
        let mut x = foot;
        let mut guard = 0;
        while let (Some(p), Some(j)) = (tree_parent[x], parent_joint[x]) {
            joints.push(j);
            guard += 1;
            if p == root || children[p].len() >= 2 || guard > tree_parent.len() {
                break;
            }
            x = p;
        }
        if joints.is_empty() {
            continue;
        }
        joints.reverse();
        let c = geoms[foot].center();
        legs.push(LegChain {
            foot,
            joints,
            side: if c.x > 1e-3 {
                1.0
            } else if c.x < -1e-3 {
                -1.0
            } else {
                0.0
            },
            front: c.z,
        });
    }
    legs
}
