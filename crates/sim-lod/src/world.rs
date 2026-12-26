//! Evolução agregada: todas as regiões no nível agregado avançam por regras estatísticas com
//! passo grande e estável (dias a anos): chuva, neve e degelo, evaporação, água escoando para
//! vizinhas mais baixas (enchentes), crescimento da biomassa com temperatura, umidade e
//! estação (rebrota depois do fogo e colonização de terra firme nua), fogo que se espalha por
//! biomassa seca a favor do vento e apaga com chuva, população logística com comida =
//! biomassa, erosão e deposição (séculos) e relaxamento térmico para o clima. Tudo determinístico (`BTreeMap`, `DetRng` por região e passo) e com
//! fluxos externos contabilizados em [`Fluxes`] para conferir a conservação.

use crate::classes::MaterialClasses;
use crate::region::{RegionCoord, RegionGrid};
use crate::summary::{
    Ledger, MaterialAggregate, PopulationGroup, RegionSummary, WATER_MASS_FRACTION, moisture_index,
};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, Phase, Vec3};
use std::collections::BTreeMap;

/// Segundos num dia.
pub const DAY_S: f64 = 86_400.0;
/// Segundos num ano (365,25 dias).
pub const YEAR_S: f64 = 365.25 * DAY_S;

/// Chance por ano de sementes (vento, bichos) chegarem a uma região de terra firme sem
/// biomassa nenhuma com clima de crescimento. Sem isso, o crescimento logístico parte de zero e
/// uma região nua (terreno só de colisor, rocha, areia) nunca ganha vegetação — e a população
/// dela morre de fome. Em passos curtos (jogo normal, 1 s) a chance é desprezível; nas eras
/// (passos de dias) a colonização leva poucos anos.
pub const COLONIZATION_PER_YEAR: f64 = 0.5;
/// Lâmina d'água acima da qual a região não é terra firme (não é colonizada), m.
pub const COLONIZATION_MAX_WATER_DEPTH_M: f64 = 0.5;
/// Fração da capacidade de biomassa semeada na rebrota (depois do fogo) e na colonização.
pub const SEED_FRACTION: f64 = 1e-3;

/// Clima de uma região num instante (entrada fornecida pelo `world`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionClimate {
    /// Temperatura do ar, °C.
    pub air_temperature: f32,
    /// Umidade relativa do ar, 0..1.
    pub humidity: f32,
    /// Precipitação, mm/dia (1 mm em 1 m² = 1 kg).
    pub precipitation_mm_day: f32,
    /// Vento, m/s.
    pub wind: Vec3,
    /// Fator de estação para o crescimento (0 = inverno parado, 1 = primavera/verão).
    pub growth_season: f32,
    /// Raios por ano capazes de acender fogo em vegetação seca.
    pub lightning_per_year: f32,
}

impl Default for RegionClimate {
    fn default() -> Self {
        Self {
            air_temperature: 18.0,
            humidity: 0.6,
            precipitation_mm_day: 2.5,
            wind: Vec3::ZERO,
            growth_season: 1.0,
            lightning_per_year: 0.05,
        }
    }
}

/// Fonte de clima por região e tempo.
pub trait ClimateSource {
    /// Clima da região no tempo `time_s`.
    fn climate(&self, coord: RegionCoord, time_s: f64) -> RegionClimate;
}

/// Clima igual em todo lugar e sempre.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ConstantClimate(pub RegionClimate);

impl ClimateSource for ConstantClimate {
    fn climate(&self, _: RegionCoord, _: f64) -> RegionClimate {
        self.0
    }
}

/// Clima dado por uma função `(coord, tempo) -> clima`.
#[derive(Clone, Copy, Debug)]
pub struct ClimateFn<F>(pub F);

impl<F: Fn(RegionCoord, f64) -> RegionClimate> ClimateSource for ClimateFn<F> {
    fn climate(&self, coord: RegionCoord, time_s: f64) -> RegionClimate {
        (self.0)(coord, time_s)
    }
}

/// Parâmetros de uma espécie na população agregada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeciesParams {
    /// Taxa de crescimento logístico, 1/ano.
    pub growth_per_year: f64,
    /// Comida consumida por indivíduo, kg de biomassa/ano (vira gás da respiração).
    pub food_kg_per_year: f64,
    /// Biomassa necessária por indivíduo na região (capacidade = biomassa / isto), kg.
    pub biomass_per_individual: f64,
    /// Massa de um indivíduo, kg.
    pub mass_per_individual: f64,
    /// Calor específico do corpo, J/(kg·K).
    pub specific_heat: f64,
    /// Temperatura corporal, °C.
    pub body_temperature: f64,
}

impl Default for SpeciesParams {
    fn default() -> Self {
        Self {
            growth_per_year: 0.4,
            food_kg_per_year: 300.0,
            biomass_per_individual: 5_000.0,
            mass_per_individual: 60.0,
            specific_heat: 3500.0,
            body_temperature: 37.0,
        }
    }
}

