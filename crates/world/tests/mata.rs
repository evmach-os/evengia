//! Mata por área: planta sempre igual, contorna o que mandam, e o corpo dos troncos anda com quem passa.

use glam::Vec3;
use sim_core::{Collider, Dim, Transform};
use world::ext::mata::{MataExtension, Plantio, QUADRA, e_tronco};
use world::quadro::Publicador;
use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};

fn entidade(id: &str, tipo: &str, params: &str) -> SceneEntity {
    let params = Value::from_ron(params).expect("parâmetros");
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params,
        },
    )
}

fn mundo() -> World {
    let mut c: Scene = Scene::new("mata", Dim::D3);
    c.entidades = vec![
        entidade("chao", "plano", r#"{"material": "terra"}"#),
        entidade(
            "rio",
            "agua",
            r#"{"tipo": "rio", "pontos": [(x: -300.0, y: -5.0, z: 60.0), (x: 300.0, y: -5.0, z: 60.0)],
                "larguras": [6.0], "max_particulas": 50}"#,
        )
        .with_tags(&["rio"]),
        entidade(
            "mata",
            "mata",
            r#"{"seed": 3, "tamanho": [400.0, 400.0], "clareiras": 0.2, "formas": 1,
                "especies": [{"especie": "Pinheiro", "idades": [4.0, 6.0]}],
                "livres": [{"centro": [0.0, 0.0], "raio": 12.0}],
                "evitar": [{"tag": "rio", "folga": 2.0}]}"#,
        ),
        SceneEntity::new(
            "viajante",
            EntityKind::Marcador {
                tipo: "inicio".into(),
                props: Default::default(),
            },
        )
        .with_tags(&["jogador"]),
    ];
    World::from_scene(c, WorldOptions::default()).expect("mundo")
}

fn plantio(w: &World) -> std::sync::Arc<Plantio> {
    w.extension::<MataExtension>().expect("extensão").matas()[0].clone()
}

fn troncos(w: &World) -> Vec<Vec3> {
    let m = [plantio(w)];
    (w.sim.colliders.iter())
        .filter(|c| e_tronco(&m, &c.shape))
        .filter_map(|c| match &c.shape {
            Collider::Capsule { a, .. } => Some(*a),
            _ => None,
        })
        .collect()
}

fn ir(w: &mut World, x: f32, z: f32) {
    let t = Transform {
        translation: Vec3::new(x, 0.0, z),
        ..Transform::default()
    };
    w.move_entity("viajante", t).expect("mover");
    w.step_n(6);
}

/// Troncos que deviam estar na simulação com alguém em `p`: todos a menos de uma quadra, nenhum além de duas.
fn conferir(w: &World, p: Vec3) {
    let ha = troncos(w);
    let longe = |a: &Vec3| (a.x - p.x).abs().max((a.z - p.z).abs());
    assert!(
        ha.iter().all(|a| longe(a) <= 2.0 * QUADRA),
        "tronco sobrando"
    );
    let mut perto = 0;
    for a in plantio(w)
        .mata
        .arvores
        .iter()
        .filter(|a| longe(&a.pe) < QUADRA)
    {
        perto += 1;
        assert!(ha.contains(&a.pe), "falta o tronco em {}", a.pe);
    }
    assert!(
        perto > 3,
        "só {perto} árvores perto de {p}: o teste não testou"
    );
}

#[test]
fn troncos_andam_com_quem_passa() {
    let mut w = mundo();
    let m = plantio(&w);
    assert!(m.mata.arvores.len() > 300, "{}", m.mata.arvores.len());
    for a in &m.mata.arvores {
        assert!((a.pe.z - 60.0).abs() >= 5.0, "no rio: {}", a.pe);
        assert!(a.pe.length() >= 12.0, "no círculo: {}", a.pe);
    }
    let mut publicador = Publicador::new();
    publicador.publicar(&w, Default::default(), None);
    let antes = publicador.vitrine().par().atual;
    assert_eq!(antes.matas.len(), 1);
    for (x, z) in [(80.0, 0.0), (95.0, 10.0), (-90.0, -80.0)] {
        ir(&mut w, x, z);
        conferir(&w, Vec3::new(x, 0.0, z));
    }
    publicador.publicar(&w, Default::default(), None);
    let depois = publicador.vitrine().par().atual;
    // os troncos mudaram os colisores, e não o chão que se desenha
    assert_ne!(antes.terreno.revisao, depois.terreno.revisao);
    assert_eq!(antes.chao, depois.chao);
}

#[test]
fn save_reaberto_segue_igual() {
    let mut w = mundo();
    ir(&mut w, 80.0, 0.0);
    let bytes = (w.snapshot("mata").and_then(|s| s.to_bytes())).expect("save");
    let s = Snapshot::from_bytes(&bytes).expect("save");
    let mut z: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
    assert_eq!(plantio(&w).mata, plantio(&z).mata);
    assert_eq!(w.sim.colliders, z.sim.colliders);
    for x in [96.0, 30.0] {
        ir(&mut w, x, 20.0);
        ir(&mut z, x, 20.0);
        assert_eq!(w.sim.colliders, z.sim.colliders);
        assert_eq!(w.sim.state_hash(), z.sim.state_hash());
    }
}

#[test]
fn mudar_a_definicao_replanta() {
    let mut w = mundo();
    ir(&mut w, 80.0, 0.0);
    let antes = plantio(&w);
    let EntityKind::Gerador { params, .. } = &mut w.defs.get_mut("mata").expect("mata").kind else {
        unreachable!("a mata é um gerador")
    };
    let m = params.as_map_mut().expect("mapa");
    m.insert("seed".into(), Value::Int(4));
    w.step_n(6);
    let depois = plantio(&w);
    assert_ne!(antes.mata.arvores, depois.mata.arvores);
    let velhos = [antes];
    let novos = [depois];
    assert!(
        (w.sim.colliders.iter())
            .all(|c| !e_tronco(&velhos, &c.shape) || e_tronco(&novos, &c.shape)),
        "sobrou tronco da mata antiga"
    );
    conferir(&w, Vec3::new(80.0, 0.0, 0.0));
}
