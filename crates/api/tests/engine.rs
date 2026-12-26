//! Engine com a thread de simulação: leitura sem bloqueio, navegação determinística, governador,
//! arquivos e troca de projeto.

#[path = "../examples/comum/mod.rs"]
mod comum;

use api::engine::{GovernorConfig, RateGovernor, Ritmo};
use api::{EngineConfig, EngineHandle, EngineMode, NavExtension, QuadroJogo, ScriptHostMode};
use comum::ProjetoTemporario;
use glam::Vec3;
use std::time::{Duration, Instant};
use world::{Author, EdicaoArquivo, InputEvent, Value, ValueMap};

const CENA: &str = r#"(
    version: 1,
    nome: "teste",
    dim: D3,
    seed: 5,
    sim: (
        dt: 0.016666668, substeps: 4, iterations: 1, gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0, thermal: false,
        bounds: Some((min: (-16.0, -2.0, -16.0), max: (16.0, 8.0, 16.0))),
        plane_z: 0.0, impact_threshold: 0.5,
    ),
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (id: "bloco", transform: (translation: (4.0, 1.0, 0.0)),
         kind: Gerador(tipo: "bloco", params: {"material": "terra", "tamanho": (x: 1.0, y: 1.0, z: 1.0), "raio": 0.1})),
        (id: "guia", tags: ["jogador"], kind: Marcador(tipo: "spawn")),
    ],
)
"#;

fn config(p: &ProjetoTemporario) -> EngineConfig {
    std::fs::write(p.raiz().join("cenas/teste.scene.ron"), CENA).expect("cena");
    let mut c = EngineConfig::new(p.raiz(), EngineMode::Editor).with_scene("cenas/teste.scene.ron");
    c.scripts = ScriptHostMode::Off;
    c.recarga_a_quente = Some(false);
    c
}

fn abrir(nome: &str) -> (ProjetoTemporario, EngineHandle) {
    let p = ProjetoTemporario::novo(nome).expect("projeto");
    let h = EngineHandle::open(config(&p)).expect("engine");
    (p, h)
}

#[test]
fn ler_o_quadro_nao_espera_a_engine() {
    let (_p, h) = abrir("sem-bloqueio");
    let (tx, rx) = std::sync::mpsc::channel();
    let h2 = h.clone();
    // um passo de 400 ms: a trava fica presa o tempo todo
    let t = std::thread::spawn(move || {
        h2.with(|_| {
            tx.send(()).expect("avisar");
            std::thread::sleep(Duration::from_millis(400));
        })
    });
    rx.recv().expect("trava presa");
    let t0 = Instant::now();
    for _ in 0..1000 {
        let q = h.quadro();
        assert!(q.atual.entidade("bloco").is_some());
        assert!((0.0..=1.0).contains(&q.alpha()));
        assert_eq!(h.painel().cena.nome, "teste");
        let _ = h.rhythm_metrics();
    }
    assert!(h.try_with(|_| ()).is_none(), "a trava ainda está presa");
    assert!(t0.elapsed() < Duration::from_millis(300));
    t.join().expect("thread");
}

#[test]
fn quadro_acompanha_passos_edicoes_e_saltos() {
    let (_p, h) = abrir("acompanha");
    h.with_mut(|e| e.step(3));
    let q = h.quadro();
    assert_eq!(q.atual.passo, 3);
    assert_eq!(q.alpha(), 1.0, "pausada");
    let j = QuadroJogo::de(&q.atual).expect("jogo");
    assert_eq!(j.jogador.as_deref(), Some("guia"));
    h.with_mut(|e| e.set_var("moedas", Some(Value::Int(7))))
        .expect("variável");
    let q = h.quadro();
    let j = QuadroJogo::de(&q.atual).expect("jogo");
    assert_eq!(j.vars.get("moedas"), Some(&Value::Int(7)));
    h.with_mut(|e| e.rewind(2)).expect("voltar");
    let q = h.quadro();
    assert_eq!(q.atual.passo, 1);
    assert!(!q.interpolavel());
}

