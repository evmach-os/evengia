//! Animação não física: clipes autorais (gestos, poses) que viram alvo para os músculos.
//!
//! - [`AnimationClip`]: trilhas por nome de osso com rotações locais (relativas ao pai e à pose
//!   de repouso, no referencial do corpo: +Y para cima, +Z para a frente) e translação opcional
//!   da raiz; eventos com tempo. É o tipo que o importador de glTF preenche.
//! - [`Pose`]: amostra de um clipe; mistura por slerp.
//! - [`AnimationDriver`]: toca clipes com transição, transforma a pose em alvos de articulação
//!   ([`PoseTargets`]) com peso de 0 (só física) a 1 (só animação). Acima de `pin_threshold` o
//!   corpo também é puxado por pinos rumo à pose (cinemática direta a partir da raiz atual; com
//!   peso 1 a raiz também segue o clipe).

use crate::control::PoseTargets;
use crate::instance::{BodyInstance, BoneFrame};
use crate::kinematics::BodyKinematics;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{PinConstraint, Sim};
use std::collections::BTreeMap;
use std::f32::consts::PI;

/// Versão do formato de clipe.
pub const CLIP_FORMAT_VERSION: u32 = 1;

/// Altura de referência dos clipes embutidos (translações em metros para esta altura).
pub const REFERENCE_HEIGHT: f32 = 1.75;

/// Chave de rotação.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RotationKey {
    /// Tempo, s.
    pub time: f32,
    /// Rotação local (relativa ao pai, identidade = repouso).
    pub rotation: Quat,
}

/// Chave de translação (raiz).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranslationKey {
    /// Tempo, s.
    pub time: f32,
    /// Deslocamento da raiz em relação ao repouso, espaço do corpo, m.
    pub translation: Vec3,
}

/// Trilha de um osso.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoneTrack {
    /// Chaves de rotação, em ordem de tempo.
    pub rotations: Vec<RotationKey>,
    /// Chaves de translação (só faz sentido na raiz), em ordem de tempo.
    pub translations: Vec<TranslationKey>,
}

/// Interpolação entre chaves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpolation {
    /// Degrau (mantém a chave anterior).
    Step,
    /// Linear (slerp nas rotações).
    #[default]
    Linear,
    /// Suavizada (smoothstep no parâmetro + slerp).
    Smooth,
}

/// Evento de animação (som de passo, fala, gatilho de jogo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimEvent {
    /// Tempo no clipe, s.
    pub time: f32,
    /// Nome.
    pub name: String,
    /// Dados livres.
    pub payload: String,
}

/// Clipe de animação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnimationClip {
    /// Versão do formato.
    pub version: u32,
    /// Nome.
    pub name: String,
    /// Duração, s.
    pub duration: f32,
    /// Repete ao chegar no fim.
    pub looped: bool,
    /// Interpolação.
    pub interpolation: Interpolation,
    /// Trilhas por nome de osso.
    pub tracks: BTreeMap<String, BoneTrack>,
    /// Eventos.
    pub events: Vec<AnimEvent>,
    /// Osso cuja translação é o movimento da raiz.
    pub root_bone: Option<String>,
    /// Altura do personagem para o qual as translações foram feitas, m.
    pub reference_height: f32,
}

impl Default for AnimationClip {
    fn default() -> Self {
        Self {
            version: CLIP_FORMAT_VERSION,
            name: String::new(),
            duration: 1.0,
            looped: false,
            interpolation: Interpolation::Linear,
            tracks: BTreeMap::new(),
            events: Vec::new(),
            root_bone: None,
            reference_height: REFERENCE_HEIGHT,
        }
    }
}

fn ease(t: f32, mode: Interpolation) -> f32 {
    match mode {
        Interpolation::Step => 0.0,
        Interpolation::Linear => t,
        Interpolation::Smooth => crate::geom::smoothstep(t),
    }
}

impl AnimationClip {
    /// Clipe vazio.
    pub fn new(name: &str, duration: f32, looped: bool) -> Self {
        Self {
            name: name.into(),
            duration: duration.max(1e-3),
            looped,
            ..Self::default()
        }
    }

    /// Acrescenta uma chave de rotação (mantém a ordem de tempo).
    pub fn add_rotation(&mut self, bone: &str, time: f32, rotation: Quat) -> &mut Self {
        let tr = self.tracks.entry(bone.to_string()).or_default();
        let k = RotationKey {
            time,
            rotation: rotation.normalize(),
        };
        let at = tr.rotations.partition_point(|x| x.time <= time);
        tr.rotations.insert(at, k);
        self
    }

