//! Personagens atravessam uma porta de 0,8 m: um grupo em fila, sem raspar nem entalar; quem é largo demais
//! nem tenta.

#[path = "../examples/comum/mod.rs"]
mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use comum::ProjetoTemporario;
use glam::Vec3;
use world::{InputEvent, Value, ValueMap};

const VAO: f32 = 0.8;

/// Corredor fechado com uma parede girada de `graus` e um vão de [`VAO`] no meio; `raios` = um personagem
/// por raio, do lado de cá.
fn abrir(graus: f32, raios: &[f32], extra: &str) -> (ProjetoTemporario, EngineHandle) {
    let (s, c) = graus.to_radians().sin_cos();
    let gira = |x: f32, z: f32| (c * x + s * z, -s * x + c * z);
    let q = (graus.to_radians() * 0.5).sin_cos();
    let mut e = String::from(
        r#"(id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),"#,
    );
    let meia = 0.5 * (5.0 - 0.5 * VAO);
    let x = 0.5 * VAO + meia;
    for (k, (px, pz, hx, hz)) in [
        (-x, 0.0, meia, 0.15),
        (x, 0.0, meia, 0.15),
        (-5.2, 0.0, 0.2, 6.0),
        (5.2, 0.0, 0.2, 6.0),
        (0.0, -6.0, 5.4, 0.2),
        (0.0, 6.0, 5.4, 0.2),
    ]
    .into_iter()
    .enumerate()
    {
        let (wx, wz) = gira(px, pz);
        e += &format!(
            r#"(id: "p{k}", transform: (translation: ({wx}, 1.5, {wz}), rotation: (0.0, {}, 0.0, {})),
             kind: Gerador(tipo: "caixa_estatica", params: {{"material": "pedra", "meia": (x: {hx}, y: 1.5, z: {hz})}})),"#,
            q.0, q.1
        );
    }
    for (k, r) in raios.iter().enumerate() {
        let (wx, wz) = gira((k % 3) as f32 * 0.9 - 0.9, -2.5 - (k / 3) as f32 * 1.4);
        e += &format!(
            r#"(id: "a{k}", transform: (translation: ({wx}, 0.05, {wz})),
             kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: {r}, velocidade: 3.0))))),"#
        );
    }
    e += extra;
    let cena = format!(
        r#"(version: 2, nome: "porta", dim: D3, seed: 1,
         sim: (dt: 0.016666668, substeps: 4, gravity: (0.0, -9.81, 0.0),
               bounds: Some((min: (-16.0, -2.0, -16.0), max: (16.0, 8.0, 16.0)))),
         entidades: [{e}])"#
    );
    // os testes rodam juntos, e o Windows demora a soltar a pasta de quem acabou: um nome por projeto
    static NUMERO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NUMERO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let p = ProjetoTemporario::novo(&format!("porta-{n}")).expect("projeto");
    std::fs::write(p.raiz().join("cenas/porta.scene.ron"), cena).expect("cena");
    let mut c = EngineConfig::new(p.raiz(), EngineMode::Editor).with_scene("cenas/porta.scene.ron");
    c.scripts = ScriptHostMode::Off;
    c.recarga_a_quente = Some(false);
    let h = EngineHandle::open(c).expect("engine");
    (p, h)
}

