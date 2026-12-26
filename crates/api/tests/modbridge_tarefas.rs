//! Primitivas, objetos, entrada virtual e captura contínua do adaptador do ModBridge, por um cliente
//! gRPC de verdade sobre uma cena pequena (chão, um bloco de pedra, uma bancada, um item no chão).

use api::modbridge::proto as mb;
use api::{
    AudioTap, CaptureRequest, EngineConfig, EngineHandle, EngineMode, FrameCapture,
    ModBridgeConfig, ModBridgeServer, Png, ScriptHostMode,
};
use game::GameRules;
use std::path::PathBuf;
use std::time::Duration;
use tonic::transport::Channel;
use world::World;

const CENA: &str = r#"(
    version: 1,
    nome: "Tarefas do ModBridge",
    dim: D3,
    seed: 9,
    sim: (
        dt: 0.016666668, substeps: 4, iterations: 1, gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0, thermal: false,
        bounds: Some((min: (-16.0, -2.0, -16.0), max: (16.0, 12.0, 16.0))),
        plane_z: 0.0, impact_threshold: 0.3,
    ),
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (id: "pedra", transform: (translation: (6.5, 0.5, 0.5)),
         kind: Gerador(tipo: "bloco", params: {"tamanho": (x: 1.0, y: 1.0, z: 1.0), "material": "pedra"})),
        (id: "bancada", transform: (translation: (-3.0, 0.0, 0.0)), kind: Marcador(tipo: "bancada")),
        (id: "maca", tags: ["item"], transform: (translation: (0.0, 0.0, -4.0)),
         kind: Marcador(tipo: "item", props: {"item": "maca", "quantidade": 2})),
        (id: "jogador", tags: ["jogador"], transform: (translation: (0.0, 0.0, 4.0)),
         kind: Marcador(tipo: "jogador")),
        (id: "robo", tags: ["companion"], transform: (translation: (1.0, 0.0, 0.0)),
         kind: Marcador(tipo: "companheiro", props: {"dono": "jogador"})),
        (id: "guarda", tags: ["npc"], transform: (translation: (-6.0, 0.0, 6.0)),
         kind: Marcador(tipo: "npc")),
    ],
    game: (
        jogador: Some("jogador"),
        inventarios: {"robo": [(item: "madeira", quantidade: 1)]},
        interacoes: [
            (id: "tabuas", entidade: Some("bancada"), alcance: 2.0,
             ator: (tags: ["jogador", "companion"]),
             efeitos: [TirarItem(item: "madeira"), DarItem(item: "tabua", quantidade: 4)]),
        ],
    ),
)"#;

/// Personagens rígidos num chão rígido, com receitas, usos e necessidades do jogo.
const CENA_HIBRIDA: &str = r#"(
    version: 1,
    nome: "Híbridos do ModBridge",
    dim: D3,
    seed: 9,
    sim: (
        dt: 0.016666668, substeps: 4, gravity: (0.0, -9.81, 0.0),
        bounds: Some((min: (-16.0, -2.0, -16.0), max: (16.0, 12.0, 16.0))),
    ),
    entidades: [
        (id: "chao", transform: (translation: (0.0, -0.5, 0.0), scale: (30.0, 1.0, 30.0)),
         kind: Modelo((caminho: "forma:caixa", material: "pedra", fisica: Some((tipo: Estatico))))),
        (id: "jogador", tags: ["jogador"], transform: (translation: (0.0, 0.05, 4.0)),
         kind: Modelo((caminho: "forma:capsula", personagem: Some(())))),
        (id: "robo", tags: ["companion"], transform: (translation: (3.0, 0.05, 4.0)),
         kind: Modelo((caminho: "forma:capsula", personagem: Some(())))),
        (id: "fogueira", tags: ["fogueira"], transform: (translation: (0.0, 0.0, -4.0)),
         kind: Marcador(tipo: "fogueira")),
    ],
    game: (
        jogador: Some("jogador"),
        inventarios: {
            "jogador": [(item: "fibra", quantidade: 4), (item: "fruta", quantidade: 1)],
            "robo": [(item: "fruta", quantidade: 2)],
        },
        receitas: [
            (id: "corda", gasta: [(item: "fibra", quantidade: 2)],
             produz: [(item: "corda", quantidade: 1)], tempo_s: 0.3),
            (id: "sopa", gasta: [(item: "fruta", quantidade: 2)],
             produz: [(item: "sopa", quantidade: 1)], estacao: Some("fogueira")),
        ],
        necessidades: [(id: "fome", por_minuto: 60.0)],
        usos: [(item: "fruta", efeitos: [Repor(necessidade: "fome", quantidade: 50.0)])],
    ),
)"#;

