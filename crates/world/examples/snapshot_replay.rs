//! Snapshot e replay: um mundo com chuva grava um replay (entradas por passo e hashes de
//! verificação), outro mundo aberto da mesma cena reproduz e confere o hash final; um replay
//! adulterado aponta o passo da divergência. Depois: snapshot em arquivo (tamanho), restaurar e
//! continuar dá o mesmo resultado; voltar no tempo com o anel de snapshots; eras na linha do
//! tempo.
//!
//! `cargo run -p world --example snapshot_replay`

use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim};
use std::time::Instant;
use world::replay::InputEvent;
use world::{
    EntityKind, Replay, ReplayPlayer, ReplayRecorder, RewindBuffer, Scene, SceneEntity, SceneOp,
    Snapshot, SourceDef, Timeline, Value, World, WorldExtension, WorldOptions, WorldResult,
};

/// Extensão de exemplo (no lugar do `game`, `sim-lod` ou `bodies`): conta passos e ações e
/// guarda o próprio estado no snapshot como bytes.
#[derive(Default)]
struct Contador {
    passos: u64,
    acoes: u64,
}

impl WorldExtension for Contador {
    fn name(&self) -> &str {
        "contador"
    }
    fn on_build(&mut self, world: &mut World) -> WorldResult<()> {
        world.set_var("passos_contados", Some(Value::Int(0)));
        Ok(())
    }
    fn on_step(&mut self, world: &mut World) {
        self.passos += 1;
        if self.passos.is_multiple_of(60) {
            world.set_var("passos_contados", Some(Value::Int(self.passos as i64)));
        }
    }
    fn on_input(&mut self, _world: &mut World, entrada: &InputEvent) -> bool {
        if matches!(entrada, InputEvent::Acao { .. }) {
            self.acoes += 1;
        }
        false
    }
    fn save_state(&self) -> Result<Vec<u8>, String> {
        let mut b = self.passos.to_le_bytes().to_vec();
        b.extend_from_slice(&self.acoes.to_le_bytes());
        Ok(b)
    }
    fn load_state(&mut self, b: &[u8]) -> Result<(), String> {
        if b.len() != 16 {
            return Err(format!("estado com {} bytes, esperado 16", b.len()));
        }
        let mut x = [0u8; 8];
        x.copy_from_slice(&b[..8]);
        self.passos = u64::from_le_bytes(x);
        x.copy_from_slice(&b[8..]);
        self.acoes = u64::from_le_bytes(x);
        Ok(())
    }
    fn state_hash(&self) -> Option<u64> {
        Some(self.passos.wrapping_mul(31) ^ self.acoes)
    }
}

fn opcoes() -> WorldOptions {
    WorldOptions {
        extensoes: vec![Box::new(Contador::default())],
        ..WorldOptions::default()
    }
}

fn cena() -> Scene {
    let mut c: Scene = Scene::new("Chuva no quintal", Dim::D3);
    c.seed = 7;
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-8.0, -1.0, -8.0),
        Vec3::new(8.0, 14.0, 8.0),
    ));
    c.ambiente.grade_clima.celula = 8.0;
    c.ambiente.grade_clima.raio_gota = 0.05;
    c.ambiente.grade_clima.passo = 0.5;
    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades.push(
        SceneEntity::new(
            "monte",
            EntityKind::Gerador {
                tipo: "bloco".into(),
                params: Value::map_from([
                    ("material", Value::from("terra")),
                    ("tamanho", Value::Vec3(Vec3::new(2.0, 0.4, 2.0))),
                    ("raio", Value::from(0.1)),
                ]),
            },
        )
        .at(Vec3::new(0.0, 0.2, 0.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "nuvem",
            EntityKind::Fonte(SourceDef::Nuvem {
                umidade: 1.0,
                altitude: 6.0,
                area: Vec2::new(4.0, 4.0),
                taxa: 600.0,
                deriva: false,
            }),
        )
        .at(Vec3::new(0.0, 0.0, 0.0)),
    );
    c.variaveis.insert("chuva_vista".into(), Value::Bool(false));
    c
}

