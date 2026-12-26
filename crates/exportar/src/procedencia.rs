//! De onde veio cada arquivo de `assets/`: `<projeto>/assets/procedencia.ron`
//! (docs/CONTRACTS.md). Quem gera ou importa um asset registra aqui; a exportação lê para os
//! avisos e para o `LICENCAS.txt`.

use crate::ErroExportar;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Caminho do arquivo no projeto.
pub const ARQUIVO: &str = "assets/procedencia.ron";
const VERSAO: u32 = 1;

/// Conteúdo do arquivo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Procedencia {
    /// Versão do formato.
    pub versao: u32,
    /// Caminho relativo ao projeto, com `/` → origem.
    pub arquivos: BTreeMap<String, Origem>,
}

impl Default for Procedencia {
    fn default() -> Self {
        Self {
            versao: VERSAO,
            arquivos: BTreeMap::new(),
        }
    }
}

/// Origem de um arquivo. Campo vazio = não informado.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origem {
    /// `gerado`, `importado` ou `proprio`.
    pub origem: String,
    /// Modelo que gerou.
    pub modelo: String,
    /// O modelo rodou fora da máquina.
    pub online: bool,
    /// Licença (nome ou texto curto).
    pub licenca: String,
    /// Restrição de uso conhecida (`não comercial`...); gera aviso.
    pub restricao: String,
    /// O que foi pedido, ou de onde o arquivo foi copiado (sem caminhos do autor).
    pub pedido: String,
    /// Custo, dólares.
    pub custo_usd: Option<f64>,
    /// Data em ISO 8601 UTC.
    pub data: String,
}

impl Procedencia {
    /// Lê o arquivo do projeto; ausente = vazio.
    pub fn ler(projeto: &Path) -> Result<Self, ErroExportar> {
        let caminho = projeto.join(ARQUIVO);
        let texto = match std::fs::read_to_string(&caminho) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(origem) => {
                return Err(ErroExportar::Io {
                    caminho: ARQUIVO.into(),
                    origem,
                });
            }
        };
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&texto)
            .map_err(|e| ErroExportar::Projeto(format!("{ARQUIVO}: {e}")))
    }

    /// Acrescenta ou troca a origem de um arquivo e grava. Um arquivo ilegível não é
    /// sobrescrito: devolve erro.
    pub fn registrar(projeto: &Path, rel: &str, origem: Origem) -> Result<(), ErroExportar> {
        // gerações em paralelo no mesmo processo não perdem registros umas das outras
        static VEZ: Mutex<()> = Mutex::new(());
        let _vez = VEZ.lock().unwrap_or_else(|e| e.into_inner());
        let mut p = Self::ler(projeto)?;
        p.versao = VERSAO;
        p.arquivos.insert(rel.replace('\\', "/"), origem);
        let texto = ron::ser::to_string_pretty(&p, ron::ser::PrettyConfig::new())
            .map_err(|e| ErroExportar::Projeto(e.to_string()))?;
        let io = |origem| ErroExportar::Io {
            caminho: ARQUIVO.into(),
            origem,
        };
        let destino: PathBuf = projeto.join(ARQUIVO);
        if let Some(pasta) = destino.parent() {
            std::fs::create_dir_all(pasta).map_err(io)?;
        }
        let tmp = destino.with_extension("ron.tmp");
        std::fs::write(&tmp, texto).map_err(io)?;
        std::fs::rename(&tmp, &destino).map_err(io)
    }

    /// Avisos: restrições conhecidas, licença desconhecida e assets sem registro.
    pub fn avisos(&self, projeto: &Path) -> Vec<String> {
        let mut avisos = Vec::new();
        for (arquivo, o) in &self.arquivos {
            if !projeto.join(arquivo).is_file() {
                continue;
            }
            if !o.restricao.trim().is_empty() {
                avisos.push(format!(
                    "`{arquivo}`: restrição de licença: {}",
                    o.restricao.trim()
                ));
            } else if o.licenca.trim().is_empty() && o.origem != "proprio" {
                avisos.push(format!("`{arquivo}`: licença não informada"));
            }
        }
        for rel in arquivos_de_asset(projeto) {
            if !self.arquivos.contains_key(&rel) {
                avisos.push(format!("`{rel}`: sem procedência registrada"));
            }
        }
        avisos
    }
}

/// Imagens, modelos e sons de `assets/` e `audio/`, relativos ao projeto, em ordem.
pub fn arquivos_de_asset(projeto: &Path) -> Vec<String> {
    const EXTENSOES: &[&str] = &[
        "png", "jpg", "jpeg", "glb", "gltf", "fbx", "obj", "blend", "wav", "ogg", "mp3", "flac",
        "ttf", "otf",
    ];
    let mut v = Vec::new();
    for pasta in ["assets", "audio"] {
        for e in walkdir::WalkDir::new(projeto.join(pasta))
            .sort_by_file_name()
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
        {
            let conhecida = e
                .path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| EXTENSOES.contains(&x.to_lowercase().as_str()));
            if conhecida && let Ok(rel) = e.path().strip_prefix(projeto) {
                v.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    v
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn registra_e_avisa() {
        let p = std::env::temp_dir().join(format!("evengia-procedencia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("assets")).unwrap();
        for n in ["a.png", "b.glb", "c.png"] {
            std::fs::write(p.join("assets").join(n), "x").unwrap();
        }
        assert_eq!(Procedencia::ler(&p).unwrap(), Procedencia::default());
        let gerado = Origem {
            origem: "gerado".into(),
            restricao: "não comercial".into(),
            ..Origem::default()
        };
        Procedencia::registrar(&p, "assets\\a.png", gerado).unwrap();
        let proprio = Origem {
            origem: "proprio".into(),
            ..Origem::default()
        };
        Procedencia::registrar(&p, "assets/b.glb", proprio).unwrap();
        let avisos = Procedencia::ler(&p).unwrap().avisos(&p);
        assert_eq!(avisos.len(), 2, "{avisos:?}");
        assert!(avisos[0].contains("não comercial"));
        assert!(avisos[1].contains("c.png"));
        std::fs::write(p.join(ARQUIVO), "quebrado(").unwrap();
        assert!(Procedencia::registrar(&p, "assets/c.png", Origem::default()).is_err());
    }
}
