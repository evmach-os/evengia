//! Arquivo `.mhm` do MakeHuman/MPFB (texto, uma diretiva por linha) → [`BodyParams`].
//!
//! Linhas reconhecidas: `version`, `name`, `skeleton`, `modifier <grupo/nome> <valor>`; as
//! demais ficam em [`MhmFile::fields`]. Os modificadores são procurados pelo nome completo ou
//! pelo último componente (`macrodetails/Height` e `macrodetails-height/Height` valem igual).
//!
//! Conversão (valores dos macros em 0..1, padrão 0,5):
//!
//! | Macro | Conversão |
//! | --- | --- |
//! | `Gender` g | 0 = feminino, 1 = masculino; vai para `proportions["gender"]` |
//! | `Age` a | anos como no MakeHuman: `1 + 48·a` se `a < 0,5`, senão `25 + 130·(a − 0,5)` (1, 25 e 90 anos) |
//! | `Height` h | altura adulta média `1,62 + 0,14·g` m × crescimento pela idade (tabela 1 a 18 anos, leve perda depois dos 50) × `(1 + 0,36·(h − 0,5))` (±18%) |
//! | `Weight` w | IMC de 17 (w = 0) a 22 (w = 0,5) a 34 (w = 1), escalado em menores de 20 anos pela curva de IMC mediano por idade (16,5 aos 2, 15,3 aos 5, 16,6 aos 10, 19,2 aos 14, 21,3 aos 18; ÷ 22); massa = IMC · altura² × `(1 + 0,16·(m − 0,5))` |
//! | `Muscle` m | força = `(0,5 + m) · (0,85 + 0,3·g)` × fator de idade (cresce até 18, cai 0,8%/ano depois dos 30, mínimo 0,4) |
//! | Gordura | `(0,4 + 1,2·w) · (1,25 − 0,5·m) · (1,15 − 0,3·g)` (1 = média) |
//! | `BodyProportions` p | `leg_length = 1 + 0,08·(2p − 1)`, `head_size = 1 − 0,06·(2p − 1)` |
//! | `measure-*-decr\|incr` v (−1..1) | pernas ±5% por segmento, braços ±5%, ombros ±8%, tronco ±6% |
//! | `African`/`Asian`/`Caucasian` | pesos em `proportions` |
//!
//! Metabolismo: `1 + 0,01·(30 − idade)` entre 0,7 e 1,5.

use crate::error::ImportError;
use bodies::{BodyParams, Species};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Conteúdo de um `.mhm`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MhmFile {
    /// Versão declarada (ex.: `v1.1.1`).
    pub version: String,
    /// Nome do personagem.
    pub name: String,
    /// Esqueleto (ex.: `game_engine.mhskel`).
    pub skeleton: Option<String>,
    /// Modificadores (nome completo → valor).
    pub modifiers: BTreeMap<String, f32>,
    /// Outras linhas (chave → valores, na ordem do arquivo).
    pub fields: BTreeMap<String, Vec<String>>,
}

/// Lê o texto de um `.mhm`.
pub fn parse_mhm(text: &str) -> Result<MhmFile, ImportError> {
    let mut f = MhmFile::default();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, rest) = match line.split_once(char::is_whitespace) {
            Some((k, r)) => (k, r.trim()),
            None => (line, ""),
        };
        match key {
            "version" => f.version = rest.to_string(),
            "name" => f.name = rest.to_string(),
            "skeleton" => f.skeleton = (!rest.is_empty()).then(|| rest.to_string()),
            "modifier" => {
                let mut it = rest.split_whitespace();
                let (Some(name), Some(value)) = (it.next(), it.next()) else {
                    return Err(ImportError::Mhm {
                        line: i + 1,
                        msg: format!("modificador incompleto: `{rest}`"),
                    });
                };
                let v: f32 = value.parse().map_err(|_| ImportError::Mhm {
                    line: i + 1,
                    msg: format!("valor `{value}` do modificador `{name}` não é número"),
                })?;
                if !v.is_finite() {
                    return Err(ImportError::Mhm {
                        line: i + 1,
                        msg: format!("valor do modificador `{name}` não é finito"),
                    });
                }
                f.modifiers.insert(name.to_string(), v);
            }
            other => f
                .fields
                .entry(other.to_string())
                .or_default()
                .push(rest.to_string()),
        }
    }
    Ok(f)
}

/// Lê um `.mhm` do disco.
pub fn load_mhm(path: &Path) -> Result<MhmFile, ImportError> {
    let text = std::fs::read_to_string(path).map_err(|e| ImportError::io(path, e))?;
    parse_mhm(&text)
}

/// IMC mediano por idade dividido pelo IMC adulto médio (22), para crianças e adolescentes.
fn bmi_age_factor(age: f32) -> f32 {
    const TABLE: [(f32, f32); 10] = [
        (1.0, 17.2),
        (2.0, 16.5),
        (5.0, 15.3),
        (8.0, 15.8),
        (10.0, 16.6),
        (12.0, 17.8),
        (14.0, 19.2),
        (16.0, 20.5),
        (18.0, 21.3),
        (20.0, 22.0),
    ];
    let bmi = if age <= TABLE[0].0 {
        TABLE[0].1
    } else if age >= TABLE[TABLE.len() - 1].0 {
        TABLE[TABLE.len() - 1].1
    } else {
        let mut v = TABLE[0].1;
        for w in TABLE.windows(2) {
            let (a, b) = (w[0], w[1]);
            if age <= b.0 {
                v = a.1 + (b.1 - a.1) * (age - a.0) / (b.0 - a.0);
                break;
            }
        }
        v
    };
    bmi / 22.0
}