/// Parâmetros da evolução agregada (valores críveis, não científicos).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AggregateParams {
    /// Maior subpasso interno, s (passos maiores são divididos).
    pub max_substep_s: f64,
    /// Fração da diferença de nível de água equalizada por dia entre vizinhas.
    pub flow_per_day: f64,
    /// Evaporação de água livre, mm/dia por °C (vezes 1 − umidade do ar).
    pub evaporation_mm_day_per_c: f64,
    /// Degelo, mm/dia por °C acima de zero (grau-dia).
    pub melt_mm_day_per_c: f64,
    /// Fração da água livre que infiltra no solo por dia (até a capacidade do solo).
    pub infiltration_per_day: f64,
    /// Transpiração máxima da vegetação densa, mm/dia (tira água do solo e da superfície).
    pub transpiration_mm_day: f64,
    /// Evaporação do solo úmido como fração da evaporação de água livre.
    pub soil_evaporation_factor: f64,
    /// Fração da água livre que sai do mapa por dia em regiões de borda (rios saindo),
    /// multiplicada pela fração de faces na borda.
    pub boundary_outflow_per_day: f64,
    /// Crescimento logístico da biomassa, 1/ano.
    pub biomass_growth_per_year: f64,
    /// Biomassa máxima com água à vontade, kg/m².
    pub biomass_capacity_kg_m2: f64,
    /// Temperatura ótima de crescimento, °C.
    pub growth_optimal_c: f64,
    /// Largura da faixa de temperatura de crescimento, °C.
    pub growth_range_c: f64,
    /// Umidade da biomassa (índice das partículas) abaixo da qual ela é "seca" para o fogo.
    pub dry_moisture: f64,
    /// Umidade da biomassa (índice) acima da qual não queima.
    pub wet_moisture: f64,
    /// Secura mínima (0..1) para o fogo pular para uma região vizinha.
    pub fire_spread_min_dryness: f64,
    /// Tempo de ajuste da umidade da biomassa ao clima, dias.
    pub moisture_relax_days: f64,
    /// Fração da biomassa sob a área em chamas queimada por dia.
    pub fire_burn_per_day: f64,
    /// Crescimento da área em chamas dentro da região, 1/dia.
    pub fire_growth_per_day: f64,
    /// Exposição ao fogo comunicada às vizinhas por dia (acende em 1).
    pub fire_spread_per_day: f64,
    /// Chuva acumulada que reduz o fogo a 1/e, mm.
    pub fire_quench_mm: f64,
    /// Biomassa mínima para sustentar fogo, kg/m².
    pub fire_min_fuel_kg_m2: f64,
    /// Fração da biomassa queimada que vira cinza.
    pub ash_fraction: f64,
    /// Fração do calor da combustão que fica na região (o resto sobe com a fumaça).
    pub fire_heat_retained: f64,
    /// Erosão por declive, m/ano por unidade de declividade.
    pub erosion_m_per_year: f64,
    /// Rastejo do solo (difusão da elevação), m²/ano.
    pub creep_m2_per_year: f64,
    /// Quanto a água escoando multiplica a erosão (por mm/dia equivalente escoado).
    pub runoff_erosion_factor: f64,
    /// Tempo de relaxamento da temperatura para o clima, dias.
    pub thermal_relax_days: f64,
    /// Espécies.
    pub species: BTreeMap<String, SpeciesParams>,
    /// Seed dos sorteios (raios).
    pub seed: u64,
}

impl Default for AggregateParams {
    fn default() -> Self {
        Self {
            max_substep_s: 7.0 * DAY_S,
            flow_per_day: 0.8,
            evaporation_mm_day_per_c: 0.15,
            melt_mm_day_per_c: 3.0,
            infiltration_per_day: 0.5,
            transpiration_mm_day: 3.0,
            soil_evaporation_factor: 0.4,
            boundary_outflow_per_day: 0.5,
            biomass_growth_per_year: 0.5,
            biomass_capacity_kg_m2: 15.0,
            growth_optimal_c: 22.0,
            growth_range_c: 14.0,
            dry_moisture: 0.15,
            wet_moisture: 0.40,
            fire_spread_min_dryness: 0.45,
            moisture_relax_days: 6.0,
            fire_burn_per_day: 0.25,
            fire_growth_per_day: 0.8,
            fire_spread_per_day: 0.4,
            fire_quench_mm: 25.0,
            fire_min_fuel_kg_m2: 0.3,
            ash_fraction: 0.03,
            fire_heat_retained: 0.05,
            erosion_m_per_year: 0.004,
            creep_m2_per_year: 0.8,
            runoff_erosion_factor: 0.2,
            thermal_relax_days: 3.0,
            species: BTreeMap::new(),
            seed: 1,
        }
    }
}

/// Propriedades de material usadas pelo agregado (vêm do registro).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialProps {
    /// Calor específico, J/(kg·K).
    pub specific_heat: f64,
    /// Densidade, kg/m³.
    pub density: f64,
    /// Poder calorífico, J/kg.
    pub heat_value: f64,
    /// Absorção de água (umidade máxima, índice 0..1).
    pub water_absorption: f64,
    /// Fase padrão.
    pub phase: Phase,
}

impl Default for MaterialProps {
    fn default() -> Self {
        Self {
            specific_heat: 1000.0,
            density: 1000.0,
            heat_value: 0.0,
            water_absorption: 0.0,
            phase: Phase::Solid,
        }
    }
}