    /// Acrescenta uma chave de translação da raiz.
    pub fn add_translation(&mut self, bone: &str, time: f32, translation: Vec3) -> &mut Self {
        let tr = self.tracks.entry(bone.to_string()).or_default();
        let at = tr.translations.partition_point(|x| x.time <= time);
        tr.translations
            .insert(at, TranslationKey { time, translation });
        if self.root_bone.is_none() {
            self.root_bone = Some(bone.to_string());
        }
        self
    }

    /// Acrescenta um evento.
    pub fn add_event(&mut self, time: f32, name: &str, payload: &str) -> &mut Self {
        let at = self.events.partition_point(|e| e.time <= time);
        self.events.insert(
            at,
            AnimEvent {
                time,
                name: name.into(),
                payload: payload.into(),
            },
        );
        self
    }

    /// Tempo local do clipe (com repetição ou preso no fim).
    pub fn local_time(&self, t: f32) -> f32 {
        let d = self.duration.max(1e-3);
        if self.looped {
            t.rem_euclid(d)
        } else {
            t.clamp(0.0, d)
        }
    }

    /// Rotação do osso no tempo `t` (identidade se não houver trilha).
    pub fn sample_rotation(&self, bone: &str, t: f32) -> Option<Quat> {
        let tr = self.tracks.get(bone)?;
        let keys = &tr.rotations;
        if keys.is_empty() {
            return None;
        }
        let t = self.local_time(t);
        let i = keys.partition_point(|k| k.time <= t);
        Some(if i == 0 {
            keys[0].rotation
        } else if i >= keys.len() {
            keys[keys.len() - 1].rotation
        } else {
            let (a, b) = (keys[i - 1], keys[i]);
            let span = (b.time - a.time).max(1e-6);
            let x = ease(((t - a.time) / span).clamp(0.0, 1.0), self.interpolation);
            a.rotation.slerp(b.rotation, x).normalize()
        })
    }

    /// Translação do osso no tempo `t`.
    pub fn sample_translation(&self, bone: &str, t: f32) -> Option<Vec3> {
        let tr = self.tracks.get(bone)?;
        let keys = &tr.translations;
        if keys.is_empty() {
            return None;
        }
        let t = self.local_time(t);
        let i = keys.partition_point(|k| k.time <= t);
        Some(if i == 0 {
            keys[0].translation
        } else if i >= keys.len() {
            keys[keys.len() - 1].translation
        } else {
            let (a, b) = (keys[i - 1], keys[i]);
            let span = (b.time - a.time).max(1e-6);
            let x = ease(((t - a.time) / span).clamp(0.0, 1.0), self.interpolation);
            a.translation.lerp(b.translation, x)
        })
    }

    /// Pose no tempo `t`.
    pub fn sample(&self, t: f32) -> Pose {
        let mut pose = Pose::default();
        for name in self.tracks.keys() {
            if let Some(q) = self.sample_rotation(name, t) {
                pose.rotations.insert(name.clone(), q);
            }
        }
        if let Some(r) = &self.root_bone
            && let Some(tr) = self.sample_translation(r, t)
        {
            pose.root_translation = tr;
            pose.has_root_translation = true;
        }
        pose
    }

    /// Eventos com tempo em `[t0, t1)` (tempos do clipe, tratando a volta da repetição).
    pub fn events_between(&self, t0: f32, t1: f32) -> Vec<&AnimEvent> {
        if t1 <= t0 {
            return Vec::new();
        }
        let d = self.duration.max(1e-3);
        if !self.looped {
            return self
                .events
                .iter()
                .filter(|e| e.time >= t0 && e.time < t1)
                .collect();
        }
        let mut out = Vec::new();
        let start = (t0 / d).floor() as i64;
        let end = (t1 / d).floor() as i64;
        for cycle in start..=end {
            let base = cycle as f32 * d;
            for e in &self.events {
                let t = base + e.time;
                if t >= t0 && t < t1 {
                    out.push(e);
                }
            }
        }
        out
    }

    /// Renomeia as trilhas (ex.: nomes do rig do MPFB/glTF → nomes do corpo); trilhas sem
    /// correspondência (`None`) são descartadas.
    pub fn rename_bones(&mut self, map: impl Fn(&str) -> Option<String>) {
        let old = std::mem::take(&mut self.tracks);
        for (k, v) in old {
            if let Some(n) = map(&k) {
                self.tracks.entry(n).or_insert(v);
            }
        }
        if let Some(r) = self.root_bone.take() {
            self.root_bone = map(&r);
        }
    }

