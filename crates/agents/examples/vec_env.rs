//! Lote de ambientes: 256 pêndulos (sobre o `sim-core`) e 256 carrinhos avançados em paralelo,
//! com reinício automático; buffers publicados num arquivo mapeado (layout `EVAG`) e lidos de
//! volta como faria outro processo; snapshot e restauração para repetir um trecho de episódio.
//!
//! `cargo run -p agents --release --example vec_env`

use agents::envs::{self, EnvParams};
use agents::{SharedBuffers, VecEnv};
use std::path::PathBuf;
use std::time::Instant;

/// Controlador de energia para o pêndulo: sobe balançando e equilibra no topo com PD.
/// Com θ medido a partir do topo, `E = ½ω² + g·cos θ` e `dE/dt = τ·ω`: para ganhar energia, o
/// torque acompanha o sinal de ω.
fn controle_pendulo(obs: &[f32], acao: &mut [f32]) {
    let (c, s, w) = (obs[0], obs[1], obs[2]);
    let theta = s.atan2(c);
    if c > 0.95 {
        acao[0] = (-20.0 * theta - 6.0 * w).clamp(-4.0, 4.0);
    } else {
        let e = 0.5 * w * w + 9.81 * c;
        let sinal = if w >= 0.0 { 1.0 } else { -1.0 };
        acao[0] = (sinal * 4.0 * (9.81 - e)).clamp(-4.0, 4.0);
    }
}

/// Controlador linear para o carrinho.
fn controle_carrinho(obs: &[f32], acao: &mut [f32]) {
    let u = 0.1 * obs[0] + 0.3 * obs[1] + 4.0 * obs[2] + 0.8 * obs[3];
    acao[0] = u.clamp(-1.0, 1.0);
}

fn roda(
    nome: &str,
    n: usize,
    passos: u32,
    controle: fn(&[f32], &mut [f32]),
) -> Result<VecEnv, Box<dyn std::error::Error>> {
    let mut lote = VecEnv::make(nome, n, &EnvParams::new(), 9)?;
    lote.reset();
    let (od, ad) = (lote.obs_dim(), lote.act_dim());
    let mut acoes = vec![0.0f32; n * ad];
    let mut episodios = 0usize;
    let mut soma_retorno = 0.0f64;
    let mut terminados = 0usize;
    let t = Instant::now();
    for _ in 0..passos {
        for (o, a) in lote.observations().chunks(od).zip(acoes.chunks_mut(ad)) {
            controle(o, a);
        }
        lote.step_with(&acoes)?;
        for (_, ep) in lote.finished_episodes() {
            episodios += 1;
            soma_retorno += ep.total_reward as f64;
            terminados += ep.terminated as usize;
        }
    }
    let dt = t.elapsed().as_secs_f64();
    println!(
        "{nome:9}: {n} instâncias × {passos} passos em {:.0} ms → {:.0} passos de agente/s; \
         {episodios} episódios ({terminados} terminados, {} truncados), retorno médio {:.1}",
        dt * 1000.0,
        (n as f64 * passos as f64) / dt,
        episodios - terminados,
        soma_retorno / episodios.max(1) as f64
    );
    Ok(lote)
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
    println!("ambientes registrados: {:?}", envs::registered());
    let pendulos = roda("pendulo", 256, 400, controle_pendulo)?;
    let carrinhos = roda("carrinho", 256, 600, controle_carrinho)?;

    // Memória compartilhada: publica e lê de volta, como faria o outro processo.
    let pasta = pasta_saida();
    let arquivo = pasta.join("vec_env.evag");
    let mut shm = SharedBuffers::create_for(&arquivo, &pendulos)?;
    let contador = shm.publish(&pendulos)?;
    shm.flush()?;
    let leitor = SharedBuffers::open(&arquivo)?;
    let iguais = leitor.observations() == pendulos.observations()
        && leitor.rewards() == pendulos.rewards()
        && leitor.terminated() == pendulos.terminated();
    println!(
        "memória compartilhada {}: {} bytes, passo {}, contador {} (par = pronto), cópia idêntica: {}",
        arquivo.display(),
        leitor.layout().total,
        leitor.step(),
        contador,
        iguais
    );
    // O cliente escreve ações; a engine lê.
    let mut cliente = SharedBuffers::open(&arquivo)?;
    cliente.actions_mut().fill(0.5);
    let c = cliente.commit_actions();
    let mut lote = pendulos;
    let lido = shm.read_actions(&mut lote)?;
    println!(
        "ações do cliente (contador {c}) lidas pela engine (contador {lido}): todas 0.5 = {}",
        lote.actions().iter().all(|&a| a == 0.5)
    );
    drop(carrinhos);

    // Snapshot e restauração: repetir um trecho dá o mesmo resultado bit a bit.
    let mut env = envs::make("pendulo", &EnvParams::new())?;
    env.reset(4242);
    for _ in 0..50 {
        env.step(&[1.0]);
    }
    let estado = env.save_state()?;
    let mut a = Vec::new();
    for k in 0..50 {
        a.push(env.step(&[(k as f32 * 0.1).sin() * 2.0]).obs);
    }
    env.load_state(&estado)?;
    let mut b = Vec::new();
    for k in 0..50 {
        b.push(env.step(&[(k as f32 * 0.1).sin() * 2.0]).obs);
    }
    println!(
        "snapshot de {} bytes no passo 50; 50 passos repetidos depois de restaurar: {}",
        estado.len(),
        if a == b { "idênticos" } else { "DIFERENTES" }
    );
    Ok(())
}