/// Manda todos para o outro lado e roda. Devolve em que passo cada um atravessou e a menor folga de
/// alguém à parede do vão.
fn atravessar(graus: f32, raios: &[f32], segundos: u32) -> (Vec<Option<u32>>, f32) {
    let (_p, h) = abrir(graus, raios, "");
    let (s, c) = graus.to_radians().sin_cos();
    // do mundo para o espaço da porta
    let local = |p: Vec3| (c * p.x - s * p.z, s * p.x + c * p.z);
    h.with_mut(|e| {
        e.step(30);
        for k in 0..raios.len() {
            let (x, z) = ((k % 3) as f32 * 1.0 - 1.0, 2.5 + (k / 3) as f32 * 1.2);
            let mut params = ValueMap::new();
            let destino = Vec3::new(c * x + s * z, 0.0, -s * x + c * z);
            params.insert("destino".into(), Value::Vec3(destino));
            e.apply_input(InputEvent::Acao {
                entidade: format!("a{k}"),
                acao: "andar_ate".into(),
                valor: 1.0,
                eixo: glam::Vec2::ZERO,
                params,
            })
            .expect("ação");
        }
        let mut passou = vec![None; raios.len()];
        let mut menor = f32::INFINITY;
        for passo in 0..segundos * 60 {
            e.step(1);
            for (k, r) in raios.iter().enumerate() {
                let p = e
                    .world()
                    .entity_position(&format!("a{k}"))
                    .expect("posição");
                let (x, z) = local(p);
                let (dx, dz) = (0.5 * VAO - x.abs(), (z.abs() - 0.15).max(0.0));
                menor = menor.min((dx.min(0.0).powi(2) + dz * dz).sqrt().max(dx) - r);
                if z > 0.6 {
                    passou[k].get_or_insert(passo);
                }
            }
        }
        // andou no chão: quem cai ou sobe passa por qualquer parede
        for k in 0..raios.len() {
            let p = e
                .world()
                .entity_position(&format!("a{k}"))
                .expect("posição");
            assert!(
                p.y.abs() < 0.3 && p.z.abs() < 8.0,
                "a{k} saiu do corredor: {p}"
            );
        }
        (passou, menor)
    })
}

#[test]
fn um_passa_em_qualquer_angulo() {
    for graus in [0.0, 20.0, 45.0, 70.0] {
        let (passou, folga) = atravessar(graus, &[0.3], 8);
        println!("{graus}°: passo {passou:?}, folga {folga:.3}");
        assert!(passou[0].is_some(), "{graus}°: ficou do lado de cá");
        assert!(folga > -0.03, "{graus}°: entrou {folga} m no batente");
    }
}

#[test]
fn cinco_passam_em_fila() {
    for graus in [0.0, 30.0] {
        let (passou, _) = atravessar(graus, &[0.3; 5], 25);
        println!("{graus}°: {passou:?}");
        assert!(passou.iter().all(Option::is_some), "{graus}°: {passou:?}");
    }
}

#[test]
fn largo_demais_nao_tenta() {
    let (passou, _) = atravessar(20.0, &[0.6], 6);
    assert_eq!(passou, [None]);
}

fn andar(e: &mut api::Engine, id: &str, x: f32, z: f32) {
    let mut params = ValueMap::new();
    params.insert("destino".into(), Value::Vec3(Vec3::new(x, 0.0, z)));
    e.apply_input(InputEvent::Acao {
        entidade: id.into(),
        acao: "andar_ate".into(),
        valor: 1.0,
        eixo: glam::Vec2::ZERO,
        params,
    })
    .expect("ação");
}

/// Roda `passos` e conta onde o personagem estava e o que a navegação disse.
fn acompanhar(e: &mut api::Engine, id: &str, passos: u32, o_que: &str) {
    for _ in 0..passos / 30 {
        e.step(30);
        let p = e.world().entity_position(id).expect("posição");
        println!("{o_que}: {:.2} {:.2} {:.2}", p.x, p.y, p.z);
    }
    for v in e.world().log.filter("nav.") {
        println!("  passo {}: {} {:?}", v.passo, v.tipo, v.dados);
    }
}

fn z_de(e: &api::Engine, id: &str) -> f32 {
    e.world().entity_position(id).expect("posição").z
}

