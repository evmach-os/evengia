//! `Physics` e `Animation` de `gameplay.proto` por gRPC, contra uma engine de verdade.

#[path = "../examples/comum/mod.rs"]
mod comum;

use api::proto::animation_client::AnimationClient;
use api::proto::physics_client::PhysicsClient;
use api::{
    EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig, proto,
};
use comum::ProjetoTemporario;
use tonic::Code;
use tonic::transport::Channel;

const CENA: &str = r#"(
    version: 1,
    nome: "hibrida",
    dim: D3,
    seed: 5,
    sim: (dt: 0.016666668, substeps: 4, gravity: (0.0, -9.81, 0.0)),
    entidades: [
        (id: "chao", transform: (translation: (0.0, -0.5, 0.0), scale: (40.0, 1.0, 40.0)),
         kind: Modelo((caminho: "forma:caixa", material: "pedra", fisica: Some((tipo: Estatico))))),
        (id: "caixa", tags: ["solta"], transform: (translation: (3.0, 0.5, 0.0)),
         kind: Modelo((caminho: "forma:caixa", fisica: Some((tipo: Dinamico, massa: Some(10.0)))))),
        (id: "heroi", tags: ["jogador"], kind: Sprite((
            imagem: "assets/heroi.png",
            animacoes: {"parado": (0, 2, 4.0), "atacar": (2, 4, 8.0)},
            personagem: Some(()),
        ))),
        (id: "marca", kind: Marcador(tipo: "ponto")),
        (id: "placa", transform: (translation: (-6.0, 2.0, 0.0), rotation: (0.2, 0.4, 0.1, 0.8888194)),
         kind: Modelo((caminho: "forma:caixa"))),
    ],
)
"#;

struct Sessao {
    _projeto: ProjetoTemporario,
    engine: EngineHandle,
    servidor: GrpcServer,
    rt: tokio::runtime::Runtime,
    canal: Channel,
}

impl Drop for Sessao {
    fn drop(&mut self) {
        self.servidor.stop();
    }
}

fn abrir(nome: &str) -> Sessao {
    let p = ProjetoTemporario::novo(nome).expect("projeto");
    std::fs::write(p.raiz().join("cenas/hibrida.scene.ron"), CENA).expect("cena");
    let mut c =
        EngineConfig::new(p.raiz(), EngineMode::Editor).with_scene("cenas/hibrida.scene.ron");
    c.scripts = ScriptHostMode::Off;
    c.recarga_a_quente = Some(false);
    let engine = EngineHandle::open(c).expect("engine");
    let servidor = GrpcServer::start(engine.clone(), ServerConfig::with_port(0)).expect("servidor");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio");
    let canal = rt
        .block_on(
            Channel::from_shared(servidor.uri())
                .expect("endereço")
                .connect(),
        )
        .expect("conexão");
    engine.with_mut(|e| e.step(20));
    Sessao {
        _projeto: p,
        engine,
        servidor,
        rt,
        canal,
    }
}

fn v(x: f32, y: f32, z: f32) -> Option<proto::Vec3> {
    Some(proto::Vec3 { x, y, z })
}