fn andar_ate(destino: Vec3) -> InputEvent {
    let mut params = ValueMap::new();
    params.insert("destino".into(), Value::Vec3(destino));
    InputEvent::Acao {
        entidade: "guia".into(),
        acao: "andar_ate".into(),
        valor: 1.0,
        eixo: glam::Vec2::ZERO,
        params,
    }
}

#[test]
fn navegacao_em_tarefa_da_o_mesmo_mundo() {
    let correr = |atrapalhar: bool| {
        let (_p, h) = abrir(if atrapalhar { "nav-lenta" } else { "nav" });
        let _ocupadas: Vec<_> = (0..if atrapalhar { 60 } else { 0 })
            .map(|_| world::Tarefa::nova(|| std::thread::sleep(Duration::from_millis(20))))
            .collect();
        h.with_mut(|e| {
            e.set_rhythm(Ritmo::Fixo(0.0)).expect("ritmo");
            e.apply_input(andar_ate(Vec3::new(8.0, 0.0, 0.0)))
                .expect("entrada");
            let mut hashes = Vec::new();
            for _ in 0..240 {
                e.step(1);
                hashes.push(e.state_hash());
            }
            let x = e.world().entity_position("guia").expect("guia").x;
            assert!(x > 4.0, "andou até x = {x}");
            hashes
        })
    };
    assert_eq!(correr(false), correr(true));
}

#[test]
fn snapshot_com_caminho_em_calculo_continua_igual() {
    let (_p, h) = abrir("nav-snapshot");
    h.with_mut(|e| {
        e.apply_input(andar_ate(Vec3::new(-8.0, 0.0, 6.0)))
            .expect("entrada");
        e.step(2);
        let agente = |e: &api::Engine| {
            e.world()
                .extension::<NavExtension>()
                .and_then(|n| n.agent("guia").cloned())
        };
        let s = e.snapshot("meio").expect("snapshot");
        e.step(20);
        let esperado = agente(e).and_then(|a| a.rota).map(|r| r.pontos);
        assert!(esperado.as_ref().is_some_and(|p| !p.is_empty()));
        e.restore_snapshot(&s).expect("restaurar");
        e.step(20);
        assert_eq!(agente(e).and_then(|a| a.rota).map(|r| r.pontos), esperado);
    });
}

/// Retomar um save ou um replay volta ao motor da gravação, qualquer que seja o escolhido ao abrir.
#[test]
fn save_e_replay_voltam_no_motor_gravado() {
    use sim_core::Motor;
    let (_p, h) = abrir("motor-gravado");
    h.with_mut(|e| {
        for (gravado, aberto) in [(Motor::Gpu, Motor::Cpu), (Motor::Cpu, Motor::Gpu)] {
            e.definir_motor(gravado);
            e.save_snapshot("motor").expect("salvar");
            e.definir_motor(aberto);
            e.load_snapshot("motor").expect("carregar");
            assert_eq!(e.world().sim.motor.motor, gravado);
        }
        e.start_replay_recording("motor").expect("gravar");
        e.step(5);
        e.stop_replay_recording().expect("parar");
        e.definir_motor(Motor::Gpu);
        let r = e.play_replay("motor").expect("tocar");
        assert!(r.relatorio.ok(), "{r:?}");
        assert_eq!(e.world().sim.motor.motor, Motor::Cpu);
    });
}

#[test]
fn governador_nao_desce_de_60_passos_sem_pedido() {
    let folgado = |g: &mut RateGovernor| {
        for _ in 0..120 {
            g.observe(1.0, 4);
        }
        g.target_ms(1.0, &|_| 4)
    };
    let mut g = RateGovernor::default();
    assert!((folgado(&mut g) - 1000.0 / 60.0).abs() < 1e-3);
    g.set_scene_dt(8.0);
    assert!((folgado(&mut g) - 8.0).abs() < 1e-3, "a cena pediu 8 ms");
}

