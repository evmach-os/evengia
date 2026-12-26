//! Sentidos para os agentes: um humano (corpo do gerador, em pé) olha para uma cena com uma
//! parede de pedra, um bloco de pedra quente, uma rocha e uma esfera de madeira caindo; atrás
//! da parede alguém fala, ao lado um sino toca. Imprime a visão de 32×24 da cabeça em ASCII
//! (profundidade e material), a temperatura média do que foi visto, as entidades vistas com
//! distância, ângulo e linha de visada, e os sons percebidos (impacto, falas, passos) com
//! nível, distância e oclusão.
//!
//! `cargo run -p world --example sentidos --release`

use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim};
use world::replay::InputEvent;
use world::senses::{HearingConfig, PerceptionConfig, VisionConfig, entity_vision, hear, perceive};
use world::{EntityKind, Scene, SceneEntity, Value, ValueMap, World, WorldEvent, WorldOptions};

fn cena() -> Scene {
    let mut c: Scene = Scene::new("Sentidos", Dim::D3);
    c.seed = 5;
    c.sim.substeps = 16;
    c.sim.iterations = 3;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-12.0, -2.0, -12.0),
        Vec3::new(12.0, 12.0, 16.0),
    ));
    c.ambiente.grade_clima.celula = 8.0;
    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades.push(
        SceneEntity::new(
            "observador",
            EntityKind::Corpo {
                def: Value::map_from([
                    ("species", Value::from("Humanoid")),
                    ("height", Value::from(1.75)),
                ]),
                controlador: Some("equilibrio".into()),
            },
        )
        .named("Observador")
        .at(Vec3::new(0.0, 0.02, 0.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "parede",
            EntityKind::Sdf {
                forma: Value::map_from([
                    ("tipo", Value::from("caixa")),
                    ("meia", Value::Vec3(Vec3::new(1.6, 1.1, 0.3))),
                    ("raio_particula", Value::from(0.1)),
                    ("rigido", Value::from(true)),
                ]),
                material: "pedra".into(),
            },
        )
        .named("Parede")
        .at(Vec3::new(0.6, 1.25, 7.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "pedra_quente",
            EntityKind::Gerador {
                tipo: "bloco".into(),
                params: Value::map_from([
                    ("material", Value::from("pedra")),
                    ("tamanho", Value::Vec3(Vec3::new(0.6, 0.6, 0.6))),
                    ("raio", Value::from(0.1)),
                    ("rigido", Value::from(true)),
                    ("temperatura", Value::from(350.0)),
                ]),
            },
        )
        .named("Pedra quente")
        .at(Vec3::new(-2.0, 0.31, 4.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "rocha",
            EntityKind::Gerador {
                tipo: "rocha".into(),
                params: Value::map_from([
                    ("tamanho", Value::Vec3(Vec3::new(1.0, 0.7, 0.8))),
                    ("espacamento", Value::from(0.1)),
                    ("seed", Value::from(2)),
                ]),
            },
        )
        .named("Rocha")
        .at(Vec3::new(2.4, 0.4, 4.5)),
    );
    c.entidades.push(
        SceneEntity::new(
            "bola",
            EntityKind::Sdf {
                forma: Value::map_from([
                    ("tipo", Value::from("esfera")),
                    ("raio", Value::from(0.3)),
                    ("raio_particula", Value::from(0.08)),
                    ("rigido", Value::from(true)),
                ]),
                material: "madeira".into(),
            },
        )
        .named("Bola de madeira")
        .at(Vec3::new(0.8, 3.5, 3.0)),
    );
    let marcador = |id: &str, nome: &str, p: Vec3| {
        SceneEntity::new(
            id,
            EntityKind::Marcador {
                tipo: "som".into(),
                props: ValueMap::new(),
            },
        )
        .named(nome)
        .at(p)
    };
    c.entidades.push(marcador(
        "falante",
        "Alguém atrás da parede",
        Vec3::new(0.6, 1.6, 9.5),
    ));
    c.entidades
        .push(marcador("sino", "Sino", Vec3::new(-3.0, 1.8, 2.5)));
    c
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut w: World = World::from_scene(cena(), WorldOptions::default())?;
    println!(
        "cena: {} partículas, {} entidades; observador com {} ossos",
        w.sim.particles.alive_count(),
        w.entities.len(),
        w.body_info("observador").map_or(0, |i| i.ossos.len())
    );
    let mut todos: Vec<WorldEvent> = Vec::new();
    for passo in 0..90 {
        if passo == 40 {
            for (quem, texto) in [
                ("falante", "Tem alguém aí do outro lado?"),
                ("sino", "Dlém, dlém!"),
            ] {
                let mut dados = ValueMap::new();
                dados.insert("texto".into(), Value::from(texto));
                w.apply_input(&InputEvent::Jogo {
                    tipo: "dialog.line".into(),
                    origem: quem.into(),
                    alvo: String::new(),
                    dados,
                })?;
            }
        }
        w.step();
        todos.extend(w.events.iter().cloned());
    }

    let obs = w.body_info("observador").ok_or("observador sem corpo")?;
    let (_, rot) = w.head_eye_pose("observador").ok_or("sem cabeça")?;
    let frente = rot * Vec3::Z;
    println!(
        "observador: centro de massa y = {:.2} m, caído: {}, apoiado: {}, olhar ({:.2}, {:.2}, {:.2}) — inclinação {:+.1}°",
        obs.centro_massa.y,
        obs.caido,
        obs.apoio,
        frente.x,
        frente.y,
        frente.z,
        frente.y.clamp(-1.0, 1.0).asin().to_degrees()
    );

    // visão
    let cfg = VisionConfig::default();
    let img = entity_vision(&w, "observador", &cfg).ok_or("observador sem cabeça")?;
    println!(
        "\nvisão {}×{} (fov {}°, alcance {} m) dos olhos em ({:.2}, {:.2}, {:.2}): {} de {} pixels acertaram algo",
        img.largura,
        img.altura,
        cfg.fov_graus,
        cfg.alcance,
        img.origem.x,
        img.origem.y,
        img.origem.z,
        img.hits(),
        img.profundidade.len()
    );
    println!("profundidade (perto = @, longe = .):");
    for l in img.to_ascii().lines() {
        println!("  |{l}|");
    }
    println!("material (inicial do nome):");
    for l in img.to_ascii_materials(&w.materiais).lines() {
        println!("  |{l}|");
    }
    let quentes = img.temperatura.iter().filter(|t| **t > 100.0).count();
    let tmax = img
        .temperatura
        .iter()
        .copied()
        .filter(|t| t.is_finite())
        .fold(f32::NEG_INFINITY, f32::max);
    println!("pixels acima de 100 °C: {quentes} (máxima vista {tmax:.0} °C)");

    // percepção
    let p = perceive(&w, "observador", &PerceptionConfig::default()).ok_or("sem percepção")?;
    println!("\nentidades no campo de visão:");
    for v in &p.vistos {
        println!(
            "  {:<14} {:<9} {:>5.2} m, azimute {:>+6.1}°, elevação {:>+5.1}°, linha de visada {}",
            v.id,
            v.tipo,
            v.distancia,
            v.azimute.to_degrees(),
            v.elevacao.to_degrees(),
            v.linha_de_visada
        );
    }

    // audição (todos os eventos dos 90 passos)
    let (olhos, _) = w.head_eye_pose("observador").ok_or("sem cabeça")?;
    let corpo = w
        .entity("observador")
        .map_or(sim_core::BodyId::NONE, |e| e.corpo);
    let sons = hear(&w, olhos, corpo, &HearingConfig::default(), &todos);
    println!(
        "\nsons percebidos em 1,5 s ({} eventos, {} sons acima do limiar; o mais alto de cada tipo e fonte):",
        todos.len(),
        sons.len()
    );
    let mut ja = std::collections::BTreeSet::new();
    for s in sons
        .iter()
        .filter(|s| ja.insert((s.tipo.clone(), s.fonte.clone(), s.material.clone())))
    {
        println!(
            "  passo {:>3} {:<16} de {:<10} {:>5.2} m, fonte {:>5.1} dB → {:>5.1} dB{}{}{}",
            s.passo,
            s.tipo,
            s.fonte,
            s.distancia,
            s.nivel_fonte_db,
            s.nivel_db,
            if s.ocluido {
                " (abafado pela parede)"
            } else {
                ""
            },
            s.material
                .as_ref()
                .map_or(String::new(), |m| format!(" [{m}]")),
            s.texto
                .as_ref()
                .map_or(String::new(), |t| format!(" \"{t}\""))
        );
    }
    let dir = sons
        .iter()
        .find(|s| s.fonte == "sino")
        .map(|s| Vec2::new(s.direcao.x, s.direcao.z));
    println!("direção do sino no plano (x, z): {dir:?}");
    Ok(())
}
