//! Como a água dos geradores nasce.

use sim_core::{Dim, Phase};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

/// Um lago numa ladeira de 27 graus: desnível do topo das colunas e velocidade da água (rms) no primeiro passo.
fn nascer(nivelada: bool) -> (f32, f32) {
    let gerador = |id: &str, tipo: &str, params: &str| {
        let params = Value::from_ron(params).expect("parâmetros");
        let tipo = tipo.into();
        SceneEntity::new(id, EntityKind::Gerador { tipo, params })
    };
    let bacia = r#"{"material": "terra", "nx": 5, "nz": 2, "celula": 6.0,
        "alturas": [1.0, -2.0, -2.0, 1.0, 1.0, 1.0, -2.0, -2.0, 1.0, 1.0]}"#;
    let lago = format!(
        r#"{{"tipo": "lago", "espacamento": 0.4, "nivelada": {nivelada},
        "contorno": [(x: 1.0, y: 0.0, z: 1.0), (x: 17.0, y: 0.0, z: 1.0), (x: 17.0, y: 0.0, z: 5.0), (x: 1.0, y: 0.0, z: 5.0)]}}"#
    );
    let mut c: Scene = Scene::new("lago", Dim::D3);
    c.entidades = vec![
        gerador("chao", "mapa_alturas", bacia),
        gerador("lago", "agua", &lago),
    ];
    let mut w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
    let mut colunas = std::collections::BTreeMap::new();
    let p = &w.sim.particles;
    let agua: Vec<usize> = (p.alive().map(|i| i as usize))
        .filter(|&i| p.phase[i] == Phase::Liquid)
        .collect();
    for &i in &agua {
        let x = p.pos[i];
        let c = ((x.x / 0.4).round() as i32, (x.z / 0.4).round() as i32);
        let y = colunas.entry(c).or_insert(f32::MIN);
        *y = x.y.max(*y);
    }
    assert!(colunas.len() > 200, "{} colunas", colunas.len());
    let (a, b) = (colunas.values()).fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
    w.step_n(1);
    let v2: f32 = agua
        .iter()
        .map(|&i| w.sim.particles.vel[i].length_squared())
        .sum();
    (b - a, (v2 / agua.len() as f32).sqrt())
}

#[test]
fn lago_nivelado_abre_sem_salto() {
    let (degraus, salto) = nascer(false);
    let (plano, calmo) = nascer(true);
    println!(
        "topo: {degraus:.3} e {plano:.3} m de desnível; 1º passo: {salto:.2} e {calmo:.2} m/s"
    );
    assert!(plano < 0.02 && calmo < 0.5 * salto);
}
