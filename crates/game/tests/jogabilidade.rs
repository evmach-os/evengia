//! Regras de jogabilidade: combate, inimigos, sobrevivência, corrida, sensores, determinismo e
//! snapshot. Os mundos são pequenos, com marcadores, e não usam a extensão de navegação.

use game::{Elemento, GameOp, GameRules, GameRuntime, JogoNoMundo, comandos};
use glam::{Quat, Vec3};
use sim_core::{Collider, MaterialId, StaticCollider};
use world::{InputEvent, Scene, Value, ValueMap, World, WorldEvent, WorldOptions};

fn mundo(entidades: &str, jogo: &str) -> World<GameRules> {
    let texto = format!(
        "(version: 2, nome: \"teste\", dim: D3, seed: 7, entidades: [{entidades}], game: ({jogo}))"
    );
    let cena: Scene<GameRules> = Scene::from_ron_str(&texto, "teste").expect("cena de teste");
    let mut o = WorldOptions::default();
    o.extensoes.push(GameRuntime::boxed());
    World::from_scene(cena, o).expect("mundo de teste")
}

fn marcador(id: &str, tag: &str, x: f32, z: f32) -> String {
    format!(
        "(id: \"{id}\", tags: [\"{tag}\"], transform: (translation: ({x:?}, 0.0, {z:?})), \
         kind: Marcador(tipo: \"npc\", props: {{}})),"
    )
}

/// Avança `s` segundos e junta os eventos.
fn correr(w: &mut World<GameRules>, s: f32) -> Vec<WorldEvent> {
    let n = (s / w.sim.config.dt).ceil() as u32;
    (0..n).flat_map(|_| w.step().to_vec()).collect()
}

fn conta(ev: &[WorldEvent], tipo: &str) -> usize {
    ev.iter().filter(|e| e.tipo == tipo).count()
}

fn vida(w: &World<GameRules>, id: &str) -> f32 {
    w.game_runtime()
        .and_then(|j| j.combat_view(w, id))
        .map_or(-1.0, |v| v.vida)
}

fn atacar(w: &mut World<GameRules>, quem: &str, alvo: &str) {
    w.apply_input(&comandos::atacar(quem, alvo))
        .expect("ataque");
}

fn parede(w: &mut World<GameRules>, centro: Vec3, meia: Vec3) {
    w.sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center: centro,
            half: meia,
            rotation: Quat::IDENTITY,
        },
        material: MaterialId(0),
    });
}

const LUTA: &str = r#"
    jogador: Some("heroi"),
    armas: [
        (id: "espada", dano: 25.0, tipo_dano: "corte", empurrao: 0.0, cadencia_s: 0.5,
         modo: CorpoACorpo(alcance: 1.5, arco_graus: 90.0, preparo_s: 0.1, janela_s: 0.2)),
        (id: "pistola", dano: 20.0, tipo_dano: "bala", empurrao: 0.0, cadencia_s: 0.1,
         modo: Raio(alcance: 50.0), municao: Some((item: "bala", pente: 2, recarga_s: 0.5))),
        (id: "arco", dano: 30.0, empurrao: 0.0, cadencia_s: 0.2, modo: Projetil(projetil: "flecha")),
    ],
    projeteis: [(id: "flecha", velocidade: 20.0, gravidade: 0.0, vida_s: 2.0)],
    combatentes: [
        (id: "herois", entidade: Some("@jogador"), vida: 100.0, armas: ["espada", "pistola", "arco"]),
        (id: "alvos", tag: Some("alvo"), vida: 50.0, invulneravel_s: 0.3,
         resistencias: {"bala": 0.5}, saque: [(item: "moeda", quantidade: 3)]),
    ],
    inventarios: {"heroi": [(item: "bala", quantidade: 3)]},
    respawn: (ativo: false),
"#;

fn luta(extra: &str) -> World<GameRules> {
    let e = format!(
        "{}{}{extra}",
        marcador("heroi", "jogador", 0.0, 0.0),
        marcador("alvo", "alvo", 0.0, 1.5)
    );
    let mut w = mundo(&e, LUTA);
    w.step();
    w
}

#[test]
fn golpe_acerta_uma_vez_e_so_na_janela() {
    let mut w = luta("");
    atacar(&mut w, "heroi", "alvo");
    // antes do preparo ninguém é ferido
    let cedo = correr(&mut w, 0.06);
    assert_eq!(conta(&cedo, "combat.hit"), 0);
    let ev = correr(&mut w, 0.6);
    assert_eq!(conta(&ev, "combat.hit"), 1);
    assert_eq!(conta(&ev, "combat.toque"), 0);
    assert_eq!(vida(&w, "alvo"), 25.0);
    // o respingo sai para trás de quem levou: o evento diz por onde o golpe veio
    let (h, x) = (w.entity_position("heroi"), w.entity_position("alvo"));
    let para = (x.expect("alvo") - h.expect("heroi")).normalize();
    let d = ev
        .iter()
        .find(|e| e.tipo == "combat.hit")
        .and_then(|e| e.dados.get("direcao"))
        .and_then(Value::as_vec3)
        .expect("direcao");
    assert!(d.dot(para) > 0.9 && (d.length() - 1.0).abs() < 1e-3, "{d}");
}

#[test]
fn golpe_nao_acerta_atras_nem_atraves_de_parede() {
    let mut w = luta(&marcador("costas", "alvo", 0.0, -1.5));
    parede(&mut w, Vec3::new(0.0, 1.0, 0.75), Vec3::new(1.0, 2.0, 0.05));
    atacar(&mut w, "heroi", "alvo");
    let ev = correr(&mut w, 0.6);
    assert_eq!(conta(&ev, "combat.hit"), 0);
    assert_eq!(vida(&w, "costas"), 50.0);
    // a parede avisa uma vez, na face virada para quem golpeou
    let toques: Vec<_> = ev.iter().filter(|e| e.tipo == "combat.toque").collect();
    assert_eq!(toques.len(), 1);
    let ponto = toques[0].dados["ponto"].as_vec3().expect("ponto");
    assert!((ponto.z - 0.70).abs() < 0.03, "{ponto}");
}

#[test]
fn tiro_usa_resistencia_pente_e_recarga() {
    let mut w = luta("");
    w.apply_input(&comandos::equipar("heroi", "pistola"))
        .expect("equipar");
    atacar(&mut w, "heroi", "alvo");
    w.step();
    // 20 de dano com resistência 0,5
    assert_eq!(vida(&w, "alvo"), 40.0);
    correr(&mut w, 0.4);
    atacar(&mut w, "heroi", "alvo");
    correr(&mut w, 0.4);
    assert_eq!(vida(&w, "alvo"), 30.0);
    // pente vazio: recarrega sozinha com o que há na reserva
    atacar(&mut w, "heroi", "alvo");
    let ev = correr(&mut w, 1.0);
    assert_eq!(conta(&ev, "combat.dry"), 1);
    assert_eq!(conta(&ev, "combat.reloaded"), 1);
    let v = w
        .game_runtime()
        .and_then(|j| j.combat_view(&w, "heroi"))
        .expect("visão");
    assert_eq!((v.pente, v.reserva), (Some(2), Some(1)));
}

#[test]
fn invulneravel_depois_de_sofrer() {
    let mut w = luta("");
    w.apply_input(&comandos::equipar("heroi", "pistola"))
        .expect("equipar");
    atacar(&mut w, "heroi", "alvo");
    correr(&mut w, 0.12);
    atacar(&mut w, "heroi", "alvo");
    let ev = correr(&mut w, 0.05);
    assert_eq!(conta(&ev, "combat.blocked"), 1);
    assert_eq!(vida(&w, "alvo"), 40.0);
}

