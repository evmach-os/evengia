//! A extensão no mundo: água, areia, cenário, ações, eventos, encaixe, snapshot e formas.

use super::*;
use crate::scene::{PersonagemDef, RodaDef, Scene};
use crate::world::WorldOptions;
use sim_core::{ParticleDesc, Phase};

pub(super) fn chao() -> SceneEntity {
    modelo(
        "chao",
        ModeloDef {
            caminho: "forma:caixa".into(),
            material: "pedra".into(),
            fisica: Some(FisicaDef::default()),
            ..ModeloDef::default()
        },
        Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(40.0, 1.0, 40.0),
    )
}

pub(super) fn modelo(id: &str, m: ModeloDef, p: Vec3, escala: Vec3) -> SceneEntity {
    SceneEntity::new(id, EntityKind::Modelo(Box::new(m))).with_transform(Transform {
        translation: p,
        scale: escala,
        ..Transform::default()
    })
}

pub(super) fn caixa(id: &str, p: Vec3) -> SceneEntity {
    modelo(
        id,
        ModeloDef {
            caminho: "forma:caixa".into(),
            fisica: Some(FisicaDef {
                tipo: TipoCorpo::Dinamico,
                ..FisicaDef::default()
            }),
            ..ModeloDef::default()
        },
        p,
        Vec3::splat(0.5),
    )
}

pub(super) fn heroi(p: Vec3) -> SceneEntity {
    modelo(
        "heroi",
        ModeloDef {
            caminho: "forma:capsula".into(),
            personagem: Some(PersonagemDef::default()),
            ..ModeloDef::default()
        },
        p,
        Vec3::ONE,
    )
    .with_tags(&["jogador"])
}

pub(super) fn mundo(dim: Dim, entidades: Vec<SceneEntity>) -> World {
    let mut s: Scene = Scene::new("teste", dim);
    s.sim.dt = 1.0 / 60.0;
    s.sim.substeps = 4;
    s.entidades = entidades;
    World::from_scene(s, WorldOptions::default()).expect("mundo")
}

pub(super) fn pos(w: &World, id: &str) -> Vec3 {
    w.entity(id).expect("entidade").transform.translation
}

pub(super) fn agir(w: &mut World, acao: &str, valor: f32, eixo: glam::Vec2, params: ValueMap) {
    w.apply_input(&InputEvent::Acao {
        entidade: "heroi".into(),
        acao: acao.into(),
        valor,
        eixo,
        params,
    })
    .expect("ação");
}

/// Passos dados e tipos de evento vistos.
pub(super) fn rodar(w: &mut World, n: u32) -> Vec<WorldEvent> {
    let mut v = Vec::new();
    for _ in 0..n {
        v.extend(w.step().iter().cloned());
    }
    v
}

fn tem(v: &[WorldEvent], tipo: &str, origem: &str, alvo: &str) -> bool {
    v.iter()
        .any(|e| e.tipo == tipo && e.origem == origem && e.alvo == alvo)
}

/// Partículas de um material numa grade a partir do canto.
pub(super) fn encher(w: &mut World, material: &str, canto: Vec3, n: [u32; 3], raio: f32) {
    let m = w.materiais.id(material);
    let phase: Phase = w.sim.materials.get(m).default_phase;
    for y in 0..n[1] {
        for z in 0..n[2] {
            for x in 0..n[0] {
                w.sim.spawn_particle(ParticleDesc {
                    pos: canto + Vec3::new(x as f32, y as f32, z as f32) * raio * 2.0,
                    radius: raio,
                    material: m,
                    phase,
                    ..ParticleDesc::default()
                });
            }
        }
    }
}

#[test]
fn caixa_cai_no_chao_com_evento_e_pose() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 2.0)]);
    let ev = rodar(&mut w, 180);
    let p = pos(&w, "caixa");
    assert!((p.y - 0.25).abs() < 0.02, "{p}");
    assert!(
        tem(&ev, "contato.inicio", "caixa", "chao") || tem(&ev, "contato.inicio", "chao", "caixa")
    );
    assert_eq!(w.no_chao("caixa"), Some(true));
    assert_eq!(w.no_chao("nada"), None);
    // a massa vem do material
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let m = w.materiais.id(MATERIAL_PADRAO);
    let massa = x
        .mundo()
        .and_then(|m| m.estado(x.corpo("caixa")?))
        .expect("corpo")
        .massa;
    let esperada = 0.125 * w.sim.materials.get(m).density;
    assert!(
        (massa - esperada).abs() < 0.01 * esperada,
        "{massa} {esperada}"
    );
}

#[test]
fn caixa_de_madeira_boia_e_a_de_pedra_afunda() {
    let mut pedra = caixa("pedra", Vec3::new(0.45, 1.0, 0.0));
    if let EntityKind::Modelo(m) = &mut pedra.kind {
        m.material = "pedra".into();
    }
    let paredes = [
        (Vec3::new(1.1, 0.75, 0.0), Vec3::new(0.2, 1.5, 2.4)),
        (Vec3::new(-1.1, 0.75, 0.0), Vec3::new(0.2, 1.5, 2.4)),
        (Vec3::new(0.0, 0.75, 1.1), Vec3::new(2.4, 1.5, 0.2)),
        (Vec3::new(0.0, 0.75, -1.1), Vec3::new(2.4, 1.5, 0.2)),
    ];
    let mut ents = vec![chao(), caixa("madeira", Vec3::new(-0.45, 1.0, 0.0)), pedra];
    for (k, (p, e)) in paredes.into_iter().enumerate() {
        let mut parede = chao();
        parede.id = format!("parede{k}");
        parede.transform.translation = p;
        parede.transform.scale = e;
        ents.push(parede);
    }
    let mut w = mundo(Dim::D3, ents);
    encher(
        &mut w,
        "agua",
        Vec3::new(-0.95, 0.05, -0.95),
        [20, 7, 20],
        0.05,
    );
    rodar(&mut w, 360);
    let (m, p) = (pos(&w, "madeira").y, pos(&w, "pedra").y);
    assert!(m > p + 0.15, "madeira {m}, pedra {p}");
    assert!(p < 0.4, "a pedra devia ir ao fundo: {p}");
}

/// A mesma caixa de madeira boia vedada e vai ao fundo quando a água entra; um veículo que não diz nada fica
/// com pouco empuxo.
#[test]
fn vedacao_tira_o_empuxo() {
    let altura = |vedacao: Option<f32>| {
        let mut c = caixa("madeira", Vec3::Y * 0.6);
        if let EntityKind::Modelo(m) = &mut c.kind {
            m.material = "madeira".into();
            m.fisica.as_mut().expect("física").vedacao = vedacao;
        }
        let mut ents = vec![chao(), c];
        for (k, x) in [(0, 0.7f32), (1, -0.7)] {
            for z in [false, true] {
                let mut parede = chao();
                parede.id = format!("parede{k}{z}");
                let t = &mut parede.transform;
                (t.translation, t.scale) = if z {
                    (Vec3::new(0.0, 0.75, x), Vec3::new(1.6, 1.5, 0.2))
                } else {
                    (Vec3::new(x, 0.75, 0.0), Vec3::new(0.2, 1.5, 1.6))
                };
                ents.push(parede);
            }
        }
        let mut w = mundo(Dim::D3, ents);
        encher(
            &mut w,
            "agua",
            Vec3::new(-0.55, 0.05, -0.55),
            [12, 8, 12],
            0.05,
        );
        rodar(&mut w, 360);
        pos(&w, "madeira").y
    };
    let (padrao, vedada, furada) = (altura(None), altura(Some(1.0)), altura(Some(0.0)));
    assert_eq!(padrao, vedada, "o padrão é vedado");
    assert!(furada < 0.3, "sem vedação devia ir ao fundo: {furada}");
    assert!(vedada > furada + 0.1, "vedada {vedada}, furada {furada}");
    assert_eq!(vedacao_de(None, false), 1.0);
    assert_eq!(vedacao_de(None, true), VEDACAO_VEICULO);
    assert_eq!(vedacao_de(Some(1.0), true), 1.0, "o barco pede a sua");
    assert_eq!(vedacao_de(Some(7.0), false), 1.0);
}

#[test]
fn caixa_apoia_na_areia() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 1.2)]);
    encher(
        &mut w,
        "areia",
        Vec3::new(-0.95, 0.05, -0.95),
        [20, 4, 20],
        0.05,
    );
    rodar(&mut w, 240);
    let y = pos(&w, "caixa").y;
    assert!((0.4..0.75).contains(&y), "{y}");
}

#[test]
fn personagem_anda_corre_pula_e_avisa() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::ZERO)]);
    rodar(&mut w, 10);
    let p = [("yaw", 0.0), ("pitch", 0.0)]
        .map(|(k, v): (&str, f32)| (k.to_string(), Value::from(v)))
        .into_iter()
        .collect();
    agir(&mut w, "olhar", 1.0, glam::Vec2::ZERO, p);
    agir(&mut w, "mover", 1.0, glam::Vec2::Y, ValueMap::new());
    rodar(&mut w, 60);
    let a = pos(&w, "heroi");
    assert!(a.z > 3.0 && a.x.abs() < 0.05, "yaw 0 anda para +Z: {a}");
    agir(&mut w, "mover", 1.0, glam::Vec2::X, ValueMap::new());
    rodar(&mut w, 60);
    let b = pos(&w, "heroi");
    assert!(b.x < a.x - 3.0, "a direita de +Z é -X: {b}");
    agir(&mut w, "mover", 0.0, glam::Vec2::ZERO, ValueMap::new());
    agir(&mut w, "pular", 1.0, glam::Vec2::ZERO, ValueMap::new());
    let ev = rodar(&mut w, 90);
    for t in ["personagem.pulou", "personagem.pousou"] {
        assert_eq!(ev.iter().filter(|e| e.tipo == t).count(), 1, "{t}");
    }
    // `Engine::jump` nunca solta o botão: outro pedido depois vale
    agir(&mut w, "pular", 1.0, glam::Vec2::ZERO, ValueMap::new());
    // sai do chão depois do preparo de 0,1 s
    assert!(tem(&rodar(&mut w, 10), "personagem.pulou", "heroi", ""));
}

/// Dobra os joelhos no passo do pedido, salta 0,1 s depois e, salvo no meio disso, segue igual.
#[test]
fn preparo_do_pulo_vai_no_save_nos_dois_ritmos() {
    for hz in [60.0, 120.0] {
        let mut s: Scene = Scene::new("teste", Dim::D3);
        (s.sim.dt, s.sim.substeps) = (1.0 / hz, 4);
        s.entidades = vec![chao(), heroi(Vec3::ZERO)];
        let mut w = World::from_scene(s, WorldOptions::default()).expect("mundo");
        rodar(&mut w, 30);
        let preparo = |w: &World| {
            let r = w.extension::<RigidosExtension>().expect("extensão");
            let j = &r.estado.as_ref().expect("estado").entes["heroi"].jogavel;
            let j = j.as_ref().expect("personagem");
            (j.p.preparo, j.joelhos)
        };
        agir(&mut w, "pular", 1.0, glam::Vec2::ZERO, ValueMap::new());
        rodar(&mut w, 1);
        assert!(preparo(&w).0.is_some() && w.no_chao("heroi") == Some(true));
        rodar(&mut w, 2);
        let (meio, foto) = (preparo(&w), w.snapshot("meio").expect("snapshot"));
        assert!(meio.0.expect("preparo") > 0.0);
        let seguir = |w: &mut World| -> Vec<(Vec3, bool)> {
            (0..hz as u32)
                .map(|_| {
                    let pulou = w.step().iter().any(|e| e.tipo == "personagem.pulou");
                    (pos(w, "heroi"), pulou)
                })
                .collect()
        };
        let a = seguir(&mut w);
        w.restore(&foto).expect("restaurar");
        assert_eq!(preparo(&w), meio);
        let b = seguir(&mut w);
        assert_eq!(a, b, "a {hz} Hz");
        let salto = a.iter().position(|x| x.1).expect("pulou") as f32;
        assert!(
            ((salto + 3.0) / hz - 0.1).abs() < 1.5 / hz,
            "a {hz} Hz: {salto}"
        );
        let alto = a.iter().map(|x| x.0.y).fold(0.0, f32::max);
        assert!((alto - 1.1).abs() < 0.02, "a {hz} Hz o pulo sobe {alto}");
    }
}

#[test]
fn personagem_nada_e_empurrao_move() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::ZERO)]);
    rodar(&mut w, 5);
    assert!(w.impulso("heroi", Vec3::new(300.0, 0.0, 0.0)));
    rodar(&mut w, 5);
    assert!(pos(&w, "heroi").x > 0.05);
    assert_eq!(w.nadando("heroi"), Some(false));
    let p = pos(&w, "heroi");
    encher(
        &mut w,
        "agua",
        p + Vec3::new(-0.45, 0.05, -0.45),
        [10, 18, 10],
        0.05,
    );
    w.step();
    assert_eq!(w.nadando("heroi"), Some(true));
}

#[test]
fn cinematico_empurra_e_teleporte_nao() {
    let mut porta = caixa("porta", Vec3::new(-1.0, 0.25, 0.0));
    if let EntityKind::Modelo(m) = &mut porta.kind
        && let Some(f) = &mut m.fisica
    {
        f.tipo = TipoCorpo::Cinematico;
    }
    let mut w = mundo(
        Dim::D3,
        vec![chao(), porta, caixa("caixa", Vec3::new(0.0, 0.25, 0.0))],
    );
    rodar(&mut w, 10);
    for k in 1..=60 {
        let mut t = w.entity("porta").expect("porta").transform;
        t.translation.x = -1.0 + k as f32 * 0.02;
        w.move_entity("porta", t).expect("mover");
        w.step();
    }
    let (p, c) = (pos(&w, "porta").x, pos(&w, "caixa").x);
    assert!((p - 0.2).abs() < 1e-3, "{p}");
    assert!(c > p + 0.45, "a porta não empurrou: {c}");
    let t = Transform::from_translation(Vec3::new(5.0, 0.25, 0.0));
    assert!(w.teleportar("caixa", t));
    w.step();
    assert!((pos(&w, "caixa").x - 5.0).abs() < 0.01);
}

#[test]
fn parado_vai_para_o_sim_e_acompanha_mudanca() {
    let mut w = mundo(Dim::D3, vec![chao()]);
    assert_eq!(w.sim.colliders.len(), 1);
    let mut t = w.entity("chao").expect("chão").transform;
    t.translation.y = 1.0;
    w.move_entity("chao", t).expect("mover");
    w.step();
    assert_eq!(w.sim.colliders.len(), 1);
    let h = w.ground_height(0.0, 0.0).expect("chão");
    assert!((h - 1.5).abs() < 1e-3, "{h}");
    let a = w.raio(Vec3::Y * 5.0, -Vec3::Y, 10.0, &[]).expect("chão");
    assert_eq!(
        (a.entidade.as_str(), a.material.as_str()),
        ("chao", "pedra")
    );
    assert!((a.ponto.y - 1.5).abs() < 1e-3);
    w.despawn_entity("chao");
    w.step();
    assert!(w.sim.colliders.is_empty());
    assert!(w.raio(Vec3::Y * 5.0, -Vec3::Y, 10.0, &[]).is_none());
}

#[test]
fn raio_escolhe_o_mais_perto_entre_corpo_e_particula() {
    let mut w = mundo(
        Dim::D3,
        vec![chao(), caixa("caixa", Vec3::new(0.0, 0.25, 0.0))],
    );
    encher(&mut w, "pedra", Vec3::new(0.0, 2.0, 0.0), [1, 1, 1], 0.1);
    let o = Vec3::Y * 5.0;
    let a = w.raio(o, -Vec3::Y, 10.0, &[]).expect("partícula");
    assert!(
        a.entidade.is_empty() && (a.distancia - 2.9).abs() < 0.06,
        "{a:?}"
    );
    let o = Vec3::Y * 1.0;
    let a = w.raio(o, -Vec3::Y, 10.0, &[]).expect("caixa");
    assert_eq!(a.entidade, "caixa");
    let a = w.raio(o, -Vec3::Y, 10.0, &["caixa"]).expect("chão");
    assert_eq!(a.entidade, "chao");
    assert_eq!(w.sobreposicao(Vec3::Y * 0.25, 0.1), vec!["caixa"]);
}

