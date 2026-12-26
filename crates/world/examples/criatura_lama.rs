//! Cena de entrega da Fase 2 (`templates/projeto/cenas/criatura_lama.scene.ron`): terreno com
//! solo de terra, uma nuvem chovendo e uma criatura de quatro patas com o controlador de
//! marcha. Mostra a chuva molhando a terra, a terra encharcada virando lama (regra
//! `terra_vira_lama` do `materials`, aplicada pela extensão `materiais`) e a criatura andando
//! (distância percorrida e partículas de lama ao longo do tempo).
//!
//! `cargo run -p world --example criatura_lama --release` (ou sem `--release`, mais lento).
//! Argumento opcional: segundos simulados (padrão 20).

use glam::Vec3;
use sim_core::Phase;
use std::time::Instant;
use world::{Project, World};

fn contar<G: world::SceneGame>(w: &World<G>, nome: &str) -> usize {
    let id = w.material_id(nome);
    let p = &w.sim.particles;
    p.alive().filter(|&i| p.material[i as usize] == id).count()
}

fn umidade_media_solo<G: world::SceneGame>(w: &World<G>) -> f32 {
    let terra = w.material_id("terra");
    let lama = w.material_id("lama");
    let p = &w.sim.particles;
    let (mut s, mut n) = (0.0, 0);
    for i in p.alive() {
        let k = i as usize;
        if p.material[k] == terra || p.material[k] == lama {
            s += p.moisture[k];
            n += 1;
        }
    }
    if n == 0 { 0.0 } else { s / n as f32 }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let segundos: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20);
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-exemplo-criatura-lama");
    let _ = std::fs::remove_dir_all(&pasta);
    Project::create_from_template(&pasta, "Criatura na lama", &modelo)?;

    let t0 = Instant::now();
    let mut w: World = World::from_project_scene(&pasta, "cenas/criatura_lama.scene.ron", vec![])?;
    println!(
        "cena '{}' montada em {:.2} s: {} partículas, {} entidades, extensões {:?}",
        w.scene.nome,
        t0.elapsed().as_secs_f64(),
        w.sim.particles.alive_count(),
        w.entities.len(),
        w.extension_names()
    );
    for d in &w.diagnosticos {
        println!("  {d}");
    }
    let solo = w.entity("terreno").map_or(0, |e| e.particulas.len());
    println!(
        "terreno: {} colisor(es), {} partículas de solo granular na região ativa ({} de terra)",
        w.entity("terreno").map_or(0, |e| e.colisores.len()),
        solo,
        contar(&w, "terra")
    );
    let info = w.body_info("criatura").ok_or("criatura sem corpo")?;
    println!(
        "criatura: {} ({}), {} ossos, {} músculos, {:.1} kg, altura {:.2} m, controle {}",
        info.nome,
        info.especie,
        info.ossos.len(),
        info.musculos.len(),
        info.massa,
        info.altura,
        info.controle
    );
    let inicio = info.centro_massa;
    println!(
        "simulação: dt {:.4} s, {} subpassos, {} iterações, subpassos adaptativos {}",
        w.sim.config.dt,
        w.sim.config.substeps,
        w.sim.config.iterations,
        w.sim.config.adaptive_substeps
    );
    println!(
        "\n{:>5} {:>7} {:>6} {:>6} {:>6} {:>8} {:>10} {:>9} {:>8} {:>6}",
        "t (s)",
        "gotas",
        "água",
        "terra",
        "lama",
        "umidade",
        "trans.lama",
        "andou (m)",
        "altura",
        "LOD"
    );
    let passos_por_s = (1.0 / w.sim.config.dt).round() as u32;
    let lama_id = w.material_id("lama");
    let mut viraram_lama = 0u64;
    let t1 = Instant::now();
    let mut altura_min = f32::INFINITY;
    for s in 1..=segundos {
        for _ in 0..passos_por_s {
            w.step();
            for e in &w.events {
                if let Some(sim_core::SimEvent::PhaseChange { to, .. }) = &e.fisica
                    && *to == lama_id
                {
                    viraram_lama += 1;
                }
            }
            if let Some(p) = w.entity_position("criatura") {
                altura_min = altura_min.min(p.y);
            }
        }
        if s % 2 == 0 || s == segundos {
            let i = w.body_info("criatura").ok_or("criatura sumiu")?;
            let d = i.centro_massa - inicio;
            let lod = w.lod_metrics().unwrap_or_default();
            println!(
                "{:>5} {:>7} {:>6} {:>6} {:>6} {:>8.3} {:>10} {:>+9.3} {:>8.3} {:>3}/{}/{}",
                s,
                w.climate.stats.gotas_criadas,
                contar(&w, "agua"),
                contar(&w, "terra"),
                contar(&w, "lama"),
                umidade_media_solo(&w),
                viraram_lama,
                Vec3::new(d.x, 0.0, d.z).length() * d.z.signum(),
                i.centro_massa.y,
                lod.ativas,
                lod.reduzidas,
                lod.agregadas
            );
        }
    }
    let fim = w.body_info("criatura").ok_or("criatura sumiu")?;
    let d = fim.centro_massa - inicio;
    let (_, total) = w
        .materials_extension()
        .map(|m| m.stats())
        .ok_or("sem extensão de materiais")?;
    let liquidas = w
        .sim
        .particles
        .alive()
        .filter(|&i| w.sim.particles.phase[i as usize] == Phase::Liquid)
        .count();
    println!(
        "\n{} s simulados em {:.1} s de parede ({:.1} ms/passo)",
        segundos,
        t1.elapsed().as_secs_f64(),
        t1.elapsed().as_secs_f64() * 1000.0 / (segundos * passos_por_s) as f64
    );
    println!(
        "transições: {} trocas de fase/material, {:.1} kg de água absorvidos pelo solo, {} partículas líquidas vivas",
        total.phase_changes, total.absorbed_kg, liquidas
    );
    println!(
        "chuva: {} gotas, {:.1} mm acumulados; terra → lama: {} partículas viraram lama ({} lama agora)",
        w.climate.stats.gotas_criadas,
        w.climate.stats.chuva_mm,
        viraram_lama,
        contar(&w, "lama")
    );
    println!(
        "criatura: andou {:+.2} m para a frente (lateral {:+.2} m) em {} s ({:.3} m/s), altura mínima do centróide {:.3} m, centro de massa no fim {:.3} m, apoiada: {}, caída: {}",
        d.z,
        d.x,
        segundos,
        d.z / segundos as f32,
        altura_min,
        fim.centro_massa.y,
        fim.apoio,
        fim.caido
    );
    println!(
        "resultado: chuva molhou a terra: {} | terra virou lama: {} | criatura andou: {}",
        umidade_media_solo(&w) > 0.0,
        viraram_lama > 0,
        d.z > 0.2
    );

    // determinismo com as extensões ligadas: snapshot, continuar, restaurar, reabrir
    let snap = w.snapshot("fim")?;
    w.step_n(30);
    let continuo = w.state_hash();
    w.restore(&snap)?;
    w.step_n(30);
    let restaurado = w.state_hash();
    let mut reaberto: World =
        World::from_snapshot(&snap, world::WorldOptions::for_project(&pasta))?;
    reaberto.step_n(30);
    println!(
        "snapshot ({} blobs de extensão) + 30 passos: contínuo {:016x}, restaurado {:016x}, reaberto {:016x} — iguais: {}",
        snap.dados.extensoes.len(),
        continuo,
        restaurado,
        reaberto.state_hash(),
        continuo == restaurado && restaurado == reaberto.state_hash()
    );
    drop(reaberto);
    drop(w);
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