#[test]
fn projetil_viaja_acerta_e_o_morto_da_saque() {
    let mut w = luta(&marcador("longe", "alvo", 8.0, 0.0));
    w.apply_input(&comandos::equipar("heroi", "arco"))
        .expect("equipar");
    atacar(&mut w, "heroi", "longe");
    let ev = correr(&mut w, 0.1);
    assert_eq!(conta(&ev, "combat.hit"), 0, "a flecha ainda está no ar");
    correr(&mut w, 0.6);
    assert_eq!(vida(&w, "longe"), 20.0);
    atacar(&mut w, "heroi", "longe");
    let ev = correr(&mut w, 0.8);
    assert_eq!(conta(&ev, "entity.died"), 1);
    assert_eq!(
        w.game_runtime().expect("jogo").item_count("heroi", "moeda"),
        3
    );
}

#[test]
fn mesma_equipe_nao_se_fere() {
    let mut w = luta("");
    let ferir = game::Effect::Ferir {
        entidade: "@alvo".into(),
        quantidade: 10.0,
        tipo: "fisico".into(),
        autor: "@ator".into(),
    };
    let e = comandos::efeitos(std::slice::from_ref(&ferir), "alvo", "alvo").expect("json");
    w.apply_input(&e).expect("efeito");
    assert_eq!(vida(&w, "alvo"), 40.0, "ferir a si mesmo vale");
    let mut w = luta(&marcador("outro", "alvo", 5.0, 5.0));
    let e = comandos::efeitos(&[ferir], "outro", "alvo").expect("json");
    w.apply_input(&e).expect("efeito");
    assert_eq!(vida(&w, "alvo"), 50.0);
}

#[test]
fn explosao_cai_com_a_distancia() {
    let mut w = luta(&marcador("longe", "alvo", 3.5, 1.5));
    let e = comandos::efeitos(
        &[game::Effect::Explodir {
            entidade: String::new(),
            ponto: Vec3::new(0.0, 0.9, 1.5),
            explosao: game::ExplosaoDef {
                raio: 4.0,
                dano: 40.0,
                ..Default::default()
            },
        }],
        "",
        "",
    )
    .expect("json");
    w.apply_input(&e).expect("efeito");
    let (perto, longe) = (vida(&w, "alvo"), vida(&w, "longe"));
    assert!(
        perto < longe && longe < 50.0,
        "perto {perto}, longe {longe}"
    );
}

const CACA: &str = r#"
    jogador: Some("heroi"),
    armas: [(id: "garra", dano: 10.0, empurrao: 0.0, cadencia_s: 0.3, modo: CorpoACorpo(alcance: 1.2))],
    combatentes: [
        (id: "herois", entidade: Some("@jogador"), vida: 100.0),
        (id: "feras", tag: Some("fera"), vida: 40.0, armas: ["garra"]),
    ],
    inimigos: [(id: "feras", tag: Some("fera"), visao: 10.0, campo_graus: 120.0, reacao_s: 0.2,
                memoria_s: 1.0, grupo: "bando", aviso: 30.0)],
    respawn: (ativo: false),
"#;

#[test]
fn inimigo_ve_persegue_e_ataca() {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, 8.0),
        marcador("fera", "fera", 0.0, 0.0)
    );
    let mut w = mundo(&e, CACA);
    let ev = correr(&mut w, 6.0);
    assert!(conta(&ev, "enemy.alert") >= 1);
    assert!(conta(&ev, "combat.hit") >= 1);
    assert!(vida(&w, "heroi") < 100.0);
}

#[test]
fn inimigo_nao_ve_atraves_de_parede_nem_pelas_costas() {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, 6.0),
        marcador("fera", "fera", 0.0, 0.0)
    );
    let mut w = mundo(&e, CACA);
    parede(&mut w, Vec3::new(0.0, 2.0, 3.0), Vec3::new(8.0, 3.0, 0.2));
    assert_eq!(conta(&correr(&mut w, 2.0), "enemy.alert"), 0);
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, -6.0),
        marcador("fera", "fera", 0.0, 0.0)
    );
    let mut w = mundo(&e, CACA);
    assert_eq!(conta(&correr(&mut w, 2.0), "enemy.alert"), 0);
}

#[test]
fn grupo_avisa_quem_nao_viu() {
    let e = format!(
        "{}{}{}",
        marcador("heroi", "jogador", 0.0, 8.0),
        marcador("fera1", "fera", 0.0, 0.0),
        marcador("fera2", "fera", 0.0, 20.0)
    );
    let mut w = mundo(&e, CACA);
    let ev = correr(&mut w, 1.5);
    assert!(ev.iter().any(|e| e.tipo == "enemy.alert"
        && e.origem == "fera2"
        && e.dados.get("motivo").and_then(Value::as_str) == Some("grupo")));
}

fn guarda_checkpoint(w: &mut World<GameRules>) {
    w.apply_input(&comandos::checkpoint("cp"))
        .expect("checkpoint");
    correr(w, 0.1);
}

#[test]
fn volta_ao_checkpoint_devolve_a_hora_e_nao_o_tempo_da_partida() {
    let mut w = mundo(
        &marcador("heroi", "jogador", 0.0, 0.0),
        r#"jogador: Some("heroi"), variaveis: {"noites": 0},
           ciclo: (amanhecer: 6.0, anoitecer: 18.0, ao_anoitecer: [SomarVar(nome: "noites", delta: 1.0)])"#,
    );
    w.clock.hora_inicial = 15.0;
    correr(&mut w, 0.1);
    guarda_checkpoint(&mut w);
    let hora = w.clock.hour_of_day();
    w.clock.tempo_s += 4.0 * 3600.0;
    assert_eq!(conta(&correr(&mut w, 1.0), "day.sunset"), 1);
    let tempo = w.sim.time;
    w.apply_input(&comandos::respawn()).expect("volta");
    // a volta acontece no fim do passo: a noite não cai de novo no mesmo instante
    let ev = correr(&mut w, 1.0);
    assert_eq!((conta(&ev, "respawn"), conta(&ev, "day.sunset")), (1, 0));
    assert!((w.clock.hour_of_day() - hora).abs() < 0.1);
    assert!(w.sim.time > tempo);
    // e cai na hora dela
    w.clock.tempo_s += 4.0 * 3600.0;
    assert_eq!(conta(&correr(&mut w, 0.1), "day.sunset"), 1);
}

/// Herói que voltou ao checkpoint com a fera já em cima dele.
fn volta_com_fera(respiro: &str) -> World<GameRules> {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, 2.0),
        marcador("fera", "fera", 0.0, 0.0)
    );
    let regras = CACA
        .replace("vida: 100.0)", "vida: 100.0, armas: [\"garra\"])")
        .replace(
            "respawn: (ativo: false)",
            &format!("respawn: (ativo: true{respiro})"),
        );
    let mut w = mundo(&e, &regras);
    correr(&mut w, 0.5);
    guarda_checkpoint(&mut w);
    w.apply_input(&comandos::respawn()).expect("volta");
    let ev = correr(&mut w, 0.1);
    assert_eq!(conta(&ev, "respawn"), 1);
    w
}

fn feriu_o_heroi(ev: &[WorldEvent]) -> bool {
    ev.iter()
        .any(|e| e.tipo == "combat.hit" && e.alvo == "heroi")
}

