//! Fala de jogo → visemas na boca do FALANTE.
//!
//! O `game` (e o SDK C#) emite `dialog.line` com `text` e `duration_s`, o falante na `origem` e
//! o ouvinte no `alvo`. Dois humanos (sem carne, para ficar leve): "ana" fala com "bruno". O
//! exemplo confere que o rosto de "ana" ganha visemas e o de "bruno" não; depois repete com as
//! chaves antigas (`texto`/`duracao`) e o falante só no `alvo` (compatibilidade).
//!
//! `cargo run -p world --example fala_visemas --release`

use glam::Vec3;
use sim_core::{Aabb, Dim};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldEvent, WorldOptions};

fn humano(id: &str, x: f32) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Corpo {
            def: Value::map_from([
                ("species", Value::from("Humanoid")),
                ("height", Value::from(1.7)),
                ("carne", Value::from(false)),
            ]),
            controlador: Some("equilibrio".into()),
        },
    )
    .at(Vec3::new(x, 0.02, 0.0))
}

fn boca(w: &World, id: &str) -> (usize, f32) {
    let r = w
        .bodies_extension()
        .and_then(|b| b.body(id))
        .expect("corpo existe");
    let abertura: f32 = r
        .rosto
        .weights()
        .iter()
        .filter(|(k, _)| k.starts_with("viseme") || k.starts_with("jaw") || k.contains("mouth"))
        .map(|(_, v)| *v)
        .fold(0.0, f32::max);
    (r.rosto.visemes.len(), abertura)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut c: Scene = Scene::new("Fala", Dim::D3);
    c.seed = 3;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-6.0), Vec3::splat(6.0)));
    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades.push(humano("ana", -0.6));
    c.entidades.push(humano("bruno", 0.6));
    let mut w: World = World::from_scene(c, WorldOptions::default())?;
    w.step_n(2);

    // formato do `game`/SDK: falante na origem, ouvinte no alvo, `text` e `duration_s`
    let mut ev = WorldEvent::new("dialog.line", "ana", "bruno");
    ev.dados
        .insert("text".into(), Value::from("Bom dia, tudo bem com você?"));
    ev.dados.insert("duration_s".into(), Value::from(2.0));
    w.emit(ev);
    let mut max_ana = 0.0f32;
    let mut max_bruno = 0.0f32;
    for _ in 0..40 {
        w.step();
        max_ana = max_ana.max(boca(&w, "ana").1);
        max_bruno = max_bruno.max(boca(&w, "bruno").1);
    }
    let (va, _) = boca(&w, "ana");
    let (vb, _) = boca(&w, "bruno");
    println!(
        "formato do game: visemas ana = {va}, bruno = {vb}; maior peso da boca ana = {max_ana:.2}, bruno = {max_bruno:.2}"
    );
    if va == 0 || vb != 0 {
        return Err("a fala não foi para o falante (origem)".into());
    }

    // compatibilidade: chaves antigas e o falante só no alvo (origem sem corpo)
    let mut ev = WorldEvent::new("dialog.line", "narrador", "bruno");
    ev.dados.insert("texto".into(), Value::from("Olá!"));
    ev.dados.insert("duracao".into(), Value::from(0.8));
    w.emit(ev);
    w.step_n(3);
    let (vb, _) = boca(&w, "bruno");
    println!("formato antigo (texto/duracao, falante no alvo): visemas bruno = {vb}");
    if vb == 0 {
        return Err("a fala no formato antigo não chegou".into());
    }
    println!("ok");
    Ok(())
}
