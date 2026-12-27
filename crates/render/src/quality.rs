//! Níveis de qualidade visual, trocáveis em tempo de execução, e o controle automático da escala
//! de resolução.

/// Nível de qualidade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum QualityPreset {
    /// Máquinas modestas: uma cascata de sombra, sem MSAA, bloom curto, água grossa.
    Baixa,
    /// Equilíbrio: três cascatas com PCF 3×3, MSAA 4×.
    #[default]
    Media,
    /// Quatro cascatas com PCF 5×5, água fina, filtro anisotrópico 8×.
    Alta,
    /// Máxima: sombras e alcances maiores, filtro anisotrópico 16×.
    Ultra,
    /// Começa em [`Self::Alta`] e ajusta a escala de resolução (e, no limite, o nível) para
    /// manter o alvo de tempo por quadro ([`crate::Renderer::set_target_ms`]).
    Auto,
}

#[allow(non_upper_case_globals)]
impl QualityPreset {
    /// Nome antigo de [`Self::Baixa`].
    pub const Baixo: Self = Self::Baixa;
    /// Nome antigo de [`Self::Media`].
    pub const Medio: Self = Self::Media;
    /// Nome antigo de [`Self::Alta`].
    pub const Alto: Self = Self::Alta;
}

impl QualityPreset {
    /// Todos os níveis, do mais barato ao mais caro, e o automático.
    pub const ALL: [QualityPreset; 5] = [
        Self::Baixa,
        Self::Media,
        Self::Alta,
        Self::Ultra,
        Self::Auto,
    ];

    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            Self::Baixa => "baixa",
            Self::Media => "media",
            Self::Alta => "alta",
            Self::Ultra => "ultra",
            Self::Auto => "auto",
        }
    }

    /// Nível pelo nome (aceita os nomes antigos e acentos).
    pub fn por_nome(nome: &str) -> Option<Self> {
        Some(match nome.trim().to_lowercase().as_str() {
            "baixa" | "baixo" | "low" => Self::Baixa,
            "media" | "média" | "medio" | "médio" | "medium" | "normal" => Self::Media,
            "alta" | "alto" | "high" => Self::Alta,
            "ultra" | "maxima" | "máxima" | "maximo" | "máximo" => Self::Ultra,
            "auto" | "automatica" | "automática" | "automatico" | "automático" => Self::Auto,
            _ => return None,
        })
    }

    /// Parâmetros concretos ([`Self::Auto`] devolve os de [`Self::Alta`]).
    pub fn settings(self) -> QualitySettings {
        match self {
            Self::Baixa => QualitySettings {
                shadow_map_size: 1024,
                shadow_cascades: 1,
                shadow_pcf_radius: 0,
                shadow_distance: 35.0,
                local_shadow_size: 256,
                local_shadows: 1,
                msaa_samples: 1,
                anisotropy: 1,
                lod_bias: 0.5,
                draw_distance: 1200.0,
                particle_distance: 80.0,
                bloom_mips: 3,
                bloom_hq: false,
                surface_cell_factor: 1.3,
                surface_kernel_factor: 3.0,
                gas_noise_octaves: 1,
                flame_steps: 10,
                flame_air: 0,
                flame_pressure: 0,
                gas_soft: false,
                cloud_octaves: 3,
                rain_streaks: 3000,
            },
            Self::Media => QualitySettings {
                shadow_map_size: 1536,
                shadow_cascades: 3,
                shadow_pcf_radius: 1,
                shadow_distance: 70.0,
                local_shadow_size: 512,
                local_shadows: 2,
                msaa_samples: 4,
                anisotropy: 4,
                lod_bias: 0.8,
                draw_distance: 2000.0,
                particle_distance: 150.0,
                bloom_mips: 5,
                bloom_hq: true,
                surface_cell_factor: 0.9,
                surface_kernel_factor: 3.6,
                gas_noise_octaves: 2,
                flame_steps: 14,
                flame_air: 1,
                flame_pressure: 12,
                gas_soft: true,
                cloud_octaves: 4,
                rain_streaks: 8000,
            },
            Self::Alta | Self::Auto => QualitySettings {
                shadow_map_size: 2048,
                shadow_cascades: 4,
                shadow_pcf_radius: 1,
                shadow_distance: 120.0,
                local_shadow_size: 512,
                local_shadows: 4,
                msaa_samples: 4,
                anisotropy: 8,
                lod_bias: 1.0,
                draw_distance: 3000.0,
                particle_distance: 300.0,
                bloom_mips: 6,
                bloom_hq: true,
                surface_cell_factor: 0.75,
                surface_kernel_factor: 3.8,
                gas_noise_octaves: 3,
                flame_steps: 18,
                flame_air: 3,
                flame_pressure: 16,
                gas_soft: true,
                cloud_octaves: 5,
                rain_streaks: 12000,
            },
            Self::Ultra => QualitySettings {
                shadow_map_size: 3072,
                shadow_cascades: 4,
                shadow_pcf_radius: 2,
                shadow_distance: 180.0,
                local_shadow_size: 1024,
                local_shadows: 4,
                msaa_samples: 4,
                anisotropy: 16,
                lod_bias: 1.6,
                draw_distance: 5000.0,
                particle_distance: 600.0,
                bloom_mips: 7,
                bloom_hq: true,
                surface_cell_factor: 0.6,
                surface_kernel_factor: 4.0,
                gas_noise_octaves: 4,
                flame_steps: 30,
                flame_air: 4,
                flame_pressure: 24,
                gas_soft: true,
                cloud_octaves: 6,
                rain_streaks: 16000,
            },
        }
    }
}

