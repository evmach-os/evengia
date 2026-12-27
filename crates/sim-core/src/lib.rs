//! `sim-core`: partículas, restrições e o solver XPBD da engine.
//!
//! Tudo no mundo é partícula com um material, ligada a outras por restrições. Este crate não
//! conhece render, editor, jogo nem IA: roda sozinho, headless e determinístico (mesmo seed e
//! mesmas entradas dão o mesmo resultado na mesma máquina).
//!
//! Contrato público (docs/CONTRACTS.md §3): [`Sim`], [`SimConfig`], [`Particles`],
//! [`Constraints`], [`MaterialTable`]/[`MaterialParams`], [`Collider`], [`SimEvent`].
//!
//! - [`solver`]: solver de referência na CPU (Gauss-Seidel por cores + gathers paralelos).
//! - [`edit`]: criação de restrições, impulsos, alvos cinemáticos, remoção e compactação.
//! - [`query`]: vizinhos num raio e lançamento de raios.
//! - [`builders`]: blocos, tecidos, cordas, líquidos e granulares prontos.
//! - [`scenes`]: cenas de referência por fenômeno (exemplos, benchmark, testes da Fase 10).
//! - `gpu` (feature `gpu`): o mesmo algoritmo em compute shaders WGSL via wgpu.

pub mod builders;
pub mod campo;
pub mod collider;
pub mod constraint;
pub mod edit;
pub mod event;
pub mod formato;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod grid;
pub mod hash;
pub mod material;
pub mod math;
pub mod motor;
pub mod particle;
pub mod query;
pub mod rng;
pub(crate) mod salas;
pub mod scenes;
pub mod sim;
pub mod solver;
pub mod sono;

pub use campo::{CampoDistancia, CampoPosto, ErroCampo};
pub use collider::{ColisorMovel, Collider, Heightfield, ImpulsoColisor, StaticCollider};
pub use constraint::{
    AeroFace, AngleConstraint, Constraints, DistanceConstraint, DistanceKind, MuscleConstraint,
    NONE_INDEX, PinConstraint, ShapeMatchGroup, VolumeConstraint,
};
pub use event::SimEvent;
pub use glam::{Mat3, Quat, Vec2, Vec3};
pub use grid::SpatialGrid;
pub use material::{
    FLUIDITY_LIQUID, MaterialId, MaterialParams, MaterialTable, Phase, RHEOLOGY_MAX, Rheology,
    RheologyPoint,
};
pub use math::{Aabb, Transform};
pub use motor::{AvisoMotor, EstadoMotor, MedidaMotor, Motor, OrigemMotor};
pub use particle::{BodyId, ParticleDesc, ParticleFlags, Particles};
pub use query::{Contorno, RayHit, RayTarget};
pub use rng::DetRng;
pub use sim::{ContactOrder, Dim, ForceField, Sim, SimConfig, SimMetrics};
pub use solver::{SolverCache, StepPhase, StepStats};
pub use sono::EstadoSono;

/// Versão do formato binário do estado da simulação (entra no snapshot do `world`).
pub const SIM_FORMAT_VERSION: u32 = 4;

/// Revisão do resultado da simulação. Sobe em toda mudança que faz a mesma cena, com as mesmas entradas,
/// dar outro estado, em qualquer crate: o replay a guarda e avisa quando é tocado em outra.
pub const REVISAO_FISICA: u32 = 10;

/// Temperatura ambiente padrão, em °C.
pub const DEFAULT_AMBIENT_C: f32 = 20.0;
