//! `world`: o estado que se salva e se carrega; a simulação só avança esse estado no tempo, e
//! `render` e `audio` apenas leem.
//!
//! - **Cena autoral** ([`scene::Scene`], `*.scene.ron`): texto RON legível e versionável — o que
//!   foi montado no compositor (assets, geradores, SDF, corpos, prefabs, câmeras, fontes de
//!   clima, pinturas de material, marcadores, luzes), com migração por versão e validador com
//!   diagnósticos `arquivo:linha:coluna`.
//! - **Edição** ([`edit`]): operações com inversa ([`edit::SceneOp`], JSON na `api`),
//!   desfazer/refazer, histórico com autor e sinal de "sujo".
//! - **Prefabs** ([`prefab`]): conjuntos parametrizados com entidades condicionais, `${param}`,
//!   herança viva e regras de jogo instanciadas.
//! - **Snapshot** ([`snapshot`], `*.evsnap`), **replay** ([`replay`], `*.evreplay`), **eras**
//!   ([`timeline`]).
//! - **Variáveis** ([`vars::Vars`]), **relógio** ([`clock::WorldClock`]), **clima**
//!   ([`climate::Climate`]).
//! - **Projeto portátil** ([`project`]): manifesto, criação a partir do modelo, abertura com
//!   avisos de versão e migração, caminhos seguros, empacotamento.
//! - **Mundo em execução** ([`World`]) com ganchos de extensão ([`WorldExtension`]) e as
//!   extensões padrão ([`ext`]): materiais e transições, geradores e importadores, corpos
//!   articulados, níveis de detalhe e eras ([`eras`]).
//! - **Sentidos** ([`senses`]): visão por raios, audição pelos eventos, percepção para agentes.
//! - **Valor dinâmico** ([`value::Value`]) para o que outros crates ainda tipam.
//!
//! Contrato: docs/CONTRACTS.md §7.

#![warn(missing_docs)]

mod assento;
pub mod build;
pub mod camera;
pub mod climate;
pub mod clock;
pub mod diag;
pub mod edit;
pub mod entrada;
pub mod eras;
pub mod error;
pub mod exibicao;
pub mod ext;
pub mod format;
pub mod grama;
pub mod perfil;
pub mod prefab;
pub mod prioridade;
pub mod project;
pub mod quadro;
pub mod replay;
pub mod ritmo;
pub mod scene;
pub mod senses;
pub mod snapshot;
pub mod tarefa;
pub mod timeline;
pub mod value;
pub mod vars;
mod world;
pub mod worldgen;

pub use camera::{CameraDef, CameraMode, CameraTransition, OrbitCenter, RailLook};
pub use climate::{Climate, ClimateCell, ClimateConfig, ClimateSample};
pub use clock::{Estacao, WorldClock};
pub use diag::{Diagnostic, Severity};
pub use edit::{
    Author, CameraOp, EdicaoArquivo, History, HistoryEntry, OpOutcome, SceneEditor, SceneOp,
};
pub use eras::{EraOptions, EraReport};
pub use error::{WorldError, WorldResult};
pub use exibicao::RelogioExibicao;
pub use ext::DefaultExtensions;
pub use ext::assets::AssetsExtension;
pub use ext::corpos::{BodiesExtension, BodyControl, BodyInfo, body_info, head_eye_pose};
pub use ext::lod::{Calibration, LodConfig, LodExtension, LodMetrics, LodRegionView};
pub use ext::materiais::MaterialsExtension;
pub use perfil::StepProfile;
pub use prefab::{PrefabDef, PrefabExpansion, PrefabLibrary, ResolvedScene, resolve_scene};
pub use project::{AvisoDeVersao, Project, ProjectManifest, ProjectPaths, pack, unpack};
pub use quadro::{Publicador, QuadroMundo, QuadroPar, RitmoQuadro, Vitrine};
pub use replay::{
    InputEvent, Replay, ReplayPlayer, ReplayRecorder, ReplayReport, outra_fisica, outro_motor,
};
pub use scene::{
    Ambiente, EntityKind, EntityOverride, LightDef, Region, SCENE_FORMAT_VERSION, Scene,
    SceneEntity, SceneGame, SceneReference, SourceDef, TemperatureCurve,
};
pub use senses::{
    HearingConfig, PerceivedSound, Perception, PerceptionConfig, SeenEntity, VisionConfig,
    VisionImage,
};
pub use snapshot::{Captura, RewindBuffer, Snapshot, SnapshotHeader};
pub use tarefa::Tarefa;
pub use timeline::{EraEntry, Timeline};
pub use value::{Value, ValueMap};
pub use vars::Vars;
pub use world::{
    ActionState, CHECKPOINTS_BLOB, CameraState, EventLog, LiveEntity, RestoreRequest, TAG_NO_CHAO,
    World, WorldEvent, WorldExtension, WorldOptions,
};

/// Versão da engine (a do workspace).
pub const ENGINE_VERSION: &str = match option_env!("EVENGIA_VERSAO") {
    // a CI passa a versão da tag (docs/VERSOES.md)
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
