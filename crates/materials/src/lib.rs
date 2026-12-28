//! `materials`: tabelas de material (RON), transições de estado, materiais compostos por
//! profundidade e recarga a quente.
//!
//! Contrato público mínimo (docs/CONTRACTS.md §4): [`MaterialDef`], [`VisualDef`],
//! [`MaterialRegistry`]. Os nomes usados por assets externos vêm com prefixo `mb:`
//! (`mb:carvalho` → `carvalho`); um nome sem tabela vira o material `desconhecido` (id 0).
//!
//! Peças:
//!
//! - [`format`]: arquivo `*.material.ron` versionado (v1, com migração da v0) e validador de
//!   esquema com diagnósticos `arquivo:linha:coluna` ([`validate_file`]).
//! - [`composite`]: compostos por profundidade (`*.composite.ron`, [`Composite::material_at_depth`]).
//! - [`rules`]: regras de transição em dados (`*.rules.ron`, `assets/rules/transicoes.ron`).
//! - [`transitions`]: [`TransitionEngine::apply`], que executa as regras sobre um `Sim`
//!   (mudança de fase com calor latente, combustão, secagem, absorção, emissão de fumaça).
//! - [`chama`]: o calor que a combustão manda longe — radiação da chama pela distância e coluna
//!   de gases quentes que sobe e deita com o vento (pré-aquece e seca a vegetação vizinha).
//! - [`library`]: [`MaterialLibrary`] (registro + compostos + regras + pastas) com observador de
//!   arquivos e [`MaterialLibrary::reload_if_changed`].
//! - [`atualizar`]: cópias antigas da biblioteca num projeto, e a troca pela versão nova;
//! - [`builtin`]: a biblioteca padrão embutida no binário ([`MaterialLibrary::builtin`],
//!   [`MaterialRegistry::builtin`]).
//! - [`ligante`]: ligantes entre peças de construção (argamassa, cimento, cola, prego,
//!   parafuso, cavilha, barro, corda): seção `ligante` do `*.material.ron` ([`LiganteDef`]) e a
//!   passada que enfraquece/solta as ligações com calor, queima, umidade e esmagamento
//!   ([`aplicar_ligantes`], chamada por [`TransitionEngine::apply`]).
//!
//! Convenção de umidade (a mesma do `sim-core`): `Particles::moisture` vai de 0 à absorção de
//! água do material, e a água contida é `umidade × WATER_MASS_FRACTION × massa`
//! ([`transitions::WATER_MASS_FRACTION`]). Absorver água de uma partícula líquida aumenta a
//! massa de quem absorve (a água não some); secar pelas regras diminui. A difusão de umidade e a
//! evaporação lenta dos sólidos são do `sim-core`.

pub mod atualizar;
pub mod builtin;
pub mod chama;
pub mod composite;
pub mod def;
pub mod diag;
pub mod error;
pub mod format;
mod fumaca;
pub mod library;
pub mod ligante;
pub mod registry;
pub mod respingo;
pub mod rules;
pub mod transitions;

pub use composite::{COMPOSITE_FORMAT_VERSION, Composite, Layer};
pub use def::{
    CanalSuperficie, ChamaDef, DeformacaoDef, FumacaDef, MaterialDef, QueimaDef, SujaDef,
    SuperficieDef, VisualDef,
};
pub use diag::{Diagnostic, Severity};
pub use error::MaterialError;
pub use format::{
    material_to_ron, material_to_ron_full, migrate_material_text, parse_material,
    parse_material_full,
};
pub use library::{
    Change, FileKind, MaterialLibrary, classify, is_foreign, validate_dir, validate_file,
    validate_file_with, validate_text,
};
pub use ligante::{
    LiganteDef, LiganteStats, TipoLigante, aplicar_ligantes, builtin_ligante, builtin_ligantes,
};
pub use registry::MaterialRegistry;
pub use respingo::{RespingoDef, TipoRespingo};
pub use rules::{Action, Condition, RULES_FORMAT_VERSION, RuleDef, RuleSet};
pub use transitions::{
    Encolhida, GOTA_MINIMA, TransitionEngine, TransitionStats, WATER_MASS_FRACTION,
    juntar_minusculas, moisture_of, water_fraction,
};

/// Versão do formato dos arquivos de material.
pub const MATERIAL_FORMAT_VERSION: u32 = 1;

/// Nome do material desconhecido (id 0).
pub const UNKNOWN_MATERIAL: &str = "desconhecido";

/// Tira o prefixo `mb:` de um nome vindo do Blender/MPFB.
pub fn strip_mb_prefix(name: &str) -> &str {
    name.strip_prefix("mb:").unwrap_or(name)
}
