//! A conta do que falta desenhar anda com o mundo parado, chega a zero, e o zero é a cena inteira.

use glam::Vec3;
use render::{ExtractCache, ExtractOptions, OQueFalta, RenderScene, extract_quadro};
use sim_core::Dim;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use world::quadro::Publicador;
use world::scene::ModeloDef;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

fn mundo() -> World {
    let ger = |id: &str, tipo: &str, p: Vec<(&str, Value)>| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params: Value::map_from(p),
            },
        )
    };
    let mut c: Scene = Scene::new("falta", Dim::D3);
    c.entidades = vec![
        ger(
            "chao",
            "mapa_alturas",
            vec![
                ("material", "terra".into()),
                ("celula", Value::Float(1.0)),
                ("nx", Value::Int(65)),
                ("nz", Value::Int(65)),
                ("alturas", Value::List(vec![Value::Float(0.0); 65 * 65])),
            ],
        ),
        ger(
            "casa",
            "construcao",
            vec![
                ("montagem", "casa".into()),
                ("material", "madeira".into()),
                ("comprimento", Value::Float(3.0)),
                ("largura", Value::Float(3.0)),
                ("altura", Value::Float(2.4)),
                ("seed", Value::Int(5)),
            ],
        ),
    ];
    World::from_scene(c, WorldOptions::default()).expect("mundo")
}

/// Um arquivo de modelo só entra na conta se está perto da câmera.
#[test]
fn modelo_distante_nao_segura_a_tela() {
    let pasta = std::env::temp_dir();
    let falta_modelo = |x: f32| {
        let mut e = SceneEntity::new(
            "caixa",
            EntityKind::Modelo(Box::new(ModeloDef {
                caminho: "evengia-nao-existe.glb".into(),
                ..ModeloDef::default()
            })),
        );
        e.transform.translation.x = x;
        let mut c: Scene = Scene::new("longe", Dim::D3);
        c.entidades = vec![e];
        let w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
        let mut p = Publicador::new();
        p.publicar(&w, Default::default(), None);
        let opts = ExtractOptions {
            camera_position: Some(Vec3::ZERO),
            projeto: Some(&pasta),
            ..ExtractOptions::default()
        };
        let mut cache = ExtractCache::default();
        drop(extract_quadro(&p.vitrine().par(), &opts, &mut cache));
        cache.pendencias().total
    };
    assert_eq!(falta_modelo(5.0), falta_modelo(500.0) + 1);
}

/// Triângulos do chão e malhas da cena por tipo.
fn resumo(c: &RenderScene) -> BTreeMap<String, usize> {
    let mut r = BTreeMap::new();
    r.insert(
        "Chão".into(),
        c.terrain.as_ref().map_or(0, |t| t.indices.len()),
    );
    for o in &c.objetos {
        *r.entry(format!("{:?}", o.malha.kind())).or_default() += o.instancias as usize;
    }
    r
}

#[test]
fn chega_a_zero_com_o_mundo_parado_e_zero_e_a_cena_inteira() {
    let w = mundo();
    let mut p = Publicador::new();
    // uma publicação só: o jogo está parado
    p.publicar(&w, Default::default(), None);
    let par = p.vitrine().par();
    let opts = |esperar| ExtractOptions {
        camera_position: Some(Vec3::new(8.0, 2.0, 12.0)),
        esperar,
        ..ExtractOptions::default()
    };
    let mut esperando = ExtractCache::default();
    let mut inteira = BTreeMap::new();
    for k in 0..6 {
        inteira = resumo(&extract_quadro(&par, &opts(true), &mut esperando));
        println!("esperando, quadro {k}: {inteira:?}");
    }
    assert!(inteira["Chão"] > 0 && inteira.len() > 1);
    let mut cache = ExtractCache::default();
    assert!(resumo(&extract_quadro(&par, &opts(false), &mut cache)) != inteira);
    let f = cache.pendencias();
    assert!(!f.pronto() && f.o_que == OQueFalta::Terreno, "{f:?}");
    let fim = Instant::now() + Duration::from_secs(30);
    loop {
        let c = extract_quadro(&par, &opts(false), &mut cache);
        if cache.pendencias().pronto() {
            assert_eq!(resumo(&c), inteira);
            break;
        }
        assert!(Instant::now() < fim, "parou em {:?}", cache.pendencias());
        std::thread::sleep(Duration::from_millis(4));
    }
    // e continua zero
    for _ in 0..20 {
        drop(extract_quadro(&par, &opts(false), &mut cache));
        assert!(cache.pendencias().pronto());
    }
}
