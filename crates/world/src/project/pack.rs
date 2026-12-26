//! Pacote de projeto `*.evpack`: um zip (deflate) com o manifesto do pacote (`evpack.ron`) e os
//! arquivos do projeto, sem `.evengia/`, caches, `bin/`, `obj/` nem temporários. Datas fixas e
//! ordem de nome: o mesmo projeto gera o mesmo pacote.

use super::{MANIFEST_FILE, ProjectManifest, is_generated_path, project_files};
use crate::error::{WorldError, WorldResult};
use crate::format::{from_ron_str, read_text, to_ron_pretty};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Versão do formato de pacote.
pub const PACK_FORMAT_VERSION: u32 = 1;
/// Nome do manifesto do pacote dentro do zip.
pub const PACK_MANIFEST: &str = "evpack.ron";

/// Manifesto do pacote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackManifest {
    /// Versão do formato de pacote.
    pub formato_pacote: u32,
    /// Versão da engine que empacotou.
    pub versao_engine: String,
    /// Nome do projeto.
    pub projeto: String,
    /// Arquivos (relativos), em ordem.
    pub arquivos: Vec<String>,
    /// Soma dos tamanhos originais, bytes.
    pub bytes: u64,
}

/// Resultado do empacotamento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackReport {
    /// Arquivo gerado.
    pub saida: PathBuf,
    /// Arquivos incluídos.
    pub arquivos: usize,
    /// Bytes originais.
    pub bytes_originais: u64,
    /// Bytes do pacote.
    pub bytes_pacote: u64,
    /// Arquivos e pastas ignorados (estado gerado, caches, temporários, links).
    pub ignorados: Vec<String>,
}

/// Resultado da abertura de um pacote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnpackReport {
    /// Pasta de destino.
    pub destino: PathBuf,
    /// Arquivos extraídos.
    pub arquivos: Vec<String>,
    /// Manifesto do pacote.
    pub manifesto: PackManifest,
}

fn zip_err(e: zip::result::ZipError) -> WorldError {
    WorldError::Projeto(format!("zip: {e}"))
}

/// Lista o que fica de fora do pacote (para relatório).
fn ignored_entries(raiz: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = walkdir::WalkDir::new(raiz)
        .sort_by_file_name()
        .follow_links(false)
        .min_depth(1)
        .into_iter();
    while let Some(Ok(ent)) = it.next() {
        let rel = ent
            .path()
            .strip_prefix(raiz)
            .unwrap_or(ent.path())
            .to_string_lossy()
            .replace('\\', "/");
        if is_generated_path(&rel) {
            out.push(if ent.file_type().is_dir() {
                format!("{rel}/")
            } else {
                rel
            });
            if ent.file_type().is_dir() {
                it.skip_current_dir();
            }
        } else if ent.file_type().is_symlink() {
            out.push(format!("{rel} (link)"));
        }
    }
    out
}

