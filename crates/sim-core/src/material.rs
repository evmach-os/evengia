//! Parâmetros físicos de material vistos pelo solver.
//!
//! O crate `materials` é dono dos nomes, dos arquivos RON, das transições e dos materiais
//! compostos; ele produz uma [`MaterialTable`] indexada por [`MaterialId`] que o solver consulta.

use serde::{Deserialize, Serialize};

/// Índice de material na [`MaterialTable`]. O id 0 é sempre o material `desconhecido`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct MaterialId(pub u16);

impl MaterialId {
    /// Material `desconhecido` (nome sem tabela correspondente; destacado em rosa no editor).
    pub const UNKNOWN: Self = Self(0);

    /// Índice na tabela.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Fase de uma partícula.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[repr(u8)]
pub enum Phase {
    /// Sólido (inclui granulares como terra e areia, que se distinguem por [`MaterialParams::granular`]).
    #[default]
    Solid = 0,
    /// Líquido: restrição de densidade (PBF) + viscosidade.
    Liquid = 1,
    /// Gás: partículas esparsas e leves, empuxo e vento.
    Gas = 2,
}

/// Parâmetros físicos de um material (unidades SI, temperaturas em °C).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialParams {
    /// Densidade, kg/m³.
    pub density: f32,
    /// Rigidez de 0 (mole) a 1 (rígido); vira compliance XPBD nas restrições do material.
    pub stiffness: f32,
    /// Coeficiente de atrito (0 = liso).
    pub friction: f32,
    /// Coesão seca de 0 a 1 (granulares e líquidos).
    pub cohesion: f32,
    /// Coesão com umidade máxima (a coesão sobe com a umidade).
    pub wet_cohesion: f32,
    /// Viscosidade de 0 a 1 (XSPH nos líquidos).
    pub viscosity: f32,
    /// Condutividade térmica, W/(m·K).
    pub thermal_conductivity: f32,
    /// Calor específico, J/(kg·K).
    pub specific_heat: f32,
    /// Ponto de fusão, °C.
    pub melting_point: f32,
    /// Ponto de ebulição, °C.
    pub boiling_point: f32,
    /// Temperatura de ignição, °C (`f32::INFINITY` = não queima).
    pub ignition_point: f32,
    /// Poder calorífico, J/kg de combustível.
    pub heat_value: f32,
    /// Absorção de água: umidade máxima de 0 a 1.
    pub water_absorption: f32,
    /// Resistência a rasgo: deformação relativa máxima antes de quebrar uma restrição.
    pub tear_resistance: f32,
    /// Quanto um líquido deste material gruda em superfícies, Pa (água: poucos Pa; lama: centenas). Num par,
    /// multiplica pela [`MaterialParams::wettability`] do sólido.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub adhesion: f32,
    /// Quanto este sólido se deixa molhar, 0 (encerado) a 1 (poroso ou áspero).
    #[serde(deserialize_with = "crate::formato::molhabilidade")]
    pub wettability: f32,
    /// Restituição em colisões (0 = sem quique).
    pub restitution: f32,
    /// Fase padrão de uma partícula nova deste material.
    pub default_phase: Phase,
    /// Comporta-se como granular (atrito e coesão entre partículas, sem restrições estruturais).
    pub granular: bool,
    /// Curva de reologia pela saturação de água (ver [`Rheology`]); vazia = o comportamento
    /// clássico (`cohesion` → `wet_cohesion`, `viscosity` fixa, sem fluidez nem elasticidade).
    pub rheology: Rheology,
}

/// Máximo de pontos de uma [`Rheology`].
pub const RHEOLOGY_MAX: usize = 4;

/// Fluidez a partir da qual um granular escoa como líquido (entra no PBF).
pub const FLUIDITY_LIQUID: f32 = 0.5;

/// Fluidez abaixo da qual um granular que escoava volta a ser sólido (histerese: na fronteira ele não
/// troca de comportamento a cada passo).
pub const FLUIDITY_SOLID: f32 = 0.4;

