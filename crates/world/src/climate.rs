//! Clima em grade grossa ligado às partículas.
//!
//! Cada célula (16–32 m de lado) guarda temperatura do ar, vapor (água precipitável, kg/m²),
//! água de nuvem, pressão, cobertura de nuvens, precipitação e vento. A cada `passo` do clima:
//!
//! 1. a temperatura do ar relaxa para o alvo do ciclo diurno e sazonal (ou das curvas de
//!    temperatura da cena), atenuado pela cobertura de nuvens;
//! 2. a pressão sai da temperatura (ar quente = baixa pressão) e o vento é o predominante, mais
//!    rajadas, mais o gradiente de pressão, mais os ventos regionais da cena;
//! 3. vapor e água de nuvem são levados pelo vento (semi-Lagrangiano: estável com passo grande),
//!    o vapor relaxa para a umidade base, o excesso sobre a saturação condensa em nuvem;
//! 4. nuvens da cena derivam com o vento e chovem; células com muita água de nuvem chovem;
//! 5. água parada e aquecida evapora (partícula removida, vapor devolvido ao ar);
//! 6. a temperatura do ar relaxa a temperatura das partículas de superfície;
//! 7. o vento vira `SimConfig::wind` (global) e `ForceField::Wind` por região (desvios locais).
//!
//! A cada passo da simulação, a chuva das células vira partículas de água no ar sobre a área
//! ativa (`sim.spawn_particle`), as nascentes brotam líquido e as ignições disparam no instante.
//! Tudo em ordem fixa e com sorteios do [`DetRng`] do clima: determinístico.
//!
//! Processos lentos (campos atmosféricos, evaporação, troca de calor com a superfície) andam no
//! tempo do mundo, com a aceleração do relógio; o que cria ou move matéria (chuva, nascentes,
//! deriva das nuvens, transporte pelo vento) anda no tempo da simulação, para que a aceleração
//! não multiplique partículas.

use crate::clock::WorldClock;
use crate::scene::{Ambiente, SourceDef, TemperatureCurve};
use glam::{Vec2, Vec3};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{
    Aabb, DetRng, Dim, ForceField, MaterialId, ParticleDesc, ParticleFlags, Phase, Sim, Transform,
};
use std::collections::BTreeMap;

/// Água de nuvem (kg/m²) de uma nuvem da cena com umidade 1.
pub const CLOUD_CAPACITY: f32 = 2.0;
/// Pressão de referência ao nível do mar, hPa.
pub const P0_HPA: f32 = 1013.25;

/// Configuração da grade do clima (vai na cena em `ambiente.grade_clima`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClimateConfig {
    /// Lado da célula, m.
    pub celula: f32,
    /// Área coberta (ausente = limites da simulação, ou 256 m em torno da origem).
    pub area: Option<Aabb>,
    /// Passo do clima, s de simulação.
    pub passo: f32,
    /// Material das gotas de chuva.
    pub material_agua: String,
    /// Raio das partículas de chuva e de nascente, m.
    pub raio_gota: f32,
    /// Velocidade inicial de queda das gotas, m/s.
    pub velocidade_gota: f32,
    /// Altura padrão da base das nuvens da grade, m (sem nuvem da cena).
    pub altura_chuva: f32,
    /// Máximo de gotas criadas por passo da simulação.
    pub max_gotas_por_passo: u32,
    /// Máximo de partículas de água vivas criadas pelo clima e nascentes.
    pub max_agua_viva: u32,
    /// Chance por segundo (do mundo) de uma partícula de água parada evaporar a 25 °C com ar
    /// seco (padrão: vida média de ~14 h).
    pub taxa_evaporacao: f32,
    /// Velocidade abaixo da qual a água conta como parada, m/s.
    pub velocidade_parada: f32,
    /// Temperatura mínima para evaporar, °C.
    pub temperatura_evaporacao_min: f32,
    /// Constante de tempo da troca de calor ar ↔ superfície, s do mundo.
    pub tau_superficie: f32,
    /// Espessura da camada de superfície, m.
    pub profundidade_superficie: f32,
    /// Constante de tempo da temperatura do ar, s do mundo.
    pub tau_ar: f32,
    /// Constante de tempo da volta do vapor à umidade base, s do mundo.
    pub tau_umidade: f32,
    /// Água de nuvem acima da qual a célula chove, kg/m².
    pub limiar_chuva: f32,
    /// Vento por gradiente de pressão, (m/s) por (hPa/m).
    pub ganho_pressao: f32,
    /// Máximo de campos de vento por célula enviados à simulação.
    pub max_campos_vento: u32,
}

impl Default for ClimateConfig {
    fn default() -> Self {
        Self {
            celula: 16.0,
            area: None,
            passo: 1.0,
            material_agua: "agua".into(),
            raio_gota: 0.05,
            velocidade_gota: 6.0,
            altura_chuva: 20.0,
            max_gotas_por_passo: 64,
            max_agua_viva: 20_000,
            taxa_evaporacao: 2e-5,
            velocidade_parada: 0.05,
            temperatura_evaporacao_min: 0.5,
            tau_superficie: 600.0,
            profundidade_superficie: 0.25,
            tau_ar: 1800.0,
            tau_umidade: 21_600.0,
            limiar_chuva: 0.5,
            ganho_pressao: 2000.0,
            max_campos_vento: 64,
        }
    }
}

/// Estado de uma célula.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClimateCell {
    /// Temperatura do ar, °C.
    pub temperatura: f32,
    /// Vapor (água precipitável), kg/m².
    pub vapor: f32,
    /// Água de nuvem, kg/m².
    pub agua_nuvem: f32,
    /// Pressão, hPa.
    pub pressao: f32,
    /// Cobertura de nuvens, 0..1.
    pub nuvens: f32,
    /// Precipitação, mm/h.
    pub precipitacao: f32,
    /// Vento, m/s (y = 0).
    pub vento: Vec3,
    /// Altura da base da chuva, m.
    pub altura_chuva: f32,
    /// Parte da precipitação que vem da própria grade (fora das nuvens da cena), mm/h.
    pub precip_grade: f32,
}

impl ClimateCell {
    /// Umidade relativa, 0..1+.
    pub fn relative_humidity(&self) -> f32 {
        self.vapor / saturation_vapor(self.temperatura)
    }
}

/// Água precipitável de saturação (kg/m²) para a temperatura do ar (Magnus × 1,2).
pub fn saturation_vapor(t: f32) -> f32 {
    let t = t.clamp(-60.0, 60.0);
    1.2 * 6.112 * (17.67 * t / (t + 243.5)).exp()
}

/// Amostra do clima num ponto ou região (consultada pelo `sim-lod` e pelo jogo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClimateSample {
    /// Temperatura do ar, °C.
    pub temperatura: f32,
    /// Umidade relativa, 0..1.
    pub umidade_relativa: f32,
    /// Precipitação, mm/h.
    pub precipitacao: f32,
    /// Vento, m/s.
    pub vento: Vec3,
    /// Pressão, hPa.
    pub pressao: f32,
    /// Cobertura de nuvens, 0..1.
    pub nuvens: f32,
}

/// Evento do clima (vira `WorldEvent` com tipo `climate.*`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClimateEvent {
    /// Uma nuvem da cena começou a chover.
    ChuvaComecou {
        /// Id da fonte.
        fonte: String,
        /// Centro.
        pos: Vec3,
    },
    /// Uma nuvem da cena parou de chover.
    ChuvaParou {
        /// Id da fonte.
        fonte: String,
        /// Centro.
        pos: Vec3,
    },
    /// Um ponto de ignição disparou.
    Ignicao {
        /// Id da fonte.
        fonte: String,
        /// Ponto.
        pos: Vec3,
        /// Partículas aquecidas.
        particulas: u32,
    },
}

