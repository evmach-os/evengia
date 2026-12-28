//! Formato de arquivo `*.material.ron`: versões, migração e validação de esquema.
//!
//! Versão atual (v1):
//!
//! ```ron
//! Material(
//!     version: 1,
//!     name: "agua",
//!     display_name: "Água",
//!     sound: "agua",
//!     physics: (density: 1000.0, specific_heat: 4186.0, default_phase: Liquid, ...),
//!     visual: (color: (0.10, 0.30, 0.80), opacity: 0.6, ...),
//! )
//! ```
//!
//! Campos omitidos de `physics`/`visual` usam os padrões de [`MaterialParams`]/[`VisualDef`].
//! A seção opcional `ligante: Some((...))` faz do material um ligante entre peças de construção
//! (argamassa, cola, prego...; veja [`crate::ligante`]); ela fica fora do [`MaterialDef`] e é
//! lida por [`parse_material_full`] (a biblioteca a guarda no registro).
//! Um campo desconhecido é aviso, e o resto do arquivo vale; se o nome é quase o de um campo que existe
//! (engano de digitação), o arquivo é recusado. A versão 0 (formato antigo, campos
//! físicos soltos e temperaturas em kelvin) é migrada automaticamente por [`migrate_v0`].

use crate::def::{ChamaDef, DeformacaoDef, MaterialDef, QueimaDef, SuperficieDef, VisualDef};
use crate::diag::{
    Diagnostic, Severity, from_ron_error, has_errors, locate_any, position_of, probe_version,
};
use crate::error::MaterialError;
use crate::ligante::{LiganteDef, check_ligante};
use crate::respingo::RespingoDef;
use crate::{MATERIAL_FORMAT_VERSION, UNKNOWN_MATERIAL};
use serde::{Deserialize, Serialize};
use sim_core::{MaterialParams, Phase, Rheology};
use std::path::Path;

/// Parâmetros físicos como aparecem no arquivo v1 (espelho de [`MaterialParams`] que rejeita
/// campos desconhecidos).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PhysicsFileV1 {
    /// Densidade, kg/m³.
    pub density: f32,
    /// Rigidez 0..1.
    pub stiffness: f32,
    /// Atrito.
    pub friction: f32,
    /// Coesão seca 0..1.
    pub cohesion: f32,
    /// Coesão com umidade máxima 0..1.
    pub wet_cohesion: f32,
    /// Viscosidade 0..1.
    pub viscosity: f32,
    /// Condutividade térmica, W/(m·K).
    pub thermal_conductivity: f32,
    /// Calor específico, J/(kg·K).
    pub specific_heat: f32,
    /// Ponto de fusão, °C.
    pub melting_point: f32,
    /// Ponto de ebulição, °C.
    pub boiling_point: f32,
    /// Ignição, °C (`inf` = não queima).
    pub ignition_point: f32,
    /// Poder calorífico, J/kg.
    pub heat_value: f32,
    /// Absorção de água (umidade máxima) 0..1.
    pub water_absorption: f32,
    /// Resistência a rasgo (deformação relativa máxima).
    pub tear_resistance: f32,
    /// Adesão do líquido a superfícies, Pa.
    pub adhesion: f32,
    /// Quanto o sólido se deixa molhar, 0..1.
    pub wettability: f32,
    /// Restituição 0..1.
    pub restitution: f32,
    /// Fase padrão.
    pub default_phase: Phase,
    /// Granular.
    pub granular: bool,
    /// Curva de reologia pela saturação de água (opcional; ver [`sim_core::Rheology`]).
    #[serde(skip_serializing_if = "Rheology::is_empty")]
    pub rheology: Rheology,
}

impl Default for PhysicsFileV1 {
    fn default() -> Self {
        MaterialParams::default().into()
    }
}

impl From<MaterialParams> for PhysicsFileV1 {
    fn from(p: MaterialParams) -> Self {
        Self {
            density: p.density,
            stiffness: p.stiffness,
            friction: p.friction,
            cohesion: p.cohesion,
            wet_cohesion: p.wet_cohesion,
            viscosity: p.viscosity,
            thermal_conductivity: p.thermal_conductivity,
            specific_heat: p.specific_heat,
            melting_point: p.melting_point,
            boiling_point: p.boiling_point,
            ignition_point: p.ignition_point,
            heat_value: p.heat_value,
            water_absorption: p.water_absorption,
            tear_resistance: p.tear_resistance,
            adhesion: p.adhesion,
            wettability: p.wettability,
            restitution: p.restitution,
            default_phase: p.default_phase,
            granular: p.granular,
            rheology: p.rheology,
        }
    }
}

