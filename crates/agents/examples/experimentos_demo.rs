//! Experimentos em segundo plano: num projeto de exemplo, inicia ao mesmo tempo uma
//! neuroevolução e uma estratégia de evolução no pêndulo (núcleo do `agents`), um teste
//! automático da fase de exemplo e um avanço de eras da cena inicial; acompanha o progresso,
//! para uma neuroevolução longa no meio, espera os outros, lê resultados, métricas e artefatos
//! (`.onnx`, relatório e PNGs do teste, replays, snapshots) e reabre o gerenciador para mostrar
//! que tudo ficou persistido em `<projeto>/.evengia/experimentos/<id>/`.
//!
//! `cargo run -p agents --release --features construcao --example experimentos_demo`

#[path = "playtest_comum/mod.rs"]
mod comum;

use agents::experimentos::{
    ConfigEras, ConfigEs, ConfigNeuro, Experimentos, Situacao, TipoExperimento,
};
use agents::playtest::PlaytestConfig;
use agents::{EsConfig, MutationConfig, PopulationConfig, Selection};
use std::time::{Duration, Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = comum::pasta_saida()
        .join("experimentos_exemplos")
        .join("projeto");
    comum::projeto_vila(&dir)?;
    let ex = Experimentos::abrir(&dir)?;
    println!("experimentos em {}", ex.pasta().display());

    let populacao = PopulationConfig {
        size: 48,
        elitism: 2,
        selection: Selection::Truncation { fraction: 0.2 },
        mutation: MutationConfig {
            sigma: 0.1,
            rate: 1.0,
            adaptive: false,
            ..MutationConfig::default()
        },
        ..PopulationConfig::default()
    };
    let neuro = ex.iniciar(TipoExperimento::Neuroevolucao(ConfigNeuro {
        geracoes: 25,
        populacao: populacao.clone(),
        ..ConfigNeuro::default()
    }))?;
    let es = ex.iniciar(TipoExperimento::Estrategia(ConfigEs {
        iteracoes: 20,
        es: EsConfig {
            pairs: 24,
            ..EsConfig::default()
        },
        ..ConfigEs::default()
    }))?;
    let mut pt = PlaytestConfig::new(&dir);
    pt.cena = Some("cenas/fase_vila.scene.ron".into());
    pt.partidas = 32;
    pt.tempo_max_s = 60.0;
    pt.seed = 5;
    // Divide a máquina com o treino que roda ao mesmo tempo (o pool global do rayon).
    pt.threads = 2;
    let teste = ex.iniciar(TipoExperimento::Playtest(pt))?;
    let eras = ex.iniciar(TipoExperimento::Eras(ConfigEras {
        cena: Some("cenas/inicial.scene.ron".into()),
        anos_por_bloco: 2.0,
        blocos: 4,
        seed: Some(3),
        snapshot_a_cada: 2,
    }))?;
    let longa = ex.iniciar(TipoExperimento::Neuroevolucao(ConfigNeuro {
        geracoes: 100_000,
        populacao,
        seed: 7,
        ..ConfigNeuro::default()
    }))?;
    println!("iniciados: {neuro}, {es}, {teste}, {eras}, {longa}");

    // Acompanha; a neuroevolução longa é parada depois de alguns segundos.
    let t0 = Instant::now();
    let mut parada = false;
    loop {
        std::thread::sleep(Duration::from_millis(1500));
        let estados = ex.listar();
        println!("--- {:.1} s", t0.elapsed().as_secs_f64());
        for e in &estados {
            println!(
                "  {:<34} {:<11} {:>5.1}% ({}/{}) {}",
                e.id,
                format!("{:?}", e.situacao),
                e.progresso * 100.0,
                e.etapa,
                e.total,
                e.mensagem
            );
        }
        if !parada && t0.elapsed() > Duration::from_secs(4) {
            let e = ex.parar(&longa)?;
            println!("  pedido para parar '{}' (etapa {})", e.id, e.etapa);
            parada = true;
        }
        let rodando = estados
            .iter()
            .filter(|e| e.situacao == Situacao::Rodando)
            .count();
        if parada && rodando == 0 {
            break;
        }
        if t0.elapsed() > Duration::from_secs(1800) {
            return Err("os experimentos demoraram demais".into());
        }
    }
    for id in [&neuro, &es, &teste, &eras, &longa] {
        let e = ex.esperar(id, Duration::from_secs(60))?;
        let r = ex.resultado(id)?;
        println!(
            "\n{} — {:?} em {:.1} s, {} métricas, {} artefatos",
            e.id,
            e.situacao,
            e.duracao_s,
            r.metricas.len(),
            r.artefatos.len()
        );
        if let Some(resumo) = &r.resumo {
            let mut txt = serde_json::to_string(resumo)?;
            if txt.len() > 400 {
                let mut corte = 400;
                while !txt.is_char_boundary(corte) {
                    corte -= 1;
                }
                txt.truncate(corte);
                txt.push('…');
            }
            println!("  resumo: {txt}");
        }
        for a in r.artefatos.iter().take(6) {
            println!("  artefato: {}", a.display());
        }
        if r.artefatos.len() > 6 {
            println!("  ... e mais {}", r.artefatos.len() - 6);
        }
        if let Some(err) = &e.erro {
            println!("  erro: {err}");
        }
    }
    drop(ex);
    // Reabre: tudo vem do disco.
    let ex2 = Experimentos::abrir(&dir)?;
    let lista = ex2.listar();
    println!("\nreaberto do disco: {} experimentos", lista.len());
    for e in &lista {
        println!("  {} {:?} {:.0}%", e.id, e.situacao, e.progresso * 100.0);
    }
    let ok = lista
        .iter()
        .filter(|e| e.situacao == Situacao::Concluido)
        .count()
        == 4
        && lista
            .iter()
            .any(|e| e.id == longa && e.situacao == Situacao::Cancelado);
    if !ok {
        return Err("situações finais inesperadas".into());
    }
    Ok(())
}
