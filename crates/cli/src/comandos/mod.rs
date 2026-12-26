//! Subcomandos do `evengia`.

pub mod bench;
pub mod dist;
pub mod eras;
pub mod exportar;
pub mod materiais;
pub mod mundo;
pub mod playtest;
pub mod projeto;
pub mod registro;
pub mod rodar;
pub mod servidor;
pub mod teto;
pub mod validar;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context as _;

/// Pasta do projeto: a dada, ou a que tem `projeto.evengia.ron` subindo a partir da atual.
pub fn pasta_do_projeto(informada: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    let p = mcp::launcher::descobrir_projeto(informada)?;
    if !p.join(world::project::MANIFEST_FILE).is_file() {
        anyhow::bail!(
            "`{}` não é um projeto Evengia (falta {}); crie um com `evengia novo <pasta>`",
            p.display(),
            world::project::MANIFEST_FILE
        );
    }
    Ok(p)
}

/// Tamanho de um arquivo ou pasta (recursivo), em bytes.
pub fn tamanho(caminho: &Path) -> u64 {
    walkdir::WalkDir::new(caminho)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// Bytes em texto legível (KiB, MiB, GiB).
pub fn bytes_legiveis(b: u64) -> String {
    let f = b as f64;
    if f >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.2} GiB", f / (1024.0 * 1024.0 * 1024.0))
    } else if f >= 1024.0 * 1024.0 {
        format!("{:.1} MiB", f / (1024.0 * 1024.0))
    } else if f >= 1024.0 {
        format!("{:.1} KiB", f / 1024.0)
    } else {
        format!("{b} B")
    }
}

/// Grava JSON bonito num arquivo, criando a pasta.
pub fn gravar_json(caminho: &Path, valor: &serde_json::Value) -> anyhow::Result<()> {
    if let Some(p) = caminho.parent() {
        std::fs::create_dir_all(p).with_context(|| format!("criar {}", p.display()))?;
    }
    std::fs::write(caminho, serde_json::to_string_pretty(valor)? + "\n")
        .with_context(|| format!("gravar {}", caminho.display()))
}

/// Sinal ligado pelo primeiro Ctrl+C, para o comando parar com ordem; o segundo encerra na hora.
pub fn ao_interromper() -> anyhow::Result<Arc<AtomicBool>> {
    let sinal = Arc::new(AtomicBool::new(false));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let s = Arc::clone(&sinal);
    std::thread::Builder::new()
        .name("evengia-ctrl-c".into())
        .spawn(move || {
            rt.block_on(async {
                if tokio::signal::ctrl_c().await.is_err() {
                    return;
                }
                eprintln!("Interrompendo... (Ctrl+C de novo encerra na hora)");
                s.store(true, Ordering::Relaxed);
                if tokio::signal::ctrl_c().await.is_ok() {
                    std::process::exit(130);
                }
            });
        })?;
    Ok(sinal)
}