#[test]
fn raio_e_sobreposicao() {
    let s = abrir("fisica-consultas");
    let mut c = PhysicsClient::with_interceptor(s.canal.clone(), s.servidor.chave());
    let raio = |x: f32, ignore: &[&str], radius: f32| proto::RaycastRequest {
        origin: v(x, 5.0, 0.0),
        direction: v(0.0, -1.0, 0.0),
        distance: 20.0,
        ignore: ignore.iter().map(|s| s.to_string()).collect(),
        radius,
    };
    s.rt.block_on(async {
        let h = c.raycast(raio(3.0, &[], 0.0)).await.expect("raio");
        let h = h.into_inner();
        assert!(h.hit);
        assert_eq!(h.entity, "caixa");
        assert!((h.distance - 4.0).abs() < 0.02, "{}", h.distance);
        assert!(h.normal.expect("normal").y > 0.99);

        let h = c.raycast(raio(3.0, &["caixa"], 0.0)).await.expect("raio");
        let h = h.into_inner();
        assert_eq!((h.entity.as_str(), h.material.as_str()), ("chao", "pedra"));

        // ao lado da caixa: o raio fino passa, a esfera de 0,3 m não
        let h = c.raycast(raio(3.7, &[], 0.0)).await.expect("raio");
        assert_eq!(h.into_inner().entity, "chao");
        let h = c.raycast(raio(3.7, &[], 0.3)).await.expect("varredura");
        assert_eq!(h.into_inner().entity, "caixa");

        let h = c.raycast(raio(100.0, &[], 0.0)).await.expect("raio");
        assert!(!h.into_inner().hit);
        let e = c
            .raycast(proto::RaycastRequest {
                distance: 0.0,
                ..raio(0.0, &[], 0.0)
            })
            .await
            .expect_err("alcance zero");
        assert_eq!(e.code(), Code::InvalidArgument);

        let area = |radius: f32, half: Option<proto::Vec3>, tag: &str| proto::OverlapRequest {
            center: v(3.0, 0.5, 0.0),
            radius,
            half_extents: half,
            tag: tag.into(),
        };
        let ids = c.overlap(area(0.8, None, "")).await.expect("esfera");
        assert_eq!(ids.into_inner().ids, ["caixa", "chao"]);
        let ids = c.overlap(area(0.8, None, "solta")).await.expect("etiqueta");
        assert_eq!(ids.into_inner().ids, ["caixa"]);
        let ids = c
            .overlap(area(0.0, v(0.2, 0.2, 0.2), ""))
            .await
            .expect("caixa");
        assert_eq!(ids.into_inner().ids, ["caixa"]);
    });
}

#[test]
fn corpo_impulso_velocidade_e_teleporte() {
    let s = abrir("fisica-comandos");
    let mut c = PhysicsClient::with_interceptor(s.canal.clone(), s.servidor.chave());
    let corpo = |id: &str| proto::EntityRequest { id: id.into() };
    let vetor = |id: &str, x: f32, y: f32| proto::VectorRequest {
        entity: id.into(),
        vector: v(x, y, 0.0),
    };
    s.rt.block_on(async {
        let b = c
            .get_body(corpo("heroi"))
            .await
            .expect("corpo")
            .into_inner();
        assert!(b.grounded && !b.swimming, "{b:?}");

        c.apply_impulse(vetor("caixa", 0.0, 30.0))
            .await
            .expect("impulso");
        s.engine.with_mut(|e| e.step(2));
        let b = c
            .get_body(corpo("caixa"))
            .await
            .expect("corpo")
            .into_inner();
        let vy = b.velocity.expect("velocidade").y;
        // 30 N·s em 10 kg, menos dois passos de gravidade
        assert!((2.4..3.0).contains(&vy) && !b.grounded, "{vy}");

        c.set_velocity(vetor("caixa", 1.0, 0.0))
            .await
            .expect("velocidade");
        let b = c
            .get_body(corpo("caixa"))
            .await
            .expect("corpo")
            .into_inner();
        assert_eq!(b.velocity.expect("velocidade").x, 1.0);

        c.teleport(proto::MoveEntityRequest {
            id: "caixa".into(),
            transform: Some(proto::Transform {
                translation: v(-4.0, 2.0, 1.0),
                rotation: None,
                scale: v(1.0, 1.0, 1.0),
            }),
        })
        .await
        .expect("teleporte");
        let p = s
            .engine
            .with(|e| e.world().entity("caixa").expect("caixa").transform);
        assert_eq!(p.translation.to_array(), [-4.0, 2.0, 1.0]);

        for (id, codigo) in [
            ("nada", Code::NotFound),
            ("marca", Code::FailedPrecondition),
        ] {
            let e = c.get_body(corpo(id)).await.expect_err(id);
            assert_eq!(e.code(), codigo, "{id}: {e}");
            let e = c.apply_impulse(vetor(id, 1.0, 0.0)).await.expect_err(id);
            assert_eq!(e.code(), codigo, "{id}: {e}");
        }
        let e = c
            .set_velocity(vetor("chao", 1.0, 0.0))
            .await
            .expect_err("parado");
        assert_eq!(e.code(), Code::FailedPrecondition);
    });
}

