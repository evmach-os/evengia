//! Clima (temperatura com gradiente adiabático, umidade) e biomas.

use super::geom::chamfer;
use super::{NONE, WorldGenParams, WorldGrid, mix_seed};
use crate::noise::{Noise, NoiseBasis, Octaves};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Gradiente adiabático, °C por metro.
pub const LAPSE_RATE: f32 = 0.0065;

/// Bioma.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Biome {
    /// Mar.
    Mar,
    /// Lago.
    Lago,
    /// Praia (faixa baixa junto ao mar).
    Praia,
    /// Neve e rocha alpina.
    NeveRocha,
    /// Tundra.
    Tundra,
    /// Taiga (floresta de coníferas).
    Taiga,
    /// Floresta temperada.
    FlorestaTemperada,
    /// Campo.
    #[default]
    Campo,
    /// Deserto.
    Deserto,
    /// Savana.
    Savana,
    /// Floresta tropical.
    FlorestaTropical,
    /// Pântano.
    Pantano,
}

/// Faixas aceitáveis de um bioma (usadas pela validação; a classificação fica dentro delas).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BiomeLimits {
    /// Temperatura mínima, °C.
    pub t_min: f32,
    /// Temperatura máxima, °C.
    pub t_max: f32,
    /// Umidade mínima.
    pub u_min: f32,
    /// Umidade máxima.
    pub u_max: f32,
    /// Altitude máxima acima do mar, m.
    pub alt_max: f32,
}

impl Biome {
    /// Todos os biomas.
    pub const ALL: [Biome; 12] = [
        Biome::Mar,
        Biome::Lago,
        Biome::Praia,
        Biome::NeveRocha,
        Biome::Tundra,
        Biome::Taiga,
        Biome::FlorestaTemperada,
        Biome::Campo,
        Biome::Deserto,
        Biome::Savana,
        Biome::FlorestaTropical,
        Biome::Pantano,
    ];

    /// Nome em `snake_case` (tags da cena).
    pub fn name(self) -> &'static str {
        match self {
            Biome::Mar => "mar",
            Biome::Lago => "lago",
            Biome::Praia => "praia",
            Biome::NeveRocha => "neve_rocha",
            Biome::Tundra => "tundra",
            Biome::Taiga => "taiga",
            Biome::FlorestaTemperada => "floresta_temperada",
            Biome::Campo => "campo",
            Biome::Deserto => "deserto",
            Biome::Savana => "savana",
            Biome::FlorestaTropical => "floresta_tropical",
            Biome::Pantano => "pantano",
        }
    }

    /// Material da superfície do terreno.
    pub fn surface_material(self) -> &'static str {
        match self {
            Biome::Mar | Biome::Lago | Biome::Praia | Biome::Deserto => "areia",
            Biome::NeveRocha => "neve",
            Biome::Campo | Biome::Savana => "grama",
            Biome::Pantano => "lama",
            Biome::Tundra | Biome::Taiga | Biome::FlorestaTemperada | Biome::FlorestaTropical => {
                "terra"
            }
        }
    }

    /// É água.
    pub fn is_water(self) -> bool {
        matches!(self, Biome::Mar | Biome::Lago)
    }

    /// Faixas de temperatura, umidade e altitude em que o bioma é plausível.
    pub fn limits(self) -> BiomeLimits {
        let l = |t_min, t_max, u_min, u_max, alt_max| BiomeLimits {
            t_min,
            t_max,
            u_min,
            u_max,
            alt_max,
        };
        let inf = f32::INFINITY;
        match self {
            Biome::Mar | Biome::Lago => l(-inf, inf, 0.0, 1.0, inf),
            Biome::Praia => l(-inf, inf, 0.0, 1.0, 6.0),
            Biome::NeveRocha => l(-inf, 2.0, 0.0, 1.0, inf),
            Biome::Tundra => l(-inf, 5.0, 0.0, 1.0, inf),
            Biome::Taiga => l(0.5, 12.0, 0.3, 1.0, inf),
            Biome::FlorestaTemperada => l(6.0, 24.0, 0.45, 1.0, inf),
            Biome::Campo => l(3.0, 26.0, 0.15, 0.7, inf),
            Biome::Deserto => l(3.0, inf, 0.0, 0.3, inf),
            Biome::Savana => l(16.0, inf, 0.2, 0.7, inf),
            Biome::FlorestaTropical => l(18.0, inf, 0.55, 1.0, inf),
            Biome::Pantano => l(2.0, inf, 0.6, 1.0, 400.0),
        }
    }

    /// O bioma é compatível com o clima e a altitude do lugar.
    pub fn compatible(
        self,
        temperatura: f32,
        umidade: f32,
        altitude: f32,
        inclinacao: f32,
    ) -> bool {
        let l = self.limits();
        let alpine_slope = self == Biome::NeveRocha && inclinacao > 35.0;
        (alpine_slope || (temperatura >= l.t_min && temperatura < l.t_max))
            && umidade >= l.u_min - 1e-4
            && umidade <= l.u_max + 1e-4
            && altitude <= l.alt_max
    }
}

