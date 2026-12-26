//! Cliente tonic da API gRPC: percorre os serviços do `engine.proto` contra uma engine de verdade
//! e confere os resultados — informações, tocar/pausar/avançar, operações de cena reais (entidade,
//! mover, câmera) com autor, desfazer/refazer refletidos no mundo, histórico, variáveis,
//! objetivos, condições, snapshots, replay gravado e reproduzido com o mesmo hash, partículas por
//! gRPC e pela memória compartilhada, eventos em fluxo (ticks), mapeamento de erros, eras — e
//! mede a latência de chamadas simples.
//!
//! ```text
//! cargo run -p api --example cliente_grpc                 # sobe a engine aqui mesmo (porta livre)
//! cargo run -p api --example cliente_grpc -- --endereco tcp://127.0.0.1:47960   # servidor externo
//! ```

mod comum;

use api::proto::{
    self, ApplyOpsRequest, ConditionRequest, EntityRequest, FastForwardRequest, FireEventRequest,
    MoveEntityRequest, ReadParticlesRequest, ReplayRequest, SceneFileRequest, SceneOp,
    ScreenshotRequest, SetActiveCameraRequest, SetVarRequest, SnapshotRequest, StepRequest,
    SubscribeRequest, VarRequest, cameras_client::CamerasClient, engine_client::EngineClient,
    entities_client::EntitiesClient, events_client::EventsClient, game_client::GameClient,
    media_client::MediaClient, scene_client::SceneClient, scripts_client::ScriptsClient,
    simulation_client::SimulationClient, snapshots_client::SnapshotsClient,
};
use api::{
    Acesso, EngineConfig, EngineHandle, EngineMode, GrpcServer, ScriptHostMode, ServerConfig,
};
use std::error::Error;
use std::time::{Duration, Instant};
use tonic::Code;
use tonic::transport::Channel;

type R<T> = Result<T, Box<dyn Error>>;

fn checa(cond: bool, msg: &str) -> R<()> {
    if cond {
        println!("  ok  {msg}");
        Ok(())
    } else {
        Err(format!("FALHOU: {msg}").into())
    }
}

fn int(v: &proto::Value) -> Option<i64> {
    match v.kind {
        Some(proto::value::Kind::IntValue(i)) => Some(i),
        Some(proto::value::Kind::DoubleValue(d)) => Some(d as i64),
        _ => None,
    }
}

fn valor_int(i: i64) -> proto::Value {
    proto::Value {
        kind: Some(proto::value::Kind::IntValue(i)),
    }
}

fn ops(jsons: &[String], autor: &str, unico: bool) -> ApplyOpsRequest {
    ApplyOpsRequest {
        ops: jsons.iter().map(|j| SceneOp { json: j.clone() }).collect(),
        author: autor.into(),
        single_undo_step: unico,
    }
}

