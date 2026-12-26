//! Pele do corpo: malha visual ligada aos ossos (skinning linear) e o volume que a carne
//! preenche.
//!
//! - [`humano`]: humanoide com a malha base do MakeHuman (CC0, `assets/modelos/humano_base.evhm`)
//!   ajustada ao esqueleto do gerador (altura, idade, proporções pelos ossos; gênero, idade,
//!   peso e músculo pelos alvos macro do MakeHuman).
//! - [`procedural`]: qualquer outro esqueleto (quadrúpede, criatura, verme, OpenSim): campo de
//!   distância com união suave das cápsulas dos ossos → marching cubes → suavização de Taubin,
//!   pesos pela distância aos ossos.
//! - [`volume`]: amostras da carne dentro da malha (voxelização com preenchimento por fora e
//!   profundidade até a pele), usadas pelo [`crate::spawn_body`].
//!
//! A malha fica no espaço do corpo **da definição** (sem a escala do spawn), na pose de repouso.
//! Na simulação, cada vértice segue os ossos: `Σ wᵦ (centroideᵦ + Rᵦ (v·escala − repousoᵦ))`
//! ([`SkinMesh::deform`]). Tudo é determinístico (mesma definição → mesma malha, bit a bit).

pub mod humano;
mod mc;
pub mod procedural;
pub mod volume;

use crate::def::{BodyDef, Species};
use crate::instance::{BodyInstance, BoneFrame};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use humano::{HUMAN_BONES, HUMAN_FORMAT_VERSION, HUMAN_MAGIC, HumanBase, HumanTarget};
pub use volume::{FleshSample, flesh_samples};

/// Erro ao ler ou gravar a malha base.
#[derive(Debug, Error)]
pub enum SkinError {
    /// Cabeçalho, versão ou conteúdo inválido.
    #[error("malha base inválida: {0}")]
    Formato(String),
    /// Falha de E/S.
    #[error("erro de E/S em {caminho}: {erro}")]
    Io {
        /// Arquivo.
        caminho: String,
        /// Erro original.
        erro: std::io::Error,
    },
}

/// Até quatro ossos por vértice (índices em `BodyDef::bones`), pesos somando 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkinWeights {
    /// Ossos.
    pub bones: [u16; 4],
    /// Pesos (zero nos que sobram).
    pub weights: [f32; 4],
}

impl SkinWeights {
    /// Osso com o maior peso.
    pub fn dominant(&self) -> usize {
        let mut k = 0;
        for i in 1..4 {
            if self.weights[i] > self.weights[k] {
                k = i;
            }
        }
        self.bones[k] as usize
    }

    /// Peso do osso `bone` (0 se não influencia).
    pub fn weight_of(&self, bone: usize) -> f32 {
        (0..4)
            .filter(|&i| self.bones[i] as usize == bone)
            .map(|i| self.weights[i])
            .sum()
    }

    /// Pesos a partir de pares (osso, peso): fica com os quatro maiores e normaliza.
    pub fn from_pairs(pairs: &mut Vec<(u16, f32)>) -> Self {
        pairs.retain(|p| p.1 > 0.0 && p.1.is_finite());
        pairs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        pairs.truncate(4);
        let soma: f32 = pairs.iter().map(|p| p.1).sum();
        let mut w = SkinWeights::default();
        if soma <= 0.0 {
            w.weights[0] = 1.0;
            return w;
        }
        for (i, &(b, x)) in pairs.iter().enumerate() {
            w.bones[i] = b;
            w.weights[i] = x / soma;
        }
        w
    }
}

/// Acabamento visual de um vértice (o `render` escolhe o sombreamento).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SkinFinish {
    /// Pele.
    #[default]
    Pele,
    /// Cabelo.
    Cabelo,
    /// Roupa (tecido).
    Roupa,
    /// Calçado (couro).
    Calcado,
    /// Olho (esclera, íris e pupila pela cor).
    Olho,
    /// Pelagem / couro de animal.
    Pelagem,
}

/// De onde veio a malha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkinSource {
    /// Malha base do MakeHuman ajustada ao esqueleto.
    MakeHuman,
    /// Malha procedural (campo de distância dos ossos).
    #[default]
    Procedural,
}

