//! `generators`: SDF, terreno, árvores, rochas e o asset de partículas.
//!
//! Contrato público (docs/CONTRACTS.md §6): [`asset::ParticleAsset`], o formato comum em que
//! geradores e importadores entregam forma + materiais para virar partículas, e
//! [`ParticleAsset::spawn`] para colocá-lo num `Sim`.
//!
//! - [`noise`]: ruído determinístico (Perlin, simplex, fBm, cristas, distorção de domínio).
//! - [`sdf`]: formas por campo de distância ([`SdfNode`] em RON) e [`sdf_to_asset`].
//! - [`fill`]: camadas por profundidade ([`DepthLayers`]), ligações ([`BondOptions`]) e a
//!   retícula ([`LatticeBuilder`]) usada por todos os preenchimentos de volume.
//! - [`terrain`]: mapa de alturas + camadas de solo ([`Terrain`]).
//! - [`tree`]: árvores por espécie e idade ([`generate_tree`]).
//! - [`mata`]: onde fica cada árvore de uma mata, por área e semente ([`mata::plantar`]).
//! - [`rock`]: rochas fraturáveis ([`generate_rock`]).
//! - [`construcao`]: construções de peças reais (tijolos em fiadas, blocos de pedra, tábuas,
//!   vigas, caibros, ripas, telhas) ligadas por ligantes (argamassa, cola, prego...):
//!   [`ConstrucaoSpec`] e as montagens (parede, piso, telhado, ponte, casa...).
//! - [`spec`]: [`GeneratorSpec`] (RON com versão) com `build()` para o `world`.
//! - [`worldgen`]: mundo em escala (relevo, rios, lagos, biomas, estradas, vilas) por seed.
//!
//! O gerador de corpos fica no crate `bodies`.
#![warn(missing_docs)]

pub mod agua_cenario;
mod arbusto;
pub mod asset;
pub mod construcao;
pub mod error;
pub mod fill;
pub mod mata;
pub mod noise;
pub mod rock;
pub mod sdf;
pub mod spec;
pub mod terrain;
pub mod tree;
pub mod worldgen;

pub use agua_cenario::AguaCenario;
pub use asset::{
    AssetLink, AssetParticle, AssetShapeGroup, Marker, ParticleAsset, SpawnOptions, SpawnedAsset,
    stiffness_to_compliance, transform_body_def,
};
pub use construcao::{ConstrucaoSpec, FormaPeca, Montagem, TipoPeca, VisualPeca};
pub use error::GenError;
pub use fill::{
    BondKind, BondOptions, DepthLayers, LatticeBuilder, LatticeCell, LinkSpec, MaterialFill,
    Neighborhood, ShapeGroupOptions,
};
pub use noise::{FractalKind, Noise, NoiseBasis, NoiseField, NoiseParams, Octaves};
pub use rock::{RockParams, generate_rock, rock_sdf};
pub use sdf::{Sdf, SdfFillOptions, SdfNode, SdfSpec, sdf_to_asset};
pub use spec::{GeneratorSpec, TerrainSpec};
pub use terrain::{LeitoSpec, SoilLayer, SoilLayerSpec, Terrain, TerrainParams, TerrainStats};
pub use tree::{
    GeneratedTree, TreeGrouping, TreeParams, TreeSegment, TreeSkeleton, TreeSpecies, generate_tree,
    grow_tree,
};

/// Versão do formato do asset de partículas (cache binário). v2: peças de construção
/// (`ParticleAsset::pecas`) e ligações de ligante.
pub const ASSET_FORMAT_VERSION: u32 = 2;

/// Versão do formato dos parâmetros de gerador em RON.
pub const GENERATOR_FORMAT_VERSION: u32 = 1;