/// O mouse sobre um carro manda `olhar` sem parâmetros, soltar uma tecla manda `andar` ou `mover` com valor
/// zero, e um clique manda `atacar`: nada disso pode mexer na rotação de um corpo dinâmico, nem na de um
/// modelo sem física.
#[test]
fn acao_solta_nao_zera_a_rotacao() {
    let s = abrir("rotacao");
    s.engine.with_mut(|e| {
        let t = sim_core::Transform {
            translation: glam::Vec3::new(3.0, 0.5, 0.0),
            rotation: glam::Quat::from_rotation_y(1.0),
            ..Default::default()
        };
        e.teleportar("caixa", t).expect("teleporte");
        e.step(5);
        let giro = |e: &api::Engine, id: &str| {
            let x = e.world().entity(id).expect("entidade");
            x.transform.rotation
        };
        let caixa = giro(e, "caixa");
        for (k, v) in [("yaw", 90.0), ("pitch", 10.0), ("delta_yaw", 40.0)] {
            // com pedido de verdade também: `olhar` num veículo é da câmera
            let mut params = world::ValueMap::new();
            params.insert(k.into(), world::Value::Float(v));
            params.insert("pitch".into(), world::Value::Float(5.0));
            params.insert(
                "destino".into(),
                world::Value::Vec3(glam::Vec3::new(9.0, 0.0, 4.0)),
            );
            for acao in ["olhar", "mover", "andar_ate", "pular"] {
                e.apply_input(world::InputEvent::Acao {
                    entidade: "caixa".into(),
                    acao: acao.into(),
                    valor: 1.0,
                    eixo: glam::Vec2::Y,
                    params: params.clone(),
                })
                .expect("ação");
                e.step(5);
                let graus = giro(e, "caixa").angle_between(caixa).to_degrees();
                assert!(graus < 0.5, "caixa: {acao} com {k} girou {graus} graus");
            }
        }
        for id in ["caixa", "placa"] {
            let antes = giro(e, id);
            for acao in [
                "olhar",
                "andar",
                "atacar",
                "selecionar_slot",
                "trocar_maos",
                "mover",
            ] {
                for valor in [1.0, 0.0].repeat(100) {
                    // `mover` de verdade anda para a frente; o que se testa aqui é o de soltar
                    let valor = if acao == "mover" { 0.0 } else { valor };
                    e.apply_input(world::InputEvent::action(id, acao, valor))
                        .expect("ação");
                    e.step(1);
                    let graus = giro(e, id).angle_between(antes).to_degrees();
                    assert!(graus < 0.5, "{id}: {acao} {valor} girou {graus} graus");
                }
            }
        }
    });
}

#[test]
fn animacao_toca_para_e_recusa_clipe_que_nao_existe() {
    let s = abrir("animacao");
    let mut c = AnimationClient::with_interceptor(s.canal.clone(), s.servidor.chave());
    let tocar = |clip: &str, r#loop: bool| proto::PlayAnimationRequest {
        entity: "heroi".into(),
        clip: clip.into(),
        weight: 1.0,
        speed: 0.0,
        r#loop,
    };
    let clipe = || {
        s.engine.with(|e| {
            let x = e
                .world()
                .extension::<world::ext::rigidos::RigidosExtension>()
                .expect("extensão");
            let a = x.animador("heroi").expect("animador");
            (a.atual.as_ref().map(|t| t.clipe.clone()), a.em_comando())
        })
    };
    s.rt.block_on(async {
        c.play(tocar("atacar", false)).await.expect("tocar");
        assert_eq!(clipe(), (Some("atacar".into()), true));
        // 4 quadros a 8 por segundo: meio segundo, e o papel automático volta
        s.engine.with_mut(|e| e.step(40));
        assert_eq!(clipe(), (Some("parado".into()), false));
        c.play(tocar("atacar", true)).await.expect("repetir");
        s.engine.with_mut(|e| e.step(60));
        assert_eq!(clipe(), (Some("atacar".into()), true));
        c.play(tocar("", false)).await.expect("parar");
        s.engine.with_mut(|e| e.step(1));
        assert_eq!(clipe(), (Some("parado".into()), false));
        let e = c.play(tocar("dancar", false)).await.expect_err("clipe");
        assert_eq!(e.code(), Code::FailedPrecondition);
    });
}
