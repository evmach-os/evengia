//! Roteiro (linha do tempo) e máquina de estados de missão: uma cena no portão com faixas de
//! câmera (corte e transição suave), falas com áudio, animações com peso, expressões, evento,
//! variável e uma espera por condição com limite (a linha do tempo para até a condição valer
//! ou o limite passar). A máquina de estados da missão anda por evento (fim do roteiro), por
//! tempo no estado e por evento disparado pela API.
//!
//! `cargo run -p game --example roteiro`

#[path = "comum/mod.rs"]
mod comum;

use comum::{opcoes, passos};
use game::{
    AcaoRoteiro, Chave, Effect, Estado, Faixa, GameRules, JogoNoMundo, Maquina, Roteiro, Transicao,
};
use glam::Vec3;
use sim_core::Dim;
use world::{
    CameraDef, CameraMode, CameraTransition, EntityKind, Scene, SceneEntity, Value, World,
};

fn marcador(id: &str, pos: Vec3, tags: &[&str]) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Marcador {
            tipo: "personagem".into(),
            props: Default::default(),
        },
    )
    .at(pos)
    .with_tags(tags)
}

fn camera(id: &str, mode: CameraMode) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Camera(CameraDef {
            id: id.into(),
            name: id.into(),
            mode,
            fov_deg: 60.0,
            near: 0.05,
            far: 500.0,
        }),
    )
}

fn chave(t: f32, acao: AcaoRoteiro) -> Chave {
    Chave { t, acao }
}

