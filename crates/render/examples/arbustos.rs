//! Fotos de um projeto por câmeras dadas, sem janela e com os scripts desligados.
//!
//! ```text
//! arbustos <projeto> <vistas.txt> <pasta>
//! ```
//!
//! Cada linha das vistas: `nome hora x y z ax ay az fov` (olho, alvo e ângulo em graus).

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::Vec3;
use render::{
    CameraPose, ExtractCache, ExtractOptions, Projection, QualityPreset, Renderer, extract_scene,
};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let [projeto, vistas, pasta] = args.as_slice() else {
        return Err("uso: arbustos <projeto> <vistas.txt> <pasta>".into());
    };
    std::fs::create_dir_all(pasta)?;
    let mut cfg = EngineConfig::new(projeto, EngineMode::Editor);
    cfg.scripts = ScriptHostMode::Off;
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    println!("{} partículas", eng.world().sim.particles.alive_count());
    eng.step(120);
    let mut r = Renderer::new_headless()?;
    r.set_quality(QualityPreset::Alta);
    let mut cache = ExtractCache::default();
    for linha in std::fs::read_to_string(vistas)?.lines() {
        let p: Vec<&str> = linha.split_whitespace().collect();
        let [nome, resto @ ..] = p.as_slice() else {
            continue;
        };
        let n: Vec<f32> = resto.iter().map(|v| v.parse()).collect::<Result<_, _>>()?;
        let [hora, x, y, z, ax, ay, az, fov] = n[..] else {
            return Err(format!("vista incompleta: {linha}").into());
        };
        let pose = CameraPose::look_at(
            Vec3::new(x, y, z),
            Vec3::new(ax, ay, az),
            Vec3::Y,
            Projection::Perspectiva {
                fov: fov.to_radians(),
                near: 0.05,
                far: 2000.0,
            },
        );
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        // a primeira extração pede as malhas, a segunda as tem prontas
        extract_scene(eng.world(), &opts, &mut cache);
        let mut s = extract_scene(eng.world(), &opts, &mut cache);
        s.environment.time_of_day = hora;
        s.environment.cloud_cover = 0.2;
        // a suavização entre quadros ainda traz a vista anterior: espera ela sair
        for _ in 0..24 {
            r.render_to_rgba(&s, &pose, 1600, 900)?;
        }
        let png = r.render_to_png(&s, &pose, 1600, 900)?;
        std::fs::write(pasta.join(format!("{nome}.png")), png)?;
        println!("{nome}: {} triângulos", cache.mesh_stats().triangles);
    }
    Ok(())
}
