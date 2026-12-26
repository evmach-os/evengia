//! `sim-lod`: níveis de detalhe da simulação, regiões, agregação e desagregação, evolução
//! agregada (eras) e streaming de regiões em disco.
//!
//! Três níveis por região ([`LodLevel`]):
//!
//! - **Ativo**: partículas completas no `Sim` principal, perto do jogador e das câmeras.
//! - **Reduzido**: vizinhas do mesmo material fundidas em partículas maiores
//!   ([`ReducedRegion`]), num `Sim` próprio que avança a cada `k` passos com `dt × k`.
//! - **Agregado**: só números por região ([`RegionSummary`]: massa por material, energia,
//!   água, biomassa, temperatura, população, elevação, fogo), evoluindo por regras
//!   estatísticas ([`AggregateWorld::advance`]) com passo de dias a anos.
//!
//! As trocas preservam massa por material, energia (térmica + cinética) e a identidade dos
//! corpos importantes (`ParticleFlags::IMPORTANT` ou `BodyId` listado), conferidas por
//! [`Ledger`]. [`LodManager`] decide os níveis pela distância aos focos com histerese e faz o
//! streaming (`region_<x>_<y>_<z>.evreg`: `EVRG` + versão + postcard + zstd).

pub mod aggregate;
pub mod classes;
pub mod error;
pub mod level;
pub mod manager;
pub mod reduced;
pub mod region;
pub mod separar;
pub mod store;
pub mod summary;
pub mod terrain;
pub mod volta;
pub mod world;

pub use aggregate::{
    AggregateOptions, DisaggregateOptions, DisaggregateReport, PopulationHooks, aggregate,
    aggregate_loose, disaggregate, particles_of_region,
};
pub use classes::MaterialClasses;
pub use error::LodError;
pub use level::{LodLevel, LodPolicy};
pub use manager::{LodContext, LodManager, LodReport, TransitionRecord};
pub use reduced::{MergeInfo, Originais, Original, ReducedRegion};
pub use region::{Region, RegionCoord, RegionGrid, RegionLayout};
pub use separar::{encaixar_soltas, separar_soltas};
pub use store::{RegionStore, decode_region, encode_region};
pub use summary::{
    Ledger, LedgerDiff, MaterialAggregate, PopulationGroup, PreservedSet, REGION_FORMAT_VERSION,
    RegionSummary, WATER_MASS_FRACTION, moisture_index, water_of,
};
pub use terrain::{FlatTerrain, TerrainFn, TerrainHeight};
pub use volta::Volta;
pub use world::{
    AggregateParams, AggregateWorld, ClimateFn, ClimateSource, ConstantClimate, DAY_S, Fluxes,
    RegionClimate, SpeciesParams, YEAR_S,
};