impl ClimateEvent {
    /// Nome estável do tipo.
    pub fn kind(&self) -> &'static str {
        match self {
            ClimateEvent::ChuvaComecou { .. } => "climate.rain_start",
            ClimateEvent::ChuvaParou { .. } => "climate.rain_stop",
            ClimateEvent::Ignicao { .. } => "climate.ignition",
        }
    }

    /// Fonte que gerou o evento.
    pub fn source(&self) -> &str {
        match self {
            ClimateEvent::ChuvaComecou { fonte, .. }
            | ClimateEvent::ChuvaParou { fonte, .. }
            | ClimateEvent::Ignicao { fonte, .. } => fonte,
        }
    }
}

/// Nuvem da cena em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CloudState {
    /// Id da entidade.
    pub id: String,
    /// Centro (x, z).
    pub centro: Vec2,
    /// Altitude da base, m (mundo).
    pub altitude: f32,
    /// Meias dimensões (x, z).
    pub meia_area: Vec2,
    /// Água, kg/m².
    pub agua: f32,
    /// Intensidade máxima, mm/h.
    pub taxa: f32,
    /// Deriva com o vento.
    pub deriva: bool,
    /// Chovendo no último passo.
    pub chovendo: bool,
    /// Fração de gota acumulada.
    pub acumulado: f32,
    /// Definição de origem (para sincronizar com a cena).
    pub def: SourceDef,
    /// Transformação de origem.
    pub transform: Transform,
}

impl CloudState {
    /// Umidade, 0..1.
    pub fn humidity(&self) -> f32 {
        (self.agua / CLOUD_CAPACITY).clamp(0.0, 1.0)
    }

    /// Intensidade atual da chuva, mm/h.
    pub fn rain_rate(&self) -> f32 {
        self.taxa * (self.humidity() / 0.25).clamp(0.0, 1.0)
    }
}

/// Raio mínimo das partículas de nascente, m.
pub const RAIO_NASCENTE: f32 = 0.1;

/// Nascente em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpringState {
    /// Id da entidade.
    pub id: String,
    /// Posição, mundo.
    pub pos: Vec3,
    /// Vazão, L/s.
    pub taxa: f32,
    /// Material.
    pub material: MaterialId,
    /// Velocidade inicial, mundo.
    pub velocidade: Vec3,
    /// Fração de partícula acumulada.
    pub acumulado: f32,
    /// Definição de origem.
    pub def: SourceDef,
    /// Transformação de origem.
    pub transform: Transform,
}

/// Vento regional ou global da cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindSourceState {
    /// Id da entidade.
    pub id: String,
    /// Velocidade média, mundo.
    pub velocidade: Vec3,
    /// Rajada, m/s.
    pub rajada: f32,
    /// Região (ausente = global).
    pub regiao: Option<Aabb>,
    /// Definição de origem.
    pub def: SourceDef,
    /// Transformação de origem.
    pub transform: Transform,
}

/// Ponto de ignição.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IgnitionState {
    /// Id da entidade.
    pub id: String,
    /// Posição, mundo.
    pub pos: Vec3,
    /// Temperatura, °C.
    pub temperatura: f32,
    /// Raio, m.
    pub raio: f32,
    /// Instante, s de simulação.
    pub instante: f32,
    /// Já disparou.
    pub disparada: bool,
    /// Definição de origem.
    pub def: SourceDef,
    /// Transformação de origem.
    pub transform: Transform,
}

/// Curva de temperatura (global ou regional).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempCurveState {
    /// Id da entidade.
    pub id: String,
    /// Curva.
    pub curva: TemperatureCurve,
    /// Região (ausente = global).
    pub regiao: Option<Aabb>,
    /// Definição de origem.
    pub def: SourceDef,
    /// Transformação de origem.
    pub transform: Transform,
}

/// Contadores do clima.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClimateStats {
    /// Gotas de chuva criadas.
    pub gotas_criadas: u64,
    /// Partículas de nascente criadas.
    pub nascente_criadas: u64,
    /// Partículas de água evaporadas.
    pub evaporadas: u64,
    /// Massa evaporada, kg.
    pub massa_evaporada_kg: f64,
    /// Chuva acumulada média na área ativa, mm.
    pub chuva_mm: f64,
    /// Passos do clima.
    pub passos: u64,
    /// Água que não coube no limite de partículas e voltou para as nuvens, kg.
    pub massa_devolvida_kg: f64,
}

/// Base climática (vinda do ambiente da cena).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClimateBase {
    /// Temperatura média, °C.
    pub temperatura_media: f32,
    /// Meia amplitude diurna, °C.
    pub amplitude_diaria: f32,
    /// Meia amplitude sazonal, °C.
    pub amplitude_sazonal: f32,
    /// Umidade relativa base.
    pub umidade_base: f32,
    /// Latitude, graus.
    pub latitude: f32,
    /// Vento predominante médio, m/s.
    pub vento: Vec3,
    /// Rajada predominante, m/s.
    pub rajada: f32,
}

/// Clima do mundo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Climate {
    /// Configuração.
    pub config: ClimateConfig,
    /// Canto mínimo (x, z) da grade.
    pub origem: Vec2,
    /// Células em X.
    pub nx: u32,
    /// Células em Z.
    pub nz: u32,
    /// Células, linha a linha (z maior que x).
    pub celulas: Vec<ClimateCell>,
    /// Base climática.
    pub base: ClimateBase,
    /// Nuvens da cena.
    pub nuvens: Vec<CloudState>,
    /// Nascentes.
    pub nascentes: Vec<SpringState>,
    /// Ventos da cena.
    pub ventos: Vec<WindSourceState>,
    /// Ignições.
    pub ignicoes: Vec<IgnitionState>,
    /// Curvas de temperatura.
    pub curvas: Vec<TempCurveState>,
    /// Área onde há partículas (chuva só vira partícula aqui).
    pub area_ativa: Option<Aabb>,
    /// Modo 2D.
    pub dim: Dim,
    /// Profundidade do plano 2D.
    pub plane_z: f32,
    /// Material da água.
    pub agua: MaterialId,
    /// Contadores.
    pub stats: ClimateStats,
    /// Eventos do último passo.
    pub eventos: Vec<ClimateEvent>,
    /// Gerador do clima.
    pub rng: DetRng,
    /// Fases das rajadas.
    fases: [f32; 4],
    /// Tempo acumulado até o próximo passo do clima, s.
    acumulado: f32,
    /// Tempo de simulação total visto pelo clima, s.
    tempo_sim: f64,
    /// Frações de gota por célula.
    acumulador_gotas: Vec<f32>,
    /// Campos de vento postos na simulação no último passo.
    campos: Vec<ForceField>,
    /// Vento global no último passo.
    vento_global: Vec3,
    /// Partículas de água vivas (contadas a cada passo do clima).
    agua_viva_cache: u32,
}

/// Lista de fontes da cena para o clima: (id da entidade, definição, transformação no mundo).
pub type SourceList = Vec<(String, SourceDef, Transform)>;