impl From<PhysicsFileV1> for MaterialParams {
    fn from(p: PhysicsFileV1) -> Self {
        Self {
            density: p.density,
            stiffness: p.stiffness,
            friction: p.friction,
            cohesion: p.cohesion,
            wet_cohesion: p.wet_cohesion,
            viscosity: p.viscosity,
            thermal_conductivity: p.thermal_conductivity,
            specific_heat: p.specific_heat,
            melting_point: p.melting_point,
            boiling_point: p.boiling_point,
            ignition_point: p.ignition_point,
            heat_value: p.heat_value,
            water_absorption: p.water_absorption,
            tear_resistance: p.tear_resistance,
            adhesion: p.adhesion,
            wettability: p.wettability,
            restitution: p.restitution,
            default_phase: p.default_phase,
            granular: p.granular,
            rheology: p.rheology,
        }
    }
}

/// Aparência como aparece no arquivo v1 (espelho de [`VisualDef`] que rejeita campos desconhecidos).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VisualFileV1 {
    /// Cor base.
    pub color: [f32; 3],
    /// Cor molhada.
    pub wet_color: [f32; 3],
    /// Cor queimada.
    pub burnt_color: [f32; 3],
    /// Cor congelada.
    pub frozen_color: [f32; 3],
    /// Rugosidade 0..1.
    pub roughness: f32,
    /// Emissão.
    pub emissive: f32,
    /// Opacidade 0..1.
    pub opacity: f32,
}

impl Default for VisualFileV1 {
    fn default() -> Self {
        VisualDef::default().into()
    }
}

impl From<VisualDef> for VisualFileV1 {
    fn from(v: VisualDef) -> Self {
        Self {
            color: v.color,
            wet_color: v.wet_color,
            burnt_color: v.burnt_color,
            frozen_color: v.frozen_color,
            roughness: v.roughness,
            emissive: v.emissive,
            opacity: v.opacity,
        }
    }
}

impl From<VisualFileV1> for VisualDef {
    fn from(v: VisualFileV1) -> Self {
        Self {
            color: v.color,
            wet_color: v.wet_color,
            burnt_color: v.burnt_color,
            frozen_color: v.frozen_color,
            roughness: v.roughness,
            emissive: v.emissive,
            opacity: v.opacity,
        }
    }
}

/// Arquivo de material, versão 1 (atual).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Material", deny_unknown_fields)]
pub struct MaterialFileV1 {
    /// Versão do formato (1).
    pub version: u32,
    /// Nome único, minúsculo, sem espaços e sem `mb:`.
    pub name: String,
    /// Nome para exibir.
    #[serde(default)]
    pub display_name: String,
    /// Categoria de som.
    #[serde(default)]
    pub sound: String,
    /// Física.
    #[serde(default)]
    pub physics: PhysicsFileV1,
    /// Aparência.
    #[serde(default)]
    pub visual: VisualFileV1,
    /// Como se deforma numa pancada.
    #[serde(default, skip_serializing_if = "deformacao_padrao")]
    pub deformacao: DeformacaoDef,
    /// Sujeira e água por contato.
    #[serde(default, skip_serializing_if = "superficie_padrao")]
    pub superficie: SuperficieDef,
    /// Aparência da chama e fumaça da queima.
    #[serde(default, skip_serializing_if = "chama_padrao")]
    pub chama: ChamaDef,
    /// Ritmo da queima e área que recebe calor de chama.
    #[serde(default, skip_serializing_if = "queima_padrao")]
    pub queima: QueimaDef,
    /// O que salta quando algo pisa ou bate.
    #[serde(default, skip_serializing_if = "respingo_padrao")]
    pub respingo: RespingoDef,
    /// Propriedades de ligação, se o material for um ligante (argamassa, cola, prego...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ligante: Option<LiganteDef>,
}

fn deformacao_padrao(d: &DeformacaoDef) -> bool {
    *d == DeformacaoDef::default()
}

fn respingo_padrao(d: &RespingoDef) -> bool {
    *d == RespingoDef::default()
}

fn superficie_padrao(d: &SuperficieDef) -> bool {
    *d == SuperficieDef::default()
}

fn chama_padrao(d: &ChamaDef) -> bool {
    *d == ChamaDef::default()
}

fn queima_padrao(d: &QueimaDef) -> bool {
    *d == QueimaDef::default()
}