#[test]
fn governador_reserva_o_tempo_do_quadro() {
    let alvo = |quadro_ms: f64| {
        let mut g = RateGovernor::new(GovernorConfig {
            quadro_ms,
            ..GovernorConfig::default()
        });
        for _ in 0..120 {
            g.observe(10.0, 4);
        }
        g.target_ms(1.0, &|_| 4)
    };
    assert!(alvo(0.0) < 17.0, "10 ms cabem em 16,7 com placa livre");
    assert!(alvo(9.0) > 17.0, "com quadro de 9 ms não cabem");
}

#[test]
fn arquivos_e_cena_no_mesmo_desfazer_pela_engine() {
    let (p, h) = abrir("arquivos");
    let arquivo = p.raiz().join("ui/teste.ui.ron");
    h.with_mut(|e| {
        e.iniciar_grupo("tela e bloco", Author::Claude);
        e.editar_arquivos(
            vec![EdicaoArquivo::escrever("ui/teste.ui.ron", "()")],
            Author::Claude,
            "",
        )
        .expect("arquivo");
        e.apply_ops(
            vec![world::SceneOp::RemoverEntidade { id: "bloco".into() }],
            Author::Claude,
            true,
        )
        .expect("cena");
        e.encerrar_grupo();
    });
    assert!(arquivo.is_file());
    assert!(h.quadro().atual.entidade("bloco").is_none());
    assert_eq!(h.painel().historico.len(), 1);
    h.with_mut(|e| e.undo()).expect("desfazer");
    assert!(!arquivo.exists());
    assert!(h.quadro().atual.entidade("bloco").is_some());
    let r = h.with_mut(|e| {
        e.editar_arquivos(
            vec![EdicaoArquivo::escrever("cenas/teste.scene.ron", "()")],
            Author::Claude,
            "",
        )
    });
    assert!(r.is_err(), "a cena aberta só muda por operações");
}

#[test]
fn criar_e_abrir_outro_projeto_na_mesma_sessao() {
    let (p, h) = abrir("troca");
    let novo = p.raiz().with_extension("novo");
    let _ = std::fs::remove_dir_all(&novo);
    let c = api::criar_projeto(&novo, "Outro", None).expect("criar");
    let sessao = h.quadro().atual.sessao;
    let info = h.abrir_projeto(&c.pasta, None, false, None).expect("abrir");
    assert_eq!(info.projeto, "Outro");
    assert_eq!(h.painel().projeto, "Outro");
    assert!(h.quadro().atual.sessao > sessao);
    assert!(
        api::criar_projeto(&novo, "Outro", None).is_err(),
        "pasta ocupada"
    );
    assert!(
        api::criar_projeto(&novo.join("x"), "X", Some("nao-existe")).is_err(),
        "modelo inexistente"
    );
    h.shutdown();
    let _ = std::fs::remove_dir_all(&novo);
}

#[test]
fn estado_do_jogo_so_troca_o_que_mudou() {
    use std::sync::Arc;
    let (_p, h) = abrir("jogo-arcs");
    h.with_mut(|e| e.step(11));
    let q = h.quadro();
    let a = QuadroJogo::de(&q.atual).expect("jogo");
    h.with_mut(|e| e.step(1));
    let q2 = h.quadro();
    let b = QuadroJogo::de(&q2.atual).expect("jogo");
    assert!(std::ptr::eq(a, b), "um passo sem novidade não refaz nada");
    h.with_mut(|e| e.set_var("x", Some(Value::Int(1))))
        .expect("variável");
    let q3 = h.quadro();
    let c = QuadroJogo::de(&q3.atual).expect("jogo");
    assert!(c.revisao > b.revisao);
    assert!(!Arc::ptr_eq(&b.vars, &c.vars));
    assert!(Arc::ptr_eq(&b.situacao, &c.situacao));
}