impl Climate {
    /// Clima para uma cena: grade sobre `config.area`, limites da simulação ou 256 m em torno da
    /// origem; células no equilíbrio do instante inicial.
    pub fn new(
        ambiente: &Ambiente,
        sim_bounds: Option<Aabb>,
        dim: Dim,
        plane_z: f32,
        seed: u64,
        clock: &WorldClock,
        materiais: &MaterialRegistry,
    ) -> Self {
        let config = ambiente.grade_clima.clone();
        let area = config.area.or(sim_bounds).unwrap_or(Aabb::new(
            Vec3::new(-128.0, -32.0, -128.0),
            Vec3::new(128.0, 128.0, 128.0),
        ));
        let cel = config.celula.max(1.0);
        let nx = ((area.max.x - area.min.x) / cel).ceil().max(1.0) as u32;
        let nz = if dim == Dim::D2 {
            1
        } else {
            ((area.max.z - area.min.z) / cel).ceil().max(1.0) as u32
        };
        let origem = if dim == Dim::D2 {
            Vec2::new(area.min.x, plane_z - cel * 0.5)
        } else {
            Vec2::new(area.min.x, area.min.z)
        };
        let mut vento = ambiente.vento.direcao;
        vento.y = 0.0;
        if dim == Dim::D2 {
            vento.z = 0.0;
        }
        let vento = vento.normalize_or_zero() * ambiente.vento.velocidade;
        let base = ClimateBase {
            temperatura_media: ambiente.temperatura_media,
            amplitude_diaria: ambiente.amplitude_diaria,
            amplitude_sazonal: ambiente.amplitude_sazonal,
            umidade_base: ambiente.umidade_base,
            latitude: ambiente.latitude,
            vento,
            rajada: ambiente.vento.rajada,
        };
        let mut rng = DetRng::new(seed).fork(0xC11A_7E00);
        let fases = [
            rng.range_f32(0.0, std::f32::consts::TAU),
            rng.range_f32(0.0, std::f32::consts::TAU),
            rng.range_f32(0.0, std::f32::consts::TAU),
            rng.range_f32(0.0, std::f32::consts::TAU),
        ];
        let n = (nx * nz) as usize;
        let agua = materiais.id(&config.material_agua);
        let mut c = Self {
            config,
            origem,
            nx,
            nz,
            celulas: vec![ClimateCell::default(); n],
            base,
            nuvens: Vec::new(),
            nascentes: Vec::new(),
            ventos: Vec::new(),
            ignicoes: Vec::new(),
            curvas: Vec::new(),
            area_ativa: sim_bounds,
            dim,
            plane_z,
            agua,
            stats: ClimateStats::default(),
            eventos: Vec::new(),
            rng,
            fases,
            acumulado: 0.0,
            tempo_sim: 0.0,
            acumulador_gotas: vec![0.0; n],
            campos: Vec::new(),
            vento_global: vento,
            agua_viva_cache: 0,
        };
        c.init_equilibrium(clock);
        c.acumulado = c.config.passo;
        c
    }

    /// Lado da célula, m.
    pub fn cell_size(&self) -> f32 {
        self.config.celula.max(1.0)
    }

    /// Quantidade de células.
    pub fn cell_count(&self) -> usize {
        self.celulas.len()
    }

    /// Caixa coberta pela grade (y da área ativa, ou -32..128 m).
    pub fn grid_aabb(&self) -> Aabb {
        let c = self.cell_size();
        let (y0, y1) = self
            .area_ativa
            .map_or((-32.0, 128.0), |a| (a.min.y, a.max.y));
        Aabb::new(
            Vec3::new(self.origem.x, y0, self.origem.y),
            Vec3::new(
                self.origem.x + self.nx as f32 * c,
                y1,
                self.origem.y + self.nz as f32 * c,
            ),
        )
    }

    /// Índice da célula que contém (x, z).
    pub fn cell_index_at(&self, x: f32, z: f32) -> Option<usize> {
        let c = self.cell_size();
        let ix = ((x - self.origem.x) / c).floor();
        let iz = if self.dim == Dim::D2 {
            0.0
        } else {
            ((z - self.origem.y) / c).floor()
        };
        if ix < 0.0 || iz < 0.0 || ix >= self.nx as f32 || iz >= self.nz as f32 {
            return None;
        }
        Some(iz as usize * self.nx as usize + ix as usize)
    }

    /// Centro (x, z) da célula.
    pub fn cell_center(&self, i: usize) -> Vec2 {
        let c = self.cell_size();
        let ix = (i % self.nx as usize) as f32;
        let iz = (i / self.nx as usize) as f32;
        Vec2::new(
            self.origem.x + (ix + 0.5) * c,
            self.origem.y + (iz + 0.5) * c,
        )
    }

    /// Retângulo (mín, máx) da célula no plano XZ.
    pub fn cell_rect(&self, i: usize) -> (Vec2, Vec2) {
        let c = self.cell_size();
        let ix = (i % self.nx as usize) as f32;
        let iz = (i / self.nx as usize) as f32;
        let mn = Vec2::new(self.origem.x + ix * c, self.origem.y + iz * c);
        (mn, mn + Vec2::splat(c))
    }

    /// Área horizontal de uma coluna da célula, m² (em 2D, a fatia tem a espessura de uma gota).
    pub fn column_area(&self) -> f32 {
        let c = self.cell_size();
        if self.dim == Dim::D2 {
            c * 2.0 * self.config.raio_gota
        } else {
            c * c
        }
    }

    /// Área horizontal de uma nuvem da cena, m² (em 2D, a fatia da espessura de uma gota).
    fn area_da_nuvem(&self, n: &CloudState) -> f32 {
        let largura = 2.0 * n.meia_area.x;
        let fundo = if self.dim == Dim::D2 {
            2.0 * self.config.raio_gota
        } else {
            2.0 * n.meia_area.y
        };
        (largura * fundo).max(1e-6)
    }

    /// Atualiza a base climática e os parâmetros da grade a partir de um ambiente novo, sem
    /// perder o estado das células (a geometria da grade não muda aqui).
    pub fn set_ambiente(&mut self, a: &Ambiente) {
        let mut vento = a.vento.direcao;
        vento.y = 0.0;
        if self.dim == Dim::D2 {
            vento.z = 0.0;
        }
        self.base = ClimateBase {
            temperatura_media: a.temperatura_media,
            amplitude_diaria: a.amplitude_diaria,
            amplitude_sazonal: a.amplitude_sazonal,
            umidade_base: a.umidade_base,
            latitude: a.latitude,
            vento: vento.normalize_or_zero() * a.vento.velocidade,
            rajada: a.vento.rajada,
        };
        let (celula, area) = (self.config.celula, self.config.area);
        self.config = a.grade_clima.clone();
        self.config.celula = celula;
        self.config.area = area;
    }

    /// Vento global aplicado no último passo (predominante + rajada + ventos globais da cena).
    pub fn global_wind(&self) -> Vec3 {
        self.vento_global
    }

    fn init_equilibrium(&mut self, clock: &WorldClock) {
        for i in 0..self.celulas.len() {
            let (media, diurna, sazonal) = self.temperature_terms(self.cell_center(i), clock);
            let t = media + sazonal + diurna;
            let cel = &mut self.celulas[i];
            cel.temperatura = t;
            cel.vapor = self.base.umidade_base * saturation_vapor(t);
            cel.pressao = P0_HPA;
            cel.vento = self.base.vento;
            cel.altura_chuva = self.config.altura_chuva;
        }
    }