#[test]
fn respiro_da_volta_segura_os_inimigos() {
    // sem o campo, como sempre foi
    assert!(feriu_o_heroi(&correr(&mut volta_com_fera(""), 2.5)));
    let mut w = volta_com_fera(", respiro_s: 3.0");
    assert!(!feriu_o_heroi(&correr(&mut w, 2.5)));
    assert!(feriu_o_heroi(&correr(&mut w, 6.0)), "o respiro acaba");
}

#[test]
fn atacar_encerra_o_respiro() {
    let mut w = volta_com_fera(", respiro_s: 60.0");
    assert!(!feriu_o_heroi(&correr(&mut w, 3.0)));
    atacar(&mut w, "heroi", "fera");
    assert!(feriu_o_heroi(&correr(&mut w, 6.0)));
}

const CHEFE: &str = r#"
    jogador: Some("heroi"),
    armas: [(id: "a", dano: 1.0), (id: "b", dano: 2.0)],
    combatentes: [(id: "chefe", entidade: Some("chefe"), vida: 100.0, armas: ["a"])],
    inimigos: [(id: "chefe", entidade: Some("chefe"),
                fases: [(vida_abaixo: 0.6, arma: Some("b")), (vida_abaixo: 0.3)])],
"#;

#[test]
fn chefe_troca_de_fase_uma_vez() {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 50.0, 50.0),
        marcador("chefe", "chefe", 0.0, 0.0)
    );
    let mut w = mundo(&e, CHEFE);
    correr(&mut w, 0.1);
    let fere = |w: &mut World<GameRules>, q: f32| {
        let f = game::Effect::Dano {
            entidade: "chefe".into(),
            quantidade: q,
        };
        let e = comandos::efeitos(&[f], "", "").expect("json");
        w.apply_input(&e).expect("efeito");
    };
    fere(&mut w, 50.0);
    assert_eq!(conta(&correr(&mut w, 0.5), "enemy.phase"), 1);
    assert_eq!(
        w.evaluate("weapon(\"chefe\")").expect("arma"),
        Value::Text("b".into())
    );
    fere(&mut w, 25.0);
    assert_eq!(conta(&correr(&mut w, 0.5), "enemy.phase"), 1);
    assert_eq!(conta(&correr(&mut w, 0.5), "enemy.phase"), 0);
}

const VIDA: &str = r#"
    jogador: Some("heroi"),
    combatentes: [(id: "herois", entidade: Some("@jogador"), vida: 100.0)],
    usos: [(item: "fruta", efeitos: [Repor(necessidade: "fome", quantidade: 30.0)])],
    receitas: [(id: "tocha", gasta: [(item: "madeira", quantidade: 2)],
                produz: [(item: "tocha", quantidade: 1)], tempo_s: 0.5)],
    lojas: [(id: "venda", ofertas: [(item: "fruta", compra: Some(5), venda: Some(2), estoque: Some(1))])],
    construcoes: [(id: "cerca", modelo: Entidade(id: "molde"), gasta: [(item: "madeira", quantidade: 1)],
                   grade: 1.0)],
    necessidades: [(id: "fome", maximo: 50.0, por_minuto: 600.0, dano: 20.0)],
    inventarios: {"heroi": [(item: "madeira", quantidade: 3), (item: "moeda", quantidade: 6)]},
    escondidas: ["molde"],
    respawn: (ativo: false),
"#;

fn sobrevivencia() -> World<GameRules> {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, 0.0),
        marcador("molde", "molde", 40.0, 0.0)
    );
    mundo(&e, VIDA)
}

#[test]
fn fabrica_compra_vende_e_constroi() {
    let mut w = sobrevivencia();
    let tem =
        |w: &World<GameRules>, i: &str| w.game_runtime().expect("jogo").item_count("heroi", i);
    w.apply_input(&comandos::fabricar("heroi", "tocha"))
        .expect("entrada");
    assert_eq!((tem(&w, "madeira"), tem(&w, "tocha")), (1, 0));
    correr(&mut w, 0.7);
    assert_eq!(tem(&w, "tocha"), 1);
    // a segunda compra falha: estoque 1
    for _ in 0..2 {
        w.apply_input(&comandos::comprar("heroi", "venda", "fruta", 1))
            .expect("entrada");
    }
    assert_eq!((tem(&w, "fruta"), tem(&w, "moeda")), (1, 1));
    w.apply_input(&comandos::construir(
        "heroi",
        "cerca",
        Some(Vec3::new(2.2, 0.0, 0.1)),
        0.0,
    ))
    .expect("entrada");
    let p = w.entity_position("cerca").expect("a cerca nasceu");
    assert_eq!((p.x, p.z), (2.0, 0.0));
    assert_eq!(tem(&w, "madeira"), 0);
}

#[test]
fn fome_cai_fere_e_a_comida_repoe() {
    let mut w = sobrevivencia();
    // 10 por segundo: zera em 5 s
    let ev = correr(&mut w, 6.0);
    assert_eq!(conta(&ev, "need.empty"), 1);
    assert!(vida(&w, "heroi") < 100.0);
    w.apply_input(&comandos::dar_item("heroi", "fruta", 1))
        .expect("entrada");
    w.apply_input(&comandos::usar_item("heroi", "fruta"))
        .expect("entrada");
    let n = w.game_runtime().expect("jogo").needs_view(&w, "heroi");
    assert!((n[0].valor - 30.0).abs() < 0.01);
}

const PISTA: &str = r#"
    jogador: Some("heroi"),
    corridas: [(id: "gp", voltas: 1, contagem_s: 0.5, pontos: [
        Esfera(centro: (0.0, 0.0, 0.0), raio: 1.0),
        Esfera(centro: (5.0, 0.0, 0.0), raio: 1.0),
        Esfera(centro: (5.0, 0.0, 5.0), raio: 1.0),
    ], corredores: ["heroi"], adversarios: [(entidade: "rival")])],
"#;

fn por(w: &mut World<GameRules>, id: &str, p: Vec3) {
    let mut t = w.entity(id).expect("entidade").transform;
    t.translation = p;
    w.move_entity(id, t).expect("mover");
    w.step();
}

#[test]
fn corrida_exige_os_pontos_em_ordem() {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 0.0, 0.0),
        marcador("rival", "rival", 0.0, 0.5)
    );
    let mut w = mundo(&e, PISTA);
    let ev = correr(&mut w, 0.7);
    assert_eq!(conta(&ev, "race.start"), 1);
    // pular o primeiro ponto não conta
    por(&mut w, "heroi", Vec3::new(5.0, 0.0, 5.0));
    por(&mut w, "heroi", Vec3::new(0.0, 0.0, 0.0));
    assert_eq!(
        w.evaluate("race_finished(\"heroi\", \"gp\")").expect("ok"),
        Value::Bool(false)
    );
    for p in [
        Vec3::new(5.0, 0.0, 0.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::ZERO,
    ] {
        por(&mut w, "heroi", p);
    }
    let v = w
        .game_runtime()
        .expect("jogo")
        .race_view(&w, "gp")
        .expect("corrida");
    assert_eq!(v.corredores[0].entidade, "heroi");
    assert!(v.corredores[0].chegada_s.is_some());
    assert!(v.corredores[1].chegada_s.is_none());
}

