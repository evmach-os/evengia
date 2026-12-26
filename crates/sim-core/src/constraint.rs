//! Restrições resolvidas pelo solver XPBD.
//!
//! Contatos (partícula-partícula e partícula-colisor) não ficam guardados: são achados a cada
//! subpasso pela grade espacial.

use crate::material::MaterialId;
use crate::particle::BodyId;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Índice "nenhum" (ex.: quarto vértice de um [`VolumeConstraint`] em 2D).
pub const NONE_INDEX: u32 = u32::MAX;

/// Papel de uma restrição de distância.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DistanceKind {
    /// Ligação estrutural (sólido, corpo mole, tecido).
    #[default]
    Structural,
    /// Dobra (tecido, corda): liga partículas a dois passos de distância.
    Bend,
    /// Articulação entre ossos.
    Joint,
    /// Carne presa ao osso.
    Attachment,
    /// Corda/cabo que só resiste a tração.
    Tether,
    /// Ligante entre duas peças de uma construção (argamassa, cimento, cola, prego, parafuso,
    /// cavilha, barro, amarração); o [`MaterialId`] é o material do ligante, cujas propriedades
    /// de ligação (fogo, umidade, esmagamento) ficam no crate `materials`. No solver resiste nos
    /// dois sentidos mas só **quebra por tração** (`l > rest` com deformação acima de
    /// `break_strain`): comprimida, quem leva a carga é o contato entre as peças, e o
    /// esmagamento do ligante é conferido fora do solver, pelo limite de compressão do ligante.
    Ligante(MaterialId),
}

impl DistanceKind {
    /// Código numérico do papel (chave de topologia e buffer da GPU): `Structural` 0, `Bend` 1,
    /// `Joint` 2, `Attachment` 3, `Tether` 4, `Ligante` 5.
    pub fn code(self) -> u32 {
        match self {
            DistanceKind::Structural => 0,
            DistanceKind::Bend => 1,
            DistanceKind::Joint => 2,
            DistanceKind::Attachment => 3,
            DistanceKind::Tether => 4,
            DistanceKind::Ligante(_) => 5,
        }
    }

    /// Só quebra por tração (ligante): a compressão não conta para a quebra no solver.
    pub fn breaks_only_in_tension(self) -> bool {
        matches!(self, DistanceKind::Ligante(_))
    }

    /// Liga partículas de um grupo fraturável: a fratura por impacto confere estas ligações e o
    /// grupo se divide pelos componentes ligados por elas (`Structural` e `Ligante` — peças
    /// unidas por ligante formam um corpo rígido composto que se parte nas juntas rompidas).
    pub fn joins_fracture_groups(self) -> bool {
        matches!(self, DistanceKind::Structural | DistanceKind::Ligante(_))
    }
}

/// Distância entre duas partículas, com compliance XPBD e quebra por deformação.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DistanceConstraint {
    /// Partícula A.
    pub a: u32,
    /// Partícula B.
    pub b: u32,
    /// Comprimento de repouso, m.
    pub rest: f32,
    /// Compliance XPBD (inverso da rigidez), m/N. 0 = rígida.
    pub compliance: f32,
    /// Deformação relativa |l - rest| / rest acima da qual quebra (`INFINITY` = nunca).
    pub break_strain: f32,
    /// Papel.
    pub kind: DistanceKind,
    /// Já quebrou (ignorada pelo solver; removida na compactação).
    pub broken: bool,
}

impl DistanceConstraint {
    /// Nova restrição não quebrável.
    pub fn new(a: u32, b: u32, rest: f32, compliance: f32) -> Self {
        Self {
            a,
            b,
            rest,
            compliance,
            break_strain: f32::INFINITY,
            kind: DistanceKind::Structural,
            broken: false,
        }
    }

    /// Mesma restrição com outro papel.
    pub fn with_kind(mut self, kind: DistanceKind) -> Self {
        self.kind = kind;
        self
    }

    /// Mesma restrição com limite de quebra.
    pub fn with_break_strain(mut self, break_strain: f32) -> Self {
        self.break_strain = break_strain;
        self
    }
}

/// Volume de um tetraedro (3D) ou área de um triângulo (2D, `p[3] == NONE_INDEX`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolumeConstraint {
    /// Vértices.
    pub p: [u32; 4],
    /// Volume (ou área) de repouso.
    pub rest: f32,
    /// Compliance XPBD.
    pub compliance: f32,
}

/// Grupo com restrição de forma (shape matching): sólidos rígidos ou quase rígidos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeMatchGroup {
    /// Partículas do grupo.
    pub particles: Vec<u32>,
    /// Posição de repouso de cada partícula relativa ao centro de massa de repouso.
    pub rest_offsets: Vec<Vec3>,
    /// Rigidez de 0 a 1 (1 = rígido).
    pub stiffness: f32,
    /// Corpo dono.
    pub body: BodyId,
    /// O grupo se divide quando as ligações estruturais entre suas partículas quebram.
    pub allow_fracture: bool,
}

