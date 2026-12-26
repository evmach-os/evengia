//! Uma região gerada pelo `worldgen` como mundo ativo: gera o plano de um mundo pequeno,
//! escolhe uma região com água (lago ou rio), casa e árvores, monta a cena só com as entidades
//! dela (`world::worldgen::region_entities`: terreno `mapa_alturas`, água `agua`, árvores
//! `arvore`, rochas `rocha`, prefabs de casa/ponte/mercado, estradas e leitos pintados) num
//! projeto novo, constrói o `World` com as extensões padrão e roda alguns segundos.
//! Imprime o que cada tipo de entidade virou (partículas, colisores) e as métricas.
//!
//! `cargo run --release -p world --example mundo_gerado` (argumento opcional: seed).

use generators::worldgen::{WorldGenParams, WorldPlan};
use glam::Vec3;
use sim_core::Aabb;
use std::collections::BTreeMap;
use std::time::Instant;
use world::scene::{EntityKind, Scene};
use world::worldgen::{entity_region, plan_to_scene, region_entities};
use world::{CameraDef, Project, SceneEntity, World, WorldOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let seed: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(2026);
    let params = WorldGenParams {
        seed,
        tamanho_m: 1200.0,
        tamanho_regiao_m: 100.0,
        densidade_arvores: 3.0,
        ..WorldGenParams::default()
    };
    let t0 = Instant::now();
    let plan = WorldPlan::generate(&params)?;
    println!(
        "plano de {:.0} m × {:.0} m (seed {seed}) em {:.2} s: {} regiões",
        params.tamanho_m,
        params.tamanho_m,
        t0.elapsed().as_secs_f64(),
        plan.regioes.len()
    );
    // região com água, casa e árvores (a de menos árvores, para rodar rápido)
    let escolhida = plan
        .regioes
        .iter()
        .filter(|r| !r.lagos.is_empty() || !r.rios.is_empty())
        .filter(|r| r.lotes.iter().any(|l| l.prefab == "casa"))
        .filter(|r| !r.arvores.is_empty())
        .min_by_key(|r| (r.arvores.len(), r.coord.x, r.coord.z))
        .or_else(|| {
            plan.regioes.iter().max_by_key(|r| {
                (
                    r.lotes.len() + r.rios.len() + r.lagos.len(),
                    r.arvores.len(),
                )
            })
        })
        .ok_or("plano sem regiões")?;
    println!(
        "região {}: {} árvores, {} rochas, {} lotes {:?}, {} trechos de rio, {} lagos, bioma {:?}",
        escolhida.coord.id(),
        escolhida.arvores.len(),
        escolhida.rochas.len(),
        escolhida.lotes.len(),
        escolhida
            .lotes
            .iter()
            .map(|l| l.prefab.as_str())
            .collect::<Vec<_>>(),
        escolhida.rios.len(),
        escolhida.lagos.len(),
        escolhida.bioma_dominante
    );

    // cena: ambiente do mundo, só as entidades da região, câmera perto da casa
    let base: Scene = plan_to_scene(&plan, &params);
    let mut cena: Scene = Scene::new(&format!("Região {}", escolhida.coord.id()), base.dim);
    cena.seed = base.seed;
    cena.ambiente = base.ambiente.clone();
    cena.entidades = region_entities(&plan, escolhida);
    cena.entidades
        .retain(|e| entity_region(e).is_none_or(|r| r == escolhida.coord));
    let hs = &escolhida.relevo.heights;
    let (hmin, hmax) = hs
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &h| {
            (a.min(h), b.max(h))
        });
    let y0 = escolhida.relevo.origin.y;
    cena.sim.bounds = Some(Aabb::new(
        Vec3::new(escolhida.min.x, y0 + hmin - 6.0, escolhida.min.y),
        Vec3::new(escolhida.max.x, y0 + hmax + 40.0, escolhida.max.y),
    ));
    cena.sim.substeps = 8;
    cena.ambiente.grade_clima.celula = 25.0;
    let casa = escolhida.lotes.iter().find(|l| l.prefab == "casa").map_or(
        Vec3::new(escolhida.min.x + 50.0, y0, escolhida.min.y + 50.0),
        |l| l.pos,
    );
    let cam = CameraDef::free("camera", casa + Vec3::new(0.0, 12.0, 25.0));
    cena.entidades
        .push(SceneEntity::new("camera", EntityKind::Camera(cam)).named("Câmera da casa"));
    cena.camera_ativa = Some("camera".into());
    let mut por_tipo: BTreeMap<String, usize> = BTreeMap::new();
    for e in &cena.entidades {
        let k = match &e.kind {
            EntityKind::Gerador { tipo, .. } => format!("gerador:{tipo}"),
            EntityKind::Prefab { caminho, .. } => format!("prefab:{caminho}"),
            outro => outro.name().to_string(),
        };
        *por_tipo.entry(k).or_insert(0) += 1;
    }
    println!("cena da região: {} entidades", cena.entidades.len());
    for (k, n) in &por_tipo {
        println!("  {k:<36} {n}");
    }

    // projeto com os prefabs do modelo
    let pasta = std::env::temp_dir().join(format!("evengia-mundo-gerado-{seed}"));
    let _ = std::fs::remove_dir_all(&pasta);
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let projeto = Project::create_from_template(&pasta, "Mundo gerado", &modelo)?;
    cena.save(&projeto.raiz.join("cenas/regiao.scene.ron"))?;
    let t1 = Instant::now();
    let mut opts = WorldOptions::for_project(&projeto.raiz);
    opts.cena_caminho = Some("cenas/regiao.scene.ron".into());
    let mut w: World = World::from_scene(cena, opts)?;
    println!(
        "\nmundo montado em {:.2} s: {} partículas, {} colisores, {} entidades vivas, {} avisos",
        t1.elapsed().as_secs_f64(),
        w.sim.particles.alive_count(),
        w.sim.colliders.len(),
        w.entities.len(),
        w.diagnosticos.len()
    );
    for d in w.diagnosticos.iter().take(6) {
        println!("  {d}");
    }
    // o que cada tipo virou
    let mut feitos: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for (id, d) in &w.defs {
        let k = match &d.kind {
            EntityKind::Gerador { tipo, .. } => format!("gerador:{tipo}"),
            outro => outro.name().to_string(),
        };
        let e = &w.entities[id];
        let x = feitos.entry(k).or_default();
        x.0 += 1;
        x.1 += e.particulas.len();
        x.2 += e.colisores.len();
    }
    println!("construído (entidades, partículas, colisores):");
    for (k, (n, p, c)) in &feitos {
        println!("  {k:<36} {n:>4} {p:>8} {c:>4}");
    }
    let mut por_material: BTreeMap<String, usize> = BTreeMap::new();
    for i in w.sim.particles.alive() {
        let m = w
            .materiais
            .name(w.sim.particles.material[i as usize])
            .to_string();
        *por_material.entry(m).or_insert(0) += 1;
    }
    let mut mats: Vec<_> = por_material.into_iter().collect();
    mats.sort_by_key(|a| std::cmp::Reverse(a.1));
    println!(
        "partículas por material: {}",
        mats.iter()
            .take(10)
            .map(|(m, n)| format!("{m} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );

    let passos = 120;
    let t2 = Instant::now();
    let mut eventos: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..passos {
        w.step();
        for e in &w.events {
            *eventos.entry(e.tipo.clone()).or_insert(0) += 1;
        }
    }
    let dt = t2.elapsed().as_secs_f64();
    let lod = w.lod_metrics().unwrap_or_default();
    let (_, trans) = w
        .materials_extension()
        .map(|m| m.stats())
        .ok_or("sem materiais")?;
    println!(
        "\n{passos} passos em {:.2} s ({:.1} ms/passo); {} partículas ativas",
        dt,
        dt * 1000.0 / passos as f64,
        w.sim.particles.alive_count()
    );
    println!(
        "níveis de detalhe: {} ativas, {} reduzidas ({} partículas representando {}), {} agregadas, {} em disco, {} trocas (erro de massa máx. {:.2e})",
        lod.ativas,
        lod.reduzidas,
        lod.particulas_reduzidas,
        lod.representadas_reduzidas,
        lod.agregadas,
        lod.em_disco,
        lod.transicoes,
        lod.erro_massa_max
    );
    println!(
        "transições de material: {} trocas, {:.2} kg absorvidos, {:.2} kg evaporados",
        trans.phase_changes, trans.absorbed_kg, trans.evaporated_kg
    );
    println!(
        "eventos: {}",
        eventos
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
