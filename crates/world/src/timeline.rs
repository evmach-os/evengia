//! Linha do tempo das eras: cada era gera um snapshot nomeado, e o editor abre o mundo em
//! qualquer ponto da história simulada.
//!
//! Arquivos: `<projeto>/.evengia/eras/timeline.ron` (lista legível) e
//! `<projeto>/.evengia/eras/<nome>.evsnap`. Fica fora do pacote do projeto (é derivado).

use crate::error::{WorldError, WorldResult};
use crate::format::{from_ron_str, read_text, to_ron_pretty, write_text};
use crate::scene::SceneGame;
use crate::snapshot::Snapshot;
use crate::world::World;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Versão do formato da linha do tempo.
pub const TIMELINE_FORMAT_VERSION: u32 = 1;

/// Pasta das eras dentro do projeto.
pub const ERAS_DIR: &str = ".evengia/eras";

/// Uma era registrada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EraEntry {
    /// Nome (único).
    pub nome: String,
    /// Arquivo do snapshot, relativo à pasta das eras.
    pub arquivo: String,
    /// Descrição.
    #[serde(default)]
    pub descricao: String,
    /// Passo da simulação.
    pub passo: u64,
    /// Anos do mundo decorridos.
    pub anos_mundo: f64,
    /// Ano do calendário do mundo.
    pub ano: i64,
    /// Dia do ano.
    pub dia: f64,
    /// Relógio legível.
    pub relogio: String,
    /// Tamanho do arquivo, bytes.
    pub tamanho: u64,
    /// Horário de parede da gravação, ms desde 1970.
    pub gravado_em_ms: i64,
}

/// Linha do tempo de um projeto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    /// Versão do formato.
    pub version: u32,
    /// Eras, em ordem de tempo do mundo.
    pub eras: Vec<EraEntry>,
    #[serde(skip)]
    pasta: PathBuf,
}

/// Nome de arquivo seguro para uma era.
pub fn era_file_name(nome: &str) -> String {
    let s: String = nome
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{}.evsnap", if s.is_empty() { "era" } else { &s })
}

impl Timeline {
    /// Abre (ou começa vazia) a linha do tempo do projeto em `raiz`.
    pub fn open(raiz: &Path) -> WorldResult<Self> {
        let pasta = raiz.join(ERAS_DIR);
        let arquivo = pasta.join("timeline.ron");
        if !arquivo.is_file() {
            return Ok(Self {
                version: TIMELINE_FORMAT_VERSION,
                eras: Vec::new(),
                pasta,
            });
        }
        let texto = read_text(&arquivo)?;
        let mut t: Timeline = from_ron_str(&texto, ".evengia/eras/timeline.ron")?;
        if t.version > TIMELINE_FORMAT_VERSION {
            return Err(WorldError::Versao {
                formato: "linha do tempo",
                versao: t.version,
                suportada: TIMELINE_FORMAT_VERSION,
            });
        }
        t.version = TIMELINE_FORMAT_VERSION;
        t.pasta = pasta;
        Ok(t)
    }

    /// Pasta das eras.
    pub fn dir(&self) -> &Path {
        &self.pasta
    }

    /// Grava `timeline.ron`.
    pub fn save(&self) -> WorldResult<()> {
        write_text(&self.pasta.join("timeline.ron"), &to_ron_pretty(self)?)
    }

    /// Registra o estado atual do mundo como uma era (substitui uma de mesmo nome).
    pub fn record_era<G: SceneGame>(
        &mut self,
        world: &World<G>,
        nome: &str,
        descricao: &str,
    ) -> WorldResult<&EraEntry> {
        let arquivo = era_file_name(nome);
        let snap = world.snapshot(nome)?;
        let tamanho = snap.save(&self.pasta.join(&arquivo))?;
        let entrada = EraEntry {
            nome: nome.to_string(),
            arquivo,
            descricao: descricao.to_string(),
            passo: world.sim.step_index,
            anos_mundo: world.clock.world_years(),
            ano: world.clock.year(),
            dia: world.clock.day_of_year(),
            relogio: world.clock.label(),
            tamanho,
            gravado_em_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0),
        };
        self.eras.retain(|e| e.nome != nome);
        self.eras.push(entrada);
        self.eras.sort_by(|a, b| {
            a.anos_mundo
                .total_cmp(&b.anos_mundo)
                .then(a.passo.cmp(&b.passo))
        });
        self.save()?;
        self.eras
            .iter()
            .find(|e| e.nome == nome)
            .ok_or_else(|| WorldError::Mundo("era recém-gravada sumiu".into()))
    }

    /// Era pelo nome.
    pub fn era(&self, nome: &str) -> Option<&EraEntry> {
        self.eras.iter().find(|e| e.nome == nome)
    }

    /// Snapshot de uma era.
    pub fn load_era(&self, nome: &str) -> WorldResult<Snapshot> {
        let e = self.era(nome).ok_or_else(|| {
            WorldError::Mundo(format!("era '{nome}' não existe na linha do tempo"))
        })?;
        Snapshot::load(&self.pasta.join(&e.arquivo))
    }

    /// Abre o mundo no ponto de uma era.
    pub fn open_era<G: SceneGame>(
        &self,
        world: &mut World<G>,
        nome: &str,
    ) -> WorldResult<Vec<String>> {
        let snap = self.load_era(nome)?;
        world.restore(&snap)
    }

    /// Apaga uma era (arquivo e entrada).
    pub fn remove_era(&mut self, nome: &str) -> WorldResult<bool> {
        let Some(i) = self.eras.iter().position(|e| e.nome == nome) else {
            return Ok(false);
        };
        let e = self.eras.remove(i);
        let caminho = self.pasta.join(&e.arquivo);
        if caminho.exists() {
            std::fs::remove_file(&caminho).map_err(|x| WorldError::io(&caminho, x))?;
        }
        self.save()?;
        Ok(true)
    }
}