/// Parâmetros concretos de um nível de qualidade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualitySettings {
    /// Lado de cada cascata do mapa de sombras do sol, px.
    pub shadow_map_size: u32,
    /// Cascatas da sombra do sol, 1 a 4.
    pub shadow_cascades: u32,
    /// Raio do filtro PCF (0 = 1 amostra comparada, 1 = 3×3, 2 = 5×5).
    pub shadow_pcf_radius: u32,
    /// Distância máxima, a partir da câmera, coberta pelo mapa de sombras, m.
    pub shadow_distance: f32,
    /// Lado do mapa de sombras de cada luz de cena (por face, nas de ponto), px.
    pub local_shadow_size: u32,
    /// Máximo de luzes de cena com sombra, até 4.
    pub local_shadows: u32,
    /// Amostras de MSAA (1 ou 4).
    pub msaa_samples: u32,
    /// Filtro anisotrópico das texturas (1 = desligado).
    pub anisotropy: u16,
    /// Multiplica o tamanho na tela usado para escolher o nível de detalhe (maior = mais fino).
    pub lod_bias: f32,
    /// Objetos além desta distância, m, não são desenhados.
    pub draw_distance: f32,
    /// Partículas soltas além desta distância, m, não são desenhadas.
    pub particle_distance: f32,
    /// Níveis da cadeia de bloom.
    pub bloom_mips: u32,
    /// Filtro de bloom de 13 amostras (senão 4 amostras).
    pub bloom_hq: bool,
    /// Lado da célula da grade de reconstrução de superfície, em raios de partícula.
    pub surface_cell_factor: f32,
    /// Raio do núcleo de suavização da densidade, em raios de partícula.
    pub surface_kernel_factor: f32,
    /// Oitavas de ruído nos sprites de gás.
    pub gas_noise_octaves: u32,
    /// Passos por dentro de cada volume de chama, no máximo.
    pub flame_steps: u32,
    /// Fogos próximos com o ar em volta resolvido, no máximo.
    pub flame_air: u32,
    /// Iterações da pressão desse ar.
    pub flame_pressure: u32,
    /// Sprites de gás suaves contra a geometria (lê a profundidade da cena).
    pub gas_soft: bool,
    /// Oitavas de ruído das nuvens.
    pub cloud_octaves: u32,
    /// Quantidade máxima de riscos de chuva desenhados (chuva = 1).
    pub rain_streaks: u32,
}

/// Menor escala de resolução do modo automático.
pub const ESCALA_MIN: f32 = 0.5;

/// Passo da escala: poucas resoluções diferentes, para os alvos serem reaproveitados.
const ESCALA_PASSO: f32 = 0.125;

/// Quadros de espera entre dois ajustes (a medida da GPU chega com atraso).
const ESPERA: u32 = 20;

