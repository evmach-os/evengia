//! Níveis de detalhe e a política que decide o nível de cada região pela distância aos focos
//! (câmeras ativas, jogador), com histerese para não ficar trocando na borda.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Nível de detalhe de uma região.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum LodLevel {
    /// Partículas completas no `Sim` principal.
    Ativo,
    /// Partículas maiores (fundidas) num `Sim` próprio da região, com passo maior.
    Reduzido,
    /// Só números por região ([`crate::RegionSummary`]), evoluindo por regras estatísticas.
    #[default]
    Agregado,
}

impl LodLevel {
    /// Detalhe numérico (2 = ativo, 1 = reduzido, 0 = agregado).
    pub fn detail(self) -> u8 {
        match self {
            LodLevel::Ativo => 2,
            LodLevel::Reduzido => 1,
            LodLevel::Agregado => 0,
        }
    }

    /// Nome em português.
    pub fn label(self) -> &'static str {
        match self {
            LodLevel::Ativo => "ativo",
            LodLevel::Reduzido => "reduzido",
            LodLevel::Agregado => "agregado",
        }
    }
}

impl fmt::Display for LodLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Distâncias por nível, histerese, passo do reduzido e streaming.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LodPolicy {
    /// Regiões a menos disso de um foco ficam ativas, m.
    pub active_radius: f32,
    /// Regiões a menos disso (e fora do ativo) ficam reduzidas, m.
    pub reduced_radius: f32,
    /// Margem para baixar o detalhe (sai do ativo só além de `active_radius + hysteresis`), m.
    pub hysteresis: f32,
    /// O `Sim` reduzido avança uma vez a cada `reduced_every` passos do mundo (com `dt × k`).
    pub reduced_every: u32,
    /// Fator de raio das partículas reduzidas (2 → cada partícula reduzida junta até 8 em 3D).
    pub merge_factor: f32,
    /// Regiões agregadas além disso são salvas em disco e saem da memória, m.
    pub unload_radius: f32,
    /// Regiões salvas voltam à memória a menos disso, m (menor que `unload_radius`).
    pub load_radius: f32,
    /// A cada quantos passos procurar partículas soltas que entraram em regiões não ativas.
    pub stray_check_every: u32,
    /// O mundo agregado avança em blocos deste tempo de jogo, s (0 = todo passo).
    pub aggregate_interval_s: f32,
}

impl Default for LodPolicy {
    fn default() -> Self {
        Self {
            active_radius: 30.0,
            reduced_radius: 90.0,
            hysteresis: 8.0,
            reduced_every: 4,
            merge_factor: 2.0,
            unload_radius: 400.0,
            load_radius: 300.0,
            stray_check_every: 10,
            aggregate_interval_s: 1.0,
        }
    }
}

impl LodPolicy {
    /// Nível desejado para uma região a `distance` do foco mais próximo, partindo de `current`.
    /// Subir o detalhe acontece ao cruzar o raio; baixar só depois do raio + histerese.
    pub fn desired(&self, distance: f32, current: LodLevel) -> LodLevel {
        let h = self.hysteresis.max(0.0);
        let want_active = match current {
            LodLevel::Ativo => distance <= self.active_radius + h,
            _ => distance <= self.active_radius,
        };
        if want_active {
            return LodLevel::Ativo;
        }
        let want_reduced = match current {
            LodLevel::Ativo | LodLevel::Reduzido => distance <= self.reduced_radius + h,
            LodLevel::Agregado => distance <= self.reduced_radius,
        };
        if want_reduced {
            LodLevel::Reduzido
        } else {
            LodLevel::Agregado
        }
    }

    /// Fica em disco (streaming) a esta distância, partindo de "está na memória" (`loaded`).
    pub fn wants_loaded(&self, distance: f32, loaded: bool) -> bool {
        if loaded {
            distance <= self.unload_radius
        } else {
            distance <= self.load_radius.min(self.unload_radius)
        }
    }
}
