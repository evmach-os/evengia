//! Neuroevolução nativa no pêndulo invertido (sobre o `sim-core`): a aptidão por geração sobe; a
//! mesma semente rodada de novo dá exatamente o mesmo resultado; um checkpoint no meio do caminho
//! retomado chega ao mesmo fim; o campeão é exportado em ONNX.
//!
//! `cargo run -p agents --release --example neuroevolucao [gerações]`

use agents::envs::{Pendulo, PenduloConfig};
use agents::{
    Activation, Mlp, MutationConfig, Population, PopulationConfig, Selection, mean_return,
};
use sim_core::DetRng;
use std::path::PathBuf;
use std::time::Instant;

/// Aptidão: retorno médio de 3 episódios do pêndulo (seeds derivados do seed da geração).
fn aptidao(mlp: &Mlp, seed: u64) -> f32 {
    let mut env = Pendulo::new(PenduloConfig::default());
    mean_return(&mut env, mlp, seed, 3)
}

fn config() -> PopulationConfig {
    PopulationConfig {
        size: 96,
        elitism: 2,
        selection: Selection::Truncation { fraction: 0.2 },
        mutation: MutationConfig {
            sigma: 0.1,
            rate: 1.0,
            adaptive: false,
            ..MutationConfig::default()
        },
        crossover_rate: 0.0,
        speciation: None,
        shared_seed: true,
    }
}

/// Pasta de saída: a do build (`target/a-ai`), três níveis acima do executável
/// (`target/a-ai/<perfil>/examples/`).
fn pasta_saida() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-ai"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let geracoes: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(80);
    let seed = 42;
    let mut rng = DetRng::new(1);
    let modelo = Mlp::with_hidden(3, &[16], 1, Activation::Tanh, Activation::Tanh, &mut rng)?;
    println!(
        "Pêndulo invertido: população {}, rede {:?} ({} parâmetros), {geracoes} gerações, {} fios",
        config().size,
        modelo.shape().sizes(),
        modelo.num_params(),
        rayon::current_num_threads()
    );

    let t = Instant::now();
    let mut pop = Population::new(config(), &modelo, seed)?;
    let meio = geracoes / 2;
    let checkpoint = pasta_saida().join("neuro_checkpoint.json");
    println!("geração | melhor   | média    | mediana  | sigma  | taxa");
    for g in 0..geracoes {
        if g == meio {
            pop.save_checkpoint(&checkpoint)?;
        }
        let s = pop.evolve(aptidao);
        println!(
            "{:7} | {:8.1} | {:8.1} | {:8.1} | {:.4} | {:.3}",
            s.generation, s.best, s.mean, s.median, s.mean_sigma, s.mean_rate
        );
    }
    let duracao = t.elapsed().as_secs_f64();
    let h = pop.history();
    let ini = &h[0];
    let fim = &h[h.len() - 1];
    println!(
        "\nmédia {:.1} → {:.1}, melhor {:.1} → {:.1} em {duracao:.1} s ({:.0} episódios/s)",
        ini.mean,
        fim.mean,
        ini.best,
        fim.best,
        (geracoes as f64 * config().size as f64 * 3.0) / duracao
    );

    // Mesmo seed de novo: tem que dar exatamente o mesmo.
    let mut de_novo = Population::new(config(), &modelo, seed)?;
    de_novo.run(geracoes, aptidao);
    let igual = de_novo.state_hash() == pop.state_hash() && de_novo.history() == pop.history();
    println!(
        "mesmo seed duas vezes → hash {:016x} e {:016x}: {}",
        pop.state_hash(),
        de_novo.state_hash(),
        if igual { "idênticos" } else { "DIFERENTES" }
    );

    // Retomada do checkpoint gravado no meio.
    let mut retomada = Population::load_checkpoint(&checkpoint)?;
    retomada.run(geracoes - meio, aptidao);
    println!(
        "checkpoint da geração {meio} retomado → hash {:016x}: {}",
        retomada.state_hash(),
        if retomada.state_hash() == pop.state_hash() {
            "igual ao da execução contínua"
        } else {
            "DIFERENTE"
        }
    );

    // A elite final e o campeão (melhor nota numa geração) contra uma política aleatória, em
    // 20 episódios que nenhum deles viu.
    let campeao = pop.champion().ok_or("sem campeão")?;
    let elite = &pop.individuals()[0].mlp;
    let aleatoria = Mlp::random(modelo.shape().clone(), &mut DetRng::new(99));
    let mut env = Pendulo::new(PenduloConfig::default());
    let r_e = mean_return(&mut env, elite, 123_456, 20);
    let r_c = mean_return(&mut env, &campeao.mlp, 123_456, 20);
    let r_a = mean_return(&mut env, &aleatoria, 123_456, 20);
    println!(
        "20 episódios novos: elite final {r_e:.1}; campeão (geração {}) {r_c:.1}; política aleatória {r_a:.1}",
        campeao.generation
    );
    let arquivo = pasta_saida().join("pendulo_elite.onnx");
    agents::onnx::save(elite, &arquivo)?;
    let volta = agents::onnx::load(&arquivo)?;
    println!(
        "elite exportada em {} ({} bytes); reimportada igual: {}",
        arquivo.display(),
        std::fs::metadata(&arquivo)?.len(),
        &volta == elite
    );
    if !igual {
        return Err("a neuroevolução não foi determinística".into());
    }
    Ok(())
}