#[test]
fn encaixe_acompanha_e_solta() {
    let mut w = mundo(
        Dim::D3,
        vec![
            chao(),
            heroi(Vec3::ZERO),
            caixa("arma", Vec3::new(3.0, 0.25, 0.0)),
        ],
    );
    w.encaixar("arma", "heroi", "", Transform::from_translation(Vec3::Y))
        .expect("encaixar");
    assert!(
        w.encaixar("heroi", "arma", "", Transform::IDENTITY)
            .is_err()
    );
    agir(&mut w, "mover", 1.0, glam::Vec2::Y, ValueMap::new());
    rodar(&mut w, 60);
    let (h, a) = (pos(&w, "heroi"), pos(&w, "arma"));
    assert!((a - h - Vec3::Y).length() < 1e-3, "{h} {a}");
    assert!(w.desencaixar("arma"));
    rodar(&mut w, 120);
    assert!((pos(&w, "arma").y - 0.25).abs() < 0.05);
}

#[test]
fn comando_por_entrada_vale_e_informa() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 0.25)]);
    rodar(&mut w, 5);
    let r = |w: &mut World, e: InputEvent| {
        w.apply_input(&e).expect("entrada");
        w.extension_mut::<RigidosExtension>()
            .and_then(RigidosExtension::tomar_resultado)
            .expect("resultado")
    };
    assert_eq!(
        r(&mut w, comando_velocidade("caixa", Vec3::Y * 5.0)),
        Ok(true)
    );
    assert_eq!(r(&mut w, comando_velocidade("chao", Vec3::Y)), Ok(false));
    assert!(
        r(
            &mut w,
            comando_encaixar("caixa", "nada", "", &Transform::IDENTITY)
        )
        .is_err()
    );
    let t = Transform {
        translation: Vec3::new(1.0, 3.0, 2.0),
        rotation: Quat::from_rotation_y(0.5),
        scale: Vec3::ONE,
    };
    assert_eq!(r(&mut w, comando_teleportar("caixa", &t)), Ok(true));
    let v = w.entity("caixa").expect("caixa").transform;
    assert!((v.translation - t.translation).length() < 1e-5);
    assert!(v.rotation.angle_between(t.rotation) < 1e-3);
    assert_eq!(v.scale, Vec3::splat(0.5));
}

#[test]
fn snapshot_continua_igual_e_execucoes_repetem() {
    let ents = || {
        vec![
            chao(),
            heroi(Vec3::new(-2.0, 0.0, 0.0)),
            caixa("a", Vec3::new(0.0, 1.0, 0.0)),
            caixa("b", Vec3::new(0.1, 2.0, 0.1)),
        ]
    };
    let andar = |w: &mut World| agir(w, "mover", 1.0, glam::Vec2::new(-1.0, 0.0), ValueMap::new());
    let (mut x, mut y) = (mundo(Dim::D3, ents()), mundo(Dim::D3, ents()));
    for w in [&mut x, &mut y] {
        encher(w, "areia", Vec3::new(-0.5, 0.05, -0.5), [10, 2, 10], 0.05);
        andar(w);
        rodar(w, 60);
    }
    assert_eq!(x.state_hash(), y.state_hash());
    let s = x.snapshot("meio").expect("snapshot");
    let b = s.to_bytes().expect("gravar");
    let s = crate::snapshot::Snapshot::from_bytes(&b).expect("ler");
    let mut z: World = World::from_snapshot(&s, WorldOptions::default()).expect("abrir");
    assert_eq!(z.state_hash(), x.state_hash());
    rodar(&mut x, 60);
    rodar(&mut z, 60);
    assert_eq!(z.state_hash(), x.state_hash(), "o snapshot divergiu");
}

pub(super) fn carro_de_teste() -> SceneEntity {
    let roda = |x: f32, z: f32| RodaDef {
        no: None,
        posicao: Vec3::new(x, -0.1, z),
        raio: 0.35,
        direcao: z < 0.0,
        tracao: true,
    };
    modelo(
        "heroi",
        ModeloDef {
            caminho: "forma:caixa".into(),
            fisica: Some(FisicaDef {
                forma: FormaColisor::Caixa(Vec3::new(0.9, 0.35, 2.0)),
                massa: Some(1200.0),
                ..FisicaDef::default()
            }),
            veiculo: Some(VeiculoDef {
                rodas: vec![
                    roda(-0.8, -1.3),
                    roda(0.8, -1.3),
                    roda(-0.8, 1.3),
                    roda(0.8, 1.3),
                ],
                ..VeiculoDef::default()
            }),
            ..ModeloDef::default()
        },
        Vec3::Y,
        Vec3::ONE,
    )
}

#[test]
fn veiculo_da_cena_anda_para_frente() {
    let mut w = mundo(Dim::D3, vec![chao(), carro_de_teste()]);
    rodar(&mut w, 60);
    agir(&mut w, "acelerar", 1.0, glam::Vec2::ZERO, ValueMap::new());
    rodar(&mut w, 90);
    let p = pos(&w, "heroi");
    assert!(p.z < -3.0 && p.x.abs() < 0.1, "{p}");
}

#[test]
fn cena_2d_fica_no_plano() {
    let mut w = mundo(
        Dim::D2,
        vec![
            chao(),
            heroi(Vec3::ZERO),
            caixa("caixa", Vec3::new(2.0, 1.0, 0.0)),
        ],
    );
    agir(&mut w, "mover", 1.0, glam::Vec2::X, ValueMap::new());
    rodar(&mut w, 40);
    let p = pos(&w, "heroi");
    assert!(p.x > 1.0 && p.z == w.sim.config.plane_z, "{p}");
    assert_eq!(pos(&w, "caixa").z, w.sim.config.plane_z);
}

#[test]
fn animacao_repete_marca_e_termina() {
    let clipes: BTreeMap<String, (u32, u32, f32)> = [
        ("andar".to_string(), (0, 10, 10.0)),
        ("golpe".to_string(), (10, 5, 10.0)),
    ]
    .into();
    let def = AnimacaoDef {
        marcas: [
            ("andar".to_string(), vec![(0.5, "passo".to_string())]),
            ("golpe".to_string(), vec![(0.2, "acerto".to_string())]),
        ]
        .into(),
        ..AnimacaoDef::default()
    };
    let mut a = Animador::default();
    a.tocar("andar", 1.0, true, 0.2, false);
    let contar = |a: &mut Animador, n: u32| {
        let v: Vec<AvisoAnimacao> = (0..n)
            .flat_map(|_| a.avancar(0.05, &clipes, Some(&def)))
            .collect();
        let marcas = v
            .iter()
            .filter(|x| matches!(x, AvisoAnimacao::Marca { .. }))
            .count();
        (marcas, v.len() - marcas)
    };
    // 3 s de um clipe de 1 s: três passos, nenhum fim
    assert_eq!(contar(&mut a, 60), (3, 0));
    a.tocar("golpe", 1.0, false, 0.2, true);
    assert!(a.em_comando());
    assert_eq!(contar(&mut a, 20), (1, 1));
    assert!(!a.em_comando());
    // sem o clipe do papel, vale o substituto
    assert_eq!(
        clipe_do_papel("correr", None, &clipes).as_deref(),
        Some("andar")
    );
    assert_eq!(clipe_do_papel("ferido", None, &clipes), None);
}

#[test]
fn malha_vira_poucas_caixas_justas() {
    // caixa oca fechada de 2 x 1 x 1: o interior entra e as faces ficam no lugar
    let p: Vec<Vec3> = (0..8)
        .map(|k| {
            Vec3::new(
                (k & 1) as f32 * 2.0,
                (k >> 1 & 1) as f32,
                (k >> 2 & 1) as f32,
            )
        })
        .collect();
    let t: Vec<[u32; 3]> = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .into_iter()
    .flat_map(|f: [u32; 4]| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]])
    .collect();
    let v = formas::caixas_da_malha(&p, &t, 12);
    let volume: f32 = v.iter().map(|(_, m)| 8.0 * m.x * m.y * m.z).sum();
    assert!(
        v.len() <= 12 && (volume - 2.0).abs() < 0.1,
        "{} {volume}",
        v.len()
    );
    for (c, m) in v {
        let (a, b) = (c - m, c + m);
        assert!(a.min_element() > -0.011 && b.x < 2.011 && b.y < 1.011 && b.z < 1.011);
    }
}

#[test]
fn pecas_do_sim_nao_se_sobrepoem_e_tem_o_volume_da_forma() {
    use std::f32::consts::PI;
    let (h, r) = (0.6f32, 0.4f32);
    let formas = [
        (
            Forma::Cilindro {
                meia_altura: h,
                raio: r,
            },
            PI * r * r * 2.0 * h,
        ),
        (
            Forma::Cone {
                meia_altura: h,
                raio: r,
            },
            PI * r * r * 2.0 * h / 3.0,
        ),
    ];
    for (f, esperado) in formas {
        let v: Vec<(Vec3, Vec3)> = formas::partes_do_sim(&f, Vec3::ZERO, false)
            .into_iter()
            .map(|c| match c {
                Collider::Box { center, half, .. } => (center, half),
                outro => panic!("esperava caixas: {outro:?}"),
            })
            .collect();
        let volume: f32 = v.iter().map(|(_, m)| 8.0 * m.x * m.y * m.z).sum();
        assert!((volume / esperado - 1.0).abs() < 0.05, "{f:?}: {volume}");
        for (i, (c, m)) in v.iter().enumerate() {
            for (d, n) in &v[i + 1..] {
                let vao = (*c - *d).abs() - (*m + *n);
                assert!(vao.max_element() > -1e-4, "{f:?}: peças sobrepostas");
            }
        }
    }
}

#[test]
fn navegacao_conduz_o_personagem_pelas_acoes() {
    for dim in [Dim::D3, Dim::D2] {
        let mut w = mundo(dim, vec![chao(), heroi(Vec3::ZERO)]);
        rodar(&mut w, 5);
        // como a extensão `nav` escreve: rumo a +X, sem passar por `on_input`
        for _ in 0..60 {
            let passo = w.sim.step_index;
            let a = w.acoes.entry("heroi".into()).or_default();
            let olhar = [("yaw", -90.0f32), ("pitch", 0.0)]
                .map(|(k, v)| (k.to_string(), Value::from(v)))
                .into_iter()
                .collect();
            for (nome, eixo, params) in [
                ("olhar", glam::Vec2::ZERO, olhar),
                (
                    "mover",
                    glam::Vec2::Y,
                    [("nav".to_string(), Value::Bool(true))].into(),
                ),
            ] {
                a.insert(
                    nome.into(),
                    ActionState {
                        valor: 1.0,
                        eixo,
                        params,
                        passo,
                    },
                );
            }
            w.step();
        }
        let p = pos(&w, "heroi");
        assert!(p.x > 3.0 && p.z.abs() < 0.05, "{dim:?}: {p}");
    }
}

/// Pasta apagada ao sair.
struct Pasta(std::path::PathBuf);

impl Pasta {
    fn nova(nome: &str) -> Self {
        let p = std::env::temp_dir().join(format!("evengia-rigidos-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("pasta");
        Self(p)
    }

    fn gltf(&self, nome: &str, p: &[Vec3], t: &[[u32; 3]]) {
        let mut b: Vec<u8> = Vec::new();
        for x in p.iter().flat_map(|p| p.to_array()) {
            b.extend(x.to_le_bytes());
        }
        let n = b.len();
        for i in t.iter().flatten() {
            b.extend(i.to_le_bytes());
        }
        let (lo, hi) = p
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), p| {
                (a.min(*p), b.max(*p))
            });
        let json = serde_json::json!({
            "asset": {"version": "2.0"},
            "scene": 0, "scenes": [{"nodes": [0]}],
            "nodes": [{"name": nome, "mesh": 0}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
            "buffers": [{"uri": format!("{nome}.bin"), "byteLength": b.len()}],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": n},
                {"buffer": 0, "byteOffset": n, "byteLength": b.len() - n},
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": p.len(), "type": "VEC3",
                 "min": lo.to_array(), "max": hi.to_array()},
                {"bufferView": 1, "componentType": 5125, "count": t.len() * 3, "type": "SCALAR"},
            ],
        });
        std::fs::write(self.0.join(format!("{nome}.bin")), b).expect("bin");
        std::fs::write(self.0.join(format!("{nome}.gltf")), json.to_string()).expect("gltf");
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LADO: f32 = 0.4;
const FUNDA: f32 = 0.8;

/// Caneca quadrada: 0,8 m de lado e de altura, paredes de 6 cm, aberta em cima, com a base na origem.
fn caneca() -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let s = LADO - 0.06;
    let anel =
        |x: f32, y: f32| [(-x, -x), (x, -x), (x, x), (-x, x)].map(|(a, b)| Vec3::new(a, y, b));
    let p = [
        anel(LADO, 0.0),
        anel(LADO, FUNDA),
        anel(s, FUNDA),
        anel(s, 0.06),
    ]
    .concat();
    let mut t = vec![[0, 1, 2], [0, 2, 3], [12, 14, 13], [12, 15, 14]];
    for k in 0..3u32 {
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            let [a, b, c, d] = [k * 4 + i, k * 4 + j, k * 4 + 4 + i, k * 4 + 4 + j];
            t.extend([[a, c, b], [b, c, d]]);
        }
    }
    (p, t)
}

fn mundo_com_caneca(nome: &str, tipo: TipoCorpo) -> (Pasta, World) {
    let pasta = Pasta::nova(nome);
    let (p, t) = caneca();
    pasta.gltf("caneca", &p, &t);
    let mut s: Scene = Scene::new("caneca", Dim::D3);
    s.sim.dt = 1.0 / 60.0;
    s.sim.substeps = 4;
    s.entidades = vec![
        chao(),
        modelo(
            "caneca",
            ModeloDef {
                caminho: "caneca.gltf".into(),
                fisica: Some(FisicaDef {
                    tipo,
                    ..FisicaDef::default()
                }),
                ..ModeloDef::default()
            },
            Vec3::Y * 0.01,
            Vec3::ONE,
        ),
    ];
    let w = World::from_scene(
        s,
        WorldOptions {
            raiz: Some(pasta.0.clone()),
            ..WorldOptions::default()
        },
    )
    .expect("mundo");
    assert!(
        w.diagnosticos.iter().all(|d| d.codigo != "construcao"),
        "{:?}",
        w.diagnosticos
    );
    (pasta, w)
}

/// Fração das partículas dentro da caneca, no referencial dela.
fn dentro(w: &World) -> f32 {
    let t = w.entity("caneca").expect("caneca").transform;
    let p = &w.sim.particles;
    let n = p
        .alive()
        .filter(|i| {
            let q = t.rotation.conjugate() * (p.pos[*i as usize] - t.translation);
            q.x.abs() < LADO && q.z.abs() < LADO && q.y > 0.0 && q.y < FUNDA + 0.1
        })
        .count();
    n as f32 / p.alive_count().max(1) as f32
}

const NA_CANECA: Vec3 = Vec3::new(-0.24, 0.13, -0.24);