impl From<MaterialFileV1> for MaterialDef {
    fn from(f: MaterialFileV1) -> Self {
        let display_name = if f.display_name.is_empty() {
            f.name.clone()
        } else {
            f.display_name
        };
        let sound = if f.sound.is_empty() {
            "pedra".to_string()
        } else {
            f.sound
        };
        MaterialDef {
            version: MATERIAL_FORMAT_VERSION,
            name: f.name,
            display_name,
            sound,
            physics: f.physics.into(),
            visual: f.visual.into(),
            deformacao: f.deformacao,
            superficie: f.superficie,
            chama: f.chama,
            queima: f.queima,
            respingo: f.respingo,
        }
    }
}

impl From<&MaterialDef> for MaterialFileV1 {
    fn from(d: &MaterialDef) -> Self {
        Self {
            version: MATERIAL_FORMAT_VERSION,
            name: d.name.clone(),
            display_name: d.display_name.clone(),
            sound: d.sound.clone(),
            physics: d.physics.into(),
            visual: d.visual.clone().into(),
            deformacao: d.deformacao,
            superficie: d.superficie,
            chama: d.chama.clone(),
            queima: d.queima,
            respingo: d.respingo,
            ligante: None,
        }
    }
}

/// Arquivo de material, versão 0 (formato antigo): campos físicos soltos no topo, temperaturas
/// em kelvin (`None` = não se aplica) e só a cor base.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Material", default, deny_unknown_fields)]
pub struct MaterialFileV0 {
    /// Versão (0 ou ausente).
    pub version: u32,
    /// Nome.
    pub name: String,
    /// Densidade, kg/m³.
    pub density: f32,
    /// Rigidez 0..1.
    pub stiffness: f32,
    /// Atrito.
    pub friction: f32,
    /// Coesão.
    pub cohesion: f32,
    /// Viscosidade.
    pub viscosity: f32,
    /// Condutividade térmica.
    pub thermal_conductivity: f32,
    /// Calor específico.
    pub specific_heat: f32,
    /// Fusão, K.
    pub melting_point_k: Option<f32>,
    /// Ebulição, K.
    pub boiling_point_k: Option<f32>,
    /// Ignição, K.
    pub ignition_point_k: Option<f32>,
    /// Poder calorífico, J/kg.
    pub heat_value: f32,
    /// Absorção de água.
    pub water_absorption: f32,
    /// Fase.
    pub phase: Phase,
    /// Granular.
    pub granular: bool,
    /// Cor base.
    pub color: [f32; 3],
}

impl Default for MaterialFileV0 {
    fn default() -> Self {
        let p = MaterialParams::default();
        Self {
            version: 0,
            name: String::new(),
            density: p.density,
            stiffness: p.stiffness,
            friction: p.friction,
            cohesion: p.cohesion,
            viscosity: p.viscosity,
            thermal_conductivity: p.thermal_conductivity,
            specific_heat: p.specific_heat,
            melting_point_k: None,
            boiling_point_k: None,
            ignition_point_k: None,
            heat_value: 0.0,
            water_absorption: 0.0,
            phase: Phase::Solid,
            granular: false,
            color: VisualDef::default().color,
        }
    }
}

/// Zero absoluto em °C.
const KELVIN_OFFSET: f32 = 273.15;

/// Migra um arquivo v0 para v1: agrupa os campos físicos em `physics`, converte kelvin para °C
/// (`None` vira `inf`) e deriva as cores de estado da cor base.
pub fn migrate_v0(v0: MaterialFileV0) -> MaterialFileV1 {
    let k = |t: Option<f32>| t.map(|t| t - KELVIN_OFFSET).unwrap_or(f32::INFINITY);
    let c = v0.color;
    let physics = PhysicsFileV1 {
        density: v0.density,
        stiffness: v0.stiffness,
        friction: v0.friction,
        cohesion: v0.cohesion,
        wet_cohesion: v0.cohesion,
        viscosity: v0.viscosity,
        thermal_conductivity: v0.thermal_conductivity,
        specific_heat: v0.specific_heat,
        melting_point: k(v0.melting_point_k),
        boiling_point: k(v0.boiling_point_k),
        ignition_point: k(v0.ignition_point_k),
        heat_value: v0.heat_value,
        water_absorption: v0.water_absorption,
        default_phase: v0.phase,
        granular: v0.granular,
        ..PhysicsFileV1::default()
    };
    let visual = VisualFileV1 {
        color: c,
        wet_color: [
            (c[0] * 700.0).round() / 1000.0,
            (c[1] * 700.0).round() / 1000.0,
            (c[2] * 720.0).round() / 1000.0,
        ],
        ..VisualFileV1::default()
    };
    MaterialFileV1 {
        version: 1,
        display_name: v0.name.clone(),
        name: v0.name,
        sound: String::new(),
        physics,
        visual,
        deformacao: DeformacaoDef::default(),
        superficie: SuperficieDef::default(),
        chama: ChamaDef::default(),
        queima: QueimaDef::default(),
        respingo: RespingoDef::default(),
        ligante: None,
    }
}

