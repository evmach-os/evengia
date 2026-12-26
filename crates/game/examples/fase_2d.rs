//! Os mesmos blocos de fase em 2D (plano z = 0): gatilho retangular cujo centro está fora do
//! plano (no 2D o Z é ignorado), cápsula plana, spawns em ondas, interação por etiqueta,
//! objetivos com dependência, checkpoint, música por regra e vitória. O jogador anda pela ação
//! `andar` (X horizontal, Y vertical).
//!
//! `cargo run -p game --example fase_2d`

#[path = "comum/mod.rs"]
mod comum;

use comum::{opcoes, passos, pos};
use game::{
    ActionMap, Checkpoint, Effect, Final, GameRules, Gatilho, Interacao, JogoNoMundo, Modelo,
    MovimentoSimples, Musica, Objetivo, Ondas, Permanencia, RegraMusica, Saida, Spawn,
    TipoInteracao, TipoSpawn, Volume,
};
use glam::{Vec2, Vec3};
use sim_core::Dim;
use world::{EntityKind, Scene, SceneEntity, World};

fn marcador(id: &str, pos: Vec3, tags: &[&str]) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Marcador {
            tipo: "objeto".into(),
            props: Default::default(),
        },
    )
    .at(pos)
    .with_tags(tags)
}

fn objetivo(id: &str, titulo: &str, deps: &[&str], concluir: &str) -> Objetivo {
    Objetivo {
        id: id.into(),
        titulo: titulo.into(),
        descricao: String::new(),
        depende_de: deps.iter().map(|d| d.to_string()).collect(),
        opcional: false,
        oculto: false,
        concluir: Some(concluir.into()),
        falhar: None,
        ao_ativar: vec![],
        ao_concluir: vec![],
        ao_falhar: vec![],
    }
}