const PECAS: &str = r#"
    jogador: Some("heroi"),
    sensores: [(id: "balde", material: "agua", medida: Quantidade, minimo: Some(5.0),
                volume: Caixa(centro: (0.0, 0.0, 0.0), meia: (2.0, 2.0, 2.0)),
                ao_ativar: [Deslizar(entidade: "porta", ponto: (10.0, 3.0, 0.0), segundos: 0.5)])],
"#;

#[test]
fn sensor_de_agua_abre_a_porta() {
    let e = format!(
        "{}{}",
        marcador("heroi", "jogador", 30.0, 0.0),
        marcador("porta", "porta", 10.0, 0.0)
    );
    let mut w = mundo(&e, PECAS);
    parede(&mut w, Vec3::new(0.0, -1.0, 0.0), Vec3::new(5.0, 0.5, 5.0));
    assert_eq!(conta(&correr(&mut w, 0.2), "sensor.on"), 0);
    let agua = game::Effect::EmitirParticulas {
        material: "agua".into(),
        ponto: Vec3::ZERO,
        raio: 0.3,
        quantidade: 20,
        tamanho: 0.05,
        velocidade: Vec3::ZERO,
        temperatura: None,
    };
    let e = comandos::efeitos(&[agua], "", "").expect("json");
    w.apply_input(&e).expect("efeito");
    let ev = correr(&mut w, 0.8);
    assert_eq!(conta(&ev, "sensor.on"), 1);
    assert_eq!(conta(&ev, "slide.end"), 1);
    assert_eq!(w.entity_position("porta").expect("porta").y, 3.0);
}

#[test]
fn marcador_para_na_parede() {
    let jogo =
        r#"jogador: Some("heroi"), movimento: [(entidade: Some("@jogador"), velocidade: 5.0)]"#;
    let mut w = mundo(&marcador("heroi", "jogador", 0.0, 0.0), jogo);
    parede(&mut w, Vec3::new(3.0, 1.0, 0.0), Vec3::new(0.1, 3.0, 5.0));
    w.apply_input(&InputEvent::Acao {
        entidade: "heroi".into(),
        acao: "andar".into(),
        valor: 1.0,
        eixo: glam::Vec2::X,
        params: ValueMap::new(),
    })
    .expect("andar");
    correr(&mut w, 2.0);
    let x = w.entity_position("heroi").expect("posição").x;
    assert!(x > 1.5 && x < 2.9, "x = {x}");
}

/// Mesma cena e mesmas entradas dão o mesmo hash, também passando por um snapshot no meio (com
/// projétil no ar e recarga em andamento).
#[test]
fn deterministico_com_snapshot_no_meio() {
    let roteiro = |w: &mut World<GameRules>| {
        w.apply_input(&comandos::equipar("heroi", "arco"))
            .expect("equipar");
        atacar(w, "heroi", "longe");
        correr(w, 0.1);
    };
    let nova = || luta(&marcador("longe", "alvo", 12.0, 0.0));
    let (mut a, mut b) = (nova(), nova());
    roteiro(&mut a);
    roteiro(&mut b);
    assert_eq!(a.state_hash(), b.state_hash());
    let snap = b.snapshot("meio").expect("snapshot");
    correr(&mut b, 0.3);
    b.restore(&snap).expect("volta");
    correr(&mut a, 1.0);
    correr(&mut b, 1.0);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(vida(&a, "longe"), 20.0);
}

#[test]
fn operacoes_de_jogo_tem_inversa() {
    let mut r = GameRules::default();
    let arma = game::ArmaDef {
        id: "a".into(),
        ..Default::default()
    };
    let op = GameOp::Adicionar {
        elemento: Elemento::Arma(arma),
        indice: None,
    };
    let inv = op.apply(&mut r).expect("aplica");
    assert_eq!(r.armas.len(), 1);
    inv.apply(&mut r).expect("desfaz");
    assert_eq!(r, GameRules::default());
}

#[test]
fn validacao_acusa_arma_e_projetil_que_nao_existem() {
    let r = GameRules::from_ron_str(
        r#"(armas: [(id: "arco", modo: Projetil(projetil: "flecha"))],
            combatentes: [(id: "x", tag: Some("t"), armas: ["foice"])])"#,
    )
    .expect("regras");
    let p = game::rules::validate_rules(&r, None);
    assert!(p.iter().any(|x| x.mensagem.contains("'flecha'")));
    assert!(p.iter().any(|x| x.mensagem.contains("'foice'")));
}

/// Granular encharcado (marcado como fluido pelo solver) conta na profundidade como a água.
#[test]
fn lama_conta_como_liquido_na_regiao() {
    let mut w = mundo(&marcador("heroi", "jogador", 30.0, 0.0), PECAS_SEM_AGUA);
    let r = game::regiao::Regiao::Volume(game::Volume::caixa(Vec3::ZERO, Vec3::splat(2.0)));
    let terra = w.material_id("terra");
    let i = w.sim.spawn_particle(sim_core::ParticleDesc {
        radius: 0.1,
        ..sim_core::builders::particle_of(&w.sim, terra, sim_core::BodyId::NONE)
    });
    let fundo = |w: &World<GameRules>| {
        game::regiao::profundidade_liquido(w, &game::regiao::particulas_em(w, &r))
    };
    assert_eq!(fundo(&w), 0.0);
    w.sim.particles.flags[i as usize].insert(sim_core::ParticleFlags::FLUIDA);
    assert!(fundo(&w) > 0.1);
}

const PECAS_SEM_AGUA: &str = r#"jogador: Some("heroi")"#;

/// A análise da fase sabe que saque, receita e loja também dão itens.
#[test]
fn analise_conhece_os_itens_da_jogabilidade() {
    let r = GameRules::from_ron_str(
        r#"(jogador: Some("h"),
            combatentes: [(id: "c", tag: Some("c"), saque: [(item: "ferro", quantidade: 1)])],
            receitas: [(id: "r", gasta: [(item: "ferro", quantidade: 1)],
                        produz: [(item: "chave", quantidade: 1)])],
            vitoria: [(id: "v", condicoes: ["has(\"h\", \"chave\")"])],
            derrota: [(id: "d", condicoes: ["deaths() > 0"])])"#,
    )
    .expect("regras");
    assert!(game::analyze(&r).vitoria_alcancavel);
}

/// Quem segura o acelerador na contagem larga acelerando.
#[test]
fn acelerador_segurado_na_contagem_vale_na_largada() {
    let carro = "(id: \"heroi\", tags: [\"jogador\"], kind: Modelo((caminho: \"forma:caixa\", \
         veiculo: Some((rodas: [])))),),";
    let jogo = r#"jogador: Some("heroi"), corridas: [(id: "gp", voltas: 1, contagem_s: 0.3, pontos: [
        Esfera(centro: (0.0, 0.0, 0.0), raio: 1.0), Esfera(centro: (50.0, 0.0, 0.0), raio: 1.0)])]"#;
    let mut w = mundo(carro, jogo);
    w.apply_input(&InputEvent::action("heroi", "acelerar", 1.0))
        .expect("acelerar");
    let pedal = |w: &World<GameRules>| w.acoes["heroi"]["acelerar"].valor;
    correr(&mut w, 0.1);
    assert_eq!(pedal(&w), 0.0);
    correr(&mut w, 0.4);
    assert_eq!(pedal(&w), 1.0);
}