/// Resultado da leitura de um texto de material: a definição (se não houve erro) e os
/// diagnósticos (avisos e informações também quando deu certo).
#[derive(Clone, Debug)]
pub struct Parsed<T> {
    /// Valor lido (None se houve erro).
    pub value: Option<T>,
    /// Diagnósticos.
    pub diagnostics: Vec<Diagnostic>,
}

impl<T> Parsed<T> {
    /// Converte em `Result`, falhando se houver algum erro.
    pub fn into_result(self, path: &Path) -> Result<(T, Vec<Diagnostic>), MaterialError> {
        match self.value {
            Some(v) if !has_errors(&self.diagnostics) => Ok((v, self.diagnostics)),
            _ => Err(MaterialError::Invalid {
                path: path.to_path_buf(),
                diagnostics: self.diagnostics,
            }),
        }
    }
}

/// Lê e valida o texto de um `*.material.ron` (`path` só identifica o arquivo nos diagnósticos).
/// A seção `ligante`, se houver, é validada e descartada (veja [`parse_material_full`]).
pub fn parse_material(text: &str, path: &Path) -> Parsed<MaterialDef> {
    let r = parse_material_full(text, path);
    Parsed {
        value: r.value.map(|(d, _)| d),
        diagnostics: r.diagnostics,
    }
}

/// Como [`parse_material`], devolvendo também a seção `ligante` (se o material for um ligante).
pub fn parse_material_full(text: &str, path: &Path) -> Parsed<(MaterialDef, Option<LiganteDef>)> {
    let mut diags = Vec::new();
    let version = probe_version(text).unwrap_or(0);
    let mut ligante: Option<LiganteDef> = None;
    let def: Option<MaterialDef> = match version {
        // a v0 era escrita sem `Some(...)` nos opcionais
        0 => match ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str::<MaterialFileV0>(text)
        {
            Ok(v0) => {
                let (l, c) = locate_any(text, &["version", "name"], None);
                diags.push(Diagnostic::new(
                    path,
                    l,
                    c,
                    Severity::Info,
                    format!(
                        "formato v0 migrado para v{MATERIAL_FORMAT_VERSION} (temperaturas \
                         convertidas de kelvin para °C)"
                    ),
                ));
                Some(migrate_v0(v0).into())
            }
            Err(e) => {
                diags.push(from_ron_error(path, &e));
                None
            }
        },
        1 => match read_v1(text, path, &mut diags) {
            Some(v1) => {
                ligante = v1.ligante;
                Some(v1.into())
            }
            None => None,
        },
        v => {
            let (l, c) = locate_any(text, &["version"], None);
            diags.push(Diagnostic::new(
                path,
                l,
                c,
                Severity::Error,
                format!(
                    "este material foi feito para uma versão mais nova da engine e não foi carregado: \
                     o formato dele é o {v}, e esta abre até o {MATERIAL_FORMAT_VERSION}"
                ),
            ));
            None
        }
    };
    if let Some(d) = &def {
        check_material(d, text, path, &mut diags);
    }
    if let Some(l) = &ligante {
        check_ligante(l, text, path, &mut diags);
    }
    diags.sort_by_key(|d| (d.line, d.column));
    let ok = !has_errors(&diags);
    Parsed {
        value: if ok { def.map(|d| (d, ligante)) } else { None },
        diagnostics: diags,
    }
}

/// Lê um arquivo v1. Um campo que esta engine não conhece sai da leitura com um aviso, e o resto vale; se o
/// nome é quase o de um campo que existe, é engano de digitação, e o arquivo é recusado para não o esconder.
fn read_v1(text: &str, path: &Path, diags: &mut Vec<Diagnostic>) -> Option<MaterialFileV1> {
    let mut lido = text.to_string();
    loop {
        let e = match ron::from_str::<MaterialFileV1>(&lido) {
            Ok(v) => return Some(v),
            Err(e) => e,
        };
        let mut d = from_ron_error(path, &e);
        let ron::Error::NoSuchStructField {
            expected, found, ..
        } = &e.code
        else {
            diags.push(d);
            return None;
        };
        d.unknown_field = Some(found.clone());
        let ate = byte_of(&lido, e.span.end.line, e.span.end.col);
        let Some(lugar) = crate::atualizar::campo_no_texto(&lido, found, ate) else {
            diags.push(d);
            return None;
        };
        (d.line, d.column) = position_of(&lido, lugar.start);
        if expected.iter().any(|e| quase_igual(e, found)) {
            diags.push(d);
            return None;
        }
        d.severity = Severity::Warning;
        d.message = format!(
            "a engine não conhece o campo `{found}`, e o material vale sem ele. Se ele foi feito para uma \
             versão mais nova da engine, atualize-a; senão, tire o campo; os desta versão são: {}",
            expected.join(", ")
        );
        diags.push(d);
        // espaços no lugar: as posições dos próximos problemas continuam as do arquivo
        let vazio: String = lido[lugar.clone()]
            .chars()
            .map(|c| if c == '\n' { '\n' } else { ' ' })
            .collect();
        lido.replace_range(lugar, &vazio);
    }
}