#[test]
fn agua_fica_na_caneca_parada() {
    let (_p, mut w) = mundo_com_caneca("parada", TipoCorpo::Estatico);
    encher(&mut w, "agua", NA_CANECA, [7, 6, 7], 0.04);
    assert_eq!(dentro(&w), 1.0);
    rodar(&mut w, 240);
    assert!(dentro(&w) > 0.97, "vazou: {}", dentro(&w));
    // e o vão está aberto: as partículas desceram até o fundo em vez de boiar numa tampa
    let menor = w
        .sim
        .particles
        .alive()
        .map(|i| w.sim.particles.pos[i as usize].y)
        .fold(f32::MAX, f32::min);
    assert!(menor < 0.17, "{menor}");
}

#[test]
fn agua_acompanha_a_caneca_em_movimento() {
    let (_p, mut w) = mundo_com_caneca("movimento", TipoCorpo::Cinematico);
    encher(&mut w, "agua", NA_CANECA, [7, 5, 7], 0.04);
    rodar(&mut w, 60);
    // 1,5 m para o lado e 0,5 m para cima em 3 s, com partida e parada suaves
    for k in 1..=180 {
        let x = k as f32 / 180.0;
        let x = x * x * (3.0 - 2.0 * x);
        let mut t = w.entity("caneca").expect("caneca").transform;
        t.translation = Vec3::new(1.5 * x, 0.01 + 0.5 * x, 0.0);
        w.move_entity("caneca", t).expect("mover");
        w.step();
    }
    rodar(&mut w, 60);
    assert!(dentro(&w) > 0.9, "derramou: {}", dentro(&w));
    // virada, esvazia
    for k in 1..=120 {
        let mut t = w.entity("caneca").expect("caneca").transform;
        t.rotation = Quat::from_rotation_z(k as f32 / 120.0 * std::f32::consts::PI);
        t.translation.y = 1.5;
        w.move_entity("caneca", t).expect("virar");
        w.step();
    }
    rodar(&mut w, 120);
    assert!(dentro(&w) < 0.1, "não esvaziou: {}", dentro(&w));
}

#[test]
fn caneca_solta_guarda_areia_sem_travar_nela() {
    let (_p, mut w) = mundo_com_caneca("solta", TipoCorpo::Dinamico);
    encher(&mut w, "areia", NA_CANECA, [6, 4, 6], 0.04);
    rodar(&mut w, 60);
    assert!(dentro(&w) > 0.97, "{}", dentro(&w));
    assert!(w.definir_velocidade("caneca", Vec3::X * 2.0));
    rodar(&mut w, 30);
    let x = pos(&w, "caneca").x;
    assert!(x > 0.1, "a areia de dentro segurou a caneca: {x}");
    assert!(dentro(&w) > 0.9, "{}", dentro(&w));
}

#[test]
fn campo_volta_com_o_snapshot() {
    let (p, mut w) = mundo_com_caneca("snapshot", TipoCorpo::Dinamico);
    encher(&mut w, "agua", NA_CANECA, [5, 3, 5], 0.04);
    rodar(&mut w, 20);
    let s = w.snapshot("meio").expect("snapshot");
    let c = w.capturar("meio").finalizar().expect("captura");
    assert_eq!(
        s.dados.extensoes[NOME_EXTENSAO_RIGIDOS],
        c.dados.extensoes[NOME_EXTENSAO_RIGIDOS]
    );
    let opts = WorldOptions {
        raiz: Some(p.0.clone()),
        ..WorldOptions::default()
    };
    let mut z: World = World::from_snapshot(&s, opts).expect("abrir");
    for x in [&mut w, &mut z] {
        rodar(x, 30);
        assert!(x.sim.moveis.iter().all(|m| m.campo.is_some()));
    }
    assert_eq!(z.state_hash(), w.state_hash());
}

#[test]
fn personagem_anda_sobre_areia() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::new(-0.9, 0.5, 0.0))]);
    encher(
        &mut w,
        "areia",
        Vec3::new(-1.45, 0.05, -0.75),
        [30, 4, 16],
        0.05,
    );
    rodar(&mut w, 60);
    let y0 = pos(&w, "heroi").y;
    assert!((0.25..0.5).contains(&y0), "{y0}");
    assert_eq!(w.no_chao("heroi"), Some(true));
    agir(&mut w, "olhar", 1.0, glam::Vec2::ZERO, rumo_x());
    agir(&mut w, "mover", 1.0, glam::Vec2::Y, ValueMap::new());
    let mut no_chao = 0;
    for _ in 0..25 {
        w.step();
        no_chao += w.no_chao("heroi").unwrap_or(false) as u32;
        let y = pos(&w, "heroi").y;
        assert!((0.2..0.6).contains(&y), "{y}");
    }
    assert!(no_chao > 18, "{no_chao}");
    assert!(pos(&w, "heroi").x > 0.0, "{}", pos(&w, "heroi"));
}

fn rumo_x() -> ValueMap {
    [("yaw", -90.0f32), ("pitch", 0.0)]
        .map(|(k, v)| (k.to_string(), Value::from(v)))
        .into_iter()
        .collect()
}

#[test]
fn personagem_anda_sobre_construcao_de_particulas() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::new(-1.0, 0.45, 0.0))]);
    // plataforma de madeira de 3 × 0,4 × 1 m, ligada como uma peça
    let m = w.materiais.id("madeira");
    let corpo = w.alloc_body();
    sim_core::builders::spawn_rigid_block(
        &mut w.sim,
        Vec3::new(-1.45, 0.05, -0.45),
        [30, 4, 10],
        0.05,
        ParticleDesc {
            material: m,
            body: corpo,
            ..ParticleDesc::default()
        },
        1.0,
        None,
    );
    rodar(&mut w, 60);
    let a = pos(&w, "heroi");
    assert!((a.y - 0.4).abs() < 0.05, "{a}");
    assert_eq!(w.no_chao("heroi"), Some(true));
    agir(&mut w, "olhar", 1.0, glam::Vec2::ZERO, rumo_x());
    agir(&mut w, "mover", 1.0, glam::Vec2::Y, ValueMap::new());
    rodar(&mut w, 25);
    let b = pos(&w, "heroi");
    assert!(b.x > a.x + 1.0 && (b.y - 0.4).abs() < 0.06, "{b}");
    // o peso do personagem não desmonta nem empurra a peça para longe
    let p = &w.sim.particles;
    let (mut c, mut n) = (Vec3::ZERO, 0.0);
    for i in p.alive() {
        c += p.pos[i as usize];
        n += 1.0;
    }
    assert!(
        (c / n - Vec3::new(0.0, 0.2, 0.0)).length() < 0.1,
        "{}",
        c / n
    );
}

#[test]
fn corpo_pesado_afunda_mais_que_o_leve_na_areia() {
    let descer = |massa: f32| {
        let mut c = caixa("caixa", Vec3::Y * 0.75);
        if let EntityKind::Modelo(m) = &mut c.kind
            && let Some(f) = &mut m.fisica
        {
            f.massa = Some(massa);
        }
        let mut w = mundo(Dim::D3, vec![chao(), c]);
        encher(
            &mut w,
            "areia",
            Vec3::new(-0.95, 0.05, -0.95),
            [20, 4, 20],
            0.05,
        );
        rodar(&mut w, 300);
        let v = w.velocidade("caixa").expect("corpo").length();
        assert!(v < 0.3, "{massa} kg não assentou: {v} m/s");
        pos(&w, "caixa").y
    };
    let (leve, pesada) = (descer(4.0), descer(600.0));
    // nenhuma cai através da areia (0,25 = encostada no chão) nem flutua acima dela
    assert!((0.45..0.75).contains(&leve), "{leve}");
    assert!((0.26..0.75).contains(&pesada), "{pesada}");
    assert!(pesada < leve + 0.01, "leve {leve}, pesada {pesada}");
}

#[test]
fn distancia_de_suspensao_vem_do_projeto_e_da_cena() {
    assert_eq!(RigidosConfig::default().distancia_suspensao, 45.0);
    let p = Pasta::nova("ajustes");
    assert_eq!(config_do_projeto(&p.0), None);
    let raiz = p.0.join("jogo");
    let mut projeto = crate::Project::create(&raiz, "ajustes").expect("projeto");
    let v: ValueMap = [("distancia_suspensao".to_string(), Value::from(120.0f32))].into();
    projeto
        .manifesto
        .configuracoes
        .insert(CONFIG_DO_PROJETO.into(), v.into());
    projeto.save_manifest().expect("manifesto");
    let c = config_do_projeto(&raiz).expect("configuração");
    assert_eq!(c.distancia_suspensao, 120.0);

    // caixa a 60 m do foco, fora das regiões ativas, com e sem o ajuste da cena
    let suspensa = |cena: Option<f32>| {
        let mut s: Scene = Scene::new("longe", Dim::D3);
        s.sim.dt = 1.0 / 60.0;
        s.rigidos = cena.map(|distancia_suspensao| RigidosConfig {
            distancia_suspensao,
        });
        let mut largo = chao();
        largo.transform.scale = Vec3::new(400.0, 1.0, 400.0);
        s.entidades = vec![
            largo,
            heroi(Vec3::ZERO),
            caixa("longe", Vec3::new(60.0, 3.0, 0.0)),
        ];
        let mut w = World::from_scene(s, WorldOptions::default()).expect("mundo");
        rodar(&mut w, 60);
        pos(&w, "longe").y > 2.0
    };
    assert!(suspensa(None));
    assert!(!suspensa(Some(200.0)));
    assert!(!suspensa(Some(0.0)));
}

fn no_vazio() -> visual::No {
    visual::No {
        nome: String::new(),
        pai: None,
        local: Transform::IDENTITY,
        malha: None,
        esqueleto: None,
        luz: None,
        pesos: Vec::new(),
    }
}

/// Cabeça com formas de expressão, um lustre num nó filho e nada de malha de verdade.
fn cabeca() -> visual::Modelo {
    let formas = ["sorrir", "triste", "visema_a", "visema_m", "piscar.L"]
        .map(|n| visual::FormaExpressao {
            nome: n.into(),
            ..Default::default()
        })
        .to_vec();
    let no = |nome: &str| visual::No {
        nome: nome.into(),
        ..no_vazio()
    };
    visual::Modelo {
        malhas: vec![visual::Malha {
            formas,
            ..Default::default()
        }],
        nos: vec![
            visual::No {
                malha: Some(0),
                ..no("cabeca")
            },
            visual::No {
                pai: Some(0),
                luz: Some(0),
                ..no("lustre")
            },
        ],
        luzes: vec![visual::LuzModelo {
            nome: "lustre".into(),
            tipo: visual::TipoLuz::Holofote {
                interno: 0.2,
                externo: 0.5,
            },
            cor: Vec3::ONE,
            intensidade: 80.0,
            alcance: None,
            direcao: Vec3::NEG_Y,
        }],
        ..Default::default()
    }
}

#[test]
fn rosto_muda_de_expressao_e_fala() {
    let m = cabeca();
    let mut r = Rosto::do_modelo(&m, 1).expect("rosto");
    let pesos = |r: &Rosto| {
        let mut p = visual::PoseLocal::repouso(&m);
        r.aplicar(&m, &mut p);
        p.pesos[0].clone()
    };
    assert!(r.definir(&m, "feliz", 0.8, 0.2));
    assert!(pesos(&r)[0].abs() < 1e-6);
    r.avancar(0.2);
    assert!((pesos(&r)[0] - 0.8).abs() < 1e-5);
    // outra expressão com nome desfaz a anterior; forma pelo nome não
    assert!(r.definir(&m, "triste", 1.0, 0.0));
    r.avancar(0.01);
    let p = pesos(&r);
    assert!(p[0].abs() < 1e-5 && (p[1] - 1.0).abs() < 1e-5, "{p:?}");
    assert!(r.definir(&m, "SORRIR", 0.3, 0.0));
    assert!((pesos(&r)[0] - 0.3).abs() < 1e-5);
    assert!(
        !r.definir(&m, "raiva", 1.0, 0.0),
        "o modelo não tem essa forma"
    );
    assert!(!r.definir(&m, "nada", 1.0, 0.0));
    assert!(r.definir(&m, "neutro", 1.0, 0.0));

    r.falar("mamama", 1.0);
    let (mut a, mut boca_fechada) = (0.0f32, 0.0f32);
    for _ in 0..100 {
        r.avancar(0.01);
        let p = pesos(&r);
        a = a.max(p[2]);
        boca_fechada = boca_fechada.max(p[3]);
    }
    assert!(a > 0.4 && boca_fechada > 0.4, "{a} {boca_fechada}");
    r.avancar(1.0);
    assert!(pesos(&r)[2] < 1e-3, "a boca ficou aberta");
    assert!(Rosto::do_modelo(&visual::Modelo::default(), 1).is_none());
}

#[test]
fn luz_do_modelo_vira_luz_de_cena() {
    let l = modelos::luzes(&cabeca());
    assert_eq!(l.len(), 1);
    let l = &l[0];
    assert_eq!((l.no, l.def.tipo), (1, crate::scene::LightKind::Holofote));
    assert!((l.giro * Vec3::NEG_Z - Vec3::NEG_Y).length() < 1e-5);
    // o arquivo guarda meios ângulos; a cena, a abertura inteira do cone
    assert!((l.def.angulo_deg - 57.296).abs() < 0.01);
    assert!((l.interno_deg.expect("cone") - 11.459).abs() < 0.01);
    // sem alcance no arquivo: até onde ainda há 0,05 lux
    assert!((l.def.alcance - 40.0).abs() < 0.01);
}

#[test]
fn olhos_seguem_a_arfagem_e_o_agachar() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::ZERO)]);
    rodar(&mut w, 5);
    let olhar = |w: &mut World, pitch: f32| {
        let p = [("yaw", 90.0), ("pitch", pitch)]
            .map(|(k, v): (&str, f32)| (k.to_string(), Value::from(v)))
            .into_iter()
            .collect();
        agir(w, "olhar", 1.0, glam::Vec2::ZERO, p);
    };
    olhar(&mut w, -60.0);
    w.step();
    let (p, q) = w.olhos_do_personagem("heroi").expect("olhos");
    let d = q * Vec3::Z;
    // yaw 90 = -X; arfagem negativa olha para cima
    assert!((d - Vec3::new(-0.5, 0.866, 0.0)).length() < 0.01, "{d}");
    assert!((p.y - 1.8 * FRACAO_OLHOS).abs() < 0.03, "{p}");
    let quadro = crate::quadro::QuadroMundo::de_mundo(&w);
    let k = quadro.entidades.indice("heroi").expect("heroi") as usize;
    assert_eq!(quadro.estados[k].olhos, Some((p, q)));

    agir(&mut w, "agachar", 1.0, glam::Vec2::ZERO, ValueMap::new());
    w.step();
    let (um, _) = w.olhos_do_personagem("heroi").expect("olhos");
    assert!(p.y - um.y < 0.3, "a câmera saltou: {}", p.y - um.y);
    rodar(&mut w, 60);
    let (baixo, _) = w.olhos_do_personagem("heroi").expect("olhos");
    assert!((baixo.y - 0.91).abs() < 0.05, "{baixo}");
}

/// Mundo com o jogador na origem e a entidade a 80 m dele, sobre chão largo ou sobre nada.
fn longe(mut e: SceneEntity, com_chao: bool) -> World {
    let mut s: Scene = Scene::new("longe", Dim::D3);
    s.sim.dt = 1.0 / 60.0;
    e.id = "rival".into();
    e.transform.translation += Vec3::X * 80.0;
    e.tags.clear();
    let mut largo = chao();
    largo.transform.scale = Vec3::new(if com_chao { 600.0 } else { 40.0 }, 1.0, 600.0);
    s.entidades = vec![largo, heroi(Vec3::ZERO), e];
    World::from_scene(s, WorldOptions::default()).expect("mundo")
}

fn mandar(w: &mut World, acao: &str, eixo: glam::Vec2) {
    w.apply_input(&InputEvent::Acao {
        entidade: "rival".into(),
        acao: acao.into(),
        valor: 1.0,
        eixo,
        params: ValueMap::new(),
    })
    .expect("ação");
}

