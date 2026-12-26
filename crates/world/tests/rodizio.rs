//! O rodízio das transições repete igual: em duas execuções e num save aberto no meio de uma volta.

use glam::Vec3;
use sim_core::{Dim, Motor};
use std::collections::BTreeMap;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

/// Chão de terra com uma poça em cima e lama ao lado, em partículas.
fn mundo() -> World {
    let mut c: Scene = Scene::new("rodizio", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    let chao = [("material".to_string(), Value::from("pedra"))];
    c.entidades = vec![SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::Map(BTreeMap::from(chao)),
        },
    )];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    let r = 0.05;
    for (nome, onde, n) in [
        ("terra", Vec3::splat(r), [12, 2, 12]),
        ("lama", Vec3::new(1.5, r, r), [6, 2, 12]),
        ("agua", Vec3::new(0.2, 0.3, 0.2), [8, 2, 8]),
    ] {
        let d =
            sim_core::builders::particle_of(&w.sim, w.materiais.id(nome), sim_core::BodyId::NONE);
        sim_core::builders::spawn_lattice(&mut w.sim, onde, n, r, d, 0.0);
    }
    w
}

#[test]
fn repete_igual_e_continua_do_save() {
    let (mut a, mut b) = (mundo(), mundo());
    for _ in 0..62 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash(), "duas execuções");
    // um save em cada passo da volta, aberto em outro mundo, contra quem nunca parou
    let mut abertos = Vec::new();
    for _ in 0..4 {
        let s = a.snapshot("meio").expect("snapshot");
        let mut c: World = World::from_snapshot(&s, WorldOptions::default()).expect("abrir");
        c.sim.definir_motor(Motor::Cpu);
        abertos.push(c);
        a.step();
    }
    while a.sim.step_index < 240 {
        a.step();
    }
    for (k, mut c) in abertos.into_iter().enumerate() {
        while c.sim.step_index < 240 {
            c.step();
        }
        assert_eq!(a.state_hash(), c.state_hash(), "save no passo {k} da volta");
    }
    let b = a;
    let agua = b.materiais.id("agua");
    let p = &b.sim.particles;
    let sobra = p
        .alive()
        .filter(|&i| p.material[i as usize] == agua)
        .count();
    assert!(sobra < 128, "nada foi bebido: a prova não provou nada");
}
