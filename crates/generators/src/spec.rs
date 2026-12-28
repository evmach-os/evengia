//! Especificação de geradores em RON ([`GeneratorSpec`]) para o `world` chamar, com versão e
//! migração.
//!
//! Exemplo de arquivo `*.gen.ron`:
//!
//! ```text
//! Arvore((especie: Pinheiro, idade_anos: 10.0, seed: 7))
//! ```

use crate::asset::ParticleAsset;
use crate::construcao::ConstrucaoSpec;
use crate::error::GenError;
use crate::rock::{RockParams, generate_rock};
use crate::sdf::SdfSpec;
use crate::terrain::{Terrain, TerrainParams};
use crate::tree::{TreeParams, generate_tree};
use serde::{Deserialize, Serialize};
use sim_core::Aabb;

/// Confere a versão de um arquivo de gerador e devolve a versão migrada (atual).
/// Versão 0 (campo ausente em arquivos antigos) é tratada como 1.
pub fn migrate_version(found: u32) -> Result<u32, GenError> {
    if found > crate::GENERATOR_FORMAT_VERSION {
        return Err(GenError::UnsupportedVersion {
            found,
            max: crate::GENERATOR_FORMAT_VERSION,
        });
    }
    // v0 → v1: mesmo layout; só o número muda.
    Ok(crate::GENERATOR_FORMAT_VERSION)
}

/// RON legível.
pub fn to_ron_pretty<T: Serialize>(v: &T) -> Result<String, GenError> {
    ron::ser::to_string_pretty(v, ron::ser::PrettyConfig::default())
        .map_err(|e| GenError::Ron(e.to_string()))
}

/// Terreno + região ativa onde o solo vira partículas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainSpec {
    /// Parâmetros do terreno.
    pub parametros: TerrainParams,
    /// Região ativa (solo granular em partículas); `None` = só o colisor.
    pub regiao_ativa: Option<Aabb>,
    /// Espaçamento das partículas de solo, m.
    pub espacamento_solo: f32,
    /// Enche de solo também a rampa em volta da região ativa, para o topo ficar rente ao terreno.
    pub borda_cheia: bool,
    /// Material do solo em partículas da região ativa, no lugar do das camadas (terra batida num
    /// terreiro). O resto do terreno não muda.
    pub material_solo: Option<String>,
}

impl TerrainSpec {
    /// Partículas de solo da região ativa (nenhuma sem região).
    pub fn soil(&self, terrain: &Terrain) -> ParticleAsset {
        let mut solo = match &self.regiao_ativa {
            Some(r) if self.borda_cheia => terrain.soil_particles_to_edge(r, self.espacamento_solo),
            Some(r) => terrain.soil_particles(r, self.espacamento_solo),
            None => ParticleAsset::new("solo"),
        };
        if let Some(m) = self.material_solo.as_ref().filter(|_| !solo.is_empty()) {
            let k = solo.material_index(m);
            solo.particles.iter_mut().for_each(|p| p.material = k);
        }
        solo
    }
}

impl Default for TerrainSpec {
    fn default() -> Self {
        Self {
            parametros: TerrainParams::default(),
            regiao_ativa: None,
            espacamento_solo: 0.1,
            borda_cheia: false,
            material_solo: None,
        }
    }
}

/// Gerador procedural descrito em RON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GeneratorSpec {
    /// Terreno (o asset são as partículas de solo da região ativa).
    Terreno(TerrainSpec),
    /// Árvore.
    Arvore(TreeParams),
    /// Rocha.
    Rocha(RockParams),
    /// Forma SDF.
    Sdf(SdfSpec),
    /// Construção de peças reais ligadas por ligantes (casa, ponte, parede, telhado...).
    Construcao(ConstrucaoSpec),
}

impl GeneratorSpec {
    /// Lê de RON, conferindo e migrando a versão.
    pub fn from_ron(text: &str) -> Result<Self, GenError> {
        let mut s: Self = ron::from_str(text).map_err(|e| GenError::Ron(e.to_string()))?;
        s.migrate()?;
        Ok(s)
    }

    /// Escreve em RON legível.
    pub fn to_ron(&self) -> Result<String, GenError> {
        to_ron_pretty(self)
    }

    /// Versão declarada nos parâmetros.
    pub fn version(&self) -> u32 {
        match self {
            Self::Terreno(t) => t.parametros.versao,
            Self::Arvore(t) => t.versao,
            Self::Rocha(r) => r.versao,
            Self::Sdf(s) => s.versao,
            Self::Construcao(c) => c.versao,
        }
    }

    /// Migra os parâmetros para a versão atual.
    pub fn migrate(&mut self) -> Result<(), GenError> {
        let v = match self {
            Self::Terreno(t) => &mut t.parametros.versao,
            Self::Arvore(t) => &mut t.versao,
            Self::Rocha(r) => &mut r.versao,
            Self::Sdf(s) => &mut s.versao,
            Self::Construcao(c) => &mut c.versao,
        };
        *v = migrate_version(*v)?;
        Ok(())
    }

    /// Terreno completo (mapa de alturas + camadas), só para [`GeneratorSpec::Terreno`].
    pub fn terrain(&self) -> Option<Result<Terrain, GenError>> {
        match self {
            Self::Terreno(t) => Some(Terrain::generate(&t.parametros)),
            _ => None,
        }
    }

    /// Gera o asset de partículas.
    pub fn build(&self) -> Result<ParticleAsset, GenError> {
        match self {
            Self::Terreno(t) => Ok(t.soil(&Terrain::generate(&t.parametros)?)),
            Self::Arvore(p) => Ok(generate_tree(p)?.asset),
            Self::Rocha(p) => generate_rock(p),
            Self::Sdf(s) => s.build(),
            Self::Construcao(c) => c.build(),
        }
    }
}
