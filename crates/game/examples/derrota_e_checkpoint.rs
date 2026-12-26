//! Derrota e checkpoint (3D, com física): um lago de verdade (partículas de água num tanque) e
//! uma fogueira (pedras a 900 °C). Gatilhos com condição sobre a simulação matam o jogador:
//! `water_depth('lago') > 0.2` (afogou) e `temperature_in('fogueira') > 300` (queimou). O
//! jogador grava um checkpoint no caminho; cada morte volta ao checkpoint (snapshot do mundo)
//! e a terceira morte dá derrota (`deaths() >= 3`). O "jogador" aqui é um agente: manda as
//! ações nomeadas direto (`ActionMap::acao_para`).
//!
//! `cargo run -p game --example derrota_e_checkpoint`

#[path = "comum/mod.rs"]
mod comum;

use comum::{descrever, opcoes, pos};
use game::{
    ActionMap, Checkpoint, Effect, Final, GameRules, Gatilho, JogoNoMundo, Modelo,
    MovimentoSimples, RegrasRespawn, Saida, Spawn, TipoSpawn, Volume,
};
use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim};
use world::{
    EntityKind, InputEvent, ReplayPlayer, ReplayRecorder, Scene, SceneEntity, Value, World,
    WorldEvent,
};

fn bloco(
    id: &str,
    pos: Vec3,
    tamanho: Vec3,
    material: &str,
    extra: &[(&str, Value)],
) -> SceneEntity {
    let mut params = vec![
        ("material", Value::from(material)),
        ("tamanho", Value::Vec3(tamanho)),
        ("raio", Value::Float(0.1)),
    ];
    params.extend(extra.iter().cloned());
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: "bloco".into(),
            params: Value::map_from(params),
        },
    )
    .at(pos)
}

fn parede(id: &str, pos: Vec3, meia: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: "caixa_estatica".into(),
            params: Value::map_from([("meia", Value::Vec3(meia)), ("material", "pedra".into())]),
        },
    )
    .at(pos)
}

fn cena() -> Scene<GameRules> {
    let mut c: Scene<GameRules> = Scene::new("Lago e fogueira", Dim::D3);
    c.seed = 11;
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.thermal = true;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-10.0, -1.0, -12.0),
        Vec3::new(10.0, 6.0, 4.0),
    ));
    c.entidades = vec![
        SceneEntity::new(
            "chao",
            EntityKind::Gerador {
                tipo: "plano".into(),
                params: Value::map_from([("material", "terra")]),
            },
        ),
        SceneEntity::new(
            "player",
            EntityKind::Marcador {
                tipo: "personagem".into(),
                props: Default::default(),
            },
        )
        .at(Vec3::new(0.0, 0.5, 0.0))
        .with_tags(&["jogador"]),
        bloco(
            "agua",
            Vec3::new(0.0, 0.3, -6.0),
            Vec3::new(1.8, 0.5, 1.8),
            "agua",
            &[("fase", "liquido".into())],
        ),
        parede(
            "parede_n",
            Vec3::new(0.0, 0.5, -7.05),
            Vec3::new(1.1, 0.5, 0.1),
        ),
        parede(
            "parede_s",
            Vec3::new(0.0, 0.5, -4.95),
            Vec3::new(1.1, 0.5, 0.1),
        ),
        parede(
            "parede_l",
            Vec3::new(1.05, 0.5, -6.0),
            Vec3::new(0.1, 0.5, 1.1),
        ),
        parede(
            "parede_o",
            Vec3::new(-1.05, 0.5, -6.0),
            Vec3::new(0.1, 0.5, 1.1),
        ),
        bloco(
            "brasas",
            Vec3::new(4.0, 0.12, -3.0),
            Vec3::new(1.6, 0.2, 1.6),
            "pedra",
            &[("temperatura", Value::Float(900.0))],
        ),
    ];
    let g = &mut c.game;
    g.jogador = Some("player".into());
    g.movimento.push(MovimentoSimples {
        id: String::new(),
        entidade: Some("player".into()),
        tag: None,
        velocidade: 3.0,
        acao: "andar".into(),
        correr: "correr".into(),
        fator_corrida: 1.8,
    });
    let mut lago = Gatilho::new(
        "lago",
        Volume::caixa(Vec3::new(0.0, 0.5, -6.0), Vec3::new(1.0, 1.0, 1.0)),
    );
    lago.condicao = Some("water_depth('lago') > 0.2".into());
    lago.ao_condicao = vec![
        Effect::Falar {
            falante: "@ator".into(),
            texto: "Glub!".into(),
            ouvinte: String::new(),
            duracao_s: 0.5,
            audio: None,
        },
        Effect::Matar {
            entidade: "@ator".into(),
        },
    ];
    let mut fogo = Gatilho::new("fogueira", Volume::esfera(Vec3::new(4.0, 0.5, -3.0), 1.3));
    fogo.condicao = Some("temperature_in('fogueira') > 300".into());
    fogo.ao_condicao = vec![Effect::Dano {
        entidade: "@ator".into(),
        quantidade: 150.0,
    }];
    g.gatilhos = vec![lago, fogo];
    g.checkpoints.push(Checkpoint {
        id: "cp1".into(),
        nome: "Beira do caminho".into(),
        volume: Volume::esfera(Vec3::new(0.0, 0.5, -2.0), 0.8),
        condicao: None,
        uma_vez: true,
        efeitos: vec![Effect::MostrarTela {
            tela: "aviso_checkpoint".into(),
            dados: Default::default(),
        }],
    });
    g.spawns.push(Spawn {
        id: "inicio".into(),
        tipo: TipoSpawn::Jogador,
        modelo: Modelo::Entidade {
            id: "player".into(),
        },
        ponto: Vec3::new(0.0, 0.5, 0.0),
        guinada_graus: 0.0,
        espalhar: 0.0,
        quantidade: 1,
        ondas: None,
        condicao: None,
        atraso_s: 0.0,
        tags: Vec::new(),
        max_vivos: None,
        ao_spawnar: Vec::new(),
    });
    g.respawn = RegrasRespawn {
        ativo: true,
        atraso_s: 0.5,
        vida: 100.0,
        respiro_s: 0.0,
    };
    g.derrota.push(Final {
        id: "mortes".into(),
        titulo: "Morreu três vezes".into(),
        condicoes: vec!["deaths() >= 3".into()],
        qualquer: false,
        saida: Saida {
            tela: Some("fim_de_jogo".into()),
            musica: Some("derrota".into()),
            ..Saida::default()
        },
    });
    g.vitoria.push(Final {
        id: "travessia".into(),
        titulo: "Atravessou".into(),
        condicoes: vec!["pos('player').z < -10".into()],
        qualquer: false,
        saida: Saida::default(),
    });
    c
}