    /// Renomeia as trilhas para os nomes canônicos do gerador ([`canonical_bone_name`]),
    /// mantendo os nomes que já são canônicos ou desconhecidos.
    pub fn retarget_to_canonical(&mut self) {
        self.rename_bones(|n| Some(canonical_bone_name(n).unwrap_or(n).to_string()));
    }

    /// Serializa em RON.
    pub fn to_ron(&self) -> Result<String, crate::file::BodyError> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
            .map_err(|e| crate::file::BodyError::Serialize(e.to_string()))
    }

    /// Lê de RON (verifica a versão).
    pub fn from_ron(text: &str) -> Result<Self, crate::file::BodyError> {
        let mut c: Self =
            ron::from_str(text).map_err(|e| crate::file::BodyError::Parse(e.to_string()))?;
        if c.version > CLIP_FORMAT_VERSION {
            return Err(crate::file::BodyError::Version {
                found: c.version,
                supported: CLIP_FORMAT_VERSION,
            });
        }
        c.version = CLIP_FORMAT_VERSION;
        c.duration = c.duration.max(1e-3);
        Ok(c)
    }
}

/// Converte uma rotação local expressa no referencial do osso (como no Blender, com o osso em
/// repouso orientado por `rest`) para o referencial do corpo usado pelos clipes.
pub fn bone_space_to_body_space(rest: Quat, local: Quat) -> Quat {
    (rest * local * rest.inverse()).normalize()
}

/// Nome canônico (rig do gerador) para nomes comuns de outros rigs: MPFB/glTF "game engine",
/// Rigify/MPFB padrão, Mixamo e OpenSim.
pub fn canonical_bone_name(name: &str) -> Option<&'static str> {
    let n = name
        .trim()
        .trim_start_matches("mixamorig:")
        .trim_start_matches("DEF-")
        .to_ascii_lowercase()
        .replace(['.', '-', ' '], "_");
    let side = if n.ends_with("_l") || n.starts_with("left") || n.contains("left") {
        Some('l')
    } else if n.ends_with("_r") || n.starts_with("right") || n.contains("right") {
        Some('r')
    } else {
        None
    };
    let base = n
        .trim_end_matches("_l")
        .trim_end_matches("_r")
        .replace("left", "")
        .replace("right", "");
    let pick = |l: &'static str, r: &'static str| match side {
        Some('l') => Some(l),
        Some('r') => Some(r),
        _ => None,
    };
    match base.as_str() {
        "pelvis" | "hips" | "root" | "hip" => Some("pelvis"),
        "spine_01" | "spine" | "lumbar" | "spine01" | "lumbar1" => Some("spine_01"),
        "spine_02" | "spine_03" | "spine1" | "spine2" | "chest" | "torso" | "thorax"
        | "spine02" | "spine03" => Some("spine_02"),
        "neck_01" | "neck" | "neck01" => Some("neck_01"),
        "head" | "skull" => Some("head"),
        "upperarm" | "upper_arm" | "arm" | "humerus" | "upperarm01" => {
            pick("upperarm_l", "upperarm_r")
        }
        "lowerarm" | "forearm" | "lower_arm" | "ulna" | "radius" | "lowerarm01" => {
            pick("lowerarm_l", "lowerarm_r")
        }
        "hand" | "wrist" => pick("hand_l", "hand_r"),
        "thigh" | "upleg" | "femur" | "upperleg" | "upperleg01" => pick("thigh_l", "thigh_r"),
        "calf" | "leg" | "shin" | "tibia" | "lowerleg" | "lowerleg01" => pick("calf_l", "calf_r"),
        "foot" | "calcn" | "talus" => pick("foot_l", "foot_r"),
        _ => None,
    }
}

/// Pose: rotações locais por nome de osso + translação da raiz.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pose {
    /// Rotação local por osso (ausente = repouso).
    pub rotations: BTreeMap<String, Quat>,
    /// Translação da raiz em relação ao repouso, m.
    pub root_translation: Vec3,
    /// A translação da raiz vem do clipe.
    pub has_root_translation: bool,
}

impl Pose {
    /// Rotação do osso (identidade se ausente).
    pub fn get(&self, bone: &str) -> Quat {
        self.rotations.get(bone).copied().unwrap_or(Quat::IDENTITY)
    }