/// O botão da interface (evento `fabricar` do jogador) executa; a recusa vira evento.
#[test]
fn botao_da_interface_fabrica_e_avisa_quando_recusa() {
    let mut w = sobrevivencia();
    let botao = |receita: &str| InputEvent::Jogo {
        tipo: "fabricar".into(),
        origem: "heroi".into(),
        alvo: "interface".into(),
        dados: [("receita".to_string(), Value::Text(receita.into()))]
            .into_iter()
            .collect(),
    };
    w.apply_input(&botao("tocha")).expect("entrada");
    let ev = correr(&mut w, 0.7);
    assert_eq!(
        (conta(&ev, "craft.done"), conta(&ev, "game.refused")),
        (1, 0)
    );
    w.apply_input(&botao("tocha")).expect("entrada");
    assert_eq!(conta(&correr(&mut w, 0.1), "game.refused"), 1);
}

const DUELO: &str = r#"
    jogador: Some("heroi"),
    armas: [
        (id: "espada", dano: 20.0, empurrao: 0.0, cadencia_s: 0.2, folego: 30.0,
         modo: CorpoACorpo(alcance: 2.0, arco_graus: 360.0, preparo_s: 0.0, janela_s: 0.05)),
        (id: "rifle", dano: 10.0, empurrao: 0.0, cadencia_s: 0.1, cabeca: 3.0, modo: Raio(alcance: 50.0)),
    ],
    combatentes: [
        (id: "herois", entidade: Some("@jogador"), vida: 100.0, armas: ["espada", "rifle"],
         folego: Some((maximo: 100.0, volta: 50.0, espera_s: 0.5)),
         defesa: Some((corta: 0.5, arco_graus: 120.0, aparar_s: 0.1, abre_s: 1.0, folego: 10.0)),
         esquiva: Some((velocidade: 10.0, duracao_s: 0.2, invulneravel_s: 0.3, espera_s: 0.5, folego: 0.0))),
        (id: "alvos", tag: Some("alvo"), vida: 100.0, armas: ["espada"], resistencias: {"fogo": 2.0}),
    ],
    estados: [(id: "queimando", duracao_s: 1.0, dano: 10.0, tipo_dano: "fogo", velocidade: 0.5,
               ao_terminar: [DefinirVar(nome: "apagou", valor: true)])],
    itens: [(id: "moeda", empilha: 99)],
    coletaveis: [(id: "moedas", tag: "moeda", raio: 0.5, da: [(item: "moeda", quantidade: 2)], volta_s: 1.0)],
    respawn: (ativo: false),
"#;

fn duelo() -> World<GameRules> {
    let e = format!(
        "{}{}{}",
        marcador("heroi", "jogador", 0.0, 0.0),
        marcador("alvo", "alvo", 0.0, 1.5),
        marcador("moeda", "moeda", 0.0, -4.0)
    );
    let mut w = mundo(&e, DUELO);
    w.step();
    w
}

fn acao(w: &mut World<GameRules>, nome: &str, valor: f32) {
    w.apply_input(&InputEvent::action("heroi", nome, valor))
        .expect("ação");
}

#[test]
fn defesa_corta_de_frente_e_apara_no_instante_certo() {
    // golpe logo depois de erguer a guarda: aparado, e o atacante fica aberto
    let mut w = duelo();
    acao(&mut w, "defender", 1.0);
    atacar(&mut w, "alvo", "heroi");
    let ev = correr(&mut w, 0.1);
    assert_eq!(conta(&ev, "combat.parry"), 1);
    assert_eq!(vida(&w, "heroi"), 100.0);
    atacar(&mut w, "alvo", "heroi");
    assert_eq!(conta(&correr(&mut w, 0.3), "combat.attack"), 0);
    // guarda já firme: metade do dano
    let mut w = duelo();
    acao(&mut w, "defender", 1.0);
    correr(&mut w, 0.4);
    atacar(&mut w, "alvo", "heroi");
    let ev = correr(&mut w, 0.1);
    assert_eq!(conta(&ev, "combat.guard"), 1);
    assert_eq!(vida(&w, "heroi"), 90.0);
}

#[test]
fn folego_limita_os_ataques_e_volta() {
    let mut w = duelo();
    for _ in 0..4 {
        atacar(&mut w, "heroi", "alvo");
        correr(&mut w, 0.25);
    }
    // 30 por golpe: o quarto não sai
    assert_eq!(vida(&w, "alvo"), 40.0);
    correr(&mut w, 1.5);
    atacar(&mut w, "heroi", "alvo");
    correr(&mut w, 0.25);
    assert_eq!(vida(&w, "alvo"), 20.0);
}

#[test]
fn esquiva_desloca_e_deixa_invulneravel() {
    let mut w = duelo();
    let antes = w.entity_position("heroi").expect("herói").z;
    acao(&mut w, "esquivar", 1.0);
    atacar(&mut w, "alvo", "heroi");
    correr(&mut w, 0.25);
    assert_eq!(vida(&w, "heroi"), 100.0);
    let andou = (w.entity_position("heroi").expect("herói").z - antes).abs();
    assert!((1.4..2.6).contains(&andou), "andou {andou}");
}

#[test]
fn estado_fere_com_resistencia_e_termina() {
    let mut w = duelo();
    let e = comandos::efeitos(
        &[game::Effect::AplicarEstado {
            entidade: "alvo".into(),
            estado: "queimando".into(),
            segundos: None,
        }],
        "",
        "",
    )
    .expect("json");
    w.apply_input(&e).expect("efeito");
    let tem = |w: &World<GameRules>| {
        w.evaluate("prop(\"alvo\", \"estado_queimando\")")
            .expect("ok")
    };
    assert_eq!(tem(&w), Value::Bool(true));
    correr(&mut w, 1.2);
    assert_eq!(tem(&w), Value::Bool(false));
    // 10 por segundo durante 1 s, frágil a fogo
    let v = vida(&w, "alvo");
    assert!((79.0..81.0).contains(&v), "vida {v}");
    assert!(w.vars.get("apagou").is_some());
}

#[test]
fn tiro_na_cabeca_multiplica() {
    let mut w = duelo();
    w.apply_input(&comandos::equipar("heroi", "rifle"))
        .expect("equipar");
    let mira = |y: f32| {
        let mut p = ValueMap::new();
        p.insert("origem".into(), Value::Vec3(Vec3::new(0.0, y, 0.2)));
        p.insert("direcao".into(), Value::Vec3(Vec3::Z));
        InputEvent::Acao {
            entidade: "heroi".into(),
            acao: "atacar".into(),
            valor: 1.0,
            eixo: glam::Vec2::ZERO,
            params: p,
        }
    };
    w.apply_input(&mira(0.9)).expect("tiro");
    w.step();
    assert_eq!(vida(&w, "alvo"), 90.0);
    correr(&mut w, 0.2);
    w.apply_input(&mira(1.68)).expect("tiro");
    w.step();
    assert_eq!(vida(&w, "alvo"), 60.0);
}

#[test]
fn coletavel_da_o_item_some_e_volta() {
    let mut w = duelo();
    por(&mut w, "heroi", Vec3::new(0.0, 0.0, -3.7));
    let moedas =
        |w: &World<GameRules>| w.game_runtime().expect("jogo").item_count("heroi", "moeda");
    w.step();
    assert_eq!(moedas(&w), 2);
    assert!(w.entity("moeda").is_none());
    por(&mut w, "heroi", Vec3::ZERO);
    correr(&mut w, 1.3);
    assert!(w.entity("moeda").is_some());
}