fn cena() -> Scene<GameRules> {
    let mut c: Scene<GameRules> = Scene::new("Plataforma 2D", Dim::D2);
    c.seed = 21;
    c.entidades = vec![
        marcador("player", Vec3::new(0.0, 1.0, 0.0), &["jogador"]),
        marcador("moeda_modelo", Vec3::ZERO, &["coletavel"]),
    ];
    let g = &mut c.game;
    g.jogador = Some("player".into());
    g.escondidas = vec!["moeda_modelo".into()];
    g.movimento.push(MovimentoSimples {
        id: String::new(),
        entidade: Some("player".into()),
        tag: None,
        velocidade: 5.0,
        acao: "andar".into(),
        correr: "correr".into(),
        fator_corrida: 1.8,
    });
    g.spawns.push(Spawn {
        id: "moedas".into(),
        tipo: TipoSpawn::Objeto,
        modelo: Modelo::Entidade {
            id: "moeda_modelo".into(),
        },
        ponto: Vec3::new(4.0, 1.0, 9.0),
        guinada_graus: 0.0,
        espalhar: 0.0,
        quantidade: 1,
        ondas: Some(Ondas {
            quantidade: 3,
            intervalo_s: 0.5,
            esperar_limpar: true,
        }),
        condicao: Some("inside('player', 'zona_moedas')".into()),
        atraso_s: 0.2,
        tags: vec!["moeda".into()],
        max_vivos: Some(1),
        ao_spawnar: vec![],
    });
    let mut zona = Gatilho::new(
        "zona_moedas",
        Volume::caixa(Vec3::new(4.0, 1.0, 50.0), Vec3::new(1.0, 1.0, 0.1)),
    );
    zona.ao_entrar = vec![Effect::Falar {
        falante: "@ator".into(),
        texto: "Moedas!".into(),
        ouvinte: String::new(),
        duracao_s: 0.5,
        audio: None,
    }];
    zona.ao_permanecer = Some(Permanencia {
        segundos: 1.0,
        repetir: false,
        efeitos: vec![Effect::Falar {
            falante: "@ator".into(),
            texto: "Ainda tem mais?".into(),
            ouvinte: String::new(),
            duracao_s: 0.5,
            audio: None,
        }],
    });
    g.gatilhos.push(zona);
    let mut bandeira = Gatilho::new(
        "bandeira",
        Volume::Capsula {
            a: Vec3::new(9.0, 0.0, -3.0),
            b: Vec3::new(9.0, 3.0, -3.0),
            raio: 0.6,
        },
    );
    bandeira.ao_entrar = vec![Effect::Evento {
        tipo: "bandeira.tocada".into(),
        origem: String::new(),
        alvo: "@ator".into(),
        dados: Default::default(),
    }];
    g.gatilhos.push(bandeira);
    g.checkpoints.push(Checkpoint {
        id: "cp_moedas".into(),
        nome: String::new(),
        volume: Volume::esfera(Vec3::new(4.0, 1.0, 0.0), 0.5),
        condicao: None,
        uma_vez: true,
        efeitos: vec![],
    });
    g.interacoes.push(Interacao {
        id: "pegar_moeda".into(),
        tipo: TipoInteracao::Pegar,
        rotulo: "Pegar moeda".into(),
        entidade: None,
        tag: Some("moeda".into()),
        alcance: 1.0,
        ator: Default::default(),
        condicao: None,
        efeitos: vec![
            Effect::DarItem {
                entidade: "@ator".into(),
                item: "moeda".into(),
                quantidade: 1,
            },
            Effect::Remover {
                entidade: "@alvo".into(),
            },
            Effect::Se {
                condicao: "quantity('@ator', 'moeda') >= 3".into(),
                entao: vec![Effect::Falar {
                    falante: "@ator".into(),
                    texto: "Peguei todas!".into(),
                    ouvinte: String::new(),
                    duracao_s: 0.5,
                    audio: None,
                }],
                senao: vec![Effect::Evento {
                    tipo: "moeda.pega".into(),
                    origem: String::new(),
                    alvo: "@ator".into(),
                    dados: Default::default(),
                }],
            },
        ],
        uma_vez: false,
        prioridade: 0,
    });
    g.objetivos = vec![
        objetivo("moedas", "Junte 3 moedas", &[], "has('player', 'moeda', 3)"),
        objetivo(
            "bandeira",
            "Toque a bandeira",
            &["moedas"],
            "inside('player', 'bandeira')",
        ),
    ];
    g.vitoria.push(Final {
        id: "fim".into(),
        titulo: "Fase concluída".into(),
        condicoes: vec!["objectives_done()".into()],
        qualquer: false,
        saida: Saida {
            tela: Some("vitoria_2d".into()),
            proxima: Some("cenas/fase2_2d.scene.ron".into()),
            ..Saida::default()
        },
    });
    g.derrota.push(Final {
        id: "queda".into(),
        titulo: "Caiu".into(),
        condicoes: vec!["pos('player').y < -5".into()],
        qualquer: false,
        saida: Saida::default(),
    });
    g.musica = Musica {
        padrao: "exploracao".into(),
        transicao_s: 1.0,
        regras: vec![RegraMusica {
            id: String::new(),
            estado: "coleta".into(),
            condicao: "count_alive('moeda') > 0".into(),
            prioridade: 1,
            entrar_apos_s: 0.0,
            sair_apos_s: 0.3,
        }],
    };
    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut w = World::from_scene(cena(), opcoes())?;
    let mapa = ActionMap::padrao();
    let mut log = Vec::new();
    let zona = w
        .game
        .gatilho("zona_moedas")
        .map(|g| g.volume.clone())
        .ok_or("sem zona")?;
    let p = Vec3::new(4.0, 1.0, 0.0);
    println!(
        "gatilho com centro em z=50 contém (4, 1, 0)? 2D: {} | 3D: {}",
        zona.contains(p, Dim::D2),
        zona.contains(p, Dim::D3)
    );

    let andar = |x: f32, y: f32| mapa.acao_para("player", "andar", 1.0, Vec2::new(x, y));
    println!("\n== anda para a direita até as moedas (x = 4) ==");
    comum::aplicar(&mut w, &[andar(1.0, 0.0)?]);
    passos(&mut w, 48, &mut log, true);
    comum::aplicar(&mut w, &[andar(0.0, 0.0)?]);
    passos(&mut w, 2, &mut log, true);
    println!("  jogador em {}", pos(&w, "player"));

    println!("\n== pega as moedas que vão aparecendo (ação 'interagir') ==");
    for _ in 0..3 {
        let mut n = 0;
        while w.interactions_for("player").iter().all(|v| !v.disponivel) && n < 200 {
            passos(&mut w, 1, &mut log, true);
            n += 1;
        }
        comum::aplicar(
            &mut w,
            &[mapa.acao_para("player", "interagir", 1.0, Vec2::ZERO)?],
        );
        passos(&mut w, 1, &mut log, true);
    }
    println!(
        "  moedas no inventário: {}",
        w.inventory("player")
            .iter()
            .filter(|p| p.item == "moeda")
            .map(|p| p.quantidade)
            .sum::<u32>()
    );

    println!("\n== segue até a bandeira (cápsula plana em x = 9) ==");
    comum::aplicar(&mut w, &[andar(1.0, 0.0)?]);
    passos(&mut w, 60, &mut log, true);
    comum::aplicar(&mut w, &[andar(0.0, 0.0)?]);
    passos(&mut w, 2, &mut log, true);

    println!("\n== resultado ==");
    println!("  jogador em {} (z fixo no plano)", pos(&w, "player"));
    println!("  resultado: {:?}", w.outcome());
    for o in w.objectives() {
        println!("  objetivo {:<10} {}", o.id, o.status.as_str());
    }
    println!(
        "  moedas criadas: {}; checkpoints: {:?}; música: {}",
        log.iter().filter(|e| e.tipo == "entity.spawned").count(),
        w.game_runtime().map(|r| r
            .checkpoints()
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>()),
        w.music_state()
    );
    Ok(())
}