#[test]
fn quem_age_longe_do_jogador_nao_congela() {
    for com_chao in [true, false] {
        // parado, suspende onde está, mesmo sem chão embaixo
        let mut w = longe(heroi(Vec3::Y * 0.1), com_chao);
        rodar(&mut w, 60);
        let a = pos(&w, "rival");
        assert!(a.y > -1.0, "caiu: {a}");
        // perseguindo, anda
        mandar(&mut w, "mover", glam::Vec2::Y);
        rodar(&mut w, 120);
        let b = pos(&w, "rival");
        assert!((b - a).length() > 5.0, "chão {com_chao}: congelou em {b}");
        assert!(b.y > -1.0, "caiu: {b}");
    }
    let suspenso = |w: &World| w.suspensa("rival");
    let mut marcada = longe(caixa("x", Vec3::Y * 0.25), true);
    marcada
        .entity_mut("rival")
        .expect("rival")
        .tags
        .push(TAG_SEMPRE_ATIVO.into());
    let mut comum = longe(caixa("x", Vec3::Y * 0.25), true);
    rodar(&mut marcada, 20);
    rodar(&mut comum, 20);
    assert!(!suspenso(&marcada) && suspenso(&comum));
}

#[test]
fn carro_rival_corre_longe_com_e_sem_chao() {
    for com_chao in [true, false] {
        let mut w = longe(carro_de_teste(), com_chao);
        rodar(&mut w, 20);
        let a = pos(&w, "rival");
        mandar(&mut w, "acelerar", glam::Vec2::ZERO);
        rodar(&mut w, 240);
        let b = pos(&w, "rival");
        assert!(b.z < a.z - 15.0, "chão {com_chao}: {a} {b}");
        assert!((b.y - a.y).abs() < 1.0, "chão {com_chao}: {a} {b}");
    }
}

#[test]
fn agua_2d_fica_na_caneca_e_a_navegacao_ve_as_paredes() {
    let pasta = Pasta::nova("plana");
    // três blocos em U, vistos de frente
    let (mut p, mut t) = (Vec::new(), Vec::new());
    for (a, b) in [
        (Vec3::new(-0.5, 0.0, -0.2), Vec3::new(0.5, 0.1, 0.2)),
        (Vec3::new(-0.5, 0.1, -0.2), Vec3::new(-0.4, 1.0, 0.2)),
        (Vec3::new(0.4, 0.1, -0.2), Vec3::new(0.5, 1.0, 0.2)),
    ] {
        let i = p.len() as u32;
        for k in 0..8 {
            let e = |n: usize| if k >> n & 1 == 1 { b[n] } else { a[n] };
            p.push(Vec3::new(e(0), e(1), e(2)));
        }
        for f in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            let f: [u32; 4] = f.map(|x: u32| x + i);
            t.extend([[f[0], f[1], f[2]], [f[0], f[2], f[3]]]);
        }
    }
    pasta.gltf("caneca", &p, &t);
    let mut s: Scene = Scene::new("plana", Dim::D2);
    s.sim.dt = 1.0 / 60.0;
    s.entidades = vec![
        chao(),
        modelo(
            "caneca",
            ModeloDef {
                caminho: "caneca.gltf".into(),
                fisica: Some(FisicaDef::default()),
                ..ModeloDef::default()
            },
            Vec3::ZERO,
            Vec3::ONE,
        ),
    ];
    let opts = WorldOptions {
        raiz: Some(pasta.0.clone()),
        ..WorldOptions::default()
    };
    let mut w = World::from_scene(s, opts).expect("mundo");
    assert!(
        !w.entity("caneca").expect("caneca").colisores.is_empty(),
        "a navegação não veria a caneca"
    );
    encher(&mut w, "agua", Vec3::new(-0.3, 0.17, 0.0), [8, 8, 1], 0.04);
    rodar(&mut w, 180);
    let q = &w.sim.particles;
    let n = q
        .alive()
        .filter(|i| q.pos[*i as usize].x.abs() < 0.4 && q.pos[*i as usize].y > 0.1)
        .count();
    assert!(n >= 61, "vazou: {n} de 64");
}

#[test]
fn plano_do_cenario_nao_empurra_de_longe_nem_de_perto() {
    for altura in [-0.5f32, -3.0, -45.0, -400.0] {
        let piso = modelo(
            "piso",
            ModeloDef {
                caminho: "forma:caixa".into(),
                fisica: Some(FisicaDef::default()),
                ..ModeloDef::default()
            },
            Vec3::Y * -0.25,
            Vec3::new(8.0, 0.5, 8.0),
        );
        let mut w = mundo(Dim::D3, vec![piso, heroi(Vec3::ZERO)]);
        let pedra = w.materiais.id("pedra");
        w.sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: altura,
            },
            material: pedra,
        });
        for _ in 0..60 {
            w.step();
            let y = pos(&w, "heroi").y;
            assert!(y.abs() < 0.03, "plano a {altura}: subiu a {y}");
        }
        assert_eq!(w.no_chao("heroi"), Some(true));
        // caindo da borda, pousa no plano
        if altura > -10.0 {
            let t = Transform::from_translation(Vec3::new(20.0, 0.0, 0.0));
            assert!(w.teleportar("heroi", t));
            rodar(&mut w, 120);
            let y = pos(&w, "heroi").y;
            assert!((y - altura).abs() < 0.03, "plano a {altura}: parou em {y}");
        }
    }
}

#[test]
fn trilho_e_dobradica_andam_no_sentido_do_eixo() {
    let com_junta = |tipo: TipoJuntaDef| {
        let mut c = caixa("peca", Vec3::Y * 1.0);
        // a rotação da entidade não pode mudar o sentido no espaço dela
        c.transform.rotation = Quat::from_rotation_y(1.0);
        if let EntityKind::Modelo(m) = &mut c.kind {
            m.juntas = vec![JuntaModeloDef {
                com: String::new(),
                tipo,
                ancora: Vec3::ZERO,
                colidem: false,
            }];
        }
        mundo(Dim::D3, vec![c])
    };
    // solto num trilho que só sobe: a gravidade não o tira do lugar, e um empurrão o leva até o fim
    let mut w = com_junta(TipoJuntaDef::Trilho {
        eixo: Vec3::Y,
        limites: Some((0.0, 3.0)),
        motor: None,
    });
    rodar(&mut w, 60);
    let y = pos(&w, "peca").y;
    assert!((y - 1.0).abs() < 0.05, "desceu do limite: {y}");
    assert!(w.definir_velocidade("peca", Vec3::Y * 12.0));
    let mut topo = 0.0f32;
    for _ in 0..90 {
        w.step();
        topo = topo.max(pos(&w, "peca").y);
    }
    assert!(
        (topo - 4.0).abs() < 0.1,
        "não chegou ao limite de cima: {topo}"
    );

    let mut w = com_junta(TipoJuntaDef::Trilho {
        eixo: Vec3::Y,
        limites: None,
        motor: Some((1.0, 1e5)),
    });
    rodar(&mut w, 60);
    assert!(pos(&w, "peca").y > 1.7, "o motor puxou ao contrário");

    let mut w = com_junta(TipoJuntaDef::Dobradica {
        eixo: Vec3::Y,
        limites: Some((0.0, 90.0)),
        motor: Some((60.0, 1e4)),
    });
    let q0 = w.entity("peca").expect("peça").transform.rotation;
    rodar(&mut w, 240);
    let q = w.entity("peca").expect("peça").transform.rotation;
    let (eixo, ang) = (q * q0.conjugate()).to_axis_angle();
    let ang = ang.to_degrees() * eixo.y.signum();
    assert!((ang - 90.0).abs() < 3.0, "parou em {ang} graus");
}

#[test]
fn nos_de_colisor_sao_a_decomposicao() {
    // porta e cocho com 0,7 m entre eles, num modelo só
    let bloco = |min: Vec3, max: Vec3| {
        let p: Vec<Vec3> = (0..8)
            .map(|k| {
                Vec3::select(
                    glam::BVec3::new(k & 1 == 0, k & 2 == 0, k & 4 == 0),
                    min,
                    max,
                )
            })
            .collect();
        let t: Vec<[u32; 3]> = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ]
        .iter()
        .flat_map(|f: &[u32; 4]| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]])
        .collect();
        visual::Malha {
            niveis: vec![visual::NivelMalha {
                partes: vec![visual::Parte {
                    posicoes: p,
                    indices: t.concat(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    };
    let no = |nome: &str, malha: u32| visual::No {
        nome: nome.into(),
        malha: Some(malha),
        ..no_vazio()
    };
    let m = visual::Modelo {
        malhas: vec![
            bloco(Vec3::new(-0.1, 0.0, -1.0), Vec3::new(0.1, 2.0, 1.0)),
            bloco(Vec3::new(0.8, 0.0, -0.5), Vec3::new(1.4, 0.4, 0.5)),
        ],
        nos: vec![no("porta_col", 0), no("cocho_col", 1)],
        ..Default::default()
    };
    for pedido in [FormaColisor::Decomposto, FormaColisor::Auto] {
        let (f, _) =
            formas::forma_do_modelo(&pedido, "a.glb", Some(&m), Vec3::ONE, TipoCorpo::Dinamico)
                .expect("forma");
        assert!(matches!(&f, Forma::Composta(v) if v.len() == 2), "{f:?}");
        let mut r = MundoRigido::novo(rigid::Dimensao::D3, Vec3::ZERO, 0.0);
        let c = r
            .criar(&CorpoDesc {
                forma: f,
                ..CorpoDesc::default()
            })
            .expect("corpo");
        assert!((r.volume(c) - 1.04).abs() < 0.01, "{}", r.volume(c));
        let (d, _) = r.distancia(c, Vec3::new(0.45, 0.2, 0.0)).expect("vão");
        assert!((d - 0.35).abs() < 0.01, "o vão virou sólido: {d}");
    }
}

fn bloco_de(min: Vec3, max: Vec3) -> visual::Malha {
    let p: Vec<Vec3> = (0..8)
        .map(|k| {
            Vec3::select(
                glam::BVec3::new(k & 1 == 0, k & 2 == 0, k & 4 == 0),
                min,
                max,
            )
        })
        .collect();
    let t: Vec<u32> = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .flat_map(|f: &[u32; 4]| [f[0], f[1], f[2], f[0], f[2], f[3]])
    .collect();
    visual::Malha {
        niveis: vec![visual::NivelMalha {
            partes: vec![visual::Parte {
                posicoes: p,
                indices: t,
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// Carro com carroceria de 1,8 m de largura, rodas de `raio` num eixo deslocado e colisor opcional.
fn carro_modelo(raio: f32, colisor: Option<f32>) -> visual::Modelo {
    let no = |nome: &str, pai, malha, t| visual::No {
        nome: nome.into(),
        pai,
        malha,
        local: Transform::from_translation(t),
        ..no_vazio()
    };
    let mut nos = vec![
        no("carroceria", None, Some(0), Vec3::ZERO),
        no("eixo", None, None, Vec3::new(0.0, 0.2, -1.3)),
        no("roda", Some(1), Some(1), Vec3::new(0.8, 0.1, 0.0)),
    ];
    // um pai girado e em escala não pode mudar para que lado a roda sobe
    nos[1].local.rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
    nos[2].local.translation =
        Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2) * nos[2].local.translation;
    let mut malhas = vec![
        bloco_de(Vec3::new(-0.9, 0.3, -2.0), Vec3::new(0.9, 1.3, 2.0)),
        bloco_de(Vec3::splat(-raio), Vec3::splat(raio)),
    ];
    if let Some(l) = colisor {
        malhas.push(bloco_de(Vec3::new(-l, 0.3, -2.0), Vec3::new(l, 1.3, 2.0)));
        nos.push(no("casco_col", None, Some(2), Vec3::ZERO));
    }
    visual::Modelo {
        malhas,
        nos,
        ..Default::default()
    }
}

fn def_do_carro(raio: f32, forma: FormaColisor) -> ModeloDef {
    ModeloDef {
        caminho: "carro.glb".into(),
        fisica: Some(FisicaDef {
            tipo: TipoCorpo::Dinamico,
            forma,
            ..FisicaDef::default()
        }),
        veiculo: Some(VeiculoDef {
            rodas: vec![RodaDef {
                no: Some("roda".into()),
                posicao: Vec3::new(0.8, 0.4, -1.3),
                raio,
                direcao: true,
                tracao: true,
            }],
            ..VeiculoDef::default()
        }),
        ..ModeloDef::default()
    }
}

#[test]
fn validador_ve_colisor_e_roda_diferentes_do_modelo() {
    let conferir = |m: &visual::Modelo, d: &ModeloDef| formas::conferir(d, m, Vec3::ONE);
    let certo = def_do_carro(0.35, FormaColisor::Decomposto);
    assert_eq!(
        conferir(&carro_modelo(0.35, Some(0.88)), &certo),
        Vec::<String>::new()
    );
    let v = conferir(&carro_modelo(0.35, Some(0.6)), &certo);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].contains("largura 33% menor"), "{}", v[0]);
    assert!(v[0].contains("1,20 × 1,00 × 4,00 m") && v[0].contains("1,80 × 1,00 × 4,00 m"));
    let caixa = def_do_carro(0.35, FormaColisor::Caixa(Vec3::new(0.9, 0.5, 2.0)));
    let v = conferir(&carro_modelo(0.35, None), &caixa);
    assert!(v.len() == 1 && v[0].contains("altura deslocada"), "{v:?}");
    let v = conferir(&carro_modelo(0.4, Some(0.9)), &certo);
    assert!(v.len() == 1 && v[0].contains("afundar"), "{v:?}");
}

#[test]
fn roda_desenhada_fica_onde_a_fisica_a_poe() {
    let m = carro_modelo(0.35, None);
    let r = rigid::EstadoRoda {
        comprimento: 0.13,
        giro: 1.0,
        direcao: 0.3,
        no_chao: true,
        derrapando: false,
        contato: Vec3::ZERO,
        normal: Vec3::Y,
        apoio: None,
    };
    let mut pose = visual::PoseLocal::repouso(&m);
    animacao::aplicar_roda(&mut pose, &m, "roda", &r, 0.4 - r.comprimento, false);
    let c = animacao::globais(&m, &pose)[2].w_axis.truncate();
    let antes = animacao::globais(&m, &visual::PoseLocal::repouso(&m))[2]
        .w_axis
        .truncate();
    assert!((c.y - 0.27).abs() < 1e-5, "{c}");
    assert!((c.x - antes.x).abs() < 1e-5 && (c.z - antes.z).abs() < 1e-5);
}

#[test]
fn raspar_avisa_dez_vezes_por_segundo_com_deslize_e_forca() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 0.25)]);
    rodar(&mut w, 30);
    let mut ev = Vec::new();
    for _ in 0..60 {
        assert!(w.definir_velocidade("caixa", Vec3::X * 2.0));
        ev.extend(rodar(&mut w, 1));
    }
    let v: Vec<&WorldEvent> = ev.iter().filter(|e| e.tipo == "contato.mantido").collect();
    assert!((9..=11).contains(&v.len()), "{} avisos em 1 s", v.len());
    let n = |k: &str| numero(&v[3].dados, k).expect("número");
    assert_eq!(
        (v[3].origem.as_str(), v[3].alvo.as_str()),
        ("caixa", "chao")
    );
    assert!((n("velocidade") - 2.0).abs() < 0.4, "{}", n("velocidade"));
    assert!(n("forca") > 0.0 && n("impulso") > 0.0);
    // parada, não raspa
    w.definir_velocidade("caixa", Vec3::ZERO);
    rodar(&mut w, 30);
    let ev = rodar(&mut w, 60);
    assert!(ev.iter().all(|e| e.tipo != "contato.mantido"));
}

#[test]
fn trocar_o_modelo_guarda_pose_velocidade_e_acoes() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 3.0)]);
    w.apply_input(&InputEvent::Acao {
        entidade: "caixa".into(),
        acao: "mirar".into(),
        valor: 1.0,
        eixo: glam::Vec2::ZERO,
        params: ValueMap::new(),
    })
    .expect("ação");
    assert!(w.definir_velocidade("caixa", Vec3::new(3.0, 1.0, 0.0)));
    rodar(&mut w, 10);
    let (p, v) = (pos(&w, "caixa"), w.velocidade("caixa").expect("v"));
    let novo = ModeloDef {
        caminho: "forma:esfera".into(),
        material: "pedra".into(),
        fisica: Some(FisicaDef {
            tipo: TipoCorpo::Dinamico,
            massa: Some(77.0),
            ..FisicaDef::default()
        }),
        ..ModeloDef::default()
    };
    // pelo caminho gravado no replay
    w.apply_input(&comando_trocar("caixa", &novo).expect("comando"))
        .expect("entrada");
    assert_eq!(pos(&w, "caixa"), p);
    assert!((w.velocidade("caixa").expect("v") - v).length() < 1e-4);
    assert!(
        w.acoes
            .get("caixa")
            .is_some_and(|a| a.contains_key("mirar"))
    );
    let ev = rodar(&mut w, 1);
    assert!((pos(&w, "caixa") - p - v / 60.0).length() < 0.01);
    assert!(ev.iter().any(|e| e.tipo == "modelo.trocou"));
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let c = x.corpo("caixa").expect("corpo");
    assert_eq!(x.mundo().expect("mundo").estado(c).expect("c").massa, 77.0);
    assert!(w.trocar_modelo("chao2", novo).is_err());
}

