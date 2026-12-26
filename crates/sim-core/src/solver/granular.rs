//! Granulares (terra, areia, neve): atrito alto vem do material e a coesão entre grãos vem da
//! umidade pela reologia do material (`MaterialParams::rheology_at`): terra molhada gruda,
//! seca escorre, e com água bastante vira lama (escoa como líquido, ver `particle_kind`).

/// Correção de coesão de um par de grãos separados por `dist > r_sum` (dentro do alcance de
/// interação): fração do vão puxada de volta, já ponderada pela massa de `i`.
#[inline]
pub(crate) fn cohesion_pull(dist: f32, r_sum: f32, coh: f32, wi_share: f32) -> f32 {
    (dist - r_sum) * coh * super::params::GRANULAR_COHESION * wi_share
}