/// Ponto de uma curva de reologia: o comportamento do material com `saturation` de água.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RheologyPoint {
    /// Saturação de água 0..1 (`umidade / water_absorption`; num líquido, a umidade dele).
    pub saturation: f32,
    /// Coesão 0..1: entre grãos (granulares) ou tensão superficial (líquidos).
    pub cohesion: f32,
    /// Viscosidade 0..1 (XSPH; vale quando escoa como líquido).
    pub viscosity: f32,
    /// Fluidez 0..1: quanto escoa. Abaixo de [`FLUIDITY_LIQUID`] o granular é um monte de
    /// grãos (o atrito cai com a fluidez: `atrito × (1 − fluidez)`, plástico); a partir dela
    /// escoa como líquido (PBF) com a viscosidade do ponto.
    pub fluidity: f32,
    /// Elasticidade 0..1 dos líquidos: coesão de volume entre todas as vizinhas do kernel
    /// (gelatina, lama que segura a forma). 0 = água.
    pub elasticity: f32,
    /// Limite de escoamento dos líquidos, Pa: tensão abaixo da qual a pasta não corre (lama, barro, lava).
    /// É o que dá o ângulo de repouso dela: uma camada de altura `H` para num declive em que
    /// `ρ g H sen θ` fica abaixo dele. 0 = água.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub yield_stress: f32,
}

/// Curva de reologia de um material: até [`RHEOLOGY_MAX`] pontos em ordem de saturação,
/// interpolados linearmente (fora da faixa, o ponto da ponta). É o que faz o mesmo material
/// passar de torrão (seco, coeso) a plástico (chuva), lama (líquido viscoso) e lodo (líquido
/// ralo) conforme a água, ou um líquido ser água, mel ou gelatina. Nos arquivos, uma lista:
/// `rheology: [(saturation: 0.0, cohesion: 0.8), (saturation: 0.6, fluidity: 0.6, ...)]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rheology {
    /// Pontos (os `len` primeiros valem).
    pub points: [RheologyPoint; RHEOLOGY_MAX],
    /// Pontos em uso.
    pub len: u32,
}

impl Rheology {
    /// Curva com os pontos dados (ordenados pela saturação; no máximo [`RHEOLOGY_MAX`]).
    pub fn new(pts: &[RheologyPoint]) -> Self {
        let mut v: Vec<RheologyPoint> = pts.iter().take(RHEOLOGY_MAX).copied().collect();
        v.sort_by(|a, b| a.saturation.total_cmp(&b.saturation));
        let mut r = Self {
            len: v.len() as u32,
            ..Self::default()
        };
        r.points[..v.len()].copy_from_slice(&v);
        r
    }

    /// Pontos em uso.
    pub fn points(&self) -> &[RheologyPoint] {
        &self.points[..(self.len as usize).min(RHEOLOGY_MAX)]
    }

    /// Curva vazia (comportamento clássico).
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Valor interpolado na saturação `s` (`None` se a curva estiver vazia).
    pub fn sample(&self, s: f32) -> Option<RheologyPoint> {
        let pts = self.points();
        let (first, last) = (pts.first()?, pts.last()?);
        if s <= first.saturation {
            return Some(*first);
        }
        if s >= last.saturation {
            return Some(*last);
        }
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if s <= b.saturation {
                let t =
                    ((s - a.saturation) / (b.saturation - a.saturation).max(1e-6)).clamp(0.0, 1.0);
                let l = |x: f32, y: f32| x + (y - x) * t;
                return Some(RheologyPoint {
                    saturation: s,
                    cohesion: l(a.cohesion, b.cohesion),
                    viscosity: l(a.viscosity, b.viscosity),
                    fluidity: l(a.fluidity, b.fluidity),
                    elasticity: l(a.elasticity, b.elasticity),
                    yield_stress: l(a.yield_stress, b.yield_stress),
                });
            }
        }
        Some(*last)
    }
}

impl Serialize for Rheology {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.points().serialize(s)
    }
}

impl<'de> Deserialize<'de> for Rheology {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Vec::<RheologyPoint>::deserialize(d)?;
        if v.len() > RHEOLOGY_MAX {
            return Err(serde::de::Error::custom(format!(
                "a curva de reologia tem {} pontos; o máximo é {RHEOLOGY_MAX}",
                v.len()
            )));
        }
        Ok(Self::new(&v))
    }
}

