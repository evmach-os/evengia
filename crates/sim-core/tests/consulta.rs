//! Consultas de fora do passo: a grade é montada na primeira, que pode vir de dentro de um laço paralelo.

use glam::Vec3;
use rayon::prelude::*;
use sim_core::Sim;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::particle::BodyId;
use sim_core::scenes;
use sim_core::sim::Dim;
use std::sync::mpsc;
use std::time::Duration;

/// Bastante água para a grade ser montada em paralelo, e a grade ainda por montar.
fn agua() -> Sim {
    let mut s = scenes::empty(Dim::D3, 1);
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    spawn_lattice(&mut s.sim, Vec3::ZERO, [40, 10, 20], 0.1, t, 0.0);
    s.sim
}

/// Roda `f` em outra thread e falha se ela não voltar a tempo, em vez de pendurar a suíte.
fn com_prazo(nome: &str, f: impl FnOnce() + Send + 'static) {
    let (diz, ouve) = mpsc::channel();
    std::thread::spawn(move || {
        f();
        let _ = diz.send(());
    });
    match ouve.recv_timeout(Duration::from_secs(60)) {
        Ok(()) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{nome}: travou"),
        Err(e) => panic!("{nome}: {e}"),
    }
}

#[test]
fn contornos_logo_depois_do_passo_nao_trava() {
    com_prazo("contornos", || {
        let mut s = agua();
        let mut saida = Vec::new();
        for _ in 0..300 {
            s.refresh_grid();
            s.contornos(3.0, &mut saida);
            assert_eq!(saida.len(), s.particles.len());
        }
    });
}

#[test]
fn primeira_consulta_de_varias_threads_nao_trava() {
    com_prazo("consulta em paralelo", || {
        let mut s = agua();
        let perto = |s: &Sim, i: usize| s.neighbors_within(s.particles.pos[i], 0.25).len();
        let certo: Vec<usize> = (0..s.particles.len()).map(|i| perto(&s, i)).collect();
        for _ in 0..50 {
            s.refresh_grid();
            let n: Vec<usize> = (0..certo.len())
                .into_par_iter()
                .map(|i| perto(&s, i))
                .collect();
            assert!(n == certo);
        }
    });
}
