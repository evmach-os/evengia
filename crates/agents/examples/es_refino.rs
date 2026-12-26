//! Estratégia de evolução (OpenAI-ES, amostragem antitética) no pêndulo, e o mesmo algoritmo como
//! aprendizado individual: um indivíduo refina a política herdada durante a vida, o que aprendeu
//! vira um traço cultural, e um irmão com a mesma herança melhora só por imitação.
//!
//! `cargo run -p agents --release --example es_refino [iterações]`

use agents::envs::{Pendulo, PenduloConfig};
use agents::{
    Activation, CulturalMemory, CultureConfig, EsConfig, EvolutionStrategy, Mlp, mean_return,
    refine,
};
use sim_core::DetRng;
use std::time::Instant;

fn aptidao(mlp: &Mlp, seed: u64) -> f32 {
    let mut env = Pendulo::new(PenduloConfig::default());
    mean_return(&mut env, mlp, seed, 3)
}

/// Avaliação fixa (20 episódios) para comparar políticas.
fn avalia(mlp: &Mlp) -> f32 {
    let mut env = Pendulo::new(PenduloConfig::default());
    mean_return(&mut env, mlp, 777, 20)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let iteracoes: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(60);
    let mut rng = DetRng::new(5);
    let inicio = Mlp::with_hidden(3, &[16], 1, Activation::Tanh, Activation::Tanh, &mut rng)?;
    let config = EsConfig {
        pairs: 24,
        sigma: 0.1,
        learning_rate: 0.05,
        ..EsConfig::default()
    };
    println!(
        "OpenAI-ES: {} pares antitéticos (+ centro), sigma {}, Adam lr {}, {iteracoes} iterações",
        config.pairs, config.sigma, config.learning_rate
    );
    let t = Instant::now();
    let mut es = EvolutionStrategy::new(config.clone(), &inicio, 11);
    println!("iteração | centro   | média    | melhor   | |grad|");
    for i in 0..iteracoes {
        let s = es.step(aptidao);
        if i % 5 == 0 || i + 1 == iteracoes {
            println!(
                "{:8} | {:8.1} | {:8.1} | {:8.1} | {:.3}",
                s.iteration,
                s.center.unwrap_or(f32::NAN),
                s.mean,
                s.best,
                s.grad_norm
            );
        }
    }
    let antes = avalia(&inicio);
    let depois = avalia(&es.policy());
    println!(
        "avaliação fixa: início {antes:.1} → centro final {depois:.1} ({:.1} s)",
        t.elapsed().as_secs_f64()
    );

    // Determinismo da ES.
    let mut outra = EvolutionStrategy::new(config.clone(), &inicio, 11);
    outra.run(5, aptidao);
    let mut ref5 = EvolutionStrategy::new(config.clone(), &inicio, 11);
    ref5.run(5, aptidao);
    println!(
        "mesmo seed, 5 iterações duas vezes: {}",
        if outra.policy() == ref5.policy() {
            "políticas idênticas"
        } else {
            "DIFERENTES"
        }
    );

    // Aprendizado individual + cultura.
    println!("\n-- aprendizado durante a vida e cultura --");
    let mut genes = DetRng::new(77);
    let herdada = Mlp::with_hidden(3, &[16], 1, Activation::Tanh, Activation::Tanh, &mut genes)?;
    let vida = EsConfig {
        pairs: 12,
        eval_center: false,
        ..config.clone()
    };
    let r = refine(&herdada, &vida, 25, 2024, aptidao);
    println!(
        "indivíduo 1: política herdada {:.1} → refinada {:.1} (ganho {:.1}, medido no mesmo seed)",
        r.initial_fitness,
        r.final_fitness,
        r.gain()
    );
    let mut cultura = CulturalMemory::new(CultureConfig {
        fidelity: 1.0,
        noise: 0.0,
        ..CultureConfig::default()
    });
    let traco = cultura.record(1, 0, "pendulo", &herdada, &r.policy, r.gain());
    println!(
        "traço cultural gravado: {traco:?} (|delta| = {:.3})",
        cultura
            .traits()
            .first()
            .map(|t| t.delta.norm())
            .unwrap_or(0.0)
    );
    let mut irmao = herdada.clone();
    let imitado = cultura.imitate(&mut irmao, "pendulo", &mut DetRng::new(3));
    println!(
        "indivíduo 2 (mesma herança, sem treinar) imitou {imitado:?}: {:.1} → {:.1} na avaliação fixa",
        avalia(&herdada),
        avalia(&irmao)
    );
    Ok(())
}
