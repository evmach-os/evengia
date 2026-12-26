//! `bodies`: esqueleto, músculos (modelo de Hill), carne, gerador de corpos, controlador de
//! equilíbrio, sensores, animação não física como alvo dos músculos e pele (malha visual ligada
//! aos ossos, que também dá o volume da carne: [`skin`]).
//!
//! Contrato público mínimo (docs/CONTRACTS.md §5): os tipos de definição em [`def`], que o
//! `import` (OpenSim, MPFB) e o `generators` produzem.
//!
//! Fluxo típico por passo de simulação (use [`recommended_sim_config`]):
//!
//! 1. [`BodyKinematics::compute`] lê o estado do corpo das partículas;
//! 2. um controlador ([`BalanceController`], [`GaitController`] ou a IA) gera excitações
//!    (0 a 1 por músculo), opcionalmente com alvos de [`AnimationDriver`];
//! 3. [`MuscleDriver`] integra excitação → ativação e escreve nas `MuscleConstraint`;
//! 4. `Sim::step`; depois [`BodySensors`] lê a observação.
//!
//! Os controladores escritos à mão usam ponto de equilíbrio (modelo λ): a pose-alvo vira o
//! comprimento-alvo de cada músculo e o solver, que resolve o músculo como distância ativa com
//! teto de força de Hill, segura a pose. Para corpos bípedes há uma ajuda externa opcional
//! (`assist`), descrita em [`balance`].
//!
//! **Locomoção.** A marcha *treinada por músculos* ([`GaitController`] e a política residual da
//! IA) está em **alpha** (`docs/IA-LOCOMOCAO.md`): a criatura anda em chão firme, o humano não.
//! Personagens jogáveis e NPCs usam a marcha **assistida por animação**
//! ([`AnimatedLocomotion`], módulo [`locomotion`]): cápsula de personagem conduzindo a raiz,
//! ciclo de marcha procedural com IK de pé e a física seguindo a pose por pinos e músculos
//! (impactos fortes derrubam; o corpo levanta sozinho).

pub mod anim;
pub mod balance;
pub mod control;
pub mod def;
pub mod face;
pub mod file;
pub mod flexao;
pub mod gait;
pub mod generate;
pub mod geom;
pub mod instance;
pub mod kinematics;
pub mod locomotion;
pub mod muscle;
pub mod sensors;
pub mod skin;
pub mod spawn;
pub mod tissue;

pub use anim::{
    AnimEvent, AnimationClip, AnimationDriver, BoneTrack, Interpolation, Pose, RotationKey,
    TranslationKey, builtin_clip, builtin_clips, canonical_bone_name,
};
pub use balance::{AssistGains, BalanceController, BalanceState, assist_upright};
pub use control::{JointServo, MomentArms, PdGains, PoseTargets};
pub use def::{
    BodyDef, BodyParams, BoneDef, FleshDef, FleshLayer, JointDef, JointKind, MuscleDef,
    MusclePoint, Species, default_flesh_layers,
};
pub use face::{Expression, FaceState, Viseme, VisemeKey, visemes_from_text};
pub use file::{BodyError, body_from_ron, body_to_ron, load_body, save_body, validate_body};
pub use flexao::{Fase, Flexao, PREPARO_S};
pub use gait::{GaitController, GaitPattern};
pub use generate::{apply_genes, generate, generate_from_genome, sanitize_params};
pub use instance::{
    BodyInstance, BoneFrame, BoneInstance, JointInstance, LegChain, MuscleInstance,
};
pub use kinematics::BodyKinematics;
pub use locomotion::{
    AnimatedLocomotion, LocomotionClips, LocomotionParams, LocomotionState, capsule_push,
    ground_height,
};
pub use muscle::MuscleDriver;
pub use sensors::BodySensors;
pub use skin::{
    FleshSample, HumanBase, SkinError, SkinFinish, SkinMesh, SkinOptions, SkinSource, SkinWeights,
    skin_for_def,
};
pub use spawn::{SpawnOptions, spawn_body, try_spawn_body};
pub use tissue::{body_materials, ensure_body_materials};

/// Versão do formato de definição de corpo.
pub const BODY_FORMAT_VERSION: u32 = 1;

/// Configuração do `Sim` recomendada para corpos com músculos.
///
/// - 16 subpassos fixos: a rigidez do músculo resolvido como distância ativa cresce com `1/h²`,
///   e a troca automática de subpassos entre passos injeta energia nos grupos rígidos em
///   contato com o chão (o corpo "pula").
/// - 3 iterações: firmam as articulações (pares de âncoras) e os limites de ângulo, que com uma
///   iteração cedem sob o peso do corpo.
pub fn recommended_sim_config() -> sim_core::SimConfig {
    sim_core::SimConfig {
        substeps: 16,
        iterations: 3,
        adaptive_substeps: false,
        ..sim_core::SimConfig::default()
    }
}
