//! Preparo da GPU noutra thread: a escolha do motor e o resultado são os do preparo à vista. Num arquivo só,
//! porque o preparo é um por processo.
#![cfg(feature = "gpu")]

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::gpu::{self, SHARED_MIN_PARTICLES};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};
use std::sync::mpsc;

fn cena(lado: u32) -> Sim {
    let mut s = scenes::empty(Dim::D3, 7);
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::splat(0.05),
        [lado, lado, lado],
        0.05,
        t,
        0.1,
    );
    s.sim
}

#[test]
fn preparo_em_fundo_nao_muda_a_escolha_nem_o_resultado() {
    let (tx, rx) = mpsc::channel();
    gpu::preparar_em_fundo(move |r| tx.send(r).unwrap());

    // poucas partículas: CPU
    let mut pequena = cena(8);
    assert!(pequena.particles.alive_count() < SHARED_MIN_PARTICLES);
    assert_eq!(pequena.escolher_motor().motor, Motor::Cpu);

    // um mundo que já nasce na GPU (replay, save) espera por ela em vez de cair na CPU
    let mut cedo = cena(13);
    assert!(cedo.particles.alive_count() >= SHARED_MIN_PARTICLES);
    cedo.definir_motor(Motor::Gpu);
    cedo.step_n(20);
    match rx.recv().unwrap() {
        Ok(_) => {}
        Err(gpu::GpuError::NoAdapter(e)) => {
            eprintln!("sem GPU, teste pulado: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    }
    assert_eq!(
        cedo.motor.motor,
        Motor::Gpu,
        "trocou de motor: {:?}",
        cedo.avisos
    );

    // com tudo pronto, o mesmo hash
    gpu::esperar_preparo();
    assert!(gpu::shared_enabled());
    let mut depois = cena(13);
    depois.definir_motor(Motor::Gpu);
    depois.step_n(20);
    assert_eq!(cedo.state_hash(), depois.state_hash());
}
