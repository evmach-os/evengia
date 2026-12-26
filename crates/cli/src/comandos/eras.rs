//! `evengia eras --anos N`: avança o mundo agregado de um projeto (clima, vegetação, populações)
//! e, com `--snapshot`, grava a era na linha do tempo.

use std::path::PathBuf;
use std::process::ExitCode;

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use clap::Args;

use super::pasta_do_projeto;

/// `evengia eras`.
#[derive(Debug, Clone, Args)]
pub struct ArgsEras {
    /// Pasta do projeto (padrão: a atual ou acima).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Cena (padrão: a cena inicial).
    #[arg(long)]
    pub cena: Option<String>,
    /// Anos simulados.
    #[arg(long)]
    pub anos: f64,
    /// Grava ao fim um snapshot com este nome (e a era na linha do tempo).
    #[arg(long)]
    pub snapshot: Option<String>,
    /// Saída em JSON.
    #[arg(long)]
    pub json: bool,
}

/// Avança e imprime o relatório.
pub fn executar(a: ArgsEras) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.projeto.clone())?;
    let mut cfg = EngineConfig::new(&raiz, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    if let Some(c) = &a.cena {
        cfg = cfg.with_scene(c);
    }
    let mut e = Engine::open(cfg).map_err(|x| anyhow::anyhow!("a engine não abriu: {x}"))?;
    let r = e.fast_forward(a.anos, a.snapshot.as_deref());
    e.close();
    let r = r.map_err(|x| anyhow::anyhow!("{x}"))?;
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "anos": a.anos,
                "segundos_parede": r.segundos_parede,
                "anos_mundo": r.estado.anos_mundo,
                "snapshot": r.snapshot.as_ref().map(|p| p.display().to_string()),
                "relatorio": r.relatorio,
            }))?
        );
    } else {
        println!(
            "{} ano(s) em {:.2} s: {} blocos, {} passos de física, ano final {} ({}); mundo com {:.1} anos",
            a.anos,
            r.segundos_parede,
            r.relatorio.blocos,
            r.relatorio.passos_fisica,
            r.relatorio.ano_final,
            r.relatorio.relogio,
            r.estado.anos_mundo
        );
        if !r.relatorio.eras.is_empty() {
            println!("Eras: {}", r.relatorio.eras.join(", "));
        }
        if let Some(p) = &r.snapshot {
            println!("Snapshot: {}", p.display());
        }
    }
    Ok(ExitCode::SUCCESS)
}
