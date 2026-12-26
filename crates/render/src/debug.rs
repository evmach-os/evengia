//! Visualizações de depuração: mapas de calor por partícula, vetores de vento, caixas de
//! região por nível de detalhe e linhas de restrição coloridas pela tensão.

use glam::Vec3;
use sim_core::Aabb;

/// Visualização de depuração ativa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DebugView {
    /// Cena normal.
    #[default]
    Nenhuma,
    /// Partículas coloridas pela temperatura ([`DebugOverlays::temperature`]).
    Temperatura,
    /// Partículas coloridas pela umidade ([`DebugOverlays::moisture`]).
    Umidade,
    /// Partículas coloridas pela tensão ([`DebugOverlays::stress`]) e linhas das restrições
    /// coloridas pela tensão de cada uma ([`DebugOverlays::constraints`]).
    Tensao,
    /// Vetores de vento ([`DebugOverlays::wind`]).
    Vento,
    /// Caixas das regiões coloridas pelo nível de detalhe ([`DebugOverlays::lod_regions`]).
    Lod,
}

impl DebugView {
    /// Todas as visualizações.
    pub const ALL: [DebugView; 6] = [
        Self::Nenhuma,
        Self::Temperatura,
        Self::Umidade,
        Self::Tensao,
        Self::Vento,
        Self::Lod,
    ];

    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            Self::Nenhuma => "nenhuma",
            Self::Temperatura => "temperatura",
            Self::Umidade => "umidade",
            Self::Tensao => "tensao",
            Self::Vento => "vento",
            Self::Lod => "lod",
        }
    }

    /// A visualização pinta as partículas com um mapa de cores (sem iluminação realista).
    pub fn is_heatmap(self) -> bool {
        matches!(self, Self::Temperatura | Self::Umidade | Self::Tensao)
    }
}

/// Mapa de cores (escala perceptual) para valores escalares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorMap {
    /// Arco-íris perceptual (Turbo): azul → verde → amarelo → vermelho.
    #[default]
    Turbo,
    /// Preto → roxo → laranja → amarelo (bom para temperatura).
    Inferno,
    /// Roxo → verde → amarelo.
    Viridis,
    /// Areia seca → azul profundo (bom para umidade).
    Azul,
    /// Divergente azul → branco → vermelho (valores com sinal).
    Divergente,
    /// Tons de cinza.
    Cinza,
}

impl ColorMap {
    /// Cor sRGB (0..1) do valor normalizado `t` (preso em 0..1).
    pub fn sample_srgb(self, t: f32) -> [f32; 3] {
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let c = match self {
            Self::Turbo => {
                let r = 0.135_721_38
                    + t * (4.615_392_6
                        + t * (-42.660_323 + t * (132.131_08 + t * (-152.942_4 + t * 59.286_38))));
                let g = 0.091_402_61
                    + t * (2.194_188_4
                        + t * (4.842_966_6
                            + t * (-14.185_033 + t * (4.277_298_5 + t * 2.829_566))));
                let b = 0.106_673_3
                    + t * (12.641_946
                        + t * (-60.582_05 + t * (110.362_77 + t * (-89.903_11 + t * 27.348_25))));
                [r, g, b]
            }
            Self::Viridis => poly6(
                t,
                [
                    [0.277_727_3, 0.005_407_344_5, 0.334_099_8],
                    [0.105_093_04, 1.404_613_5, 1.384_590_2],
                    [-0.330_861_83, 0.214_847_56, 0.095_095_16],
                    [-4.634_230_6, -5.799_101, -19.332_441],
                    [6.228_27, 14.179_933, 56.690_55],
                    [4.776_385, -13.745_145, -65.353_03],
                    [-5.435_456, 4.645_852_6, 26.312_435],
                ],
            ),
            Self::Inferno => poly6(
                t,
                [
                    [0.000_218_940_37, 0.001_651_004_6, -0.019_480_899],
                    [0.106_513_42, 0.563_956_4, 3.932_712_3],
                    [11.602_493, -3.972_854, -15.942_394],
                    [-41.703_995, 17.436_4, 44.354_145],
                    [77.162_94, -33.402_36, -81.807_31],
                    [-71.319_43, 32.626_064, 73.209_52],
                    [25.131_126, -12.242_669, -23.070_326],
                ],
            ),
            Self::Azul => lerp_stops(
                t,
                &[
                    [0.93, 0.86, 0.66],
                    [0.55, 0.80, 0.85],
                    [0.18, 0.50, 0.80],
                    [0.03, 0.15, 0.50],
                ],
            ),
            Self::Divergente => lerp_stops(
                t,
                &[[0.23, 0.30, 0.75], [0.87, 0.87, 0.87], [0.71, 0.016, 0.15]],
            ),
            Self::Cinza => [t, t, t],
        };
        [
            c[0].clamp(0.0, 1.0),
            c[1].clamp(0.0, 1.0),
            c[2].clamp(0.0, 1.0),
        ]
    }

    /// Cor linear (0..1) do valor normalizado `t`.
    pub fn sample_linear(self, t: f32) -> [f32; 3] {
        let c = self.sample_srgb(t);
        [
            srgb_to_linear(c[0]),
            srgb_to_linear(c[1]),
            srgb_to_linear(c[2]),
        ]
    }

