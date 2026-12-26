//! Ferramenta de autoria: mede o custo do passo de uma cena de projeto com e sem cada extensão
//! (materiais, lod, navegação), para achar o que pesa antes de mexer na cena.
//!
//! `cargo run -p exemplos-verif --release --example perfil_cena -- <projeto> [cena] [passos]`
//!
//! Com `--vazao`, roda uma vez só e imprime quanta água as nascentes puseram na cena.

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use std::time::Instant;
use world::DefaultExtensions;

fn medir(
    projeto: &str,
    cena: Option<&str>,
    passos: u32,
    rotulo: &str,
    ajustar: &dyn Fn(&mut EngineConfig),
) -> anyhow::Result<()> {
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless);
    if let Some(c) = cena {
        cfg = cfg.with_scene(c);
    }
    cfg.scripts = ScriptHostMode::Off;
    ajustar(&mut cfg);
    let t0 = Instant::now();
    let mut e = Engine::open(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let abrir = t0.elapsed().as_secs_f64();
    let t1 = Instant::now();
    for _ in 0..passos {
        e.step_once();
    }
    let dt = t1.elapsed().as_secs_f64();
    println!(
        "{rotulo:<28} abrir {abrir:>6.2} s | {passos} passos em {dt:>7.2} s = {:>7.2} ms/passo ({:>6.1} passos/s) | {} partículas, {} extensões: {}",
        dt * 1000.0 / passos as f64,
        passos as f64 / dt,
        e.world().sim.particles.alive_count(),
        e.world().extension_names().len(),
        e.world().extension_names().join(",")
    );
    Ok(())
}

/// Partículas que as nascentes criaram e a vazão que isso dá, ao longo de `passos`.
fn vazao(projeto: &str, cena: Option<&str>, passos: u32) -> anyhow::Result<()> {
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless);
    if let Some(c) = cena {
        cfg = cfg.with_scene(c);
    }
    cfg.scripts = ScriptHostMode::Off;
    let mut e = Engine::open(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let t0 = e.world().sim.time;
    for _ in 0..passos {
        e.step_once();
    }
    let w = e.world();
    let t = w.sim.time - t0;
    let r = w
        .climate
        .config
        .raio_gota
        .max(world::climate::RAIO_NASCENTE) as f64;
    let n = w.climate.stats.nascente_criadas;
    let litros = n as f64 * 4.0 / 3.0 * std::f64::consts::PI * r.powi(3) * 1000.0;
    println!(
        "nascentes: {n} partículas em {t:.1} s = {:.1} L/s; {} partículas vivas no fim",
        litros / t,
        w.sim.particles.alive_count()
    );
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let projeto = a
        .first()
        .ok_or_else(|| anyhow::anyhow!("uso: perfil_cena <projeto> [cena] [passos]"))?
        .clone();
    let cena = a.get(1).filter(|s| s.ends_with(".ron")).cloned();
    let passos: u32 = a.iter().skip(1).find_map(|s| s.parse().ok()).unwrap_or(120);
    let c = cena.as_deref();
    // Partículas por entidade (as 12 maiores).
    {
        let mut cfg = EngineConfig::new(&projeto, EngineMode::Headless);
        if let Some(c) = c {
            cfg = cfg.with_scene(c);
        }
        cfg.scripts = ScriptHostMode::Off;
        let e = Engine::open(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
        let w = e.world();
        let mut v: Vec<(usize, String)> = w
            .entities
            .iter()
            .map(|(id, x)| (x.particulas.len(), id.clone()))
            .collect();
        v.sort_by(|a, b| b.cmp(a));
        println!(
            "{} partículas vivas; por entidade: {}",
            w.sim.particles.alive_count(),
            v.iter()
                .take(12)
                .map(|(n, id)| format!("{id} {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if a.iter().any(|x| x == "--so-contar") {
        return Ok(());
    }
    if a.iter().any(|x| x == "--vazao") {
        return vazao(&projeto, c, passos);
    }
    medir(&projeto, c, passos, "tudo ligado", &|_| {})?;
    medir(&projeto, c, passos, "sem navegação", &|cfg| {
        cfg.navegacao = None
    })?;
    medir(&projeto, c, passos, "sem lod", &|cfg| {
        cfg.padrao = DefaultExtensions {
            lod: false,
            ..DefaultExtensions::all()
        }
    })?;
    medir(&projeto, c, passos, "sem materiais (transições)", &|cfg| {
        cfg.padrao = DefaultExtensions {
            materiais: false,
            ..DefaultExtensions::all()
        }
    })?;
    medir(&projeto, c, passos, "sem navegação nem lod", &|cfg| {
        cfg.navegacao = None;
        cfg.padrao = DefaultExtensions {
            lod: false,
            ..DefaultExtensions::all()
        };
    })?;
    Ok(())
}