#[test]
fn troca_de_calor_conserva_energia() {
    let regras = r#"trocas_calor: [(id: "ferve", volume: Caixa(centro: (0.0, 1.0, 0.0), meia: (2.0, 2.0, 2.0)),
        quentes: ["ferro"], frio: "pedra", coeficiente: 20000.0, alcance: 0.1)],"#;
    let entidades = r#"
        (id: "a", transform: (translation: (0.0, 1.0, 0.0)), kind: Gerador(tipo: "bloco", params: {"material": "ferro", "tamanho": (x: 0.2, y: 0.2, z: 0.2), "raio": 0.1, "temperatura": 400.0})),
        (id: "b", transform: (translation: (0.0, 1.21, 0.0)), kind: Gerador(tipo: "bloco", params: {"material": "pedra", "tamanho": (x: 0.2, y: 0.2, z: 0.2), "raio": 0.1, "temperatura": 20.0})),
    "#;
    let energia = |w: &World<GameRules>| -> f64 {
        let p = &w.sim.particles;
        p.alive()
            .map(|i| {
                let k = i as usize;
                let c = f64::from(w.sim.materials.get(p.material[k]).specific_heat);
                f64::from(p.mass(i)) * c * f64::from(p.temperature[k])
            })
            .sum()
    };
    let fria = |w: &World<GameRules>| {
        let m = w.material_id("pedra");
        let p = &w.sim.particles;
        p.alive()
            .find(|&i| p.material[i as usize] == m)
            .map(|i| p.temperature[i as usize])
            .expect("pedra")
    };
    // o ferro quente também perde calor para o ar: o mundo de controle, sem a regra, mede essa parte
    let passo = |regras: &str| {
        let mut w = mundo(entidades, regras);
        let (e0, t0) = (energia(&w), fria(&w));
        w.step();
        (energia(&w) - e0, fria(&w) - t0, e0)
    };
    let (sem, aqueceu_sem, _) = passo("");
    let (com, aqueceu_com, total) = passo(regras);
    assert!(
        aqueceu_com > aqueceu_sem + 0.1,
        "{aqueceu_sem} {aqueceu_com}"
    );
    let da_regra = (com - sem).abs() / total;
    assert!(
        da_regra < 1e-5,
        "a regra mudou a energia em {da_regra}; o mundo, em {}",
        sem / total
    );
}

#[test]
fn mesmo_aperto_por_dois_caminhos_interage_uma_vez() {
    let e = marcador("heroi", "jogador", 0.0, 0.0) + &marcador("sino", "sino", 0.5, 0.0);
    let regras = r#"jogador: Some("heroi"), variaveis: {"toques": 0},
        interacoes: [(id: "tocar", tipo: Usar, rotulo: "Tocar", entidade: Some("sino"), alcance: 2.0,
                      efeitos: [SomarVar(nome: "toques", delta: 1.0)])],"#;
    let mut w = mundo(&e, regras);
    w.step();
    let toques = |w: &World<GameRules>| w.evaluate("var(\"toques\")").expect("var").as_f32();
    // a tela manda o comando e a simulação recebe a mesma tecla
    w.apply_input(&comandos::interagir("heroi", "tocar", Some("sino")))
        .expect("comando");
    acao(&mut w, "interagir", 1.0);
    w.step();
    assert_eq!(toques(&w), Some(1.0));
    // no passo seguinte é outro aperto
    acao(&mut w, "interagir", 1.0);
    w.step();
    assert_eq!(toques(&w), Some(2.0));
}

#[test]
fn golpe_do_jogador_segue_o_corpo_e_nao_a_camera() {
    // a câmera aponta para -Z; o alvo está em +Z, para onde o herói andou
    let mut w = duelo();
    w.apply_input(&InputEvent::Acao {
        entidade: "heroi".into(),
        acao: "andar".into(),
        valor: 1.0,
        eixo: glam::Vec2::new(0.0, -1.0),
        params: ValueMap::new(),
    })
    .expect("andar");
    let mut p = ValueMap::new();
    p.insert("origem".into(), Value::Vec3(Vec3::new(0.0, 1.6, 4.0)));
    p.insert("direcao".into(), Value::Vec3(Vec3::NEG_Z));
    w.apply_input(&InputEvent::Acao {
        entidade: "heroi".into(),
        acao: "atacar".into(),
        valor: 1.0,
        eixo: glam::Vec2::ZERO,
        params: p,
    })
    .expect("golpe");
    let ev = correr(&mut w, 0.2);
    let dir = ev
        .iter()
        .find(|e| e.tipo == "combat.attack")
        .and_then(|e| e.dados.get("direcao").cloned());
    assert!(
        matches!(dir, Some(Value::Vec3(d)) if d.z > 0.9),
        "direção {dir:?}"
    );
    assert_eq!(vida(&w, "alvo"), 80.0);
}