/// Fluxos acumulados (externos e internos) da evolução agregada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fluxes {
    /// Chuva e neve que entraram, kg.
    pub precipitation_kg: f64,
    /// Água evaporada (livre e da biomassa), kg.
    pub evaporated_kg: f64,
    /// Biomassa criada pelo crescimento (do ar e do solo), kg.
    pub biomass_growth_kg: f64,
    /// Biomassa morta que virou solo (interno), kg.
    pub dieback_kg: f64,
    /// Massa queimada que virou gás e fumaça, kg.
    pub combustion_to_air_kg: f64,
    /// Comida respirada pela população, kg.
    pub respiration_kg: f64,
    /// Nascimentos (biomassa → população, interno), kg.
    pub births_kg: f64,
    /// Mortes (população → solo, interno), kg.
    pub deaths_kg: f64,
    /// Água movida entre regiões (interno), kg.
    pub water_flow_kg: f64,
    /// Água que saiu do mapa pelas bordas, kg.
    pub outflow_kg: f64,
    /// Sedimento movido entre regiões, m³.
    pub sediment_m3: f64,
    /// Calor liberado pela combustão, J.
    pub combustion_heat_j: f64,
    /// Calor trocado com o clima (positivo = entrou), J.
    pub heat_exchange_j: f64,
    /// Variação líquida de energia por fluxos externos, J.
    pub energy_net_j: f64,
    /// Incêndios iniciados por raio.
    pub lightning_fires: u64,
    /// Incêndios que pularam para regiões vizinhas.
    pub spread_fires: u64,
}

impl Fluxes {
    /// Variação líquida de massa esperada pelos fluxos externos, kg.
    pub fn mass_net(&self) -> f64 {
        self.precipitation_kg + self.biomass_growth_kg
            - self.evaporated_kg
            - self.combustion_to_air_kg
            - self.respiration_kg
            - self.outflow_kg
    }
}

/// Mundo agregado: regiões resumidas avançando juntas.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AggregateWorld {
    /// Grade de regiões.
    pub grid: RegionGrid,
    /// Regiões agregadas na memória.
    pub regions: BTreeMap<RegionCoord, RegionSummary>,
    /// Parâmetros.
    pub params: AggregateParams,
    /// Classes de material.
    pub classes: MaterialClasses,
    /// Propriedades por material.
    pub props: BTreeMap<String, MaterialProps>,
    /// Tempo simulado, s.
    pub time_s: f64,
    /// Fluxos acumulados.
    pub fluxes: Fluxes,
    /// Passos internos dados.
    pub steps: u64,
}

fn logistic(b: f64, k: f64, r: f64, t: f64) -> f64 {
    if b <= 0.0 {
        return 0.0;
    }
    if k <= 0.0 {
        return b * (-r.abs() * t).exp();
    }
    k / (1.0 + ((k - b) / b) * (-r * t).exp())
}

fn mix(c: RegionCoord, step: u64, seed: u64) -> u64 {
    let mut h = seed ^ 0x5851_F42D_4C95_7F2D;
    for v in [
        c.x as i64 as u64,
        c.y as i64 as u64,
        c.z as i64 as u64,
        step,
    ] {
        h ^= v.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h = h.rotate_left(27).wrapping_mul(0x94D0_49BB_1331_11EB);
    }
    h
}

/// Contexto imutável de um passo local.
struct Local<'a> {
    params: &'a AggregateParams,
    props: &'a BTreeMap<String, MaterialProps>,
    classes: &'a MaterialClasses,
}