    /// Termos da temperatura-alvo do ar (média, ciclo diurno, ciclo sazonal) num ponto (x, z),
    /// considerando as curvas de temperatura globais e regionais da cena.
    pub fn temperature_terms(&self, p: Vec2, clock: &WorldClock) -> (f32, f32, f32) {
        let hora = clock.hour_of_day() as f32;
        let dia = clock.day_of_year() as f32;
        let mut media = self.base.temperatura_media;
        let mut por_hora: Option<&[(f32, f32)]> = None;
        let mut por_estacao: Option<&[(f32, f32)]> = None;
        let globais = self.curvas.iter().filter(|c| c.regiao.is_none());
        let regionais = self.curvas.iter().filter(|c| {
            c.regiao.is_some_and(|r| {
                p.x >= r.min.x
                    && p.x <= r.max.x
                    && (self.dim == Dim::D2 || (p.y >= r.min.z && p.y <= r.max.z))
            })
        });
        for c in globais.chain(regionais) {
            if let Some(b) = c.curva.base {
                media = b;
            }
            if !c.curva.por_hora.is_empty() {
                por_hora = Some(&c.curva.por_hora);
            }
            if !c.curva.por_estacao.is_empty() {
                por_estacao = Some(&c.curva.por_estacao);
            }
        }
        let tau = std::f32::consts::TAU;
        let diurna = por_hora
            .and_then(|pts| TemperatureCurve::sample_cyclic(pts, hora, 24.0))
            .unwrap_or_else(|| self.base.amplitude_diaria * (tau * (hora - 15.0) / 24.0).cos());
        let pico = if self.base.latitude >= 0.0 {
            196.0
        } else {
            15.0
        };
        let sazonal = por_estacao
            .and_then(|pts| TemperatureCurve::sample_cyclic(pts, dia, 365.0))
            .unwrap_or_else(|| self.base.amplitude_sazonal * (tau * (dia - pico) / 365.0).cos());
        (media, diurna, sazonal)
    }

    /// Sincroniza as fontes com a cena. Fontes que não mudaram mantêm o estado (água das
    /// nuvens, ignições já disparadas, frações acumuladas).
    pub fn set_sources(&mut self, fontes: &SourceList, materiais: &MaterialRegistry) {
        let mut nuvens: BTreeMap<String, CloudState> = std::mem::take(&mut self.nuvens)
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        let mut nascentes: BTreeMap<String, SpringState> = std::mem::take(&mut self.nascentes)
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        let mut ignicoes: BTreeMap<String, IgnitionState> = std::mem::take(&mut self.ignicoes)
            .into_iter()
            .map(|n| (n.id.clone(), n))
            .collect();
        self.ventos.clear();
        self.curvas.clear();
        let d2 = self.dim == Dim::D2;
        let plano = |mut v: Vec3| {
            if d2 {
                v.z = 0.0;
            }
            v
        };
        for (id, def, t) in fontes {
            match def {
                SourceDef::Nuvem {
                    umidade,
                    altitude,
                    area,
                    taxa,
                    deriva,
                } => {
                    if let Some(velha) = nuvens.remove(id)
                        && velha.def == *def
                        && velha.transform == *t
                    {
                        self.nuvens.push(velha);
                        continue;
                    }
                    self.nuvens.push(CloudState {
                        id: id.clone(),
                        centro: Vec2::new(
                            t.translation.x,
                            if d2 { self.plane_z } else { t.translation.z },
                        ),
                        altitude: t.translation.y + altitude,
                        meia_area: Vec2::new(area.x * t.scale.x.abs(), area.y * t.scale.z.abs()),
                        agua: umidade.clamp(0.0, 1.0) * CLOUD_CAPACITY,
                        taxa: *taxa,
                        deriva: *deriva,
                        chovendo: false,
                        acumulado: 0.0,
                        def: def.clone(),
                        transform: *t,
                    });
                }
                SourceDef::Nascente {
                    taxa,
                    material,
                    velocidade,
                } => {
                    if let Some(velha) = nascentes.remove(id)
                        && velha.def == *def
                        && velha.transform == *t
                    {
                        self.nascentes.push(velha);
                        continue;
                    }
                    let mat = materiais.try_id(material).unwrap_or(self.agua);
                    let mut pos = t.translation;
                    if d2 {
                        pos.z = self.plane_z;
                    }
                    self.nascentes.push(SpringState {
                        id: id.clone(),
                        pos,
                        taxa: *taxa,
                        material: mat,
                        velocidade: plano(t.rotation * *velocidade),
                        acumulado: 0.0,
                        def: def.clone(),
                        transform: *t,
                    });
                }
                SourceDef::Vento {
                    direcao,
                    velocidade,
                    rajada,
                    area,
                } => {
                    let mut dir = t.rotation * *direcao;
                    dir.y = 0.0;
                    let dir = plano(dir).normalize_or_zero();
                    self.ventos.push(WindSourceState {
                        id: id.clone(),
                        velocidade: dir * *velocidade,
                        rajada: *rajada,
                        regiao: area.map(|h| Aabb::new(t.translation - h, t.translation + h)),
                        def: def.clone(),
                        transform: *t,
                    });
                }
                SourceDef::Ignicao {
                    pos,
                    temperatura,
                    raio,
                    instante,
                } => {
                    if let Some(velha) = ignicoes.remove(id)
                        && velha.def == *def
                        && velha.transform == *t
                    {
                        self.ignicoes.push(velha);
                        continue;
                    }
                    self.ignicoes.push(IgnitionState {
                        id: id.clone(),
                        pos: t.apply(*pos),
                        temperatura: *temperatura,
                        raio: *raio,
                        instante: *instante,
                        disparada: false,
                        def: def.clone(),
                        transform: *t,
                    });
                }
                SourceDef::Temperatura { curva, area } => {
                    self.curvas.push(TempCurveState {
                        id: id.clone(),
                        curva: curva.clone(),
                        regiao: area.map(|h| Aabb::new(t.translation - h, t.translation + h)),
                        def: def.clone(),
                        transform: *t,
                    });
                }
            }
        }
    }

    /// Um passo da simulação: passos do clima vencidos, chuva, nascentes e ignições. Chamado
    /// pelo `World` antes de `Sim::step`.
    pub fn step(&mut self, sim: &mut Sim, clock: &WorldClock) {
        self.step_com(sim, clock, &[]);
    }

    /// Como [`Self::step`]. `longe` = líquido (posição, raio) que está fora do `Sim` principal junto das
    /// nascentes: ocupa a boca delas como o de perto.
    pub fn step_com(&mut self, sim: &mut Sim, clock: &WorldClock, longe: &[(Vec3, f32)]) {
        self.eventos.clear();
        let dt = sim.config.dt.max(0.0);
        self.tempo_sim += dt as f64;
        self.acumulado += dt;
        let passo = self.config.passo.max(1e-3);
        let mut n = 0;
        while self.acumulado >= passo && n < 64 {
            self.acumulado -= passo;
            let dtw = (passo as f64 * clock.aceleracao) as f32;
            self.update_fields(passo, dtw, clock);
            self.couple_particles(dtw, sim);
            n += 1;
        }
        if n == 64 {
            self.acumulado = 0.0;
        }
        self.spawn_rain(sim, dt);
        self.spawn_springs(sim, dt, longe);
        self.fire_ignitions(sim);
        let centro = self.area_ativa.unwrap_or_else(|| self.grid_aabb()).center();
        sim.config.ambient_temperature = self.sample(centro).temperatura;
    }

    /// Avança só os campos atmosféricos por `dt_mundo` segundos do mundo, sem partículas (eras,
    /// avanço rápido). O relógio é avançado junto, em passos de no máximo uma hora.
    pub fn fast_forward(&mut self, dt_mundo: f64, clock: &mut WorldClock) {
        self.fast_forward_with_step(dt_mundo, 3600.0, clock);
    }

    /// Como [`Climate::fast_forward`], em passos de no máximo `passo_max_s` segundos do mundo
    /// (eras longas usam passos de algumas horas; nunca menos que o passo do clima).
    pub fn fast_forward_with_step(
        &mut self,
        dt_mundo: f64,
        passo_max_s: f64,
        clock: &mut WorldClock,
    ) {
        let passo = passo_max_s.max(60.0).max(self.config.passo as f64);
        let mut resto = dt_mundo.max(0.0);
        while resto > 0.0 {
            let h = resto.min(passo);
            clock.advance_world(h);
            self.update_fields(h as f32, h as f32, clock);
            resto -= h;
        }
    }

