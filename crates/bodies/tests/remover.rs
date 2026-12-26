//! Tirar um corpo do mundo não mexe nos outros.

use bodies::{BodyParams, SpawnOptions, Species, generate, spawn_body};
use materials::MaterialRegistry;
use sim_core::{BodyId, MaterialId, ParticleDesc, Quat, Sim, Transform, Vec3};

/// Cubo de oito partículas em `c`, já virado quase de cabeça para baixo, com a rotação dele no grupo.
fn cubo_virado(sim: &mut Sim, material: MaterialId, c: Vec3) -> Vec<u32> {
    let q = Quat::from_rotation_z(3.1);
    let ids: Vec<u32> = (0..8u32)
        .map(|k| {
            let d = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32) - 0.5;
            sim.spawn_particle(ParticleDesc {
                pos: c + d * 0.1,
                radius: 0.05,
                body: BodyId(900),
                material,
                ..Default::default()
            })
        })
        .collect();
    sim.add_shape_group(&ids, 1.0, false);
    for &i in &ids {
        let k = i as usize;
        sim.particles.pos[k] = c + q * (sim.particles.pos[k] - c);
        sim.particles.prev[k] = sim.particles.pos[k];
    }
    *sim.shape_rotations.last_mut().expect("grupo") = q;
    ids
}

/// Quanto o cubo se mexe em `n` passos sem gravidade (nada o empurra), m.
fn mexe(sim: &mut Sim, ids: &[u32], n: u32) -> f32 {
    let antes: Vec<Vec3> = ids.iter().map(|&i| sim.particles.pos[i as usize]).collect();
    sim.config.gravity = Vec3::ZERO;
    sim.config.air_density = 0.0;
    sim.step_n(n);
    ids.iter()
        .zip(antes)
        .map(|(&i, a)| sim.particles.pos[i as usize].distance(a))
        .fold(0.0, f32::max)
}

#[test]
fn tirar_um_corpo_nao_troca_a_rotacao_dos_outros() {
    let mut reg = MaterialRegistry::builtin();
    bodies::ensure_body_materials(&mut reg);
    let mut sim = Sim::new(Default::default());
    sim.materials = reg.table();
    let m = reg.id("madeira");
    let def = generate(
        &BodyParams {
            species: Species::Critter,
            ..BodyParams::default()
        },
        7,
    );
    let xf = Transform::default();
    let corpo = spawn_body(
        &def,
        &mut sim,
        &reg,
        &xf,
        BodyId(1),
        &SpawnOptions::default(),
    );
    // algo que o corpo segura: o grupo é dele, as partículas não
    let preso: Vec<u32> = (0..2)
        .map(|k| {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(k as f32 * 0.1, 20.0, 0.0),
                radius: 0.05,
                material: m,
                body: BodyId(1),
                ..Default::default()
            })
        })
        .collect();
    let g = sim.add_shape_group(&preso, 1.0, false);
    sim.constraints.shape[g].body = BodyId(1);
    let cubo = cubo_virado(&mut sim, m, Vec3::new(5.0, 10.0, 0.0));
    let giro = *sim.shape_rotations.last().expect("grupo");
    corpo.despawn(&mut sim);
    assert_eq!(sim.constraints.shape.len(), 1);
    let certa = sim.shape_rotations.first() == Some(&giro);
    let d = mexe(&mut sim, &cubo, 1);
    println!("o cubo andou {d:.4} m num passo");
    assert!(certa, "rotação de outro grupo; o cubo andou {d} m");
    assert!(d < 1e-3, "{d}");
}