#[test]
fn comando_de_jogo_devolve_resultado_e_recusa() {
    let (_p, h) = abrir("comando");
    let comando = |tipo: &str| InputEvent::Jogo {
        tipo: tipo.into(),
        origem: "guia".into(),
        alvo: String::new(),
        dados: ValueMap::new(),
    };
    let r = h
        .with_mut(|e| e.comando_de_jogo(comando("jogo.comando_que_nao_existe")))
        .expect("chegou às regras");
    assert!(r.is_err(), "recusado: {r:?}");
    assert!(
        h.with_mut(|e| e.comando_de_jogo(comando("tick"))).is_err(),
        "só comandos do jogo"
    );
}

#[test]
fn corpo_articulado_nao_sobe_os_subpassos_da_cena() {
    use world::{EntityKind, SceneEntity, SceneOp};
    let (_p, h) = abrir("subpassos");
    h.with_mut(|e| {
        let cena = e.world().sim.config.substeps;
        let bicho = SceneEntity::new(
            "bicho",
            EntityKind::Corpo {
                def: Value::map_from([("especie", Value::from("quadrupede"))]),
                controlador: None,
            },
        )
        .at(Vec3::new(-4.0, 0.5, 0.0));
        e.apply_ops(
            vec![SceneOp::AdicionarEntidade {
                entidade: bicho,
                indice: None,
            }],
            Author::User,
            true,
        )
        .expect("corpo");
        e.step(2);
        let w = e.world();
        let corpo = w.entity("bicho").expect("bicho").corpo;
        assert_eq!(w.sim.config.substeps, cena);
        assert!(w.sim.subpassos_de(corpo).is_some_and(|n| n > cena));
    });
}

#[test]
fn ordens_repetidas_nao_deixam_o_agente_parado() {
    let (_p, h) = abrir("nav-repetida");
    h.with_mut(|e| {
        for k in 0..240 {
            // alvo que se move um pouco a cada passo
            let z = 0.01 * k as f32;
            e.apply_input(andar_ate(Vec3::new(8.0, 0.0, z)))
                .expect("entrada");
            e.step(1);
        }
        let x = e.world().entity_position("guia").expect("guia").x;
        assert!(x > 4.0, "andou até x = {x}");
    });
}

#[test]
fn condicoes_no_quadro_concordam_com_a_engine() {
    use api::Resposta;
    let (_p, h) = abrir("condicoes");
    h.with_mut(|e| {
        e.set_var("moedas", Some(Value::Int(7))).expect("variável");
        e.step(5);
    });
    for c in [
        "var(\"moedas\") >= 7 and alive(\"guia\")",
        "var(\"nada\", 3) + 1.5",
        "distance(\"guia\", \"bloco\") < 10",
        "pos(\"@jogador\").x",
        "exists(\"x\") or dead(\"x\")",
        "count_alive(\"jogador\")",
        "inside(\"bloco\", \"bloco\")",
        "particles_in(\"terra\", \"bloco\") > 10",
        "round(temperature_in(\"bloco\"))",
        "step() % 2",
        "hour()",
        "objectives_done()",
        "clamp(sqrt(16), 0, 3)",
        "\"a\" + 1",
        "daytime()",
    ] {
        let esperado = h.with(|e| e.evaluate(c)).expect(c);
        match (h.avaliar(c).expect(c), &esperado) {
            (Resposta::Valor(Value::Float(a)), Value::Float(b)) => {
                assert!((a - b).abs() < 1e-4, "{c}: {a} e {b}")
            }
            (r, e) => assert_eq!(r, Resposta::Valor(e.clone()), "{c}"),
        }
    }
    for c in [
        "pos(\"x\")",
        "1 / 0",
        "alive(",
        "objective(\"x\") == \"done\"",
    ] {
        assert!(h.avaliar(c).is_err(), "{c}");
        assert!(h.with(|e| e.evaluate(c)).is_err(), "{c}");
    }
}