    /// Campos da grade e nuvens da cena. `dtc` = tempo físico, `dtw` = tempo do mundo.
    fn update_fields(&mut self, dtc: f32, dtw: f32, clock: &WorldClock) {
        let n = self.celulas.len();
        let cel = self.cell_size();
        let d2 = self.dim == Dim::D2;
        let t = self.tempo_sim as f32 + self.stats.passos as f32 * 1e-3;

        // 1) temperatura do ar
        let k_ar = 1.0 - (-dtw / self.config.tau_ar.max(1.0)).exp();
        for i in 0..n {
            let (media, diurna, sazonal) = self.temperature_terms(self.cell_center(i), clock);
            let c = &mut self.celulas[i];
            let alvo = media + sazonal + diurna * (1.0 - 0.5 * c.nuvens);
            c.temperatura += (alvo - c.temperatura) * k_ar;
        }

        // 2) pressão e vento
        let tmedia = self.celulas.iter().map(|c| c.temperatura).sum::<f32>() / n.max(1) as f32;
        for c in &mut self.celulas {
            c.pressao = P0_HPA - 0.5 * (c.temperatura - tmedia);
        }
        let [f0, f1, f2, f3] = self.fases;
        let dir = self.base.vento.normalize_or(Vec3::X);
        let rajada = self.base.rajada * (0.6 * (0.5 * t + f0).sin() + 0.4 * (1.3 * t + f1).sin());
        let mut global = self.base.vento + dir * rajada;
        for w in self.ventos.iter().filter(|w| w.regiao.is_none()) {
            let d = w.velocidade.normalize_or_zero();
            global += w.velocidade + d * w.rajada * (0.9 * t + f2).sin();
        }
        if d2 {
            global.z = 0.0;
        }
        self.vento_global = global;
        let (nx, nz) = (self.nx as usize, self.nz as usize);
        let mut termico = vec![Vec3::ZERO; n];
        for (i, term) in termico.iter_mut().enumerate() {
            let (ix, iz) = (i % nx, i / nx);
            let gx = if nx > 1 {
                let (a, b) = (ix.saturating_sub(1), (ix + 1).min(nx - 1));
                (self.celulas[iz * nx + b].pressao - self.celulas[iz * nx + a].pressao)
                    / ((b - a) as f32 * cel)
            } else {
                0.0
            };
            let gz = if nz > 1 && !d2 {
                let (a, b) = (iz.saturating_sub(1), (iz + 1).min(nz - 1));
                (self.celulas[b * nx + ix].pressao - self.celulas[a * nx + ix].pressao)
                    / ((b - a) as f32 * cel)
            } else {
                0.0
            };
            let v = Vec3::new(-gx, 0.0, -gz) * self.config.ganho_pressao;
            *term = v.clamp_length_max(15.0);
        }
        for (i, term) in termico.iter().enumerate() {
            let p = self.cell_center(i);
            let mut regional = Vec3::ZERO;
            for w in &self.ventos {
                if let Some(r) = w.regiao
                    && p.x >= r.min.x
                    && p.x <= r.max.x
                    && (d2 || (p.y >= r.min.z && p.y <= r.max.z))
                {
                    let d = w.velocidade.normalize_or_zero();
                    regional +=
                        w.velocidade + d * w.rajada * (0.9 * t + f3 + i as f32 * 0.37).sin();
                }
            }
            self.celulas[i].vento = global + *term + regional;
        }

        // 3) transporte de vapor e água de nuvem (semi-Lagrangiano)
        let vapor: Vec<f32> = self.celulas.iter().map(|c| c.vapor).collect();
        let agua: Vec<f32> = self.celulas.iter().map(|c| c.agua_nuvem).collect();
        for i in 0..n {
            let v = self.celulas[i].vento;
            let atras = self.cell_center(i) - Vec2::new(v.x, v.z) * dtc;
            self.celulas[i].vapor = self.bilinear(&vapor, atras);
            self.celulas[i].agua_nuvem = self.bilinear(&agua, atras);
        }

        // 4) volta à umidade base, condensação e reevaporação
        let k_u = 1.0 - (-dtw / self.config.tau_umidade.max(1.0)).exp();
        let k_re = 1.0 - (-dtc / 600.0).exp();
        let umidade_base = self.base.umidade_base;
        for c in &mut self.celulas {
            let sat = saturation_vapor(c.temperatura);
            c.vapor += (umidade_base * sat - c.vapor) * k_u;
            if c.vapor > sat {
                c.agua_nuvem += c.vapor - sat;
                c.vapor = sat;
            } else if c.agua_nuvem > 0.0 {
                let re = c.agua_nuvem.min(sat - c.vapor) * k_re;
                c.agua_nuvem -= re;
                c.vapor += re;
            }
        }

        // 5) chuva da própria grade
        let limiar = self.config.limiar_chuva;
        let altura = self.config.altura_chuva;
        for c in &mut self.celulas {
            c.nuvens = (c.agua_nuvem / 1.0).clamp(0.0, 1.0);
            c.altura_chuva = altura;
            c.precip_grade = 0.0;
            if c.agua_nuvem > limiar {
                let taxa = (c.agua_nuvem - limiar) * 10.0;
                let quanto = (taxa * dtc / 3600.0).min(c.agua_nuvem);
                c.agua_nuvem -= quanto;
                c.precip_grade = taxa;
            }
            c.precipitacao = c.precip_grade;
        }

        // 6) nuvens da cena: deriva, coleta de água de nuvem, chuva
        for k in 0..self.nuvens.len() {
            let centro = self.nuvens[k].centro;
            if self.nuvens[k].deriva
                && let Some(ci) = self.cell_index_at(centro.x, centro.y)
            {
                let v = self.celulas[ci].vento;
                self.nuvens[k].centro += Vec2::new(v.x, if d2 { 0.0 } else { v.z }) * dtc;
            }
            let nuvem = self.nuvens[k].clone();
            let (mn, mx) = (
                nuvem.centro - nuvem.meia_area,
                nuvem.centro + nuvem.meia_area,
            );
            // a nuvem leva da célula, em massa, só o que cabe nela
            let area_coluna = self.column_area();
            let area_nuvem = self.area_da_nuvem(&nuvem);
            let mut cabe = (CLOUD_CAPACITY - nuvem.agua).max(0.0) * area_nuvem;
            let mut coletado = 0.0;
            for i in 0..n {
                let (a, b) = self.cell_rect(i);
                let sobrepoe = a.x < mx.x && b.x > mn.x && (d2 || (a.y < mx.y && b.y > mn.y));
                if !sobrepoe {
                    continue;
                }
                let c = &mut self.celulas[i];
                let kg = (c.agua_nuvem * area_coluna * 0.5 * (1.0 - (-dtc / 60.0).exp())).min(cabe);
                c.agua_nuvem -= kg / area_coluna;
                cabe -= kg;
                coletado += kg;
            }
            let agua = (nuvem.agua + coletado / area_nuvem).min(CLOUD_CAPACITY);
            let mut nv = nuvem;
            nv.agua = agua;
            let taxa = nv.rain_rate();
            nv.agua = (nv.agua - taxa * dtc / 3600.0).max(0.0);
            let chovendo = taxa > 0.01;
            let pos = Vec3::new(
                nv.centro.x,
                nv.altitude,
                if d2 { self.plane_z } else { nv.centro.y },
            );
            if chovendo && !nv.chovendo {
                self.eventos.push(ClimateEvent::ChuvaComecou {
                    fonte: nv.id.clone(),
                    pos,
                });
            } else if !chovendo && nv.chovendo {
                self.eventos.push(ClimateEvent::ChuvaParou {
                    fonte: nv.id.clone(),
                    pos,
                });
            }
            nv.chovendo = chovendo;
            for i in 0..n {
                let (a, b) = self.cell_rect(i);
                if a.x < mx.x && b.x > mn.x && (d2 || (a.y < mx.y && b.y > mn.y)) {
                    let c = &mut self.celulas[i];
                    c.precipitacao = c.precipitacao.max(taxa);
                    c.nuvens = c.nuvens.max(nv.humidity());
                    c.altura_chuva = nv.altitude;
                }
            }
            self.nuvens[k] = nv;
        }
        self.stats.passos += 1;
    }

