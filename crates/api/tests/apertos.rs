//! Apertos rápidos e replay: o aperto grava o que a tela mostrava, e a repetição escolhe de novo a mesma ação.

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use world::{InputEvent, Value, ValueMap};

/// Passo de 100 ms; a alavanca liga e desliga, com um vendedor ao lado.
const CENA: &str = r#"(
    version: 2,
    nome: "Apertos",
    dim: D3,
    seed: 5,
    sim: (dt: 0.1, substeps: 4, gravity: (0.0, -9.81, 0.0), bounds: Some((min: (-8.0, -2.0, -8.0), max: (8.0, 8.0, 8.0)))),
    entidades: [
        (id: "heroi", tags: ["jogador"], kind: Marcador(tipo: "npc")),
        (id: "alavanca", transform: (translation: (0.8, 0.0, 0.0)), kind: Marcador(tipo: "alavanca")),
        (id: "vendedor", transform: (translation: (0.4, 0.0, 0.0)), kind: Marcador(tipo: "npc")),
    ],
    variaveis: {"ligada": false, "puxadas": 0, "compras": 0},
    game: (
        jogador: Some("heroi"),
        interacoes: [
            (id: "ligar", entidade: Some("alavanca"), condicao: Some("var('ligada') == false"),
             efeitos: [DefinirVar(nome: "ligada", valor: true), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "desligar", entidade: Some("alavanca"), condicao: Some("var('ligada') == true"),
             efeitos: [DefinirVar(nome: "ligada", valor: false), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "comprar", entidade: Some("vendedor"), efeitos: [SomarVar(nome: "compras", delta: 1.0)]),
        ],
    ),
)"#;

#[test]
fn replay_repete_o_segundo_aperto() {
    let inicio = std::time::Instant::now();
    let raiz = std::env::temp_dir().join(format!("evengia-apertos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&raiz);
    world::Project::create(&raiz, "Apertos").unwrap();
    std::fs::write(raiz.join("cenas/apertos.scene.ron"), CENA).unwrap();
    let mut cfg =
        EngineConfig::new(&raiz, EngineMode::Runtime).with_scene("cenas/apertos.scene.ron");
    cfg.scripts = ScriptHostMode::Off;
    cfg.tocando = Some(false);
    let h = EngineHandle::open(cfg).unwrap();
    let numero = |nome: &str| h.with(|e| e.var(nome).and_then(|v| v.as_f64()));
    h.with_mut(|e| e.start_replay_recording("apertos.evreplay"))
        .unwrap();
    h.with_mut(|e| e.step(3));
    // a tela mostrava "ligar" nos dois apertos, que caem no mesmo passo
    for valor in [1.0, 0.0, 1.0, 0.0] {
        h.queue_input(InputEvent::Acao {
            entidade: "heroi".into(),
            acao: "interagir".into(),
            valor,
            eixo: glam::Vec2::ZERO,
            params: ValueMap::from([
                ("interacao".to_string(), Value::Text("ligar".into())),
                ("alvo".to_string(), Value::Text("alavanca".into())),
                ("da_tela".to_string(), Value::Bool(true)),
            ]),
        });
    }
    h.with_mut(|e| e.step(10));
    let conferir = |quando: &str| {
        assert_eq!(numero("puxadas"), Some(2.0), "{quando}");
        assert_eq!(numero("compras"), Some(0.0), "{quando}");
        let ligada = h.with(|e| e.var("ligada"));
        assert_eq!(ligada, Some(Value::Bool(false)), "{quando}");
    };
    conferir("gravando");
    let hash = h.with(|e| e.state_hash());
    let r = h.with_mut(|e| e.stop_replay_recording()).unwrap();
    assert_eq!(r.hash_final, hash);
    let caminho = r.caminho.display().to_string();
    let volta = h.with_mut(|e| e.play_replay(&caminho)).unwrap().relatorio;
    assert!(volta.divergencia.is_none(), "{:?}", volta.divergencia);
    assert_eq!(volta.hash_final, hash);
    conferir("repetindo");
    // uma vez levou um minuto, sem se repetir em cem tentativas: se voltar, a engine diz onde parou
    let gasto = inicio.elapsed();
    assert!(gasto.as_secs() < 30, "{gasto:?}: {:#?}", h.paradas());
    h.shutdown();
    let _ = std::fs::remove_dir_all(&raiz);
}