#[test]
fn condicao_fora_do_quadro_e_desconhecida_e_nao_um_palpite() {
    let (_p, h) = abrir("desconhecido");
    let verdade = |c: &str| h.avaliar(c).expect(c).verdade();
    for c in [
        "random() < 2",
        "event(\"game.x\")",
        "water_depth(\"bloco\") > 0",
        "not event(\"x\")",
        "true and event(\"x\")",
        "event(\"x\") or false",
    ] {
        assert_eq!(verdade(c), None, "{c}");
    }
    assert_eq!(verdade("event(\"x\") and false"), Some(false));
    assert_eq!(verdade("event(\"x\") or true"), Some(true));
}

#[test]
fn avaliar_nao_espera_a_engine() {
    let (_p, h) = abrir("avaliar-livre");
    h.with(|_| {
        assert_eq!(
            h.avaliar("alive(\"guia\")").expect("condição").verdade(),
            Some(true)
        )
    });
}

#[test]
fn depuracao_parada_publica_quadro_novo() {
    use world::quadro::OpcoesDepuracao;
    let (_p, h) = abrir("depuracao");
    let antes = h.quadro().atual;
    assert!(antes.regioes.is_empty());
    h.depurar_quadro(OpcoesDepuracao {
        restricoes: false,
        regioes: true,
    });
    let t0 = Instant::now();
    while h.quadro().atual.numero == antes.numero && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let depois = h.quadro().atual;
    assert_eq!(depois.passo, antes.passo);
    assert!(!depois.regioes.is_empty());
}

#[test]
fn desfazer_devolve_as_copias_de_conflito() {
    let (p, h) = abrir("copias");
    h.with_mut(|e| {
        e.editar_arquivos(
            vec![EdicaoArquivo::escrever("nota.txt", "da engine")],
            Author::User,
            "nota",
        )
    })
    .expect("arquivo");
    std::fs::write(p.raiz().join("nota.txt"), "da pessoa").expect("escrever");
    let r = h.with_mut(|e| e.desfazer()).expect("desfazer");
    assert_eq!(r.descricao, "nota");
    assert_eq!(r.arquivos, ["nota.txt"]);
    assert_eq!(
        std::fs::read_to_string(&r.copias[0]).expect("cópia"),
        "da pessoa"
    );
    let r = h.with_mut(|e| e.refazer()).expect("refazer");
    assert!(r.copias.is_empty());
}

/// Um PNG 2×1: vermelho opaco e azul meio transparente.
struct Fixa;

impl api::FrameCapture for Fixa {
    fn capture(
        &self,
        _r: api::CaptureRequest,
        _w: &world::World<game::GameRules>,
    ) -> Result<api::Png, String> {
        let mut bytes = Vec::new();
        let mut e = png::Encoder::new(&mut bytes, 2, 1);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&[255, 0, 0, 255, 0, 0, 255, 128])
            .map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())?;
        Ok(api::Png {
            largura: 2,
            altura: 1,
            bytes,
        })
    }
}

#[test]
fn captura_bgra_padrao_decodifica_o_png() {
    let p = ProjetoTemporario::novo("bgra").expect("projeto");
    let h = EngineHandle::open(config(&p).with_capture(Box::new(Fixa))).expect("engine");
    let (l, a, b) = h
        .with(|e| e.capturar_bgra(Default::default()))
        .expect("captura");
    assert_eq!((l, a), (2, 1));
    assert_eq!(b, [0, 0, 255, 255, 255, 0, 0, 128]);
}

struct Tom;

impl api::AudioTap for Tom {
    fn read(&mut self, out: &mut Vec<f32>) -> (u32, u16) {
        out.extend([0.5, -0.5]);
        (48_000, 2)
    }
}

#[test]
fn audio_e_lido_sem_a_engine() {
    let p = ProjetoTemporario::novo("audio").expect("projeto");
    let h = EngineHandle::open(config(&p).with_audio(Box::new(Tom))).expect("engine");
    let mut v = Vec::new();
    h.with(|_| assert_eq!(h.ler_audio(&mut v), Some((48_000, 2))));
    assert_eq!(v, [0.5, -0.5]);
    h.definir_audio(None);
    assert_eq!(h.ler_audio(&mut v), None);
}

