//! Render wgpu: partículas, superfícies, câmeras, visualizações de depuração, céu, sombras e
//! pós-processamento.
//!
//! O `render` só lê estado: quem monta o quadro preenche uma [`RenderScene`] (partículas,
//! malhas de superfície, terreno, sobreposições de depuração, ambiente) e uma [`CameraPose`], e
//! o [`Renderer`] desenha num alvo wgpu (janela do editor) ou fora da tela
//! ([`Renderer::render_to_rgba`], [`Renderer::render_to_png`] para prints).
//!
//! Peças principais:
//! - [`Renderer`]: descarte por visão e distância, malhas por revisão com poses na GPU
//!   ([`VisualMesh`], [`Pose`]), modelos PBR com pele e níveis de detalhe ([`hibridos`]), impostores
//!   de partículas, água e lama por blocos, sprites, emissores, sol em cascatas e luzes por
//!   agrupamento, transparentes numa ordem só, contorno de seleção, bloom e ACES. Níveis de
//!   qualidade trocáveis em tempo de execução, com escala de resolução automática
//!   ([`QualityPreset`]).
//! - [`placa`]: escolha da placa por nome e dispositivo dividido com o solver ([`Contexto`]).
//! - [`extract`]: do par de quadros publicado para a [`RenderScene`] ([`extract_quadro`]) e o
//!   atalho a partir do `World` ([`extract_scene`]).
//! - [`camera`]: avaliação dos modos de câmera de `world::camera` em poses por quadro
//!   ([`CameraRig`]) e troca entre câmeras com corte ou transição suave ([`CameraSwitcher`]).
//! - [`debug`]: mapas de calor por partícula, vetores de vento, caixas de nível de detalhe e
//!   linhas de restrição coloridas pela tensão ([`DebugView`]).
//! - [`ritmo`]: fps e percentis; [`captura`]: cópia do quadro final.

#![warn(missing_docs)]

mod agua;
pub mod camera;
mod campo;
pub mod captura;
pub mod cintilacao;
pub mod combate;
pub mod debug;
pub mod error;
pub mod extract;
mod gpu;
pub mod hibridos;
pub mod marcas;
pub mod pendencias;
pub mod placa;
pub mod pose;
pub mod quality;
pub mod ritmo;
pub mod scene;
pub mod sky;
pub mod surface;
mod tarefas;
pub mod terrain;

pub use camera::{
    CameraReturn, CameraRig, CameraSwitcher, CameraTarget, CameraTurn, CameraWorld, EmptyWorld,
    FlyInput, ease_in_out, lerp_pose,
};
pub use captura::CapturaQuadro;
pub use debug::{
    ColorMap, ConstraintLine, DebugOverlays, DebugView, LineSegment, LodRegion, ScalarOverlay,
    WindVector,
};
pub use error::RenderError;
pub use extract::ar_do_fogo::ArCena;
pub use extract::chamas::{ChamaCena, PerfilChama};
pub use extract::malhas::MeshStats;
pub use extract::{
    ClimateSampling, ClipeNaMao, ExtractCache, ExtractOptions, ExtractStats, HeadPoseSource,
    LodRegionsSource, ModoChamas, NaMao, QuadroCameraView, Sangue, WindGrid, WorldCameraView,
    active_camera_pose, active_camera_pose_quadro, active_camera_pose_with,
    camera_em_terceira_pessoa, depuracao_para, entidade_em_primeira_pessoa, extract_into,
    extract_quadro, extract_quadro_into, extract_scene,
    gramado::{GramadoCena, Vegetacao},
    overview_pose, overview_pose_quadro,
};
pub use gpu::arvores::{especies_citadas, preparar_especies as preparar_arvores};
pub use gpu::{FrameStats, Renderer, RgbaImage, TempoEtapas, encode_png, scene_bounds};
pub use hibridos::{
    EmissorCena, EstiloGota, FormaGota, FormaIcone, FormaLuz, IconeCena, LuzCena, MaterialTrocado,
    ModeloCena, Seguidas, SolCena, SpriteCena, Superficie, globais_dos_nos,
};
pub use marcas::{Marca, MarcaCena, Marcas, TipoMarca};
pub use pendencias::{OQueFalta, Pendencias};
pub use placa::{Placa, contexto_da_janela, criar_contexto, entregar, escolher_adaptador};
pub use pose::{CameraPose, Projection, look_rotation};
pub use quality::{ControleAuto, QualityPreset, QualitySettings};
pub use ritmo::{ContadorQuadros, ResumoRitmo};
pub use scene::{
    Deriva, Dim, Environment, Finish, Highlight, Juntas, MaterialState, Molhado, ObjetoCena,
    ParticleKind, Pose, PosicoesCena, PostSettings, RenderParticle, RenderScene, SEM_INTERPOLAR,
    SurfaceMesh, SurfaceStyle, SurfaceVertex, VisualMaterial, VisualMesh, VisualMeshKind,
    VisualMode, VisualVertex,
};
pub use sim_core::gpu::Contexto;
pub use sky::SkyState;
pub use surface::{SurfaceParams, SurfaceStats, reconstruct_surface};
pub use terrain::{AutoTerrain, TerrainColoring, TerrainLayer, TerrainMesh, TerrainVertex};