/// Músculo: distância ativa entre pontos de inserção, comprimento-alvo controlado pela
/// ativação (0 a 1), com força limitada pelo modelo de Hill (força-comprimento e força-velocidade).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MuscleConstraint {
    /// Partícula de origem.
    pub a: u32,
    /// Partícula de inserção.
    pub b: u32,
    /// Comprimento ótimo da fibra + tendão em repouso, m.
    pub optimal_length: f32,
    /// Comprimento do tendão (folga), m.
    pub tendon_slack: f32,
    /// Força isométrica máxima, N.
    pub max_force: f32,
    /// Contração máxima relativa (ex.: 0.4 = encurta até 60% do ótimo).
    pub max_contraction: f32,
    /// Ativação de 0 a 1 (entrada da IA ou do controlador).
    pub activation: f32,
    /// Amortecimento passivo.
    pub damping: f32,
    /// Corpo dono.
    pub body: BodyId,
    /// Saída: tensão no último passo, N.
    pub tension: f32,
    /// Saída: comprimento no último passo, m.
    pub length: f32,
}

impl MuscleConstraint {
    /// Novo músculo entre `a` e `b` com comprimento ótimo e força máxima; sem tendão,
    /// contração máxima de 40%, amortecimento de 0,5 N·s/m e ativação zero.
    pub fn new(a: u32, b: u32, optimal_length: f32, max_force: f32) -> Self {
        Self {
            a,
            b,
            optimal_length,
            tendon_slack: 0.0,
            max_force,
            max_contraction: 0.4,
            activation: 0.0,
            damping: 0.5,
            body: BodyId::NONE,
            tension: 0.0,
            length: optimal_length,
        }
    }

    /// Comprimento-alvo para a ativação atual:
    /// `L* = (ótimo - folga) * (1 - ativação * contração máxima) + folga`.
    pub fn target_length(&self) -> f32 {
        let slack = self.tendon_slack.clamp(0.0, self.optimal_length * 0.99);
        let act = self.activation.clamp(0.0, 1.0);
        (self.optimal_length - slack) * (1.0 - act * self.max_contraction.clamp(0.0, 0.95)) + slack
    }
}

/// Face aerodinâmica (triângulo de tecido, folha, vela): recebe arrasto do vento pela normal,
/// o que faz bandeiras tremularem. A força é dividida igualmente entre os três vértices.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AeroFace {
    /// Vértices.
    pub p: [u32; 3],
    /// Coeficiente de arrasto normal (≈ 1 para placa plana).
    pub drag: f32,
    /// Coeficiente de sustentação tangencial (0 a ~0,3).
    pub lift: f32,
}

/// Limite de ângulo no vértice `b` do caminho a-b-c (articulações tipo dobradiça).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AngleConstraint {
    /// Partícula A.
    pub a: u32,
    /// Vértice.
    pub b: u32,
    /// Partícula C.
    pub c: u32,
    /// Ângulo mínimo, rad.
    pub min_angle: f32,
    /// Ângulo máximo, rad.
    pub max_angle: f32,
    /// Compliance XPBD.
    pub compliance: f32,
}

/// Prende uma partícula a um ponto do mundo (editor, gancho, animação).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PinConstraint {
    /// Partícula.
    pub particle: u32,
    /// Alvo, m.
    pub target: Vec3,
    /// Compliance XPBD.
    pub compliance: f32,
}

/// Todas as restrições persistentes da simulação.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Constraints {
    /// Distância.
    pub distance: Vec<DistanceConstraint>,
    /// Volume/área.
    pub volume: Vec<VolumeConstraint>,
    /// Shape matching.
    pub shape: Vec<ShapeMatchGroup>,
    /// Músculos.
    pub muscle: Vec<MuscleConstraint>,
    /// Limites de ângulo.
    pub angle: Vec<AngleConstraint>,
    /// Pinos.
    pub pins: Vec<PinConstraint>,
    /// Faces aerodinâmicas (vento em tecido e folhas). Não entram na coloração: a força de cada
    /// face é juntada por partícula em ordem fixa.
    #[serde(default)]
    pub aero: Vec<AeroFace>,
}

impl Constraints {
    /// Restrições de distância quebradas ainda não compactadas.
    pub fn broken_count(&self) -> usize {
        self.distance.iter().filter(|d| d.broken).count()
    }

    /// Total de restrições (faces aerodinâmicas não contam: são forças).
    pub fn count(&self) -> usize {
        self.distance.len()
            + self.volume.len()
            + self.shape.len()
            + self.muscle.len()
            + self.angle.len()
            + self.pins.len()
    }
}