    /// Cor linear do valor `v` dentro da faixa `(min, max)`.
    pub fn map(self, v: f32, range: (f32, f32)) -> [f32; 3] {
        let span = range.1 - range.0;
        let t = if span.abs() > 1e-12 {
            (v - range.0) / span
        } else {
            0.5
        };
        self.sample_linear(t)
    }
}

fn poly6(t: f32, c: [[f32; 3]; 7]) -> [f32; 3] {
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let mut acc = c[6][k];
        for i in (0..6).rev() {
            acc = c[i][k] + t * acc;
        }
        *o = acc;
    }
    out
}

fn lerp_stops(t: f32, stops: &[[f32; 3]]) -> [f32; 3] {
    let n = stops.len() - 1;
    let x = t * n as f32;
    let i = (x.floor() as usize).min(n - 1);
    let f = x - i as f32;
    let a = stops[i];
    let b = stops[i + 1];
    [
        a[0] + (b[0] - a[0]) * f,
        a[1] + (b[1] - a[1]) * f,
        a[2] + (b[2] - a[2]) * f,
    ]
}

/// Converte um componente sRGB (0..1) em linear.
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converte um componente linear (0..1) em sRGB.
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Valor escalar por partícula, desenhado com um mapa de cores.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScalarOverlay {
    /// Um valor por partícula, na mesma ordem de [`crate::RenderScene::particles`]. Partículas
    /// sem valor (vetor mais curto) ficam cinza.
    pub values: Vec<f32>,
    /// Faixa (mínimo, máximo) mapeada de 0 a 1 no mapa de cores.
    pub range: (f32, f32),
    /// Mapa de cores.
    pub colormap: ColorMap,
}

impl ScalarOverlay {
    /// Novo escalar com faixa e mapa de cores.
    pub fn new(values: Vec<f32>, range: (f32, f32), colormap: ColorMap) -> Self {
        Self {
            values,
            range,
            colormap,
        }
    }
}

/// Vetor de vento amostrado num ponto.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindVector {
    /// Ponto de amostragem, m.
    pub origin: Vec3,
    /// Velocidade do vento, m/s.
    pub velocity: Vec3,
}

/// Região de simulação com seu nível de detalhe (0 = detalhe máximo).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodRegion {
    /// Caixa da região.
    pub bounds: Aabb,
    /// Nível de detalhe (0 = máximo).
    pub level: u8,
}

/// Restrição desenhada como linha, colorida pela tensão.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstraintLine {
    /// Ponta A, m.
    pub a: Vec3,
    /// Ponta B, m.
    pub b: Vec3,
    /// Tensão (ex.: deformação relativa ou força normalizada), mapeada por
    /// [`DebugOverlays::tension_range`].
    pub tension: f32,
}

/// Segmento de linha colorido, desenhado sempre (guias, limites, gizmos do editor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineSegment {
    /// Ponta A, m.
    pub a: Vec3,
    /// Ponta B, m.
    pub b: Vec3,
    /// Cor linear RGBA.
    pub color: [f32; 4],
    /// Espessura na tela, px.
    pub width_px: f32,
}

impl LineSegment {
    /// Novo segmento com espessura de 1,5 px.
    pub fn new(a: Vec3, b: Vec3, color: [f32; 4]) -> Self {
        Self {
            a,
            b,
            color,
            width_px: 1.5,
        }
    }
}

/// Dados das visualizações de depuração de uma cena.
#[derive(Clone, Debug, PartialEq)]
pub struct DebugOverlays {
    /// Temperatura por partícula, °C.
    pub temperature: Option<ScalarOverlay>,
    /// Umidade por partícula, 0..1.
    pub moisture: Option<ScalarOverlay>,
    /// Tensão por partícula (deformação, dano ou pressão normalizados).
    pub stress: Option<ScalarOverlay>,
    /// Vetores de vento.
    pub wind: Vec<WindVector>,
    /// Comprimento desenhado por m/s de vento, m.
    pub wind_scale: f32,
    /// Faixa de velocidade (m/s) mapeada nas cores dos vetores.
    pub wind_range: (f32, f32),
    /// Mapa de cores dos vetores de vento.
    pub wind_colormap: ColorMap,
    /// Regiões com nível de detalhe.
    pub lod_regions: Vec<LodRegion>,
    /// Nível de detalhe mais grosso esperado (para a escala de cores das caixas).
    pub lod_max_level: u8,
    /// Restrições a desenhar.
    pub constraints: Vec<ConstraintLine>,
    /// Faixa de tensão mapeada nas cores das restrições.
    pub tension_range: (f32, f32),
    /// Mapa de cores das restrições.
    pub tension_colormap: ColorMap,
    /// Linhas desenhadas em qualquer visualização.
    pub lines: Vec<LineSegment>,
}

impl Default for DebugOverlays {
    fn default() -> Self {
        Self {
            temperature: None,
            moisture: None,
            stress: None,
            wind: Vec::new(),
            wind_scale: 0.25,
            wind_range: (0.0, 15.0),
            wind_colormap: ColorMap::Turbo,
            lod_regions: Vec::new(),
            lod_max_level: 3,
            constraints: Vec::new(),
            tension_range: (0.0, 0.1),
            tension_colormap: ColorMap::Turbo,
            lines: Vec::new(),
        }
    }
}
