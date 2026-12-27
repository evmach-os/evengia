//! No exemplo do mundo aberto, a travessia pedida ao lado de uma ponte de verdade: rio com corrente, terreno de 64
//! mapas e a ponte de pedra do gerador, dormindo e com o jogador por perto.

use api::{NavExtension, NavSettings};
use game::GameRules;
use glam::{Vec2, Vec3};
use std::path::Path;
use std::time::Instant;
use world::ext::rio::Tracado;
use world::{InputEvent, Value, ValueMap, World};

/// Margens do rio ao lado de `r_2_5.ponte_002`.
const MARGENS: [Vec3; 2] = [
    Vec3::new(1369.4, 0.4, 2661.2),
    Vec3::new(1358.6, 0.4, 2682.8),
];

struct Travessia {
    passos: usize,
    /// Menor altura dos pés, e quantos passos eles ficaram abaixo do nível do rio dentro dele.
    menor: f32,
    molhados: usize,
}

fn ir(w: &mut World<GameRules>, rio: &Tracado, quem: &str, para: Vec3) -> Travessia {
    let mut params = ValueMap::new();
    params.insert("destino".into(), Value::Vec3(para));
    w.apply_input(&InputEvent::Acao {
        entidade: quem.into(),
        acao: "andar_ate".into(),
        valor: 1.0,
        eixo: Vec2::ZERO,
        params,
    })
    .expect("ação");
    let mut t = Travessia {
        passos: 0,
        menor: f32::INFINITY,
        molhados: 0,
    };
    let (t0, mut pior) = (Instant::now(), 0.0f64);
    let mut onde = Vec::new();
    for passo in 0..60 * 60 {
        let t1 = Instant::now();
        w.step();
        pior = pior.max(t1.elapsed().as_secs_f64() * 1e3);
        for e in &w.events {
            if e.tipo.starts_with("nav.") && e.origem == quem {
                println!("  passo {passo}: {} {:?}", e.tipo, e.dados);
            }
        }
        let p = w.entity_position(quem).expect("posição");
        if passo % 60 == 0 {
            onde.push(format!("({:.1} {:.2} {:.1})", p.x, p.y, p.z));
            if std::env::var_os("PERFIL_DA_PONTE").is_some() {
                perfil(w);
            }
        }
        t.passos += 1;
        t.menor = t.menor.min(p.y);
        t.molhados += usize::from(rio.cobre(p));
        if Vec2::new(p.x - para.x, p.z - para.z).length() < 0.6 {
            println!(
                "{quem}: {} passos, menor altura {:.2}, {} na água; passo médio {:.1} ms, pior {pior:.1} ms",
                t.passos,
                t.menor,
                t.molhados,
                t0.elapsed().as_secs_f64() * 1e3 / t.passos as f64
            );
            println!("  por {}", onde.join(" "));
            return t;
        }
    }
    panic!("{quem} não chegou a {para}: {}", onde.join(" "));
}

/// Topo da ponte ao longo do eixo dela, para ver se está de pé.
fn perfil(w: &World<GameRules>) {
    let p = &w.sim.particles;
    let ids = w.entity_particles("r_2_5.ponte_002/construcao");
    let eixo = Vec3::new(0.4472, 0.0, -0.8944);
    let topo = (-10..=10).map(|k| {
        let c = Vec3::new(1364.0, 0.0, 2672.0) + eixo * k as f32;
        ids.iter()
            .map(|&i| i as usize)
            .filter(|&i| (p.pos[i] - c).with_y(0.0).length() < 0.5)
            .map(|i| p.pos[i].y + p.radius[i])
            .fold(f32::NEG_INFINITY, f32::max)
    });
    let topo: Vec<String> = topo.map(|y| format!("{y:.2}")).collect();
    println!("    ponte com {} partículas: {}", ids.len(), topo.join(" "));
}

fn conferir(t: &Travessia) {
    assert_eq!(t.molhados, 0, "pés na água; menor altura {}", t.menor);
}

#[test]
fn atravessa_pela_ponte_do_mundo_aberto() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../exemplos/mundo-aberto");
    let t0 = Instant::now();
    let mut w = World::<GameRules>::from_project_scene(
        &raiz,
        "cenas/mundo.scene.ron",
        // sem as regras do jogo: a rotina dos aldeões os chamaria de volta
        vec![NavExtension::boxed(NavSettings::default())],
    )
    .expect("mundo");
    println!("abriu em {:.1} s", t0.elapsed().as_secs_f64());
    let rio = Tracado::de_rio(&w.defs["r_2_5.rio_19_0"]).expect("rio");
    // a passo largo, para o ensaio ser curto
    if let Some(world::scene::EntityKind::Modelo(m)) =
        (w.defs.get_mut("aldeao_1_0")).map(|d| &mut d.kind)
        && let Some(p) = &mut m.personagem
    {
        p.velocidade = 4.0;
    }
    let por = |w: &mut World<GameRules>, quem: &str, p: Vec3| {
        let mut t = w.entity(quem).expect("entidade").transform;
        t.translation = p;
        w.apply_input(&world::ext::rigidos::comando_teleportar(quem, &t))
            .expect("teleportar");
        for _ in 0..30 {
            w.step();
        }
        println!("{quem} em {:.2}", w.entity_position(quem).expect("posição"));
    };
    if std::env::var_os("SO_JOGADOR").is_some() {
        por(&mut w, "viajante", MARGENS[0]);
        ir(&mut w, &rio, "viajante", MARGENS[1]);
        return;
    }
    // o jogador está a mais de um quilômetro
    por(&mut w, "aldeao_1_0", MARGENS[0]);
    for para in [MARGENS[1], MARGENS[0]] {
        conferir(&ir(&mut w, &rio, "aldeao_1_0", para));
    }
    por(&mut w, "viajante", MARGENS[0]);
    for para in [MARGENS[1], MARGENS[0]] {
        conferir(&ir(&mut w, &rio, "viajante", para));
    }
    // com ele em cima, a ponte está acordada
    ir(&mut w, &rio, "viajante", (MARGENS[0] + MARGENS[1]) * 0.5);
    for para in [MARGENS[1], MARGENS[0]] {
        conferir(&ir(&mut w, &rio, "aldeao_1_0", para));
    }
}