#[test]
fn porta_que_abre_e_fecha() {
    // folha que tapa o vão; aberta, fica encostada na parede
    let folha = r#"(id: "folha", transform: (translation: (0.0, 1.0, 0.0), scale: (0.8, 2.0, 0.1)),
        kind: Modelo((caminho: "forma:caixa", fisica: Some((tipo: Cinematico))))),"#;
    let (_p, h) = abrir(0.0, &[0.3], folha);
    h.with_mut(|e| {
        let por = |e: &mut api::Engine, x: f32| {
            let mut t = e.world().entity("folha").expect("folha").transform;
            t.translation = Vec3::new(x, 1.0, if x == 0.0 { 0.0 } else { 0.25 });
            e.apply_input(api::ext::comando_mover("folha", &t))
                .expect("mover");
        };
        e.step(60);
        // fechada: não há caminho, e ninguém fica empurrando a porta
        andar(e, "a0", 0.0, 3.0);
        e.step(240);
        assert!(z_de(e, "a0") < -0.4, "atravessou a porta fechada");
        // abre: passa
        por(e, 0.9);
        e.step(60);
        andar(e, "a0", 0.0, 3.0);
        e.step(420);
        assert!(z_de(e, "a0") > 0.6, "não passou na porta aberta");
        // volta, e ela fecha no caminho: fica do lado de lá, sem travar
        andar(e, "a0", 0.0, -4.0);
        por(e, 0.0);
        acompanhar(e, "a0", 300, "fechando");
        // encostado nela: meia folha (0,05) mais o raio (0,3)
        assert!(z_de(e, "a0") > 0.32, "atravessou a folha fechada");
        por(e, 0.9);
        e.step(60);
        andar(e, "a0", 0.0, -3.0);
        acompanhar(e, "a0", 420, "reaberta");
        assert!(z_de(e, "a0") < -0.6, "travou depois de a porta reabrir");
    });
}

#[test]
fn sentidos_opostos_nao_travam_para_sempre() {
    let (_p, h) = abrir(0.0, &[0.3; 4], "");
    h.with_mut(|e| {
        e.step(30);
        // dois atravessam primeiro; depois os pares trocam de lado ao mesmo tempo
        andar(e, "a0", -1.0, 3.0);
        andar(e, "a1", 1.0, 3.0);
        e.step(900);
        assert!(z_de(e, "a0") > 0.6 && z_de(e, "a1") > 0.6);
        andar(e, "a0", -1.0, -4.0);
        andar(e, "a1", 1.0, -4.0);
        andar(e, "a2", -1.5, 4.0);
        andar(e, "a3", 1.5, 4.0);
        let mut faltam = 4;
        for passo in 0..60 * 60 {
            e.step(1);
            let (idos, vindos) = (["a0", "a1"], ["a2", "a3"]);
            faltam = idos.iter().filter(|a| z_de(e, a) > -0.6).count()
                + vindos.iter().filter(|a| z_de(e, a) < 0.6).count();
            if faltam == 0 {
                println!("todos trocaram de lado em {:.1} s", passo as f32 / 60.0);
                break;
            }
        }
        if faltam > 0 {
            for a in ["a0", "a1", "a2", "a3"] {
                acompanhar(e, a, 30, a);
            }
        }
        assert_eq!(faltam, 0, "alguém ficou preso");
    });
}

fn seguir(e: &mut api::Engine, id: &str, alvo: &str) {
    let mut params = ValueMap::new();
    params.insert("alvo".into(), Value::Text(alvo.into()));
    params.insert("seguir".into(), Value::Bool(true));
    e.apply_input(InputEvent::Acao {
        entidade: id.into(),
        acao: "andar_ate".into(),
        valor: 1.0,
        eixo: glam::Vec2::ZERO,
        params,
    })
    .expect("ação");
}

fn eventos(e: &api::Engine, tipo: &str, de: &str) -> Vec<u64> {
    e.world()
        .log
        .filter("nav.")
        .filter(|v| v.tipo == tipo && v.origem == de)
        .map(|v| v.passo)
        .collect()
}

#[test]
fn pedidos_curtos_sem_parar_nao_seguram_o_longo() {
    let (_p, h) = abrir(0.0, &[0.3; 5], "");
    h.with_mut(|e| {
        e.step(30);
        // quatro mudam de ideia a cada passo; o quinto quer atravessar
        andar(e, "a4", 0.0, 4.5);
        let comeco = e.world().sim.step_index;
        for k in 0..240 {
            for a in 0..4 {
                let x = a as f32 - 1.5 + 0.3 * (k % 3) as f32;
                andar(e, &format!("a{a}"), x, -4.0 - 0.2 * (k % 2) as f32);
            }
            e.step(1);
        }
        let saiu = eventos(e, "nav.started", "a4");
        assert!(
            saiu.first().is_some_and(|p| *p <= comeco + 60),
            "pedido no passo {comeco}, saiu em {saiu:?}"
        );
    });
}