impl Local<'_> {
    fn prop(&self, name: &str) -> MaterialProps {
        self.props.get(name).copied().unwrap_or_default()
    }

    fn entry<'s>(&self, s: &'s mut RegionSummary, name: &str) -> &'s mut MaterialAggregate {
        let p = self.prop(name);
        let r = 0.05f64;
        let pm = p.density * 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
        s.material_entry(name, p.specific_heat, p.phase, r, pm)
    }

    /// Umidade média da biomassa (índice das partículas).
    fn biomass_moisture(&self, s: &RegionSummary) -> f64 {
        let mut w = 0.0;
        let mut m = 0.0;
        for b in &self.classes.biomass {
            if let Some(a) = s.materials.get(b) {
                w += a.water;
                m += a.mass;
            }
        }
        moisture_index(w, m)
    }

    /// Secura do combustível (1 = seco, 0 = encharcado).
    fn dryness(&self, s: &RegionSummary) -> f64 {
        let p = self.params;
        let m = self.biomass_moisture(s);
        (1.0 - (m - p.dry_moisture) / (p.wet_moisture - p.dry_moisture).max(1e-6)).clamp(0.0, 1.0)
    }

    fn biomass(&self, s: &RegionSummary) -> f64 {
        self.classes
            .biomass
            .iter()
            .filter_map(|b| s.materials.get(b))
            .map(|a| a.mass)
            .sum()
    }

    /// Tira `amount` kg da biomassa, proporcional à massa de cada material. Devolve
    /// (massa, energia, água, massa seca × poder calorífico).
    fn take_biomass(&self, s: &mut RegionSummary, amount: f64) -> (f64, f64, f64, f64) {
        let total = self.biomass(s);
        if total <= 0.0 || amount <= 0.0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let f = (amount / total).min(1.0);
        let mut out = (0.0, 0.0, 0.0, 0.0);
        for b in &self.classes.biomass {
            let hv = self.prop(b).heat_value;
            if let Some(a) = s.materials.get_mut(b) {
                let (m, e, w) = a.take(a.mass * f);
                out.0 += m;
                out.1 += e;
                out.2 += w;
                out.3 += (m - w).max(0.0) * hv;
            }
        }
        out
    }

    /// Soma calor à região, repartido pela capacidade térmica dos materiais.
    fn add_heat(&self, s: &mut RegionSummary, q: f64) {
        let cap: f64 = s.materials.values().map(|a| a.mass * a.specific_heat).sum();
        if cap <= 0.0 {
            return;
        }
        for a in s.materials.values_mut() {
            a.thermal_energy += q * a.mass * a.specific_heat / cap;
        }
    }

    /// Passo local de uma região (sem vizinhas).
    fn step(
        &self,
        s: &mut RegionSummary,
        clim: &RegionClimate,
        h: f64,
        fl: &mut Fluxes,
        rng: &mut DetRng,
    ) {
        let p = self.params;
        let cl = self.classes;
        let days = h / DAY_S;
        let years = h / YEAR_S;
        let area = s.area_m2.max(1e-9);
        let t_air = clim.air_temperature as f64;
        // 1) precipitação (neve abaixo de 0 °C)
        let pk = clim.precipitation_mm_day.max(0.0) as f64 * days * area;
        if pk > 0.0 {
            let mat = if t_air < 0.0 { &cl.snow } else { &cl.water };
            let c = self.prop(mat).specific_heat;
            self.entry(s, mat).add(pk, t_air);
            fl.precipitation_kg += pk;
            fl.energy_net_j += pk * c * t_air;
        }
        // 2) degelo e congelamento
        if t_air > 0.0 {
            for f in &cl.frozen_water {
                let avail = s.material_mass(f);
                let melt = (p.melt_mm_day_per_c * t_air * days * area).min(avail);
                if melt > 0.0 {
                    let (m, e, w) = s
                        .materials
                        .get_mut(f)
                        .map(|a| a.take(melt))
                        .unwrap_or_default();
                    self.entry(s, &cl.water).add_with_energy(m, e, w);
                }
            }
        } else if t_air < -2.0 {
            let avail = s.material_mass(&cl.water);
            let frac = (1.0 - (-days / 10.0).exp()) * (-t_air / 10.0).min(1.0);
            let freeze = avail * frac;
            if freeze > 0.0
                && let Some(ice) = cl.frozen_water.first()
            {
                let (m, e, w) = s
                    .materials
                    .get_mut(&cl.water)
                    .map(|a| a.take(freeze))
                    .unwrap_or_default();
                self.entry(s, ice).add_with_energy(m, e, w);
            }
        }
        // 3) infiltração: água livre entra no solo até a capacidade de absorção
        let soil = cl.soil.as_str();
        let soil_cap = s
            .materials
            .get(soil)
            .map(|a| a.mass * self.prop(soil).water_absorption * WATER_MASS_FRACTION)
            .unwrap_or(0.0);
        let free = s.material_mass(&cl.water);
        if soil_cap > 0.0 && free > 0.0 {
            let room = (soil_cap - s.materials.get(soil).map(|a| a.water).unwrap_or(0.0)).max(0.0);
            let inf = room.min(free * (1.0 - (-p.infiltration_per_day * days).exp()));
            if inf > 0.0 {
                let (m, e, _) = s
                    .materials
                    .get_mut(&cl.water)
                    .map(|a| a.take(inf))
                    .unwrap_or_default();
                if let Some(a) = s.materials.get_mut(soil) {
                    a.add_with_energy(m, e, m);
                }
            }
        }
        // 4) evaporação da água livre e do solo; transpiração da vegetação
        let evap_mm = (p.evaporation_mm_day_per_c * t_air).max(0.0)
            * (1.0 - clim.humidity as f64).clamp(0.0, 1.0)
            * days;
        if evap_mm > 0.0
            && let Some(a) = s.materials.get_mut(&cl.water)
        {
            let (m, e, _) = a.take(evap_mm * area);
            fl.evaporated_kg += m;
            fl.energy_net_j -= e;
        }
        let temp_f = (-((t_air - p.growth_optimal_c) / p.growth_range_c.max(1e-6)).powi(2)).exp();
        let bio_m2 = self.biomass(s) / area;
        let et_mm = p.transpiration_mm_day
            * (bio_m2 / 8.0).min(1.0)
            * clim.growth_season.max(0.0) as f64
            * temp_f
            * days
            + evap_mm * p.soil_evaporation_factor;
        if et_mm > 0.0 {
            let mut want = et_mm * area;
            if let Some(a) = s.materials.get_mut(soil)
                && a.water > 0.0
            {
                let d = want.min(a.water);
                let e = a.thermal_energy * d / a.mass.max(1e-12);
                a.mass -= d;
                a.water -= d;
                a.thermal_energy -= e;
                fl.evaporated_kg += d;
                fl.energy_net_j -= e;
                want -= d;
            }
            if want > 0.0
                && bio_m2 > 0.0
                && let Some(a) = s.materials.get_mut(&cl.water)
            {
                let (m, e, _) = a.take(want * 0.5);
                fl.evaporated_kg += m;
                fl.energy_net_j -= e;
            }
        }
        // 5) umidade da biomassa segue o clima (no índice das partículas; puxa água livre ou
        //    evapora)
        let target = (0.10
            + 0.40 * clim.humidity as f64
            + (clim.precipitation_mm_day as f64 / 15.0).min(0.3))
        .clamp(0.02, 0.95);
        let tf = target * WATER_MASS_FRACTION;
        let k = 1.0 - (-days / p.moisture_relax_days.max(1e-6)).exp();
        for b in &cl.biomass {
            let Some(a) = s.materials.get(b) else {
                continue;
            };
            if a.mass <= 0.0 {
                continue;
            }
            let dry = (a.mass - a.water).max(0.0);
            let wt = tf * dry / (1.0 - tf);
            let delta = (wt - a.water) * k;
            if delta > 0.0 {
                let (m, e, _) = s
                    .materials
                    .get_mut(&cl.water)
                    .map(|w| w.take(delta))
                    .unwrap_or_default();
                if let Some(a) = s.materials.get_mut(b) {
                    a.add_with_energy(m, e, m);
                }
            } else if delta < 0.0
                && let Some(a) = s.materials.get_mut(b)
            {
                let d = (-delta).min(a.water);
                let e = a.thermal_energy * d / a.mass;
                a.mass -= d;
                a.water -= d;
                a.thermal_energy -= e;
                fl.evaporated_kg += d;
                fl.energy_net_j -= e;
            }
        }
        // 6) crescimento da biomassa
        let bio = self.biomass(s);
        let soil_water = s.material_mass(&cl.water) / area
            + s.materials
                .iter()
                .filter(|(n, _)| !cl.is_biomass(n))
                .map(|(_, a)| a.water)
                .sum::<f64>()
                / area;
        let water_f =
            ((soil_water + 8.0 * clim.precipitation_mm_day as f64) / 30.0).clamp(0.0, 1.0);
        let r = p.biomass_growth_per_year * temp_f * clim.growth_season.max(0.0) as f64 * water_f;
        let kcap = p.biomass_capacity_kg_m2 * area * (0.25 + 0.75 * water_f);
        let mut grown_from = bio;
        if bio <= 0.0 && r > 0.0 && kcap > 0.0 {
            // rebrota de sementes e raízes depois do fogo; em terra firme nua (o chão passa pela
            // região e a água é rasa), sementes trazidas pelo vento e pelos bichos colonizam a
            // região por sorteio (só em região sem biomassa, que não tem combustível para raio:
            // os sorteios de fogo das regiões com vegetação não mudam)
            let rebrota = s.burned_total_kg > 0.0;
            let chao = s.elevation_mean >= s.bounds.min.y as f64
                && s.elevation_mean < s.bounds.max.y as f64;
            let coloniza = !rebrota
                && chao
                && s.water_depth_m < COLONIZATION_MAX_WATER_DEPTH_M
                && rng.next_f64() < COLONIZATION_PER_YEAR * years;
            if rebrota || coloniza {
                grown_from = SEED_FRACTION * kcap;
                let c = self.prop(&cl.growth_material).specific_heat;
                self.entry(s, &cl.growth_material).add(grown_from, t_air);
                fl.biomass_growth_kg += grown_from;
                fl.energy_net_j += grown_from * c * t_air;
            }
        }
        let new_bio = logistic(grown_from, kcap, r, years);
        let db = new_bio - grown_from;
        if db > 0.0 {
            let total = self.biomass(s).max(1e-12);
            let shares: Vec<(String, f64)> = cl
                .biomass
                .iter()
                .map(|b| (b.clone(), s.material_mass(b) / total))
                .filter(|x| x.1 > 0.0)
                .collect();
            for (b, f) in shares {
                let m = db * f;
                let c = self.prop(&b).specific_heat;
                let moist = s.materials.get(&b).map(|a| a.moisture()).unwrap_or(0.0);
                if let Some(a) = s.materials.get_mut(&b) {
                    a.add(m, t_air);
                    a.water += m * moist;
                }
                fl.biomass_growth_kg += m;
                fl.energy_net_j += m * c * t_air;
            }
        } else if db < 0.0 {
            let (m, e, w, _) = self.take_biomass(s, -db);
            self.entry(s, &cl.soil).add_with_energy(m, e, w);
            fl.dieback_kg += m;
        }
        // 7) fogo local
        let bio = self.biomass(s);
        let dryness = self.dryness(s);
        let fuel_ok = bio / area >= p.fire_min_fuel_kg_m2;
        if s.burning_fraction <= 0.0 && fuel_ok && dryness > 0.5 {
            let chance = clim.lightning_per_year.max(0.0) as f64 * years * dryness;
            if rng.next_f64() < chance {
                s.burning_fraction = 0.02;
                fl.lightning_fires += 1;
            }
        }
        if s.burning_fraction > 0.0 {
            let rain = clim.precipitation_mm_day.max(0.0) as f64 * days;
            let mut bf = s.burning_fraction * (-rain / p.fire_quench_mm.max(1e-6)).exp();
            if !fuel_ok || dryness <= 0.05 {
                bf *= (-2.0 * days).exp();
            } else {
                let g = p.fire_growth_per_day * dryness * days;
                bf = bf / (bf + (1.0 - bf) * (-g).exp());
            }
            let frac = (1.0 - (-p.fire_burn_per_day * bf * days).exp()) * (0.3 + 0.7 * dryness);
            let (m, e, w, q) = self.take_biomass(s, bio * frac);
            if m > 0.0 {
                let ash = p.ash_fraction * (m - w).max(0.0);
                let e_ash = if m > 0.0 { e * ash / m } else { 0.0 };
                self.entry(s, &cl.ash).add_with_energy(ash, e_ash, 0.0);
                fl.evaporated_kg += w;
                fl.combustion_to_air_kg += m - w - ash;
                fl.energy_net_j -= e - e_ash;
                let kept = q * p.fire_heat_retained;
                self.add_heat(s, kept);
                fl.combustion_heat_j += q;
                fl.energy_net_j += kept;
                s.burned_total_kg += m;
            }
            // queimou tudo: a frente acaba
            if self.biomass(s) / area < p.fire_min_fuel_kg_m2 * 0.5 {
                bf *= 0.5;
            }
            s.burning_fraction = if bf < 1e-4 { 0.0 } else { bf.min(1.0) };
        }
        // 8) população logística (comida = biomassa)
        let species: Vec<String> = s.population.keys().cloned().collect();
        for sp in species {
            let sp_p = p.species.get(&sp).cloned().unwrap_or_default();
            let Some(g) = s.population.get(&sp).cloned() else {
                continue;
            };
            let bio = self.biomass(s);
            // comida respirada
            let eat = (sp_p.food_kg_per_year * g.count * years).min(bio * 0.5);
            if eat > 0.0 {
                let (m, e, _, _) = self.take_biomass(s, eat);
                fl.respiration_kg += m;
                fl.energy_net_j -= e;
            }
            let bio = self.biomass(s);
            let kn = bio / sp_p.biomass_per_individual.max(1e-6);
            let n1 = logistic(g.count, kn, sp_p.growth_per_year, years);
            let mut g2 = g.clone();
            let mi = if g.mass_per_individual > 0.0 {
                g.mass_per_individual
            } else {
                sp_p.mass_per_individual
            };
            if n1 > g.count {
                let want = (n1 - g.count) * mi;
                let (m, e, _, _) = self.take_biomass(s, want.min(bio * 0.5));
                let born = m / mi;
                let newborn = PopulationGroup {
                    count: born,
                    mass_per_individual: mi,
                    specific_heat: sp_p.specific_heat,
                    temperature: sp_p.body_temperature,
                };
                fl.energy_net_j += newborn.energy() - e;
                fl.births_kg += m;
                g2.merge(&newborn);
            } else if n1 < g.count {
                let dead = g.count - n1;
                let dm = dead * mi;
                let e_body = dm * g.specific_heat * g.temperature;
                let c_soil = self.prop(&cl.soil).specific_heat;
                self.entry(s, &cl.soil).add(dm, g.temperature);
                fl.energy_net_j += dm * c_soil * g.temperature - e_body;
                fl.deaths_kg += dm;
                g2.count = n1;
            }
            s.population.insert(sp, g2);
        }
        // 9) temperatura relaxa para o clima
        let k = 1.0 - (-days / p.thermal_relax_days.max(1e-6)).exp();
        for a in s.materials.values_mut() {
            if a.mass <= 0.0 {
                continue;
            }
            let target = a.mass * a.specific_heat * t_air;
            let de = (target - a.thermal_energy) * k;
            a.thermal_energy += de;
            fl.heat_exchange_j += de;
            fl.energy_net_j += de;
        }
        // energia cinética agregada se dissipa em calor
        if s.kinetic_energy > 0.0 {
            let ke = s.kinetic_energy;
            s.kinetic_energy = 0.0;
            self.add_heat(s, ke);
        }
        s.materials.retain(|_, a| a.mass > 0.0);
    }
}