    /// Interpolação bilinear de um campo por célula nos centros das células.
    fn bilinear(&self, campo: &[f32], p: Vec2) -> f32 {
        let c = self.cell_size();
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        let fx = (p.x - self.origem.x) / c - 0.5;
        let fz = if self.dim == Dim::D2 {
            0.0
        } else {
            (p.y - self.origem.y) / c - 0.5
        };
        let ix = fx.floor() as i64;
        let iz = fz.floor() as i64;
        let tx = (fx - ix as f32).clamp(0.0, 1.0);
        let tz = (fz - iz as f32).clamp(0.0, 1.0);
        let at = |x: i64, z: i64| campo[(z.clamp(0, nz - 1) * nx + x.clamp(0, nx - 1)) as usize];
        let a = at(ix, iz) + (at(ix + 1, iz) - at(ix, iz)) * tx;
        let b = at(ix, iz + 1) + (at(ix + 1, iz + 1) - at(ix, iz + 1)) * tx;
        a + (b - a) * tz
    }

    /// Evaporação, temperatura de superfície e campos de vento (`dtw` = tempo do mundo).
    fn couple_particles(&mut self, dtw: f32, sim: &mut Sim) {
        let area_coluna = self.column_area();
        let ref_sat = saturation_vapor(25.0);
        let n = sim.particles.len();

        // 5) evaporação de água parada e aquecida
        for i in 0..n as u32 {
            let k = i as usize;
            if !sim.particles.is_alive(i) || sim.particles.material[k] != self.agua {
                continue;
            }
            let p = sim.particles.pos[k];
            let t = sim.particles.temperature[k];
            if sim.particles.vel[k].length() > self.config.velocidade_parada
                || t < self.config.temperatura_evaporacao_min
            {
                continue;
            }
            let Some(ci) = self.cell_index_at(p.x, p.z) else {
                continue;
            };
            let cel = self.celulas[ci];
            let rh = cel.relative_humidity().clamp(0.0, 1.0);
            let taxa = self.config.taxa_evaporacao
                * (saturation_vapor(t) / ref_sat)
                * (1.0 - rh)
                * (1.0 + cel.vento.length() / 5.0);
            let prob = 1.0 - (-taxa * dtw).exp();
            if self.rng.next_f32() < prob {
                let massa = sim.particles.mass(i);
                let massa = if massa.is_finite() { massa } else { 0.0 };
                sim.despawn_particle(i);
                self.celulas[ci].vapor += massa / area_coluna;
                self.stats.evaporadas += 1;
                self.stats.massa_evaporada_kg += massa as f64;
            }
        }

        // 6) ar ↔ partículas de superfície
        let prof = self.config.profundidade_superficie.max(0.01);
        let bin = (prof * 2.0).max(0.25);
        let d2 = self.dim == Dim::D2;
        let chave = |p: Vec3| -> (i32, i32) {
            (
                (p.x / bin).floor() as i32,
                if d2 { 0 } else { (p.z / bin).floor() as i32 },
            )
        };
        let mut topo: BTreeMap<(i32, i32), f32> = BTreeMap::new();
        for i in sim.particles.alive() {
            let k = i as usize;
            if sim.particles.phase[k] == Phase::Gas {
                continue;
            }
            let p = sim.particles.pos[k];
            let e = topo.entry(chave(p)).or_insert(f32::NEG_INFINITY);
            *e = e.max(p.y);
        }
        let k_sup = 1.0 - (-dtw / self.config.tau_superficie.max(1.0)).exp();
        for i in 0..n as u32 {
            let k = i as usize;
            if !sim.particles.is_alive(i)
                || sim.particles.phase[k] == Phase::Gas
                || sim.particles.flags[k].contains(ParticleFlags::BURNING)
            {
                continue;
            }
            let p = sim.particles.pos[k];
            let alto = topo.get(&chave(p)).copied().unwrap_or(f32::NEG_INFINITY);
            if p.y < alto - prof {
                continue;
            }
            let Some(ci) = self.cell_index_at(p.x, p.z) else {
                continue;
            };
            let ar = self.celulas[ci].temperatura;
            let t = &mut sim.particles.temperature[k];
            *t += (ar - *t) * k_sup;
        }

        // 7) vento na simulação
        let anteriores = std::mem::take(&mut self.campos);
        if !anteriores.is_empty() {
            sim.force_fields.retain(|f| !anteriores.contains(f));
        }
        sim.config.wind = self.vento_global;
        let ativa = self.area_ativa.unwrap_or_else(|| self.grid_aabb());
        let mut campos = Vec::new();
        for w in &self.ventos {
            if let Some(r) = w.regiao {
                campos.push(ForceField::Wind {
                    region: r,
                    velocity: w.velocidade,
                });
            }
        }
        let mut desvios: Vec<(f32, usize, Vec3)> = Vec::new();
        for i in 0..self.celulas.len() {
            let desvio = self.celulas[i].vento - self.vento_global;
            let (a, b) = self.cell_rect(i);
            let sobrepoe = a.x < ativa.max.x
                && b.x > ativa.min.x
                && (d2 || (a.y < ativa.max.z && b.y > ativa.min.z));
            let regional = self.ventos.iter().any(|w| w.regiao.is_some());
            let desvio = if regional {
                // os ventos regionais já foram para campos próprios
                let p = self.cell_center(i);
                let mut d = desvio;
                for w in &self.ventos {
                    if let Some(r) = w.regiao
                        && p.x >= r.min.x
                        && p.x <= r.max.x
                        && (d2 || (p.y >= r.min.z && p.y <= r.max.z))
                    {
                        d -= w.velocidade;
                    }
                }
                d
            } else {
                desvio
            };
            if sobrepoe && desvio.length() > 0.5 {
                desvios.push((desvio.length(), i, desvio));
            }
        }
        desvios.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        desvios.truncate(self.config.max_campos_vento as usize);
        desvios.sort_by_key(|d| d.1);
        for (_, i, d) in desvios {
            let (a, b) = self.cell_rect(i);
            let (z0, z1) = if d2 {
                (self.plane_z - 1.0, self.plane_z + 1.0)
            } else {
                (a.y, b.y)
            };
            campos.push(ForceField::Wind {
                region: Aabb::new(
                    Vec3::new(a.x, ativa.min.y, z0),
                    Vec3::new(b.x, ativa.max.y, z1),
                ),
                velocity: d,
            });
        }
        sim.force_fields.extend(campos.iter().cloned());
        self.campos = campos;

        // quantas partículas de água vivas há (limite de criação)
        let agua = self.agua;
        self.agua_viva_cache = sim
            .particles
            .alive()
            .filter(|&i| sim.particles.material[i as usize] == agua)
            .count() as u32;
    }

    fn drop_volume(&self) -> f32 {
        let r = self.config.raio_gota;
        4.0 / 3.0 * std::f32::consts::PI * r * r * r
    }

    fn rain_drop(
        &mut self,
        sim: &mut Sim,
        x0: f32,
        x1: f32,
        z0: f32,
        z1: f32,
        y: f32,
        ar: &ClimateCell,
    ) {
        let r = self.config.raio_gota;
        let x = self.rng.range_f32(x0, x1);
        let z = if self.dim == Dim::D2 {
            self.plane_z
        } else {
            self.rng.range_f32(z0, z1)
        };
        let desc = ParticleDesc {
            pos: Vec3::new(x, y, z),
            vel: Vec3::new(
                ar.vento.x * 0.3,
                -self.config.velocidade_gota,
                ar.vento.z * 0.3,
            ),
            radius: r,
            material: self.agua,
            temperature: ar.temperatura,
            moisture: 1.0,
            phase: Phase::Liquid,
            ..ParticleDesc::default()
        };
        sim.spawn_particle(desc);
        self.agua_viva_cache += 1;
        self.stats.gotas_criadas += 1;
    }

