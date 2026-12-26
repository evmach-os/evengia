//! `import`: importação glTF (Blender/MPFB), `.mhm` (MPFB), `.osim` (OpenSim), voxelização de
//! malhas em partículas, cache binário e observador de arquivos.
//!
//! Ferramentas externas só produzem forma e dados de referência; aqui tudo vira
//! [`generators::ParticleAsset`] com materiais pelos nomes (`mb:` removido).
//!
//! - [`scene`]: glTF/GLB → [`ImportedScene`] (malhas, hierarquia, materiais, marcadores,
//!   skins, animações).
//! - [`voxel`]: [`TriMesh`] e [`voxelize`] (paridade de raios em 3 eixos com votação).
//! - [`modelo`]: GLB, glTF, FBX, OBJ, `.blend` e formas prontas → [`visual::Modelo`], sem perdas.
//! - [`mhm`]: `.mhm` → `BodyParams`.
//! - [`makehuman`]: malha base do MakeHuman (CC0) → `bodies::HumanBase` (`humano_base.evhm`).
//! - [`osim`]: `.osim` → `BodyDef`.
//! - [`database`]: [`AssetDatabase`] (sob demanda + cache `.evpart`) e [`AssetWatcher`].
#![warn(missing_docs)]

pub mod database;
pub mod error;
pub mod makehuman;
pub mod mhm;
pub mod modelo;
pub mod osim;
pub mod scene;
pub mod voxel;

pub use database::{
    AssetChanged, AssetDatabase, AssetWatcher, CACHE_FORMAT_VERSION, CACHE_MAGIC, ChangeKind,
    IMPORTER_VERSION, ImportOptions, LoadOrigin, LoadedAsset, SourceKind, cache_key, decode_asset,
    encode_asset, import_file, source_kind,
};
pub use error::ImportError;
pub use makehuman::{MakeHumanReport, MakeHumanSources, convert_makehuman, engine_bone_for};
pub use mhm::{MhmFile, load_mhm, parse_mhm};
pub use modelo::{BancoModelos, Importado, VisualCarregado};
pub use osim::{
    BodyForward, OsimBody, OsimCoordinate, OsimFunction, OsimJoint, OsimModel, OsimMuscle,
    OsimOptions, OsimPathPoint, load_osim, muscle_path_length, parse_osim,
};
pub use scene::{
    Channel, ImportedAnimation, ImportedMesh, ImportedNode, ImportedScene, ImportedSkin,
    Interpolation, Key, NodeTrack, import_gltf, import_gltf_slice,
};
pub use voxel::{
    MaterialSource, MeshDistance, TriMesh, VoxelOptions, normalize_material_name, voxelize,
};
