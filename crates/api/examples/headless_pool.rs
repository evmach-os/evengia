//! Modo headless para treino: N mundos da mesma cena (clonados de um snapshot base) avançando
//! em paralelo, sem rede e sem threads por mundo.
//!
//! 1. cria um projeto temporário com uma arena de treino (chão + uma criatura de quatro patas
//!    com controlador `externo`, comandada por ativações musculares);
//! 2. monta o pool (padrão 256 mundos) e avança 600 passos em todos: passos/s total e conferência
//!    de que mundos iguais com entradas iguais terminam com o mesmo hash;
//! 3. reinicia todos pelo snapshot base (hash igual ao inicial) e mede o tempo;
//! 4. roda uma "política" em lote (ativações diferentes por mundo) com observações (centro de
//!    massa da criatura) e reinicia só os mundos pares.
//!
//! ```text
//! cargo run -p api --example headless_pool --release -- [--instancias 256] [--passos 600]
//!     [--cena cenas/outra.scene.ron]
//! ```

mod comum;

use api::{HeadlessConfig, HeadlessPool};
use std::error::Error;
use std::time::Instant;
use world::InputEvent;

type R<T> = Result<T, Box<dyn Error>>;

const CENA_TREINO: &str = r#"// Arena de treino: chão e uma criatura comandada por fora (IA).
(
    version: 1,
    nome: "Arena de treino",
    dim: D3,
    seed: 11,
    sim: (
        dt: 0.016666668,
        substeps: 4,
        iterations: 1,
        gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0,
        thermal: false,
        bounds: Some((min: (-8.0, -2.0, -8.0), max: (8.0, 6.0, 8.0))),
        plane_z: 0.0,
        impact_threshold: 0.5,
    ),
    entidades: [
        (
            id: "chao",
            nome: "Chão",
            kind: Gerador(tipo: "plano", params: {"material": "terra"}),
        ),
        (
            id: "criatura",
            nome: "Criatura",
            transform: (translation: (0.0, 0.05, 0.0)),
            tags: ["no_chao"],
            kind: Corpo(
                def: {"species": "Critter", "height": 0.5, "mass": 10.0, "proportions": {"legs": 4.0}, "seed": 3},
                controlador: Some("externo"),
            ),
        ),
    ],
)
"#;

fn main() -> R<()> {
    api::init_tracing();
    let instancias: usize = comum::opcao("--instancias")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(256);
    let passos: u32 = comum::opcao("--passos")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(600);
    let projeto = comum::ProjetoTemporario::novo("headless")?;
    let cena = match comum::opcao("--cena") {
        Some(c) => c,
        None => {
            std::fs::write(
                projeto.raiz().join("cenas").join("treino.scene.ron"),
                CENA_TREINO,
            )?;
            "cenas/treino.scene.ron".into()
        }
    };

    println!(
        "[1] pool de {instancias} mundos de '{cena}' ({} threads do rayon)",
        rayon::current_num_threads()
    );
    let t = Instant::now();
    let mut cfg = HeadlessConfig::new(projeto.raiz(), Some(&cena), instancias);
    cfg.passos_aquecimento = 30;
    let mut pool = HeadlessPool::new(cfg)?;
    let base = pool.base_hash();
    let particulas = pool.base().cabecalho.particulas;
    println!(
        "  montado em {:.2} s: {particulas} partículas por mundo, hash base {base:016x}",
        t.elapsed().as_secs_f64()
    );

    println!("\n[2] {passos} passos em todos os mundos, sem entradas");
    let t = Instant::now();
    pool.step_all(passos);
    let s = t.elapsed().as_secs_f64();
    let total = instancias as f64 * passos as f64;
    println!(
        "  {:.2} s: {:.0} passos/s no total ({:.2}× o tempo real de {} mundos a 60 Hz; {:.0} passos/s por mundo)",
        s,
        total / s,
        total / s / 60.0 / instancias as f64,
        instancias,
        passos as f64 / s
    );
    let hashes = pool.hashes();
    let iguais = hashes.iter().all(|h| *h == hashes[0]);
    println!(
        "  mundos iguais sem entradas terminam iguais: {} (hash {:016x})",
        if iguais { "sim" } else { "NÃO" },
        hashes[0]
    );
    if !iguais {
        return Err("determinismo: mundos iguais divergiram".into());
    }

    println!("\n[3] reinício por snapshot");
    let t = Instant::now();
    pool.reset_all()?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let hashes = pool.hashes();
    let ok = hashes.iter().all(|h| *h == base);
    println!(
        "  {instancias} mundos reiniciados em {ms:.1} ms ({:.3} ms por mundo); hash igual ao inicial: {}",
        ms / instancias as f64,
        if ok { "sim" } else { "NÃO" }
    );
    if !ok {
        return Err("reinício não voltou ao hash base".into());
    }

    println!("\n[4] política em lote (ativações por mundo) com observações");
    let musculos = pool
        .world(0)
        .and_then(|w| world::body_info(w, "criatura"))
        .map_or(0, |b| b.musculos.len());
    println!("  criatura com {musculos} músculos");
    let x0 = pool.observe(|_, w| w.entity_position("criatura").map_or(0.0, |p| p.x));
    let t = Instant::now();
    let passos_politica = 120;
    for k in 0..passos_politica {
        let erros = pool.step_policy(
            |i, w| {
                let fase = w.sim.time as f32 * (2.0 + (i % 7) as f32) + i as f32;
                vec![InputEvent::Musculos {
                    entidade: "criatura".into(),
                    ativacoes: (0..musculos)
                        .map(|m| 0.5 + 0.5 * (fase + m as f32 * 0.7).sin())
                        .collect(),
                }]
            },
            1,
        );
        if k == 0
            && let Some(Err(e)) = erros.iter().find(|r| r.is_err())
        {
            return Err(format!("entrada recusada: {e}").into());
        }
    }
    let s = t.elapsed().as_secs_f64();
    let x1 = pool.observe(|_, w| w.entity_position("criatura").map_or(0.0, |p| p.x));
    let deslocamentos: Vec<f32> = x1.iter().zip(&x0).map(|(a, b)| a - b).collect();
    let (min, max) = deslocamentos
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), d| (a.min(*d), b.max(*d)));
    println!(
        "  {passos_politica} passos com política em {s:.2} s ({:.0} passos/s); deslocamento em x de {min:.3} a {max:.3} m",
        instancias as f64 * passos_politica as f64 / s
    );
    let hashes = pool.hashes();
    let distintos = {
        let mut h = hashes.clone();
        h.sort_unstable();
        h.dedup();
        h.len()
    };
    println!("  {distintos} estados distintos entre {instancias} mundos (entradas diferentes)");

    let pares: Vec<bool> = (0..instancias).map(|i| i % 2 == 0).collect();
    pool.reset_where(&pares)?;
    let hashes = pool.hashes();
    let ok = hashes
        .iter()
        .enumerate()
        .all(|(i, h)| (i % 2 == 0) == (*h == base));
    println!(
        "  reinício só dos pares: {}",
        if ok { "certo" } else { "ERRADO" }
    );
    if !ok {
        return Err("reset_where reiniciou os mundos errados".into());
    }
    println!("\ntudo certo");
    Ok(())
}