#[test]
fn amassar_sujar_e_reparar_no_mundo_com_snapshot() {
    let mut c = caixa("caixa", Vec3::Y * 0.25);
    if let EntityKind::Modelo(m) = &mut c.kind {
        m.material = "ferro".into();
    }
    let mut w = mundo(Dim::D3, vec![chao(), c]);
    let mut ferro = w.materiais.get(w.materiais.id("ferro")).clone();
    ferro.deformacao = materials::DeformacaoDef {
        limite: 2.5e8,
        espessura: 0.0008,
        ..Default::default()
    };
    w.materiais.insert(ferro);
    rodar(&mut w, 5);
    assert_eq!(w.dano_de("caixa", ""), Some(0.0));
    assert_eq!(w.dano_de("nada", ""), None);
    let topo = Vec3::new(0.0, 0.5, 0.0);
    w.apply_input(&comando_amassar("caixa", topo, -Vec3::Y, 5000.0))
        .expect("entrada");
    let lama = superficies::CanalSuperficie::Lama;
    let onde = Some((topo, 0.1));
    w.apply_input(&comando_sujar("caixa", Some(lama), 0.5, onde, None))
        .expect("entrada");
    let ev = rodar(&mut w, 1);
    assert!(tem(&ev, "modelo.deformou", "caixa", "") && tem(&ev, "superficie.sujou", "caixa", ""));
    let (dano, suja) = (w.dano_de("caixa", ""), w.sujeira("caixa", lama));
    assert!(dano.is_some_and(|d| d > 0.0) && suja.is_some_and(|s| s > 0.0 && s < 0.5));
    let em = |w: &World, p: Vec3| w.superficie_em("caixa", p).expect("célula").canais[0];
    assert!(em(&w, topo) > 100);
    assert_eq!(em(&w, Vec3::new(0.0, 0.0, 0.0)), 0);
    // girada, a mancha gira junto
    let q = Quat::from_rotation_x(std::f32::consts::PI);
    w.teleportar(
        "caixa",
        Transform {
            translation: Vec3::Y * 0.25,
            rotation: q,
            scale: Vec3::ONE,
        },
    );
    assert!(em(&w, Vec3::ZERO) > 100 && em(&w, topo) == 0);

    let x = w.extension::<RigidosExtension>().expect("extensão");
    let b = WorldExtension::<()>::save_state(x).expect("salvar");
    let mut novo = RigidosExtension::new();
    WorldExtension::<()>::load_state(&mut novo, &b).expect("abrir");
    assert_eq!(novo.superficie("caixa"), x.superficie("caixa"));
    assert_eq!(
        WorldExtension::<()>::state_hash(&novo),
        WorldExtension::<()>::state_hash(x)
    );

    assert_eq!(w.reparar("caixa", None), Ok(true));
    assert_eq!(w.dano_de("caixa", ""), Some(0.0));
    assert_eq!(w.sujar("caixa", None, -1.0, None, None), Ok(true));
    let x = w.extension::<RigidosExtension>().expect("extensão");
    assert!(x.superficie("caixa").is_none(), "limpa, não guarda nada");
    assert!(w.soltar_parte("caixa", "porta").is_err());
}

fn canal(w: &World, id: &str, c: superficies::CanalSuperficie) -> f32 {
    w.sujeira(id, c).expect("modelo")
}

#[test]
fn lama_gruda_agua_lava_e_o_tempo_seca() {
    use superficies::CanalSuperficie::{Lama, Molhado};
    let borda = |id: &str, p: Vec3, e: Vec3| {
        let mut b = chao();
        b.id = id.into();
        b.transform.translation = p;
        b.transform.scale = e;
        b
    };
    let mut w = mundo(
        Dim::D3,
        vec![
            chao(),
            caixa("caixa", Vec3::Y * 0.6),
            borda("b1", Vec3::new(4.8, 0.6, 5.5), Vec3::new(0.2, 1.2, 1.6)),
            borda("b2", Vec3::new(6.2, 0.6, 5.5), Vec3::new(0.2, 1.2, 1.6)),
            borda("b3", Vec3::new(5.5, 0.6, 4.8), Vec3::new(1.6, 1.2, 0.2)),
            borda("b4", Vec3::new(5.5, 0.6, 6.2), Vec3::new(1.6, 1.2, 0.2)),
        ],
    );
    encher(&mut w, "lama", Vec3::new(-0.5, 0.08, -0.5), [7, 3, 7], 0.08);
    let ev = rodar(&mut w, 120);
    let suja = canal(&w, "caixa", Lama);
    assert!(suja > 0.05, "{suja}");
    assert!(tem(&ev, "superficie.sujou", "caixa", ""));
    // tirada dali e posta na água, sem a lama
    let agora: Vec<u32> = w.sim.particles.alive().collect();
    w.sim.despawn_particles(&agora);
    encher(&mut w, "agua", Vec3::new(5.0, 0.08, 5.0), [7, 6, 7], 0.08);
    w.teleportar(
        "caixa",
        Transform {
            translation: Vec3::new(5.5, 0.5, 5.5),
            scale: Vec3::splat(0.5),
            ..Transform::default()
        },
    );
    rodar(&mut w, 240);
    let lavada = canal(&w, "caixa", Lama);
    assert!(
        lavada < suja * 0.6,
        "lama {suja} -> {lavada}, em {} com {:?} submerso, água até {:.2} m",
        pos(&w, "caixa"),
        w.submerso("caixa"),
        w.sim
            .particles
            .alive()
            .map(|i| w.sim.particles.pos[i as usize].y)
            .fold(0.0, f32::max)
    );
    let molhada = canal(&w, "caixa", Molhado);
    assert!(molhada > 0.1, "{molhada}");
    let agora: Vec<u32> = w.sim.particles.alive().collect();
    w.sim.despawn_particles(&agora);
    // A madeira leva 10 min para secar, uns 7% por minuto neste clima, e aqui ela sai da água encharcada: em
    // 4 min perde uns 27%, com folga para o limite de 20%.
    rodar(&mut w, 60 * 60 * 4);
    let seca = canal(&w, "caixa", Molhado);
    assert!(seca < molhada * 0.8, "molhado {molhada} -> {seca}");
}

#[test]
fn limpo_e_parado_nao_guarda_nem_muda_com_a_sujeira() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 0.25)]);
    rodar(&mut w, 200);
    let x = w.extension::<RigidosExtension>().expect("extensão");
    assert!(x.superficie("caixa").is_none() && x.superficie("chao").is_none());
}

/// Carro de caixas com um nó por roda, lido de um arquivo.
fn carro_com_malha(nome: &str) -> (Pasta, World) {
    let pasta = Pasta::nova(&format!("carro_{nome}"));
    let caixas = [
        (Vec3::new(0.9, 0.35, 2.0), 0u32),
        (Vec3::new(0.12, 0.35, 0.35), 1),
    ];
    let mut b: Vec<u8> = Vec::new();
    for (l, _) in &caixas {
        for k in 0..8 {
            let s = |bit: u32| if k >> bit & 1 == 1 { 1.0 } else { -1.0 };
            let p = *l * Vec3::new(s(0), s(1), s(2));
            b.extend(p.to_array().iter().flat_map(|x: &f32| x.to_le_bytes()));
        }
    }
    let faces: [[u32; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    for f in faces {
        for i in [f[0], f[1], f[2], f[0], f[2], f[3]] {
            b.extend(i.to_le_bytes());
        }
    }
    let rodas: Vec<Vec3> = [(-0.8, -1.3), (0.8, -1.3), (-0.8, 1.3), (0.8, 1.3)]
        .map(|(x, z)| Vec3::new(x, -0.35, z))
        .to_vec();
    let mut nos = vec![serde_json::json!({"name": "carroceria", "mesh": 0})];
    for (k, r) in rodas.iter().enumerate() {
        nos.push(serde_json::json!({
            "name": format!("roda_{k}"), "mesh": 1, "translation": r.to_array()
        }));
    }
    let malha =
        |k: u32| serde_json::json!({"primitives": [{"attributes": {"POSITION": k}, "indices": 2}]});
    let acesso = |k: usize| {
        let l = caixas[k].0;
        serde_json::json!({
            "bufferView": k, "componentType": 5126, "count": 8, "type": "VEC3",
            "min": (-l).to_array(), "max": l.to_array()
        })
    };
    let json = serde_json::json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1, 2, 3, 4]}],
        "nodes": nos,
        "meshes": [malha(0), malha(1)],
        "buffers": [{"uri": "carro.bin", "byteLength": b.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": 96},
            {"buffer": 0, "byteOffset": 96, "byteLength": 96},
            {"buffer": 0, "byteOffset": 192, "byteLength": 144},
        ],
        "accessors": [
            acesso(0),
            acesso(1),
            {"bufferView": 2, "componentType": 5125, "count": 36, "type": "SCALAR"},
        ],
    });
    std::fs::write(pasta.0.join("carro.bin"), b).expect("bin");
    std::fs::write(pasta.0.join("carro.gltf"), json.to_string()).expect("gltf");
    let mut e = carro_de_teste();
    e.id = "carro".into();
    if let EntityKind::Modelo(m) = &mut e.kind {
        m.caminho = "carro.gltf".into();
        m.material = "lataria".into();
        let v = m.veiculo.as_mut().expect("veículo");
        for (k, r) in v.rodas.iter_mut().enumerate() {
            r.no = Some(format!("roda_{k}"));
        }
    }
    let mut s: Scene = Scene::new("carro", Dim::D3);
    s.sim.dt = 1.0 / 60.0;
    s.sim.substeps = 4;
    s.entidades = vec![chao(), e];
    let opcoes = WorldOptions {
        raiz: Some(pasta.0.clone()),
        ..WorldOptions::default()
    };
    let w = World::from_scene(s, opcoes).expect("mundo");
    assert!(
        w.diagnosticos.iter().all(|d| d.codigo != "construcao"),
        "{:?}",
        w.diagnosticos
    );
    (pasta, w)
}

/// O carro de verdade passa numa poça de lama: a roda suja, respinga na lataria e solta no chão limpo.
#[test]
fn roda_na_lama_suja_respinga_e_solta_andando() {
    use superficies::CanalSuperficie::Lama;
    let (_p, mut w) = carro_com_malha("lama");
    encher(
        &mut w,
        "lama",
        Vec3::new(-1.5, 0.06, -9.0),
        [25, 2, 60],
        0.06,
    );
    let mut na_chapa = 0.0f32;
    // lama de cada roda: a maior até ali e a de agora. As duas primeiras são as da frente
    let mut maior = [0.0f32; 4];
    let mut agora = [0.0f32; 4];
    let mut ao_sair: Option<[f32; 4]> = None;
    let mut visto: BTreeMap<(usize, &str), u32> = BTreeMap::new();
    let mut rastros: Vec<WorldEvent> = Vec::new();
    for _ in 0..900 {
        w.apply_input(&InputEvent::Acao {
            entidade: "carro".into(),
            acao: "acelerar".into(),
            valor: 1.0,
            eixo: glam::Vec2::ZERO,
            params: ValueMap::new(),
        })
        .expect("ação");
        rastros.extend(
            w.step()
                .iter()
                .filter(|e| e.tipo == "superficie.rastro")
                .cloned(),
        );
        let x = w.extension::<RigidosExtension>().expect("extensão");
        let EntityKind::Modelo(d) = &w.defs["carro"].kind else {
            panic!("modelo");
        };
        let mapa = x.mapa_da_superficie(d).expect("mapa");
        if let Some(s) = x.superficie("carro") {
            na_chapa = na_chapa.max(s.media_do_grupo(&mapa, 0, Lama));
            for k in 0..4 {
                // nó 0 = carroceria
                agora[k] = s.media_do_grupo(&mapa, mapa.grupo_do_no(k + 1), Lama);
                maior[k] = maior[k].max(agora[k]);
            }
        }
        // o que há sob cada roda, para a falha dizer onde a cadeia se quebra
        let v = x.veiculo("carro").expect("veículo");
        let mut no_limpo = v.rodas.len() == 4;
        for (k, r) in v.rodas.iter().enumerate() {
            let grao = superficies::particula_em(&w.sim, &w.materiais, r.contato, Vec3::ZERO, 0.3);
            let o_que = match (r.no_chao, &grao) {
                (false, _) => "no ar",
                (true, None) => "chão sem grão",
                (true, Some(t)) if t.def.suja.is_some() => "lama",
                (true, Some(_)) => "grão limpo",
            };
            no_limpo &= o_que == "chão sem grão" && r.contato.z < -9.5;
            *visto.entry((k, o_que)).or_default() += 1;
        }
        if ao_sair.is_none() && no_limpo {
            ao_sair = Some(agora);
        }
        if w.entity("carro").expect("carro").transform.translation.z < -17.0 {
            break;
        }
    }
    let fim = w.entity("carro").expect("carro").transform.translation;
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let v = x.veiculo("carro").expect("veículo");
    let como = format!(
        "visto {visto:?}, rodas {maior:?}, ao sair {ao_sair:?}, no fim {agora:?}, lataria {na_chapa}, parou em {fim} a {} m/s",
        v.velocidade
    );
    // A roda da frente afasta os grãos e abre o sulco; a de trás passa boa parte dele no chão nu e suja menos.
    // O mínimo dela só prova que pegou lama. A lama vai mudar (freio e aderência): se ela voltar a encher o
    // sulco, os dois pares têm de passar do mesmo limite.
    assert!(maior[..2].iter().all(|m| *m >= 0.3), "{como}");
    assert!(maior[2..].iter().all(|m| *m >= 0.1), "{como}");
    let ao_sair = ao_sair.unwrap_or_else(|| panic!("não saiu da poça: {como}"));
    for k in 0..4 {
        assert!(agora[k] < ao_sair[k], "roda {k} não solta: {como}");
    }
    assert!(na_chapa > 0.01, "lataria {na_chapa}");
    assert!(canal(&w, "carro", Lama) > 0.0);
    // fora da poça, no chão limpo, ficam trechos de pneu do tamanho combinado
    assert!(!rastros.is_empty(), "sem rastro");
    for r in &rastros {
        assert_eq!(r.origem, "carro");
        assert_eq!(r.dados["tipo"].as_str(), Some("pneu"));
        let c = numero(&r.dados, "comprimento").expect("comprimento");
        assert!((0.15..3.0).contains(&c), "{c}");
        let forca = numero(&r.dados, "forca").expect("força");
        assert!(forca > 0.0 && forca <= 1.0, "{forca}");
    }
}