impl MaterialParams {
    /// Saturação de água 0..1 de uma partícula com esta umidade (0 sem absorção).
    #[inline]
    pub fn saturation(&self, moisture: f32) -> f32 {
        if self.water_absorption > 0.0 {
            (moisture / self.water_absorption).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Comportamento com esta umidade: a curva de reologia, ou o comportamento clássico se
    /// ela estiver vazia (coesão `cohesion` → `wet_cohesion` pela saturação, `viscosity`, sem
    /// fluidez nem elasticidade).
    #[inline]
    pub fn rheology_at(&self, moisture: f32) -> RheologyPoint {
        let s = self.saturation(moisture);
        self.rheology.sample(s).unwrap_or(RheologyPoint {
            saturation: s,
            cohesion: (self.cohesion + (self.wet_cohesion - self.cohesion) * s).clamp(0.0, 1.0),
            viscosity: self.viscosity,
            fluidity: 0.0,
            elasticity: 0.0,
            yield_stress: 0.0,
        })
    }
}

impl Default for MaterialParams {
    fn default() -> Self {
        Self {
            density: 1000.0,
            stiffness: 0.5,
            friction: 0.5,
            cohesion: 0.0,
            wet_cohesion: 0.0,
            viscosity: 0.0,
            thermal_conductivity: 0.5,
            specific_heat: 1000.0,
            melting_point: f32::INFINITY,
            boiling_point: f32::INFINITY,
            ignition_point: f32::INFINITY,
            heat_value: 0.0,
            water_absorption: 0.0,
            tear_resistance: f32::INFINITY,
            adhesion: 0.0,
            wettability: 0.7,
            restitution: 0.1,
            default_phase: Phase::Solid,
            granular: false,
            rheology: Rheology::default(),
        }
    }
}

/// Tabela de materiais indexada por [`MaterialId`]. O índice 0 é o `desconhecido`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MaterialTable {
    /// Parâmetros por material.
    pub params: Vec<MaterialParams>,
}

impl Default for MaterialTable {
    fn default() -> Self {
        Self {
            params: vec![MaterialParams::default()],
        }
    }
}

impl MaterialTable {
    /// Parâmetros de um material; ids fora da tabela caem no `desconhecido`.
    pub fn get(&self, id: MaterialId) -> &MaterialParams {
        self.params.get(id.index()).unwrap_or(&self.params[0])
    }

    /// Acrescenta um material e devolve o id.
    pub fn push(&mut self, params: MaterialParams) -> MaterialId {
        self.params.push(params);
        MaterialId((self.params.len() - 1) as u16)
    }

    /// Quantidade de materiais.
    pub fn len(&self) -> usize {
        self.params.len()
    }

    /// Sempre falso: a tabela tem ao menos o `desconhecido`.
    pub fn is_empty(&self) -> bool {
        self.params.is_empty()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn ponto(saturation: f32, cohesion: f32, fluidity: f32) -> RheologyPoint {
        RheologyPoint {
            saturation,
            cohesion,
            fluidity,
            ..RheologyPoint::default()
        }
    }

    #[test]
    fn curva_interpola_e_prende_nas_pontas() {
        let c = Rheology::new(&[ponto(0.2, 0.1, 0.0), ponto(0.6, 0.5, 1.0)]);
        let a = c.sample(0.0).expect("curva com pontos");
        assert_eq!(a.cohesion, 0.1, "antes do primeiro ponto vale o primeiro");
        let m = c.sample(0.4).expect("curva com pontos");
        assert!((m.cohesion - 0.3).abs() < 1e-6 && (m.fluidity - 0.5).abs() < 1e-6);
        assert_eq!(c.sample(1.0).expect("curva com pontos").fluidity, 1.0);
        assert!(Rheology::default().sample(0.5).is_none());
    }

    #[test]
    fn sem_curva_vale_o_comportamento_classico() {
        let m = MaterialParams {
            cohesion: 0.2,
            wet_cohesion: 0.6,
            viscosity: 0.3,
            water_absorption: 0.5,
            ..MaterialParams::default()
        };
        let r = m.rheology_at(0.25);
        assert!((r.cohesion - 0.4).abs() < 1e-6);
        assert_eq!((r.viscosity, r.fluidity, r.elasticity), (0.3, 0.0, 0.0));
        assert_eq!(m.saturation(1.0), 1.0, "saturação limitada a 1");
    }

    #[test]
    fn curva_vai_e_volta_do_arquivo() {
        let c = Rheology::new(&[ponto(0.0, 0.15, 0.0), ponto(0.8, 0.45, 0.6)]);
        let json = serde_json::to_string(&c).expect("serializa");
        assert!(
            json.starts_with('['),
            "nos arquivos a curva é uma lista: {json}"
        );
        let volta: Rheology = serde_json::from_str(&json).expect("desserializa");
        assert_eq!(volta, c);
        let demais = format!("[{}]", ["{\"saturation\":0.1}"; RHEOLOGY_MAX + 1].join(","));
        assert!(
            serde_json::from_str::<Rheology>(&demais).is_err(),
            "mais de {RHEOLOGY_MAX} pontos"
        );
    }
}