    /// Mistura `self` → `other` com peso `w` (slerp; ossos ausentes contam como repouso).
    pub fn blend(&self, other: &Pose, w: f32) -> Pose {
        let w = w.clamp(0.0, 1.0);
        let mut out = Pose::default();
        for name in self.rotations.keys().chain(other.rotations.keys()) {
            if out.rotations.contains_key(name) {
                continue;
            }
            let q = self.get(name).slerp(other.get(name), w).normalize();
            out.rotations.insert(name.clone(), q);
        }
        out.root_translation = self.root_translation.lerp(other.root_translation, w);
        out.has_root_translation = self.has_root_translation || other.has_root_translation;
        out
    }

    /// Escala a pose a partir do repouso (0 = repouso, 1 = a própria pose).
    pub fn scaled(&self, w: f32) -> Pose {
        Pose::default().blend(self, w)
    }
}

fn rx(a: f32) -> Quat {
    Quat::from_rotation_x(a)
}
fn rz(a: f32) -> Quat {
    Quat::from_rotation_z(a)
}

/// Clipe "acenar": braço direito erguido à frente e para cima, balançando de um lado para o
/// outro; cotovelo semiflexionado.
pub fn clip_wave() -> AnimationClip {
    let mut c = AnimationClip::new("acenar", 3.0, false);
    c.interpolation = Interpolation::Smooth;
    let up = rx(-1.8);
    c.add_rotation("upperarm_r", 0.0, Quat::IDENTITY);
    c.add_rotation("upperarm_r", 0.6, up);
    let mut t = 0.9;
    let mut s = 1.0;
    while t < 2.4 {
        c.add_rotation("upperarm_r", t, rz(0.25 * s) * up);
        t += 0.3;
        s = -s;
    }
    c.add_rotation("upperarm_r", 2.4, up);
    c.add_rotation("upperarm_r", 3.0, Quat::IDENTITY);
    c.add_rotation("lowerarm_r", 0.0, Quat::IDENTITY);
    c.add_rotation("lowerarm_r", 0.6, Quat::from_rotation_x(-0.6));
    c.add_rotation("lowerarm_r", 2.4, Quat::from_rotation_x(-0.6));
    c.add_rotation("lowerarm_r", 3.0, Quat::IDENTITY);
    c.add_rotation("neck_01", 0.0, Quat::IDENTITY);
    c.add_rotation("neck_01", 0.6, Quat::from_rotation_y(-0.15));
    c.add_rotation("neck_01", 2.4, Quat::from_rotation_y(-0.15));
    c.add_rotation("neck_01", 3.0, Quat::IDENTITY);
    c.add_event(0.9, "gesto.inicio", "acenar");
    c.add_event(2.4, "gesto.fim", "acenar");
    c
}

/// Clipe "apontar": braço direito estendido à frente na horizontal.
pub fn clip_point() -> AnimationClip {
    let mut c = AnimationClip::new("apontar", 2.0, false);
    c.interpolation = Interpolation::Smooth;
    let fwd = Quat::from_rotation_y(-0.15) * rx(-1.5);
    for (t, q) in [
        (0.0, Quat::IDENTITY),
        (0.4, fwd),
        (1.6, fwd),
        (2.0, Quat::IDENTITY),
    ] {
        c.add_rotation("upperarm_r", t, q);
    }
    for (t, q) in [
        (0.0, Quat::IDENTITY),
        (0.4, Quat::IDENTITY),
        (1.6, Quat::IDENTITY),
        (2.0, Quat::IDENTITY),
    ] {
        c.add_rotation("lowerarm_r", t, q);
    }
    c.add_event(0.4, "gesto.apontando", "frente");
    c
}

/// Clipe "agachar": flexão de quadril, joelho e tornozelo com o tronco inclinado à frente e
/// a raiz descendo.
pub fn clip_squat() -> AnimationClip {
    let mut c = AnimationClip::new("agachar", 3.0, false);
    c.interpolation = Interpolation::Smooth;
    let keys = [0.0, 1.0, 2.0, 3.0];
    let amount = [0.0, 1.0, 1.0, 0.0];
    for (&t, &a) in keys.iter().zip(&amount) {
        for side in ["l", "r"] {
            c.add_rotation(&format!("thigh_{side}"), t, rx(-1.6 * a));
            c.add_rotation(&format!("calf_{side}"), t, rx(1.8 * a));
            c.add_rotation(&format!("foot_{side}"), t, rx(-0.6 * a));
            c.add_rotation(&format!("upperarm_{side}"), t, rx(-1.2 * a));
        }
        c.add_rotation("pelvis", t, rx(0.4 * a));
        c.add_rotation("spine_01", t, rx(0.1 * a));
        c.add_translation("pelvis", t, Vec3::new(0.0, -0.35 * a, 0.0));
    }
    c.add_event(1.0, "agachado", "");
    c
}

