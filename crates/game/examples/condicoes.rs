//! Linguagem de condições: avalia uma lista de expressões sobre um mundo com entidades,
//! água num tanque, pedras quentes num forno, inventário, objetivo e máquina de estados; mostra
//! os erros posicionados (sintaxe, nomes, aridade, tipos e erros de avaliação), a forma
//! canônica e a tabela de funções.
//!
//! `cargo run -p game --example condicoes`

#[path = "comum/mod.rs"]
mod comum;

use comum::opcoes;
use game::cond::{self, FUNCOES};
use game::{Estado, GameRules, Gatilho, JogoNoMundo, Maquina, Objetivo, Pilha, Transicao, Volume};
use glam::Vec3;
use sim_core::{Aabb, Dim};
use world::{EntityKind, Scene, SceneEntity, Value, World};

fn marcador(id: &str, pos: Vec3, tags: &[&str], props: &[(&str, Value)]) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Marcador {
            tipo: "personagem".into(),
            props: props
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        },
    )
    .at(pos)
    .with_tags(tags)
}

fn gerador(id: &str, tipo: &str, pos: Vec3, params: Vec<(&str, Value)>) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params: Value::map_from(params),
        },
    )
    .at(pos)
}

fn cena() -> Scene<GameRules> {
    let mut c: Scene<GameRules> = Scene::new("Condições", Dim::D3);
    c.seed = 5;
    c.sim.substeps = 4;
    c.sim.thermal = true;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)));
    let parede = |id: &str, p: Vec3, m: Vec3| {
        gerador(
            id,
            "caixa_estatica",
            p,
            vec![("meia", Value::Vec3(m)), ("material", "pedra".into())],
        )
    };
    c.entidades = vec![
        gerador(
            "chao",
            "plano",
            Vec3::ZERO,
            vec![("material", "terra".into())],
        ),
        marcador(
            "player",
            Vec3::new(0.0, 1.0, -4.5),
            &["jogador"],
            &[("vida", Value::Float(80.0))],
        ),
        marcador("npc1", Vec3::new(2.0, 1.0, 0.0), &["npc"], &[]),
        marcador("lobo", Vec3::new(-3.0, 1.0, 0.0), &["inimigo"], &[]),
        marcador("lobo2", Vec3::new(-4.0, 1.0, 1.0), &["inimigo"], &[]),
        marcador("porta", Vec3::new(0.0, 1.0, -6.0), &[], &[]),
        SceneEntity::new(
            "zona_m",
            EntityKind::Marcador {
                tipo: "gatilho".into(),
                props: [("raio".to_string(), Value::Float(2.0))]
                    .into_iter()
                    .collect(),
            },
        )
        .at(Vec3::new(0.0, 1.0, -5.0)),
        gerador(
            "tanque",
            "bloco",
            Vec3::new(5.0, 0.35, 5.0),
            vec![
                ("material", "agua".into()),
                ("fase", "liquido".into()),
                ("tamanho", Value::Vec3(Vec3::new(1.0, 0.6, 1.0))),
                ("raio", Value::Float(0.1)),
                ("umidade", Value::Float(1.0)),
            ],
        ),
        parede("tq_n", Vec3::new(5.0, 0.5, 4.4), Vec3::new(0.7, 0.5, 0.1)),
        parede("tq_s", Vec3::new(5.0, 0.5, 5.6), Vec3::new(0.7, 0.5, 0.1)),
        parede("tq_l", Vec3::new(5.6, 0.5, 5.0), Vec3::new(0.1, 0.5, 0.7)),
        parede("tq_o", Vec3::new(4.4, 0.5, 5.0), Vec3::new(0.1, 0.5, 0.7)),
        gerador(
            "forno",
            "bloco",
            Vec3::new(-5.0, 0.15, 5.0),
            vec![
                ("material", "pedra".into()),
                ("tamanho", Value::Vec3(Vec3::new(1.0, 0.2, 1.0))),
                ("raio", Value::Float(0.1)),
                ("temperatura", Value::Float(500.0)),
            ],
        ),
    ];
    c.variaveis = [
        ("chaves".to_string(), Value::Int(2)),
        ("nome".to_string(), Value::from("Ana")),
    ]
    .into_iter()
    .collect();
    let g = &mut c.game;
    g.jogador = Some("player".into());
    g.gatilhos.push(Gatilho::new(
        "zona",
        Volume::caixa(Vec3::new(0.0, 1.0, -5.0), Vec3::new(1.0, 1.0, 1.0)),
    ));
    g.inventarios.insert(
        "player".into(),
        vec![
            Pilha {
                item: "chave".into(),
                quantidade: 1,
            },
            Pilha {
                item: "moeda".into(),
                quantidade: 7,
            },
        ],
    );
    g.objetivos.push(Objetivo {
        id: "resgate".into(),
        titulo: "Resgate o npc1".into(),
        descricao: String::new(),
        depende_de: vec![],
        opcional: false,
        oculto: false,
        concluir: Some("distance('player', 'npc1') < 1".into()),
        falhar: None,
        ao_ativar: vec![],
        ao_concluir: vec![],
        ao_falhar: vec![],
    });
    g.maquinas.push(Maquina {
        id: "missao".into(),
        inicial: "inicio".into(),
        estados: vec![
            Estado {
                id: "inicio".into(),
                ao_entrar: vec![],
                ao_sair: vec![],
                transicoes: vec![Transicao {
                    para: "meio".into(),
                    condicao: None,
                    evento: None,
                    de: None,
                    apos_s: Some(0.25),
                    efeitos: vec![],
                }],
            },
            Estado {
                id: "meio".into(),
                ao_entrar: vec![],
                ao_sair: vec![],
                transicoes: vec![],
            },
        ],
    });
    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut w: World<GameRules> = World::from_scene(cena(), opcoes())?;
    w.step_n(30);
    if let Some(l) = w.entity_mut("lobo") {
        l.vivo = false;
    }
    w.step();
    println!(
        "mundo após {} passos ({:.2}s): {} partículas",
        w.sim.step_index,
        w.sim.time,
        w.sim.particles.alive_count()
    );

    let validas = [
        "alive(\"npc1\") and not dead(\"lobo\")",
        "dead('lobo') and count_alive('inimigo') == 1",
        "pos(\"player\").y > 0.5",
        "pos('player')",
        "distance(\"player\", \"porta\") < 2",
        "distance('player', vec(0, 1, -5))",
        "inside('player', 'zona') and inside('player', 'zona_m')",
        "var(\"chaves\") >= 2",
        "var('nome') + ' chegou'",
        "var('inexistente', 42) + 1",
        "has(\"player\", \"chave\") and has('player', 'moeda', 5)",
        "quantity('player', 'moeda') * 2",
        "material_in(\"agua\", \"tanque\") > 20",
        "material_in('agua', 'tanque')",
        "particles_in('agua', 'tanque')",
        "water_depth(\"tanque\") > 0.2",
        "water_depth('tanque')",
        "moisture_in('tanque')",
        "temperature_in(\"forno\") > 300",
        "temperature_in('forno')",
        "temperature_in('zona')",
        "burning_in('forno')",
        "health('player') > 50 and health('npc1') == 100",
        "time() > 0.5 and step() >= 30",
        "objective(\"resgate\") == \"active\"",
        "objectives_done()",
        "state('missao')",
        "random() < 0.5",
        "random()",
        "occupants('zona')",
        "hour()",
        "max(abs(-3), sqrt(16)) + floor(2.7) % 2",
        "not (1 + 2 * 3 == 9) and 7 / 2 == 3.5",
    ];
    println!("\n== expressões válidas ==");
    for e in validas {
        match w.evaluate(e) {
            Ok(v) => println!("  {e:<62} → {v}"),
            Err(err) => println!("  {e:<62} → ERRO {err}"),
        }
    }

    let invalidas = [
        "alve(\"npc1\")",
        "var(\"chaves\") = 2",
        "pos(\"player\").w > 1",
        "distance(\"player\")",
        "has(\"player\", 3)",
        "time() > \"tarde\"",
        "(var(\"x\") > 1",
        "1 < 2 < 3",
        "chaves >= 2",
        "alive(\"npc1\") and",
        "\"texto sem fim",
        "pos(\"fantasma\").y > 0",
        "temperature_in(\"lugar_nenhum\")",
        "material_in('ouro', 'tanque')",
        "1 / 0",
        "alive('')",
    ];
    println!("\n== erros posicionados ==");
    for e in invalidas {
        match w.evaluate(e) {
            Ok(v) => println!("  {e} → {v} (esperado erro!)"),
            Err(err) => {
                println!(
                    "  ({}) coluna {}:",
                    if cond::check(e).is_err() {
                        "compilação"
                    } else {
                        "avaliação"
                    },
                    err.coluna
                );
                for linha in err.apontar().lines() {
                    println!("      {linha}");
                }
            }
        }
    }

    println!("\n== forma canônica ==");
    for e in [
        "a_b(1)",
        "not alive('x')==true or (1+2)*3>=var('n',0)",
        "-(1 - 2) - -3",
        "pos('p').x+pos('p').z<distance('p',vec(1,2,3))",
    ] {
        match cond::normalize(e) {
            Ok(n) => println!("  {e:<52} ⇒ {n}"),
            Err(err) => println!("  {e:<52} ⇒ erro: {err}"),
        }
    }

    println!("\n== funções ({}) ==", FUNCOES.len());
    for f in FUNCOES {
        println!("  {:<42} {:<8} {}", f.uso(), f.retorno.nome(), f.doc);
    }
    Ok(())
}
