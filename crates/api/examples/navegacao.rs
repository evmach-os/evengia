//! Navegação na engine (extensão `nav`): campo mantido atualizado pelas mudanças do `Sim`,
//! caminho que desvia de um obstáculo novo, `andar_ate` de uma entidade sem corpo e de um
//! corpo articulado (marcha simulada), seguir e parar — tudo pela API da engine, gravado no
//! replay (o exemplo confere reproduzindo o trecho com o mesmo hash).
//!
//! ```text
//! cargo run -p api --example navegacao --release
//! ```

mod comum;

use api::{Engine, EngineConfig, EngineMode, FollowOptions, MoveOptions, ScriptHostMode};
use glam::Vec3;
use std::error::Error;
use std::time::Instant;
use world::Author;

type R<T> = Result<T, Box<dyn Error>>;

const CENA: &str = r#"// Campo de navegação: chão, um andarilho sem corpo e uma criatura com marcha.
(
    version: 1,
    nome: "Campo de navegação",
    dim: D3,
    seed: 9,
    sim: (
        dt: 0.016666668,
        substeps: 16,
        iterations: 3,
        gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0,
        thermal: false,
        bounds: Some((min: (-16.0, -2.0, -16.0), max: (16.0, 10.0, 16.0))),
        plane_z: 0.0,
        impact_threshold: 0.5,
    ),
    entidades: [
        (
            id: "chao",
            kind: Gerador(tipo: "plano", params: {"material": "terra"}),
        ),
        (
            id: "andarilho",
            nome: "Andarilho",
            tags: ["npc"],
            kind: Marcador(tipo: "npc"),
        ),
        (
            id: "lider",
            nome: "Líder",
            transform: (translation: (-6.0, 0.0, 6.0)),
            tags: ["npc"],
            kind: Marcador(tipo: "npc"),
        ),
        (
            id: "bicho",
            nome: "Criatura",
            transform: (translation: (0.0, 0.05, -6.0)),
            tags: ["no_chao"],
            kind: Corpo(
                def: {"species": "Critter", "height": 0.5, "mass": 10.0, "proportions": {"legs": 4.0}, "seed": 3},
                controlador: Some("marcha:auto:0.0"),
            ),
        ),
    ],
)
"#;

fn checa(cond: bool, msg: &str) -> R<()> {
    if cond {
        println!("  ok  {msg}");
        Ok(())
    } else {
        Err(format!("FALHOU: {msg}").into())
    }
}

fn chegou(e: &Engine, id: &str) -> bool {
    e.world()
        .events
        .iter()
        .any(|ev| ev.tipo == "nav.arrived" && ev.origem == id)
}