    fn spawn_rain(&mut self, sim: &mut Sim, dt: f32) {
        let r = self.config.raio_gota;
        let vol = self.drop_volume();
        let ativa = self.area_ativa.unwrap_or_else(|| self.grid_aabb());
        let teto = ativa.max.y - 2.0 * r;
        let d2 = self.dim == Dim::D2;
        let espessura = 2.0 * r;
        let mut criadas = 0u32;
        let max_passo = self.config.max_gotas_por_passo;
        let max_viva = self.config.max_agua_viva;
        let mut chuva_area = 0.0f64;
        let mut area_total = 0.0f64;

        // nuvens da cena: chovem no retângulo delas
        for k in 0..self.nuvens.len() {
            let nv = self.nuvens[k].clone();
            let taxa = nv.rain_rate();
            if taxa <= 0.0 {
                continue;
            }
            let (mn, mx) = (nv.centro - nv.meia_area, nv.centro + nv.meia_area);
            let (x0, x1) = (mn.x.max(ativa.min.x), mx.x.min(ativa.max.x));
            let (z0, z1) = if d2 {
                (0.0, espessura)
            } else {
                (mn.y.max(ativa.min.z), mx.y.min(ativa.max.z))
            };
            let area = (x1 - x0).max(0.0) * (z1 - z0).max(0.0);
            if area <= 0.0 {
                continue;
            }
            chuva_area += taxa as f64 * area as f64;
            area_total += area as f64;
            let ar = self
                .cell_index_at(nv.centro.x, nv.centro.y)
                .map(|i| self.celulas[i])
                .unwrap_or_default();
            let mut acc = nv.acumulado + taxa / 1000.0 / 3600.0 * area * dt / vol;
            let y = nv.altitude.min(teto);
            while acc >= 1.0 {
                if criadas >= max_passo || self.agua_viva_cache >= max_viva {
                    break;
                }
                acc -= 1.0;
                self.rain_drop(sim, x0, x1, z0, z1, y, &ar);
                criadas += 1;
            }
            // o que não coube volta para a nuvem (e, cheia, para a célula em volta dela)
            let sobra = sobra_de_gotas(acc, self.agua_viva_cache >= max_viva, max_passo);
            if sobra > 0.0 {
                let kg = sobra * vol * 1000.0;
                let area_nuvem = self.area_da_nuvem(&nv);
                let cabe = ((CLOUD_CAPACITY - nv.agua) * area_nuvem).clamp(0.0, kg);
                let resto = kg - cabe;
                let celula = self.cell_index_at(nv.centro.x, nv.centro.y);
                if resto <= 0.0 || celula.is_some() {
                    self.nuvens[k].agua += cabe / area_nuvem;
                    if let Some(i) = celula {
                        self.celulas[i].agua_nuvem += resto / self.column_area();
                    }
                    self.stats.massa_devolvida_kg += kg as f64;
                    acc -= sobra;
                }
            }
            self.nuvens[k].acumulado = acc;
        }

        // chuva da própria grade
        for i in 0..self.celulas.len() {
            let c = self.celulas[i];
            if c.precip_grade <= 0.0 {
                self.acumulador_gotas[i] = 0.0;
                continue;
            }
            let (a, b) = self.cell_rect(i);
            let (x0, x1) = (a.x.max(ativa.min.x), b.x.min(ativa.max.x));
            let (z0, z1) = if d2 {
                (0.0, espessura)
            } else {
                (a.y.max(ativa.min.z), b.y.min(ativa.max.z))
            };
            let area = (x1 - x0).max(0.0) * (z1 - z0).max(0.0);
            if area <= 0.0 {
                continue;
            }
            chuva_area += c.precip_grade as f64 * area as f64;
            area_total += area as f64;
            let mut acc =
                self.acumulador_gotas[i] + c.precip_grade / 1000.0 / 3600.0 * area * dt / vol;
            let y = c.altura_chuva.min(teto);
            while acc >= 1.0 {
                if criadas >= max_passo || self.agua_viva_cache >= max_viva {
                    break;
                }
                acc -= 1.0;
                self.rain_drop(sim, x0, x1, z0, z1, y, &c);
                criadas += 1;
            }
            let sobra = sobra_de_gotas(acc, self.agua_viva_cache >= max_viva, max_passo);
            if sobra > 0.0 {
                let kg = sobra * vol * 1000.0;
                self.celulas[i].agua_nuvem += kg / self.column_area();
                self.stats.massa_devolvida_kg += kg as f64;
                acc -= sobra;
            }
            self.acumulador_gotas[i] = acc;
        }
        if area_total > 0.0 {
            self.stats.chuva_mm += chuva_area / area_total * dt as f64 / 3600.0;
        }
    }

    fn spawn_springs(&mut self, sim: &mut Sim, dt: f32, longe: &[(Vec3, f32)]) {
        // gota da nascente maior que a da chuva: a vazão vira um fio de água que se vê, não
        // uma garoa de gotinhas
        let r = self.config.raio_gota.max(RAIO_NASCENTE);
        let vol = 4.0 / 3.0 * std::f32::consts::PI * r * r * r;
        for k in 0..self.nascentes.len() {
            let ns = self.nascentes[k].clone();
            let mut acc = ns.acumulado + ns.taxa / 1000.0 * dt / vol;
            let ar = self
                .cell_index_at(ns.pos.x, ns.pos.z)
                .map(|i| self.celulas[i])
                .unwrap_or_default();
            let fase = sim.materials.get(ns.material).default_phase;
            // no máximo meio segundo de vazão (ou 4 gotas) guardado com a saída impedida
            let guardado_max = (ns.taxa / 1000.0 * 0.5 / vol).max(4.0);
            while acc >= 1.0 {
                if self.agua_viva_cache >= self.config.max_agua_viva {
                    acc = acc.min(guardado_max);
                    break;
                }
                // a partícula nasce num ponto livre da boca (até 12 tentativas, num raio de 3
                // gotas, subindo de 2,5 gotas a cada 3): nascer dentro de outra faz o solver separá-las a dezenas de m/s e a
                // água espirra. Boca toda ocupada: espera a água escoar, guardando o volume.
                let mut livre = None;
                for tentativa in 0..12 {
                    // boca ocupada (a nascente fica dentro da água que ela mesma encheu): sobe,
                    // e a água verte por cima da que já está ali
                    let subir = (tentativa / 3) as f32 * 2.5 * r;
                    let jitter = Vec3::new(
                        self.rng.range_f32(-3.0 * r, 3.0 * r),
                        subir + self.rng.range_f32(0.0, 2.0 * r),
                        if self.dim == Dim::D2 {
                            0.0
                        } else {
                            self.rng.range_f32(-3.0 * r, 3.0 * r)
                        },
                    );
                    let p = ns.pos + jitter;
                    let ocupado = sim.neighbors_within(p, r + 0.35).into_iter().any(|j| {
                        let k = j as usize;
                        sim.particles.pos[k].distance(p) < (sim.particles.radius[k] + r) * 0.9
                    }) || (longe.iter())
                        .any(|(x, raio)| x.distance(p) < (raio + r) * 0.9);
                    if !ocupado {
                        livre = Some(p);
                        break;
                    }
                }
                let Some(pos) = livre else {
                    acc = acc.min(guardado_max);
                    break;
                };
                acc -= 1.0;
                let desc = ParticleDesc {
                    pos,
                    vel: ns.velocidade,
                    radius: r,
                    material: ns.material,
                    temperature: ar.temperatura,
                    moisture: 1.0,
                    phase: if fase == Phase::Solid {
                        Phase::Liquid
                    } else {
                        fase
                    },
                    ..ParticleDesc::default()
                };
                sim.spawn_particle(desc);
                self.agua_viva_cache += 1;
                self.stats.nascente_criadas += 1;
            }
            self.nascentes[k].acumulado = acc;
        }
    }