/// Malha visual de um corpo na pose de repouso (espaço do corpo da definição).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkinMesh {
    /// Posições, m.
    pub positions: Vec<Vec3>,
    /// Normais unitárias (para fora).
    pub normals: Vec<Vec3>,
    /// Triângulos (anti-horário visto de fora).
    pub triangles: Vec<[u32; 3]>,
    /// Pesos de skin por vértice.
    pub weights: Vec<SkinWeights>,
    /// Cor linear por vértice.
    pub colors: Vec<[f32; 3]>,
    /// Acabamento por vértice.
    pub finishes: Vec<SkinFinish>,
    /// Origem da malha.
    pub source: SkinSource,
}

/// Opções da pele.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinOptions {
    /// Veste o humano com roupa simples (camisa, calça, sapato).
    pub clothing: bool,
    /// Tom de pele linear (`None` = pela etnia dos parâmetros).
    pub skin_tone: Option<[f32; 3]>,
    /// Cor da camisa (linear).
    pub shirt: [f32; 3],
    /// Cor da calça (linear).
    pub pants: [f32; 3],
    /// Cor do sapato (linear).
    pub shoes: [f32; 3],
    /// Cor do cabelo (linear).
    pub hair: [f32; 3],
    /// Resolução da malha procedural: células por raio do osso mais fino (2 a 6).
    pub procedural_detail: f32,
}

impl Default for SkinOptions {
    fn default() -> Self {
        Self {
            clothing: true,
            skin_tone: None,
            shirt: [0.16, 0.22, 0.34],
            pants: [0.10, 0.08, 0.06],
            shoes: [0.05, 0.03, 0.02],
            hair: [0.035, 0.022, 0.012],
            procedural_detail: 3.0,
        }
    }
}

/// Pele de uma definição de corpo: a malha do MakeHuman quando o esqueleto é o humanoide do
/// gerador (e a malha base está disponível), senão a procedural.
///
/// O resultado só depende da definição e das opções; as últimas peles calculadas ficam num
/// cache pequeno (populações com a mesma definição não refazem a malha).
pub fn skin_for_def(def: &BodyDef, opts: &SkinOptions) -> SkinMesh {
    pele(def, opts, true)
}

/// Pele que a carne preenche. No esqueleto parcial ela fica de frente para +Z, sem seguir a frente do arquivo: a
/// carne muda o peso do corpo, e as políticas de andar foram treinadas com ela assim.
pub(crate) fn pele_da_carne(def: &BodyDef) -> SkinMesh {
    pele(def, &SkinOptions::default(), false)
}