/// Clima por célula.
pub(crate) struct Climate {
    pub temperatura: Vec<f32>,
    pub umidade: Vec<f32>,
    pub inclinacao: Vec<f32>,
    pub biomas: Vec<Biome>,
    pub dist_mar: Vec<f32>,
    pub dist_doce: Vec<f32>,
}

/// Classificação (fica dentro de [`Biome::limits`]).
#[allow(clippy::too_many_arguments)]
fn classify(t: f32, u: f32, alt: f32, slope: f32, d_mar: f32, d_doce: f32, cell: f32) -> Biome {
    if t < 0.0 || (slope > 38.0 && t < 6.0) {
        return Biome::NeveRocha;
    }
    if d_mar <= 2.5 * cell && alt < 4.0 && slope < 12.0 {
        return Biome::Praia;
    }
    if t < 3.0 {
        return Biome::Tundra;
    }
    if u >= 0.72 && slope < 3.0 && d_doce < 120.0 && alt < 300.0 {
        return Biome::Pantano;
    }
    if t < 9.0 {
        return if u >= 0.4 {
            Biome::Taiga
        } else if u < 0.15 {
            Biome::Deserto
        } else if t >= 4.0 {
            Biome::Campo
        } else {
            Biome::Tundra
        };
    }
    if t < 20.0 {
        return if u < 0.22 {
            Biome::Deserto
        } else if u < 0.52 {
            Biome::Campo
        } else {
            Biome::FlorestaTemperada
        };
    }
    if u < 0.25 {
        Biome::Deserto
    } else if u < 0.6 {
        Biome::Savana
    } else {
        Biome::FlorestaTropical
    }
}

/// Inclinação por diferenças centrais, graus.
pub(crate) fn slopes(g: &WorldGrid, h: &[f32]) -> Vec<f32> {
    let n = g.n;
    (0..n * n)
        .into_par_iter()
        .map(|k| {
            let (i, j) = g.ij(k);
            let at = |a: usize, b: usize| h[g.idx(a, b)];
            let (il, ir) = (i.saturating_sub(1), (i + 1).min(n - 1));
            let (jd, ju) = (j.saturating_sub(1), (j + 1).min(n - 1));
            let dx = (at(ir, j) - at(il, j)) / ((ir - il).max(1) as f32 * g.celula);
            let dz = (at(i, ju) - at(i, jd)) / ((ju - jd).max(1) as f32 * g.celula);
            (dx * dx + dz * dz).sqrt().atan().to_degrees()
        })
        .collect()
}

/// Temperatura, umidade, inclinação e biomas.
pub(crate) fn climate(
    p: &WorldGenParams,
    g: &WorldGrid,
    h: &[f32],
    mar: &[bool],
    rio_em: &[u32],
    lago_em: &[u32],
) -> Climate {
    let dist_mar = chamfer(g, |k| mar[k]);
    let dist_doce = chamfer(g, |k| rio_em[k] != NONE || lago_em[k] != NONE);
    let inclinacao = slopes(g, h);
    let nt = Noise::new(mix_seed(p.seed, 51));
    let nu = Noise::new(mix_seed(p.seed, 53));
    let o = Octaves {
        octaves: 3,
        lacunarity: 2.0,
        gain: 0.5,
    };
    let sea = p.nivel_do_mar;
    let t0 = p.clima.temperatura_media;
    let u0 = p.clima.umidade;
    let n = g.len();
    let cell = g.celula;
    let cols: Vec<(f32, f32, Biome)> = (0..n)
        .into_par_iter()
        .map(|k| {
            let pos = g.pos_k(k) / 1000.0;
            let alt = (h[k] - sea).max(0.0);
            let t = t0 - LAPSE_RATE * alt + 1.0 * nt.fbm2(NoiseBasis::Perlin, pos * 0.7, &o);
            let dw = dist_mar[k].min(dist_doce[k]);
            let u = (u0
                + 0.15 * (-dw / 300.0).exp()
                + 0.10 * nu.fbm2(NoiseBasis::Perlin, pos * 0.9, &o)
                + 0.04 * (alt / 500.0).min(2.0))
            .clamp(0.0, 1.0);
            let b = if mar[k] {
                Biome::Mar
            } else if lago_em[k] != NONE {
                Biome::Lago
            } else {
                classify(t, u, alt, inclinacao[k], dist_mar[k], dist_doce[k], cell)
            };
            (t, u, b)
        })
        .collect();
    Climate {
        temperatura: cols.iter().map(|c| c.0).collect(),
        umidade: cols.iter().map(|c| c.1).collect(),
        biomas: cols.iter().map(|c| c.2).collect(),
        inclinacao,
        dist_mar,
        dist_doce,
    }
}