/// Byte de uma posição (linha e coluna a partir de 1, a coluna em caracteres).
fn byte_of(text: &str, line: usize, col: usize) -> usize {
    let inicio: usize = text
        .split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum();
    text[inicio..]
        .char_indices()
        .nth(col.saturating_sub(1))
        .map_or(text.len(), |(i, _)| inicio + i)
}

/// Uma letra a mais, a menos ou trocada, ou duas vizinhas invertidas. Mais do que isso não serve de palpite:
/// `adhesion` está a duas letras de `cohesion`.
fn quase_igual(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let inicio = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[inicio..], &b[inicio..]);
    let fim = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    match (&a[..a.len() - fim], &b[..b.len() - fim]) {
        ([x, y], [z, w]) => x == w && y == z,
        (a, b) => a.len() <= 1 && b.len() <= 1,
    }
}

/// Nome de material válido: minúsculas, dígitos e `_`, sem `mb:`.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Checagens de faixa de uma definição de material (acrescenta em `out`).
pub fn check_material(d: &MaterialDef, text: &str, path: &Path, out: &mut Vec<Diagnostic>) {
    let at = |names: &[&str], after: Option<&str>| locate_any(text, names, after);
    let mut push = |names: &[&str], after: Option<&str>, sev: Severity, msg: String| {
        let (l, c) = at(names, after);
        out.push(Diagnostic::new(path, l, c, sev, msg));
    };
    let ch = &d.chama;
    let cores = |c: [f32; 3]| c.iter().all(|v| (0.0..=1.0).contains(v));
    for (campo, ok, faixa) in [
        ("miolo", cores(ch.miolo), "com valores entre 0 e 1"),
        ("borda", cores(ch.borda), "com valores entre 0 e 1"),
        ("base", cores(ch.base), "com valores entre 0 e 1"),
        ("pe", (0.0..=1.0).contains(&ch.pe), "entre 0 e 1"),
        ("brilho", (0.0..=20.0).contains(&ch.brilho), "entre 0 e 20"),
        ("altura", (0.0..=10.0).contains(&ch.altura), "entre 0 e 10"),
        (
            "fagulhas",
            (0.0..=20.0).contains(&ch.fagulhas),
            "entre 0 e 20",
        ),
        ("carvao", (0.0..=1.0).contains(&ch.carvao), "entre 0 e 1"),
        (
            "quanta",
            (ch.fumaca.as_ref()).is_none_or(|f| (0.0..=1.0).contains(&f.quanta)),
            "entre 0 e 1",
        ),
    ] {
        if !ok {
            push(
                &[campo],
                Some("chama"),
                Severity::Error,
                format!("`{campo}`, na seção `chama`, deve estar {faixa}"),
            );
        }
    }
    let q = d.queima;
    for (campo, v, ok, faixa) in [
        (
            "area_por_kg",
            q.area_por_kg,
            (0.0..=200.0).contains(&q.area_por_kg),
            "entre 0 e 200 m²/kg",
        ),
        (
            "altura_da_chama",
            q.altura_da_chama,
            (0.1..=10.0).contains(&q.altura_da_chama),
            "entre 0,1 e 10",
        ),
        (
            "massa_do_tufo",
            q.massa_do_tufo,
            (0.0..=50.0).contains(&q.massa_do_tufo),
            "entre 0 e 50 kg",
        ),
    ] {
        if !ok {
            push(
                &[campo],
                Some("queima"),
                Severity::Error,
                format!("`queima.{campo}` deve estar {faixa}, encontrou {v}"),
            );
        }
    }
    let re = &d.respingo;
    for (campo, v) in [("quantidade", re.quantidade), ("altura", re.altura)] {
        if !(0.0..=10.0).contains(&v) {
            push(
                &[campo],
                Some("respingo"),
                Severity::Error,
                format!("`{campo}`, na seção `respingo`, deve estar entre 0 e 10"),
            );
        }
    }
    if re
        .cor
        .is_some_and(|c| c.iter().any(|v| !(0.0..=1.0).contains(v)))
    {
        push(
            &["cor"],
            Some("respingo"),
            Severity::Error,
            "`cor`, na seção `respingo`, deve ter valores entre 0 e 1".to_string(),
        );
    }
    let ph = Some("physics");
    if !is_valid_name(&d.name) {
        push(
            &["name"],
            None,
            Severity::Error,
            format!(
                "nome `{}` inválido: use só minúsculas, dígitos e `_` (sem `mb:` e sem espaços)",
                d.name
            ),
        );
    }
    if let Some(stem) = path.file_name().and_then(|f| f.to_str())
        && let Some(stem) = stem.strip_suffix(".material.ron")
        && stem != d.name
    {
        push(
            &["name"],
            None,
            Severity::Warning,
            format!(
                "o arquivo se chama `{stem}` mas o material se chama `{}`",
                d.name
            ),
        );
    }
    let p = &d.physics;
    let fields: [(&str, f32); 17] = [
        ("density", p.density),
        ("stiffness", p.stiffness),
        ("friction", p.friction),
        ("cohesion", p.cohesion),
        ("wet_cohesion", p.wet_cohesion),
        ("viscosity", p.viscosity),
        ("thermal_conductivity", p.thermal_conductivity),
        ("specific_heat", p.specific_heat),
        ("melting_point", p.melting_point),
        ("boiling_point", p.boiling_point),
        ("ignition_point", p.ignition_point),
        ("heat_value", p.heat_value),
        ("water_absorption", p.water_absorption),
        ("tear_resistance", p.tear_resistance),
        ("adhesion", p.adhesion),
        ("wettability", p.wettability),
        ("restitution", p.restitution),
    ];
    for (name, v) in fields {
        if v.is_nan() {
            push(
                &[name],
                ph,
                Severity::Error,
                format!("`{name}` não pode ser NaN"),
            );
        }
    }
    if !(p.density > 0.0 && p.density.is_finite()) {
        push(
            &["density"],
            ph,
            Severity::Error,
            format!(
                "densidade deve ser > 0 e finita (kg/m³), encontrou {}",
                p.density
            ),
        );
    }
    for (name, v) in [
        ("stiffness", p.stiffness),
        ("cohesion", p.cohesion),
        ("wet_cohesion", p.wet_cohesion),
        ("viscosity", p.viscosity),
        ("water_absorption", p.water_absorption),
        ("wettability", p.wettability),
        ("restitution", p.restitution),
    ] {
        if !(0.0..=1.0).contains(&v) {
            push(
                &[name],
                ph,
                Severity::Error,
                format!("`{name}` deve estar entre 0 e 1, encontrou {v}"),
            );
        }
    }
    let pressoes = std::iter::once(("adhesion", p.adhesion))
        .chain((p.rheology.points().iter()).map(|q| ("yield_stress", q.yield_stress)));
    for (nome, v) in pressoes {
        if !(v >= 0.0 && v.is_finite()) {
            push(
                &[if nome == "adhesion" { nome } else { "rheology" }],
                ph,
                Severity::Error,
                format!("`{nome}` deve ser finito e ≥ 0 (Pa), encontrou {v}"),
            );
        }
    }
    // curva de reologia: valores 0..1 e saturações em ordem
    let mut ultima = f32::NEG_INFINITY;
    for (k, q) in p.rheology.points().iter().enumerate() {
        for (nome, v) in [
            ("saturation", q.saturation),
            ("cohesion", q.cohesion),
            ("viscosity", q.viscosity),
            ("fluidity", q.fluidity),
            ("elasticity", q.elasticity),
        ] {
            if !(0.0..=1.0).contains(&v) {
                push(
                    &["rheology"],
                    ph,
                    Severity::Error,
                    format!(
                        "reologia, ponto {}: `{nome}` deve estar entre 0 e 1, encontrou {v}",
                        k + 1
                    ),
                );
            }
        }
        if q.saturation <= ultima {
            push(
                &["rheology"],
                ph,
                Severity::Error,
                format!(
                    "reologia, ponto {}: as saturações devem crescer (encontrou {} depois de {ultima})",
                    k + 1,
                    q.saturation
                ),
            );
        }
        ultima = q.saturation;
    }
    if !p.rheology.is_empty() && p.water_absorption <= 0.0 && p.default_phase != Phase::Liquid {
        push(
            &["rheology"],
            ph,
            Severity::Warning,
            "a curva de reologia usa a saturação de água, mas `water_absorption` é 0: vale sempre o primeiro ponto".to_string(),
        );
    }
    if !(p.friction >= 0.0 && p.friction.is_finite()) {
        push(
            &["friction"],
            ph,
            Severity::Error,
            format!("atrito deve ser >= 0, encontrou {}", p.friction),
        );
    }
    if !(p.thermal_conductivity > 0.0 && p.thermal_conductivity.is_finite()) {
        push(
            &["thermal_conductivity"],
            ph,
            Severity::Error,
            format!(
                "condutividade térmica deve ser > 0 (W/(m·K)), encontrou {}",
                p.thermal_conductivity
            ),
        );
    }
    if !(p.specific_heat > 0.0 && p.specific_heat.is_finite()) {
        push(
            &["specific_heat"],
            ph,
            Severity::Error,
            format!(
                "calor específico deve ser > 0 (J/(kg·K)), encontrou {}",
                p.specific_heat
            ),
        );
    }
    if p.melting_point.is_finite()
        && p.boiling_point.is_finite()
        && p.melting_point >= p.boiling_point
    {
        push(
            &["melting_point", "boiling_point"],
            ph,
            Severity::Error,
            format!(
                "ponto de fusão ({} °C) deve ser menor que o de ebulição ({} °C)",
                p.melting_point, p.boiling_point
            ),
        );
    }
    for (name, v) in [
        ("melting_point", p.melting_point),
        ("boiling_point", p.boiling_point),
        ("ignition_point", p.ignition_point),
    ] {
        if v < -KELVIN_OFFSET {
            push(
                &[name],
                ph,
                Severity::Error,
                format!("`{name}` = {v} °C está abaixo do zero absoluto"),
            );
        }
    }
    if p.heat_value < 0.0 {
        push(
            &["heat_value"],
            ph,
            Severity::Error,
            format!("poder calorífico deve ser >= 0, encontrou {}", p.heat_value),
        );
    }
    if p.ignition_point.is_finite() && p.heat_value <= 0.0 {
        push(
            &["ignition_point"],
            ph,
            Severity::Warning,
            "ignição definida mas poder calorífico 0: o material nunca vai queimar".to_string(),
        );
    }
    if !p.ignition_point.is_finite() && p.heat_value > 0.0 {
        push(
            &["heat_value"],
            ph,
            Severity::Warning,
            "poder calorífico definido mas ignição infinita: o material nunca vai acender"
                .to_string(),
        );
    }
    if p.tear_resistance <= 0.0 {
        push(
            &["tear_resistance"],
            ph,
            Severity::Error,
            format!(
                "resistência a rasgo deve ser > 0, encontrou {}",
                p.tear_resistance
            ),
        );
    }
    if p.default_phase == Phase::Gas && p.density > 50.0 {
        push(
            &["default_phase", "density"],
            ph,
            Severity::Warning,
            format!("gás com densidade {} kg/m³ parece engano", p.density),
        );
    }
    if p.granular && p.default_phase != Phase::Solid {
        push(
            &["granular"],
            ph,
            Severity::Warning,
            "granular só faz sentido na fase sólida".to_string(),
        );
    }
    let v = &d.visual;
    let vis = Some("visual");
    for (name, c) in [
        ("color", v.color),
        ("wet_color", v.wet_color),
        ("burnt_color", v.burnt_color),
        ("frozen_color", v.frozen_color),
    ] {
        if c.iter().any(|x| !(0.0..=1.0).contains(x)) {
            push(
                &[name],
                vis,
                Severity::Warning,
                format!("cor `{name}` fora de 0..1: {c:?}"),
            );
        }
    }
    if !(0.0..=1.0).contains(&v.opacity) {
        push(
            &["opacity"],
            vis,
            Severity::Error,
            format!("opacidade deve estar entre 0 e 1, encontrou {}", v.opacity),
        );
    }
    if !(0.0..=1.0).contains(&v.roughness) {
        push(
            &["roughness"],
            vis,
            Severity::Warning,
            format!("rugosidade fora de 0..1: {}", v.roughness),
        );
    }
    if d.name == UNKNOWN_MATERIAL && v.color != [1.0, 0.2, 0.8] {
        push(
            &["color"],
            vis,
            Severity::Info,
            "o material desconhecido costuma ser rosa (1.0, 0.2, 0.8) para chamar atenção"
                .to_string(),
        );
    }
}