    fn fire_ignitions(&mut self, sim: &mut Sim) {
        for k in 0..self.ignicoes.len() {
            if self.ignicoes[k].disparada || self.tempo_sim < self.ignicoes[k].instante as f64 {
                continue;
            }
            let ig = self.ignicoes[k].clone();
            let r2 = ig.raio * ig.raio;
            let mut quantas = 0;
            for i in 0..sim.particles.len() as u32 {
                let k2 = i as usize;
                if sim.particles.is_alive(i) && sim.particles.pos[k2].distance_squared(ig.pos) <= r2
                {
                    let t = &mut sim.particles.temperature[k2];
                    *t = t.max(ig.temperatura);
                    quantas += 1;
                }
            }
            self.ignicoes[k].disparada = true;
            self.eventos.push(ClimateEvent::Ignicao {
                fonte: ig.id.clone(),
                pos: ig.pos,
                particulas: quantas,
            });
        }
    }

    /// As células com a geometria da grade.
    fn grade(&self) -> GradeClima<'_> {
        GradeClima {
            origem: self.origem,
            celula: self.cell_size(),
            nx: self.nx,
            nz: self.nz,
            dim: self.dim,
            celulas: &self.celulas,
        }
    }

    /// Clima num ponto (interpolado entre as células).
    pub fn sample(&self, p: Vec3) -> ClimateSample {
        self.grade().sample(p)
    }

    /// Média do clima numa região (células cujo centro cai na caixa; sem nenhuma, o centro).
    pub fn region_average(&self, regiao: &Aabb) -> ClimateSample {
        let d2 = self.dim == Dim::D2;
        self.grade()
            .media(|p| {
                p.x >= regiao.min.x
                    && p.x <= regiao.max.x
                    && (d2 || (p.y >= regiao.min.z && p.y <= regiao.max.z))
            })
            .unwrap_or_else(|| self.sample(regiao.center()))
    }

    /// Hash estável do estado do clima.
    pub fn state_hash(&self) -> u64 {
        let mut h = blake3::Hasher::new();
        for c in &self.celulas {
            for v in [
                c.temperatura,
                c.vapor,
                c.agua_nuvem,
                c.precipitacao,
                c.vento.x,
                c.vento.z,
            ] {
                h.update(&v.to_bits().to_le_bytes());
            }
        }
        for n in &self.nuvens {
            for v in [n.agua, n.centro.x, n.centro.y, n.acumulado] {
                h.update(&v.to_bits().to_le_bytes());
            }
        }
        h.update(&postcard::to_allocvec(&self.rng).unwrap_or_default());
        let b = h.finalize();
        let b = b.as_bytes();
        u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
    }
}

/// Gotas inteiras de `acc` que devem voltar para o céu: todas quando não cabe mais água viva; com
/// só o limite por passo no caminho, as que passam de quatro passos de espera (as outras caem nos
/// próximos).
fn sobra_de_gotas(acc: f32, cheio: bool, max_passo: u32) -> f32 {
    if cheio {
        acc.floor()
    } else {
        (acc.floor() - 4.0 * max_passo as f32).max(0.0)
    }
}

/// Células do clima com a geometria da grade: a mesma amostragem serve ao mundo e ao quadro
/// publicado.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GradeClima<'a> {
    pub(crate) origem: Vec2,
    pub(crate) celula: f32,
    pub(crate) nx: u32,
    pub(crate) nz: u32,
    pub(crate) dim: Dim,
    pub(crate) celulas: &'a [ClimateCell],
}

impl GradeClima<'_> {
    pub(crate) fn sample(&self, p: Vec3) -> ClimateSample {
        let q = Vec2::new(p.x, p.z);
        let temperatura = self.bilinear_by(q, |c| c.temperatura);
        let vapor = self.bilinear_by(q, |c| c.vapor);
        ClimateSample {
            temperatura,
            umidade_relativa: (vapor / saturation_vapor(temperatura)).clamp(0.0, 1.0),
            precipitacao: self.celula_em(p.x, p.z).map_or(0.0, |c| c.precipitacao),
            vento: Vec3::new(
                self.bilinear_by(q, |c| c.vento.x),
                0.0,
                self.bilinear_by(q, |c| c.vento.z),
            ),
            pressao: self.bilinear_by(q, |c| c.pressao),
            nuvens: self.bilinear_by(q, |c| c.nuvens),
        }
    }

    fn celula_em(&self, x: f32, z: f32) -> Option<&ClimateCell> {
        let ix = ((x - self.origem.x) / self.celula).floor();
        let iz = if self.dim == Dim::D2 {
            0.0
        } else {
            ((z - self.origem.y) / self.celula).floor()
        };
        if ix < 0.0 || iz < 0.0 || ix >= self.nx as f32 || iz >= self.nz as f32 {
            return None;
        }
        self.celulas
            .get(iz as usize * self.nx as usize + ix as usize)
    }

    /// Interpolação bilinear de um campo das células, lido direto delas (sem copiar o campo).
    fn bilinear_by(&self, p: Vec2, campo: impl Fn(&ClimateCell) -> f32) -> f32 {
        let c = self.celula;
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        let fx = (p.x - self.origem.x) / c - 0.5;
        let fz = if self.dim == Dim::D2 {
            0.0
        } else {
            (p.y - self.origem.y) / c - 0.5
        };
        let ix = fx.floor() as i64;
        let iz = fz.floor() as i64;
        let tx = (fx - ix as f32).clamp(0.0, 1.0);
        let tz = (fz - iz as f32).clamp(0.0, 1.0);
        let at = |x: i64, z: i64| {
            campo(&self.celulas[(z.clamp(0, nz - 1) * nx + x.clamp(0, nx - 1)) as usize])
        };
        let a = at(ix, iz) + (at(ix + 1, iz) - at(ix, iz)) * tx;
        let b = at(ix, iz + 1) + (at(ix + 1, iz + 1) - at(ix, iz + 1)) * tx;
        a + (b - a) * tz
    }

    /// Média das células cujo centro passa no filtro; `None` se nenhuma passa.
    pub(crate) fn media(&self, dentro: impl Fn(Vec2) -> bool) -> Option<ClimateSample> {
        let mut soma = ClimateSample::default();
        let mut n = 0.0f32;
        for (i, c) in self.celulas.iter().enumerate() {
            let (ix, iz) = (i % self.nx as usize, i / self.nx as usize);
            let centro = self.origem
                + Vec2::new(
                    (ix as f32 + 0.5) * self.celula,
                    (iz as f32 + 0.5) * self.celula,
                );
            if !dentro(centro) {
                continue;
            }
            soma.temperatura += c.temperatura;
            soma.umidade_relativa += c.relative_humidity().clamp(0.0, 1.0);
            soma.precipitacao += c.precipitacao;
            soma.vento += c.vento;
            soma.pressao += c.pressao;
            soma.nuvens += c.nuvens;
            n += 1.0;
        }
        (n > 0.0).then(|| ClimateSample {
            temperatura: soma.temperatura / n,
            umidade_relativa: soma.umidade_relativa / n,
            precipitacao: soma.precipitacao / n,
            vento: soma.vento / n,
            pressao: soma.pressao / n,
            nuvens: soma.nuvens / n,
        })
    }
}
