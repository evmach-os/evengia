//! Líquido, lama e areia molhada parados perdem a energia e dormem, do poço fundo à lâmina fina, na CPU e na
//! GPU; e mexer num canto só acorda a vizinhança.

use glam::Vec3;
use materials::MaterialRegistry;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::{BodyId, ParticleDesc};
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

const R: f32 = 0.05;

/// Poço de `l` metros com `n` camadas do material, a 97% do espaçamento de repouso.
fn poco(nome: &str, umidade: f32, l: f32, camadas: u32, motor: Motor) -> Sim {
    let registro = MaterialRegistry::builtin();
    let mut sim = scenes::empty(Dim::D3, 21).sim;
    sim.materials = registro.table();
    sim.config.substeps = 8;
    sim.config.ambient_humidity = 1.0;
    sim.definir_motor(motor);
    let terra = registro.id("terra");
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, 0.0),
        (Vec3::Z, 0.0),
        (Vec3::NEG_X, -l),
        (Vec3::NEG_Z, -l),
    ] {
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane { normal, offset },
            material: terra,
        });
    }
    let m = registro.id(nome);
    let t = ParticleDesc {
        moisture: umidade * registro.table().get(m).water_absorption,
        ..particle_of(&sim, m, BodyId::NONE)
    };
    let n = (l / (2.0 * R)).round() as u32;
    spawn_lattice(&mut sim, Vec3::splat(R), [n, camadas, n], R, t, 0.02);
    sim
}

fn energia(sim: &Sim) -> f64 {
    let p = &sim.particles;
    p.alive()
        .map(|i| i as usize)
        .filter(|&i| p.inv_mass[i] > 0.0)
        .map(|i| 0.5 * p.vel[i].length_squared() as f64 / p.inv_mass[i] as f64)
        .sum()
}

fn topo(sim: &Sim) -> f32 {
    let p = &sim.particles;
    p.alive().map(|i| p.pos[i as usize].y).fold(0.0, f32::max)
}

fn descansa(motor: Motor) {
    let mut falhas = Vec::new();
    for (nome, umidade) in [("agua", 1.0), ("lama", 0.7), ("terra", 0.9), ("areia", 0.6)] {
        for camadas in [1, 3, 10] {
            let mut sim = poco(nome, umidade, 1.0, camadas, motor);
            let n = sim.particles.alive_count();
            let mut e = Vec::new();
            for _ in 0..6 {
                sim.step_n(60);
                e.push(energia(&sim));
            }
            let dormem = sim.total_dormindo() as usize;
            let y = topo(&sim) / R;
            println!(
                "{motor:?} {nome} {camadas} camadas ({n}): J por segundo {e:.3?}, dormem {dormem}, topo {y:.1} raios, densidade {:.3}",
                sim.step_stats().density_max
            );
            if e[2] > 1.0 || dormem < n * 9 / 10 || y > 2.0 * camadas as f32 + 1.0 {
                falhas.push(format!(
                    "{nome} {camadas}: {:.3} J em 3 s, dormem {dormem} de {n}, topo {y:.1}",
                    e[2]
                ));
            }
        }
    }
    assert!(falhas.is_empty(), "{falhas:#?}");
}

#[test]
fn parado_perde_energia_e_dorme() {
    descansa(Motor::Cpu);
}

#[cfg(feature = "gpu")]
#[test]
fn parado_perde_energia_e_dorme_na_gpu() {
    if sim_core::gpu::enable_shared(true).is_ok() {
        descansa(Motor::Gpu);
    }
}

#[test]
fn quem_mexe_acorda_so_a_vizinhanca() {
    let mut sim = poco("lama", 0.7, 4.0, 1, Motor::Cpu);
    sim.step_n(420);
    let n = sim.particles.alive_count();
    let antes = sim.total_dormindo() as usize;
    assert!(antes > n * 9 / 10, "dormem {antes} de {n}");
    let p = &sim.particles;
    let canto = p
        .alive()
        .find(|&i| p.pos[i as usize].x < 0.3 && p.pos[i as usize].z < 0.3)
        .expect("canto");
    let m = 1.0 / p.inv_mass[canto as usize];
    sim.apply_impulse(canto, Vec3::new(1.0, 0.0, 0.0) * m);
    let mut menos = antes;
    for _ in 0..30 {
        sim.step();
        menos = menos.min(sim.total_dormindo() as usize);
    }
    println!("lama: {n}, dormiam {antes}, no pior passo {menos}");
    assert!(menos < antes, "não acordou ninguém");
    assert!(menos > n * 7 / 10, "acordou o poço todo: {menos} de {n}");
}

/// Os dois motores decidem o sono do mesmo jeito: mostra o primeiro passo em que se separam.
#[cfg(feature = "gpu")]
#[test]
fn sono_da_lama_igual_nos_dois_motores() {
    if sim_core::gpu::enable_shared(true).is_err() {
        return;
    }
    let mut a = poco("lama", 0.7, 1.0, 10, Motor::Cpu);
    let mut b = poco("lama", 0.7, 1.0, 10, Motor::Gpu);
    for k in 1..=240 {
        a.step();
        b.step();
        let (p, q) = (&a.particles, &b.particles);
        let dx = (0..p.len())
            .map(|i| (p.pos[i] - q.pos[i]).length())
            .fold(0.0, f32::max);
        if k <= 5 || k % 15 == 0 {
            println!(
                "{k}: afastamento {:.4} raio, J {:.4} / {:.4}, dormem {} / {}",
                dx / R,
                energia(&a),
                energia(&b),
                a.total_dormindo(),
                b.total_dormindo()
            );
        }
    }
    let (x, y) = (a.total_dormindo() as i32, b.total_dormindo() as i32);
    assert!((x - y).abs() < 100, "dormem {x} na CPU e {y} na GPU");
}
