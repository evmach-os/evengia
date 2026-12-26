//! Eventos físicos emitidos a cada passo (consumidos por áudio, jogo e IA).

use crate::constraint::DistanceKind;
use crate::material::MaterialId;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Evento físico. O buffer `Sim::events` é limpo no início de cada `Sim::step`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SimEvent {
    /// Impacto acima do limiar (impulso em N·s).
    Impact {
        /// Ponto.
        pos: Vec3,
        /// Impulso normal, N·s.
        impulse: f32,
        /// Material da partícula.
        material: MaterialId,
        /// Material do outro lado (partícula ou colisor).
        other: MaterialId,
    },
    /// Restrição quebrou (fratura, rasgo).
    Break {
        /// Ponto médio.
        pos: Vec3,
        /// Partícula A.
        a: u32,
        /// Partícula B.
        b: u32,
        /// Papel da restrição.
        kind: DistanceKind,
        /// Material de A.
        material: MaterialId,
    },
    /// Partícula pegou fogo.
    Ignition {
        /// Partícula.
        particle: u32,
        /// Ponto.
        pos: Vec3,
        /// Material.
        material: MaterialId,
    },
    /// Fogo apagou (sem combustível, molhada ou fria).
    Extinguish {
        /// Partícula.
        particle: u32,
        /// Ponto.
        pos: Vec3,
    },
    /// Transição de material/fase (gelo → água, terra → lama, madeira → brasa).
    PhaseChange {
        /// Partícula.
        particle: u32,
        /// Ponto.
        pos: Vec3,
        /// Material anterior.
        from: MaterialId,
        /// Material novo.
        to: MaterialId,
    },
    /// Líquido batendo forte (respingo).
    Splash {
        /// Ponto.
        pos: Vec3,
        /// Velocidade, m/s.
        speed: f32,
        /// Material do líquido.
        material: MaterialId,
    },
}

impl SimEvent {
    /// Posição do evento.
    pub fn pos(&self) -> Vec3 {
        match self {
            SimEvent::Impact { pos, .. }
            | SimEvent::Break { pos, .. }
            | SimEvent::Ignition { pos, .. }
            | SimEvent::Extinguish { pos, .. }
            | SimEvent::PhaseChange { pos, .. }
            | SimEvent::Splash { pos, .. } => *pos,
        }
    }

    /// Nome estável do tipo (ex.: "physics.impact").
    pub fn kind(&self) -> &'static str {
        match self {
            SimEvent::Impact { .. } => "physics.impact",
            SimEvent::Break { .. } => "physics.break",
            SimEvent::Ignition { .. } => "physics.ignition",
            SimEvent::Extinguish { .. } => "physics.extinguish",
            SimEvent::PhaseChange { .. } => "physics.phase_change",
            SimEvent::Splash { .. } => "physics.splash",
        }
    }
}