/// Clipe "comemorar": os dois braços para cima, cotovelos bombeando, em repetição.
pub fn clip_celebrate() -> AnimationClip {
    let mut c = AnimationClip::new("comemorar", 1.2, true);
    c.interpolation = Interpolation::Smooth;
    for (t, e) in [(0.0, 0.2), (0.3, 1.0), (0.6, 0.2), (0.9, 1.0), (1.2, 0.2)] {
        c.add_rotation("upperarm_l", t, rz(-0.35) * rx(-2.6));
        c.add_rotation("upperarm_r", t, rz(0.35) * rx(-2.6));
        c.add_rotation("lowerarm_l", t, rx(-e));
        c.add_rotation("lowerarm_r", t, rx(-e));
        c.add_rotation("neck_01", t, rx(-0.15));
    }
    c.add_event(0.0, "comemorar.batida", "");
    c
}

/// Todos os clipes embutidos.
pub fn builtin_clips() -> Vec<AnimationClip> {
    vec![clip_wave(), clip_point(), clip_squat(), clip_celebrate()]
}

/// Clipe embutido pelo nome (`acenar`, `apontar`, `agachar`, `comemorar`).
pub fn builtin_clip(name: &str) -> Option<AnimationClip> {
    builtin_clips().into_iter().find(|c| c.name == name)
}

/// Clipe tocando numa camada do driver.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimLayer {
    /// Clipe.
    pub clip: AnimationClip,
    /// Tempo de reprodução, s.
    pub time: f32,
    /// Velocidade de reprodução.
    pub speed: f32,
    /// Mistura atual da camada (0 a 1).
    pub mix: f32,
    /// Duração da entrada, s.
    pub fade_in: f32,
    /// Duração da saída, s.
    pub fade_out: f32,
    /// Saindo.
    pub stopping: bool,
}

/// Toca clipes e transforma a pose em alvos dos músculos (e pinos, com peso alto).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimationDriver {
    /// Peso da animação: 0 = só física, 1 = segue a animação rigidamente.
    pub weight: f32,
    /// Peso a partir do qual entram pinos puxando o corpo para a pose.
    pub pin_threshold: f32,
    /// Ganho extra do servo das articulações animadas por unidade de peso.
    pub gain_boost: f32,
    /// Camadas tocando (a última é a mais recente).
    pub layers: Vec<AnimLayer>,
    /// Eventos disparados no último `update`.
    pub events: Vec<AnimEvent>,
    /// Partículas com pino deste driver.
    pub pinned: Vec<u32>,
    /// Referência da raiz (centroide, rotação) capturada no início do clipe (peso 1).
    pub reference: Option<(Vec3, Quat)>,
}

impl AnimationDriver {
    /// Novo driver com o peso dado.
    pub fn new(weight: f32) -> Self {
        Self {
            weight: weight.clamp(0.0, 1.0),
            pin_threshold: 0.5,
            gain_boost: 2.0,
            layers: Vec::new(),
            events: Vec::new(),
            pinned: Vec::new(),
            reference: None,
        }
    }

    /// Ajusta o peso (0 a 1).
    pub fn set_weight(&mut self, w: f32) {
        self.weight = w.clamp(0.0, 1.0);
    }

    /// Começa a tocar um clipe com transição de `fade` segundos (as camadas atuais saem).
    pub fn play(&mut self, clip: AnimationClip, fade: f32) {
        for l in &mut self.layers {
            l.stopping = true;
            l.fade_out = fade.max(1e-3);
        }
        self.layers.push(AnimLayer {
            clip,
            time: 0.0,
            speed: 1.0,
            mix: if fade <= 0.0 { 1.0 } else { 0.0 },
            fade_in: fade.max(1e-3),
            fade_out: fade.max(0.15),
            stopping: false,
        });
        self.reference = None;
    }

    /// Para tudo com transição de `fade` segundos.
    pub fn stop(&mut self, fade: f32) {
        for l in &mut self.layers {
            l.stopping = true;
            l.fade_out = fade.max(1e-3);
        }
    }

    /// Há algum clipe tocando.
    pub fn is_playing(&self) -> bool {
        !self.layers.is_empty()
    }