impl AggregateWorld {
    /// Mundo agregado vazio com as propriedades dos materiais do registro.
    pub fn new(grid: RegionGrid, registry: &MaterialRegistry) -> Self {
        let mut props = BTreeMap::new();
        for d in registry.defs() {
            props.insert(
                d.name.clone(),
                MaterialProps {
                    specific_heat: d.physics.specific_heat.max(1.0) as f64,
                    density: d.physics.density.max(1e-6) as f64,
                    heat_value: d.physics.heat_value.max(0.0) as f64,
                    water_absorption: d.physics.water_absorption.clamp(0.0, 1.0) as f64,
                    phase: d.physics.default_phase,
                },
            );
        }
        Self {
            grid,
            regions: BTreeMap::new(),
            params: AggregateParams::default(),
            classes: MaterialClasses::default(),
            props,
            time_s: 0.0,
            fluxes: Fluxes::default(),
            steps: 0,
        }
    }

    /// Insere (ou substitui) uma região agregada.
    pub fn insert(&mut self, mut s: RegionSummary) {
        s.refresh_stats(&self.classes);
        self.regions.insert(s.coord, s);
    }

    /// Tira uma região do agregado.
    pub fn remove(&mut self, c: RegionCoord) -> Option<RegionSummary> {
        self.regions.remove(&c)
    }

