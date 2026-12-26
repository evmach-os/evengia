//! Exemplo: recarga a quente. Cria uma pasta de projeto temporária que sobrescreve a `agua`
//! da biblioteca padrão, observa a pasta e mostra a tabela do `Sim` mudando sem reiniciar:
//! edição válida, edição com erro (recusada, mantém a anterior), material novo (id no fim),
//! regra nova e remoção do arquivo (volta ao padrão).
//!
//! `cargo run -p materials --example recarga`

use materials::{Change, MaterialLibrary, TransitionEngine, material_to_ron};
use sim_core::{ParticleDesc, Phase, Sim, SimConfig, Vec3};
use std::path::Path;
use std::time::{Duration, Instant};

/// Espera o observador notar a mudança (até 3 s) e devolve as mudanças.
fn esperar(lib: &mut MaterialLibrary) -> Vec<Change> {
    let t0 = Instant::now();
    loop {
        let ch = lib.reload_if_changed();
        if !ch.is_empty() || t0.elapsed() > Duration::from_secs(3) {
            return ch;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}

/// Escreve de forma atômica (temporário + renomear) para o observador ver o arquivo inteiro.
fn escrever(path: &Path, texto: &str) {
    let tmp = path.with_extension("tmp");
    if let Err(e) = std::fs::write(&tmp, texto).and_then(|_| std::fs::rename(&tmp, path)) {
        eprintln!("não foi possível escrever {}: {e}", path.display());
    }
}

fn mostrar(lib: &MaterialLibrary, sim: &Sim, rotulo: &str) {
    let id = lib.id("agua");
    let p = sim.materials.get(id);
    println!(
        "  [{rotulo}] tabela do Sim: {} materiais; agua (id {}) densidade {:.0} kg/m³, \
         viscosidade {:.2}, calor específico {:.0}",
        sim.materials.len(),
        id.0,
        p.density,
        p.viscosity,
        p.specific_heat
    );
}

fn imprimir(ch: &[Change]) {
    if ch.is_empty() {
        println!("  (nenhuma mudança detectada)");
    }
    for c in ch {
        println!("  mudança: {c}");
        if let Change::Rejected { diagnostics, .. } = c {
            for d in diagnostics {
                println!("    {d}");
            }
        }
    }
}

fn main() {
    let proj = std::env::temp_dir().join(format!("evengia_recarga_{}", std::process::id()));
    let mats = proj.join("materiais");
    if let Err(e) = std::fs::create_dir_all(mats.join("regras")) {
        eprintln!("não foi possível criar {}: {e}", mats.display());
        return;
    }
    // o projeto começa com uma cópia da água padrão
    let base = MaterialLibrary::builtin();
    let mut agua = base.registry().get(base.id("agua")).clone();
    let arquivo = mats.join("agua.material.ron");
    match material_to_ron(&agua) {
        Ok(t) => escrever(&arquivo, &t),
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    }
    let mut lib = MaterialLibrary::load_with_builtin(&[&mats]);
    match lib.watch() {
        Ok(()) => println!("observando {}", mats.display()),
        Err(e) => println!("sem observador ({e}); usando varredura por data"),
    }
    let mut sim = Sim::new(SimConfig::default());
    lib.sync_table(&mut sim);
    let id_agua = lib.id("agua");
    let gotas: Vec<u32> = (0..10)
        .map(|k| {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(k as f32 * 0.1, 1.0, 0.0),
                radius: 0.04,
                material: id_agua,
                phase: Phase::Liquid,
                ..ParticleDesc::default()
            })
        })
        .collect();
    let mut eng = TransitionEngine::from_library(&lib);
    mostrar(&lib, &sim, "início");

    println!();
    println!("1) edição válida: água mais viscosa e salobra");
    agua.physics.viscosity = 0.35;
    agua.physics.density = 1025.0;
    if let Ok(t) = material_to_ron(&agua) {
        escrever(&arquivo, &t);
    }
    let ch = esperar(&mut lib);
    imprimir(&ch);
    lib.sync_table(&mut sim);
    mostrar(&lib, &sim, "depois");
    println!(
        "  partículas continuam com o mesmo id: {}",
        gotas
            .iter()
            .all(|&i| sim.particles.material[i as usize] == id_agua)
    );

    println!();
    println!("2) edição com erro (densidade negativa e calor específico zero)");
    let ruim = material_to_ron(&agua)
        .unwrap_or_default()
        .replace("density: 1025.0", "density: -3.0")
        .replace("specific_heat: 4186.0", "specific_heat: 0.0");
    escrever(&arquivo, &ruim);
    let ch = esperar(&mut lib);
    imprimir(&ch);
    lib.sync_table(&mut sim);
    mostrar(&lib, &sim, "mantido");

    println!();
    println!("3) material novo no projeto");
    let mut salgada = agua.clone();
    salgada.name = "agua_salgada".to_string();
    salgada.display_name = "Água salgada".to_string();
    salgada.physics.melting_point = -2.0;
    salgada.physics.density = 1030.0;
    salgada.visual.color = [0.12, 0.35, 0.70];
    if let Ok(t) = material_to_ron(&salgada) {
        escrever(&mats.join("agua_salgada.material.ron"), &t);
    }
    // a água boa volta também
    if let Ok(t) = material_to_ron(&agua) {
        escrever(&arquivo, &t);
    }
    let mut ch = esperar(&mut lib);
    std::thread::sleep(Duration::from_millis(200));
    ch.extend(lib.reload_if_changed());
    imprimir(&ch);
    lib.sync_table(&mut sim);
    println!(
        "  agua_salgada tem id {} (no fim da tabela de {} materiais)",
        lib.id("agua_salgada").0,
        sim.materials.len()
    );

    println!();
    println!("4) regra nova do projeto: água salgada congela a -2 °C");
    escrever(
        &mats.join("regras").join("mar.ron"),
        r#"RuleSet(
    version: 1,
    rules: [
        (
            name: "agua_salgada_congela",
            materials: ["agua_salgada"],
            when: [BelowMelting(0.0)],
            then: [Become(material: "gelo", latent_heat: -300000.0)],
        ),
    ],
)
"#,
    );
    let ch = esperar(&mut lib);
    imprimir(&ch);
    if ch.iter().any(|c| matches!(c, Change::RulesUpdated { .. })) {
        eng.set_rules(lib.rules().clone());
        println!(
            "  motor de transições com {} regras (regra nova presente: {})",
            eng.rules().rules.len(),
            eng.rules().get("agua_salgada_congela").is_some()
        );
    }

    println!();
    println!("5) apagando o arquivo da água do projeto: volta a valer a padrão");
    let _ = std::fs::remove_file(&arquivo);
    let ch = esperar(&mut lib);
    imprimir(&ch);
    lib.sync_table(&mut sim);
    mostrar(&lib, &sim, "padrão");

    sim.step();
    let dt = sim.config.dt;
    eng.apply(&mut sim, lib.registry(), dt);
    println!();
    println!(
        "simulação segue rodando: passo {}, {} partículas",
        sim.step_index,
        sim.particles.alive_count()
    );
    let _ = std::fs::remove_dir_all(&proj);
}