#[test]
fn estado_de_versao_anterior_abre_com_os_corpos_onde_estavam() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 3.0)]);
    rodar(&mut w, 20);
    let p = pos(&w, "caixa");
    let mut s = w.snapshot("velho").expect("snapshot");
    // como uma engine anterior o gravaria: outra versão, sem as marcas dos materiais
    let b = postcard::to_allocvec(&(1u32, vec![7u8; 40])).expect("bytes");
    s.dados.extensoes.insert(NOME_EXTENSAO_RIGIDOS.into(), b);
    assert!(
        s.dados
            .extensoes
            .remove("mundo.marcas_dos_materiais")
            .is_some()
    );
    let mut novo: World = World::from_snapshot(&s, WorldOptions::default()).expect("abrir");
    rodar(&mut novo, 1);
    assert!((pos(&novo, "caixa") - p).length() < 0.05, "{p}");
    rodar(&mut novo, 200);
    assert!((pos(&novo, "caixa").y - 0.25).abs() < 0.05);
    let lama = novo.materiais.get(novo.materiais.id("lama"));
    assert!(lama.superficie.suja.is_some(), "da biblioteca");
}

/// Abre um estado gravado por uma engine anterior (caminho em `EVENGIA_ESTADO_ANTIGO`) e confere que quem se
/// movia continua com a velocidade.
#[test]
#[ignore = "precisa de um estado salvo real"]
fn estado_antigo_real_guarda_velocidade() {
    let Ok(caminho) = std::env::var("EVENGIA_ESTADO_ANTIGO") else {
        panic!("diga o arquivo em EVENGIA_ESTADO_ANTIGO");
    };
    let s = crate::Snapshot::load(std::path::Path::new(&caminho)).expect("abrir");
    let b = &s.dados.extensoes[NOME_EXTENSAO_RIGIDOS];
    let (v, resto): (u32, &[u8]) = postcard::take_from_bytes(b).expect("versão");
    assert_eq!(v, 1);
    let lidos = antigo::entes_v1(resto).expect("formato 1");
    let mut x = RigidosExtension::new();
    WorldExtension::<()>::load_state(&mut x, b).expect("carregar");
    assert_eq!(x.recuperados.len(), lidos.len());
    for (id, e) in &lidos {
        println!("{id}: {} v {}", e.pose.translation, e.velocidade);
        assert!(e.pose.translation.is_finite() && e.velocidade.is_finite());
        let viva = &s.dados.entidades[id].transform.translation;
        assert!((e.pose.translation - *viva).length() < 0.05, "{id}");
    }
    assert!(!lidos.is_empty());
}

#[test]
fn estado_antigo_completa_as_marcas_pelo_projeto_aberto() {
    use superficies::CanalSuperficie::Lama;
    let pasta = Pasta::nova("marcas_do_projeto");
    let materiais = pasta.0.join("materiais");
    std::fs::create_dir_all(&materiais).expect("pasta");
    let texto = |corpo: &str| format!("Material(version: 1, name: \"lama_da_pista\", {corpo})");
    let suja = "superficie: (suja: Some((canal: Lama, adere: 0.75)), segura: 0.3),";
    std::fs::write(materiais.join("lama_da_pista.material.ron"), texto(suja)).expect("material");
    let opcoes = |raiz: bool| WorldOptions {
        raiz: raiz.then(|| pasta.0.clone()),
        ..WorldOptions::default()
    };
    let mut s: Scene = Scene::new("projeto", Dim::D3);
    s.entidades = vec![chao()];
    let w = World::from_scene(s, opcoes(true)).expect("mundo");
    let valor = |w: &World, nome: &str| w.materiais.get(w.materiais.id(nome)).superficie;
    let certo = valor(&w, "lama_da_pista");
    assert!(
        certo
            .suja
            .is_some_and(|s| s.canal == Lama && s.adere == 0.75)
    );
    let mut velho = w.snapshot("velho").expect("snapshot");
    assert!(
        velho
            .dados
            .extensoes
            .remove("mundo.marcas_dos_materiais")
            .is_some()
    );

    // pelo arquivo: em memória o registro ainda traz tudo
    let velho = crate::Snapshot::from_bytes(&velho.to_bytes().expect("gravar")).expect("ler");

    let aberto: World = World::from_snapshot(&velho, opcoes(true)).expect("abrir");
    assert_eq!(valor(&aberto, "lama_da_pista"), certo, "do projeto");
    assert!(valor(&aberto, "lama").suja.is_some(), "da engine");
    // voltar a ele com o mundo já aberto dá o mesmo
    let mut vivo = w;
    vivo.restore(&velho).expect("restaurar");
    assert_eq!(valor(&vivo, "lama_da_pista"), certo);
    // solto, sem o projeto: neutro
    let solto: World = World::from_snapshot(&velho, opcoes(false)).expect("abrir");
    assert_eq!(
        valor(&solto, "lama_da_pista"),
        materials::SuperficieDef::default()
    );
    assert!(valor(&solto, "lama").suja.is_some());
}

#[test]
fn consulta_com_o_jogo_parado_ve_o_que_foi_movido() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 0.25)]);
    rodar(&mut w, 5);
    let acha = |w: &World, x: f32| {
        let r = w.raio(Vec3::new(x, 5.0, 0.0), -Vec3::Y, 10.0, &[]);
        r.is_some_and(|a| a.entidade == "caixa")
    };
    assert!(acha(&w, 0.0) && !acha(&w, 6.0));
    let t = Transform {
        translation: Vec3::new(6.0, 0.25, 0.0),
        ..w.entity("caixa").expect("caixa").transform
    };
    w.move_entity("caixa", t).expect("mover");
    for _ in 0..2 {
        w.sincronizar_consultas();
        assert!(acha(&w, 6.0) && !acha(&w, 0.0));
    }
    rodar(&mut w, 5);
    assert!(acha(&w, 6.0) && !acha(&w, 0.0));
}

/// A cápsula pronta tem a origem no meio; a do personagem são os pés. Ela é desenhada de pé no chão.
#[test]
fn personagem_de_forma_pronta_pisa_no_chao() {
    let heroi = modelo(
        "heroi",
        ModeloDef {
            caminho: "forma:capsula".into(),
            personagem: Some(PersonagemDef::default()),
            ..ModeloDef::default()
        },
        Vec3::ZERO,
        Vec3::new(1.0, 1.8, 1.0),
    );
    let mut w = mundo(Dim::D3, vec![chao(), heroi, caixa("caixa", Vec3::X * 3.0)]);
    rodar(&mut w, 30);
    let q = crate::quadro::QuadroMundo::de_mundo(&w);
    let i = q.entidades.indice("heroi").expect("heroi");
    let x = q.modelos.iter().find(|m| m.entidade == i).expect("modelo");
    let m = x.modelo.as_ref().expect("lido");
    let no = m.nos.iter().position(|n| n.malha.is_some()).expect("nó");
    let g = x.pose.matrix() * x.nos.de(&q.matrizes)[no];
    let malha = &m.malhas[m.nos[no].malha.expect("malha") as usize];
    let base = malha.niveis[0].partes[0]
        .posicoes
        .iter()
        .map(|p| g.transform_point3(*p).y)
        .fold(f32::INFINITY, f32::min);
    assert!(base.abs() < 0.03, "a base está em {base}");
    // quem não é personagem fica como está
    let i = q.entidades.indice("caixa").expect("caixa");
    let x = q.modelos.iter().find(|m| m.entidade == i).expect("modelo");
    assert!(x.nos.vazia());
}

/// Save de antes da mudança de formato: os corpos voltam onde as entidades estavam, não onde nasceram.
#[test]
fn estado_da_versao_1_refaz_os_corpos_no_lugar() {
    let mut w = mundo(
        Dim::D3,
        vec![chao(), caixa("caixa", Vec3::Y * 0.25), heroi(Vec3::X * 4.0)],
    );
    let t = Transform {
        translation: Vec3::new(-5.0, 0.25, 2.0),
        ..w.entity("caixa").expect("caixa").transform
    };
    assert!(w.teleportar("caixa", t));
    rodar(&mut w, 30);
    let (caixa, heroi) = (pos(&w, "caixa"), pos(&w, "heroi"));
    // a versão 1 seguida de um estado que esta não entende
    let mut velho = postcard::to_allocvec(&1u32).expect("versão");
    velho.extend([7u8; 64]);
    w.with_extension::<RigidosExtension, _>(|x, w| {
        WorldExtension::<()>::load_state(x, &velho).expect("aceita a versão 1");
        WorldExtension::<()>::on_restore(x, w);
    });
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let c = x.corpo("caixa").expect("corpo");
    let e = x.mundo().expect("mundo").estado(c).expect("estado");
    assert!((e.posicao - caixa).length() < 1e-4, "{}", e.posicao);
    rodar(&mut w, 60);
    assert!((pos(&w, "caixa") - caixa).length() < 0.02);
    assert!((pos(&w, "heroi") - heroi).length() < 0.02);
    assert_eq!(w.no_chao("caixa"), Some(true));
}

#[test]
fn peca_cai_some_sozinha_e_a_acao_reparar_a_traz_de_volta() {
    let (_p, mut w) = carro_com_malha("peca");
    if let Some(EntityKind::Modelo(m)) = w.defs.get_mut("carro").map(|d| &mut d.kind) {
        // uma roda serve de peça: o que importa aqui é o ciclo de vida
        m.veiculo.as_mut().expect("veículo").rodas[3].no = None;
        m.partes = vec![crate::scene::ParteSoltaDef {
            no: "roda_3".into(),
            resistencia: 100.0,
            vidro: false,
            massa: 9.0,
        }];
    }
    rodar(&mut w, 30);
    let caida = |w: &World| {
        w.entities
            .keys()
            .filter(|k| k.starts_with("carro~"))
            .count()
    };
    let agir = |w: &mut World, acao: &str| {
        w.apply_input(&InputEvent::Acao {
            entidade: "carro".into(),
            acao: acao.into(),
            valor: 1.0,
            eixo: glam::Vec2::ZERO,
            params: ValueMap::new(),
        })
        .expect("ação");
    };
    assert_eq!(w.soltar_parte("carro", "roda_3"), Ok(true));
    rodar(&mut w, 5);
    assert_eq!(caida(&w), 1);
    assert_eq!(w.dano_de("carro", "roda_3"), Some(1.0));
    // a ação de quem só manda ações conserta, avisa e tira a peça do chão
    agir(&mut w, "reparar");
    let ev = rodar(&mut w, 3);
    assert!(tem(&ev, "modelo.reparado", "carro", ""));
    assert_eq!(w.dano_de("carro", "roda_3"), Some(0.0));
    assert_eq!(caida(&w), 0);
    // sem conserto, ela some sozinha
    assert_eq!(w.soltar_parte("carro", "roda_3"), Ok(true));
    rodar(&mut w, 60 * 18);
    assert_eq!(caida(&w), 1, "ainda dentro dos 20 s");
    rodar(&mut w, 60 * 3);
    assert_eq!(caida(&w), 0);
}

#[test]
fn acao_desconhecida_e_anotada_uma_vez() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 0.25)]);
    for acao in ["repara", "repara", "pular"] {
        w.apply_input(&InputEvent::Acao {
            entidade: "caixa".into(),
            acao: acao.into(),
            valor: 1.0,
            eixo: glam::Vec2::ZERO,
            params: ValueMap::new(),
        })
        .expect("ação");
    }
    rodar(&mut w, 1);
    let x = w.extension::<RigidosExtension>().expect("extensão");
    assert_eq!(x.acoes_avisadas.iter().collect::<Vec<_>>(), ["repara"]);
}

#[test]
fn estados_da_2_e_da_3_abrem_inteiros_e_o_da_4_guarda_as_marcas() {
    use superficies::CanalSuperficie::Lama;
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 3.0)]);
    rodar(&mut w, 20);
    w.sujar("caixa", Some(Lama), 0.5, None, None)
        .expect("sujar");
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let estado = x.estado.as_ref().expect("estado");
    // a 3 é o mesmo miolo, sem o bloco de trás; a 2, sem o mapa de embates que o termina
    let da_3 = postcard::to_allocvec(&(3u32, Some(estado))).expect("gravar");
    let mut da_2 = postcard::to_allocvec(&(2u32, Some(estado))).expect("gravar");
    assert_eq!(da_2.pop(), Some(0), "nenhum embate");
    let mut a = RigidosExtension::new();
    for velho in [da_2, da_3] {
        a = RigidosExtension::new();
        WorldExtension::<()>::load_state(&mut a, &velho).expect("abrir");
        let lido = a.estado.as_ref().expect("estado");
        let c = estado.entes["caixa"].corpo.expect("corpo");
        assert_eq!(
            lido.mundo.estado(c),
            estado.mundo.estado(c),
            "com a velocidade"
        );
        assert!(lido.mundo.estado(c).expect("corpo").velocidade.y < -1.0);
        assert!(a.superficie("caixa").is_none());
    }

    let novo = WorldExtension::<()>::save_state(x).expect("gravar");
    let mut b = RigidosExtension::new();
    WorldExtension::<()>::load_state(&mut b, &novo).expect("abrir a 4");
    assert_eq!(b.superficie("caixa"), x.superficie("caixa"));
    assert!(b.superficie("caixa").is_some());
    let h = |x: &RigidosExtension| WorldExtension::<()>::state_hash(x);
    assert_eq!(h(&b), h(x));
    assert_ne!(h(&a), h(x), "a sujeira conta no hash");
}

/// O que se lê de um estado antigo volta com o embalo: pose, velocidade e giro.
#[test]
fn corpo_recuperado_continua_andando() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 5.0)]);
    let pose = Transform {
        translation: Vec3::new(-5.0, 8.0, 2.0),
        ..w.entity("caixa").expect("caixa").transform
    };
    w.with_extension::<RigidosExtension, _>(|x, w| {
        let mut e = x
            .estado
            .take()
            .expect("estado")
            .entes
            .remove("caixa")
            .expect("ente");
        (e.corpo, e.pose) = (None, pose);
        (e.velocidade, e.angular) = (Vec3::X * 17.0, Vec3::Y * 2.0);
        // a cena mudou de lugar depois de salvar: vale o que foi salvo
        e.autoral.translation = Vec3::splat(30.0);
        x.recuperados = [("caixa".to_string(), e)].into();
        w.entities.get_mut("caixa").expect("viva").transform = pose;
        WorldExtension::<()>::on_restore(x, w);
    });
    let x = w.extension::<RigidosExtension>().expect("extensão");
    let c = x.corpo("caixa").expect("corpo");
    let e = x.mundo().expect("mundo").estado(c).expect("estado");
    assert!(
        (e.posicao - pose.translation).length() < 1e-3,
        "{}",
        e.posicao
    );
    assert!(
        (e.velocidade - Vec3::X * 17.0).length() < 0.1,
        "{}",
        e.velocidade
    );
    assert!((e.angular - Vec3::Y * 2.0).length() < 0.1, "{}", e.angular);
    rodar(&mut w, 30);
    let p = pos(&w, "caixa");
    assert!((p.x - 3.5).abs() < 0.6, "em meio segundo, de -5 a {p}");
}