/// Dois apertos antes do mesmo passo, os dois com a interação que a tela mostrava: a alavanca liga e desliga.
#[test]
fn dois_apertos_no_mesmo_passo_valem_dois() {
    let entidades = marcador("heroi", "jogador", 0.0, 0.0)
        + &marcador("alavanca", "coisa", 0.5, 0.0)
        + &marcador("vendedor", "coisa", 0.3, 0.0);
    let jogo = r#"
        jogador: Some("heroi"),
        interacoes: [
            (id: "ligar", entidade: Some("alavanca"), condicao: Some("var('puxadas') == 0"),
             efeitos: [DefinirVar(nome: "ligada", valor: true), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "desligar", entidade: Some("alavanca"), condicao: Some("var('ligada') == true"),
             efeitos: [DefinirVar(nome: "ligada", valor: false), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "comprar", entidade: Some("vendedor"), efeitos: [SomarVar(nome: "compras", delta: 1.0)]),
        ],
    "#;
    let apertar = |w: &mut World<GameRules>, da_tela: bool| {
        for valor in [1.0, 0.0] {
            let _ = w.apply_input(&InputEvent::Acao {
                entidade: "heroi".into(),
                acao: "interagir".into(),
                valor,
                eixo: glam::Vec2::ZERO,
                params: ValueMap::from([
                    ("interacao".to_string(), Value::Text("ligar".into())),
                    ("alvo".to_string(), Value::Text("alavanca".into())),
                    ("da_tela".to_string(), Value::Bool(da_tela)),
                ]),
            });
        }
    };
    let puxadas = |w: &World<GameRules>| w.vars.get("puxadas").and_then(Value::as_f64);
    let mut w = mundo(&entidades, jogo);
    correr(&mut w, 0.1);
    apertar(&mut w, true);
    apertar(&mut w, true);
    w.step();
    assert_eq!(puxadas(&w), Some(2.0));
    assert_eq!(w.vars.get("ligada"), Some(&Value::Bool(false)));
    // a alavanca não oferece mais nada: o aperto não passa para o vendedor ao lado
    apertar(&mut w, true);
    w.step();
    assert_eq!(puxadas(&w), Some(2.0));
    assert_eq!(w.vars.get("compras"), None);
    // quem pede uma interação exata (partida gravada, IA) só recebe essa
    let mut w = mundo(&entidades, jogo);
    correr(&mut w, 0.1);
    apertar(&mut w, false);
    apertar(&mut w, false);
    w.step();
    assert_eq!(puxadas(&w), Some(1.0));
}

#[test]
fn eco_da_tela_nao_engole_o_segundo_aperto_de_verdade() {
    let e = marcador("heroi", "jogador", 0.0, 0.0) + &marcador("sino", "sino", 0.5, 0.0);
    let regras = r#"jogador: Some("heroi"), variaveis: {"toques": 0},
        interacoes: [(id: "tocar", tipo: Usar, rotulo: "Tocar", entidade: Some("sino"), alcance: 2.0,
                      efeitos: [SomarVar(nome: "toques", delta: 1.0)])],"#;
    let mut w = mundo(&e, regras);
    w.step();
    // comando da tela, eco dele pela tecla, e mais um aperto antes do passo andar
    w.apply_input(&comandos::interagir("heroi", "tocar", Some("sino")))
        .expect("comando");
    acao(&mut w, "interagir", 1.0);
    acao(&mut w, "interagir", 1.0);
    w.step();
    assert_eq!(w.vars.get("toques").and_then(Value::as_f64), Some(2.0));
}

#[test]
fn morto_fica_no_chao_e_o_excesso_some_fora_da_vista() {
    let mut e = marcador("heroi", "jogador", 0.0, 0.0);
    for i in 0..5 {
        // atrás do herói, que olha para -Z
        e += &marcador(&format!("m{i}"), "alvo", 0.0, 4.0 + i as f32);
    }
    let regras = DUELO.replace(
        "(id: \"alvos\", tag: Some(\"alvo\"),",
        "(id: \"alvos\", tag: Some(\"alvo\"), corpo: (fica: Sempre, maximo: 3),",
    );
    let mut w = mundo(&e, &regras);
    w.step();
    w.apply_input(&InputEvent::Acao {
        entidade: "heroi".into(),
        acao: "andar".into(),
        valor: 1.0,
        eixo: glam::Vec2::new(0.0, 1.0),
        params: ValueMap::new(),
    })
    .expect("andar");
    let matar = |w: &mut World<GameRules>, id: &str| {
        let ef = comandos::efeitos(
            &[game::Effect::Ferir {
                entidade: id.into(),
                quantidade: 500.0,
                tipo: "corte".into(),
                autor: "heroi".into(),
            }],
            "",
            "",
        )
        .expect("json");
        w.apply_input(&ef).expect("efeito");
    };
    matar(&mut w, "m0");
    let ev = correr(&mut w, 0.1);
    let morte = ev
        .iter()
        .find(|e| e.tipo == "combat.death")
        .expect("evento");
    assert!(matches!(morte.dados.get("direcao"), Some(Value::Vec3(d)) if d.z > 0.9));
    for i in 1..5 {
        matar(&mut w, &format!("m{i}"));
        correr(&mut w, 0.1);
    }
    correr(&mut w, 0.5);
    let corpos: Vec<&str> = (0..5)
        .map(|i| ["m0", "m1", "m2", "m3", "m4"][i])
        .filter(|id| w.entity(id).is_some())
        .collect();
    assert_eq!(corpos, ["m2", "m3", "m4"], "os mais antigos somem");
}

#[test]
fn presa_foge_de_quem_ve_e_nao_ataca() {
    let e = marcador("heroi", "jogador", 0.0, 0.0) + &marcador("veado", "presa", 0.0, 5.0);
    let regras = r#"jogador: Some("heroi"),
        armas: [(id: "chifre", dano: 10.0, modo: CorpoACorpo(alcance: 1.0))],
        combatentes: [(id: "herois", entidade: Some("@jogador"), vida: 100.0),
                      (id: "presas", tag: Some("presa"), vida: 30.0, armas: ["chifre"])],
        inimigos: [(id: "veados", tag: Some("presa"), visao: 10.0, campo_graus: 360.0, reacao_s: 0.0, foge: true)],"#;
    let mut w = mundo(&e, regras);
    let ev = correr(&mut w, 4.0);
    assert_eq!(conta(&ev, "combat.attack"), 0);
    let d = w
        .entity_position("veado")
        .expect("veado")
        .distance(w.entity_position("heroi").expect("herói"));
    assert!(d > 8.0, "só se afastou até {d} m");
    assert_eq!(vida(&w, "heroi"), 100.0);
}

/// Do corpo no chão se pega o que ele traz; conversar e usar acabam com a morte.
#[test]
fn morto_so_oferece_o_que_se_pega_dele() {
    let e = marcador("heroi", "jogador", 0.0, 0.0) + &marcador("alvo", "alvo", 0.0, 1.5);
    let regras = format!(
        "{LUTA}{}",
        r#"
        interacoes: [
            (id: "revistar", tipo: Pegar, entidade: Some("alvo"), condicao: Some("dead('alvo')"),
             efeitos: [SomarVar(nome: "revistas", delta: 1.0)]),
            (id: "conversar", tipo: Falar, entidade: Some("alvo"), efeitos: [SomarVar(nome: "conversas", delta: 1.0)]),
        ],
    "#,
    );
    let mut w = mundo(&e, &regras);
    w.step();
    let pedir = |w: &mut World<GameRules>, id: &str| {
        let _ = w.apply_input(&comandos::interagir("heroi", id, Some("alvo")));
        w.step();
    };
    let var = |w: &World<GameRules>, v: &str| w.vars.get(v).and_then(Value::as_f64);
    pedir(&mut w, "revistar");
    pedir(&mut w, "conversar");
    assert_eq!(
        (var(&w, "revistas"), var(&w, "conversas")),
        (None, Some(1.0))
    );
    let ef = comandos::efeitos(
        &[game::Effect::Ferir {
            entidade: "alvo".into(),
            quantidade: 500.0,
            tipo: "corte".into(),
            autor: "heroi".into(),
        }],
        "",
        "",
    )
    .expect("json");
    w.apply_input(&ef).expect("efeito");
    correr(&mut w, 0.3);
    pedir(&mut w, "revistar");
    pedir(&mut w, "conversar");
    assert_eq!(
        (var(&w, "revistas"), var(&w, "conversas")),
        (Some(1.0), Some(1.0))
    );
}

/// Armas de mão dos modelos: nome, alcance e arco.
const DE_MAO: [(&str, f32, f32); 3] = [
    ("espada", 1.6, 110.0),
    ("lanca", 2.3, 70.0),
    ("facao", 1.2, 100.0),
];
/// Adversários: javali, pessoa e chefe (altura e raio).
const PORTES: [(&str, f32, f32); 3] = [
    ("javali", 0.7, 0.34),
    ("pessoa", 1.75, 0.3),
    ("chefe", 2.35, 0.42),
];

/// Herói na origem, com a arma, e adversários de um porte, cada um numa direção (graus a partir de +Z) e
/// encostado nele. Os dois lados usam a mesma arma.
fn encostados(arma: (&str, f32, f32), porte: (&str, f32, f32), graus: &[f32]) -> World<GameRules> {
    let mut e = marcador("heroi", "jogador", 0.0, 0.0);
    for (i, g) in graus.iter().enumerate() {
        let d = 0.3 + porte.2 + 0.01;
        let (x, z) = (d * g.to_radians().sin(), d * g.to_radians().cos());
        e += &marcador(&format!("a{i}"), "adversario", x, z);
    }
    let regras = format!(
        r#"jogador: Some("heroi"),
        armas: [(id: "arma", dano: 10.0, tipo_dano: "corte", empurrao: 0.0, cadencia_s: 0.8,
                 modo: CorpoACorpo(alcance: {:?}, arco_graus: {:?}, preparo_s: 0.1, janela_s: 0.2))],
        combatentes: [
            (id: "herois", entidade: Some("@jogador"), equipe: "a", vida: 100.0, armas: ["arma"], altura: 1.75, raio: 0.3),
            (id: "outros", tag: Some("adversario"), equipe: "b", vida: 100.0, armas: ["arma"], altura: {:?}, raio: {:?}),
        ],
        respawn: (ativo: false),"#,
        arma.1, arma.2, porte.1, porte.2
    );
    let mut w = mundo(&e, &regras);
    w.step();
    w
}

/// Golpe do jogador como sai do controle: o corpo virado para +Z e a câmera olhando para onde quiser.
fn golpe_do_controle(w: &mut World<GameRules>) -> Vec<WorldEvent> {
    let mut acao = |nome: &str, eixo, params| {
        w.apply_input(&InputEvent::Acao {
            entidade: "heroi".into(),
            acao: nome.into(),
            valor: 1.0,
            eixo,
            params,
        })
        .expect("ação");
    };
    acao("andar", glam::Vec2::new(0.0, -1.0), ValueMap::new());
    let camera = [
        ("origem".to_string(), Value::Vec3(Vec3::new(0.0, 1.6, -4.0))),
        ("direcao".to_string(), Value::Vec3(Vec3::Z)),
    ];
    acao("atacar", glam::Vec2::ZERO, camera.into_iter().collect());
    correr(w, 0.5)
}

/// Quem está encostado é acertado de qualquer lado, pelos dois lados da luta, com qualquer arma e tamanho. A mão
/// de quem bate já passou do centro dele, e mirar dali virava o golpe para o lado.
#[test]
fn golpe_acerta_quem_esta_encostado() {
    for arma in DE_MAO {
        for porte in PORTES {
            for graus in [0.0, 45.0, 90.0, -90.0, 135.0, 180.0] {
                let caso = format!("{} contra {} a {graus} graus", arma.0, porte.0);
                for (quem, alvo) in [("heroi", "a0"), ("a0", "heroi")] {
                    let mut w = encostados(arma, porte, &[graus]);
                    atacar(&mut w, quem, alvo);
                    let ev = correr(&mut w, 0.5);
                    assert_eq!(conta(&ev, "combat.hit"), 1, "{caso}: {quem} em {alvo}");
                }
            }
        }
    }
}

/// O golpe do controle pega quem está encostado na frente e dos lados, e nunca quem está atrás.
#[test]
fn golpe_do_jogador_nao_acerta_quem_esta_atras() {
    for arma in DE_MAO {
        for porte in PORTES {
            let caso = format!("{} contra {}", arma.0, porte.0);
            for graus in [0.0, 60.0, -90.0] {
                let mut w = encostados(arma, porte, &[graus]);
                let ev = golpe_do_controle(&mut w);
                assert_eq!(conta(&ev, "combat.hit"), 1, "{caso} a {graus} graus");
            }
            for atras in [130.0, 180.0, -150.0] {
                let mut w = encostados(arma, porte, &[atras]);
                let ev = golpe_do_controle(&mut w);
                assert_eq!(
                    conta(&ev, "combat.hit"),
                    0,
                    "{caso} a {atras} graus, sozinho"
                );
            }
            // um na frente e um nas costas: só o da frente, também quando o alvo é dito por nome
            for por_nome in [false, true] {
                let mut w = encostados(arma, porte, &[0.0, 180.0]);
                if por_nome {
                    atacar(&mut w, "heroi", "a0");
                    correr(&mut w, 0.5);
                } else {
                    golpe_do_controle(&mut w);
                }
                assert_eq!((vida(&w, "a0"), vida(&w, "a1")), (90.0, 100.0), "{caso}");
            }
        }
    }
}

/// Inimigo guiado pelas regras bate em quem encostou nele, venha de onde vier.
#[test]
fn inimigo_colado_acerta_o_jogador() {
    for porte in PORTES {
        for graus in [0.0_f32, 90.0, 180.0] {
            let d = 0.3 + porte.2 + 0.01;
            let (x, z) = (d * graus.to_radians().sin(), d * graus.to_radians().cos());
            let e = marcador("heroi", "jogador", 0.0, 0.0) + &marcador("fera", "fera", x, z);
            let regras = format!(
                r#"jogador: Some("heroi"),
                armas: [(id: "arma", dano: 10.0, empurrao: 0.0, cadencia_s: 0.8,
                         modo: CorpoACorpo(alcance: 1.2, arco_graus: 80.0, preparo_s: 0.3, janela_s: 0.15))],
                combatentes: [(id: "herois", entidade: Some("@jogador"), equipe: "a", vida: 100.0),
                              (id: "feras", tag: Some("fera"), equipe: "b", vida: 100.0, armas: ["arma"], altura: {:?}, raio: {:?})],
                inimigos: [(id: "feras", tag: Some("fera"), visao: 8.0, campo_graus: 360.0, reacao_s: 0.1)],
                respawn: (ativo: false),"#,
                porte.1, porte.2
            );
            let mut w = mundo(&e, &regras);
            let ev = correr(&mut w, 4.0);
            let (golpes, acertos) = (conta(&ev, "combat.attack"), conta(&ev, "combat.hit"));
            assert!(
                golpes >= 2 && acertos + 1 >= golpes,
                "{} a {graus} graus: {acertos} acertos em {golpes} golpes",
                porte.0
            );
        }
    }
}

/// O quadro diz que objeto está na mão: troca com a arma, some com a que não tem objeto, e quem só tem armas sem
/// objeto fica com o que o corpo traz.
#[test]
fn quadro_mostra_a_arma_da_mao() {
    let gente = |id: &str, tag: &str, x: f32| {
        format!(
            "(id: \"{id}\", tags: [\"{tag}\"], transform: (translation: ({x:?}, 0.0, 0.0)), \
             kind: Modelo((caminho: \"corpo.glb\", personagem: Some(())))),"
        )
    };
    let molde = "(id: \"molde\", transform: (translation: (0.0, -50.0, 0.0)), kind: Modelo((caminho: \"arma_fuzil.glb\"))),";
    let e = format!(
        "{}{}{molde}",
        gente("heroi", "jogador", 0.0),
        gente("urso", "bicho", 9.0)
    );
    let regras = r#"jogador: Some("heroi"),
        armas: [(id: "fuzil", modelo: Some(Entidade(id: "molde")), modo: Raio(alcance: 50.0)),
                (id: "punhos", modo: CorpoACorpo(alcance: 1.0)),
                (id: "garras", modo: CorpoACorpo(alcance: 1.0))],
        combatentes: [(id: "herois", entidade: Some("@jogador"), vida: 100.0, armas: ["fuzil", "punhos"]),
                      (id: "bichos", tag: Some("bicho"), vida: 50.0, armas: ["garras"])],
        respawn: (ativo: false),"#;
    let mut w = mundo(&e, regras);
    w.step();
    let na_mao = |w: &World<GameRules>, id: &str| {
        let q = world::QuadroMundo::de_mundo(w);
        let i = q.entidades.lista.iter().position(|e| e.id == id);
        let m = q.modelos.iter().find(|m| Some(m.entidade as usize) == i);
        m.expect("modelo").na_mao.clone()
    };
    let n = na_mao(&w, "heroi").expect("arma com objeto");
    assert_eq!(n.objeto.expect("objeto").caminho, "arma_fuzil.glb");
    assert!(n.de_tiro);
    assert_eq!(na_mao(&w, "urso"), None);
    w.apply_input(&InputEvent::action("heroi", "trocar_arma", 1.0))
        .expect("trocar");
    w.step();
    let n = na_mao(&w, "heroi").expect("mão vazia");
    assert!(n.objeto.is_none() && !n.de_tiro);
}
