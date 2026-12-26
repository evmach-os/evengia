//! Caminhos do projeto: tudo é relativo à pasta do projeto, e nada pode sair dela.
//!
//! [`ProjectPaths::resolve`] recusa:
//! - `..` que sobe acima da pasta do projeto (`../fora.txt`, `a/../../b`);
//! - caminhos absolutos fora do projeto (`C:\Windows`, `/etc/passwd`) e prefixos de unidade
//!   (`C:fora`, `\\servidor\pasta`);
//! - links simbólicos e junções que apontam para fora (o caminho real é conferido).
//!
//! É a mesma regra que o servidor MCP usa para limitar arquivos à pasta do projeto.

use std::path::{Component, Path, PathBuf};

/// Caminho recusado.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// Caminho vazio.
    #[error("caminho vazio")]
    Vazio,
    /// Absoluto ou com unidade, fora do projeto.
    #[error("caminho '{0}' é absoluto e fica fora da pasta do projeto")]
    AbsolutoFora(String),
    /// `..` que sai da pasta do projeto.
    #[error("caminho '{0}' sai da pasta do projeto (uso de '..')")]
    Escapa(String),
    /// Link simbólico ou junção que leva para fora.
    #[error("caminho '{0}' passa por um link que leva para fora da pasta do projeto")]
    LinkFora(String),
    /// A pasta do projeto não existe.
    #[error("pasta do projeto '{0}' não existe")]
    RaizInexistente(String),
}

/// Confere só a forma de um caminho relativo (sem tocar no disco): não vazio, não absoluto e
/// sem `..` acima da raiz. Devolve a forma normalizada com `/`.
pub fn check_relative(caminho: &str) -> Result<String, PathError> {
    let c = caminho.trim();
    if c.is_empty() {
        return Err(PathError::Vazio);
    }
    let p = Path::new(c);
    let mut partes: Vec<String> = Vec::new();
    for comp in p.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                return Err(PathError::AbsolutoFora(caminho.to_string()));
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if partes.pop().is_none() {
                    return Err(PathError::Escapa(caminho.to_string()));
                }
            }
            Component::Normal(s) => partes.push(s.to_string_lossy().to_string()),
        }
    }
    // Em qualquer sistema, '\' e '/' iniciais e unidades ("C:") contam como absolutos.
    if c.starts_with('/') || c.starts_with('\\') || c.chars().nth(1) == Some(':') {
        return Err(PathError::AbsolutoFora(caminho.to_string()));
    }
    // Barra invertida dentro de nomes em sistemas Unix: trata como separador.
    let mut normal: Vec<String> = Vec::new();
    for parte in partes.join("/").split(['/', '\\']) {
        match parte {
            "" | "." => {}
            ".." => {
                if normal.pop().is_none() {
                    return Err(PathError::Escapa(caminho.to_string()));
                }
            }
            outro => normal.push(outro.to_string()),
        }
    }
    if normal.is_empty() {
        return Err(PathError::Vazio);
    }
    Ok(normal.join("/"))
}

/// Resolve caminhos dentro da pasta de um projeto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectPaths {
    raiz: PathBuf,
}

impl ProjectPaths {
    /// Caminhos relativos a `raiz`.
    pub fn new(raiz: &Path) -> Self {
        Self {
            raiz: raiz.to_path_buf(),
        }
    }

    /// Pasta do projeto.
    pub fn root(&self) -> &Path {
        &self.raiz
    }

    fn raiz_canonica(&self) -> Result<PathBuf, PathError> {
        std::fs::canonicalize(&self.raiz)
            .map_err(|_| PathError::RaizInexistente(self.raiz.display().to_string()))
    }

    /// Caminho absoluto de um caminho relativo ao projeto, recusando qualquer saída da pasta.
    /// O arquivo não precisa existir (serve para escrita), mas as pastas que já existem no
    /// caminho são conferidas pelo caminho real (links simbólicos e junções).
    pub fn resolve(&self, caminho: &str) -> Result<PathBuf, PathError> {
        let p = Path::new(caminho.trim());
        let relativo = if p.is_absolute()
            || caminho.trim().starts_with('\\')
            || caminho.trim().starts_with('/')
        {
            let raiz = self.raiz_canonica()?;
            let abs = canonical_prefix(p);
            match abs.strip_prefix(&raiz) {
                Ok(r) => r.to_string_lossy().replace('\\', "/"),
                Err(_) => return Err(PathError::AbsolutoFora(caminho.to_string())),
            }
        } else {
            check_relative(caminho)?
        };
        let mut alvo = self.raiz.clone();
        for parte in relativo.split('/').filter(|p| !p.is_empty()) {
            alvo.push(parte);
        }
        self.check_real(&alvo, caminho)?;
        Ok(alvo)
    }

    /// Confere que o caminho real (seguindo links) da parte existente continua no projeto.
    fn check_real(&self, alvo: &Path, original: &str) -> Result<(), PathError> {
        let raiz = self.raiz_canonica()?;
        let real = canonical_prefix(alvo);
        if real.starts_with(&raiz) {
            Ok(())
        } else {
            Err(PathError::LinkFora(original.to_string()))
        }
    }

    /// Caminho relativo (com `/`) de um caminho absoluto dentro do projeto.
    pub fn relativize(&self, abs: &Path) -> Result<String, PathError> {
        let raiz = self.raiz_canonica()?;
        let real = canonical_prefix(abs);
        real.strip_prefix(&raiz)
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .map_err(|_| PathError::AbsolutoFora(abs.display().to_string()))
    }

    /// O caminho absoluto está dentro do projeto (seguindo links).
    pub fn contains(&self, abs: &Path) -> bool {
        self.relativize(abs).is_ok()
    }
}

/// Canonicaliza a parte existente mais longa do caminho e acrescenta o resto (que ainda não
/// existe) normalizado. Assim links no meio do caminho são resolvidos mesmo para arquivos novos.
fn canonical_prefix(p: &Path) -> PathBuf {
    let mut existente = p.to_path_buf();
    let mut resto: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&existente) {
            let mut out = c;
            for parte in resto.iter().rev() {
                if parte == ".." {
                    out.pop();
                } else if parte != "." {
                    out.push(parte);
                }
            }
            return out;
        }
        match (
            existente.file_name().map(|s| s.to_os_string()),
            existente.parent(),
        ) {
            (Some(nome), Some(pai)) => {
                resto.push(nome);
                existente = pai.to_path_buf();
            }
            _ => {
                // Nem a raiz existe: normaliza lexicamente.
                let mut out = PathBuf::new();
                for c in p.components() {
                    match c {
                        Component::ParentDir => {
                            out.pop();
                        }
                        Component::CurDir => {}
                        outro => out.push(outro.as_os_str()),
                    }
                }
                return out;
            }
        }
    }
}