#[test]
fn seguir_quem_esta_fechado_avisa_uma_vez_e_retoma() {
    let folha = r#"(id: "folha", transform: (translation: (0.0, 1.0, 0.0), scale: (0.8, 2.0, 0.1)),
        kind: Modelo((caminho: "forma:caixa", fisica: Some((tipo: Cinematico))))),
        (id: "alvo", transform: (translation: (0.0, 0.0, 4.0)), kind: Marcador(tipo: "alvo")),"#;
    let (_p, h) = abrir(0.0, &[0.3], folha);
    h.with_mut(|e| {
        e.step(60);
        // a mesma ordem repetida, como faz um script que persegue
        for _ in 0..60 {
            seguir(e, "a0", "alvo");
            e.step(20);
        }
        assert!(z_de(e, "a0") < -0.4, "atravessou a porta fechada");
        let falhas = eventos(e, "nav.unreachable", "a0");
        assert_eq!(falhas.len(), 1, "avisa uma vez só: {falhas:?}");
        let mut t = e.world().entity("folha").expect("folha").transform;
        t.translation = Vec3::new(0.9, 1.0, 0.25);
        e.apply_input(api::ext::comando_mover("folha", &t))
            .expect("mover");
        e.step(480);
        assert!(z_de(e, "a0") > 0.6, "não retomou quando a porta abriu");
    });
}

/// Onde o campo muda sem parar (água correndo) sai um caminho novo a cada poucos passos: quem segue não pode
/// voltar ao começo de cada um.
#[test]
fn caminho_novo_a_cada_passo_nao_atrasa_quem_segue() {
    let alvo = r#"(id: "alvo", transform: (translation: (4.0, 0.0, -4.5)), kind: Marcador(tipo: "alvo")),"#;
    let andou = |repete: bool| {
        let (_p, h) = abrir(0.0, &[0.3], alvo);
        h.with_mut(|e| {
            e.step(30);
            let de = e.world().entity_position("a0").expect("posição");
            seguir(e, "a0", "alvo");
            for _ in 0..60 {
                e.step(1);
                if repete {
                    seguir(e, "a0", "alvo");
                }
            }
            let ate = e.world().entity_position("a0").expect("posição");
            Vec3::new(ate.x - de.x, 0.0, ate.z - de.z).length()
        })
    };
    let (uma, muitas) = (andou(false), andou(true));
    println!("em 1 s: {uma:.2} m com um pedido, {muitas:.2} m com um por passo");
    assert!(uma > 1.5, "mal andou: {uma}");
    assert!(muitas > 0.85 * uma, "{muitas} m contra {uma} m");
}

/// Quem acompanha alguém e para no caminho dele abre passagem, e para de novo.
#[test]
fn quem_acompanha_sai_da_frente() {
    let (_p, h) = abrir(0.0, &[0.3, 0.3], "");
    h.with_mut(|e| {
        e.step(30);
        andar(e, "a0", -3.5, -5.0);
        e.step(120);
        seguir(e, "a1", "a0");
        e.step(120);
        let onde = |e: &api::Engine, id: &str| e.world().entity_position(id).expect("posição");
        let (a, b) = (onde(e, "a0"), onde(e, "a1"));
        // anda reto para cima dela, sem desviar
        let para = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize();
        let manda = |e: &mut api::Engine, acao: &str, eixo: glam::Vec2, params: ValueMap| {
            e.apply_input(InputEvent::Acao {
                entidade: "a0".into(),
                acao: acao.into(),
                valor: 1.0,
                eixo,
                params,
            })
            .expect("ação");
        };
        let mut olhar = ValueMap::new();
        olhar.insert("ponto".into(), Value::Vec3(b + Vec3::Y * 1.6));
        manda(e, "olhar", glam::Vec2::ZERO, olhar);
        manda(e, "mover", glam::Vec2::Y, ValueMap::new());
        e.step(90);
        let andou = (onde(e, "a0") - a).dot(para);
        manda(e, "mover", glam::Vec2::ZERO, ValueMap::new());
        e.step(60);
        let antes = onde(e, "a1");
        e.step(60);
        let depois = onde(e, "a1");
        println!("a0 andou {andou:.2} m de {a} rumo a {b}; a1 em {antes}, depois em {depois}");
        assert!(
            andou > 3.0,
            "ficou preso atrás de quem o acompanha: {andou} m"
        );
        assert!(depois.distance(antes) < 0.1, "não parou depois de sair");
    });
}

