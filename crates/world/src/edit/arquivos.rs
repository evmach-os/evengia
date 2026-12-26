//! Arquivos do projeto no mesmo desfazer da cena: criar, trocar e apagar material, prefab, tela,
//! script ou asset vira um passo do histórico, sozinho ou junto de operações de cena.
//!
//! O conteúdo de antes e de depois fica no histórico; acima de [`EM_MEMORIA_MAX`] ele vai para
//! `<projeto>/.evengia/historico/<blake3>`.

use crate::error::{WorldError, WorldResult};
use crate::project::STATE_DIR;
use crate::project::paths::{ProjectPaths, check_relative};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Tamanho acima do qual o conteúdo sai da memória, bytes.
pub const EM_MEMORIA_MAX: usize = 256 * 1024;

/// Pasta dos conteúdos grandes do histórico, dentro de `.evengia`.
const PASTA: &str = "historico";

/// Mudança pedida num arquivo do projeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdicaoArquivo {
    /// Caminho relativo ao projeto, com `/`.
    pub caminho: String,
    /// Conteúdo novo; `None` apaga o arquivo.
    pub conteudo: Option<Vec<u8>>,
}

impl EdicaoArquivo {
    /// Escreve bytes.
    pub fn escrever(caminho: &str, conteudo: impl Into<Vec<u8>>) -> Self {
        Self {
            caminho: caminho.to_string(),
            conteudo: Some(conteudo.into()),
        }
    }

    /// Apaga.
    pub fn apagar(caminho: &str) -> Self {
        Self {
            caminho: caminho.to_string(),
            conteudo: None,
        }
    }
}

/// Conteúdo guardado no histórico.
#[derive(Clone, Debug)]
enum Conteudo {
    Memoria(Arc<[u8]>),
    Disco {
        arquivo: PathBuf,
        hash: blake3::Hash,
    },
}

impl Conteudo {
    fn guardar(raiz: &Path, b: Vec<u8>) -> WorldResult<Self> {
        if b.len() <= EM_MEMORIA_MAX {
            return Ok(Self::Memoria(b.into()));
        }
        let hash = blake3::hash(&b);
        let arquivo = raiz
            .join(STATE_DIR)
            .join(PASTA)
            .join(hash.to_hex().as_str());
        if !arquivo.is_file() {
            crate::format::write_bytes(&arquivo, &b)?;
        }
        Ok(Self::Disco { arquivo, hash })
    }

    fn ler(&self) -> WorldResult<Vec<u8>> {
        match self {
            Self::Memoria(b) => Ok(b.to_vec()),
            Self::Disco { arquivo, .. } => {
                std::fs::read(arquivo).map_err(|e| WorldError::io(arquivo, e))
            }
        }
    }

    fn igual(&self, b: &[u8]) -> bool {
        match self {
            Self::Memoria(m) => **m == *b,
            Self::Disco { hash, .. } => blake3::hash(b) == *hash,
        }
    }
}

/// Troca feita num arquivo: aplicável nos dois sentidos.
#[derive(Clone, Debug)]
pub(super) struct TrocaArquivo {
    caminho: String,
    antes: Option<Conteudo>,
    depois: Option<Conteudo>,
}

impl TrocaArquivo {
    pub(super) fn caminho(&self) -> &str {
        &self.caminho
    }

    pub(super) fn inversa(&self) -> Self {
        Self {
            caminho: self.caminho.clone(),
            antes: self.depois.clone(),
            depois: self.antes.clone(),
        }
    }
}

/// Arquivos do projeto vistos pelo editor.
#[derive(Clone, Debug)]
pub(super) struct Arquivos {
    raiz: PathBuf,
}

fn ler_se_existe(p: &Path) -> WorldResult<Option<Vec<u8>>> {
    match std::fs::read(p) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(WorldError::io(p, e)),
    }
}

impl Arquivos {
    pub(super) fn new(raiz: &Path) -> Self {
        Self {
            raiz: raiz.to_path_buf(),
        }
    }

