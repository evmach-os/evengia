//! Construção pede para si os subpassos de que precisa: fica de pé e dorme numa cena de quatro.

use sim_core::{Dim, Motor};
use std::collections::BTreeMap;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

fn mundo(material: &str) -> World {
    let ger = |id: &str, tipo: &str, p: &[(&str, Value)]| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params: Value::Map(
                    p.iter()
                        .map(|(k, v)| (k.to_string(), v.clone()))
                        .collect::<BTreeMap<_, _>>(),
                ),
            },
        )
    };
    let mut c: Scene = Scene::new("construcoes", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.iterations = 1;
    c.entidades = vec![
        ger("chao", "plano", &[("material", "terra".into())]),
        ger(
            "casa",
            "construcao",
            &[
                ("montagem", "casa".into()),
                ("material", material.into()),
                ("comprimento", Value::Float(4.4)),
                ("largura", Value::Float(4.0)),
                ("altura", Value::Float(2.6)),
                ("seed", Value::Int(5)),
            ],
        ),
    ];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

#[test]
fn casa_de_madeira_fica_de_pe_com_os_subpassos_dela() {
    let mut w = mundo("madeira");
    let corpo = w.entities["casa"].corpo;
    let n = w.sim.subpassos_de(corpo).expect("a casa pede subpassos");
    assert!((7..=12).contains(&n), "{n} subpassos");
    let restricoes = w.sim.constraints.count();
    for _ in 0..8 * 60 {
        w.step();
        if w.sim.corpo_dormindo(corpo) {
            break;
        }
    }
    assert!(w.sim.corpo_dormindo(corpo), "a casa inteira dorme");
    assert_eq!(w.sim.constraints.count(), restricoes, "nada se soltou");
    // dormindo, a cena volta aos quatro
    w.step();
    assert_eq!(w.sim.metrics().substeps, 4);
    // o pedido vai no save, e o que se mede é a casa inteira, não o que sobrou dela
    let s = w.snapshot("casa").expect("snapshot");
    let mut b = mundo("madeira");
    b.restore(&s).expect("restaurar");
    b.step();
    assert_eq!(b.sim.subpassos_de(b.entities["casa"].corpo), Some(n));
}

#[test]
fn casa_de_pedra_nao_pede_nada() {
    let w = mundo("pedra");
    assert_eq!(w.sim.subpassos_de(w.entities["casa"].corpo), None);
}
