//! Classes de material usadas pelas estatísticas e pela evolução agregada (água, biomassa,
//! cinza, solo...). Os nomes padrão são os da biblioteca `assets/materials`.

use serde::{Deserialize, Serialize};

/// Quais materiais contam como água, biomassa, solo etc.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialClasses {
    /// Água líquida (escoa entre regiões, evapora, enche depressões).
    pub water: String,
    /// Água congelada (derrete por grau-dia).
    pub frozen_water: Vec<String>,
    /// Material da precipitação abaixo de 0 °C.
    pub snow: String,
    /// Biomassa (cresce, queima, alimenta a população).
    pub biomass: Vec<String>,
    /// Material que nasce quando a região não tem biomassa nenhuma (sementes, brotos).
    pub growth_material: String,
    /// Resto da combustão.
    pub ash: String,
    /// Solo (recebe biomassa morta e corpos decompostos).
    pub soil: String,
    /// Gases (não entram em camadas no chão na desagregação).
    pub gases: Vec<String>,
}

impl Default for MaterialClasses {
    fn default() -> Self {
        Self {
            water: "agua".to_string(),
            frozen_water: vec!["gelo".to_string(), "neve".to_string()],
            snow: "neve".to_string(),
            biomass: [
                "grama",
                "folha",
                "folha_seca",
                "madeira",
                "carvalho",
                "pinho",
                "casca",
                "cerne",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            growth_material: "grama".to_string(),
            ash: "cinza".to_string(),
            soil: "terra".to_string(),
            gases: ["ar", "fumaca", "fumaca_branca", "fumaca_preta", "vapor"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}

impl MaterialClasses {
    /// É biomassa.
    pub fn is_biomass(&self, name: &str) -> bool {
        self.biomass.iter().any(|b| b == name)
    }

    /// É água (líquida ou congelada).
    pub fn is_water(&self, name: &str) -> bool {
        self.water == name || self.frozen_water.iter().any(|w| w == name)
    }

    /// É gás.
    pub fn is_gas(&self, name: &str) -> bool {
        self.gases.iter().any(|g| g == name)
    }
}