/// Mundo com gravação de replay: toda entrada aplicada e todo passo ficam registrados.
struct Sessao {
    w: World<GameRules>,
    rec: ReplayRecorder,
    log: Vec<WorldEvent>,
}

impl Sessao {
    fn aplicar(&mut self, e: InputEvent) -> Result<(), Box<dyn std::error::Error>> {
        let passo = self.w.sim.step_index;
        self.w.apply_input(&e)?;
        self.rec.record(passo, e);
        Ok(())
    }

    /// Avança um passo; devolve se houve evento do tipo dado.
    fn passo(&mut self, tipo: &str) -> bool {
        let evs = self.w.step().to_vec();
        self.rec.after_step(&self.w);
        let mut achou = false;
        for e in evs {
            if comum::interessante(&e.tipo) {
                println!("{}", descrever(&e));
                achou |= e.tipo == tipo;
                self.log.push(e);
            }
        }
        achou
    }

    /// Roda até um evento do tipo dado (ou o limite de passos); devolve os passos dados.
    fn ate(&mut self, tipo: &str, limite: u32) -> u32 {
        for n in 1..=limite {
            if self.passo(tipo) {
                return n;
            }
        }
        limite
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let w = World::from_scene(cena(), opcoes())?;
    let rec = ReplayRecorder::start(&w, true, 10)?;
    let mut s = Sessao {
        w,
        rec,
        log: Vec::new(),
    };
    let mapa = ActionMap::padrao();
    println!(
        "partículas: água {} | brasas {} | profundidade inicial do lago {:?} m | temperatura na fogueira {:?} °C",
        s.w.entity_particles("agua").len(),
        s.w.entity_particles("brasas").len(),
        s.w.evaluate("water_depth('lago')")?,
        s.w.evaluate("temperature_in('fogueira')")?,
    );
    println!("\n-- água assenta por 0,5 s --");
    s.ate("", 30);
    println!(
        "profundidade {:?} m, massa de água no lago {:?} kg",
        s.w.evaluate("water_depth('lago')")?,
        s.w.evaluate("material_in('agua', 'lago')")?
    );

    let andar = |x: f32, y: f32| mapa.acao_para("player", "andar", 1.0, Vec2::new(x, y));

    println!("\n== tentativa 1: reto para o lago ==");
    s.aplicar(andar(0.0, 1.0)?)?;
    let n = s.ate("entity.died", 400);
    println!("  morreu depois de {n} passos em {}", pos(&s.w, "player"));
    let n = s.ate("respawn", 200);
    println!(
        "  renasceu {n} passos depois em {} (mortes = {})",
        pos(&s.w, "player"),
        s.w.game_runtime().map_or(0, |r| r.deaths())
    );

    println!("\n== tentativa 2: desvia para a fogueira ==");
    s.aplicar(andar(0.97, 0.24)?)?;
    let n = s.ate("entity.died", 400);
    println!(
        "  morreu depois de {n} passos em {} (vida {:?})",
        pos(&s.w, "player"),
        s.w.entity("player")
            .and_then(|e| e.props.get("vida").cloned())
    );
    let n = s.ate("respawn", 200);
    println!("  renasceu {n} passos depois em {}", pos(&s.w, "player"));

    println!("\n== tentativa 3: lago de novo ==");
    s.aplicar(andar(0.0, 1.0)?)?;
    let n = s.ate("game.lost", 400);
    println!("  fim depois de {n} passos");
    s.ate("", 60);

    let w = &s.w;
    let rt = w.game_runtime().ok_or("sem runtime")?;
    println!("\n== resultado ==");
    println!("  resultado: {:?}", w.outcome());
    println!(
        "  mortes: {} (variável 'mortes' = {})",
        rt.deaths(),
        w.vars.get_i64("mortes", -1)
    );
    for c in rt.checkpoints() {
        let snap = rt
            .checkpoint_snapshot(w, &c.id)
            .ok_or("checkpoint sem snapshot")?;
        println!(
            "  checkpoint '{}' (snapshot '{}' no mundo): pedido no passo {}, gravado no passo {}, hash {:016x}, extensões {:?}, {} bytes",
            c.id,
            c.snapshot,
            c.passo,
            snap.cabecalho.passo,
            snap.cabecalho.hash_estado,
            snap.dados.extensoes.keys().collect::<Vec<_>>(),
            snap.to_bytes()?.len()
        );
    }
    println!(
        "  snapshots nomeados do mundo: {:?}",
        w.named_snapshot_names()
    );
    println!(
        "  renascimentos: {}; jogador vivo = {}; música = {}",
        s.log.iter().filter(|e| e.tipo == "respawn").count(),
        w.entity("player").is_some_and(|e| e.vivo),
        w.music_state()
    );
    println!(
        "  profundidade final {:?} m; temperatura final na fogueira {:?} °C",
        w.evaluate("water_depth('lago')")?,
        w.evaluate("temperature_in('fogueira')")?
    );

    println!("\n== replay (snapshot inicial + entradas) num mundo novo ==");
    let replay = s.rec.finish(&s.w);
    println!(
        "  gravado: {} passos, {} entradas, {} hashes de verificação, {} bytes",
        replay.cabecalho.passos,
        replay.dados.entradas.len(),
        replay.dados.verificacoes.len(),
        replay.to_bytes()?.len()
    );
    let mut w2 = World::from_scene(cena(), opcoes())?;
    let mut player = ReplayPlayer::new(replay);
    player.prepare(&mut w2)?;
    let rel = player.play(&mut w2)?;
    println!(
        "  reproduzido: {} passos, {} verificações, hash final {:016x} (gravado {:016x}), divergência: {:?}",
        rel.passos, rel.verificacoes, rel.hash_final, rel.hash_esperado, rel.divergencia
    );
    println!(
        "  resultado reproduzido: {}; mortes reproduzidas: {}",
        w2.outcome().as_str(),
        w2.game_runtime().map_or(0, |r| r.deaths())
    );
    let snap = s.w.snapshot("fim")?;
    let w3 = World::from_snapshot(&snap, opcoes())?;
    println!(
        "  snapshot do fim reaberto: hash {} → {} ({}), checkpoints guardados: {:?}",
        s.w.state_hash_hex(),
        w3.state_hash_hex(),
        if s.w.state_hash() == w3.state_hash() {
            "iguais"
        } else {
            "DIFERENTES"
        },
        w3.named_snapshot_names()
    );
    Ok(())
}