fn cena() -> Scene<GameRules> {
    let mut c: Scene<GameRules> = Scene::new("Portão", Dim::D3);
    c.seed = 3;
    c.entidades = vec![
        marcador("player", Vec3::new(0.0, 1.0, 0.0), &["jogador"]),
        marcador("velho", Vec3::new(1.0, 1.0, -3.0), &["npc"]),
        marcador("guarda", Vec3::new(-1.0, 1.0, -4.0), &["npc"]),
        camera(
            "cam_geral",
            CameraMode::Free {
                position: Vec3::new(0.0, 8.0, 6.0),
                yaw: 0.0,
                pitch: -35.0,
            },
        ),
        camera(
            "cam_close",
            CameraMode::FixedLookAt {
                position: Vec3::new(2.0, 1.8, -1.5),
                target: "velho".into(),
            },
        ),
        camera(
            "cam_jogo",
            CameraMode::ThirdPerson {
                target: "player".into(),
                distance: 4.0,
                height: 1.8,
                min_distance: 1.0,
                spring: 8.0,
                yaw: 0.0,
                pitch: -15.0,
            },
        ),
    ];
    c.camera_ativa = Some("cam_jogo".into());
    let suave = |d: f32| CameraTransition::Smooth { duration_s: d };
    let roteiro = Roteiro {
        id: "conversa_portao".into(),
        nome: "Conversa no portão".into(),
        faixas: vec![
            Faixa {
                nome: "camera".into(),
                chaves: vec![
                    chave(
                        0.0,
                        AcaoRoteiro::Camera {
                            camera: "cam_geral".into(),
                            transicao: CameraTransition::Cut,
                        },
                    ),
                    chave(
                        2.0,
                        AcaoRoteiro::Camera {
                            camera: "cam_close".into(),
                            transicao: suave(1.0),
                        },
                    ),
                    chave(
                        6.0,
                        AcaoRoteiro::Camera {
                            camera: "cam_jogo".into(),
                            transicao: suave(0.5),
                        },
                    ),
                ],
            },
            Faixa {
                nome: "falas".into(),
                chaves: vec![
                    chave(
                        0.5,
                        AcaoRoteiro::Fala {
                            falante: "velho".into(),
                            texto: "O guarda não deixa ninguém passar.".into(),
                            duracao_s: 1.5,
                            audio: Some("audio/velho_02.ogg".into()),
                            ouvinte: "player".into(),
                        },
                    ),
                    chave(
                        2.5,
                        AcaoRoteiro::Fala {
                            falante: "guarda".into(),
                            texto: "Quem vem lá?".into(),
                            duracao_s: 1.0,
                            audio: Some("audio/guarda_01.ogg".into()),
                            ouvinte: String::new(),
                        },
                    ),
                    chave(
                        4.5,
                        AcaoRoteiro::Fala {
                            falante: "velho".into(),
                            texto: "Ele está comigo.".into(),
                            duracao_s: 1.0,
                            audio: None,
                            ouvinte: "guarda".into(),
                        },
                    ),
                ],
            },
            Faixa {
                nome: "anim".into(),
                chaves: vec![
                    chave(
                        0.5,
                        AcaoRoteiro::Animacao {
                            entidade: "velho".into(),
                            clipe: "apontar".into(),
                            peso: 1.0,
                            velocidade: 1.0,
                            repetir: false,
                        },
                    ),
                    chave(
                        2.5,
                        AcaoRoteiro::Animacao {
                            entidade: "guarda".into(),
                            clipe: "cruzar_bracos".into(),
                            peso: 0.7,
                            velocidade: 0.8,
                            repetir: true,
                        },
                    ),
                    chave(
                        2.5,
                        AcaoRoteiro::Expressao {
                            entidade: "guarda".into(),
                            expressao: "desconfiado".into(),
                            intensidade: 0.9,
                            duracao_s: 2.0,
                        },
                    ),
                ],
            },
            Faixa {
                nome: "logica".into(),
                chaves: vec![
                    chave(
                        3.0,
                        AcaoRoteiro::Esperar {
                            condicao: "var('ouvindo') == true".into(),
                            limite_s: Some(2.0),
                        },
                    ),
                    chave(
                        5.5,
                        AcaoRoteiro::Evento {
                            tipo: "portao.aberto".into(),
                            alvo: "portao".into(),
                            dados: Default::default(),
                        },
                    ),
                    chave(
                        5.9,
                        AcaoRoteiro::Variavel {
                            nome: "portao_aberto".into(),
                            valor: Value::Bool(true),
                        },
                    ),
                ],
            },
        ],
        duracao_s: Some(6.5),
        iniciar_quando: Some("time() > 0.1".into()),
        repetir: false,
        cinematica: true,
        ao_terminar: vec![Effect::MostrarTela {
            tela: "hud".into(),
            dados: Default::default(),
        }],
    };
    let maquina = Maquina {
        id: "missao_portao".into(),
        inicial: "chegada".into(),
        estados: vec![
            Estado {
                id: "chegada".into(),
                ao_entrar: vec![],
                ao_sair: vec![Effect::DefinirVar {
                    nome: "fase".into(),
                    valor: Value::from("depois_da_conversa"),
                }],
                transicoes: vec![Transicao {
                    para: "entrar".into(),
                    condicao: Some("var('portao_aberto') == true".into()),
                    evento: Some("script.end".into()),
                    de: Some("conversa_portao".into()),
                    apos_s: None,
                    efeitos: vec![],
                }],
            },
            Estado {
                id: "entrar".into(),
                ao_entrar: vec![
                    Effect::Falar {
                        falante: "guarda".into(),
                        texto: "Pode passar.".into(),
                        ouvinte: "player".into(),
                        duracao_s: 1.0,
                        audio: None,
                    },
                    Effect::Musica {
                        estado: Some("tranquila".into()),
                    },
                ],
                ao_sair: vec![],
                transicoes: vec![Transicao {
                    para: "dentro".into(),
                    condicao: None,
                    evento: None,
                    de: None,
                    apos_s: Some(3.0),
                    efeitos: vec![],
                }],
            },
            Estado {
                id: "dentro".into(),
                ao_entrar: vec![],
                ao_sair: vec![],
                transicoes: vec![Transicao {
                    para: "fuga".into(),
                    condicao: None,
                    evento: Some("alarme".into()),
                    de: None,
                    apos_s: None,
                    efeitos: vec![Effect::Animar {
                        entidade: "guarda".into(),
                        clipe: "correr".into(),
                        peso: 1.0,
                        velocidade: 1.5,
                        repetir: true,
                    }],
                }],
            },
            Estado {
                id: "fuga".into(),
                ao_entrar: vec![Effect::Musica {
                    estado: Some("perigo".into()),
                }],
                ao_sair: vec![],
                transicoes: vec![],
            },
        ],
    };
    c.game.jogador = Some("player".into());
    c.game.roteiros.push(roteiro);
    c.game.maquinas.push(maquina);
    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut w = World::from_scene(cena(), opcoes())?;
    let mut log = Vec::new();
    println!(
        "duração declarada do roteiro: {:.1}s; câmera ativa ao abrir: {:?}",
        w.game
            .roteiro("conversa_portao")
            .map_or(0.0, |r| r.duracao()),
        w.cameras.ativa
    );
    println!("\n== 12,5 s de jogo ==");
    passos(&mut w, 750, &mut log, true);
    println!("\n== o alarme toca (evento disparado pela API) ==");
    w.fire_event("alarme", "sirene", "", Default::default())?;
    passos(&mut w, 30, &mut log, true);

    let instante = |tipo: &str, campo: &str, valor: &str| {
        log.iter()
            .find(|e| e.tipo == tipo && e.dados.get(campo).and_then(Value::as_str) == Some(valor))
            .map_or(-1.0, |e| e.tempo_s)
    };
    println!("\n== resumo ==");
    println!(
        "  roteiro: início {:.2}s, fim {:.2}s (6,5 s declarados + 2 s de espera com limite)",
        instante("script.start", "roteiro", "conversa_portao"),
        instante("script.end", "roteiro", "conversa_portao")
    );
    println!(
        "  câmeras: cam_geral {:.2}s, cam_close {:.2}s, cam_jogo {:.2}s; ativa agora {:?}",
        instante("camera.switch", "camera", "cam_geral"),
        instante("camera.switch", "camera", "cam_close"),
        instante("camera.switch", "camera", "cam_jogo"),
        w.cameras.ativa
    );
    println!(
        "  falas: \"Quem vem lá?\" {:.2}s, \"Ele está comigo.\" {:.2}s (atrasada pela espera)",
        instante("dialog.line", "text", "Quem vem lá?"),
        instante("dialog.line", "text", "Ele está comigo.")
    );
    println!(
        "  máquina: entrar {:.2}s, dentro {:.2}s, fuga {:.2}s; estado atual {:?}",
        instante("fsm.state", "para", "entrar"),
        instante("fsm.state", "para", "dentro"),
        instante("fsm.state", "para", "fuga"),
        w.evaluate("state('missao_portao')")?
    );
    println!(
        "  variáveis: portao_aberto={} fase={}; música: {}",
        w.vars.get_bool("portao_aberto", false),
        w.vars.get_str("fase", "?"),
        w.music_state()
    );
    if let Some(a) = w.acoes.get("guarda").and_then(|m| m.get("animar")) {
        println!(
            "  ação 'animar' do guarda (o corpo segue): valor={} params={:?}",
            a.valor, a.params
        );
    }
    Ok(())
}
