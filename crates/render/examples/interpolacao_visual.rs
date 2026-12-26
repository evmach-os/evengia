//! Interpolação visual entre os dois últimos passos da simulação (`ExtractOptions::alpha`):
//! monta a cena 3D do modelo de projeto, deixa as coisas caindo e confere, sem GPU, que a
//! extração com `alpha` 0 / 0,5 / 1 desenha o passo anterior, o meio e o atual; que a câmera
//! que segue uma entidade anda junto (`WorldCameraView::with_interpolation`); e que um salto de
//! vários passos mostra o estado atual até o passo seguinte.
//!
//! `cargo run -p render --example interpolacao_visual --release`

use glam::{Quat, Vec3};
use render::{
    CameraPose, CameraWorld, ExtractCache, ExtractOptions, WorldCameraView, extract_scene,
    lerp_pose,
};
use sim_core::ParticleFlags;
use std::path::PathBuf;
use world::{Scene, World, WorldOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let cena: Scene = Scene::load(&raiz.join("cenas/inicial.scene.ron"))?;
    let mut world = World::from_scene(cena, WorldOptions::for_project(&raiz))?;
    for _ in 0..5 {
        world.step();
    }
    let opts = |a: f32| {
        ExtractOptions {
            static_geometry: false,
            cloud_sprites: false,
            reconstruct_liquids: false,
            ..ExtractOptions::default()
        }
        .with_alpha(a)
    };
    let mut cache = ExtractCache::new();

    // passo N: o cache guarda as posições atuais
    let antes: Vec<Vec3> = world.sim.particles.pos.clone();
    let c0 = extract_scene(&world, &opts(0.5), &mut cache);
    println!(
        "passo {}: {} partículas, interpolada: {} (ainda não há passo anterior)",
        world.sim.step_index,
        c0.particles.len(),
        cache.stats().interpolated
    );

    // passo N+1
    world.step();
    let depois = &world.sim.particles.pos;
    let (k, desloc) = (0..antes.len().min(depois.len()))
        .filter(|&i| world.sim.particles.is_alive(i as u32))
        .map(|i| (i, (depois[i] - antes[i]).length()))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .ok_or("nenhuma partícula")?;
    // índice da partícula `k` na cena extraída (as vivas e visíveis, em ordem de índice)
    let indice_na_cena = world.sim.particles.flags[..k]
        .iter()
        .filter(|f| !f.contains(ParticleFlags::DEAD) && !f.contains(ParticleFlags::NO_COLLIDE))
        .count();
    let pos_na_cena = |cena: &render::RenderScene| {
        cena.particles
            .get(indice_na_cena)
            .map_or(Vec3::NAN, |p| p.position)
    };
    let mut ok = true;
    for a in [0.0f32, 0.5, 1.0] {
        let cena = extract_scene(&world, &opts(a), &mut cache);
        let esperado = antes[k].lerp(depois[k], a);
        let obtido = cache.interpolated_position(&world, k as u32, a);
        let na_cena = pos_na_cena(&cena);
        let erro = (obtido - esperado)
            .length()
            .max((na_cena - esperado).length());
        ok &= erro < 1e-5 && cache.stats().interpolated == (a < 1.0);
        println!(
            "passo {} alpha {a:.1}: partícula {k} (andou {:.4} m no passo) desenhada em y = {:.4} (anterior {:.4}, atual {:.4}), erro {erro:.1e}, interpolada: {}",
            world.sim.step_index,
            desloc,
            na_cena.y,
            antes[k].y,
            depois[k].y,
            cache.stats().interpolated
        );
    }

    // câmera seguindo uma entidade: anda junto com as partículas interpoladas
    let ent = world
        .entities
        .keys()
        .find(|id| world.entity_particles(id).len() > 10)
        .cloned();
    if let Some(id) = ent {
        let atual = WorldCameraView::new(&world).entity_pose(&id).map(|p| p.0);
        let meio = WorldCameraView::new(&world)
            .with_interpolation(&cache, 0.5)
            .entity_pose(&id)
            .map(|p| p.0);
        let inicio = WorldCameraView::new(&world)
            .with_interpolation(&cache, 0.0)
            .entity_pose(&id)
            .map(|p| p.0);
        if let (Some(a), Some(m), Some(i)) = (atual, meio, inicio) {
            let erro = (m - (i + a) * 0.5).length();
            ok &= erro < 1e-4;
            println!(
                "câmera seguindo '{id}': alpha 0 {:.4?}, alpha 0,5 {:.4?}, atual {:.4?} (meio no meio: erro {erro:.1e})",
                i, m, a
            );
        }
    }

    // salto de dois passos sem quadro: mostra o atual até o passo seguinte
    world.step();
    world.step();
    let _ = extract_scene(&world, &opts(0.5), &mut cache);
    let salto = cache.stats().interpolated;
    world.step();
    let _ = extract_scene(&world, &opts(0.5), &mut cache);
    let volta = cache.stats().interpolated;
    ok &= !salto && volta;
    println!("depois de um salto de 2 passos: interpolada {salto}; no passo seguinte: {volta}");

    // interpolação de poses de câmera
    let a = CameraPose {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        ..CameraPose::default()
    };
    let b = CameraPose {
        position: Vec3::new(2.0, 0.0, 0.0),
        rotation: Quat::from_rotation_y(1.0),
        ..CameraPose::default()
    };
    let m = lerp_pose(&a, &b, 0.5);
    let ang = m.rotation.angle_between(Quat::IDENTITY);
    ok &= (m.position.x - 1.0).abs() < 1e-6 && (ang - 0.5).abs() < 1e-4;
    println!(
        "pose de câmera no meio: posição {:.3?}, ângulo {ang:.4} rad (metade de 1 rad)",
        m.position
    );
    println!("interpolação confere: {ok}");
    if !ok {
        return Err("interpolação não confere".into());
    }
    Ok(())
}