#[test]
fn andamento_desacelera_aos_poucos_e_volta() {
    use api::Andamento;
    const DT: f64 = 1.0 / 60.0;
    // motor de mentira: soma tempo devido no andamento atual e roda um passo quando há um inteiro
    let mut a = Andamento::default();
    let mut devido = DT;
    let mut rodar = |a: &mut Andamento, custo: f64, n: u32| {
        let (mut menor, mut salto) = (f64::INFINITY, 0.0f64);
        for _ in 0..n {
            let antes = a.fator();
            devido = devido - DT + custo * antes;
            a.passo(custo, DT, 1.0, devido);
            menor = menor.min(a.fator());
            salto = salto.max((a.fator() - antes).abs());
            // o limite de recuperação da engine
            devido = devido.clamp(DT, DT + 0.04);
        }
        (menor, salto, devido / DT)
    };
    assert_eq!(rodar(&mut a, 0.008, 300).0, 1.0, "cabe: tempo real");
    let (menor, salto, _) = rodar(&mut a, 0.125, 1);
    assert!(
        menor > 0.95 && salto < 0.05,
        "um tropeço não desacelera: {menor}"
    );
    rodar(&mut a, 0.008, 100);
    let (menor, salto, fila) = rodar(&mut a, 0.025, 300);
    assert!((0.5..0.7).contains(&menor), "{menor}");
    assert!(salto < 0.08, "mudança de {salto} num passo");
    assert!(fila < 3.3, "a fila não cresce: {fila}");
    let (_, salto, _) = rodar(&mut a, 0.008, 600);
    assert!(a.fator() > 0.99 && salto < 0.08, "{} {salto}", a.fator());
}

/// Roda o governador num relógio de mentira: `custo(t)` em ms. Devolve as trocas `(t, passo)`.
fn governar(
    g: &mut RateGovernor,
    mut dt: f32,
    ate_s: f64,
    custo: impl Fn(u32) -> f64,
) -> Vec<(f64, f32)> {
    let zero = Instant::now();
    let (mut t, mut k, mut trocas) = (0.0, 0, Vec::new());
    while t < ate_s {
        let c = custo(k);
        k += 1;
        g.observe(c, 4);
        t += (c / 1000.0).max(f64::from(dt) / 1000.0);
        if let Some(novo) = g.decide(zero + Duration::from_secs_f64(t), dt, 1.0, &|_| 4) {
            dt = novo;
            trocas.push((t, novo));
        }
    }
    trocas
}

#[test]
fn governador_ignora_picos_isolados() {
    let mut g = RateGovernor::default();
    g.set_scene_dt(1000.0 / 120.0);
    // 3,3 ms por passo e um pico de 125 ms a cada 40 passos
    let trocas = governar(&mut g, 1000.0 / 120.0, 30.0, |k| {
        if k % 40 == 39 { 125.0 } else { 3.3 }
    });
    assert!(trocas.is_empty(), "{trocas:?}");
}

#[test]
fn governador_sobe_pela_sequencia_e_volta_em_meio_segundo() {
    let mut g = RateGovernor::default();
    g.set_scene_dt(1000.0 / 120.0);
    g.set_player_alive(true);
    let caro = 300..420;
    let trocas = governar(&mut g, 1000.0 / 120.0, 30.0, |k| {
        if caro.contains(&k) { 60.0 } else { 3.3 }
    });
    let maior = trocas.iter().map(|t| t.1).fold(0.0, f32::max);
    assert!(maior > 20.0 && maior <= 1000.0 / 30.0 + 1e-3, "{trocas:?}");
    let (subiu, desceu) = (trocas[0].0, trocas.last().expect("trocas"));
    assert!((desceu.1 - 1000.0 / 120.0).abs() < 1e-3, "{trocas:?}");
    // 120 passos de 60 ms depois de subir, os que faltam para a mediana e 0,3 s de folga
    let fim_da_carga = 300.0 / 120.0 + 120.0 * 0.06;
    assert!(subiu < 300.0 / 120.0 + 12.5 * 0.06, "{trocas:?}");
    assert!(desceu.0 - fim_da_carga < 0.7, "{trocas:?}");
}