/// `virar`: a pele do esqueleto parcial acompanha a frente dele.
fn pele(def: &BodyDef, opts: &SkinOptions, virar: bool) -> SkinMesh {
    use std::sync::{Arc, Mutex};
    static CACHE: Mutex<Vec<(u64, Arc<SkinMesh>)>> = Mutex::new(Vec::new());
    let chave = postcard::to_allocvec(&(def, opts, virar)).ok().map(|b| {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for x in b {
            h ^= x as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    });
    if let Some(k) = chave
        && let Ok(c) = CACHE.lock()
        && let Some((_, m)) = c.iter().find(|(h, _)| *h == k)
    {
        return (**m).clone();
    }
    let m = if def.params.species == Species::Humanoid
        && let Some(base) = HumanBase::embedded()
        && let Some(m) = humano::fit_human(base, def, opts)
    {
        m
    } else if def.params.species == Species::Humanoid
        && let Some(base) = HumanBase::embedded()
        && let Some(m) = partial_human_skin(base, def, opts, virar)
    {
        m
    } else {
        procedural::procedural_skin(def, opts)
    };
    if let Some(k) = chave
        && let Ok(mut c) = CACHE.lock()
    {
        if c.len() >= 12 {
            c.remove(0);
        }
        c.push((k, Arc::new(m.clone())));
    }
    m
}

/// Osso do esqueleto parcial (OpenSim de marcha: pelve, fêmur, tíbia, calcâneo, tronco) que
/// faz as vezes de um osso do humanoide do gerador.
pub fn osso_equivalente(def: &BodyDef, humano: &str) -> Option<usize> {
    fn lado(n: &str) -> Option<&str> {
        n.rsplit('_').next().filter(|s| *s == "l" || *s == "r")
    }
    let candidatos: Vec<String> = match humano {
        "pelvis" => vec!["pelvis".into()],
        h if h.starts_with("thigh_") => vec![format!("femur_{}", lado(h)?)],
        h if h.starts_with("calf_") => vec![format!("tibia_{}", lado(h)?)],
        h if h.starts_with("foot_") => {
            vec![format!("calcn_{}", lado(h)?), format!("talus_{}", lado(h)?)]
        }
        h if h.starts_with("upperarm_") => vec![format!("humerus_{}", lado(h)?)],
        h if h.starts_with("lowerarm_") => {
            vec![format!("radius_{}", lado(h)?), format!("ulna_{}", lado(h)?)]
        }
        h if h.starts_with("hand_") => vec![format!("hand_{}", lado(h)?)],
        _ => Vec::new(),
    };
    candidatos
        .iter()
        .find_map(|c| def.bone(c))
        .or_else(|| def.bone(humano))
        // o resto (coluna, pescoço, cabeça, braços que o modelo não tem) segue o tronco
        .or_else(|| def.bone("torso"))
        .or_else(|| def.bone("pelvis"))
}

/// Giro que leva a frente do humanoide do gerador (+Z) à frente em que este corpo nasce, tirada do lado de cada
/// perna: a do OpenSim é +X. `None` sem as duas pernas.
pub fn rumo(def: &BodyDef) -> Option<Quat> {
    let coxa = |nome: &str| {
        let b = osso_equivalente(def, nome)?;
        let j = def.joints.iter().find(|j| j.child == b)?;
        Some(j.anchor)
    };
    let frente = (coxa("thigh_l")? - coxa("thigh_r")?).cross(Vec3::Y);
    (frente.length_squared() > 1e-8).then(|| Quat::from_rotation_y(frente.x.atan2(frente.z)))
}

/// Pele do MakeHuman para um esqueleto humano parcial (o OpenSim de marcha não tem braços nem
/// cabeça, e o ajuste direto pede todos os ossos do gerador): ajusta a malha num humanoide
/// completo do gerador com os mesmos parâmetros, alinha pela pelve e religa os pesos aos ossos
/// que existem (coxa → fêmur, canela → tíbia, pé → calcâneo; o que falta segue o tronco).
/// Só visual: física e controle continuam com o esqueleto do arquivo. Sem as pernas e a pelve
/// no esqueleto, devolve `None` (fica a pele procedural).
fn partial_human_skin(
    base: &HumanBase,
    def: &BodyDef,
    opts: &SkinOptions,
    virar: bool,
) -> Option<SkinMesh> {
    for n in ["pelvis", "femur_l", "femur_r", "tibia_l", "tibia_r"] {
        def.bone(n)?;
    }
    let completo = crate::generate(&def.params, 0);
    let mut m = humano::fit_human(base, &completo, opts)?;
    let p_def = def.bones[def.bone("pelvis")?].head;
    let p_ger = completo.bones[completo.bone("pelvis")?].head;
    // o gerador nasce de frente para +Z, e o esqueleto do arquivo pode ter outra frente
    if virar {
        let giro = rumo(def)?;
        for p in &mut m.positions {
            *p = p_def + giro * (*p - p_ger);
        }
        for n in &mut m.normals {
            *n = giro * *n;
        }
    } else {
        let desl = p_def - p_ger;
        for p in &mut m.positions {
            *p += desl;
        }
    }
    let mapa: Vec<u16> = completo
        .bones
        .iter()
        .map(|b| osso_equivalente(def, &b.name).map(|i| i as u16))
        .collect::<Option<_>>()?;
    for w in &mut m.weights {
        let mut novo = SkinWeights {
            bones: [0; 4],
            weights: [0.0; 4],
        };
        let mut n = 0;
        for k in 0..4 {
            if w.weights[k] <= 0.0 {
                continue;
            }
            let b = mapa.get(w.bones[k] as usize).copied().unwrap_or(0);
            // pesos de ossos que viraram o mesmo somam
            if let Some(j) = (0..n).find(|&j| novo.bones[j] == b) {
                novo.weights[j] += w.weights[k];
            } else if n < 4 {
                novo.bones[n] = b;
                novo.weights[n] = w.weights[k];
                n += 1;
            }
        }
        *w = novo;
    }
    Some(m)
}

/// Recalcula normais por área dos triângulos.
pub fn compute_normals(positions: &[Vec3], triangles: &[[u32; 3]], out: &mut Vec<Vec3>) {
    out.clear();
    out.resize(positions.len(), Vec3::ZERO);
    for t in triangles {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        if a >= positions.len() || b >= positions.len() || c >= positions.len() {
            continue;
        }
        let n = (positions[b] - positions[a]).cross(positions[c] - positions[a]);
        out[a] += n;
        out[b] += n;
        out[c] += n;
    }
    for n in out.iter_mut() {
        *n = n.normalize_or(Vec3::Y);
    }
}

impl SkinMesh {
    /// Quantidade de vértices.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Caixa (mínimo, máximo) das posições.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for p in &self.positions {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        (lo, hi)
    }

    /// Recalcula as normais de repouso.
    pub fn recompute_normals(&mut self) {
        let mut n = Vec::new();
        compute_normals(&self.positions, &self.triangles, &mut n);
        self.normals = n;
    }

    /// Posições de repouso com a escala do spawn (o espaço de `BoneInstance::rest_body`).
    pub fn scaled_positions(&self, inst: &BodyInstance) -> Vec<Vec3> {
        let sc = inst.spawn.scale;
        self.positions.iter().map(|p| *p * sc).collect()
    }

    /// Deforma a malha pelos referenciais atuais dos ossos (skinning linear) e recalcula as
    /// normais. `frames[b]` é o referencial do osso `b` ([`BodyInstance::bone_frame`]).
    pub fn deform(
        &self,
        inst: &BodyInstance,
        frames: &[BoneFrame],
        out_pos: &mut Vec<Vec3>,
        out_nrm: &mut Vec<Vec3>,
    ) {
        let sc = inst.spawn.scale;
        out_pos.clear();
        out_pos.reserve(self.positions.len());
        let nb = inst.bones.len().min(frames.len());
        for (p, w) in self.positions.iter().zip(&self.weights) {
            let v = *p * sc;
            let mut acc = Vec3::ZERO;
            let mut soma = 0.0;
            for k in 0..4 {
                let wk = w.weights[k];
                let b = w.bones[k] as usize;
                if wk <= 0.0 || b >= nb {
                    continue;
                }
                let f = &frames[b];
                acc += (f.centroid + f.rotation * (v - inst.bones[b].rest_centroid)) * wk;
                soma += wk;
            }
            out_pos.push(if soma > 0.0 {
                acc / soma
            } else {
                inst.spawn.translation + inst.spawn.rotation * v
            });
        }
        compute_normals(out_pos, &self.triangles, out_nrm);
    }
}

/// Cor linear de pele pela etnia (`african`, `asian`, `caucasian` em `proportions`; 1/3 cada
/// quando ausentes).
pub fn skin_tone_for(def: &BodyDef) -> [f32; 3] {
    let p = &def.params.proportions;
    let af = p.get("african").copied().unwrap_or(1.0 / 3.0).max(0.0);
    let asn = p.get("asian").copied().unwrap_or(1.0 / 3.0).max(0.0);
    let ca = p.get("caucasian").copied().unwrap_or(1.0 / 3.0).max(0.0);
    let s = (af + asn + ca).max(1e-6);
    let (af, asn, ca) = (af / s, asn / s, ca / s);
    let t_af = [0.16, 0.085, 0.05];
    let t_as = [0.56, 0.38, 0.25];
    let t_ca = [0.66, 0.42, 0.32];
    [
        t_af[0] * af + t_as[0] * asn + t_ca[0] * ca,
        t_af[1] * af + t_as[1] * asn + t_ca[1] * ca,
        t_af[2] * af + t_as[2] * asn + t_ca[2] * ca,
    ]
}