/// Controle automático: mantém o tempo do quadro perto do alvo trocando a escala de resolução e,
/// quando ela chega ao limite, o nível de qualidade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControleAuto {
    nivel: QualityPreset,
    escala: f32,
    media_ms: f32,
    espera: u32,
    folga: u32,
}

impl Default for ControleAuto {
    fn default() -> Self {
        Self {
            nivel: QualityPreset::Alta,
            escala: 1.0,
            media_ms: 0.0,
            espera: ESPERA,
            folga: 0,
        }
    }
}

impl ControleAuto {
    /// Nível em uso.
    pub fn nivel(&self) -> QualityPreset {
        self.nivel
    }

    /// Escala de resolução em uso, por eixo.
    pub fn escala(&self) -> f32 {
        self.escala
    }

    /// Registra o tempo de GPU de um quadro; devolve `true` se a escala ou o nível mudou.
    pub fn registrar(&mut self, gpu_ms: f32, alvo_ms: f32) -> bool {
        if !gpu_ms.is_finite() || gpu_ms <= 0.0 || alvo_ms <= 0.0 {
            return false;
        }
        self.media_ms = if self.media_ms <= 0.0 {
            gpu_ms
        } else {
            self.media_ms + (gpu_ms - self.media_ms) * 0.15
        };
        if self.espera > 0 {
            self.espera -= 1;
            return false;
        }
        let uso = self.media_ms / alvo_ms;
        if uso > 0.95 {
            self.folga = 0;
            if self.escala > ESCALA_MIN + 1e-3 {
                // o custo cresce com a área: a raiz dá a escala que cabe; um passo no mínimo
                let ideal = self.escala * (0.85 / uso).sqrt();
                let nova = (ideal / ESCALA_PASSO).floor() * ESCALA_PASSO;
                self.mudar(nova.min(self.escala - ESCALA_PASSO).max(ESCALA_MIN));
                return true;
            }
            let abaixo = match self.nivel {
                QualityPreset::Alta => QualityPreset::Media,
                QualityPreset::Media => QualityPreset::Baixa,
                _ => return false,
            };
            self.nivel = abaixo;
            self.mudar(0.75);
            return true;
        }
        // sobe só com folga firme (a subida custa `(1 + passo/escala)²`)
        let proxima = (self.escala + ESCALA_PASSO).min(1.0);
        let previsto = uso * (proxima / self.escala).powi(2);
        if self.escala < 1.0 && previsto < 0.8 {
            self.folga += 1;
            if self.folga >= 60 {
                self.mudar(proxima);
                return true;
            }
        } else if self.escala >= 1.0 && uso < 0.4 {
            self.folga += 1;
            if self.folga >= 300 {
                let acima = match self.nivel {
                    QualityPreset::Baixa => QualityPreset::Media,
                    QualityPreset::Media => QualityPreset::Alta,
                    _ => return false,
                };
                self.nivel = acima;
                self.mudar(1.0);
                return true;
            }
        } else {
            self.folga = 0;
        }
        false
    }

    fn mudar(&mut self, escala: f32) {
        self.escala = escala;
        self.espera = ESPERA;
        self.media_ms = 0.0;
        self.folga = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_vao_e_voltam() {
        for q in QualityPreset::ALL {
            assert_eq!(QualityPreset::por_nome(q.nome()), Some(q));
        }
        assert_eq!(QualityPreset::por_nome("Médio"), Some(QualityPreset::Media));
        assert_eq!(QualityPreset::por_nome("xyz"), None);
    }

    #[test]
    fn auto_desce_com_carga_e_sobe_com_folga() {
        let mut c = ControleAuto::default();
        for _ in 0..200 {
            c.registrar(40.0, 12.0);
        }
        assert_eq!(c.escala(), ESCALA_MIN);
        assert!(c.nivel() < QualityPreset::Alta);
        for _ in 0..5000 {
            c.registrar(1.0, 12.0);
        }
        assert_eq!(c.escala(), 1.0);
        assert_eq!(c.nivel(), QualityPreset::Alta);
    }

    #[test]
    fn auto_fica_parado_perto_do_alvo() {
        let mut c = ControleAuto::default();
        for _ in 0..500 {
            assert!(!c.registrar(9.5, 12.0));
        }
        assert_eq!(c.escala(), 1.0);
    }
}
