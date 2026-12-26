//! `evengia rodar --headless --cena C --segundos N`: simula uma cena sem janela e imprime
//! métricas, eventos e o resultado da partida.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use mcp::fase::{AcaoAgendada, rodar_fase_com};

use super::pasta_do_projeto;

/// `evengia rodar`.
#[derive(Debug, Clone, Args)]
pub struct ArgsRodar {
    /// Pasta do projeto (padrão: a atual ou acima).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Sem janela (o modo com janela é o `evengia-runtime`).
    #[arg(long, default_value_t = true)]
    pub headless: bool,
    /// Cena (padrão: a cena inicial do manifesto).
    #[arg(long)]
    pub cena: Option<String>,
    /// Tempo simulado, s.
    #[arg(long, default_value_t = 10.0)]
    pub segundos: f64,
    /// Semente que substitui a da cena.
    #[arg(long)]
    pub seed: Option<u64>,
    /// Ação agendada `segundo:entidade:acao[:valor[:eixo_x,eixo_y]]` (pode repetir).
    #[arg(long = "acao", value_name = "AÇÃO")]
    pub acoes: Vec<String>,
    /// Eventos listados (a contagem por tipo sai sempre).
    #[arg(long, default_value_t = 30)]
    pub eventos: usize,
    /// Saída em JSON.
    #[arg(long)]
    pub json: bool,
}

fn acao(texto: &str) -> anyhow::Result<AcaoAgendada> {
    let partes: Vec<&str> = texto.split(':').collect();
    if partes.len() < 3 {
        anyhow::bail!("ação `{texto}`: use segundo:entidade:acao[:valor[:x,y]]");
    }
    let eixo = partes
        .get(4)
        .map(|e| {
            let v: Vec<f32> = e.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            [
                v.first().copied().unwrap_or(0.0),
                v.get(1).copied().unwrap_or(0.0),
            ]
        })
        .unwrap_or([0.0, 0.0]);
    Ok(AcaoAgendada {
        segundo: partes[0].parse()?,
        entidade: partes[1].to_string(),
        acao: partes[2].to_string(),
        valor: partes.get(3).map(|v| v.parse()).transpose()?.unwrap_or(1.0),
        eixo,
    })
}

/// Roda e imprime.
pub fn executar(a: ArgsRodar) -> anyhow::Result<ExitCode> {
    if !a.headless {
        anyhow::bail!("o modo com janela é o `evengia-runtime`; use `--headless`");
    }
    let raiz = pasta_do_projeto(a.projeto.clone())?;
    let acoes = a
        .acoes
        .iter()
        .map(|t| acao(t))
        .collect::<anyhow::Result<Vec<_>>>()?;
    // com as políticas ONNX dos corpos `ia:<arquivo.onnx>` (a `api` não as conhece)
    let r = rodar_fase_com(
        &raiz,
        a.cena.as_deref(),
        a.segundos,
        a.seed,
        &acoes,
        a.eventos,
        Some(agents::politicas::fabrica()),
    )
    .map_err(|e| anyhow::anyhow!(e))?;
    if a.json {
        println!("{}", serde_json::to_string_pretty(&r)?);
    } else {
        println!("{}", r.texto());
        for e in &r.eventos {
            println!(
                "  [{:>6}] {:.2} s {} {}{}",
                e.passo,
                e.tempo_s,
                e.tipo,
                e.origem,
                if e.alvo.is_empty() {
                    String::new()
                } else {
                    format!(" → {}", e.alvo)
                }
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}