    /// Pose atual (mistura das camadas a partir do repouso).
    pub fn current_pose(&self) -> Pose {
        let mut pose = Pose::default();
        for l in &self.layers {
            let p = l.clip.sample(l.time);
            pose = pose.blend(&p, l.mix);
        }
        pose
    }

    /// Avança o tempo, dispara eventos e devolve os alvos de pose para o controlador.
    /// Com peso acima de `pin_threshold`, cria/atualiza pinos no `Sim`.
    pub fn update(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        dt: f32,
    ) -> PoseTargets {
        self.advance(dt);
        let pose = self.current_pose();
        let total_mix: f32 = self.layers.iter().map(|l| l.mix).fold(0.0, f32::max);
        let w = self.weight * total_mix.clamp(0.0, 1.0);
        let mut targets = PoseTargets::none(inst);
        let animated: Vec<bool> = inst
            .joints
            .iter()
            .map(|j| {
                self.layers
                    .iter()
                    .any(|l| l.clip.tracks.contains_key(&inst.bones[j.child].name))
            })
            .collect();
        for (j, jt) in inst.joints.iter().enumerate() {
            if animated[j] {
                targets.rotation[j] = pose.get(&inst.bones[jt.child].name);
                targets.weight[j] = w;
                targets.gain_scale[j] = 1.0 + self.gain_boost * w;
            }
        }
        let root_name = &inst.bones[inst.root].name;
        if pose.rotations.contains_key(root_name) {
            targets.root_rotation = Some(pose.get(root_name));
            targets.root_weight = w;
        }
        self.update_pins(inst, sim, kin, &pose, &targets, &animated);
        targets
    }

    /// Avança as camadas por `dt` (tempo, eventos em [`Self::events`], entrada e saída das
    /// misturas) sem mexer no `Sim`.
    pub fn advance(&mut self, dt: f32) {
        self.events.clear();
        let mut fired = Vec::new();
        for l in &mut self.layers {
            let t0 = l.time;
            l.time += dt * l.speed;
            for e in l.clip.events_between(t0, l.time) {
                fired.push(e.clone());
            }
            if !l.clip.looped && !l.stopping && l.time >= l.clip.duration - l.fade_out {
                l.stopping = true;
            }
            if l.stopping {
                l.mix -= dt / l.fade_out.max(1e-3);
            } else {
                l.mix += dt / l.fade_in.max(1e-3);
            }
            l.mix = l.mix.clamp(0.0, 1.0);
        }
        self.layers.retain(|l| !(l.stopping && l.mix <= 0.0));
        self.events = fired;
    }

    /// Locomoção assistida por animação ([`crate::locomotion`]): avança as camadas, compõe a
    /// pose `base` (o ciclo de marcha) com os clipes tocando por cima — osso a osso, cada camada
    /// com a sua mistura × [`Self::weight`], como um gesto sobre a marcha — e puxa o corpo
    /// inteiro por pinos rumo à cinemática direta a partir de `root` (referencial-alvo do osso
    /// raiz no mundo; a rotação da raiz na pose e a translação da raiz dos clipes tocando entram
    /// por cima dele). `strength[b]` é a fração do erro corrigida por subpasso nos pinos do osso
    /// `b` (0 = sem pino; ausente = 0). Devolve os alvos de todas as articulações (para os
    /// músculos seguirem a mesma pose).
    #[allow(clippy::too_many_arguments)]
    pub fn drive_pose(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        dt: f32,
        base: &Pose,
        root: BoneFrame,
        strength: &[f32],
    ) -> PoseTargets {
        self.advance(dt);
        let pose = self.compose_over(base);
        let shift = self.root_shift(inst);
        let root_name = &inst.bones[inst.root].name;
        let q_root = pose.get(root_name);
        let mut targets = PoseTargets::rest(inst);
        for (j, jt) in inst.joints.iter().enumerate() {
            targets.rotation[j] = match jt.kind {
                crate::def::JointKind::Fixed => Quat::IDENTITY,
                _ => pose.get(&inst.bones[jt.child].name),
            };
        }
        targets.root_rotation = Some(q_root);
        targets.root_weight = 1.0;
        let centroid = root.centroid + root.rotation * shift;
        let rotation = (root.rotation * q_root).normalize();
        let frames = forward_kinematics(inst, kin, centroid, rotation, &targets.rotation);
        self.set_pins(inst, sim, &frames, strength);
        targets
    }