fn entradas(passo: u64) -> Vec<InputEvent> {
    match passo {
        30 => vec![InputEvent::Variavel {
            nome: "chuva_vista".into(),
            valor: Some(Value::Bool(true)),
        }],
        60 => vec![InputEvent::scene_op(&SceneOp::AdicionarEntidade {
            entidade: SceneEntity::new(
                "caixa",
                EntityKind::Sdf {
                    forma: Value::map_from([
                        ("tipo", Value::from("caixa")),
                        ("meia", Value::Vec3(Vec3::splat(0.3))),
                        ("rigido", Value::from(true)),
                        ("raio_particula", Value::from(0.1)),
                    ]),
                    material: "madeira".into(),
                },
            )
            .at(Vec3::new(2.5, 3.0, 0.0)),
            indice: None,
        })],
        90 => vec![
            InputEvent::action("jogador", "pular", 1.0),
            InputEvent::Jogo {
                tipo: "porta_aberta".into(),
                origem: "jogador".into(),
                alvo: "porta".into(),
                dados: Default::default(),
            },
        ],
        _ => Vec::new(),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pasta = std::env::temp_dir().join("evengia-exemplo-snapshot");
    let _ = std::fs::remove_dir_all(&pasta);
    std::fs::create_dir_all(&pasta)?;
    const PASSOS: u64 = 180;

    // ------------------------------------------------------------- gravar
    let mut w = World::from_scene(cena(), opcoes())?;
    println!(
        "mundo: {} partículas, {} entidades, clima {}×{} células",
        w.sim.particles.alive_count(),
        w.entities.len(),
        w.climate.nx,
        w.climate.nz
    );
    let t0 = Instant::now();
    let mut rec = ReplayRecorder::start(&w, false, 10)?;
    let mut eventos = 0;
    for p in 0..PASSOS {
        rec.step(&mut w, &entradas(p))?;
        for e in &w.events {
            if !e.tipo.starts_with("physics.") {
                println!("  passo {:>3}: {} ({})", e.passo, e.tipo, e.origem);
            }
        }
        eventos += w.events.len();
    }
    let replay = rec.finish(&w);
    let hash_gravado = w.state_hash();
    println!(
        "gravado: {PASSOS} passos em {:.2} s, {} gotas criadas, {} partículas vivas, {eventos} eventos",
        t0.elapsed().as_secs_f64(),
        w.climate.stats.gotas_criadas,
        w.sim.particles.alive_count()
    );
    let arq_replay = pasta.join("chuva.evreplay");
    let tam = replay.save(&arq_replay)?;
    println!(
        "replay: {tam} bytes, {} entradas, {} hashes de verificação, hash final {:016x}",
        replay.dados.entradas.len(),
        replay.dados.verificacoes.len(),
        replay.cabecalho.hash_final
    );

    // ------------------------------------------------------------- reproduzir
    let lido = Replay::load(&arq_replay)?;
    let mut w2 = World::from_scene(cena(), opcoes())?;
    let rel = ReplayPlayer::new(lido.clone()).play(&mut w2)?;
    println!(
        "\nreprodução: {} passos, {} verificações, hash final {:016x} — idêntico: {}",
        rel.passos,
        rel.verificacoes,
        rel.hash_final,
        rel.ok() && rel.hash_final == hash_gravado
    );
    if !rel.ok() {
        return Err(format!("replay divergiu: {:?}", rel.divergencia).into());
    }

    let mut adulterado = lido.clone();
    if let Some((_, InputEvent::Variavel { valor, .. })) = adulterado.dados.entradas.first_mut() {
        *valor = Some(Value::Bool(false));
    }
    let mut w3 = World::from_scene(cena(), opcoes())?;
    let rel3 = ReplayPlayer::new(adulterado).play(&mut w3)?;
    match rel3.divergencia {
        Some(d) => println!("replay adulterado (entrada do passo 30 trocada): {d}"),
        None => return Err("o replay adulterado deveria divergir".into()),
    }
    let mut outra = cena();
    outra.seed = 8;
    let mut w4 = World::from_scene(outra, opcoes())?;
    let erro = ReplayPlayer::new(lido)
        .play(&mut w4)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    println!("replay em outra cena (seed 8): {erro}");

    // ------------------------------------------------------------- snapshot
    let snap = w.snapshot("checkpoint")?;
    let arq_snap = pasta.join("checkpoint.evsnap");
    let tam = snap.save(&arq_snap)?;
    let cru = postcard::to_allocvec(&snap.dados)?.len();
    println!(
        "\nsnapshot no passo {}: {tam} bytes em arquivo ({cru} bytes sem compressão), {} partículas",
        snap.cabecalho.passo, snap.cabecalho.particulas
    );
    let (versao, cab) = Snapshot::load_header(&arq_snap)?;
    println!(
        "cabeçalho lido sem abrir o corpo: v{versao}, '{}', {}",
        cab.nome, cab.relogio
    );
    w.step_n(120);
    let h_continuo = w.state_hash();
    let lido = Snapshot::load(&arq_snap)?;
    w.restore(&lido)?;
    w.step_n(120);
    let h_restaurado = w.state_hash();
    let mut w5 = World::<()>::from_snapshot(&lido, opcoes())?;
    let contador = w5.extension::<Contador>().map_or(0, |c| c.passos);
    println!("extensão 'contador' restaurada do blob do snapshot: {contador} passos");
    w5.step_n(120);
    println!(
        "120 passos depois: contínuo {h_continuo:016x}, restaurado {h_restaurado:016x}, reaberto do arquivo {:016x} — iguais: {}",
        w5.state_hash(),
        h_continuo == h_restaurado && h_restaurado == w5.state_hash()
    );

    // ------------------------------------------------------------- voltar no tempo
    let mut w6 = World::from_scene(cena(), opcoes())?;
    let mut anel = RewindBuffer::new(8, 30);
    let mut hashes = std::collections::BTreeMap::new();
    for p in 0..PASSOS {
        for e in entradas(p) {
            w6.apply_input(&e)?;
            anel.record_input(p, e);
        }
        w6.step();
        hashes.insert(w6.sim.step_index, w6.state_hash());
        anel.after_step(&w6)?;
    }
    println!(
        "\nanel: snapshots nos passos {:?}, {} KiB em memória",
        anel.steps(),
        anel.memory_bytes() / 1024
    );
    let alcancado = anel.rewind(&mut w6, 75)?;
    println!(
        "voltou 75 passos: passo {alcancado}, hash igual ao da primeira passagem: {}",
        hashes.get(&alcancado) == Some(&w6.state_hash())
    );

    // ------------------------------------------------------------- eras
    let mut tl = Timeline::open(&pasta)?;
    tl.record_era(&w6, "inicio", "logo depois da chuva")?;
    w6.fast_forward_years(10.0);
    tl.record_era(&w6, "decada", "dez anos depois")?;
    println!("\nlinha do tempo ({}):", tl.dir().display());
    for e in &tl.eras {
        println!(
            "  {:<8} {:<22} ano {:>2}, {} bytes — {}",
            e.nome, e.relogio, e.ano, e.tamanho, e.descricao
        );
    }
    let avisos = tl.open_era(&mut w6, "inicio")?;
    println!(
        "mundo reaberto na era 'inicio': {} (avisos: {})",
        w6.clock.label(),
        avisos.len()
    );

    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
