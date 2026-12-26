//! Materiais compostos por profundidade (`*.composite.ron`).
//!
//! Um composto diz qual material ocupa cada faixa de profundidade a partir da superfície de um
//! volume: tronco = casca nos primeiros 2 cm e cerne no resto; corpo humano = pele até 3 mm,
//! gordura até 1,3 cm e músculo no resto. O preenchimento de volume (generators/import) mede a
//! profundidade de cada partícula até a superfície e pergunta [`Composite::material_at_depth`].
//!
//! ```ron
//! Composite(
//!     version: 1,
//!     name: "tronco",
//!     display_name: "Tronco de árvore",
//!     layers: [
//!         (material: "casca", max_depth: Some(0.02)),
//!         (material: "cerne", max_depth: None),
//!     ],
//! )
//! ```

use crate::diag::{Diagnostic, Severity, from_ron_error, has_errors, locate_any, probe_version};
use crate::format::{Parsed, is_valid_name};
use crate::registry::MaterialRegistry;
use crate::{UNKNOWN_MATERIAL, strip_mb_prefix};
use serde::{Deserialize, Serialize};
use sim_core::MaterialId;
use std::path::Path;

/// Versão do formato dos arquivos de composto.
pub const COMPOSITE_FORMAT_VERSION: u32 = 1;

/// Uma camada do composto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// Material da camada (aceita `mb:`).
    pub material: String,
    /// Profundidade máxima da camada a partir da superfície, m (`None` = até o centro).
    #[serde(default)]
    pub max_depth: Option<f32>,
}

/// Material composto por camadas de profundidade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Composite", deny_unknown_fields)]
pub struct Composite {
    /// Versão do formato.
    pub version: u32,
    /// Nome único (ex.: `tronco`, `corpo_humano`).
    pub name: String,
    /// Nome para exibir.
    #[serde(default)]
    pub display_name: String,
    /// Camadas, da superfície para dentro.
    pub layers: Vec<Layer>,
}

impl Composite {
    /// Composto novo a partir de (material, profundidade máxima).
    pub fn new(name: &str, layers: &[(&str, Option<f32>)]) -> Self {
        Self {
            version: COMPOSITE_FORMAT_VERSION,
            name: name.to_string(),
            display_name: name.to_string(),
            layers: layers
                .iter()
                .map(|(m, d)| Layer {
                    material: m.to_string(),
                    max_depth: *d,
                })
                .collect(),
        }
    }

    /// Material na profundidade `depth_m` (metros a partir da superfície; negativo conta como 0).
    /// Sem camadas devolve `desconhecido`; além da última camada limitada devolve a última.
    pub fn material_at_depth(&self, depth_m: f32) -> &str {
        let d = depth_m.max(0.0);
        for layer in &self.layers {
            match layer.max_depth {
                Some(max) if d < max => return strip_mb_prefix(&layer.material),
                Some(_) => continue,
                None => return strip_mb_prefix(&layer.material),
            }
        }
        self.layers
            .last()
            .map(|l| strip_mb_prefix(&l.material))
            .unwrap_or(UNKNOWN_MATERIAL)
    }

    /// Id do material na profundidade `depth_m` (nome sem tabela → `desconhecido`).
    pub fn material_id_at_depth(&self, depth_m: f32, registry: &MaterialRegistry) -> MaterialId {
        registry.id(self.material_at_depth(depth_m))
    }

    /// Espessura de cada camada (a última ilimitada vem como `None`).
    pub fn thicknesses(&self) -> Vec<(String, Option<f32>)> {
        let mut prev = 0.0;
        self.layers
            .iter()
            .map(|l| {
                let t = l.max_depth.map(|m| {
                    let t = m - prev;
                    prev = m;
                    t
                });
                (strip_mb_prefix(&l.material).to_string(), t)
            })
            .collect()
    }
}

/// Lê e valida o texto de um `*.composite.ron`. Com `registry`, avisa sobre materiais sem tabela.
pub fn parse_composite(
    text: &str,
    path: &Path,
    registry: Option<&MaterialRegistry>,
) -> Parsed<Composite> {
    let mut diags = Vec::new();
    let version = probe_version(text).unwrap_or(COMPOSITE_FORMAT_VERSION);
    if version != COMPOSITE_FORMAT_VERSION {
        let (l, c) = locate_any(text, &["version"], None);
        diags.push(Diagnostic::new(
            path,
            l,
            c,
            Severity::Error,
            format!(
                "versão {version} do formato de composto não suportada (esperava \
                 {COMPOSITE_FORMAT_VERSION})"
            ),
        ));
        return Parsed {
            value: None,
            diagnostics: diags,
        };
    }
    let comp = match ron::from_str::<Composite>(text) {
        Ok(c) => c,
        Err(e) => {
            diags.push(from_ron_error(path, &e));
            return Parsed {
                value: None,
                diagnostics: diags,
            };
        }
    };
    check_composite(&comp, text, path, registry, &mut diags);
    let ok = !has_errors(&diags);
    Parsed {
        value: ok.then_some(comp),
        diagnostics: diags,
    }
}

/// Checagens de um composto: nome, camadas em ordem crescente, só a última ilimitada,
/// profundidades positivas e materiais existentes (se houver registro).
pub fn check_composite(
    c: &Composite,
    text: &str,
    path: &Path,
    registry: Option<&MaterialRegistry>,
    out: &mut Vec<Diagnostic>,
) {
    let mut push = |names: &[&str], sev: Severity, msg: String| {
        let (l, col) = locate_any(text, names, None);
        out.push(Diagnostic::new(path, l, col, sev, msg));
    };
    if !is_valid_name(&c.name) {
        push(
            &["name"],
            Severity::Error,
            format!("nome de composto `{}` inválido", c.name),
        );
    }
    if c.layers.is_empty() {
        push(
            &["layers"],
            Severity::Error,
            "o composto precisa de ao menos uma camada".to_string(),
        );
    }
    let mut prev = 0.0f32;
    for (i, l) in c.layers.iter().enumerate() {
        let last = i + 1 == c.layers.len();
        match l.max_depth {
            Some(d) if !(d > prev && d.is_finite()) => push(
                &["max_depth"],
                Severity::Error,
                format!(
                    "camada {} (`{}`): profundidade máxima {d} m deve ser finita e maior que a \
                     anterior ({prev} m)",
                    i + 1,
                    l.material
                ),
            ),
            Some(d) => prev = d,
            None if !last => push(
                &["max_depth", "layers"],
                Severity::Error,
                format!(
                    "camada {} (`{}`) é ilimitada mas não é a última: as seguintes nunca seriam \
                     usadas",
                    i + 1,
                    l.material
                ),
            ),
            None => {}
        }
        if let Some(reg) = registry
            && reg.try_id(&l.material).is_none()
        {
            push(
                &["material"],
                Severity::Warning,
                format!(
                    "material `{}` não existe: vira `{UNKNOWN_MATERIAL}` (rosa no editor)",
                    l.material
                ),
            );
        }
    }
}
