//! Custo de editar a cena com muitos corpos: 100 operações seguidas, e uma consulta de raio depois de cada
//! uma, que é o pior caso de um script que mexe e olha.
//! `cargo run --release -p api --example operacoes -- templates/jogos/corrida --cena cenas/pista1.scene.ron`

mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use std::time::Instant;
use world::{Author, SceneOp};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let projeto = std::env::args().nth(1).ok_or("diga a pasta do projeto")?;
    let mut c = EngineConfig::new(&projeto, EngineMode::Headless);
    c.cena = comum::opcao("--cena");
    c.scripts = ScriptHostMode::Off;
    let h = EngineHandle::open(c)?;
    h.with_mut(|e| -> Result<(), Box<dyn std::error::Error>> {
        e.step(5);
        let alvos: Vec<(String, sim_core::Transform)> = e
            .scene()
            .entidades
            .iter()
            .filter(|x| matches!(x.kind, world::EntityKind::Modelo(_)))
            .take(100)
            .map(|x| (x.id.clone(), x.transform))
            .collect();
        println!(
            "{} modelos na cena, {} mexidos",
            e.scene().entidades.len(),
            alvos.len()
        );
        for (nome, com_raio) in [("operações", false), ("operações com raio depois", true)] {
            let t = Instant::now();
            for (id, tr) in &alvos {
                let mut transform = *tr;
                transform.translation.y += 0.01;
                let op = SceneOp::Transformar {
                    id: id.clone(),
                    transform,
                };
                e.apply_ops(vec![op], Author::Claude, true)?;
                if com_raio {
                    e.raio(
                        transform.translation + glam::Vec3::Y * 50.0,
                        glam::Vec3::NEG_Y,
                        100.0,
                        &[],
                    )?;
                }
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            println!(
                "{nome}: {ms:.2} ms, {:.3} ms cada",
                ms / alvos.len().max(1) as f64
            );
        }
        let t = Instant::now();
        for _ in 0..1000 {
            e.raio(glam::Vec3::Y * 50.0, glam::Vec3::NEG_Y, 100.0, &[])?;
        }
        println!("raio sem nada mexido: {:.4} ms", t.elapsed().as_secs_f64());
        Ok(())
    })?;
    h.shutdown();
    Ok(())
}
