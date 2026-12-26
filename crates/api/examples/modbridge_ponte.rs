//! Ponte ModBridge: sobe a engine (modo Runtime, tocando) numa cena de demonstração — chão, um
//! muro, uma pedra que cai, uma bica d'água, o jogador e dois NPCs —, a API gRPC da engine e o adaptador nativo do
//! ModBridge (Control API em `127.0.0.1:47910`). O host C# do ModBridge conecta com
//! `MODBRIDGE_CONTROL=tcp://127.0.0.1:47910` (ou `--control`) e roda os scripts e exemplos dele
//! sobre a engine.
//!
//! ```text
//! cargo run -p api --example modbridge_ponte -- [--segundos 120] [--porta 47910]
//!     [--autoteste]       # cliente Rust do Control API: sessão, jogador, NPC andando até um
//!                         # ponto contornando o muro, companheiro seguindo, percepção, eventos, fala
//! cargo run -p api --example modbridge_ponte -- --ping [tcp://127.0.0.1:47910] [--npcs S]
//!                         # só cliente: Session.ListSessions + Session.Ping num adaptador já no ar
//!                         # (o de `evengia-editor --modbridge`, `evengia-runtime --modbridge` ou
//!                         # `evengia servidor --modbridge`); com --npcs, lista os NPCs (corpos de
//!                         # IA incluídos), espera S segundos e mostra quanto cada um andou
//! ```
//!
//! Quando tudo está no ar, escreve a linha `EVENGIA_MODBRIDGE_PRONTO control=tcp://... api=tcp://...`
//! (o roteiro `crates/api/tools/modbridge_demo.ps1` espera por ela).

mod comum;

use api::modbridge::proto as mb;
use api::modbridge::{ModBridgeConfig, ModBridgeServer};
use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig};
use std::error::Error;
use std::io::Write;
use std::time::{Duration, Instant};
use tonic::transport::Channel;

type R<T> = Result<T, Box<dyn Error>>;

/// Cena de demonstração.
pub const CENA_DEMO: &str = r#"// Demonstração do adaptador do ModBridge: o jogador, dois NPCs, um muro e uma pedra que cai.
(
    version: 1,
    nome: "Pátio do ModBridge",
    dim: D3,
    seed: 5,
    sim: (
        dt: 0.016666668,
        substeps: 4,
        iterations: 1,
        gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0,
        thermal: false,
        bounds: Some((min: (-24.0, -2.0, -24.0), max: (24.0, 16.0, 24.0))),
        plane_z: 0.0,
        impact_threshold: 0.3,
    ),
    entidades: [
        (
            id: "chao",
            nome: "Chão",
            kind: Gerador(tipo: "plano", params: {"material": "terra"}),
        ),
        (
            id: "muro",
            nome: "Muro",
            transform: (translation: (4.0, 1.0, 0.0)),
            kind: Gerador(tipo: "caixa_estatica", params: {"meia": (x: 0.3, y: 1.0, z: 5.0), "material": "pedra"}),
        ),
        (
            id: "pedra",
            nome: "Pedra que cai",
            transform: (translation: (-2.0, 5.0, 4.0)),
            kind: Asset(caminho: "assets/pedra.asset.ron"),
        ),
        (
            id: "bica",
            nome: "Bica d'água (sons de respingo)",
            transform: (translation: (10.0, 2.5, 10.0)),
            kind: Fonte(Nascente(taxa: 0.3, material: "agua", velocidade: (0.0, 0.0, 0.0))),
        ),
        (
            id: "jogador",
            nome: "Protagonista",
            transform: (translation: (0.0, 0.0, 8.0)),
            tags: ["jogador"],
            kind: Marcador(tipo: "jogador"),
        ),
        (
            id: "guarda",
            nome: "Guarda",
            transform: (translation: (0.0, 0.0, 0.0)),
            tags: ["npc"],
            kind: Marcador(tipo: "npc", props: {"vida": 80.0}),
        ),
        (
            id: "aldeao",
            nome: "Aldeão",
            transform: (translation: (-6.0, 0.0, -3.0)),
            tags: ["npc"],
            kind: Marcador(tipo: "npc"),
        ),
        (
            id: "cam_principal",
            nome: "Principal",
            kind: Camera((id: "cam_principal", name: "Principal", mode: Free(position: (0.0, 8.0, 20.0), yaw: 0.0, pitch: -20.0), fov_deg: 60.0, near: 0.05, far: 500.0)),
        ),
    ],
    camera_ativa: Some("cam_principal"),
    variaveis: {"chaves": 0},
    game: (
        jogador: Some("jogador"),
        inventarios: {"jogador": [(item: "pao", quantidade: 3), (item: "tocha", quantidade: 1)]},
    ),
)
"#;

