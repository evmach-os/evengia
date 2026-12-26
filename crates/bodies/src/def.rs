//! Definições de corpo (dados puros, serializáveis em RON).
//!
//! Convenção: metros, quilogramas, newtons, radianos; Y para cima; posições dos ossos no
//! espaço do corpo em pose de repouso, com a origem entre os pés. O corpo olha para +Z e o
//! lado esquerdo fica em +X (sufixo `_l`); o direito em -X (sufixo `_r`), como no glTF.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Osso: segmento rígido da cabeça (`head`) à ponta (`tail`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoneDef {
    /// Nome único no esqueleto (ex.: `femur_r`, `head`).
    pub name: String,
    /// Índice do osso pai.
    pub parent: Option<usize>,
    /// Início, espaço do corpo.
    pub head: Vec3,
    /// Fim, espaço do corpo.
    pub tail: Vec3,
    /// Raio do osso, m.
    pub radius: f32,
    /// Massa do segmento (osso + carne), kg.
    pub mass: f32,
    /// Material do osso.
    pub material: String,
}

impl Default for BoneDef {
    fn default() -> Self {
        Self {
            name: String::new(),
            parent: None,
            head: Vec3::ZERO,
            tail: Vec3::Y * 0.3,
            radius: 0.03,
            mass: 1.0,
            material: "osso".into(),
        }
    }
}

/// Tipo de articulação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JointKind {
    /// Dobradiça em torno de `axis` (espaço do corpo), ângulos em rad.
    Hinge {
        /// Eixo.
        axis: Vec3,
        /// Ângulo mínimo.
        min: f32,
        /// Ângulo máximo.
        max: f32,
    },
    /// Esférica com cone máximo, rad.
    Ball {
        /// Meio-ângulo do cone.
        cone: f32,
    },
    /// Solda.
    Fixed,
}

/// Articulação entre osso pai e filho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointDef {
    /// Nome.
    pub name: String,
    /// Osso pai.
    pub parent: usize,
    /// Osso filho.
    pub child: usize,
    /// Ponto da articulação, espaço do corpo.
    pub anchor: Vec3,
    /// Tipo.
    pub kind: JointKind,
}

/// Ponto de um músculo preso a um osso.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MusclePoint {
    /// Osso.
    pub bone: usize,
    /// Posição no espaço do corpo (pose de repouso).
    pub pos: Vec3,
}

/// Músculo (modelo de Hill), como no OpenSim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MuscleDef {
    /// Nome (ex.: `vasti_r`).
    pub name: String,
    /// Origem.
    pub origin: MusclePoint,
    /// Inserção.
    pub insertion: MusclePoint,
    /// Pontos de passagem.
    pub via: Vec<MusclePoint>,
    /// Força isométrica máxima, N.
    pub max_isometric_force: f32,
    /// Comprimento ótimo da fibra, m.
    pub optimal_fiber_length: f32,
    /// Folga do tendão, m.
    pub tendon_slack_length: f32,
    /// Ângulo de penação, rad.
    pub pennation: f32,
    /// Velocidade máxima de contração, comprimentos ótimos por segundo.
    pub max_contraction_velocity: f32,
}

impl Default for MuscleDef {
    fn default() -> Self {
        let p = MusclePoint {
            bone: 0,
            pos: Vec3::ZERO,
        };
        Self {
            name: String::new(),
            origin: p.clone(),
            insertion: p,
            via: Vec::new(),
            max_isometric_force: 1000.0,
            optimal_fiber_length: 0.1,
            tendon_slack_length: 0.1,
            pennation: 0.0,
            max_contraction_velocity: 10.0,
        }
    }
}

/// Camada da carne, contada a partir da superfície da pele.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FleshLayer {
    /// Profundidade máxima da camada a partir da pele, m (acumulada: a camada vai do fim da
    /// anterior até aqui). A última camada costuma ser `f32::INFINITY` ("o resto").
    pub max_depth: f32,
    /// Material da camada (ex.: `pele`, `gordura`, `musculo`).
    pub material: String,
}

impl Default for FleshLayer {
    fn default() -> Self {
        Self {
            max_depth: f32::INFINITY,
            material: "musculo".into(),
        }
    }
}

