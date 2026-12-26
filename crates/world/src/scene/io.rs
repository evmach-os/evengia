//! Leitura, escrita e migração de cenas.
//!
//! Histórico do formato:
//!
//! - **0** (protótipo da Fase 0): campos em inglês (`name`, `entities`), câmeras numa lista
//!   separada (`cameras`) e câmera ativa em `active_camera`.
//! - **1**: campos em português, câmeras como entidades `Camera`, ambiente, fontes, referências,
//!   variáveis e seção de jogo.
//! - **2** (atual): GLB e glTF voxelizados (`Asset`) olham para -Z; ver `migracao.rs`.

use super::{
    EntityKind, SCENE_FORMAT_VERSION, Scene, SceneEntity, SceneGame, SceneSimConfig, migracao,
};
use crate::camera::CameraDef;
use crate::diag::Diagnostic;
use crate::error::{WorldError, WorldResult};
use crate::format::{from_ron_str, read_text, to_ron_pretty, write_text};
use serde::Deserialize;
use sim_core::Dim;
use std::path::Path;

/// Cena no formato 0 (só leitura, para migração).
#[derive(Clone, Debug, Deserialize)]
#[serde(bound(deserialize = "G: SceneGame"))]
pub struct SceneV0<G: SceneGame = ()> {
    /// Versão (0).
    #[serde(default)]
    pub version: u32,
    /// Nome.
    pub name: String,
    /// Dimensão.
    #[serde(default)]
    pub dim: Dim,
    /// Seed.
    #[serde(default)]
    pub seed: u64,
    /// Configuração da simulação.
    #[serde(default)]
    pub sim: SceneSimConfig,
    /// Entidades (sem câmeras).
    #[serde(default)]
    pub entities: Vec<SceneEntity>,
    /// Câmeras.
    #[serde(default)]
    pub cameras: Vec<CameraDef>,
    /// Câmera ativa.
    #[serde(default)]
    pub active_camera: Option<String>,
    /// Seção de jogo.
    #[serde(default)]
    pub game: G,
}

impl<G: SceneGame> SceneV0<G> {
    /// Converte para o formato atual.
    pub fn migrate(self) -> Scene<G> {
        let mut s = Scene::<G>::new(&self.name, self.dim);
        s.seed = self.seed;
        s.sim = self.sim;
        s.entidades = self.entities;
        for c in self.cameras {
            let mut e = SceneEntity::new(&c.id, EntityKind::Camera(c.clone()));
            e.nome = c.name.clone();
            s.entidades.push(e);
        }
        s.camera_ativa = self.active_camera;
        s.game = self.game;
        for e in &mut s.entidades {
            match &mut e.kind {
                EntityKind::Asset { caminho, .. } if migracao::e_gltf(caminho) => {
                    e.transform.rotation = migracao::meia_volta(e.transform.rotation);
                }
                EntityKind::Prefab { overrides, .. } => {
                    for o in overrides.values_mut() {
                        o.frente_antiga = true;
                    }
                }
                _ => {}
            }
        }
        s
    }
}

#[derive(Deserialize)]
struct SoVersao {
    #[serde(default)]
    version: u32,
}

/// Lê só o campo `version` de um texto de cena ou prefab (0 se ausente).
pub fn read_scene_version(texto: &str, arquivo: &str) -> WorldResult<u32> {
    let v: SoVersao = from_ron_str(texto, arquivo)?;
    Ok(v.version)
}

/// Lê um texto de cena de qualquer versão conhecida e devolve a cena no formato atual, mais
/// avisos de migração (vazio se já estava na versão atual).
pub fn migrate_scene_text<G: SceneGame>(
    texto: &str,
    arquivo: &str,
) -> WorldResult<(Scene<G>, Vec<Diagnostic>)> {
    let versao = read_scene_version(texto, arquivo)?;
    match versao {
        SCENE_FORMAT_VERSION => Ok((from_ron_str(texto, arquivo)?, Vec::new())),
        1 => {
            // confere primeiro o original: um erro de escrita aparece na linha e coluna certas
            from_ron_str::<Scene<G>>(texto, arquivo)?;
            let (novo, n) = migracao::migrar_texto(texto, arquivo)?;
            let avisos = if n == 0 {
                Vec::new()
            } else {
                vec![Diagnostic::aviso(
                    arquivo,
                    (1, 1),
                    "formato-antigo",
                    format!(
                        "cena no formato 1: {n} modelo(s) voxelizado(s) girados para a frente nova, sem mudar no mundo (salve ou migre para atualizar o arquivo)"
                    ),
                )]
            };
            Ok((from_ron_str(&novo, arquivo)?, avisos))
        }
        0 => {
            let v0: SceneV0<G> = from_ron_str(texto, arquivo)?;
            let aviso = Diagnostic::aviso(
                arquivo,
                (1, 1),
                "formato-antigo",
                format!(
                    "cena no formato 0, migrada para o formato {SCENE_FORMAT_VERSION} (salve para atualizar o arquivo)"
                ),
            );
            Ok((v0.migrate(), vec![aviso]))
        }
        v => Err(WorldError::Versao {
            formato: "cena",
            versao: v,
            suportada: SCENE_FORMAT_VERSION,
        }),
    }
}

impl<G: SceneGame> Scene<G> {
    /// Lê de texto RON (migrando versões antigas). `arquivo` só aparece nos diagnósticos.
    pub fn from_ron_str(texto: &str, arquivo: &str) -> WorldResult<Self> {
        Ok(migrate_scene_text(texto, arquivo)?.0)
    }

    /// Texto RON legível no formato atual.
    pub fn to_ron_string(&self) -> WorldResult<String> {
        let mut s = self.clone();
        s.version = SCENE_FORMAT_VERSION;
        to_ron_pretty(&s)
    }

    /// Carrega de um arquivo (migrando versões antigas).
    pub fn load(caminho: &Path) -> WorldResult<Self> {
        let texto = read_text(caminho)?;
        Self::from_ron_str(&texto, &caminho.display().to_string())
    }

    /// Salva no formato atual.
    pub fn save(&self, caminho: &Path) -> WorldResult<()> {
        write_text(caminho, &self.to_ron_string()?)
    }

    /// Hash blake3 do texto RON atual (identifica a cena num replay).
    pub fn content_hash(&self) -> WorldResult<[u8; 32]> {
        Ok(*blake3::hash(self.to_ron_string()?.as_bytes()).as_bytes())
    }
}
