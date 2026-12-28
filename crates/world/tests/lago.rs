//! Como a água dos geradores nasce.

use sim_core::{Dim, Phase};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

/// Um lago numa bacia de margens a 27 graus: a maior velocidade média quadrática da água no primeiro segundo, m/s.
fn nascer(nivelada: bool) -> f32 {
    let gerador = |id: &str, tipo: &str, params: &str| {
        let params = Value::from_ron(params).expect("parâmetros");
        let tipo = tipo.into();
        SceneEntity::new(id, EntityKind::Gerador { tipo, params })
    };
    let bacia = r#"{"material": "terra", "nx": 5, "nz": 5, "celula": 6.0, "alturas": [
        1.0, 1.0, 1.0, 1.0, 1.0,
        1.0, -2.0, -2.0, -2.0, 1.0,
        1.0, -2.0, -2.0, -2.0, 1.0,
        1.0, -2.0, -2.0, -2.0, 1.0,
        1.0, 1.0, 1.0, 1.0, 1.0]}"#;
    let lago = format!(
        r#"{{"tipo": "lago", "espacamento": 0.4, "nivelada": {nivelada},
        "contorno": [(x: 1.0, y: 0.0, z: 1.0), (x: 23.0, y: 0.0, z: 1.0), (x: 23.0, y: 0.0, z: 23.0), (x: 1.0, y: 0.0, z: 23.0)]}}"#
    );
    let mut c: Scene = Scene::new("lago", Dim::D3);
    c.entidades = vec![
        gerador("chao", "mapa_alturas", bacia),
        gerador("lago", "agua", &lago),
    ];
    let mut w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
    let p = &w.sim.particles;
    let agua: Vec<usize> = (p.alive().map(|i| i as usize))
        .filter(|&i| p.phase[i] == Phase::Liquid)
        .collect();
    let mut pior = 0.0f32;
    for _ in 0..60 {
        w.step();
        let v2: f32 = agua
            .iter()
            .map(|&i| w.sim.particles.vel[i].length_squared())
            .sum();
        pior = pior.max((v2 / agua.len() as f32).sqrt());
    }
    assert!(agua.len() > 2000, "{} gotas", agua.len());
    pior
}

#[test]
fn lago_nivelado_abre_parado() {
    let (salto, calmo) = (nascer(false), nascer(true));
    println!("pior do 1º segundo: {salto:.2} e {calmo:.2} m/s");
    assert!(calmo < 0.1 && salto > 0.5);
}