fn checa(cond: bool, msg: &str) -> R<()> {
    if cond {
        println!("  ok  {msg}");
        Ok(())
    } else {
        Err(format!("FALHOU: {msg}").into())
    }
}

fn v3(x: f64, y: f64, z: f64) -> mb::Vec3 {
    mb::Vec3 { x, y, z }
}

fn dist(a: &Option<mb::Vec3>, b: &mb::Vec3) -> f64 {
    let a = (*a).unwrap_or_default();
    ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// Cliente Rust do Control API: confere o adaptador sem o host C#.
async fn autoteste(endereco: String) -> R<()> {
    let canal = Channel::from_shared(endereco)?.connect().await?;
    let mut sessao = mb::session_client::SessionClient::new(canal.clone());
    let mut jogador = mb::player_client::PlayerClient::new(canal.clone());
    let mut npc = mb::npc_client::NpcClient::new(canal.clone());
    let mut comp = mb::companion_client::CompanionClient::new(canal.clone());
    let mut perc = mb::perception_client::PerceptionClient::new(canal.clone());
    let mut mundo = mb::world_client::WorldClient::new(canal.clone());
    let mut eventos = mb::events_client::EventsClient::new(canal.clone());

    println!("\n[autoteste] Session");
    let s = sessao
        .list_sessions(mb::ListSessionsRequest {})
        .await?
        .into_inner();
    let info = s.sessions.first().ok_or("sem sessão")?;
    println!(
        "  sessão {} ({} {}), protocolo {:?}, {} capacidades",
        info.id,
        info.game,
        info.game_version,
        info.protocol_version.map(|p| (p.major, p.minor)),
        info.capabilities.len()
    );
    checa(
        info.capabilities
            .iter()
            .any(|c| c.name == "sim.batch_agents"),
        "capacidades sim.* declaradas",
    )?;

    let mut fluxo = eventos
        .subscribe(mb::SubscribeRequest {
            session: String::new(),
            types: vec![
                "player.chat".into(),
                "companion.*".into(),
                "perception.*".into(),
                "sound.played".into(),
            ],
            entity_ids: vec![],
            include_entity_updates: false,
        })
        .await?
        .into_inner();
    let coletor = tokio::spawn(async move {
        let mut tipos = Vec::new();
        let fim = tokio::time::sleep(Duration::from_secs(25));
        tokio::pin!(fim);
        loop {
            tokio::select! {
                _ = &mut fim => break,
                m = fluxo.message() => match m {
                    Ok(Some(e)) => tipos.push(e.r#type),
                    _ => break,
                }
            }
        }
        tipos
    });

    println!("\n[autoteste] Player");
    let p0 = jogador
        .get_players(mb::GetPlayersRequest::default())
        .await?
        .into_inner();
    let eu = p0.players.first().ok_or("sem jogador")?.clone();
    checa(
        eu.tags.iter().any(|t| t == "local"),
        &format!("jogador local '{}'", eu.name),
    )?;
    jogador
        .look(mb::LookRequest {
            target: Some(mb::look_request::Target::Rotation(mb::Rotation {
                yaw: 180.0,
                pitch: 0.0,
                roll: 0.0,
            })),
            ..Default::default()
        })
        .await?;
    jogador
        .set_movement(mb::SetMovementRequest {
            forward: 1.0,
            duration_ms: 1000,
            ..Default::default()
        })
        .await?;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let p1 = jogador
        .get_players(mb::GetPlayersRequest::default())
        .await?
        .into_inner();
    let andou = p1.players[0].position.unwrap_or_default();
    let antes = eu.position.unwrap_or_default();
    checa(
        andou.z < antes.z - 0.8,
        &format!(
            "SetMovement para frente com yaw 180 (−Z): z {:.2} → {:.2}",
            antes.z, andou.z
        ),
    )?;
    jogador
        .chat(mb::ChatRequest {
            message: "Olá, mundo da Evengia!".into(),
            ..Default::default()
        })
        .await?;
    let inv = jogador
        .get_inventory(mb::GetInventoryRequest::default())
        .await?
        .into_inner();
    checa(
        inv.main_hand.as_ref().is_some_and(|i| i.id == "pao"),
        "inventário: pão na mão",
    )?;

    println!("\n[autoteste] Npc: andar até o outro lado do muro");
    let destino = v3(8.0, 0.0, 0.0);
    let r = npc
        .move_to(mb::MoveToRequest {
            npc_id: "guarda".into(),
            position: Some(destino),
            speed: 1.5,
            ..Default::default()
        })
        .await?
        .into_inner();
    println!("  caminho: {:?}", r.data.keys().collect::<Vec<_>>());
    let t0 = Instant::now();
    let mut chegou = false;
    let mut desviou = false;
    while t0.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let g = npc
            .get_npc(mb::GetNpcRequest {
                npc_id: "guarda".into(),
                ..Default::default()
            })
            .await?
            .into_inner();
        let p = g.position.unwrap_or_default();
        if p.x > 3.0 && p.x < 5.0 && p.z.abs() > 4.9 {
            desviou = true;
        }
        if dist(&g.position, &destino) < 1.0 {
            chegou = true;
            break;
        }
    }
    checa(
        chegou,
        &format!("guarda chegou em {:.1} s", t0.elapsed().as_secs_f64()),
    )?;
    checa(desviou, "contornou o muro (passou pela ponta, |z| > 5)")?;
    npc.say(mb::SayRequest {
        npc_id: "guarda".into(),
        text: "Cheguei!".into(),
        ..Default::default()
    })
    .await?;

    println!("\n[autoteste] Companion: chamar e seguir");
    let c = comp
        .spawn_companion(mb::SpawnCompanionRequest {
            name: "Robô".into(),
            ..Default::default()
        })
        .await?
        .into_inner();
    let cid = c.r#ref.as_ref().map(|r| r.id.clone()).unwrap_or_default();
    comp.control_companion(mb::ControlCompanionRequest {
        companion_id: cid.clone(),
        action: Some(mb::control_companion_request::Action::Follow(
            mb::CompanionFollow {
                min_distance_m: 1.5,
                max_distance_m: 3.0,
                ..Default::default()
            },
        )),
        ..Default::default()
    })
    .await?;
    jogador
        .teleport(mb::TeleportRequest {
            position: Some(v3(-8.0, 0.0, 10.0)),
            ..Default::default()
        })
        .await?;
    let t0 = Instant::now();
    let mut perto = false;
    while t0.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let l = comp
            .list_companions(mb::ListCompanionsRequest::default())
            .await?
            .into_inner();
        if let Some(x) = l
            .companions
            .iter()
            .find(|x| x.r#ref.as_ref().is_some_and(|r| r.id == cid))
            && dist(&x.position, &v3(-8.0, 0.0, 10.0)) < 3.5
        {
            perto = true;
            break;
        }
    }
    checa(
        perto,
        &format!(
            "companheiro alcançou o jogador em {:.1} s",
            t0.elapsed().as_secs_f64()
        ),
    )?;

    println!("\n[autoteste] Perception e World");
    jogador
        .look(mb::LookRequest {
            target: Some(mb::look_request::Target::EntityId(cid.clone())),
            ..Default::default()
        })
        .await?;
    let rel = perc
        .get_perception(mb::GetPerceptionRequest::default())
        .await?
        .into_inner();
    checa(
        rel.seen
            .iter()
            .any(|s| s.entity.as_ref().is_some_and(|r| r.id == cid)),
        &format!(
            "o jogador vê o companheiro ({} entidades vistas, {} sons)",
            rel.seen.len(),
            rel.heard.len()
        ),
    )?;
    let w = mundo
        .get_world(mb::GetWorldRequest::default())
        .await?
        .into_inner();
    println!(
        "  mundo '{}': {:.1} h, tempo '{}', save_id {}",
        w.world,
        w.time_of_day_ms as f64 / w.day_length_ms.max(1) as f64 * 24.0,
        w.weather,
        w.save_id
    );
    mundo
        .set_time(mb::SetTimeRequest {
            time_of_day_ms: w.day_length_ms / 2,
            ..Default::default()
        })
        .await?;
    let w2 = mundo
        .get_world(mb::GetWorldRequest::default())
        .await?
        .into_inner();
    let h2 = w2.time_of_day_ms as f64 / w2.day_length_ms.max(1) as f64 * 24.0;
    checa(
        (h2 - 12.0).abs() < 0.2,
        &format!("SetTime meio-dia: {h2:.2} h"),
    )?;
    let e = npc
        .attack_target(mb::AttackTargetRequest {
            npc_id: "nao_existe".into(),
            ..Default::default()
        })
        .await
        .err();
    checa(
        e.map(|s| s.code()) == Some(tonic::Code::NotFound),
        "NPC inexistente → NOT_FOUND",
    )?;
    let e = npc
        .list_npcs(mb::ListNpcsRequest {
            session: "outro-1".into(),
            ..Default::default()
        })
        .await
        .err();
    checa(
        e.map(|s| s.code()) == Some(tonic::Code::NotFound),
        "sessão inexistente → NOT_FOUND",
    )?;

    let tipos = coletor.await?;
    let tem = |t: &str| tipos.iter().any(|x| x == t);
    checa(
        tem("player.chat") && tem("perception.changed"),
        &format!(
            "eventos recebidos: chat {}, percepção {}, companheiro {}, sons {}",
            tipos.iter().filter(|t| *t == "player.chat").count(),
            tipos.iter().filter(|t| *t == "perception.changed").count(),
            tipos.iter().filter(|t| t.starts_with("companion.")).count(),
            tipos.iter().filter(|t| *t == "sound.played").count()
        ),
    )?;
    println!("\nautoteste: tudo certo");
    Ok(())
}

/// Só cliente: lista a sessão e mede o `Session.Ping` de um adaptador já no ar; com
/// `intervalo`, mostra quanto cada NPC andou nesse tempo.
async fn ping(endereco: String, intervalo: Option<f64>) -> R<()> {
    let canal = Channel::from_shared(endereco.clone())?.connect().await?;
    let npc = mb::npc_client::NpcClient::new(canal.clone());
    let mut sessao = mb::session_client::SessionClient::new(canal);
    let s = sessao
        .list_sessions(mb::ListSessionsRequest {})
        .await?
        .into_inner();
    let info = s.sessions.first().ok_or("o adaptador não tem sessão")?;
    println!(
        "{endereco}: sessão {} ({} {}), protocolo {:?}, {} capacidades",
        info.id,
        info.game,
        info.game_version,
        info.protocol_version.map(|p| (p.major, p.minor)),
        info.capabilities.len()
    );
    let mut amostras = Vec::new();
    for i in 0..20 {
        let t = Instant::now();
        let r = sessao
            .ping(mb::PingRequest {
                session: info.id.clone(),
                client_time_us: i,
                payload: b"evengia".to_vec(),
            })
            .await?
            .into_inner();
        amostras.push(t.elapsed().as_secs_f64() * 1e6);
        checa(
            r.session == info.id && r.client_time_us == i && r.payload == b"evengia",
            &format!("Session.Ping {i}: eco da sessão, do tempo e do payload"),
        )?;
    }
    let (media, p50, p99) = comum::estatisticas(&mut amostras);
    println!("Session.Ping: média {media:.0} µs, p50 {p50:.0} µs, p99 {p99:.0} µs (20 chamadas)");
    if let Some(s) = intervalo {
        let listar = |npc: &mb::npc_client::NpcClient<Channel>| {
            let mut npc = npc.clone();
            let id = info.id.clone();
            async move {
                let r = npc
                    .list_npcs(mb::ListNpcsRequest {
                        session: id,
                        ..Default::default()
                    })
                    .await?
                    .into_inner();
                let m: std::collections::BTreeMap<String, mb::Vec3> = r
                    .npcs
                    .into_iter()
                    .filter_map(|e| Some((e.r#ref?.id, e.position?)))
                    .collect();
                Ok::<_, Box<dyn Error>>(m)
            }
        };
        let antes = listar(&npc).await?;
        tokio::time::sleep(Duration::from_secs_f64(s.max(0.0))).await;
        let depois = listar(&npc).await?;
        for (id, a) in &antes {
            let Some(d) = depois.get(id) else { continue };
            let dist = ((d.x - a.x).powi(2) + (d.y - a.y).powi(2) + (d.z - a.z).powi(2)).sqrt();
            println!(
                "NPC {id}: ({:.2}, {:.2}, {:.2}) → ({:.2}, {:.2}, {:.2}) em {s:.1} s: andou {dist:.2} m",
                a.x, a.y, a.z, d.x, d.y, d.z
            );
        }
    }
    println!("\nping: tudo certo");
    Ok(())
}

fn main() -> R<()> {
    api::init_tracing();
    if comum::tem("--ping") {
        let alvo = comum::opcao("--ping")
            .filter(|a| !a.starts_with("--"))
            .unwrap_or_else(|| format!("127.0.0.1:{}", api::modbridge::PORTA_PADRAO_MODBRIDGE));
        let endereco = format!("http://{}", api::grpc::parse_address(&alvo)?);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let intervalo = comum::opcao("--npcs").map(|s| s.parse()).transpose()?;
        return rt.block_on(ping(endereco, intervalo));
    }
    let segundos: u64 = comum::opcao("--segundos")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(120);
    let porta: u16 = comum::opcao("--porta")
        .map(|s| s.parse())
        .transpose()?
        .unwrap_or(api::modbridge::PORTA_PADRAO_MODBRIDGE);
    let projeto = comum::ProjetoTemporario::novo("modbridge")?;
    std::fs::write(
        projeto.raiz().join("cenas").join("modbridge.scene.ron"),
        CENA_DEMO,
    )?;
    let mut cfg = EngineConfig::new(projeto.raiz(), EngineMode::Runtime)
        .with_scene("cenas/modbridge.scene.ron");
    cfg.scripts = ScriptHostMode::Off;
    let handle = EngineHandle::open(cfg)?;
    let mut scfg = ServerConfig::with_port(0);
    scfg.iniciar_scripts = false;
    let mut api_srv = GrpcServer::start(handle.clone(), scfg)?;
    let mut mcfg = ModBridgeConfig::with_port(porta);
    mcfg.evengia_api = Some(api_srv.uri());
    let mut mb_srv = ModBridgeServer::start(handle.clone(), mcfg)?;
    println!(
        "EVENGIA_MODBRIDGE_PRONTO control={} api={}",
        mb_srv.uri(),
        api_srv.uri()
    );
    let _ = std::io::stdout().flush();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let resultado = if comum::tem("--autoteste") {
        rt.block_on(autoteste(mb_srv.http_uri()))
    } else {
        rt.block_on(async {
            let fim = tokio::time::sleep(Duration::from_secs(segundos));
            tokio::pin!(fim);
            let mut relogio = tokio::time::interval(Duration::from_secs(10));
            loop {
                tokio::select! {
                    _ = &mut fim => { println!("{segundos} s se passaram"); break; }
                    _ = tokio::signal::ctrl_c() => { println!("Ctrl+C"); break; }
                    _ = relogio.tick() => {
                        let (s, n) = handle.with(|e| (e.state(), e.nav_metrics()));
                        println!(
                            "passo {} ({:.1} s), {} partículas; nav: {:?}",
                            s.passo, s.tempo_s, s.particulas,
                            n.map(|m| (m.regioes, m.rotas, format!("{:.2} ms/passo", m.ultimo_ms)))
                        );
                    }
                }
            }
            Ok(())
        })
    };
    mb_srv.stop();
    api_srv.stop();
    handle.shutdown();
    resultado
}