    /// Região agregada.
    pub fn get(&self, c: RegionCoord) -> Option<&RegionSummary> {
        self.regions.get(&c)
    }

    /// Região agregada (mutável).
    pub fn get_mut(&mut self, c: RegionCoord) -> Option<&mut RegionSummary> {
        self.regions.get_mut(&c)
    }

    /// Contabilidade somada de todas as regiões na memória.
    pub fn totals(&self) -> Ledger {
        let mut l = Ledger::default();
        for s in self.regions.values() {
            l.add(&Ledger::of_summary(s));
        }
        l
    }

    /// Volume de terreno Σ elevação × área (conservado pela erosão/deposição), m³.
    pub fn elevation_volume(&self) -> f64 {
        self.regions
            .values()
            .map(|s| s.elevation_mean * s.area_m2)
            .sum()
    }

    fn local(&self) -> Local<'_> {
        Local {
            params: &self.params,
            props: &self.props,
            classes: &self.classes,
        }
    }

    /// Avança todas as regiões agregadas por `dt_s` segundos (dividido em subpassos de no
    /// máximo `params.max_substep_s`).
    pub fn advance(&mut self, dt_s: f64, climate: &dyn ClimateSource) {
        let mut left = dt_s.max(0.0);
        while left > 1e-9 {
            let h = left.min(self.params.max_substep_s.max(1.0));
            self.step(h, climate);
            left -= h;
        }
    }

    /// Avança uma região isolada (fora da memória enquanto o mundo andou) até o tempo do
    /// mundo, só com os processos locais.
    pub fn catch_up(&mut self, s: &mut RegionSummary, climate: &dyn ClimateSource) {
        let mut fl = std::mem::take(&mut self.fluxes);
        {
            let local = self.local();
            let mut step = 0u64;
            while s.time_s + 1e-6 < self.time_s {
                let h = (self.time_s - s.time_s).min(self.params.max_substep_s.max(1.0));
                let clim = climate.climate(s.coord, s.time_s);
                let mut rng = DetRng::new(mix(s.coord, step ^ 0xC47C, self.params.seed));
                local.step(s, &clim, h, &mut fl, &mut rng);
                s.time_s += h;
                step += 1;
            }
            s.refresh_stats(&self.classes);
        }
        self.fluxes = fl;
    }

    /// Um subpasso de `h` segundos.
    fn step(&mut self, h: f64, climate: &dyn ClimateSource) {
        let days = h / DAY_S;
        let years = h / YEAR_S;
        // regiões num vetor ordenado (acesso por índice nas trocas entre vizinhas)
        let mut list: Vec<(RegionCoord, RegionSummary)> =
            std::mem::take(&mut self.regions).into_iter().collect();
        let n = list.len();
        let index: BTreeMap<RegionCoord, usize> =
            list.iter().enumerate().map(|(i, (c, _))| (*c, i)).collect();
        let climates: Vec<RegionClimate> = list
            .iter()
            .map(|(c, _)| climate.climate(*c, self.time_s))
            .collect();
        let mut fl = std::mem::take(&mut self.fluxes);
        {
            let local = self.local();
            for (k, (c, s)) in list.iter_mut().enumerate() {
                let mut rng = DetRng::new(mix(*c, self.steps, self.params.seed));
                local.step(s, &climates[k], h, &mut fl, &mut rng);
            }
            // pares de vizinhas (cada par uma vez, em ordem) e faces na borda do mapa
            let deg = self.grid.max_neighbors() as f64;
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            let mut missing = vec![0usize; n];
            for (a, (c, _)) in list.iter().enumerate() {
                for nb in self.grid.neighbors(*c) {
                    match index.get(&nb) {
                        Some(&b) if nb > *c => pairs.push((a, b)),
                        Some(_) => {}
                        None => missing[a] += 1,
                    }
                }
            }
            let water = self.classes.water.as_str();
            // água escoa para a vizinha de nível mais baixo; sub-iterações diárias para o
            // escoamento acompanhar o passo grande (Jacobi limitado: estável e monótono)
            let iters = (days.ceil() as usize).clamp(1, 16);
            let sub_days = days / iters as f64;
            let kflow = 1.0 - (-self.params.flow_per_day * sub_days).exp();
            let kout = 1.0 - (-self.params.boundary_outflow_per_day * sub_days).exp();
            let mut runoff = vec![0.0f64; n];
            let mut moves: Vec<(usize, usize, f64)> = Vec::with_capacity(pairs.len());
            for _ in 0..iters {
                let level: Vec<f64> = list
                    .iter()
                    .map(|(_, s)| {
                        s.elevation_mean + s.material_mass(water) / 1000.0 / s.area_m2.max(1e-9)
                    })
                    .collect();
                moves.clear();
                for &(a, b) in &pairs {
                    let (hi, lo, d) = if level[a] > level[b] {
                        (a, b, level[a] - level[b])
                    } else {
                        (b, a, level[b] - level[a])
                    };
                    if d <= 1e-9 {
                        continue;
                    }
                    let amin = list[a].1.area_m2.min(list[b].1.area_m2);
                    let kg = d * amin * 1000.0 / (2.0 * deg) * kflow;
                    if kg > 0.0 {
                        moves.push((hi, lo, kg));
                    }
                }
                for &(hi, lo, kg) in &moves {
                    let taken = list[hi]
                        .1
                        .materials
                        .get_mut(water)
                        .map(|a| a.take(kg))
                        .unwrap_or_default();
                    if taken.0 <= 0.0 {
                        continue;
                    }
                    local
                        .entry(&mut list[lo].1, water)
                        .add_with_energy(taken.0, taken.1, taken.2);
                    fl.water_flow_kg += taken.0;
                    runoff[hi] += taken.0;
                }
                // rios saindo do mapa pelas bordas
                if kout > 0.0 {
                    for (k, (_, s)) in list.iter_mut().enumerate() {
                        if missing[k] == 0 {
                            continue;
                        }
                        if let Some(a) = s.materials.get_mut(water) {
                            let (m, e, _) = a.take(a.mass * kout * missing[k] as f64 / deg);
                            fl.outflow_kg += m;
                            fl.energy_net_j -= e;
                            runoff[k] += m;
                        }
                    }
                }
            }
            // erosão e deposição (declive + rastejo + escoamento)
            let size = self.grid.size as f64;
            for &(a, b) in &pairs {
                let (za, zb) = (list[a].1.elevation_mean, list[b].1.elevation_mean);
                let (hi, lo, dz) = if za > zb {
                    (a, b, za - zb)
                } else {
                    (b, a, zb - za)
                };
                if dz <= 1e-12 {
                    continue;
                }
                let (ahi, alo) = (list[hi].1.area_m2, list[lo].1.area_m2);
                let amin = ahi.min(alo);
                let slope = dz / size.max(1e-6);
                let run_mm_day = runoff[hi] / ahi.max(1e-9) / days.max(1e-9);
                let rate = self.params.erosion_m_per_year
                    * slope
                    * (1.0 + self.params.runoff_erosion_factor * run_mm_day)
                    + self.params.creep_m2_per_year * dz / (size * size).max(1e-6);
                let moved = (rate * years).min(dz * 0.5 / deg);
                list[hi].1.elevation_mean -= moved * amin / ahi;
                list[lo].1.elevation_mean += moved * amin / alo;
                fl.sediment_m3 += moved * amin;
            }
            // fogo pula para vizinhas (mais a favor do vento)
            let mut exposure = vec![0.0f64; n];
            for &(a, b) in &pairs {
                for (from, to) in [(a, b), (b, a)] {
                    let bf = list[from].1.burning_fraction;
                    if bf <= 0.0 {
                        continue;
                    }
                    let wind = climates[from].wind;
                    let dir = (self.grid.center(list[to].0) - self.grid.center(list[from].0))
                        .normalize_or_zero();
                    let wf = (1.0 + wind.dot(dir) as f64 / 4.0).clamp(0.15, 3.0);
                    exposure[to] += bf * self.params.fire_spread_per_day * days * wf;
                }
            }
            let decay = (-days / 10.0).exp();
            for (k, (_, s)) in list.iter_mut().enumerate() {
                if s.burning_fraction > 0.0 {
                    s.fire_exposure = 0.0;
                    continue;
                }
                s.fire_exposure = s.fire_exposure * decay + exposure[k];
                let dry = local.dryness(s);
                let fuel = local.biomass(s) / s.area_m2.max(1e-9);
                if s.fire_exposure >= 1.0
                    && dry > self.params.fire_spread_min_dryness
                    && fuel >= self.params.fire_min_fuel_kg_m2
                {
                    s.burning_fraction = 0.02;
                    s.fire_exposure = 0.0;
                    fl.spread_fires += 1;
                }
            }
            for (_, s) in list.iter_mut() {
                s.time_s = self.time_s + h;
                s.refresh_stats(&self.classes);
            }
        }
        self.regions = list.into_iter().collect();
        self.fluxes = fl;
        self.time_s += h;
        self.steps += 1;
    }

    /// Acende fogo numa região (fração da área em chamas).
    pub fn ignite(&mut self, c: RegionCoord, fraction: f64) {
        if let Some(s) = self.regions.get_mut(&c) {
            s.burning_fraction = fraction.clamp(0.0, 1.0);
            s.refresh_stats(&self.classes);
        }
    }

    /// Acrescenta água (enchente, nascente) a uma região na temperatura dada; conta como
    /// precipitação nos fluxos.
    pub fn add_water(&mut self, c: RegionCoord, kg: f64, temperature: f64) {
        let water = self.classes.water.clone();
        let p = self.props.get(&water).copied().unwrap_or_default();
        if let Some(s) = self.regions.get_mut(&c) {
            let r = 0.05f64;
            let pm = p.density * 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
            s.material_entry(&water, p.specific_heat, p.phase, r, pm)
                .add(kg, temperature);
            self.fluxes.precipitation_kg += kg;
            self.fluxes.energy_net_j += kg * p.specific_heat * temperature;
            s.refresh_stats(&self.classes);
        }
    }
}
