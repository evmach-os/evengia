//! Inferência em lote: 4096 agentes × MLP 32 → 64 → 64 → 8, na GPU (wgpu) e na CPU (sequencial e
//! rayon), com o tempo por passo e o erro máximo GPU × CPU. Também confere as quatro ativações e um
//! lote grande (65 536 agentes).
//!
//! `cargo run -p agents --release --example gpu_lote`

use agents::gpu::{BatchInference, BatchPolicy};
use agents::{Activation, BatchScratch, Mlp, MlpShape};
use sim_core::DetRng;
use std::time::Instant;

fn mede<F: FnMut()>(passos: u32, mut f: F) -> f64 {
    for _ in 0..5 {
        f();
    }
    let t = Instant::now();
    for _ in 0..passos {
        f();
    }
    t.elapsed().as_secs_f64() * 1000.0 / passos as f64
}

fn erro_max(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max)
}

fn compara(nome: &str, mlp: &Mlp, agentes: usize, passos: u32, rng: &mut DetRng) {
    let entrada: Vec<f32> = (0..agentes * mlp.inputs())
        .map(|_| rng.range_f32(-2.0, 2.0))
        .collect();
    let mut seq = vec![0.0f32; agentes * mlp.outputs()];
    let mut par = vec![0.0f32; agentes * mlp.outputs()];
    let mut gpu = vec![0.0f32; agentes * mlp.outputs()];
    let mut s1 = BatchScratch::default();
    let mut s2 = BatchScratch::default();
    let t_seq = mede(passos, || mlp.forward_batch(&entrada, &mut seq, &mut s1));
    let t_par = mede(passos, || {
        mlp.forward_batch_par(&entrada, &mut par, &mut s2)
    });
    let iguais = seq
        .iter()
        .zip(&par)
        .all(|(a, b)| a.to_bits() == b.to_bits());
    println!(
        "\n== {nome}: {agentes} agentes, rede {:?} ({} parâmetros)",
        mlp.shape().sizes(),
        mlp.num_params()
    );
    println!("  CPU sequencial : {t_seq:8.3} ms/passo");
    println!(
        "  CPU rayon      : {t_par:8.3} ms/passo  (idêntico ao sequencial bit a bit: {})",
        if iguais { "sim" } else { "NÃO" }
    );
    match BatchInference::new(mlp, agentes) {
        Ok(mut g) => {
            let mut erro = None;
            let t_gpu = mede(passos, || {
                if let Err(e) = g.run(&entrada, &mut gpu) {
                    erro = Some(e);
                }
            });
            if let Some(e) = erro {
                println!("  GPU falhou: {e}");
                return;
            }
            println!(
                "  GPU            : {t_gpu:8.3} ms/passo  ({}; inclui envio das observações e leitura das ações)",
                g.adapter_name()
            );
            println!("  erro máximo GPU × CPU: {:.3e}", erro_max(&gpu, &seq));
        }
        Err(e) => println!("  sem GPU ({e}): fica só a CPU"),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut rng = DetRng::new(2026);
    let principal = Mlp::with_hidden(
        32,
        &[64, 64],
        8,
        Activation::Tanh,
        Activation::Tanh,
        &mut rng,
    )?;
    compara("política 64-64 (tanh)", &principal, 4096, 200, &mut rng);

    let mista = Mlp::random(
        MlpShape::new(
            &[20, 48, 40, 24, 6],
            &[
                Activation::Relu,
                Activation::Sigmoid,
                Activation::Linear,
                Activation::Tanh,
            ],
        )?,
        &mut rng,
    );
    compara(
        "as quatro ativações (relu, sigmoid, linear, tanh)",
        &mista,
        1000,
        50,
        &mut rng,
    );

    compara("lote grande", &principal, 65_536, 20, &mut rng);

    let p = BatchPolicy::new(&principal, 4096);
    println!("\nBatchPolicy escolheu: {}", p.backend());
    let cpu = BatchPolicy::cpu(&principal);
    println!("BatchPolicy forçada na CPU: {}", cpu.backend());
    Ok(())
}