    /// Pose `base` com as camadas tocando por cima (mistura × peso, osso a osso).
    pub fn compose_over(&self, base: &Pose) -> Pose {
        let mut pose = base.clone();
        let w = self.weight.clamp(0.0, 1.0);
        for l in &self.layers {
            let m = (l.mix * w).clamp(0.0, 1.0);
            if m <= 0.0 {
                continue;
            }
            let p = l.clip.sample(l.time);
            for (name, q) in &p.rotations {
                let b = pose.get(name);
                pose.rotations
                    .insert(name.clone(), b.slerp(*q, m).normalize());
            }
        }
        pose
    }

    /// Translação da raiz pedida pelas camadas tocando (espaço do corpo, já na escala do corpo
    /// e pesada pela mistura): ex. o `agachar` sobre a marcha.
    pub fn root_shift(&self, inst: &BodyInstance) -> Vec3 {
        let w = self.weight.clamp(0.0, 1.0);
        let mut shift = Vec3::ZERO;
        for l in &self.layers {
            let m = (l.mix * w).clamp(0.0, 1.0);
            if m <= 0.0 {
                continue;
            }
            let p = l.clip.sample(l.time);
            if p.has_root_translation {
                let scale = inst.height / l.clip.reference_height.max(1e-3);
                shift += p.root_translation * scale * m;
            }
        }
        shift
    }

    /// Pinos nas partículas de referencial de cada osso rumo a `frames` com a força de cada osso
    /// (fração do erro corrigida por subpasso; 0 = sem pino). Pinos deste driver que não são mais
    /// pedidos saem do `Sim`.
    pub fn set_pins(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        frames: &[BoneFrame],
        strength: &[f32],
    ) {
        let mut want: Vec<(u32, Vec3, f32)> = Vec::new();
        for (b, bone) in inst.bones.iter().enumerate() {
            let s = strength.get(b).copied().unwrap_or(0.0);
            if s.is_nan() || s <= 0.0 || b >= frames.len() {
                continue;
            }
            for &k in &bone.frame {
                if let Some(&i) = bone.particles.get(k) {
                    want.push((i, frames[b].to_world(bone, bone.rest_body[k]), s.min(1.0)));
                }
            }
        }
        want.sort_by_key(|w| w.0);
        want.dedup_by_key(|w| w.0);
        let sub = sim.config.substeps.max(1) as f32;
        let h = sim.config.dt / sub;
        let mut topology_changed = false;
        let keep: Vec<u32> = want.iter().map(|w| w.0).collect();
        for &i in &self.pinned {
            if keep.binary_search(&i).is_err()
                && let Some(k) = sim.constraints.pins.iter().position(|p| p.particle == i)
            {
                sim.constraints.pins.remove(k);
                topology_changed = true;
            }
        }
        for &(i, target, s) in &want {
            if !sim.particles.is_alive(i) {
                continue;
            }
            let w_inv = sim.particles.inv_mass[i as usize];
            let compliance = if s >= 0.999 || w_inv <= 0.0 {
                0.0
            } else {
                h * h * w_inv * (1.0 - s) / s.max(1e-6)
            };
            if let Some(p) = sim.constraints.pins.iter_mut().find(|p| p.particle == i) {
                p.target = target;
                p.compliance = compliance;
            } else {
                sim.constraints.pins.push(PinConstraint {
                    particle: i,
                    target,
                    compliance,
                });
                topology_changed = true;
            }
        }
        if topology_changed {
            sim.invalidate_topology();
        }
        self.pinned = keep;
    }