/// Empacota o projeto em `dir` num arquivo `.evpack`.
pub fn pack(dir: &Path, saida: &Path) -> WorldResult<PackReport> {
    let manifesto_txt = read_text(&dir.join(MANIFEST_FILE))?;
    let manifesto = ProjectManifest::from_ron_str(&manifesto_txt)?;
    let saida_abs = std::fs::canonicalize(saida.parent().unwrap_or(Path::new(".")))
        .ok()
        .map(|p| p.join(saida.file_name().unwrap_or_default()));
    let mut arquivos = project_files(dir);
    if let Some(s) = &saida_abs
        && let Ok(raiz) = std::fs::canonicalize(dir)
        && let Ok(rel) = s.strip_prefix(&raiz)
    {
        let rel = rel.to_string_lossy().replace('\\', "/");
        arquivos.retain(|a| *a != rel);
    }
    let mut bytes_originais = 0u64;
    let mut conteudos = Vec::with_capacity(arquivos.len());
    for rel in &arquivos {
        let abs = dir.join(rel);
        let b = std::fs::read(&abs).map_err(|e| WorldError::io(&abs, e))?;
        bytes_originais += b.len() as u64;
        conteudos.push(b);
    }
    let pm = PackManifest {
        formato_pacote: PACK_FORMAT_VERSION,
        versao_engine: crate::ENGINE_VERSION.to_string(),
        projeto: manifesto.nome.clone(),
        arquivos: arquivos.clone(),
        bytes: bytes_originais,
    };
    if let Some(pai) = saida.parent()
        && !pai.as_os_str().is_empty()
    {
        std::fs::create_dir_all(pai).map_err(|e| WorldError::io(pai, e))?;
    }
    let f = std::fs::File::create(saida).map_err(|e| WorldError::io(saida, e))?;
    let mut z = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    z.start_file(PACK_MANIFEST, opts).map_err(zip_err)?;
    z.write_all(to_ron_pretty(&pm)?.as_bytes())
        .map_err(|e| WorldError::io(saida, e))?;
    for (rel, b) in arquivos.iter().zip(&conteudos) {
        z.start_file(rel.as_str(), opts).map_err(zip_err)?;
        z.write_all(b).map_err(|e| WorldError::io(saida, e))?;
    }
    z.finish().map_err(zip_err)?;
    let bytes_pacote = std::fs::metadata(saida)
        .map_err(|e| WorldError::io(saida, e))?
        .len();
    Ok(PackReport {
        saida: saida.to_path_buf(),
        arquivos: arquivos.len(),
        bytes_originais,
        bytes_pacote,
        ignorados: ignored_entries(dir),
    })
}

/// Abre um pacote numa pasta vazia (ou inexistente). Entradas que tentam sair da pasta
/// (`../`, absolutas) são recusadas.
pub fn unpack(arquivo: &Path, destino: &Path) -> WorldResult<UnpackReport> {
    if destino.exists() {
        let mut it = std::fs::read_dir(destino).map_err(|e| WorldError::io(destino, e))?;
        if it.next().is_some() {
            return Err(WorldError::Projeto(format!(
                "a pasta de destino '{}' não está vazia",
                destino.display()
            )));
        }
    }
    std::fs::create_dir_all(destino).map_err(|e| WorldError::io(destino, e))?;
    let f = std::fs::File::open(arquivo).map_err(|e| WorldError::io(arquivo, e))?;
    let mut z = zip::ZipArchive::new(f).map_err(zip_err)?;
    let mut manifesto: Option<PackManifest> = None;
    let mut extraidos = Vec::new();
    for i in 0..z.len() {
        let mut ent = z.by_index(i).map_err(zip_err)?;
        let nome = ent.name().map_err(zip_err)?.to_string();
        let Some(seguro) = ent.enclosed_name() else {
            return Err(WorldError::Projeto(format!(
                "pacote inválido: a entrada '{nome}' sai da pasta do projeto"
            )));
        };
        let mut bytes = Vec::new();
        ent.read_to_end(&mut bytes)
            .map_err(|e| WorldError::io(arquivo, e))?;
        if nome == PACK_MANIFEST {
            let texto = String::from_utf8_lossy(&bytes).to_string();
            let m: PackManifest = from_ron_str(&texto, PACK_MANIFEST)?;
            if m.formato_pacote > PACK_FORMAT_VERSION {
                return Err(WorldError::Versao {
                    formato: "pacote",
                    versao: m.formato_pacote,
                    suportada: PACK_FORMAT_VERSION,
                });
            }
            manifesto = Some(m);
            continue;
        }
        if ent.is_dir() {
            let d = destino.join(&seguro);
            std::fs::create_dir_all(&d).map_err(|e| WorldError::io(&d, e))?;
            continue;
        }
        let alvo = destino.join(&seguro);
        crate::format::write_bytes(&alvo, &bytes)?;
        extraidos.push(seguro.to_string_lossy().replace('\\', "/"));
    }
    let manifesto = manifesto.ok_or_else(|| {
        WorldError::Projeto(format!(
            "'{}' não é um pacote Evengia (falta {PACK_MANIFEST})",
            arquivo.display()
        ))
    })?;
    if !destino.join(MANIFEST_FILE).is_file() {
        return Err(WorldError::Projeto(format!(
            "o pacote não contém {MANIFEST_FILE}"
        )));
    }
    Ok(UnpackReport {
        destino: destino.to_path_buf(),
        arquivos: extraidos,
        manifesto,
    })
}