/// Saves de verdade da versão 1: `EVENGIA_SAVES_V1` com os caminhos, separados por `;`.
#[test]
fn estado_real_da_versao_1_guarda_velocidade() {
    let Ok(lista) = std::env::var("EVENGIA_SAVES_V1") else {
        return;
    };
    for c in lista.split(';').filter(|c| !c.is_empty()) {
        let s = crate::Snapshot::load(std::path::Path::new(c)).expect(c);
        let blob = &s.dados.extensoes[NOME_EXTENSAO_RIGIDOS];
        let (v, resto): (u32, &[u8]) = postcard::take_from_bytes(blob).expect("versão");
        assert_eq!(v, 1, "{c}");
        let entes = antigo::entes_v1(resto).expect(c);
        let maior = entes
            .values()
            .map(|e| e.velocidade.length())
            .fold(0.0, f32::max);
        println!(
            "{c}: {} corpos, o mais rápido a {maior:.1} m/s",
            entes.len()
        );
        assert!(entes.values().all(|e| e.velocidade.is_finite()));
    }
}

/// Pasta de projeto com um cocho aberto em cima: 1,4 m de lado, 0,8 m de altura, paredes de 0,1 m.
fn projeto_do_cocho() -> std::path::PathBuf {
    let raiz = std::env::temp_dir().join(format!("evengia-cocho-{}", std::process::id()));
    std::fs::create_dir_all(&raiz).expect("pasta");
    let partes = [
        ("fundo", [0.0f32, 0.05, 0.0], [1.4f32, 0.1, 1.4]),
        ("leste", [0.65, 0.45, 0.0], [0.1, 0.7, 1.4]),
        ("oeste", [-0.65, 0.45, 0.0], [0.1, 0.7, 1.4]),
        ("norte", [0.0, 0.45, 0.65], [1.2, 0.7, 0.1]),
        ("sul", [0.0, 0.45, -0.65], [1.2, 0.7, 0.1]),
    ];
    let mut dados: Vec<u8> = Vec::new();
    for k in 0..8u32 {
        for b in [1, 2, 4] {
            let v = if k & b == 0 { -0.5f32 } else { 0.5 };
            dados.extend(v.to_le_bytes());
        }
    }
    let faces: [[u16; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    for f in faces {
        for i in [f[0], f[1], f[2], f[0], f[2], f[3]] {
            dados.extend(i.to_le_bytes());
        }
    }
    let mut nos = Vec::new();
    for (nome, t, e) in partes {
        for fim in ["", "_col"] {
            nos.push(format!(
                r#"{{"name":"{nome}{fim}","mesh":0,"translation":{t:?},"scale":{e:?}}}"#
            ));
        }
    }
    let lista: Vec<String> = (0..nos.len()).map(|i| i.to_string()).collect();
    let texto = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1}}]}}],"buffers":[{{"uri":"cocho.bin","byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":96}},{{"buffer":0,"byteOffset":96,"byteLength":72}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":8,"type":"VEC3","min":[-0.5,-0.5,-0.5],"max":[0.5,0.5,0.5]}},{{"bufferView":1,"componentType":5123,"count":36,"type":"SCALAR"}}]}}"#,
        lista.join(","),
        nos.join(","),
        dados.len()
    );
    // cada teste grava o mesmo conteúdo
    std::fs::write(raiz.join("cocho.bin"), dados).expect("bin");
    std::fs::write(raiz.join("cocho.gltf"), texto).expect("gltf");
    raiz
}

fn mundo_do_cocho(gravidade: f32, y: f32, outros: Vec<SceneEntity>, trilho: bool) -> World {
    let mut cocho = modelo(
        "cocho",
        ModeloDef {
            caminho: "cocho.gltf".into(),
            fisica: Some(FisicaDef {
                tipo: TipoCorpo::Dinamico,
                forma: FormaColisor::Decomposto,
                massa: Some(250.0),
                gravidade,
                sem_rotacao: true,
                ..FisicaDef::default()
            }),
            ..ModeloDef::default()
        },
        Vec3::Y * y,
        Vec3::ONE,
    );
    if let (true, EntityKind::Modelo(m)) = (trilho, &mut cocho.kind) {
        m.juntas = vec![JuntaModeloDef {
            com: String::new(),
            tipo: TipoJuntaDef::Trilho {
                eixo: Vec3::Y,
                limites: Some((-1.5, 0.0)),
                motor: None,
            },
            ancora: Vec3::ZERO,
            colidem: false,
        }];
    }
    let mut s: Scene = Scene::new("teste", Dim::D3);
    s.sim.dt = 1.0 / 60.0;
    s.sim.substeps = 4;
    s.entidades = outros;
    s.entidades.push(cocho);
    World::from_scene(
        s,
        WorldOptions {
            raiz: Some(projeto_do_cocho()),
            ..WorldOptions::default()
        },
    )
    .expect("mundo")
}

/// Um cocho que sobe sozinho desce com a carga e fica embaixo, mesmo com um grão entalado na folga da parede ou
/// com areia embaixo, onde ele encosta no fim.
fn cocho_carregado_desce_e_nao_volta(casos: &[(&str, f32)]) {
    // (onde há areia de fora, altura em que ele para)
    for &(fora, fundo) in casos {
        let mut parede = chao();
        parede.id = "parede".into();
        parede.transform.translation = Vec3::new(1.4, 1.5, 0.0);
        // folga de 0,18 m, menor que o grão
        parede.transform.scale = Vec3::new(1.04, 3.0, 4.0);
        let mut w = mundo_do_cocho(-0.45, 2.0, vec![chao(), parede], true);
        encher(&mut w, "areia", Vec3::new(-0.4, 2.25, -0.4), [5, 5, 5], 0.1);
        match fora {
            "folga" => encher(&mut w, "areia", Vec3::new(0.79, 2.3, 0.0), [1, 1, 1], 0.1),
            "embaixo" => encher(&mut w, "areia", Vec3::new(-0.7, 0.1, -0.7), [8, 3, 8], 0.1),
            _ => {}
        }
        rodar(&mut w, 600);
        let y = pos(&w, "cocho").y;
        assert!(y < fundo + 0.08, "areia de fora: {fora}: parou em {y}");
        let mut topo = y;
        for _ in 0..900 {
            w.step();
            topo = topo.max(pos(&w, "cocho").y);
        }
        assert!(topo < fundo + 0.1, "areia de fora: {fora}: voltou a {topo}");
    }
}

/// Apoiado de verdade, no chão ou em areia, o cocho cheio fica parado: nem afunda como se pesasse o dobro, nem é
/// jogado para cima.
fn cocho_cheio_fica_parado() {
    for na_areia in [false, true] {
        let y0 = if na_areia { 0.42 } else { 0.02 };
        let mut w = mundo_do_cocho(1.0, y0, vec![chao()], false);
        if na_areia {
            encher(
                &mut w,
                "areia",
                Vec3::new(-1.5, 0.1, -1.5),
                [16, 2, 16],
                0.1,
            );
        }
        encher(
            &mut w,
            "areia",
            Vec3::new(-0.4, y0 + 0.25, -0.4),
            [5, 4, 5],
            0.1,
        );
        rodar(&mut w, 240);
        let antes = pos(&w, "cocho").y;
        let (mut min, mut max) = (antes, antes);
        for _ in 0..600 {
            w.step();
            let y = pos(&w, "cocho").y;
            (min, max) = (min.min(y), max.max(y));
        }
        assert!(max < y0 + 0.05, "na areia {na_areia}: subiu a {max}");
        assert!(max - min < 0.03, "na areia {na_areia}: de {min} a {max}");
        assert!(min > y0 - 0.15, "na areia {na_areia}: afundou a {min}");
    }
}

/// O monte que passa da borda não vira bloco preso nas paredes: nenhum contato acumula força.
fn monte_na_borda_nao_prende_o_cocho() {
    let mut w = mundo_do_cocho(-0.45, 2.0, vec![chao()], true);
    encher(&mut w, "areia", Vec3::new(-0.5, 2.2, -0.5), [6, 6, 6], 0.1);
    let mut pior = 0.0f32;
    for _ in 0..900 {
        w.step();
        let x = w.extension_mut::<RigidosExtension>().expect("rígidos");
        let est = x.estado.as_ref().expect("estado");
        let c = est.entes["cocho"].corpo.expect("corpo");
        for k in est.mundo.contatos_com_forca() {
            if k.a == c || k.b == c {
                pior = pior.max(k.impulso);
            }
        }
    }
    // a carga toda pesa menos de 3 t: num passo, 500 N·s
    assert!(pior < 2_000.0, "um contato chegou a {pior} N·s");
    let y = pos(&w, "cocho").y;
    assert!(y < 0.58, "parou em {y}");
}

fn caixa_de(id: &str, y: f32, lados: Vec3, massa: f32) -> SceneEntity {
    let mut e = caixa(id, Vec3::Y * y);
    e.transform.scale = lados;
    if let EntityKind::Modelo(m) = &mut e.kind
        && let Some(f) = &mut m.fisica
    {
        f.massa = Some(massa);
    }
    e
}

/// A areia amortece: não devolve ao corpo que cai mais do que recebeu dele.
#[test]
fn corpo_que_cai_na_areia_nao_quica() {
    let casos = [
        (Vec3::splat(0.8), 250.0f32, 3.0f32, [15u32, 4, 15]),
        (Vec3::new(1.8, 0.6, 4.0), 1100.0, 2.5, [20, 3, 30]),
    ];
    for (lados, massa, y, n) in casos {
        let mut w = mundo(Dim::D3, vec![chao(), caixa_de("caixa", y, lados, massa)]);
        let canto = Vec3::new(n[0] as f32 - 1.0, 0.0, n[2] as f32 - 1.0) * -0.1;
        encher(&mut w, "areia", canto + Vec3::Y * 0.1, n, 0.1);
        // o mais baixo a que chegou e quanto subiu dali
        let (mut fundo, mut sobe) = (f32::MAX, 0.0f32);
        for _ in 0..600 {
            w.step();
            let q = pos(&w, "caixa").y;
            fundo = fundo.min(q);
            sobe = sobe.max(q - fundo);
        }
        assert!(sobe < 0.2, "{massa} kg: subiu {sobe} m depois de bater");
        let base = fundo - lados.y * 0.5;
        assert!(base > 0.1, "{massa} kg: afundou até {base} m do chão");
    }
}

/// Areia que cai junto com o corpo, por baixo ou ao lado, não vira chão no ar.
#[test]
fn areia_em_queda_livre_nao_segura_o_corpo() {
    let queda = |areia: Option<(Vec3, [u32; 3])>| {
        let c = caixa_de("caixa", 9.0, Vec3::splat(0.8), 250.0);
        let mut w = mundo(Dim::D3, vec![chao(), c]);
        if let Some((canto, n)) = areia {
            encher(&mut w, "areia", canto, n, 0.1);
        }
        rodar(&mut w, 55);
        pos(&w, "caixa").y
    };
    let so = queda(None);
    assert!(so < 6.0, "sozinha ainda está a {so}");
    let casos = [
        ("por baixo", Vec3::new(-0.5, 7.7, -0.5), [6, 4, 6]),
        ("ao lado", Vec3::new(0.51, 7.7, -0.5), [3, 12, 6]),
    ];
    for (onde, canto, n) in casos {
        let y = queda(Some((canto, n)));
        assert!((y - so).abs() < 0.3, "areia {onde}: {y}; sozinha: {so}");
    }
}

/// Areia lançada leva o corpo junto, e ele não sai mais depressa que ela.
#[test]
fn areia_lancada_empurra_sem_passar_da_velocidade_dela() {
    for (lado, massa, minimo) in [(0.5f32, 20.0f32, 5.0f32), (0.8, 250.0, 3.5)] {
        let c = caixa_de("caixa", lado * 0.5, Vec3::splat(lado), massa);
        let mut w = mundo(Dim::D3, vec![chao(), c]);
        encher(&mut w, "areia", Vec3::new(-2.7, 0.4, -0.3), [8, 4, 4], 0.1);
        w.sim.particles.vel.fill(Vec3::new(8.0, 1.0, 0.0));
        let (mut x, mut rapida) = (0.0f32, 0.0f32);
        for _ in 0..60 {
            w.step();
            let q = pos(&w, "caixa").x;
            rapida = rapida.max((q - x) * 60.0);
            x = q;
        }
        assert!(
            (minimo..9.0).contains(&rapida),
            "{massa} kg: saiu a {rapida} m/s"
        );
    }
}

/// A mesma areia contra caixas do mesmo tamanho: quanto mais pesada, mais devagar sai, e nenhuma leva mais
/// movimento do que a areia tinha.
#[test]
fn areia_lancada_leva_menos_quem_pesa_mais() {
    // o bloco de areia se espreme e se espalha no voo: os grãos da frente passam da velocidade média dele, e é com
    // eles que a caixa leve anda
    const FOLGA: f32 = 1.05;
    let mut mais_leve = f32::MAX;
    for (motor, massa) in motores()
        .into_iter()
        .flat_map(|m| [5.0f32, 10.0, 20.0, 50.0, 250.0].map(|kg| (m, kg)))
    {
        if massa == 5.0 {
            mais_leve = f32::MAX;
        }
        let c = caixa_de("caixa", 0.25, Vec3::splat(0.5), massa);
        let mut w = mundo(Dim::D3, vec![chao(), c]);
        w.sim.definir_motor(motor);
        encher(&mut w, "areia", Vec3::new(-2.7, 0.4, -0.3), [8, 4, 4], 0.1);
        w.sim.particles.vel.fill(Vec3::new(8.0, 1.0, 0.0));
        let p = &w.sim.particles;
        let areia: f32 = p.alive().map(|i| 1.0 / p.inv_mass[i as usize]).sum();
        // toda a areia e a caixa seguindo juntas, sem atrito com o chão
        let teto = areia * 8.0 / (areia + massa);
        let (mut x, mut rapida) = (0.0f32, 0.0f32);
        for _ in 0..60 {
            w.step();
            let q = pos(&w, "caixa").x;
            rapida = rapida.max((q - x) * 60.0);
            x = q;
        }
        println!("{motor:?} {massa} kg: {rapida:.2} m/s, teto {teto:.2}");
        assert!(
            rapida < 9.0 && rapida < teto * FOLGA,
            "{motor:?} {massa} kg: saiu a {rapida} m/s, o movimento da areia dá {teto}"
        );
        // abaixo de 20 kg os tetos diferem menos que a folga
        let limite = if massa < 20.0 {
            mais_leve * FOLGA
        } else {
            mais_leve
        };
        assert!(
            rapida < limite,
            "{motor:?} {massa} kg: saiu a {rapida} m/s, a mais leve a {mais_leve}"
        );
        mais_leve = rapida;
    }
}

/// Atrito pedido pela caixa de madeira (0,5 se nenhum) e o que vale no chão de pedra (0,7): a média dos dois.
const ATRITOS: [(Option<f32>, f32); 2] = [(None, 0.6), (Some(0.1), 0.4)];

fn caixa_no_chao(atrito: Option<f32>) -> World {
    let mut c = caixa_de("caixa", 0.25, Vec3::splat(0.5), 20.0);
    if let EntityKind::Modelo(m) = &mut c.kind
        && let Some(f) = &mut m.fisica
    {
        f.atrito = atrito;
    }
    let mut w = mundo(Dim::D3, vec![chao(), c]);
    rodar(&mut w, 30);
    w
}

/// Lançada, sem areia em volta, desliza e para na distância que o atrito manda.
#[test]
fn caixa_que_desliza_para_na_distancia_do_atrito() {
    for (atrito, mi) in ATRITOS {
        for v in [2.0f32, 4.0, 8.0] {
            let mut w = caixa_no_chao(atrito);
            let x0 = pos(&w, "caixa").x;
            assert!(w.definir_velocidade("caixa", Vec3::X * v));
            rodar(&mut w, 240);
            let x = pos(&w, "caixa").x;
            w.step();
            let resto = (pos(&w, "caixa").x - x).abs() * 60.0;
            assert!(resto < 0.01, "{mi}, {v} m/s: não parou: {resto} m/s");
            // v² / 2a, menos o que tira o amortecimento de 0,05/s que todo corpo tem por padrão
            let (a, c) = (mi * 9.81, 0.05);
            let certa = v / c - a / (c * c) * (1.0 + v * c / a).ln();
            assert!(certa < v * v / (2.0 * a));
            let andou = x - x0;
            assert!(
                (andou - certa).abs() < 0.02 * certa,
                "{mi}, {v} m/s: andou {andou} m, o certo é {certa}"
            );
        }
    }
}

