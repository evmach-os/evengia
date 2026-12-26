//! Cena `templates/projeto/cenas/mundo_completo.scene.ron` com todas as extensões padrão:
//! terreno gerado com solo de terra na região ativa (parte pintada de areia), pinheiro e rocha
//! dos geradores, forma SDF e modelo glTF das amostras (com os marcadores do arquivo), humano do
//! MPFB em pé com o controlador de equilíbrio e uma nuvem chovendo. Roda 10 s simulados e
//! imprime métricas: partículas por entidade, transições de material, níveis de detalhe,
//! corpo em pé; no fim, recarga a quente de um material e de um asset.
//!
//! `cargo run -p world --example mundo_completo --release` (argumento opcional: segundos).

use std::collections::BTreeMap;
use std::time::Instant;
use world::scene::EntityKind;
use world::{Project, World, WorldOptions};

fn contar<G: world::SceneGame>(w: &World<G>, nome: &str) -> usize {
    let id = w.material_id(nome);
    let p = &w.sim.particles;
    p.alive().filter(|&i| p.material[i as usize] == id).count()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let segundos: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(10);
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-exemplo-mundo-completo");
    let _ = std::fs::remove_dir_all(&pasta);
    let projeto = Project::create_from_template(&pasta, "Mundo completo", &modelo)?;
    let raiz = projeto.raiz.clone();

    let t0 = Instant::now();
    let cena: world::Scene = world::Scene::load(&raiz.join("cenas/mundo_completo.scene.ron"))?;
    let mut opts = WorldOptions::for_project(&raiz);
    opts.cena_caminho = Some("cenas/mundo_completo.scene.ron".into());
    let mut w: World = World::from_scene(cena, opts)?;
    println!(
        "'{}' montado em {:.2} s: {} partículas, {} colisores, {} entidades, extensões {:?}",
        w.scene.nome,
        t0.elapsed().as_secs_f64(),
        w.sim.particles.alive_count(),
        w.sim.colliders.len(),
        w.entities.len(),
        w.extension_names()
    );
    for d in &w.diagnosticos {
        println!("  aviso: {d}");
    }
    println!("\nentidades:");
    for (id, e) in &w.entities {
        let def = &w.defs[id];
        let detalhe = match &def.kind {
            EntityKind::Marcador { tipo, props } => format!("marcador '{tipo}' {props:?}"),
            EntityKind::Gerador { tipo, .. } => format!("gerador '{tipo}'"),
            outro => outro.name().to_string(),
        };
        println!(
            "  {id:<24} {detalhe:<40} {:>6} partículas, {} colisores, corpo {}, y = {:.2}",
            e.particulas.len(),
            e.colisores.len(),
            e.corpo.0,
            e.transform.translation.y
        );
    }
    println!(
        "solo: {} terra, {} areia (pintura 'areal' aplicada ao solo)",
        contar(&w, "terra"),
        contar(&w, "areia")
    );
    let info = w.body_info("humano").ok_or("humano sem corpo")?;
    println!(
        "humano: '{}' {}, {:.2} m, {:.1} kg, {} ossos, {} músculos, controle {}",
        info.nome,
        info.especie,
        info.altura,
        info.massa,
        info.ossos.len(),
        info.musculos.len(),
        info.controle
    );
    let altura0 = info.centro_massa.y;

    let passos_por_s = (1.0 / w.sim.config.dt).round() as u32;
    println!(
        "\n{:>4} {:>6} {:>6} {:>6} {:>7} {:>8} {:>10} {:>9} {:>6} {:>9}",
        "t(s)",
        "gotas",
        "água",
        "lama",
        "trocas",
        "partíc.",
        "LOD a/r/g",
        "cm hum.",
        "apoio",
        "ms/passo"
    );
    let t1 = Instant::now();
    let mut eventos: BTreeMap<String, usize> = BTreeMap::new();
    let mut ultimo = Instant::now();
    for s in 1..=segundos {
        for _ in 0..passos_por_s {
            w.step();
            for e in &w.events {
                *eventos.entry(e.tipo.clone()).or_insert(0) += 1;
            }
        }
        if s % 2 == 0 || s == segundos {
            let lod = w.lod_metrics().unwrap_or_default();
            let hum = w.body_info("humano").ok_or("humano sumiu")?;
            let trocas = w
                .materials_extension()
                .map_or(0, |m| m.stats().1.phase_changes);
            let ms = ultimo.elapsed().as_secs_f64() * 1000.0 / (2 * passos_por_s) as f64;
            ultimo = Instant::now();
            println!(
                "{:>4} {:>6} {:>6} {:>6} {:>7} {:>8} {:>10} {:>9.3} {:>6} {:>9.1}",
                s,
                w.climate.stats.gotas_criadas,
                contar(&w, "agua"),
                contar(&w, "lama"),
                trocas,
                w.sim.particles.alive_count(),
                format!("{}/{}/{}", lod.ativas, lod.reduzidas, lod.agregadas),
                hum.centro_massa.y,
                hum.apoio,
                ms
            );
        }
    }
    let dt = t1.elapsed().as_secs_f64();
    println!(
        "\n{} s simulados em {:.1} s ({:.1} ms/passo)",
        segundos,
        dt,
        dt * 1000.0 / (segundos * passos_por_s) as f64
    );
    let (_, tot) = w
        .materials_extension()
        .map(|m| m.stats())
        .ok_or("sem materiais")?;
    println!(
        "transições: {} trocas de material/fase, {} ignições, {:.2} kg de água absorvidos, {:.2} kg evaporados",
        tot.phase_changes, tot.ignitions, tot.absorbed_kg, tot.evaporated_kg
    );
    let lod = w.lod_metrics().unwrap_or_default();
    println!(
        "níveis de detalhe: {} ativas, {} reduzidas ({} partículas por {} originais), {} agregadas, {} em disco; {} trocas, erro de massa máx. {:.2e}, energia {:.2e}",
        lod.ativas,
        lod.reduzidas,
        lod.particulas_reduzidas,
        lod.representadas_reduzidas,
        lod.agregadas,
        lod.em_disco,
        lod.transicoes,
        lod.erro_massa_max,
        lod.erro_energia_max
    );
    for r in w.lod_regions().iter().take(6) {
        println!(
            "  região {:<10} {:<9} caixa ({:.0},{:.0})..({:.0},{:.0}) {} partículas",
            r.coord.to_string(),
            r.nivel.label(),
            r.caixa.min.x,
            r.caixa.min.z,
            r.caixa.max.x,
            r.caixa.max.z,
            r.particulas
        );
    }
    let hum = w.body_info("humano").ok_or("humano sumiu")?;
    println!(
        "humano: centro de massa {:.3} m (início {:.3}), em pé: {}, apoiado: {}, dor {:.2}, pele {:.1} °C, {} contatos; ativação média {:.3}",
        hum.centro_massa.y,
        altura0,
        !hum.caido && hum.centro_massa.y > altura0 * 0.6,
        hum.apoio,
        hum.dor,
        hum.temperatura_pele,
        hum.contatos,
        hum.ativacoes.iter().sum::<f32>() / hum.ativacoes.len().max(1) as f32
    );
    let (olhos, _) = w.head_eye_pose("humano").ok_or("sem cabeça")?;
    println!(
        "olhos do humano em ({:.2}, {:.2}, {:.2})",
        olhos.x, olhos.y, olhos.z
    );
    println!(
        "eventos: {}",
        eventos
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );

    // ------------------------------------------------------------- recarga a quente
    let terra = raiz.join("materiais/terra.material.ron");
    std::fs::write(
        &terra,
        "Material(version: 1, name: \"terra\", display_name: \"Terra do projeto\", sound: \"terra\",\n\
         physics: (density: 1300.0, stiffness: 0.3, friction: 0.9, cohesion: 0.15, wet_cohesion: 0.6,\n\
         water_absorption: 0.5, specific_heat: 800.0, thermal_conductivity: 0.5, granular: true),\n\
         visual: (color: (0.5, 0.35, 0.2), wet_color: (0.3, 0.2, 0.12)))\n",
    )?;
    let antes = w.material_id("terra");
    let mudancas = w.reload_materials();
    println!(
        "\nrecarga de materiais: {:?}; id da terra {} → {} (estável), atrito agora {:.2}",
        mudancas,
        antes.0,
        w.material_id("terra").0,
        w.sim.materials.get(w.material_id("terra")).friction
    );
    let sdf = raiz.join("assets/amostras/forma.sdf.ron");
    let texto = std::fs::read_to_string(&sdf)?.replace("espacamento: 0.05", "espacamento: 0.08");
    std::fs::write(&sdf, texto)?;
    let n0 = w.entity("bloco_furado").map_or(0, |e| e.particulas.len());
    let ids = w.reload_asset("assets/amostras/forma.sdf.ron");
    let n1 = w.entity("bloco_furado").map_or(0, |e| e.particulas.len());
    println!(
        "recarga do asset forma.sdf.ron: entidades reconstruídas {ids:?}; partículas {n0} → {n1}"
    );
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
