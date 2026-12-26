//! Verifica os projetos de exemplo de `exemplos/`: valida todos os arquivos de cada projeto
//! (manifesto, cenas, prefabs, análise da fase, UI, materiais, controles, música, áudios das
//! falas, políticas e scripts C#) e roda cada um sem janela (`api::Engine` em modo headless)
//! num roteiro que confere o que o projeto demonstra: as fases são vencidas por uma sequência de
//! ações nomeadas (as mesmas do controle) e perdidas por outra; as cenas de simulação rodam e
//! medem o que interessa (chuva, lama, fogo, rio, níveis de detalhe, eras, corpos).
//!
//! Cada projeto é copiado para `<CARGO_TARGET_DIR>/exemplos-verif/<nome>` antes de rodar, para não
//! deixar caches, snapshots e eras na pasta do exemplo.
//!
//! `cargo run -p exemplos-verif --release --example verificar_projetos -- [projeto...] [--so-validar]`
//!
//! Sem nomes, verifica todos, inclusive os modelos de `templates/jogos/` (nome da pasta), cujas
//! partidas `testes/*.partida.ron` são jogadas até a vitória e até a derrota. Termina com código 1 se algum projeto tiver erro.

#[path = "verificar/mod.rs"]
mod verificar;

use exemplos_verif::partida::{Partida, jogar, partidas_do_projeto};
use exemplos_verif::{copiar_projeto, modelos_de_jogo, pasta_exemplos, pasta_trabalho, validacao};
use std::path::Path;
use std::time::Instant;

const PROJETOS: &[&str] = &[
    "fase-2d",
    "fase-3d",
    "vale-v1",
    "criatura",
    "mundo-aberto",
    "eras",
    "humano",
];

/// Valida um modelo de jogo e joga as partidas dele. Devolve as falhas.
fn verificar_modelo(origem: &Path, nome: &str, so_validar: bool) -> Vec<String> {
    let pasta = match copiar_projeto(origem, &pasta_trabalho(nome)) {
        Ok(p) => p,
        Err(e) => return vec![format!("{nome}: cópia falhou: {e}")],
    };
    let rel = validacao::validar(&pasta);
    rel.imprimir();
    if !rel.ok() {
        return vec![format!("{nome}: {} erro(s) de validação", rel.erros.len())];
    }
    if so_validar {
        return Vec::new();
    }
    let mut falhas = Vec::new();
    for arquivo in partidas_do_projeto(&pasta) {
        let qual = arquivo
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        match Partida::carregar(&arquivo).and_then(|p| jogar(&pasta, &p)) {
            Ok(s) => println!(
                "    [ok] {qual}: {} em {:.1} s de jogo ({:.1} s de parede)",
                s.resultado(),
                s.tempo(),
                s.parede_s
            ),
            Err(e) => {
                println!("    [FALHOU] {qual}: {e:#}");
                falhas.push(format!("{nome}/{qual}: {e:#}"));
            }
        }
    }
    falhas
}

fn main() {
    println!("{}", exemplos_verif::qual_arvore());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let so_validar = args.iter().any(|a| a == "--so-validar");
    let todos = args.iter().all(|a| a.starts_with("--"));
    let modelos: Vec<String> = args
        .iter()
        .filter(|a| !PROJETOS.contains(&a.as_str()) && !a.starts_with("--"))
        .cloned()
        .collect();
    let nomes: Vec<&str> = {
        let pedidos: Vec<&str> = args
            .iter()
            .filter(|a| !a.starts_with("--") && !modelos.contains(a))
            .map(String::as_str)
            .collect();
        if todos { PROJETOS.to_vec() } else { pedidos }
    };
    let mut falhas: Vec<String> = Vec::new();
    for nome in nomes {
        let origem = pasta_exemplos().join(nome);
        println!("\n==================== {nome} ====================");
        if !origem.join("projeto.evengia.ron").is_file() {
            println!("  ERRO  projeto não encontrado em {}", origem.display());
            falhas.push(format!("{nome}: não encontrado"));
            continue;
        }
        // Valida e roda uma cópia: abrir o projeto reconstrói os caches em `.evengia/`.
        let pasta = match copiar_projeto(&origem, &pasta_trabalho(nome)) {
            Ok(p) => p,
            Err(e) => {
                falhas.push(format!("{nome}: cópia falhou: {e}"));
                continue;
            }
        };
        let rel = validacao::validar(&pasta);
        rel.imprimir();
        if !rel.ok() {
            falhas.push(format!("{nome}: {} erro(s) de validação", rel.erros.len()));
            continue;
        }
        if so_validar {
            continue;
        }
        let t0 = Instant::now();
        let r = match nome {
            "fase-2d" => verificar::fase_2d::rodar(&pasta),
            "fase-3d" => verificar::fase_3d::rodar(&pasta),
            "vale-v1" => verificar::vale_v1::rodar(&pasta),
            "criatura" => verificar::criatura::rodar(&pasta),
            "mundo-aberto" => verificar::mundo_aberto::rodar(&pasta),
            "eras" => verificar::eras::rodar(&pasta),
            "humano" => verificar::humano::rodar(&pasta),
            outro => Err(anyhow::anyhow!("sem roteiro de verificação para '{outro}'")),
        };
        match r {
            Ok(checagens) => {
                let ruins: Vec<_> = checagens.iter().filter(|c| !c.ok).collect();
                println!(
                    "\n  conferências de {nome} ({:.1} s de parede):",
                    t0.elapsed().as_secs_f64()
                );
                for c in checagens.iter().filter(|c| c.ok) {
                    println!("    [ok] {}", c.texto);
                }
                if !ruins.is_empty() {
                    println!("  reprovadas:");
                }
                // o motivo vai também para o resumo, que é o que se lê no fim
                for c in &ruins {
                    println!("    [FALHOU] {}", c.texto);
                    falhas.push(format!(
                        "{nome}: {} ({} de {} conferências passaram)",
                        c.texto,
                        checagens.len() - ruins.len(),
                        checagens.len()
                    ));
                }
            }
            Err(e) => {
                println!("  ERRO  {e:#}");
                falhas.push(format!("{nome}: {e:#}"));
            }
        }
    }
    if todos || !modelos.is_empty() {
        for m in modelos_de_jogo() {
            let nome = m
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if todos || modelos.contains(&nome) {
                println!("\n==================== modelo {nome} ====================");
                falhas.extend(verificar_modelo(&m, &nome, so_validar));
            }
        }
    }
    println!("\n==================== resumo ====================");
    if falhas.is_empty() {
        println!("todos os projetos verificados sem erro");
    } else {
        for f in &falhas {
            println!("  FALHA  {f}");
        }
        std::process::exit(1);
    }
}