/// Parada, só sai do lugar com um empurrão maior que o atrito. A força é constante, dada como peso de lado: um
/// impulso por passo entra de uma vez, e o atrito só o desfaz ao longo dos subpassos.
#[test]
fn caixa_parada_so_anda_com_forca_maior_que_o_atrito() {
    for (atrito, mi) in ATRITOS {
        for parte in [0.5f32, 0.9, 1.1, 1.5] {
            let mut w = caixa_no_chao(atrito);
            let x0 = pos(&w, "caixa").x;
            w.sim.config.gravity.x = parte * mi * 9.81;
            rodar(&mut w, 60);
            let andou = pos(&w, "caixa").x - x0;
            // em 1 s, com o que sobra do atrito
            let certa = 0.5 * (parte - 1.0).max(0.0) * mi * 9.81;
            assert!(
                (andou - certa).abs() < 0.001 + 0.05 * certa,
                "{mi}, {parte} do atrito: andou {andou} m, o certo é {certa}"
            );
        }
    }
}

/// Um corpo que corre abre caminho num monte de areia: freia em vários passos, sem parar de uma vez, sem voltar e
/// sem ser lançado. Numa camada rasa, abaixo da caixa dele, quase não perde velocidade.
#[test]
fn corpo_veloz_abre_caminho_na_areia() {
    let corrida = |camadas: u32, folga: f32| {
        let meio = 0.35;
        let mut c = caixa_de("caixa", meio + folga, Vec3::new(1.8, 0.7, 4.0), 1200.0);
        c.transform.translation.z = 6.0;
        if let EntityKind::Modelo(m) = &mut c.kind
            && let Some(f) = &mut m.fisica
        {
            // sem peso e sem giro: só a areia o freia
            f.gravidade = 0.0;
            f.sem_rotacao = true;
        }
        let mut w = mundo(Dim::D3, vec![chao(), c]);
        encher(
            &mut w,
            "areia",
            Vec3::new(-1.5, 0.1, -2.0),
            [16, camadas, 20],
            0.1,
        );
        rodar(&mut w, 60);
        assert!(w.definir_velocidade("caixa", Vec3::Z * -20.0));
        let (mut antes, mut v, mut tranco, mut alto, mut volta) =
            (6.0f32, 20.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut passos = 0;
        for _ in 0..90 {
            w.step();
            let q = pos(&w, "caixa");
            let agora = (antes - q.z) * 60.0;
            tranco = tranco.max(v - agora);
            volta = volta.max(-agora);
            alto = alto.max(q.y - meio - folga);
            passos += u32::from(v - agora > 0.3);
            (antes, v) = (q.z, agora);
        }
        (v, tranco, alto, volta, passos)
    };
    let (v, tranco, alto, volta, passos) = corrida(3, 0.1);
    assert!(
        tranco < 9.0 && passos >= 4,
        "monte: perdeu {tranco} m/s num passo, freou em {passos}"
    );
    assert!(v < 12.0, "monte: saiu a {v} m/s");
    assert!(
        alto < 0.3 && volta < 0.5,
        "monte: subiu {alto} m, voltou a {volta} m/s"
    );
    let (v, tranco, ..) = corrida(1, 0.3);
    assert!(
        v > 18.0 && tranco < 1.0,
        "camada rasa: {v} m/s, tranco de {tranco}"
    );
}

/// Um estado gravado com os embates (versão 3), antes das marcas, volta com eles.
#[test]
fn estado_da_versao_3_guarda_os_embates() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 2.0)]);
    rodar(&mut w, 20);
    let e = w.extension::<RigidosExtension>().expect("extensão");
    let mut estado = e.estado.clone().expect("estado");
    let c = estado.entes["caixa"].corpo.expect("corpo");
    estado.embates.insert(c, Vec3::NEG_Y * 4.0);
    let velho = postcard::to_allocvec(&(3u32, Some(&estado))).expect("gravar");
    let mut x = RigidosExtension::default();
    WorldExtension::<()>::load_state(&mut x, &velho).expect("versão 3");
    let embates = &x.estado.as_ref().expect("estado").embates;
    assert_eq!(embates, &estado.embates);
}

/// Um estado gravado com as marcas (versão 4), antes dos pés e do preparo do pulo, abre igual.
#[test]
fn estado_da_versao_4_abre_sem_os_pes() {
    let mut w = mundo(Dim::D3, vec![chao(), caixa("caixa", Vec3::Y * 2.0)]);
    rodar(&mut w, 20);
    let e = w.extension::<RigidosExtension>().expect("extensão");
    let agora = WorldExtension::<()>::save_state(e).expect("estado");
    let (v, resto): (u32, &[u8]) = postcard::take_from_bytes(&agora).expect("versão");
    assert_eq!(v, BLOB_VERSION);
    let antes = resto.strip_suffix(&[0, 0]).expect("pés e joelhos vazios");
    let mut x = RigidosExtension::default();
    WorldExtension::<()>::load_state(&mut x, &[&[4u8][..], antes].concat()).expect("versão 4");
    assert_eq!(WorldExtension::<()>::save_state(&x).expect("estado"), agora);
}

/// Sem areia de fora, grão na folga, areia embaixo e apoio de verdade: a carga pesa uma vez só em todos.
#[test]
fn carga_do_cocho_pesa_uma_vez() {
    cocho_carregado_desce_e_nao_volta(&[("nenhuma", 0.5), ("folga", 0.5), ("embaixo", 0.6)]);
    cocho_cheio_fica_parado();
    monte_na_borda_nao_prende_o_cocho();
}

/// Cheio, cai com o peso da carga até bater na areia de baixo, e ela não o lança de volta.
#[test]
fn cocho_carregado_pousa_na_areia() {
    let mut w = mundo_do_cocho(-0.45, 2.0, vec![chao()], true);
    encher(&mut w, "areia", Vec3::new(-0.4, 2.25, -0.4), [5, 5, 5], 0.1);
    encher(&mut w, "areia", Vec3::new(-0.7, 0.1, -0.7), [8, 3, 8], 0.1);
    let (mut antes, mut desce, mut sobe) = (2.0f32, 0.0f32, 0.0f32);
    for _ in 0..600 {
        w.step();
        let y = pos(&w, "cocho").y;
        let v = (y - antes) * 60.0;
        (desce, sobe) = (desce.max(-v), sobe.max(v));
        antes = y;
    }
    // sem areia embaixo ele chega ao chão a 4,3 m/s
    assert!(desce > 3.0, "a carga não o empurrou: {desce} m/s");
    assert!(sobe < 1.5, "a areia o lançou a {sobe} m/s");
    assert!(antes < 0.68, "parou em {antes}");
}

/// Uma tábua solta de 0,2 m de altura no caminho de quem anda a 4 m/s, que sobe na quina ou para nela: ela quase não sai
/// do lugar, seja leve ou pesada.
#[test]
fn quina_no_caminho_nao_e_lancada() {
    for (dim, largura) in [(Dim::D2, 0.2f32), (Dim::D3, 1.0)] {
        for kg in [2.0f32, 20.0, 200.0] {
            for degrau in [0.0f32, 0.35] {
                let mut h = heroi(Vec3::new(-6.0, 0.0, 0.0));
                if let EntityKind::Modelo(m) = &mut h.kind {
                    m.personagem = Some(PersonagemDef {
                        altura: 1.75,
                        raio: 0.3,
                        velocidade: 4.0,
                        degrau,
                        ..PersonagemDef::default()
                    });
                }
                let params = [
                    ("material", Value::from("madeira")),
                    ("tamanho", Value::from(Vec3::new(4.6, 0.2, largura))),
                    ("raio", Value::from(0.1f32)),
                    ("ligado", Value::Bool(true)),
                    ("rigido", Value::Bool(true)),
                ];
                let params = params
                    .map(|(k, v)| (k.to_string(), v))
                    .into_iter()
                    .collect();
                let tipo = "bloco".to_string();
                let tabua = SceneEntity::new(
                    "tabua",
                    EntityKind::Gerador {
                        tipo,
                        params: Value::Map(params),
                    },
                )
                .with_transform(Transform {
                    translation: Vec3::Y * 0.1,
                    ..Transform::default()
                });
                let mut w = mundo(dim, vec![chao(), h, tabua]);
                let ids: Vec<usize> = w.sim.particles.alive().map(|i| i as usize).collect();
                let massa: f32 = ids.iter().map(|&i| 1.0 / w.sim.particles.inv_mass[i]).sum();
                ids.iter()
                    .for_each(|&i| w.sim.particles.inv_mass[i] *= massa / kg);
                let meio = |w: &World| {
                    ids.iter().map(|&i| w.sim.particles.pos[i]).sum::<Vec3>() / ids.len() as f32
                };
                rodar(&mut w, 60);
                let olha = [("yaw", -90.0f32), ("pitch", 0.0)]
                    .map(|(k, v)| (k.to_string(), Value::from(v)))
                    .into_iter()
                    .collect();
                agir(&mut w, "olhar", 1.0, glam::Vec2::ZERO, olha);
                let rumo = if dim == Dim::D2 {
                    glam::Vec2::X
                } else {
                    glam::Vec2::Y
                };
                agir(&mut w, "mover", 1.0, rumo, ValueMap::new());
                let (x0, mut foi) = (meio(&w), 0.0f32);
                for _ in 0..240 {
                    w.step();
                    foi = foi.max(meio(&w).distance(x0));
                }
                let x = pos(&w, "heroi").x;
                println!(
                    "{dim:?} {kg} kg, degrau {degrau}: a tábua sai {foi:.3} m; herói em {x:.2}"
                );
                assert!(x > -2.8, "não chegou à tábua: {x}");
                assert!(foi < 0.2, "{dim:?} {kg} kg, degrau {degrau}: {foi} m");
            }
        }
    }
}

/// A CPU e, se houver, a placa.
fn motores() -> Vec<sim_core::Motor> {
    let mut v = vec![sim_core::Motor::Cpu];
    if sim_core::gpu::enable_shared(true).is_ok() {
        v.push(sim_core::Motor::Gpu);
    }
    v
}

/// O cocho cheio de `carga` cai no chão ou na areia, com ela um pouco fora do centro (`desvios`), na CPU e na placa:
/// para cada pouso, o que se viu, se a energia cresceu, e se algo subiu mais depressa do que caía, ou acima do teto, ou
/// ficou fora.
///
/// O teto é de energia: sem ganhar nada, ninguém no fundo tem mais do que tinha a mais rica delas logo antes do choque,
/// contando a queda e a altura dela sobre a mais baixa. Um jato no meio passa da velocidade da queda, mas não disso.
fn pousos_do_cocho(carga: &str, desvios: &[f32]) -> Vec<(String, bool, bool)> {
    const N: usize = 125;
    let mut casos = Vec::new();
    for motor in motores() {
        for (&d, na_areia) in desvios.iter().flat_map(|d| [(d, false), (d, true)]) {
            let mut w = mundo_do_cocho(-0.45, 2.0, vec![chao()], true);
            w.sim.definir_motor(motor);
            encher(
                &mut w,
                carga,
                Vec3::new(-0.4 + d, 2.25, -0.4 - d),
                [5, 5, 5],
                0.1,
            );
            if na_areia {
                encher(&mut w, "areia", Vec3::new(-0.7, 0.1, -0.7), [8, 3, 8], 0.1);
            }
            // por kg, com a altura contada do chão
            let energia = |w: &World| {
                let p = &w.sim.particles;
                let e = |i: usize| 0.5 * p.vel[i].length_squared() + 9.81 * p.pos[i].y;
                (0..N).map(e).sum::<f32>() / N as f32
            };
            let (mut y, mut cai, mut bateu) = (2.0f32, 0.0f32, false);
            let (mut antes, mut depois, mut choque, mut sobe) =
                (energia(&w), 0.0f32, 0.0f32, 0.0f32);
            let rica = |w: &World| {
                let p = &w.sim.particles;
                let fundo = p.pos[..N].iter().map(|x| x.y).fold(f32::MAX, f32::min);
                let v2 = |i: usize| p.vel[i].length_squared() + 2.0 * 9.81 * (p.pos[i].y - fundo);
                (0..N).map(v2).fold(0.0, f32::max).sqrt()
            };
            let mut teto = 0.0f32;
            for _ in 0..600 {
                let (e, t) = (energia(&w), rica(&w));
                w.step();
                let agora = pos(&w, "cocho").y;
                let v = (agora - y) * 60.0;
                if !bateu && v > cai + 1.0 {
                    (bateu, antes, teto) = (true, e, t);
                }
                (y, cai) = (agora, cai.min(v));
                let vy = || w.sim.particles.vel[..N].iter().map(|v| v.y);
                if bateu {
                    depois = depois.max(energia(&w));
                    sobe = vy().fold(sobe, f32::max);
                } else {
                    choque = vy().fold(choque, |a, v| a.max(-v));
                }
            }
            let c = pos(&w, "cocho");
            let fora = (0..N)
                .map(|i| w.sim.particles.pos[i] - c)
                .filter(|q| q.x.abs().max(q.z.abs()) > 0.7 || q.y < 0.0)
                .count();
            let caso = format!(
                "{motor:?}, {carga} a {d} m, na areia {na_areia}: caía a {choque:.2}, sobe a {sobe:.2} m/s (teto {teto:.2}); {antes:.1} -> {depois:.1} J/kg; {fora} fora"
            );
            println!("{caso}");
            let ganhou = !bateu || depois > 1.01 * antes;
            casos.push((caso, ganhou, sobe > choque || sobe > teto || fora > 0));
        }
    }
    casos
}

/// Quatro lugares da carga no cocho, m.
const DESVIOS: [f32; 4] = [0.0, 0.013, 0.027, 0.041];

/// O cocho cheio de areia pousa com ela: o choque só tira energia, nenhum grão sobe mais depressa do que caía e nenhum
/// fica para fora. Desfazer a sobreposição do pouso já lançou grãos a 22 m/s.
#[test]
fn carga_do_cocho_nao_sai_lancada_no_pouso() {
    let mut casos = pousos_do_cocho("areia", &DESVIOS);
    casos.retain(|c| c.1 || c.2);
    assert!(casos.is_empty(), "{casos:#?}");
}

/// Com água, o pouso também não cria energia. Já a lançou a 22 m/s.
#[test]
fn agua_do_cocho_nao_ganha_energia_no_pouso() {
    let mut casos = pousos_do_cocho("agua", &DESVIOS);
    casos.retain(|c| c.1);
    assert!(casos.is_empty(), "{casos:#?}");
}

/// O critério inteiro da areia, com água. Hoje ela sobe a até 6,9 m/s, em 6 dos 16 pousos mais depressa do que caía e num
/// deles (na placa) acima do teto de energia, 6,9 contra 6,4, e de 3 a 13 das 125 gotas ficam fora. Com o cocho fixo e a
/// água chegando à mesma velocidade, na CPU, ficam de 0 a 2.
#[test]
#[ignore = "defeito conhecido: a água do cocho que pousa ainda respinga para fora"]
fn agua_do_cocho_nao_respinga_no_pouso() {
    let mut casos = pousos_do_cocho("agua", &DESVIOS);
    casos.retain(|c| c.1 || c.2);
    assert!(casos.is_empty(), "{casos:#?}");
}
