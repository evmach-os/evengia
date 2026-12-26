//! Tarefas com laço paralelo esperadas de dentro do rayon. Roda num processo à parte, com prazo: o erro que isto procura
//! é parar para sempre.

use rayon::prelude::*;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};
use world::Tarefa;

const LINHAS: u32 = 2;

/// Tantas tarefas quantas as threads do rayon, todas já começadas, e cada thread esperando a sua.
fn todas_esperando() {
    let comecaram = Arc::new(AtomicU32::new(0));
    let tarefas: Vec<Tarefa<u64>> = (0..LINHAS)
        .map(|k| {
            let c = comecaram.clone();
            Tarefa::nova(move || {
                c.fetch_add(1, SeqCst);
                // dá tempo de todas as threads do rayon chegarem à espera
                std::thread::sleep(Duration::from_millis(300));
                (0..100_000u64)
                    .into_par_iter()
                    .map(|x| x ^ u64::from(k))
                    .sum()
            })
        })
        .collect();
    while comecaram.load(SeqCst) < LINHAS {
        std::thread::sleep(Duration::from_millis(1));
    }
    let v: Vec<Option<u64>> = tarefas.par_iter().map(|t| t.esperar().copied()).collect();
    assert!(v.iter().all(Option::is_some), "{v:?}");
}

#[test]
fn esperar_no_rayon_nao_para_o_laco_da_tarefa() {
    if std::env::var_os("EVENGIA_TESTE_TAREFA").is_some() {
        return todas_esperando();
    }
    let mut p = Command::new(std::env::current_exe().expect("este teste"))
        .args(["--exact", "esperar_no_rayon_nao_para_o_laco_da_tarefa"])
        .env("EVENGIA_TESTE_TAREFA", "1")
        .env("RAYON_NUM_THREADS", LINHAS.to_string())
        .stdout(Stdio::null())
        .spawn()
        .expect("processo à parte");
    let t0 = Instant::now();
    let saiu = loop {
        if let Some(s) = p.try_wait().expect("estado do processo") {
            break Some(s);
        }
        if t0.elapsed() > Duration::from_secs(60) {
            let _ = p.kill();
            let _ = p.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        saiu.is_some_and(|s| s.success()),
        "parou para sempre, ou falhou: {saiu:?}"
    );
}
