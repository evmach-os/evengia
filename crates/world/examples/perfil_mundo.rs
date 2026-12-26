//! Perfil do `World::step` por fase: clima, `before_step` e `on_step` de cada extensão, as fases
//! do `Sim::step` (`Sim::step_observed`), eventos, limpeza e registro. Mostra quanto do passo é
//! simulação e quanto é o mundo em volta (meta: < 5 ms fora do `Sim`).
//!
//! `cargo run --release -p world --example perfil_mundo -- [cena ...] [--passos N]`
//! (cenas do modelo de projeto, ou `jogo_tipico`: um humano em pé sobre ~8k partículas de solo
//! com uma pedra e um monte de areia, montada aqui; padrão: `criatura_lama`, `mundo_completo` e
//! `jogo_tipico`, 60 passos depois de 10 de aquecimento). Use `RAYON_NUM_THREADS` para fixar
//! as threads.

use std::time::Instant;
use world::{Project, Scene, World, WorldOptions};

/// Cena de jogo típica: um corpo e ~10k partículas (solo granular, pedra, areia).
fn jogo_tipico() -> Result<Scene, Box<dyn std::error::Error>> {
    let texto = r#"(
        version: 1,
        nome: "Jogo típico",
        dim: D3,
        seed: 3,
        sim: (bounds: Some((min: (-16.0, -4.0, -16.0), max: (16.0, 16.0, 16.0)))),
        ambiente: (grade_clima: (celula: 8.0, passo: 0.5)),
        entidades: [
            (id: "terreno", kind: Gerador(tipo: "terreno", params: {
                "parametros": {"tamanho": (32.0, 32.0), "resolucao": 0.5, "origem": (x: -16.0, y: 0.0, z: -16.0),
                    "seed": 2, "oitavas": 3, "frequencia": 0.05, "escala_altura": 0.5, "cristas": 0.0, "distorcao": 0.0,
                    "camadas": [{"material": "terra", "espessura": 0.6, "variacao": 0.0, "inclinacao_max": 60.0, "granular": true}]},
                "regiao_ativa": {"min": (x: -5.0, y: -3.0, z: -5.0), "max": (x: 5.0, y: 5.0, z: 5.0)},
                "espacamento_solo": 0.2})),
            (id: "heroi", tags: ["no_chao", "jogador"], kind: Corpo(def: {"species": "Humanoid"}, controlador: Some("jogador"))),
            (id: "pedra", transform: (translation: (2.0, 0.4, 2.0)), tags: ["no_chao"],
                kind: Gerador(tipo: "rocha", params: {"tamanho": (x: 0.8, y: 0.6, z: 0.7), "espacamento": 0.1, "seed": 1})),
            (id: "areia", transform: (translation: (-2.0, 0.5, 1.5)), tags: ["no_chao"],
                kind: Gerador(tipo: "bloco", params: {"tamanho": (x: 1.0, y: 0.6, z: 1.0), "material": "areia", "raio": 0.1})),
            (id: "cam", kind: Camera((id: "cam", name: "cam", mode: ThirdPerson(target: "heroi", distance: 4.0, height: 1.8, min_distance: 1.0, spring: 4.0, yaw: 0.0, pitch: -15.0), fov_deg: 60.0, near: 0.05, far: 500.0))),
        ],
        camera_ativa: Some("cam"),
    )"#;
    Ok(world::format::from_ron_str(texto, "jogo_tipico")?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut cenas: Vec<String> = Vec::new();
    let mut passos = 60u32;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--passos" {
            passos = args.next().and_then(|v| v.parse().ok()).unwrap_or(passos);
        } else {
            cenas.push(a);
        }
    }
    if cenas.is_empty() {
        cenas = vec![
            "criatura_lama".into(),
            "mundo_completo".into(),
            "jogo_tipico".into(),
        ];
    }
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-perfil-mundo");
    let _ = std::fs::remove_dir_all(&pasta);
    let projeto = Project::create_from_template(&pasta, "Perfil", &modelo)?;
    println!(
        "threads do rayon: {}",
        std::env::var("RAYON_NUM_THREADS").unwrap_or_else(|_| "padrão".into())
    );
    for nome in &cenas {
        let t0 = Instant::now();
        let mut w: World = if nome == "jogo_tipico" {
            World::from_scene(jogo_tipico()?, WorldOptions::for_project(&projeto.raiz))?
        } else {
            let arquivo = format!("cenas/{nome}.scene.ron");
            World::from_project_scene(&projeto.raiz, &arquivo, vec![])?
        };
        let montar = t0.elapsed().as_secs_f64();
        w.step_n(10);
        w.set_profiling(true);
        let t1 = Instant::now();
        w.step_n(passos);
        let parede = t1.elapsed().as_secs_f64() * 1000.0 / passos as f64;
        let p = w.profile().ok_or("sem perfil")?;
        let sim = p.mean_prefix_ms("sim:");
        let fora = p.total_mean_ms() - sim;
        println!(
            "\n=== {nome}: {} partículas, {} restrições de distância, {} músculos, {}×{} (colisão {}), montado em {:.2} s",
            w.sim.particles.alive_count(),
            w.sim.constraints.distance.len(),
            w.sim.constraints.muscle.len(),
            w.sim.config.substeps,
            w.sim.config.iterations,
            w.sim.config.collision_iterations,
            montar
        );
        print!("{}", p.report());
        println!(
            "  Sim::step {sim:.2} ms | fora do Sim {fora:.2} ms | relógio de parede {parede:.2} ms/passo ({:.1} passos/s)",
            1000.0 / parede
        );
        println!(
            "  extensões: before_step {:.2} ms, on_step {:.2} ms, on_events {:.2} ms",
            p.mean_prefix_ms("before_step:"),
            p.mean_prefix_ms("on_step:"),
            p.mean_prefix_ms("on_events:")
        );
    }
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