/// Capturador de mentira: um quadro BGRA fixo de 3x5.
struct CapturaFixa;

impl FrameCapture for CapturaFixa {
    fn capture(&self, _r: CaptureRequest, _w: &World<GameRules>) -> Result<Png, String> {
        Err("a captura contínua não deve compactar".into())
    }

    fn capture_bgra(
        &self,
        _r: CaptureRequest,
        _w: &World<GameRules>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        Ok((3, 5, vec![7; 3 * 5 * 4]))
    }
}

/// Som de mentira: 10 ms de estéreo a cada leitura.
struct Tom;

impl AudioTap for Tom {
    fn read(&mut self, out: &mut Vec<f32>) -> (u32, u16) {
        out.extend([0.25; 960]);
        (48_000, 2)
    }
}

struct Bancada {
    raiz: PathBuf,
    h: EngineHandle,
    servidor: ModBridgeServer,
    canal: Channel,
}

impl Bancada {
    async fn nova(nome: &str) -> Self {
        Self::com_cena(nome, CENA).await
    }

    async fn com_cena(nome: &str, cena: &str) -> Self {
        let raiz = std::env::temp_dir().join(format!("evengia-mb-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, nome).expect("projeto");
        std::fs::write(raiz.join("cenas/tarefas.scene.ron"), cena).expect("cena");
        let mut cfg = EngineConfig::new(&raiz, EngineMode::Runtime)
            .with_scene("cenas/tarefas.scene.ron")
            .with_capture(Box::new(CapturaFixa));
        cfg.scripts = ScriptHostMode::Off;
        let h = EngineHandle::open(cfg).expect("engine");
        let servidor =
            ModBridgeServer::start(h.clone(), ModBridgeConfig::with_port(0)).expect("adaptador");
        let canal = Channel::from_shared(servidor.http_uri())
            .expect("endereço")
            .connect()
            .await
            .expect("conexão");
        Self {
            raiz,
            h,
            servidor,
            canal,
        }
    }

    async fn eventos(&self, tipo: &str) -> tonic::Streaming<mb::Event> {
        mb::events_client::EventsClient::new(self.canal.clone())
            .subscribe(mb::SubscribeRequest {
                types: vec![tipo.into()],
                ..Default::default()
            })
            .await
            .expect("assinatura")
            .into_inner()
    }

    async fn companheiro(
        &self,
        acao: mb::control_companion_request::Action,
    ) -> Result<mb::CommandReply, tonic::Status> {
        mb::companion_client::CompanionClient::new(self.canal.clone())
            .control_companion(mb::ControlCompanionRequest {
                companion_id: "robo".into(),
                action: Some(acao),
                ..Default::default()
            })
            .await
            .map(|r| r.into_inner())
    }

    async fn tarefa(
        &self,
        acao: mb::player_task_request::Action,
    ) -> Result<mb::CommandReply, tonic::Status> {
        mb::player_client::PlayerClient::new(self.canal.clone())
            .task(mb::PlayerTaskRequest {
                action: Some(acao),
                ..Default::default()
            })
            .await
            .map(|r| r.into_inner())
    }

    fn tem(&self, id: &str, item: &str) -> u32 {
        self.h.with(|e| {
            e.inventory(id)
                .iter()
                .filter(|p| p.item == item)
                .map(|p| p.quantidade)
                .sum()
        })
    }

    fn fechar(mut self) {
        self.servidor.stop();
        self.h.shutdown();
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

fn texto(e: &mb::Event, k: &str) -> String {
    match e.data.get(k).and_then(|v| v.kind.clone()) {
        Some(mb::value::Kind::StringValue(s)) => s,
        _ => String::new(),
    }
}

fn certo(e: &mb::Event) -> bool {
    matches!(
        e.data.get("success").and_then(|v| v.kind.clone()),
        Some(mb::value::Kind::BoolValue(true))
    )
}

/// Espera o fim da ação.
async fn fim(fluxo: &mut tonic::Streaming<mb::Event>, acao: &str) -> mb::Event {
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let e = fluxo.message().await.expect("fluxo").expect("evento");
            if texto(&e, "action") == acao {
                return e;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("'{acao}' não terminou"))
}

fn v3(x: f64, y: f64, z: f64) -> mb::Vec3 {
    mb::Vec3 { x, y, z }
}

#[tokio::test(flavor = "multi_thread")]
async fn companheiro_quebra_pega_e_fabrica() {
    use mb::control_companion_request::Action;
    let b = Bancada::nova("companheiro").await;
    let mut ev = b.eventos("companion.action_finished").await;
    let quebra = |x: f64| {
        Action::BreakBlock(mb::CompanionBreakBlock {
            position: Some(v3(x, 0.0, 0.0)),
            collect: true,
            ..Default::default()
        })
    };

    // sem bloco: erro na resposta; longe demais: no fim, sem andar até lá
    let r = b.companheiro(quebra(3.0)).await.unwrap_err();
    assert_eq!(r.code(), tonic::Code::NotFound);
    b.companheiro(quebra(6.0)).await.expect("aceito");
    let e = fim(&mut ev, "break_block").await;
    assert_eq!(texto(&e, "reason"), "too_far");

    let anda = mb::CompanionWalk {
        points: vec![v3(2.5, 0.0, 0.5), v3(4.5, 0.0, 0.5)],
        ..Default::default()
    };
    b.companheiro(Action::Walk(anda)).await.expect("aceito");
    let e = fim(&mut ev, "walk").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));

    b.companheiro(quebra(6.0)).await.expect("aceito");
    let e = fim(&mut ev, "break_block").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(texto(&e, "drop"), "pedra x1");
    assert_eq!(b.tem("robo", "pedra"), 1);

    let pega = mb::CompanionPickUp {
        item: "maca".into(),
        radius_m: 16.0,
        ..Default::default()
    };
    b.companheiro(Action::PickUp(pega)).await.expect("aceito");
    let e = fim(&mut ev, "pick_up").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(b.tem("robo", "maca"), 2);
    assert!(b.h.with(|e| e.entity("maca").is_err()));

    let fabrica = |estacao: &str| {
        Action::Craft(mb::CompanionCraft {
            item: "tabua".into(),
            count: 4,
            station: estacao.into(),
        })
    };
    b.companheiro(fabrica("forge")).await.expect("aceito");
    let e = fim(&mut ev, "craft").await;
    assert_eq!(texto(&e, "reason"), "no_station");
    b.companheiro(fabrica("workbench")).await.expect("aceito");
    let e = fim(&mut ev, "craft").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(texto(&e, "crafted"), "tabua x4");
    assert_eq!(b.tem("robo", "madeira"), 0);
    // sem madeira, não fabrica de graça
    b.companheiro(fabrica("")).await.expect("aceito");
    let e = fim(&mut ev, "craft").await;
    assert_eq!(texto(&e, "reason"), "missing_materials");
    assert_eq!(b.tem("robo", "tabua"), 4);
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn acoes_aposentadas_sao_recusadas() {
    use mb::control_companion_request::Action;
    let b = Bancada::nova("aposentadas").await;
    for acao in [
        Action::Mine(Default::default()),
        Action::Explore(Default::default()),
        Action::Obtain(Default::default()),
        Action::Staircase(Default::default()),
    ] {
        let r = b.companheiro(acao).await.unwrap_err();
        assert_eq!(r.code(), tonic::Code::Unimplemented);
        assert!(r.message().starts_with("ação aposentada no protocolo 1.8"));
    }
    let r = b
        .tarefa(mb::player_task_request::Action::Scan(Default::default()))
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::Unimplemented);
    let s = mb::session_client::SessionClient::new(b.canal.clone())
        .list_sessions(mb::ListSessionsRequest {})
        .await
        .expect("sessões")
        .into_inner()
        .sessions
        .remove(0);
    assert_eq!(s.protocol_version.map(|v| (v.major, v.minor)), Some((1, 9)));
    let tem = |n: &str| s.capabilities.iter().any(|c| c.name == n);
    for n in ["companion.mine", "companion.explore", "world.blocks"] {
        assert!(!tem(n), "{n} não devia ser declarada");
    }
    for n in ["companion.dig", "world.objects", "player.autopilot"] {
        assert!(tem(n), "falta {n}");
    }
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn entrega_no_chao() {
    use mb::control_companion_request::Action;
    let b = Bancada::nova("entrega").await;
    let da = mb::CompanionGive {
        item: "madeira".into(),
        drop: true,
        ..Default::default()
    };
    b.companheiro(Action::Give(da)).await.expect("entregue");
    assert_eq!(b.tem("robo", "madeira") + b.tem("jogador", "madeira"), 0);
    let r = mb::world_client::WorldClient::new(b.canal.clone())
        .get_objects(mb::GetObjectsRequest {
            kinds: vec!["item".into()],
            radius_m: 2.0,
            ..Default::default()
        })
        .await
        .expect("objetos")
        .into_inner();
    assert_eq!(r.objects.len(), 1);
    assert_eq!(
        r.objects[0].extra["item"].kind,
        Some(mb::value::Kind::StringValue("madeira x1".into()))
    );
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn objetos_do_mais_perto_ao_mais_longe() {
    let b = Bancada::nova("objetos").await;
    let mut c = mb::world_client::WorldClient::new(b.canal.clone());
    let r = c
        .get_objects(mb::GetObjectsRequest::default())
        .await
        .expect("objetos")
        .into_inner();
    let v: Vec<(&str, &str)> = r
        .objects
        .iter()
        .map(|o| (o.id.as_str(), o.kind.as_str()))
        .collect();
    assert_eq!(v, [("bancada", "station"), ("maca", "item")]);
    assert!(!r.truncated);
    let um = c
        .get_objects(mb::GetObjectsRequest {
            limit: 1,
            ..Default::default()
        })
        .await
        .expect("objetos")
        .into_inner();
    assert!(um.truncated && um.objects.len() == 1);
    let longe = c
        .get_objects(mb::GetObjectsRequest {
            radius_m: 65.0,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(longe.code(), tonic::Code::InvalidArgument);
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn jogador_anda_ativa_e_para() {
    use mb::player_task_request::Action;
    let b = Bancada::nova("jogador").await;
    let mut ev = b.eventos("player.task_finished").await;
    let anda = |pontos: Vec<mb::Vec3>| {
        Action::Walk(mb::PlayerWalk {
            points: pontos,
            ..Default::default()
        })
    };
    b.tarefa(anda(vec![v3(2.0, 0.0, 5.0), v3(2.0, 0.0, 8.0)]))
        .await
        .expect("aceito");
    let e = fim(&mut ev, "walk").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    let z =
        b.h.with(|e| e.world().entity_position("jogador").unwrap().z);
    assert!((z - 8.0).abs() < 1.5, "parou em z = {z}");

    // ativar não anda até o objeto
    let ativa = |id: &str| {
        Action::Activate(mb::PlayerActivate {
            entity_id: id.into(),
            position: None,
        })
    };
    b.tarefa(ativa("maca")).await.expect("aceito");
    let e = fim(&mut ev, "activate").await;
    assert_eq!(texto(&e, "reason"), "too_far");
    b.tarefa(anda(vec![v3(0.0, 0.0, -3.5)]))
        .await
        .expect("aceito");
    let e = fim(&mut ev, "walk").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    b.tarefa(ativa("maca")).await.expect("aceito");
    let e = fim(&mut ev, "activate").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(b.tem("jogador", "maca"), 2);

    b.tarefa(anda(vec![v3(-10.0, 0.0, 10.0)]))
        .await
        .expect("aceito");
    let r = b
        .tarefa(Action::Stop(mb::PlayerStop {}))
        .await
        .expect("parado");
    assert_eq!(
        r.data["stopped"].kind,
        Some(mb::value::Kind::StringValue("walk".into()))
    );
    let e = fim(&mut ev, "walk").await;
    assert_eq!(texto(&e, "reason"), "stopped");

    // a cena não tem comida
    let r = b
        .tarefa(Action::Eat(mb::PlayerEat::default()))
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::NotFound);
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn personagem_rigido_anda_e_teletransporta() {
    use mb::player_task_request::Action;
    let b = Bancada::com_cena("hibridos", CENA_HIBRIDA).await;
    let mut ev = b.eventos("player.task_finished").await;
    let mut c = mb::player_client::PlayerClient::new(b.canal.clone());
    let onde = || {
        b.h.with(|e| e.world().entity_position("jogador"))
            .expect("jogador")
    };

    c.look(mb::LookRequest {
        target: Some(mb::look_request::Target::Rotation(mb::Rotation {
            yaw: 180.0,
            ..Default::default()
        })),
        ..Default::default()
    })
    .await
    .expect("olhar");
    c.set_movement(mb::SetMovementRequest {
        forward: 1.0,
        duration_ms: 1000,
        ..Default::default()
    })
    .await
    .expect("mover");
    // yaw 180 anda para -Z; a velocidade é a do corpo rígido. Com a máquina ocupada, o passo que a dá
    // pode demorar
    let inicio = std::time::Instant::now();
    let eu = loop {
        let eu = c
            .get_players(mb::GetPlayersRequest::default())
            .await
            .expect("jogadores")
            .into_inner()
            .players
            .remove(0);
        if eu.velocity.as_ref().expect("velocidade").z < -0.5 {
            break eu;
        }
        assert!(
            inicio.elapsed() < Duration::from_secs(20),
            "não andou: {:?}",
            eu.velocity
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!((eu.rotation.expect("rotação").yaw.abs() - 180.0).abs() < 1.0);

    c.teleport(mb::TeleportRequest {
        position: Some(v3(-5.0, 0.05, 5.0)),
        keep_rotation: true,
        ..Default::default()
    })
    .await
    .expect("teletransporte");
    let p = onde();
    assert!(p.x < -4.0 && p.z > 4.0, "{p}");

    let r = b
        .tarefa(Action::Path(mb::PlayerPath {
            target: Some(v3(-5.0, 0.0, -5.0)),
            ..Default::default()
        }))
        .await
        .expect("caminho");
    assert_eq!(
        r.data["reachable"].kind,
        Some(mb::value::Kind::BoolValue(true))
    );
    b.tarefa(Action::Walk(mb::PlayerWalk {
        points: vec![v3(-5.0, 0.0, 0.0), v3(-5.0, 0.0, -5.0)],
        ..Default::default()
    }))
    .await
    .expect("aceito");
    let e = fim(&mut ev, "walk").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    let p = onde();
    assert!((p.z + 5.0).abs() < 1.5 && p.y.abs() < 0.5, "{p}");
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn receitas_e_comida_do_jogo() {
    use mb::control_companion_request::Action as Dela;
    use mb::player_task_request::Action;
    let b = Bancada::com_cena("receitas", CENA_HIBRIDA).await;
    let craft = |item: &str, count| mb::CompanionCraft {
        item: item.into(),
        count,
        station: String::new(),
    };
    // duas rodadas com tempo: a resposta espera as duas
    let r = b
        .tarefa(Action::Craft(craft("corda", 2)))
        .await
        .expect("craft");
    assert_eq!(
        r.data["crafted"].kind,
        Some(mb::value::Kind::StringValue("corda x2".into()))
    );
    assert_eq!(
        (b.tem("jogador", "corda"), b.tem("jogador", "fibra")),
        (2, 0)
    );
    let r = b
        .tarefa(Action::Craft(craft("corda", 1)))
        .await
        .expect("craft");
    assert_eq!(
        r.data["reason"].kind,
        Some(mb::value::Kind::StringValue("missing_materials".into()))
    );

    let mut ev = b.eventos("player.task_finished").await;
    b.tarefa(Action::Eat(mb::PlayerEat::default()))
        .await
        .expect("aceito");
    let e = fim(&mut ev, "eat").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(texto(&e, "item"), "fruta x1");
    assert_eq!(b.tem("jogador", "fruta"), 0);

    // a companheira anda até a fogueira
    let mut ev = b.eventos("companion.action_finished").await;
    b.companheiro(Dela::Craft(craft("sopa", 1)))
        .await
        .expect("aceito");
    let e = fim(&mut ev, "craft").await;
    assert!(certo(&e), "{}", texto(&e, "reason"));
    assert_eq!(texto(&e, "crafted"), "sopa x1");
    assert_eq!(b.tem("robo", "sopa"), 1);
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn teclado_virtual_move_o_jogador() {
    let b = Bancada::nova("entrada").await;
    let mut c = mb::input_client::InputClient::new(b.canal.clone());
    let s = c
        .get_input_status(mb::GetInputStatusRequest {})
        .await
        .expect("status")
        .into_inner();
    assert!(s.keyboard && s.mouse && s.gamepad);
    let antes = b.h.with(|e| e.world().entity_position("jogador").unwrap());
    c.send_keys(mb::SendKeysRequest {
        actions: vec![mb::KeyAction {
            key: "W".into(),
            r#type: mb::KeyActionType::Tap as i32,
            hold_ms: 1000,
        }],
        ..Default::default()
    })
    .await
    .expect("teclas");
    let (depois, movendo) = b.h.with(|e| {
        (
            e.world().entity_position("jogador").unwrap(),
            e.locomotion("jogador").is_some_and(|a| a.mover.is_some()),
        )
    });
    assert!(depois.distance(antes) > 0.8, "andou só {}", depois - antes);
    assert!(!movendo, "a tecla ficou apertada");
    b.fechar();
}

#[tokio::test(flavor = "multi_thread")]
async fn metas_do_npc_so_quando_pedidas() {
    let b = Bancada::nova("metas").await;
    let mut c = mb::npc_client::NpcClient::new(b.canal.clone());
    c.follow(mb::FollowRequest {
        npc_id: "guarda".into(),
        target_id: "jogador".into(),
        ..Default::default()
    })
    .await
    .expect("seguir");
    for (pedir, espera) in [(false, 0), (true, 1)] {
        let l = c
            .list_npcs(mb::ListNpcsRequest {
                include_goals: pedir,
                ..Default::default()
            })
            .await
            .expect("npcs")
            .into_inner();
        let g = &l.npcs[0].goals;
        assert_eq!(g.len(), espera);
        assert!(g.iter().all(|x| x.name == "follow"));
    }
    b.fechar();
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn captura_continua_publica_quadros() {
    let b = Bancada::nova("captura").await;
    let mut c = mb::media_client::MediaClient::new(b.canal.clone());
    let sem = c
        .capture_frame(mb::CaptureFrameRequest { timeout_ms: 100 })
        .await
        .unwrap_err();
    assert_eq!(sem.code(), tonic::Code::FailedPrecondition);
    let s = c
        .start_screen_capture(mb::StartScreenCaptureRequest {
            max_width: 320,
            max_height: 180,
            on_demand: true,
            ..Default::default()
        })
        .await
        .expect("captura")
        .into_inner();
    assert!(s.screen_active);
    let q = c
        .capture_frame(mb::CaptureFrameRequest { timeout_ms: 5000 })
        .await
        .expect("quadro")
        .into_inner();
    assert_eq!((q.seq, q.width, q.height), (1, 3, 5));
    assert_eq!(s.frames_mapping, "Local\\ModBridge.Frames");
    let s = c
        .stop_screen_capture(mb::StopScreenCaptureRequest {})
        .await
        .expect("parar")
        .into_inner();
    assert!(!s.screen_active);
    b.fechar();
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn audio_so_com_quem_toque() {
    let b = Bancada::nova("audio").await;
    let mut c = mb::media_client::MediaClient::new(b.canal.clone());
    let mut s = mb::session_client::SessionClient::new(b.canal.clone());
    let mut declara = async || {
        s.get_capabilities(mb::GetCapabilitiesRequest::default())
            .await
            .expect("capacidades")
            .into_inner()
            .capabilities
            .iter()
            .any(|c| c.name == "media.audio")
    };
    assert!(!declara().await);
    let r = c
        .start_audio_capture(mb::StartAudioCaptureRequest::default())
        .await
        .unwrap_err();
    assert_eq!(r.code(), tonic::Code::Unavailable);

    b.h.definir_audio(Some(Box::new(Tom)));
    assert!(declara().await);
    let m = c
        .start_audio_capture(mb::StartAudioCaptureRequest::default())
        .await
        .expect("captura")
        .into_inner();
    assert!(m.audio_active);
    assert_eq!((m.sample_rate, m.channels), (48_000, 2));
    assert_eq!(m.audio_format, "f32le");
    assert_eq!(m.audio_mapping, "Local\\ModBridge.Audio");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let m = c
        .get_media_status(mb::GetMediaStatusRequest {})
        .await
        .expect("estado")
        .into_inner();
    assert!(m.audio_bytes_written > 0 && m.audio_bytes_written.is_multiple_of(8));
    let m = c
        .stop_audio_capture(mb::StopAudioCaptureRequest {})
        .await
        .expect("parar")
        .into_inner();
    assert!(!m.audio_active);
    b.fechar();
}

/// Usar olhando para um companheiro dá uma resposta só: a interação dele ou o `companion.interact`.
#[tokio::test(flavor = "multi_thread")]
async fn companheiro_com_interacao_propria_responde_uma_vez() {
    let cena = CENA
        .replace(
            "(id: \"robo\", tags: [\"companion\"], transform: (translation: (1.0, 0.0, 0.0))",
            "(id: \"robo\", tags: [\"companion\"], transform: (translation: (0.0, 0.0, 5.5))",
        )
        .replace(
            "        interacoes: [",
            "        interacoes: [
            (id: \"conversar\", entidade: Some(\"robo\"), alcance: 3.0, uma_vez: true,
             efeitos: [SomarVar(nome: \"conversas\", delta: 1.0)]),",
        );
    let b = Bancada::com_cena("companheiro-uso", &cena).await;
    let mut ev = b.eventos("companion.interact").await;
    let usar = || async {
        let r = mb::player_client::PlayerClient::new(b.canal.clone())
            .use_item(mb::UseItemRequest::default())
            .await
            .expect("uso");
        r.into_inner()
    };
    usar().await;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !b.h.with(|e| {
            e.vars()
                .get("conversas")
                .is_some_and(|v| v.as_f64() == Some(1.0))
        }) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a interação do companheiro não aconteceu");
    let mudo = tokio::time::timeout(Duration::from_secs(1), ev.message()).await;
    assert!(mudo.is_err(), "resposta em dobro: {mudo:?}");
    // a interação era de uma vez só: agora quem responde é o evento
    usar().await;
    let e = tokio::time::timeout(Duration::from_secs(30), ev.message())
        .await
        .expect("sem companion.interact")
        .expect("fluxo");
    assert!(e.is_some());
    b.fechar();
}