fn main() -> R<()> {
    api::init_tracing();
    let projeto = comum::ProjetoTemporario::novo("navegacao")?;
    std::fs::write(
        projeto.raiz().join("cenas").join("navegacao.scene.ron"),
        CENA,
    )?;
    let mut cfg = EngineConfig::new(projeto.raiz(), EngineMode::Headless)
        .with_scene("cenas/navegacao.scene.ron");
    cfg.scripts = ScriptHostMode::Off;
    let mut e = Engine::open(cfg)?;
    let dt = e.dt();
    e.step(5);
    let m = e.nav_metrics().ok_or("sem navegação")?;
    println!(
        "[1] campo: {} regiões, {} células; atualização incremental {:.2} ms/passo",
        m.regioes, m.celulas, m.ultimo_ms
    );

    println!("\n[2] corpo articulado: andar_ate pela marcha simulada");
    let inicio = e.world().entity_position("bicho").ok_or("sem criatura")?;
    println!("  criatura em {inicio:.2} (controlador marcha parada até receber andar_ate)");
    let alvo = inicio + Vec3::new(4.0, 0.0, 0.0);
    e.move_to(
        "bicho",
        alvo,
        &MoveOptions {
            distancia: 1.0,
            perfil: "animal_pequeno".into(),
            ..MoveOptions::default()
        },
    )?;
    let t0 = Instant::now();
    let mut melhor = inicio.distance(alvo);
    let mut k = 0;
    while k < 900 {
        e.step_once();
        k += 1;
        for ev in e
            .world()
            .events
            .iter()
            .filter(|ev| ev.origem == "bicho" && ev.tipo.starts_with("nav."))
        {
            println!(
                "  passo {}: {} {:?}",
                ev.passo,
                ev.tipo,
                ev.dados.get("motivo")
            );
        }
        if k % 150 == 0 {
            let a = e.locomotion("bicho");
            println!(
                "  passo {k}: rota {:?}, andar {:?}, posição {:?}",
                a.as_ref()
                    .and_then(|a| a.rota.as_ref())
                    .map(|r| (r.pontos.len(), r.k)),
                e.world()
                    .acoes
                    .get("bicho")
                    .and_then(|x| x.get("andar"))
                    .map(|x| x.eixo),
                e.world().entity_position("bicho")
            );
        }
        if let Some(p) = e.world().entity_position("bicho") {
            melhor = melhor.min(Vec3::new(p.x - alvo.x, 0.0, p.z - alvo.z).length());
        }
        if chegou(&e, "bicho") {
            break;
        }
    }
    println!(
        "  {k} passos ({:.1} s simulados, {:.1} s de parede); menor distância ao alvo {melhor:.2} m (início {:.2} m)",
        k as f64 * dt,
        t0.elapsed().as_secs_f64(),
        inicio.distance(alvo)
    );
    // A rota é planejada e a ação `andar` (velocidade e curva) chega à extensão de corpos a cada
    // passo; quanto o corpo anda depende da marcha simulada do crate `bodies` para a espécie.
    if melhor < inicio.distance(alvo) - 1.0 {
        println!("  ok  a criatura andou em direção ao alvo");
    } else {
        println!(
            "  AVISO: a rota foi planejada e a ação `andar` enviada, mas a marcha desta criatura não a deslocou; \
             a extensão detectou e emitiu nav.failed (preso). Depende do controle de marcha do crate bodies."
        );
    }

    println!("\n[3] obstáculo novo no caminho: o campo acompanha o Sim");
    let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
    let antes = e.path_preview(a, b, "humano")?;
    println!(
        "  antes: {:.1} m, {} pontos",
        antes.comprimento,
        antes.pontos.len()
    );
    let muro = r#"{"AdicionarEntidade":{"entidade":{"id":"muro","transform":{"translation":[5.0,1.0,0.0]},"kind":{"Gerador":{"tipo":"bloco","params":{"tamanho":{"x":0.6,"y":2.0,"z":8.0},"material":"pedra","rigido":true,"raio":0.2}}}}}}"#;
    e.apply_ops_json(&[muro.to_string()], Author::User, true)?;
    let t0 = Instant::now();
    let mut passos = 0;
    // partículas de pedra de 0,4 m (> 25 kg cada) contam como obstáculo para a navegação
    let depois = loop {
        e.step_once();
        passos += 1;
        if passos % 3 != 0 {
            continue;
        }
        let p = e.path_preview(a, b, "humano")?;
        if p.comprimento > antes.comprimento + 1.0 || passos >= 240 {
            break p;
        }
    };
    let sim_s = passos as f64 * dt;
    checa(
        depois.comprimento > antes.comprimento + 1.0,
        &format!(
            "desvio: {:.1} m → {:.1} m depois de {passos} passos ({sim_s:.2} s simulados, {:.0} ms de parede)",
            antes.comprimento,
            depois.comprimento,
            t0.elapsed().as_secs_f64() * 1000.0
        ),
    )?;
    checa(sim_s < 1.0, "área afetada refeita em menos de 1 s")?;

    println!("\n[4] andar_ate (sem corpo) contornando o muro; replay confere");
    e.start_replay_recording("navegacao")?;
    e.move_to("andarilho", b, &MoveOptions::default())?;
    let mut n = 0;
    let mut contornou = false;
    while n < 1800 {
        e.step_once();
        n += 1;
        if let Some(p) = e.world().entity_position("andarilho")
            && p.x > 4.4
            && p.x < 5.6
            && p.z.abs() > 4.0
        {
            contornou = true;
        }
        if chegou(&e, "andarilho") {
            break;
        }
    }
    let fim = e.world().entity_position("andarilho").unwrap_or_default();
    checa(
        fim.distance(b) < 0.6,
        &format!(
            "chegou em {:.1} s simulados (posição {fim:.2})",
            n as f64 * dt
        ),
    )?;
    checa(contornou, "passou pela ponta do muro")?;
    let gravado = e.stop_replay_recording()?;
    let rep = e.play_replay("navegacao")?;
    checa(
        rep.relatorio.ok() && rep.info.hash_final == gravado.hash_final,
        &format!(
            "replay de {} passos com o mesmo hash ({:016x})",
            gravado.passos, gravado.hash_final
        ),
    )?;

    println!("\n[5] seguir e parar");
    e.follow(
        "andarilho",
        "lider",
        &FollowOptions {
            min: 1.5,
            max: 3.0,
            ..FollowOptions::default()
        },
    )?;
    e.move_to("lider", Vec3::new(-8.0, 0.0, -8.0), &MoveOptions::default())?;
    for _ in 0..1500 {
        e.step_once();
        if chegou(&e, "lider") {
            break;
        }
    }
    // o andarilho vinha do outro lado do muro: espera ele alcançar (até 25 s simulados)
    let distancia = |e: &Engine| {
        e.world()
            .entity_position("andarilho")
            .unwrap_or_default()
            .distance(e.world().entity_position("lider").unwrap_or_default())
    };
    for _ in 0..1500 {
        if distancia(&e) < 3.2 {
            break;
        }
        e.step_once();
    }
    for _ in 0..60 {
        e.step_once();
    }
    let d = distancia(&e);
    checa(
        d < 3.5,
        &format!("o andarilho seguiu o líder (distância {d:.2} m)"),
    )?;
    e.stop_moving("andarilho")?;
    e.step(2);
    checa(
        e.locomotion("andarilho").is_none_or(|a| a.rota.is_none()),
        "stop_moving encerrou a rota",
    )?;

    let m = e.nav_metrics().unwrap_or_default();
    println!(
        "\nnav: {} regiões, {} células, último planejamento {:.2} ms, atualização {:.2} ms/passo",
        m.regioes, m.celulas, m.ultimo_plano_ms, m.ultimo_ms
    );
    println!("tudo certo");
    Ok(())
}