/// Sem piso seguro para onde sair, quem acompanha fica onde está: não cai da beira para dar passagem.
#[test]
fn quem_acompanha_nao_cai_para_dar_passagem() {
    // passarela de 1 m de largura, a 3 m do chão
    let passarela = r#"(id: "passarela", transform: (translation: (0.0, 2.9, -3.5)),
        kind: Gerador(tipo: "caixa_estatica", params: {"material": "pedra", "meia": (x: 0.5, y: 0.1, z: 2.2)})),
        (id: "b0", transform: (translation: (0.0, 3.05, -5.2)),
        kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3, velocidade: 3.0))))),
        (id: "b1", transform: (translation: (0.0, 3.05, -4.4)),
        kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3, velocidade: 3.0))))),"#;
    let (_p, h) = abrir(0.0, &[], passarela);
    h.with_mut(|e| {
        e.step(60);
        seguir(e, "b1", "b0");
        e.step(30);
        let mut olhar = ValueMap::new();
        olhar.insert("ponto".into(), Value::Vec3(Vec3::new(0.0, 4.6, 0.0)));
        for (acao, eixo, params) in [
            ("olhar", glam::Vec2::ZERO, olhar),
            ("mover", glam::Vec2::Y, ValueMap::new()),
        ] {
            e.apply_input(InputEvent::Acao {
                entidade: "b0".into(),
                acao: acao.into(),
                valor: 1.0,
                eixo,
                params,
            })
            .expect("ação");
        }
        let mut menor = f32::INFINITY;
        for _ in 0..60 {
            e.step(1);
            menor = menor.min(e.world().entity_position("b1").expect("posição").y);
        }
        println!("altura mínima de quem acompanha: {menor:.2} m");
        assert!(menor > 2.8, "caiu da passarela: {menor}");
    });
}

/// Parado e sem ordem, só sai da frente quem tem a etiqueta.
#[test]
fn npc_parado_so_da_passagem_com_a_etiqueta() {
    let npc = |tags: &str| {
        format!(
            r#"(id: "npc", tags: [{tags}], transform: (translation: (0.0, 0.05, -3.5)),
            kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3))))),"#
        )
    };
    let andou = |tags: &str| {
        let (_p, h) = abrir(0.0, &[0.3], &npc(tags));
        h.with_mut(|e| {
            e.step(30);
            andar(e, "a0", 0.0, -5.0);
            e.step(120);
            let antes = e.world().entity_position("npc").expect("posição");
            let mut olhar = ValueMap::new();
            olhar.insert("ponto".into(), Value::Vec3(antes + Vec3::Y * 1.6));
            for (acao, eixo, params) in [
                ("olhar", glam::Vec2::ZERO, olhar),
                ("mover", glam::Vec2::Y, ValueMap::new()),
            ] {
                e.apply_input(InputEvent::Acao {
                    entidade: "a0".into(),
                    acao: acao.into(),
                    valor: 1.0,
                    eixo,
                    params,
                })
                .expect("ação");
            }
            e.step(90);
            let p = e.world().entity_position("npc").expect("posição");
            (
                Vec3::new(p.x - antes.x, 0.0, p.z - antes.z).length(),
                z_de(e, "a0"),
            )
        })
    };
    let (sem, com) = (andou(""), andou(r#""da_passagem""#));
    println!("npc andou {sem:?} sem a etiqueta e {com:?} com ela (metros, z de quem passa)");
    assert!(com.0 > 0.2 && com.1 > -3.0, "não deu passagem: {com:?}");
    assert!(sem.0 < 0.1, "saiu do lugar sem a etiqueta: {sem:?}");
}