fn pos(e: &proto::Entity) -> (f32, f32, f32) {
    let t = e
        .transform
        .as_ref()
        .and_then(|t| t.translation)
        .unwrap_or_default();
    (t.x, t.y, t.z)
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> R<()> {
    api::init_tracing();
    // Servidor externo ou em processo (projeto temporário, sem host de scripts).
    let mut local = None;
    let (endereco, chave) = match comum::opcao("--endereco") {
        Some(e) => {
            // a chave do projeto aberto: a pasta dele em --projeto
            let pasta = comum::opcao("--projeto").ok_or("com --endereco, use --projeto <pasta>")?;
            let acesso = Acesso::no_endereco(
                std::path::Path::new(&pasta),
                &format!("tcp://{}", api::grpc::parse_address(&e)?),
            )
            .ok_or("o projeto não tem uma API aberta (.evengia/api.json)")?;
            (
                format!("http://{}", api::grpc::parse_address(&e)?),
                acesso.chave,
            )
        }
        None => {
            let projeto = comum::ProjetoTemporario::novo("cliente")?;
            let mut cfg = EngineConfig::new(projeto.raiz(), EngineMode::Editor)
                .with_scene("cenas/inicial.scene.ron");
            cfg.scripts = ScriptHostMode::Off;
            let handle = EngineHandle::open(cfg)?;
            let mut scfg = ServerConfig::with_port(0);
            scfg.iniciar_scripts = false;
            let servidor = GrpcServer::start(handle.clone(), scfg)?;
            let acesso = (servidor.http_uri(), servidor.chave());
            local = Some((servidor, handle, projeto));
            acesso
        }
    };
    println!("conectando em {endereco}");
    let canal = Channel::from_shared(endereco.clone())?
        .tcp_nodelay(true)
        .connect()
        .await?;
    let mut engine = EngineClient::with_interceptor(canal.clone(), chave.clone());
    let mut sim = SimulationClient::with_interceptor(canal.clone(), chave.clone())
        .max_decoding_message_size(api::grpc::MAX_MENSAGEM);
    let mut ent = EntitiesClient::with_interceptor(canal.clone(), chave.clone());
    let mut cena = SceneClient::with_interceptor(canal.clone(), chave.clone());
    let mut cam = CamerasClient::with_interceptor(canal.clone(), chave.clone());
    let mut jogo = GameClient::with_interceptor(canal.clone(), chave.clone());
    let mut snaps = SnapshotsClient::with_interceptor(canal.clone(), chave.clone());
    let mut midia = MediaClient::with_interceptor(canal.clone(), chave.clone());
    let mut eventos = EventsClient::with_interceptor(canal.clone(), chave.clone());
    let mut scripts = ScriptsClient::with_interceptor(canal.clone(), chave.clone());

    println!("\n[1] Engine.GetInfo");
    let info = engine.get_info(proto::Empty {}).await?.into_inner();
    println!(
        "  projeto \"{}\", cena {}, {} {}, API v{}, capacidades {:?}",
        info.project_name, info.scene, info.mode, info.dim, info.api_version, info.capabilities
    );
    checa(info.api_version == api::API_VERSION, "versão da API")?;

    println!("\n[2] Simulation: Play, GetState, Pause, Step");
    let s0 = sim.play(proto::Empty {}).await?.into_inner();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let s1 = sim.get_state(proto::Empty {}).await?.into_inner();
    let s2 = sim.pause(proto::Empty {}).await?.into_inner();
    checa(
        s1.step > s0.step,
        &format!("tocando avança ({} → {})", s0.step, s1.step),
    )?;
    checa(!s2.playing, "pausado")?;
    let s3 = sim.step(StepRequest { steps: 10 }).await?.into_inner();
    checa(
        s3.step == s2.step + 10,
        &format!("Step(10): passo {}", s3.step),
    )?;
    println!(
        "  {} partículas, {} restrições, hash {:016x}, hora {:.2}",
        s3.particles, s3.constraints, s3.state_hash, s3.hour_of_day
    );

    println!("\n[3] Scene.ApplyOps (autor claude): entidade, mover, câmera");
    let adicionar = r#"{"AdicionarEntidade":{"entidade":{"id":"caixa_cliente","nome":"Caixa do cliente","transform":{"translation":[2.0,3.0,4.0]},"kind":{"Gerador":{"tipo":"bloco","params":{"tamanho":{"x":0.6,"y":0.6,"z":0.6},"material":"pedra"}}}}}}"#;
    let mover =
        r#"{"Transformar":{"id":"caixa_cliente","transform":{"translation":[5.0,3.0,4.0]}}}"#;
    let camera = r#"{"Camera":{"Adicionar":{"camera":{"id":"cam_cliente","name":"Cliente","mode":{"Orbit":{"center":{"Entity":"caixa_cliente"},"radius":6.0,"height":3.0,"speed_deg_s":20.0}},"fov_deg":55.0,"near":0.05,"far":500.0}}}}"#;
    let r = cena
        .apply_ops(ops(
            &[adicionar.into(), mover.into(), camera.into()],
            "claude",
            false,
        ))
        .await?
        .into_inner();
    println!("  ids {:?}, histórico {}", r.ids, r.history_len);
    let caixa = ent
        .get(EntityRequest {
            id: "caixa_cliente".into(),
        })
        .await?
        .into_inner();
    checa(
        (pos(&caixa).0 - 5.0).abs() < 0.2,
        &format!("caixa no mundo vivo em x={:.2}", pos(&caixa).0),
    )?;
    // Entities.Move vira operação de cena com o autor do metadado.
    let mut req = tonic::Request::new(MoveEntityRequest {
        id: "caixa_cliente".into(),
        transform: Some(proto::Transform {
            translation: Some(proto::Vec3 {
                x: 7.0,
                y: 3.0,
                z: 4.0,
            }),
            rotation: None,
            scale: None,
        }),
    });
    req.metadata_mut()
        .insert(api::grpc::METADADO_AUTOR, "claude".parse()?);
    let movida = ent.r#move(req).await?.into_inner();
    checa(
        (pos(&movida).0 - 7.0).abs() < 0.2,
        "Entities.Move levou a caixa para x=7",
    )?;

    println!("\n[4] Scene.Undo/Redo refletem no mundo vivo; histórico com autores");
    cena.undo(proto::Empty {}).await?;
    let x = pos(&ent
        .get(EntityRequest {
            id: "caixa_cliente".into(),
        })
        .await?
        .into_inner())
    .0;
    checa((x - 5.0).abs() < 0.2, &format!("desfazer o Move: x={x:.2}"))?;
    cena.undo(proto::Empty {}).await?;
    let cams = cam.list(proto::Empty {}).await?.into_inner();
    checa(
        !cams.cameras.iter().any(|c| c.id == "cam_cliente"),
        "desfazer a câmera tira a câmera do mundo",
    )?;
    let h = cena.redo(proto::Empty {}).await?.into_inner();
    let cams = cam.list(proto::Empty {}).await?.into_inner();
    checa(
        cams.cameras.iter().any(|c| c.id == "cam_cliente"),
        "refazer devolve a câmera",
    )?;
    for e in &h.entries {
        println!(
            "  #{} [{}] {}{}",
            e.index,
            e.author,
            e.description,
            if e.undone { " (desfeita)" } else { "" }
        );
    }
    checa(
        h.entries.iter().all(|e| e.author == "claude"),
        "todas as entradas marcadas como 'claude'",
    )?;
    let ativa = cam
        .set_active(SetActiveCameraRequest {
            id: "cam_cliente".into(),
            transition_s: 0.5,
        })
        .await?
        .into_inner();
    checa(ativa.active, "câmera ativada com transição de 0,5 s")?;

    println!("\n[5] Game: variáveis, condições, objetivos");
    jogo.set_var(SetVarRequest {
        name: "chaves".into(),
        value: Some(valor_int(3)),
    })
    .await?;
    let v = jogo
        .get_var(VarRequest {
            name: "chaves".into(),
        })
        .await?
        .into_inner();
    checa(int(&v) == Some(3), "GetVar(chaves) = 3")?;
    let todas = jogo.get_vars(proto::Empty {}).await?.into_inner();
    println!("  variáveis: {:?}", todas.vars.keys().collect::<Vec<_>>());
    let c = jogo
        .evaluate(ConditionRequest {
            expression: r#"var("chaves") >= 2 and time() >= 0"#.into(),
        })
        .await?
        .into_inner();
    checa(c.value && c.error.is_empty(), "Evaluate verdadeiro")?;
    let c = jogo
        .evaluate(ConditionRequest {
            expression: r#"var("chaves") >= "#.into(),
        })
        .await?
        .into_inner();
    checa(
        !c.error.is_empty(),
        &format!(
            "Evaluate com erro: {}",
            c.error.lines().next().unwrap_or("")
        ),
    )?;
    let o = jogo.get_objectives(proto::Empty {}).await?.into_inner();
    checa(
        o.outcome == "playing",
        &format!("{} objetivos, partida '{}'", o.objectives.len(), o.outcome),
    )?;

    println!("\n[5b] Corpo: criatura comandada por fora, InspectBody, SetMuscles, SendAction");
    let bicho = r#"{"AdicionarEntidade":{"entidade":{"id":"bicho","nome":"Criatura","transform":{"translation":[0.0,0.05,5.0]},"tags":["no_chao"],"kind":{"Corpo":{"def":{"species":"Critter","height":0.5,"mass":10.0,"proportions":{"legs":4.0},"seed":3},"controlador":"externo"}}}}}"#;
    cena.apply_ops(ops(&[bicho.into()], "claude", true)).await?;
    let corpo = ent
        .inspect_body(EntityRequest { id: "bicho".into() })
        .await?
        .into_inner();
    println!(
        "  {} ossos, {} músculos, centro de massa y={:.2}, apoio {}",
        corpo.bones.len(),
        corpo.muscles.len(),
        corpo.center_of_mass.unwrap_or_default().y,
        corpo.grounded
    );
    checa(!corpo.muscles.is_empty(), "corpo articulado com músculos")?;
    ent.set_muscles(proto::MuscleRequest {
        entity: "bicho".into(),
        activations: vec![0.8; corpo.muscles.len()],
    })
    .await?;
    ent.send_action(proto::ActionRequest {
        entity: "bicho".into(),
        action: "andar".into(),
        value: 1.0,
        x: 0.0,
        y: 1.0,
        params: Default::default(),
    })
    .await?;
    sim.step(StepRequest { steps: 3 }).await?;
    let corpo = ent
        .inspect_body(EntityRequest { id: "bicho".into() })
        .await?
        .into_inner();
    checa(
        corpo.activations.iter().any(|a| *a > 0.0),
        &format!(
            "ativações aplicadas (média {:.2}) depois de 3 passos",
            corpo.activations.iter().sum::<f32>() / corpo.activations.len().max(1) as f32
        ),
    )?;
    let e = ent
        .inspect_body(EntityRequest { id: "monte".into() })
        .await
        .err();
    checa(
        e.map(|s| s.code()) == Some(Code::FailedPrecondition),
        "InspectBody de entidade sem corpo → FAILED_PRECONDITION",
    )?;
    // O corpo pesa na simulação: sai (desfazer) para o resto do exemplo andar rápido.
    cena.undo(proto::Empty {}).await?;
    let e = ent.get(EntityRequest { id: "bicho".into() }).await.err();
    checa(
        e.map(|s| s.code()) == Some(Code::NotFound),
        "desfazer tira a criatura do mundo vivo",
    )?;

    println!("\n[6] Snapshots: gravar, avançar, carregar");
    let antes = sim.get_state(proto::Empty {}).await?.into_inner();
    let si = snaps
        .save(SnapshotRequest {
            name: "antes".into(),
        })
        .await?
        .into_inner();
    println!("  {} ({} bytes, passo {})", si.path, si.size_bytes, si.step);
    sim.step(StepRequest { steps: 30 }).await?;
    let depois = snaps
        .load(SnapshotRequest {
            name: "antes".into(),
        })
        .await?
        .into_inner();
    checa(
        depois.step == antes.step && depois.state_hash == antes.state_hash,
        "carregar volta ao mesmo passo e hash",
    )?;
    let lista = snaps.list(proto::Empty {}).await?.into_inner();
    checa(
        lista.snapshots.iter().any(|s| s.name == "antes"),
        "List inclui 'antes'",
    )?;

    println!("\n[7] Replay: gravar entradas e reproduzir com hash idêntico");
    snaps
        .start_replay_recording(ReplayRequest {
            path: "cliente".into(),
        })
        .await?;
    jogo.set_var(SetVarRequest {
        name: "chaves".into(),
        value: Some(valor_int(5)),
    })
    .await?;
    jogo.fire_event(FireEventRequest {
        r#type: "porta_aberta".into(),
        source: "cliente".into(),
        target: "monte".into(),
        data: Default::default(),
    })
    .await?;
    sim.step(StepRequest { steps: 20 }).await?;
    cena.apply_ops(ops(
        &[
            r#"{"Transformar":{"id":"caixa_cliente","transform":{"translation":[0.0,6.0,0.0]}}}"#
                .into(),
        ],
        "user",
        true,
    ))
    .await?;
    sim.step(StepRequest { steps: 40 }).await?;
    let gravado = snaps
        .stop_replay_recording(proto::Empty {})
        .await?
        .into_inner();
    println!(
        "  gravado {} ({} passos, hash {:016x})",
        gravado.path, gravado.steps, gravado.final_hash
    );
    let t = Instant::now();
    let reproduzido = snaps
        .play_replay(ReplayRequest {
            path: "cliente".into(),
        })
        .await?
        .into_inner();
    checa(
        reproduzido.final_hash == gravado.final_hash && reproduzido.steps == gravado.steps,
        &format!(
            "reproduzido em {:.0} ms com hash {:016x} idêntico",
            t.elapsed().as_secs_f64() * 1000.0,
            reproduzido.final_hash
        ),
    )?;

    println!("\n[8] Partículas: ReadParticles e memória compartilhada");
    let caixa = ent
        .get(EntityRequest {
            id: "caixa_cliente".into(),
        })
        .await?
        .into_inner();
    let (cx, cy, cz) = pos(&caixa);
    let lote = sim
        .read_particles(ReadParticlesRequest {
            min: Some(proto::Vec3 {
                x: cx - 1.0,
                y: cy - 1.0,
                z: cz - 1.0,
            }),
            max: Some(proto::Vec3 {
                x: cx + 1.0,
                y: cy + 1.0,
                z: cz + 1.0,
            }),
            limit: 0,
        })
        .await?
        .into_inner();
    checa(
        !lote.ids.is_empty() && lote.materials.iter().any(|m| m == "pedra"),
        &format!("{} partículas em volta da caixa (pedra)", lote.ids.len()),
    )?;
    let tudo = sim
        .read_particles(ReadParticlesRequest {
            min: None,
            max: None,
            limit: 0,
        })
        .await?
        .into_inner();
    let shm = sim.open_shared_memory(proto::Empty {}).await?.into_inner();
    let quadro = api::shm::read_frame(std::path::Path::new(&shm.path))?;
    let estado = sim.get_state(proto::Empty {}).await?.into_inner();
    let vivas = quadro
        .materiais
        .iter()
        .filter(|m| **m != api::shm::SHM_DEAD_MATERIAL)
        .count();
    checa(
        quadro.passo == estado.step && vivas == tudo.ids.len(),
        &format!(
            "memória compartilhada v{} ({} bytes): passo {}, {} partículas vivas",
            shm.layout_version, shm.size_bytes, quadro.passo, vivas
        ),
    )?;
    let id = lote.ids[0] as usize;
    let mesma = (0..3).all(|k| quadro.posicoes[3 * id + k] == lote.positions[k]);
    checa(
        mesma,
        "mesma posição pelo gRPC e pela memória compartilhada",
    )?;

    println!("\n[9] Events.Subscribe: ticks e eventos de variável");
    let mut fluxo = eventos
        .subscribe(SubscribeRequest {
            types: vec!["var.".into(), "game.".into()],
            tick_every: 1,
            client: "cliente_grpc".into(),
        })
        .await?
        .into_inner();
    let coletor = tokio::spawn(async move {
        let mut ticks = 0;
        let mut outros = Vec::new();
        let fim = tokio::time::sleep(Duration::from_secs(60));
        tokio::pin!(fim);
        loop {
            tokio::select! {
                _ = &mut fim => break,
                m = fluxo.message() => match m {
                    Ok(Some(e)) if e.r#type == "tick" => {
                        ticks += 1;
                        if ticks >= 25 && !outros.is_empty() { break; }
                    }
                    Ok(Some(e)) => outros.push(e.r#type),
                    _ => break,
                }
            }
        }
        (ticks, outros)
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    jogo.set_var(SetVarRequest {
        name: "chaves".into(),
        value: Some(valor_int(9)),
    })
    .await?;
    sim.step(StepRequest { steps: 25 }).await?;
    let (ticks, outros) = coletor.await?;
    checa(
        ticks >= 25 && outros.iter().any(|t| t == "var.changed"),
        &format!("{ticks} ticks e eventos {outros:?}"),
    )?;

    println!("\n[10] Erros viram status gRPC");
    let e = ent
        .get(EntityRequest {
            id: "nao_existe".into(),
        })
        .await
        .err();
    checa(
        e.as_ref().map(|s| s.code()) == Some(Code::NotFound),
        "Get de entidade inexistente → NOT_FOUND",
    )?;
    let e = cena
        .apply_ops(ops(&["{\"Transformar\": 3}".into()], "claude", true))
        .await
        .err();
    checa(
        e.as_ref().map(|s| s.code()) == Some(Code::InvalidArgument),
        "operação mal formada → INVALID_ARGUMENT",
    )?;
    let e = midia
        .screenshot(ScreenshotRequest {
            camera: String::new(),
            width: 320,
            height: 200,
            debug_view: String::new(),
        })
        .await
        .err();
    checa(
        e.as_ref().map(|s| s.code()) == Some(Code::FailedPrecondition),
        "Screenshot sem capturador → FAILED_PRECONDITION",
    )?;
    let e = snaps
        .start_replay_recording(ReplayRequest {
            path: "../fora/replay".into(),
        })
        .await
        .err();
    checa(
        e.as_ref().map(|s| s.code()) == Some(Code::PermissionDenied),
        "replay fora do projeto → PERMISSION_DENIED",
    )?;
    let e = jogo
        .fire_event(FireEventRequest {
            r#type: "tick".into(),
            ..Default::default()
        })
        .await
        .err();
    checa(
        e.as_ref().map(|s| s.code()) == Some(Code::InvalidArgument),
        "evento 'tick' reservado → INVALID_ARGUMENT",
    )?;

    println!("\n[11] Despawn, texto e gravação da cena, scripts, logs");
    ent.despawn(EntityRequest { id: "pedra".into() }).await?;
    let e = ent.get(EntityRequest { id: "pedra".into() }).await.err();
    checa(
        e.map(|s| s.code()) == Some(Code::NotFound),
        "Despawn tira 'pedra' do mundo vivo",
    )?;
    let texto = cena.get_text(proto::Empty {}).await?.into_inner();
    checa(
        texto.ron.contains("caixa_cliente") && texto.ron.contains("pedra"),
        "texto da cena autoral tem a caixa (e ainda a pedra)",
    )?;
    cena.save(SceneFileRequest {
        path: "cenas/salva_pelo_cliente.scene.ron".into(),
    })
    .await?;
    let st = scripts.get_status(proto::Empty {}).await?.into_inner();
    println!(
        "  scripts: host '{}', estado '{}' (vazio = nenhum host)",
        st.host, st.state
    );
    engine
        .log(proto::LogRequest {
            level: "warn".into(),
            source: "cliente_grpc".into(),
            message: "linha de teste".into(),
        })
        .await?;
    let logs = engine
        .get_logs(proto::GetLogsRequest {
            max_lines: 5,
            min_level: "warn".into(),
        })
        .await?
        .into_inner();
    checa(
        logs.lines.iter().any(|l| l.contains("linha de teste")),
        "Engine.Log/GetLogs",
    )?;

    println!("\n[12] Eras: avanço rápido de 2 anos com snapshot");
    let ff = sim
        .fast_forward(FastForwardRequest {
            years: 2.0,
            snapshot_name: "dois_anos".into(),
        })
        .await?
        .into_inner();
    let st = ff.state.unwrap_or_default();
    checa(
        st.world_years >= 1.99 && !ff.snapshot.is_empty(),
        &format!(
            "{:.2} anos do mundo em {:.2} s de parede ({})",
            st.world_years, ff.wall_seconds, ff.snapshot
        ),
    )?;

    println!("\n[13] Latência (chamadas sequenciais, mesmo canal)");
    for (nome, n) in [("GetInfo", 2000), ("GetVar", 2000), ("GetState", 2000)] {
        let mut amostras = Vec::with_capacity(n);
        for _ in 0..n {
            let t = Instant::now();
            match nome {
                "GetInfo" => {
                    engine.get_info(proto::Empty {}).await?;
                }
                "GetVar" => {
                    jogo.get_var(VarRequest {
                        name: "chaves".into(),
                    })
                    .await?;
                }
                _ => {
                    sim.get_state(proto::Empty {}).await?;
                }
            }
            amostras.push(t.elapsed().as_secs_f64() * 1e6);
        }
        let (media, p50, p99) = comum::estatisticas(&mut amostras);
        println!(
            "  {nome:<9} média {media:7.1} µs  p50 {p50:7.1} µs  p99 {p99:7.1} µs  ({n} chamadas)"
        );
    }

    drop((
        engine, sim, ent, cena, cam, jogo, snaps, midia, eventos, scripts,
    ));
    if let Some((mut servidor, handle, _projeto)) = local {
        servidor.stop();
        handle.shutdown();
    }
    println!("\ntudo certo");
    Ok(())
}