    /// Caminho normalizado e absoluto, dentro do projeto e fora do estado gerado.
    fn resolver(&self, caminho: &str) -> WorldResult<(String, PathBuf)> {
        let recusa = |m: String| WorldError::Edicao(format!("arquivo '{caminho}': {m}"));
        let rel = check_relative(caminho).map_err(|e| recusa(e.to_string()))?;
        let primeira = rel.split('/').next().unwrap_or_default();
        if primeira.eq_ignore_ascii_case(STATE_DIR) || primeira.eq_ignore_ascii_case(".git") {
            return Err(recusa(format!("'{primeira}' não é editável")));
        }
        let abs = ProjectPaths::new(&self.raiz)
            .resolve(&rel)
            .map_err(|e| recusa(e.to_string()))?;
        if abs.is_dir() {
            return Err(recusa("é uma pasta".into()));
        }
        Ok((rel, abs))
    }

    /// Monta a troca de uma edição pelo que está no disco agora. `None` = nada muda.
    pub(super) fn preparar(&self, e: EdicaoArquivo) -> WorldResult<Option<TrocaArquivo>> {
        let (caminho, abs) = self.resolver(&e.caminho)?;
        let antes = ler_se_existe(&abs)?;
        self.troca(caminho, antes, e.conteudo)
    }

    /// Monta a troca de uma mudança que já foi feita no disco por outro programa: `antes` é o
    /// conteúdo anterior; o atual é lido agora.
    pub(super) fn registrar(&self, antes: EdicaoArquivo) -> WorldResult<Option<TrocaArquivo>> {
        let (caminho, abs) = self.resolver(&antes.caminho)?;
        let depois = ler_se_existe(&abs)?;
        self.troca(caminho, antes.conteudo, depois)
    }

    fn troca(
        &self,
        caminho: String,
        antes: Option<Vec<u8>>,
        depois: Option<Vec<u8>>,
    ) -> WorldResult<Option<TrocaArquivo>> {
        if antes == depois {
            return Ok(None);
        }
        let guardar = |b: Option<Vec<u8>>| b.map(|b| Conteudo::guardar(&self.raiz, b)).transpose();
        Ok(Some(TrocaArquivo {
            caminho,
            antes: guardar(antes)?,
            depois: guardar(depois)?,
        }))
    }

    /// Aplica as trocas em ordem. Se uma falhar, as já feitas voltam e nada muda. Conteúdo que
    /// não é o esperado (alguém editou por fora) é copiado antes para
    /// `.evengia/historico/conflitos/`; devolve essas cópias.
    pub(super) fn aplicar(&self, trocas: &[TrocaArquivo]) -> WorldResult<Vec<PathBuf>> {
        let mut feitas: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
        let mut copias = Vec::new();
        for t in trocas {
            if let Err(e) = self.aplicar_uma(t, &mut feitas, &mut copias) {
                for (p, antes) in feitas.into_iter().rev() {
                    let r = match antes {
                        Some(b) => crate::format::write_bytes(&p, &b),
                        None => std::fs::remove_file(&p).map_err(|e| WorldError::io(&p, e)),
                    };
                    if let Err(x) = r {
                        tracing::error!("não foi possível restaurar {}: {x}", p.display());
                    }
                }
                return Err(e);
            }
        }
        Ok(copias)
    }

    fn aplicar_uma(
        &self,
        t: &TrocaArquivo,
        feitas: &mut Vec<(PathBuf, Option<Vec<u8>>)>,
        copias: &mut Vec<PathBuf>,
    ) -> WorldResult<()> {
        let (_, abs) = self.resolver(&t.caminho)?;
        let novo = t.depois.as_ref().map(Conteudo::ler).transpose()?;
        let atual = ler_se_existe(&abs)?;
        let esperado = match (&atual, &t.antes) {
            (Some(b), Some(c)) => c.igual(b),
            (None, _) => true,
            (Some(_), None) => false,
        };
        if atual == novo {
            return Ok(());
        }
        if !esperado && let Some(b) = &atual {
            let h = blake3::hash(b).to_hex();
            let nome = t.caminho.replace('/', "_");
            let copia = self
                .raiz
                .join(STATE_DIR)
                .join(PASTA)
                .join("conflitos")
                .join(format!("{}-{nome}", &h.as_str()[..12]));
            crate::format::write_bytes(&copia, b)?;
            tracing::warn!(
                "'{}' mudou fora do histórico; a versão que estava lá ficou em {}",
                t.caminho,
                copia.display()
            );
            copias.push(copia);
        }
        match &novo {
            Some(b) => crate::format::write_bytes(&abs, b)?,
            None if atual.is_some() => {
                std::fs::remove_file(&abs).map_err(|e| WorldError::io(&abs, e))?
            }
            None => {}
        }
        feitas.push((abs, atual));
        Ok(())
    }
}
