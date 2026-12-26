//! Caixa-d'água da ilha 2 da oficina: oito caixas paradas com
//! frestas nas quinas, 245 grãos de 16 cm. Nada sai dela nem dispara.

use glam::{Quat, Vec3};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{Collider, Motor, Sim, StaticCollider, scenes};

fn caixa_oeste(motor: Motor) -> Sim {
    let mut s = scenes::empty(Dim::D3, 2027);
    s.sim.config.substeps = 5;
    s.sim.definir_motor(motor);
    let material = s.mats.ground;
    for (c, t) in [
        ([-4.3, 0.8, 0.0], [2.676, 0.176, 2.036]),
        ([-4.3, 2.2, -0.93], [2.276, 2.576, 0.176]),
        ([-4.3, 2.2, 0.93], [2.276, 2.576, 0.176]),
        ([-5.55, 2.2, 0.0], [0.176, 2.576, 2.036]),
        ([-3.05, 2.2, 0.715], [0.176, 2.576, 0.606]),
        ([-3.05, 2.2, -0.715], [0.176, 2.576, 0.606]),
        ([-3.05, 2.65, 0.0], [0.176, 1.676, 0.776]),
        // comporta fechada
        ([-3.05, 1.35, 0.0], [0.12, 0.92, 0.79]),
    ] {
        s.sim.colliders.push(StaticCollider {
            shape: Collider::Box {
                center: Vec3::from_array(c),
                half: Vec3::from_array(t) * 0.5,
                rotation: Quat::IDENTITY,
            },
            material,
        });
    }
    let r = 0.16;
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let ini = Vec3::new(-4.3 - 6.0 * r, 0.9 + r, -4.0 * r);
    spawn_lattice(&mut s.sim, ini, [7, 7, 5], r, t, 0.0);
    s.sim
}

fn conferir(motor: Motor) {
    let mut sim = caixa_oeste(motor);
    let n = sim.particles.alive_count();
    let (mut rapida, mut quando, mut fora) = (0.0f32, 0, 0);
    for k in 0..1200 {
        sim.step();
        let p = &sim.particles;
        for i in p.alive().map(|i| i as usize) {
            let v = p.vel[i].length();
            if k > 60 && v > rapida {
                (rapida, quando) = (v, k);
            }
        }
        fora = p
            .alive()
            .map(|i| p.pos[i as usize])
            .filter(|x| x.y < 0.7 || x.x < -5.64 || x.x > -2.96 || x.z.abs() > 1.02)
            .count();
    }
    println!(
        "{motor:?} caixa oeste: {fora} de {n} fora em 20 s; mais rápida {rapida:.1} m/s no passo {quando}; dormem {}",
        sim.total_dormindo()
    );
    assert_eq!(fora, 0, "saíram {fora} de {n}");
    assert!(rapida < 4.0, "grão a {rapida:.1} m/s");
}

#[test]
fn caixa_da_ilha_2_nao_perde_grao() {
    conferir(Motor::Cpu);
}

#[cfg(feature = "gpu")]
#[test]
fn caixa_da_ilha_2_nao_perde_grao_na_gpu() {
    if sim_core::gpu::enable_shared(true).is_ok() {
        conferir(Motor::Gpu);
    }
}