/// Escreve uma definição como texto RON v1 (formatado, com nome de estrutura).
pub fn material_to_ron(def: &MaterialDef) -> Result<String, MaterialError> {
    material_to_ron_full(def, None)
}

/// Como [`material_to_ron`], com a seção `ligante` (se houver).
pub fn material_to_ron_full(
    def: &MaterialDef,
    ligante: Option<&LiganteDef>,
) -> Result<String, MaterialError> {
    let mut file = MaterialFileV1::from(def);
    file.ligante = ligante.copied();
    // estruturas internas anônimas, só a de topo com nome (igual aos arquivos da biblioteca)
    let cfg = ron::ser::PrettyConfig::new()
        .struct_names(false)
        .indentor("    ".to_string());
    let body = ron::ser::to_string_pretty(&file, cfg)
        .map_err(|e| MaterialError::Serialize(e.to_string()))?;
    Ok(format!("Material{body}\n"))
}

/// Migra o texto de um material de qualquer versão suportada para o texto v1 atual. Recusa o que tem campo
/// desconhecido, que se perderia.
pub fn migrate_material_text(text: &str, path: &Path) -> Result<String, MaterialError> {
    let lido = parse_material_full(text, path);
    if lido.diagnostics.iter().any(|d| d.unknown_field.is_some()) {
        return Err(MaterialError::Invalid {
            path: path.to_path_buf(),
            diagnostics: lido.diagnostics,
        });
    }
    let ((def, ligante), _) = lido.into_result(path)?;
    material_to_ron_full(&def, ligante.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARQUIVO: &str = "lodo.material.ron";

    fn ler(t: &str) -> Parsed<(MaterialDef, Option<LiganteDef>)> {
        parse_material_full(t, Path::new(ARQUIVO))
    }

    #[test]
    fn campo_desconhecido_avisa_com_linha_e_o_resto_vale() {
        let t = "Material(\n    version: 1,\n    name: \"lodo\",\n    som_novo: (a: [1, 2], b: \"x, y: (\"),\n    physics: (\n        density: 1500.0, // é: isto\n        aderencia_magnetica: 5.0,\n        friction: 0.7,\n    ),\n    visual: (roughness: 0.3, brilho_lunar: Some(2.0)),\n)";
        let r = ler(t);
        let (d, _) = r.value.expect("carrega");
        assert_eq!((d.physics.density, d.physics.friction), (1500.0, 0.7));
        assert_eq!(d.visual.roughness, 0.3);
        let avisos: Vec<_> = r
            .diagnostics
            .iter()
            .map(|d| (d.line, d.unknown_field.as_deref(), d.severity))
            .collect();
        assert_eq!(
            avisos,
            [
                (4, Some("som_novo"), Severity::Warning),
                (7, Some("aderencia_magnetica"), Severity::Warning),
                (10, Some("brilho_lunar"), Severity::Warning),
            ]
        );
        assert!(r.diagnostics[1].message.contains("`aderencia_magnetica`"));
        // passar a limpo perderia os campos
        assert!(migrate_material_text(t, Path::new(ARQUIVO)).is_err());
    }

    #[test]
    fn campo_desconhecido_do_ligante_nao_se_confunde_com_o_da_fisica() {
        let t = "Material(version: 1, name: \"lodo\", physics: (friction: 0.7), ligante: Some((friction: 0.2)))";
        let r = ler(t);
        let (d, l) = r.value.expect("carrega");
        assert_eq!(d.physics.friction, 0.7);
        assert!(l.is_some());
        assert_eq!(r.diagnostics[0].unknown_field.as_deref(), Some("friction"));
    }

    #[test]
    fn engano_de_digitacao_formato_novo_e_valor_ruim_recusam() {
        for c in ["frictoin", "densty", "viscosityy", "Friction"] {
            let r = ler(&format!(
                "Material(version: 1, name: \"lodo\", physics: ({c}: 0.5))"
            ));
            assert!(r.value.is_none(), "{c}");
            let d = &r.diagnostics[0];
            assert!(d.is_error() && d.message.starts_with("campo desconhecido"));
            assert_eq!(d.unknown_field.as_deref(), Some(c));
        }
        assert!(!quase_igual("cohesion", "adhesion"));
        let r = ler("Material(version: 9, name: \"lodo\")");
        assert!(r.value.is_none());
        assert!(
            r.diagnostics[0]
                .message
                .contains("versão mais nova da engine")
        );
        let r = ler(
            "Material(version: 1, name: \"lodo\", physics: (campo_do_futuro: 1.0, density: \"x\"))",
        );
        assert!(r.value.is_none());
    }
}
