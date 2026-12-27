//! Longe da origem, o mundo inteiro se comporta como perto dela: a água parada fica no leito e a casa que nasce
//! assentada dorme, acorda e volta a dormir no lugar.

use glam::Vec3;
use sim_core::{Dim, Motor, Phase};
use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};

fn entidade(id: &str, tipo: &str, params: &str, onde: Vec3) -> SceneEntity {
    let params = Value::from_ron(params).expect("parâmetros");
    let tipo = tipo.into();
    SceneEntity::new(id, EntityKind::Gerador { tipo, params }).at(onde)
}

/// Superfície (95% das gotas abaixo dela), gotas fora do leito e velocidade média delas depois de 8 s em repouso.
fn deixar(onde: Vec3) -> (f32, usize, usize, f32) {
    // um tanque fechado: fundo a -1,5 m, barranco a 0,3 m a 8 m dele, água até -0,3 m
    let (nx, nz) = (8, 5);
    let alturas: Vec<&str> = (0..nz * nx)
        .map(|k| (k / nx, k % nx))
        .map(|(j, i)| {
            if j == 2 && (2..=5).contains(&i) {
                "-1.5"
            } else {
                "0.3"
            }
        })
        .collect();
    let chao = format!(
        r#"{{"material": "terra", "nx": {nx}, "nz": {nz}, "celula": 8.0, "alturas": [{}]}}"#,
        alturas.join(", ")
    );
    let agua = r#"{"tipo": "rio", "espacamento": 0.3, "larguras": [12.0],
        "pontos": [(x: 16.0, y: -0.3, z: 16.0), (x: 40.0, y: -0.3, z: 16.0)]}"#;
    let mut c: Scene = Scene::new("longe", Dim::D3);
    c.sim.substeps = 4;
    c.entidades = vec![
        entidade("chao", "mapa_alturas", &chao, onde),
        entidade("agua", "agua", agua, onde),
    ];
    let mut o = WorldOptions::default();
    o.padrao.lod = false;
    let mut w: World = World::from_scene(c, o).expect("mundo");
    w.step_n(480);
    let p = &w.sim.particles;
    let mut y: Vec<f32> = (p.alive().map(|i| i as usize))
        .filter(|&i| p.phase[i] == Phase::Liquid)
        .map(|i| p.pos[i].y + p.radius[i])
        .collect();
    y.sort_by(f32::total_cmp);
    let fora = y.iter().filter(|y| **y > 0.3).count();
    let v: f32 = (p.alive().map(|i| i as usize))
        .filter(|&i| p.phase[i] == Phase::Liquid)
        .map(|i| p.vel[i].length())
        .sum();
    (y[y.len() * 95 / 100], fora, y.len(), v / y.len() as f32)
}

#[test]
fn agua_parada_fica_no_leito_longe_da_origem() {
    let mut ruim = false;
    for (x, z) in [
        (0.0, 0.0),
        (680.0, 1336.0),
        (1360.0, 2672.0),
        (3000.0, 2400.0),
    ] {
        let (y, fora, n, v) = deixar(Vec3::new(x, 0.0, z));
        println!(
            "em ({x}, {z}): superfície {y:.2} m, {fora} de {n} gotas acima do barranco, {v:.3} m/s em média"
        );
        ruim |= y > 0.0 || fora > n / 50;
    }
    assert!(!ruim, "a água saiu do leito");
}

/// Quanto a casa que nasce dormindo se mexe ao ser acordada: maior velocidade, m/s, e quanto o centro desce, m.
/// No meio do sono ela vai e volta de um save.
fn acordar_casa(onde: Vec3) -> (f32, f32) {
    let casa = r#"{"montagem": "casa", "material": "madeira", "comprimento": 3.0, "largura": 3.0, "altura": 2.6}"#;
    let mut c: Scene = Scene::new("longe", Dim::D3);
    c.sim.substeps = 4;
    c.ambiente.vento.velocidade = 0.0;
    c.ambiente.vento.rajada = 0.0;
    c.entidades = vec![
        entidade("chao", "plano", r#"{"material": "terra"}"#, Vec3::ZERO),
        entidade("casa", "construcao", casa, onde),
    ];
    let novo = || -> World {
        let mut w = World::from_scene(c.clone(), WorldOptions::default()).expect("mundo");
        w.sim.definir_motor(Motor::Cpu);
        w
    };
    let mut w = novo();
    let corpo = w.entities["casa"].corpo;
    let inicio = w.sim.particles.pos.clone();
    w.step_n(20);
    let salvo = w.snapshot("dormindo").and_then(|s| s.to_bytes());
    let salvo = Snapshot::from_bytes(&salvo.expect("salvar")).expect("ler");
    w = novo();
    w.restore(&salvo).expect("abrir");
    w.step_n(20);
    assert!(w.sim.corpo_dormindo(corpo), "acordou sozinha em {onde}");
    assert_eq!(inicio, w.sim.particles.pos, "andou dormindo em {onde}");
    w.sim.acordar_corpo(corpo);
    let y = w.sim.body_center_of_mass(corpo).expect("casa").y;
    let mut rapida = 0.0f32;
    for _ in 0..90 {
        w.step();
        let v = w.sim.particles.vel.iter().map(|v| v.length());
        rapida = v.fold(rapida, f32::max);
    }
    assert!(w.sim.corpo_dormindo(corpo), "não voltou a dormir em {onde}");
    let desceu = y - w.sim.body_center_of_mass(corpo).expect("casa").y;
    (rapida, desceu.abs())
}

#[test]
fn casa_que_nasce_dormindo_longe_da_origem() {
    // posta no mundo, cada peça cai no f32 mais próximo; ao acordar ela se acerta em até uns 2 mm
    for onde in [Vec3::ZERO, Vec3::new(1800.0, 0.0, 2400.0)] {
        let (v, desceu) = acordar_casa(onde);
        println!(
            "em {onde}: {v:.4} m/s ao acordar, desceu {:.3} mm",
            desceu * 1e3
        );
        assert!(v < 0.15 && desceu < 3e-3, "{v} m/s, desceu {desceu} m");
    }
}