/// Crescimento em fração da altura adulta pela idade (anos).
fn growth_fraction(age: f32) -> f32 {
    const TABLE: [(f32, f32); 8] = [
        (1.0, 0.43),
        (2.0, 0.50),
        (5.0, 0.62),
        (10.0, 0.80),
        (14.0, 0.93),
        (18.0, 1.0),
        (50.0, 1.0),
        (90.0, 0.96),
    ];
    if age <= TABLE[0].0 {
        return TABLE[0].1;
    }
    for w in TABLE.windows(2) {
        let (a, b) = (w[0], w[1]);
        if age <= b.0 {
            return a.1 + (b.1 - a.1) * (age - a.0) / (b.0 - a.0);
        }
    }
    TABLE[TABLE.len() - 1].1
}

impl MhmFile {
    /// Valor de um modificador pelo nome completo ou pelo último componente.
    pub fn modifier(&self, name: &str) -> Option<f32> {
        if let Some(v) = self.modifiers.get(name) {
            return Some(*v);
        }
        // prefere grupos `macrodetails*`
        let mut fallback = None;
        for (k, v) in &self.modifiers {
            if k.rsplit('/').next() == Some(name) {
                if k.starts_with("macrodetails") {
                    return Some(*v);
                }
                fallback.get_or_insert(*v);
            }
        }
        fallback
    }

    fn macro_or(&self, name: &str, default: f32) -> f32 {
        self.modifier(name).unwrap_or(default).clamp(0.0, 1.0)
    }

    /// Sexo: 0 = feminino, 1 = masculino.
    pub fn gender(&self) -> f32 {
        self.macro_or("Gender", 0.5)
    }

    /// Idade em anos (faixas do MakeHuman: 1, 25 e 90 anos).
    pub fn age_years(&self) -> f32 {
        let a = self.macro_or("Age", 0.5);
        if a < 0.5 {
            1.0 + 48.0 * a
        } else {
            25.0 + 130.0 * (a - 0.5)
        }
    }

    /// Altura em metros.
    pub fn height_m(&self) -> f32 {
        let g = self.gender();
        let h = self.macro_or("Height", 0.5);
        let adult = 1.62 + 0.14 * g;
        adult * growth_fraction(self.age_years()) * (1.0 + 0.36 * (h - 0.5))
    }

    /// Converte em parâmetros do gerador de corpos (tabela no topo do módulo).
    pub fn to_body_params(&self) -> BodyParams {
        let g = self.gender();
        let age = self.age_years();
        let w = self.macro_or("Weight", 0.5);
        let m = self.macro_or("Muscle", 0.5);
        let p = self.macro_or("BodyProportions", 0.5);
        let height = self.height_m();
        let mut bmi = if w < 0.5 {
            17.0 + 5.0 * (w / 0.5)
        } else {
            22.0 + 12.0 * ((w - 0.5) / 0.5)
        };
        bmi *= bmi_age_factor(age);
        let mass = bmi * height * height * (1.0 + 0.16 * (m - 0.5));
        let age_factor = if age < 18.0 {
            0.3 + 0.7 * (age / 18.0).powf(1.5)
        } else if age <= 30.0 {
            1.0
        } else {
            (1.0 - 0.008 * (age - 30.0)).max(0.4)
        };
        let strength = (0.5 + m) * (0.85 + 0.3 * g) * age_factor;
        let fat = (0.4 + 1.2 * w) * (1.25 - 0.5 * m) * (1.15 - 0.3 * g);

        let v = |name: &str| self.modifier(name).unwrap_or(0.0).clamp(-1.0, 1.0);
        let mut props = BTreeMap::new();
        let leg = (1.0 + 0.08 * (2.0 * p - 1.0))
            * (1.0 + 0.05 * v("measure-upperleg-height-decr|incr"))
            * (1.0 + 0.05 * v("measure-lowerleg-height-decr|incr"));
        let arm = (1.0 + 0.05 * v("measure-upperarm-length-decr|incr"))
            * (1.0 + 0.05 * v("measure-lowerarm-length-decr|incr"));
        props.insert("leg_length".to_string(), leg);
        props.insert("arm_length".to_string(), arm);
        props.insert(
            "shoulder_width".to_string(),
            1.0 + 0.08 * v("measure-shoulder-dist-decr|incr"),
        );
        props.insert(
            "torso_length".to_string(),
            1.0 + 0.06 * v("torso-scale-vert-decr|incr"),
        );
        props.insert("head_size".to_string(), 1.0 - 0.06 * (2.0 * p - 1.0));
        props.insert("gender".to_string(), g);
        for (key, name) in [
            ("african", "African"),
            ("asian", "Asian"),
            ("caucasian", "Caucasian"),
        ] {
            if let Some(x) = self.modifier(name) {
                props.insert(key.to_string(), x.clamp(0.0, 1.0));
            }
        }
        BodyParams {
            species: Species::Humanoid,
            height,
            age,
            mass,
            muscle_strength: strength,
            fat,
            proportions: props,
            metabolism: (1.0 + 0.01 * (30.0 - age)).clamp(0.7, 1.5),
        }
    }
}
