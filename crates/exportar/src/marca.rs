//! Marca de uma pasta criada pelo exportador, com a lista do que ele pôs nela. Só uma pasta marcada
//! e sem nada a mais pode ser trocada por uma exportação nova.

use crate::{ErroExportar, io};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

/// Arquivo da marca, dentro da pasta do jogo.
pub const ARQUIVO: &str = ".evengia-exportacao.json";
const FEITO_POR: &str = "evengia-exportar";

#[derive(Serialize, Deserialize)]
struct Marca {
    feito_por: String,
    /// Arquivos da exportação, relativos à pasta, com `/`.
    arquivos: BTreeSet<String>,
}

fn listar(pasta: &Path) -> Result<BTreeSet<String>, ErroExportar> {
    let mut v = BTreeSet::new();
    for e in walkdir::WalkDir::new(pasta).min_depth(1) {
        let e = e.map_err(|e| io(pasta)(e.into()))?;
        if e.file_type().is_dir() {
            continue;
        }
        let rel = e.path().strip_prefix(pasta).unwrap_or(e.path());
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel != ARQUIVO {
            v.insert(rel);
        }
    }
    Ok(v)
}

/// Marca a pasta pronta.
pub fn escrever(pasta: &Path) -> Result<(), ErroExportar> {
    let m = Marca {
        feito_por: FEITO_POR.into(),
        arquivos: listar(pasta)?,
    };
    let texto = serde_json::to_vec(&m).map_err(|e| ErroExportar::Dados(e.to_string()))?;
    let caminho = pasta.join(ARQUIVO);
    std::fs::write(&caminho, texto).map_err(io(&caminho))
}

/// Por que a pasta não pode ser trocada (`None` = é do exportador e está como ele deixou, a menos
/// de arquivos apagados).
pub fn impedimento(pasta: &Path) -> Result<Option<String>, ErroExportar> {
    let marca = std::fs::read(pasta.join(ARQUIVO))
        .ok()
        .and_then(|b| serde_json::from_slice::<Marca>(&b).ok())
        .filter(|m| m.feito_por == FEITO_POR);
    let Some(m) = marca else {
        return Ok(Some(format!(
            "não foi criada pelo exportador (falta a marca {ARQUIVO})"
        )));
    };
    let a_mais: Vec<String> = listar(pasta)?.difference(&m.arquivos).cloned().collect();
    if a_mais.is_empty() {
        return Ok(None);
    }
    let mostra = a_mais
        .iter()
        .take(5)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Some(format!(
        "tem {} arquivo(s) que o exportador não criou ({mostra}{})",
        a_mais.len(),
        if a_mais.len() > 5 { "..." } else { "" }
    )))
}

/// O zip é de uma exportação: a marca está na única pasta dele.
pub fn zip_do_exportador(zip: &Path) -> bool {
    std::fs::File::open(zip)
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .is_some_and(|z| {
            z.file_names().any(|n| {
                n.is_ok_and(|n| n.split_once('/').is_some_and(|(_, resto)| resto == ARQUIVO))
            })
        })
}
