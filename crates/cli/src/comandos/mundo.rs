//! `evengia mundo`: gera um mundo (relevo por regiões, rios e lagos, estradas, vilas, vegetação e
//! rochas) e grava como cena do projeto, editável no compositor.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context as _;
use clap::Args;
use generators::worldgen::{WorldGenParams, WorldPlan};

use super::pasta_do_projeto;

/// `evengia mundo`.
#[derive(Debug, Clone, Args)]
pub struct ArgsMundo {
    /// Pasta do projeto (padrão: a atual ou acima).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Cena de saída, relativa ao projeto.
    #[arg(long, default_value = "cenas/mundo.scene.ron")]
    pub saida: String,
    /// Semente.
    #[arg(long)]
    pub seed: Option<u64>,
    /// Lado do mundo, m.
    #[arg(long)]
    pub tamanho: Option<f32>,
    /// Arquivo de parâmetros do gerador (RON ou JSON de `WorldGenParams`).
    #[arg(long)]
    pub params: Option<PathBuf>,
    /// Troca a cena se já existir.
    #[arg(long)]
    pub sobrescrever: bool,
}

/// Gera e grava.
pub fn executar(a: ArgsMundo) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.projeto.clone())?;
    let (proj, _) = world::Project::open(&raiz)?;
    if !a.saida.ends_with(".scene.ron") {
        anyhow::bail!("a cena precisa terminar em .scene.ron");
    }
    let destino = proj.resolve(&a.saida).map_err(|e| anyhow::anyhow!("{e}"))?;
    if destino.exists() && !a.sobrescrever {
        anyhow::bail!("{} já existe; use --sobrescrever", a.saida);
    }
    let mut params = match &a.params {
        Some(p) => {
            let texto =
                std::fs::read_to_string(p).with_context(|| format!("ler {}", p.display()))?;
            if p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                serde_json::from_str::<WorldGenParams>(&texto)?
            } else {
                ron::from_str_compat(&texto)?
            }
        }
        None => WorldGenParams::default(),
    };
    if let Some(s) = a.seed {
        params.seed = s;
    }
    if let Some(t) = a.tamanho {
        params.tamanho_m = t;
    }
    let inicio = Instant::now();
    let plano =
        WorldPlan::generate(&params).map_err(|e| anyhow::anyhow!("geração de mundo: {e}"))?;
    let t_plano = inicio.elapsed().as_secs_f64();
    let cena = world::worldgen::plan_to_scene::<game::GameRules>(&plano, &params);
    if let Some(p) = destino.parent() {
        std::fs::create_dir_all(p)?;
    }
    cena.save(&destino)?;
    let mut por_tipo: std::collections::BTreeMap<&str, usize> = Default::default();
    for e in &cena.entidades {
        *por_tipo.entry(e.kind.name()).or_default() += 1;
    }
    println!(
        "Mundo {:.0} m (seed {}) gerado em {:.2} s (plano {:.2} s) → {}: {} entidades ({})",
        params.tamanho_m,
        params.seed,
        inicio.elapsed().as_secs_f64(),
        t_plano,
        a.saida,
        cena.entidades.len(),
        por_tipo
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(ExitCode::SUCCESS)
}

/// RON com as opções da engine (`Some(..)` implícito).
mod ron {
    pub fn from_str_compat<T: serde::de::DeserializeOwned>(texto: &str) -> anyhow::Result<T> {
        world::format::from_ron_str(texto, "parâmetros").map_err(|e| anyhow::anyhow!("{e}"))
    }
}