#[test]
fn projeto_escolhe_o_ritmo() {
    assert_eq!(Ritmo::de_texto("Cena"), Ok(Ritmo::Fixo(0.0)));
    assert_eq!(Ritmo::de_texto("Adaptativo"), Ok(Ritmo::Adaptativo));
    assert_eq!(Ritmo::de_texto("fixo: 20 ms"), Ok(Ritmo::Fixo(0.02)));
    assert!(Ritmo::de_texto("fixo:zero").is_err());
    let p = ProjetoTemporario::novo("ritmo").expect("projeto");
    let (mut pr, _) = world::Project::open(p.raiz()).expect("abrir");
    pr.manifesto
        .configuracoes
        .insert("ritmo".into(), Value::from("cena"));
    pr.save_manifest().expect("manifesto");
    let modo = |c: EngineConfig| {
        let h = EngineHandle::open(c).expect("engine");
        h.rhythm_metrics().modo
    };
    assert_eq!(modo(config(&p)), Ritmo::Fixo(0.0));
    let mut c = config(&p);
    c.ritmo = Some(Ritmo::Adaptativo);
    assert_eq!(modo(c), Ritmo::Adaptativo, "a linha de comando vence");
}

#[test]
fn trava_presa_por_1200_ms_nao_faz_saltar_e_diz_quem_foi() {
    use api::vigia::Causa;
    let p = ProjetoTemporario::novo("parada").expect("projeto");
    let mut c = config(&p);
    c.ritmo = Some(Ritmo::Fixo(1.0 / 120.0));
    let h = EngineHandle::open(c).expect("engine");
    h.with_mut(|e| {
        e.apply_input(andar_ate(Vec3::new(14.0, 0.0, 10.0)))
            .expect("entrada");
        e.play();
    });
    let presa = h.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1500));
        presa.with(|_| std::thread::sleep(Duration::from_millis(1200)));
    });
    let mut relogio = api::RelogioExibicao::new();
    let (inicio, mut antes) = (Instant::now(), None::<(Instant, f64, f32)>);
    let (mut pior, mut depois) = (0.0f64, 0.0f64);
    while inicio.elapsed() < Duration::from_millis(3800) {
        let agora = Instant::now();
        let par = h.quadro_na_tela(&mut relogio, None);
        let i = par.atual.entidades.indice("guia").expect("guia");
        let x = par.pose(i, par.alpha()).expect("pose").translation.x;
        let s = relogio.mostrado_s().expect("instante");
        if let Some((ha, sa, xa)) = antes {
            let anda = (agora - ha).as_secs_f64();
            assert!(x >= xa - 1e-4, "recuou de {xa} para {x}");
            // tempo de jogo mostrado além do que passou na tela
            if inicio.elapsed() > Duration::from_millis(500) {
                pior = pior.max((s - sa) - anda);
            }
            if inicio.elapsed() > Duration::from_millis(3000) {
                depois += s - sa;
            }
        }
        antes = Some((agora, s, x));
        std::thread::sleep(Duration::from_millis(16));
    }
    t.join().expect("thread");
    assert!(pior < 0.017, "saltou {pior} s de jogo num quadro");
    let paradas = h.paradas();
    // quanto anda depende do processador que sobra para o teste; parado é que não pode ficar
    assert!(depois > 0.1, "voltou a andar: {depois} s; {paradas:?}");
    let x = paradas
        .iter()
        .max_by(|a, b| a.atraso_ms.total_cmp(&b.atraso_ms))
        .expect("a parada foi registrada");
    assert!(x.atraso_ms > 1000.0, "{x}");
    assert!(
        matches!(&x.causa, Causa::Trava(q) if q.contains("trava_presa")),
        "{x}"
    );
}
