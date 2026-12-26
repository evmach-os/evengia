//! Corpo comprido solto torto na água, vedado e quase todo furado: o torque do empuxo o endireita ou o deixa
//! descer, mas nunca o faz girar cada vez mais.

use glam::{Quat, Vec3};
use sim_core::sim::Dim;
use sim_core::{Motor, ParticleDesc, Phase, Transform};
use world::scene::{EntityKind, FisicaDef, ModeloDef, Scene, SceneEntity, TipoCorpo};
use world::{World, WorldOptions};

fn forma(id: &str, material: &str, fisica: FisicaDef, t: Transform) -> SceneEntity {
    let m = ModeloDef {
        caminho: "forma:caixa".into(),
        material: material.into(),
        fisica: Some(fisica),
        ..ModeloDef::default()
    };
    SceneEntity::new(id, EntityKind::Modelo(Box::new(m))).with_transform(t)
}

fn parado(id: &str, p: Vec3, escala: Vec3) -> SceneEntity {
    let t = Transform {
        translation: p,
        scale: escala,
        ..Transform::default()
    };
    forma(id, "pedra", FisicaDef::default(), t)
}

/// Inclinação do comprimento da prancha, graus, a cada passo.
fn inclinacoes(vedacao: f32) -> (Vec<f32>, f32) {
    let mut s: Scene = Scene::new("prancha", Dim::D3);
    s.sim.dt = 1.0 / 60.0;
    s.sim.substeps = 4;
    let prancha = FisicaDef {
        tipo: TipoCorpo::Dinamico,
        vedacao: Some(vedacao),
        ..FisicaDef::default()
    };
    s.entidades = vec![
        parado("chao", Vec3::Y * -0.5, Vec3::new(8.0, 1.0, 8.0)),
        parado("leste", Vec3::new(1.3, 0.75, 0.0), Vec3::new(0.2, 1.5, 2.0)),
        parado(
            "oeste",
            Vec3::new(-1.3, 0.75, 0.0),
            Vec3::new(0.2, 1.5, 2.0),
        ),
        parado("norte", Vec3::new(0.0, 0.75, 0.7), Vec3::new(2.8, 1.5, 0.2)),
        parado("sul", Vec3::new(0.0, 0.75, -0.7), Vec3::new(2.8, 1.5, 0.2)),
        forma(
            "prancha",
            "madeira",
            prancha,
            Transform {
                translation: Vec3::Y * 1.2,
                rotation: Quat::from_rotation_z(0.35),
                scale: Vec3::new(1.4, 0.25, 0.5),
            },
        ),
    ];
    let mut w: World = World::from_scene(s, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    let r = 0.05;
    let agua = w.materiais.id("agua");
    for y in 0..7 {
        for z in 0..12 {
            for x in 0..24 {
                w.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(-1.15, r, -0.55) + Vec3::new(x as f32, y as f32, z as f32) * 0.1,
                    radius: r,
                    material: agua,
                    phase: Phase::Liquid,
                    ..ParticleDesc::default()
                });
            }
        }
    }
    let mut graus = Vec::new();
    for _ in 0..720 {
        w.step();
        let t = &w.entity("prancha").expect("prancha").transform;
        graus.push((t.rotation * Vec3::X).y.asin().to_degrees());
    }
    let y = w
        .entity("prancha")
        .expect("prancha")
        .transform
        .translation
        .y;
    (graus, y)
}

#[test]
fn prancha_torta_assenta_vedada_ou_furada() {
    let mut alturas = Vec::new();
    for vedacao in [1.0, 0.2] {
        let (g, y) = inclinacoes(vedacao);
        let maior = |v: &[f32]| v.iter().fold(0.0f32, |a, b| a.max(b.abs()));
        let (inicio, fim) = (maior(&g[..240]), maior(&g[600..]));
        let balanco = g[600..].iter().fold(f32::MIN, |a, b| a.max(*b))
            - g[600..].iter().fold(f32::MAX, |a, b| a.min(*b));
        println!(
            "vedação {vedacao}: maior inclinação {inicio:.1}° no começo, {fim:.1}° no fim, balanço {balanco:.1}°, altura {y:.3} m"
        );
        assert!(fim < 25.0, "{vedacao}: terminou a {fim}°");
        assert!(balanco < 5.0, "{vedacao}: ainda gira {balanco}°");
        alturas.push(y);
    }
    assert!(
        alturas[0] > alturas[1] + 0.1,
        "vedada boia mais: {alturas:?}"
    );
}