/// Camadas padrão da carne humana (as mesmas do composto `corpo_humano` do crate
/// `materials`): pele até 3 mm, gordura até 13 mm, músculo no resto.
pub fn default_flesh_layers() -> Vec<FleshLayer> {
    vec![
        FleshLayer {
            max_depth: 0.003,
            material: "pele".into(),
        },
        FleshLayer {
            max_depth: 0.013,
            material: "gordura".into(),
        },
        FleshLayer {
            max_depth: f32::INFINITY,
            material: "musculo".into(),
        },
    ]
}

/// Carne entre osso e pele, por camadas (material composto).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FleshDef {
    /// Material composto da carne (ex.: `corpo_humano`: pele, gordura, músculo).
    pub composite: String,
    /// Espessura da carne por osso (nome → m); ausente = `default_thickness`.
    pub thickness: BTreeMap<String, f32>,
    /// Espessura padrão, m.
    pub default_thickness: f32,
    /// Espaçamento das partículas de carne, m.
    pub spacing: f32,
    /// Rigidez da carne, 0..1.
    pub stiffness: f32,
    /// Camadas por profundidade a partir da pele (a partícula recebe o material da camada
    /// que contém a sua face externa). Vazio = só o material `musculo`.
    pub layers: Vec<FleshLayer>,
}

impl Default for FleshDef {
    fn default() -> Self {
        Self {
            composite: "corpo_humano".into(),
            thickness: BTreeMap::new(),
            default_thickness: 0.04,
            spacing: 0.04,
            stiffness: 0.2,
            layers: default_flesh_layers(),
        }
    }
}

impl FleshDef {
    /// Espessura da carne em volta do osso `bone` (nome), m.
    pub fn thickness_of(&self, bone: &str) -> f32 {
        self.thickness
            .get(bone)
            .copied()
            .unwrap_or(self.default_thickness)
    }

    /// Material da camada que contém a profundidade `depth` (m, a partir da pele).
    pub fn layer_material(&self, depth: f32) -> &str {
        self.layers
            .iter()
            .find(|l| depth < l.max_depth)
            .or(self.layers.last())
            .map(|l| l.material.as_str())
            .unwrap_or("musculo")
    }
}

/// Espécie (forma geral do corpo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Species {
    /// Humano.
    #[default]
    Humanoid,
    /// Quadrúpede.
    Quadruped,
    /// Criatura simples (2 a 4 patas, para a primeira IA).
    Critter,
    /// Verme / corpo segmentado.
    Worm,
}

/// Parâmetros do gerador de corpos (também vêm do `.mhm` do MPFB e do genoma nas eras).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyParams {
    /// Espécie.
    pub species: Species,
    /// Altura, m.
    pub height: f32,
    /// Idade, anos.
    pub age: f32,
    /// Massa total, kg.
    pub mass: f32,
    /// Força muscular relativa (1 = média).
    pub muscle_strength: f32,
    /// Gordura relativa (1 = média).
    pub fat: f32,
    /// Proporções livres (ex.: `leg_length` = 1.0, `arm_length`, `shoulder_width`).
    pub proportions: BTreeMap<String, f32>,
    /// Metabolismo relativo (eras).
    pub metabolism: f32,
}

impl Default for BodyParams {
    fn default() -> Self {
        Self {
            species: Species::Humanoid,
            height: 1.75,
            age: 30.0,
            mass: 70.0,
            muscle_strength: 1.0,
            fat: 1.0,
            proportions: BTreeMap::new(),
            metabolism: 1.0,
        }
    }
}

/// Definição completa de um corpo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyDef {
    /// Versão do formato.
    pub version: u32,
    /// Nome.
    pub name: String,
    /// Parâmetros que geraram o corpo.
    pub params: BodyParams,
    /// Ossos.
    pub bones: Vec<BoneDef>,
    /// Articulações.
    pub joints: Vec<JointDef>,
    /// Músculos.
    pub muscles: Vec<MuscleDef>,
    /// Carne.
    pub flesh: Option<FleshDef>,
    /// Osso da cabeça (câmera da cabeça, visão).
    pub head_bone: Option<usize>,
    /// Posição dos olhos no espaço do corpo.
    pub eye_offset: Vec3,
}

impl BodyDef {
    /// Índice do osso pelo nome.
    pub fn bone(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }
}