    fn update_pins(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        pose: &Pose,
        targets: &PoseTargets,
        animated: &[bool],
    ) {
        let th = self.pin_threshold.clamp(0.0, 0.999);
        let total_mix: f32 = self.layers.iter().map(|l| l.mix).fold(0.0, f32::max);
        let w = self.weight * total_mix;
        if w <= th || self.layers.is_empty() {
            self.release_pins(sim);
            return;
        }
        let strength = ((w - th) / (1.0 - th)).clamp(0.0, 1.0).powi(2);
        let full = self.weight >= 0.999;
        // raiz: física (peso < 1) ou referência + clipe (peso 1)
        let root_state = kin.bones[inst.root].frame;
        let (root_centroid, root_rot) = if full {
            let (c0, r0) = *self
                .reference
                .get_or_insert((root_state.centroid, root_state.rotation));
            let q = targets.root_rotation.unwrap_or(Quat::IDENTITY);
            let scale = inst.height / self.layers[0].clip.reference_height.max(1e-3);
            let tr = if pose.has_root_translation {
                pose.root_translation * scale
            } else {
                Vec3::ZERO
            };
            let r0_spawn = r0;
            (c0 + r0_spawn * tr, (r0_spawn * q).normalize())
        } else {
            (root_state.centroid, root_state.rotation)
        };
        let joint_rot: Vec<Quat> = targets
            .rotation
            .iter()
            .zip(&targets.weight)
            .enumerate()
            .map(|(j, (&q, &wt))| {
                if wt > 0.0 {
                    q
                } else if full {
                    Quat::IDENTITY
                } else {
                    kin.joint_rel[j]
                }
            })
            .collect();
        let frames = forward_kinematics(inst, kin, root_centroid, root_rot, &joint_rot);
        let mut want: Vec<(u32, Vec3)> = Vec::new();
        for (b, bone) in inst.bones.iter().enumerate() {
            let pin_it = full || inst.parent_joint[b].map(|j| animated[j]).unwrap_or(false);
            if !pin_it {
                continue;
            }
            for &k in &bone.frame {
                if let Some(&i) = bone.particles.get(k) {
                    want.push((i, frames[b].to_world(bone, bone.rest_body[k])));
                }
            }
        }
        let sub = sim.config.substeps.max(1) as f32;
        let h = sim.config.dt / sub;
        // remove pinos que não são mais desejados
        let keep: Vec<u32> = want.iter().map(|w| w.0).collect();
        let mut topology_changed = false;
        for &i in &self.pinned {
            if !keep.contains(&i)
                && let Some(k) = sim.constraints.pins.iter().position(|p| p.particle == i)
            {
                sim.constraints.pins.remove(k);
                topology_changed = true;
            }
        }
        for &(i, target) in &want {
            let w_inv = sim.particles.inv_mass[i as usize];
            let compliance = if strength >= 0.999 || w_inv <= 0.0 {
                0.0
            } else {
                h * h * w_inv * (1.0 - strength) / strength.max(1e-6)
            };
            if let Some(p) = sim.constraints.pins.iter_mut().find(|p| p.particle == i) {
                p.target = target;
                p.compliance = compliance;
            } else {
                sim.constraints.pins.push(PinConstraint {
                    particle: i,
                    target,
                    compliance,
                });
                topology_changed = true;
            }
        }
        if topology_changed {
            sim.invalidate_topology();
        }
        self.pinned = keep;
    }

    /// Remove os pinos criados por este driver.
    pub fn release_pins(&mut self, sim: &mut Sim) {
        if self.pinned.is_empty() {
            return;
        }
        for &i in &self.pinned {
            if let Some(k) = sim.constraints.pins.iter().position(|p| p.particle == i) {
                sim.constraints.pins.remove(k);
            }
        }
        self.pinned.clear();
        sim.invalidate_topology();
    }
}

/// Cinemática direta: referenciais de todos os ossos a partir da raiz e das rotações relativas
/// das articulações. Raízes extras mantêm o referencial atual.
pub fn forward_kinematics(
    inst: &BodyInstance,
    kin: &BodyKinematics,
    root_centroid: Vec3,
    root_rotation: Quat,
    joint_rot: &[Quat],
) -> Vec<BoneFrame> {
    let nb = inst.bones.len();
    let mut frames: Vec<Option<BoneFrame>> = vec![None; nb];
    frames[inst.root] = Some(BoneFrame {
        centroid: root_centroid,
        rotation: root_rotation,
    });
    for (b, f) in frames.iter_mut().enumerate() {
        if inst.parent_joint[b].is_none() && b != inst.root {
            *f = Some(kin.bones[b].frame);
        }
    }
    let mut changed = true;
    let mut guard = 0;
    while changed && guard <= nb {
        changed = false;
        guard += 1;
        for (j, jt) in inst.joints.iter().enumerate() {
            if frames[jt.child].is_some() {
                continue;
            }
            let Some(pf) = frames[jt.parent] else {
                continue;
            };
            let q = joint_rot.get(j).copied().unwrap_or(Quat::IDENTITY);
            let rot = (pf.rotation * q).normalize();
            let anchor = pf.to_world(&inst.bones[jt.parent], jt.anchor_body);
            let child = &inst.bones[jt.child];
            frames[jt.child] = Some(BoneFrame {
                centroid: anchor + rot * (child.rest_centroid - jt.anchor_body),
                rotation: rot,
            });
            changed = true;
        }
    }
    frames
        .into_iter()
        .enumerate()
        .map(|(b, f)| f.unwrap_or(kin.bones[b].frame))
        .collect()
}

/// Ângulo em graus (para mensagens).
pub fn deg(a: f32) -> f32 {
    a * 180.0 / PI
}
