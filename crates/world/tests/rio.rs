//! Rio com corrente: só o trecho perto de quem passa tem água simulada; ela corre, não baixa nem sobe, e age no que cai
//! nela.

use glam::Vec3;
use sim_core::{Dim, ParticleFlags, Phase, Transform};
use std::sync::Arc;
use world::ext::rio::RioExtension;
use world::quadro::{Publicador, QuadroMundo};
use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};

const NIVEL: f32 = 0.0;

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

/// Canal reto ao longo de X, com 0,8 m de fundo no meio e barranco dos dois lados.
/// Tora de madeira em cima d'água, em `x`.
fn tora(id: &str, x: f32) -> SceneEntity {
    let p = r#"{"material": "madeira", "tamanho": (x: 1.0, y: 0.3, z: 0.3), "raio": 0.05, "ligado": true}"#;
    entidade(id, "bloco", p).at(Vec3::new(x, 0.3, 0.0))
}

fn mundo(mais: Vec<SceneEntity>) -> World {
    let (nx, nz) = (61, 13);
    let alturas: Vec<String> = (0..nz)
        .flat_map(|j| (0..nx).map(move |_| ((j as f32 - 6.0).abs() * 2.0 - 3.0).clamp(-0.8, 1.5)))
        .map(|h: f32| format!("{h:.2}"))
        .collect();
    let mapa = format!(
        r#"{{"material": "terra", "nx": {nx}, "nz": {nz}, "celula": 2.0, "alturas": [{}]}}"#,
        alturas.join(", ")
    );
    let mut chao = entidade("chao", "mapa_alturas", &mapa);
    chao.transform.translation = Vec3::new(-60.0, 0.0, -12.0);
    let mut c: Scene = Scene::new("rio", Dim::D3);
    c.sim.substeps = 4;
    c.entidades = vec![
        chao,
        entidade(
            "rio",
            "agua",
            r#"{"tipo": "rio", "corrente": 1.0, "janela": 16.0, "espacamento": 0.3, "larguras": [7.0],
                "pontos": [(x: -58.0, y: 0.0, z: 0.0), (x: 0.0, y: 0.0, z: 0.0), (x: 58.0, y: 0.0, z: 0.0)]}"#,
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
    c.entidades.extend(mais);
    // só 4 m em volta do jogador ficam ativos, como num mundo grande
    let mut o = WorldOptions::default();
    o.lod.tamanho_regiao = 8.0;
    o.lod.politica.active_radius = 4.0;
    o.lod.politica.reduced_radius = 32.0;
    World::from_scene(c, o).expect("mundo")
}

fn ir(w: &mut World, x: f32, z: f32) {
    let t = Transform {
        translation: Vec3::new(x, 1.5, z),
        ..Transform::default()
    };
    w.move_entity("viajante", t).expect("mover");
}

fn ver(p: &mut Publicador, w: &World) -> Arc<QuadroMundo> {
    p.publicar(w, Default::default(), None);
    p.vitrine().par().atual
}

/// Quantas gotas, velocidade média ao longo do rio e altura da superfície em volta de `meio`.
fn agua(w: &World, meio: f32) -> (usize, f32, f32) {
    let p = &w.sim.particles;
    let gotas: Vec<usize> = (p.alive().map(|i| i as usize))
        .filter(|&i| p.phase[i] == Phase::Liquid)
        .collect();
    let perto: Vec<usize> = (gotas.iter().copied())
        .filter(|&i| (p.pos[i].x - meio).abs() < 4.0 && p.pos[i].z.abs() < 1.5)
        .collect();
    let v = perto.iter().map(|&i| p.vel[i].x).sum::<f32>() / perto.len().max(1) as f32;
    let mut topo: Vec<f32> = (perto.iter().map(|&i| p.pos[i].y + p.radius[i])).collect();
    topo.sort_by(f32::total_cmp);
    // o topo da camada de cima, sem as gotas que saltaram
    let y = topo.get(topo.len() * 95 / 100).copied().unwrap_or(f32::NAN);
    (gotas.len(), v, y)
}

fn centro(w: &World, id: &str) -> Vec3 {
    w.sim
        .body_center_of_mass(w.entities[id].corpo)
        .expect("corpo")
}

#[test]
fn trecho_corre_na_velocidade_pedida_e_no_nivel() {
    let mut w = mundo(vec![]);
    let mut p = Publicador::new();
    ir(&mut w, 0.0, 6.0);
    w.step_n(60);
    assert_eq!(ver(&mut p, &w).rios.len(), 1);
    let (n0, ..) = agua(&w, 0.0);
    for s in 0..6 {
        w.step_n(120);
        let (n, v, y) = agua(&w, 0.0);
        let s = 1 + (s + 1) * 2;
        println!("{s} s: {n} gotas (eram {n0}), {v:.2} m/s, superfície em {y:.2} m");
        assert!((0.6..1.5).contains(&v), "{v} m/s");
        assert!((y - NIVEL).abs() < 0.15, "superfície em {y} m");
        assert!(
            (n as f32 / n0 as f32 - 1.0).abs() < 0.12,
            "{n} gotas, eram {n0}"
        );
    }
}

#[test]
fn trecho_segue_quem_passa_e_acaba_quando_ele_vai_embora() {
    let mut w = mundo(vec![]);
    let mut p = Publicador::new();
    ir(&mut w, -10.0, 6.0);
    w.step_n(60);
    let antes = ver(&mut p, &w).rios[0].clone();
    ir(&mut w, 2.0, 6.0);
    w.step_n(30);
    let depois = ver(&mut p, &w).rios[0].clone();
    assert!(
        (depois.de - antes.de - 12.0).abs() < 0.01,
        "{antes:?} e {depois:?}"
    );
    let (_, v, y) = agua(&w, 2.0);
    assert!(
        (0.5..1.6).contains(&v) && (y - NIVEL).abs() < 0.2,
        "{v} m/s, {y} m"
    );
    ir(&mut w, 2.0, 60.0);
    w.step_n(3);
    assert!(ver(&mut p, &w).rios.is_empty());
    assert_eq!(agua(&w, 2.0).0, 0, "ficou água");
    // e volta cheio
    ir(&mut w, 2.0, 6.0);
    w.step_n(60);
    let (_, v, y) = agua(&w, 2.0);
    assert!(
        (0.5..1.6).contains(&v) && (y - NIVEL).abs() < 0.2,
        "{v} m/s, {y} m"
    );
}

#[test]
fn save_no_meio_do_rio_segue_igual() {
    let mut w = mundo(vec![tora("tora", -3.0)]);
    ir(&mut w, 0.0, 6.0);
    w.step_n(70);
    let bytes = (w.snapshot("rio").and_then(|s| s.to_bytes())).expect("save");
    let s = Snapshot::from_bytes(&bytes).expect("save");
    let mut z: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
    assert!(agua(&z, 0.0).0 > 1000, "o rio não voltou");
    w.step_n(90);
    z.step_n(90);
    assert_eq!(w.sim.state_hash(), z.sim.state_hash());
}

#[test]
fn personagem_longe_da_agua_simulada_sente_a_corrente() {
    let w = mundo(vec![]);
    let r = w.extension::<RioExtension>().expect("rio");
    let (s, v) = r.molhado(Vec3::new(45.0, -0.8, 0.0), 1.6).expect("no rio");
    assert!(
        (s - 0.5).abs() < 1e-4 && v.distance(Vec3::X) < 1e-4,
        "{s} {v}"
    );
    // na margem, em cima da ponte e depois do fim não há água
    for p in [
        Vec3::new(5.0, -0.8, 4.0),
        Vec3::new(5.0, 0.5, 0.0),
        Vec3::new(80.0, -0.8, 0.0),
    ] {
        assert_eq!(r.molhado(p, 1.6), None, "{p}");
    }
}

/// A tora e a tocha caem longe do pouco que fica ativo em volta do jogador: a tora boia, desce e molha, a tocha apaga.
#[test]
fn a_agua_leva_molha_e_apaga() {
    let tocha = |id: &str, onde: Vec3| {
        let p = r#"{"material": "madeira", "tamanho": (x: 0.6, y: 0.1, z: 0.1), "raio": 0.05, "ligado": true}"#;
        entidade(id, "bloco", p).at(onde)
    };
    let mut w = mundo(vec![
        tora("tora", -5.0),
        tora("seca", 0.0).at(Vec3::new(0.0, 1.8, 7.5)),
        tocha("tocha", Vec3::new(-2.0, 0.2, 0.0)),
        tocha("acesa", Vec3::new(1.5, 1.8, 7.5)),
    ]);
    ir(&mut w, 0.0, 6.0);
    w.step_n(2);
    for id in ["tocha", "acesa"] {
        for i in w.sim.body_particles(w.entities[id].corpo) {
            w.sim.particles.temperature[i as usize] = 600.0;
            w.sim.particles.flags[i as usize].insert(ParticleFlags::BURNING);
        }
    }
    let de = centro(&w, "tora");
    // quantas queimam, temperatura e umidade médias
    let conta = |w: &World, id: &str| {
        let ids = w.sim.body_particles(w.entities[id].corpo);
        let p = &w.sim.particles;
        let fogo = (ids.iter()).filter(|&&i| p.flags[i as usize].contains(ParticleFlags::BURNING));
        let media =
            |v: &[f32]| ids.iter().map(|&i| v[i as usize]).sum::<f32>() / ids.len().max(1) as f32;
        (fogo.count(), media(&p.temperature), media(&p.moisture))
    };
    // a tocha é brasa por dentro: leva uns segundos para esfriar
    for s in 1..=10 {
        w.step_n(60);
        println!("{s} s: tora em {:.2}", centro(&w, "tora"));
        for id in ["tora", "seca", "tocha", "acesa"] {
            println!("   {id}: {:?}", conta(&w, id));
        }
    }
    let ate = centro(&w, "tora");
    assert!(ate.x - de.x > 3.0, "andou {} m", ate.x - de.x);
    assert!(ate.y > -0.35, "afundou: {}", ate.y);
    let (molhada, seca) = (conta(&w, "tora").2, conta(&w, "seca").2);
    assert!(
        molhada > seca + 0.05,
        "umidade no rio {molhada}, no seco {seca}"
    );
    let (tocha, acesa) = (conta(&w, "tocha"), conta(&w, "acesa"));
    assert!(
        tocha.0 == 0 && acesa.0 > 0,
        "no rio {tocha:?}, no seco {acesa:?}"
    );
}

/// Pano e pessoa caídos no rio, longe do jogador. A pessoa desce com a corrente, e a que ficou em terra não sai do
/// lugar. O pano molha, desce um pouco e, encharcado, vai ao fundo.
#[test]
fn a_agua_leva_pano_e_gente() {
    let pano = r#"{"material": "tecido", "tamanho": (x: 0.8, y: 0.1, z: 0.8), "raio": 0.05, "ligado": true, "rigidez": 0.2}"#;
    let def = Value::map_from([
        ("species", Value::from("Humanoid")),
        ("height", Value::from(1.7)),
        ("mass", Value::from(68.0)),
    ]);
    let pessoa = |id: &str| {
        let (def, controlador) = (def.clone(), None);
        SceneEntity::new(id, EntityKind::Corpo { def, controlador })
    };
    let mut w = mundo(vec![
        entidade("pano", "bloco", pano).at(Vec3::new(-5.0, 0.4, 0.0)),
        pessoa("pessoa").at(Vec3::new(-3.0, -0.6, 0.0)),
        pessoa("em_terra").at(Vec3::new(2.0, 1.55, 8.0)),
    ]);
    ir(&mut w, 0.0, 6.0);
    w.step_n(2);
    let umida = |w: &World, id: &str| {
        let ids = w.sim.body_particles(w.entities[id].corpo);
        let m = &w.sim.particles.moisture;
        ids.iter().map(|&i| m[i as usize]).sum::<f32>() / ids.len().max(1) as f32
    };
    let ids = ["pano", "pessoa", "em_terra"];
    let antes = ids.map(|id| centro(&w, id));
    for s in 1..=8 {
        w.step_n(60);
        for id in ids {
            println!(
                "{s} s: {id} em {:.2}, umidade {:.2}",
                centro(&w, id),
                umida(&w, id)
            );
        }
    }
    let andou = |k: usize| centro(&w, ids[k]).x - antes[k].x;
    assert!(
        umida(&w, "pano") > 0.5 && andou(0) > 1.0,
        "o pano andou {} m",
        andou(0)
    );
    assert!(andou(1) > 3.0, "a pessoa andou {} m", andou(1));
    assert!(andou(2).abs() < 1.0, "em terra andou {} m", andou(2));
}
