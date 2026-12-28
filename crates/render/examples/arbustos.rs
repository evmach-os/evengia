//! Fotos de um projeto por câmeras dadas, sem janela e com os scripts desligados.
//!
//! ```text
//! arbustos <projeto> <vistas.txt> <pasta>
//! arbustos --passar <projeto> <pasta> x y z ax ay az fov   a entidade `gente` anda 10 s em +X; um PNG por quadro
//! arbustos --medir-cenas <antes> <depois> <vistas>   quanto a segunda versão custa a mais
//! arbustos --medir [--quadros 200]   300 arbustos de cenário na vista, com e sem eles
//! ```
//!
//! Cada linha das vistas: `nome hora x y z ax ay az fov` (olho, alvo e ângulo em graus).

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::Vec3;
use render::{
    CameraPose, ExtractCache, ExtractOptions, Projection, QualityPreset, Renderer, extract_scene,
};
use std::path::PathBuf;

type Erro = Box<dyn std::error::Error>;

/// Chão e, se `com`, 300 arbustos de cenário de 4 a 60 m da câmera: três espécies, quatro sementes de cada.
fn mundo_da_medida(com: bool) -> Result<world::World, Erro> {
    use generators::{TreeParams, TreeSpecies};
    use world::{EntityKind, Scene, SceneEntity, Value};
    let gerador = |id: &str, tipo: &str, params: Value| {
        let tipo = tipo.into();
        SceneEntity::new(id, EntityKind::Gerador { tipo, params })
    };
    let mut c: Scene = Scene::new("medida", sim_core::Dim::D3);
    let terra = Value::map_from([("material", "terra")]);
    c.entidades.push(gerador("chao", "plano", terra));
    for k in 0..if com { 300usize } else { 0 } {
        let z = 4.0 + 56.0 * (k as f32 / 299.0).powf(0.7);
        let x = ((k as f32 * 0.618_034).fract() - 0.5) * 1.3 * z;
        let p = TreeParams {
            especie: [
                TreeSpecies::Samambaia,
                TreeSpecies::Azaleia,
                TreeSpecies::Aveleira,
            ][k % 3],
            seed: 1 + (k / 3 % 4) as u64,
            ..TreeParams::default()
        };
        let params = Value::from_serialize(&p)?;
        c.entidades
            .push(gerador(&format!("a{k}"), "arvore_cenario", params).at(Vec3::new(x, 0.0, -z)));
    }
    Ok(world::World::from_scene(c, world::WorldOptions::default())?)
}

fn medir() -> Result<(), Erro> {
    let ctx = render::criar_contexto(render::placa::nome_do_ambiente().as_deref())?;
    println!("placa: {}", ctx.info.name);
    let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    r.set_quality(QualityPreset::Alta);
    let (device, queue) = (r.device().clone(), r.queue().clone());
    let args: Vec<String> = std::env::args().collect();
    let encolhe: u32 = (args.iter().position(|a| a == "--encolhe"))
        .and_then(|i| args.get(i + 1)?.parse().ok())
        .unwrap_or(1);
    // numa tela minúscula sobra só o custo dos vértices
    let (largo, alto) = (1920 / encolhe, 1080 / encolhe);
    let alvo = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("medida"),
        size: wgpu::Extent3d {
            width: largo,
            height: alto,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let vista = alvo.create_view(&wgpu::TextureViewDescriptor::default());
    let quadros: usize = (args.iter().position(|a| a == "--quadros"))
        .and_then(|i| args.get(i + 1)?.parse().ok())
        .unwrap_or(200);
    let mundos = [mundo_da_medida(false)?, mundo_da_medida(true)?];
    let mut caches = [ExtractCache::default(), ExtractCache::default()];
    // sem, com, sem, com: a placa esquenta igual para os dois
    let mut tempos: [Vec<render::TempoEtapas>; 2] = Default::default();
    let mut extrair: [Vec<f64>; 2] = Default::default();
    let mut vertices = 0usize;
    for bloco in 0..6 {
        let q = bloco % 2;
        for k in 0..quadros + 30 {
            let a = k as f32 * 0.004;
            let pose = CameraPose::look_at(
                Vec3::new(a.sin() * 1.5, 1.7, 0.0),
                Vec3::new(0.0, 1.2, -20.0),
                Vec3::Y,
                Projection::Perspectiva {
                    fov: 50f32.to_radians(),
                    near: 0.05,
                    far: 2000.0,
                },
            );
            let opts = ExtractOptions {
                esperar: k < 2,
                ..ExtractOptions::default()
            }
            .with_camera(&pose);
            let t = std::time::Instant::now();
            let mut s = extract_scene(&mundos[q], &opts, &mut caches[q]);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            s.environment.time_of_day = 11.0;
            s.environment.cloud_cover = 0.2;
            if q == 1 {
                vertices = s.objetos.iter().map(|o| o.malha.vertices().len()).sum();
            }
            r.render(&s, &pose, &vista, largo, alto)?;
            let fim = queue.submit([]);
            let _ = device.poll(wgpu::PollType::Wait {
                submission_index: Some(fim),
                timeout: None,
            });
            if k >= 30 {
                extrair[q].push(ms);
                if let Some(t) = r.last_stats().etapas {
                    tempos[q].push(t);
                }
            }
        }
    }
    let meio = |v: Vec<f64>| -> f64 {
        let mut v = v;
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    println!(
        "{vertices} vértices nos arbustos, {} quadros medidos",
        tempos[1].len()
    );
    for (nome, f) in [
        ("total", (|t| t.total()) as fn(&render::TempoEtapas) -> f64),
        ("sombras", |t| t.sombras),
        ("opaca", |t| t.opaca),
    ] {
        let [sem, com] = [0, 1].map(|q| meio(tempos[q].iter().map(f).collect()));
        println!(
            "{nome}: sem {sem:.3} ms, com {com:.3} ms, arbustos {:.3} ms",
            com - sem
        );
    }
    let [sem, com] = extrair.map(meio);
    println!("extração na CPU: sem {sem:.2} ms, com {com:.2} ms");
    Ok(())
}

/// Dez segundos a 30 quadros por segundo.
fn passar() -> Result<(), Erro> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let [projeto, pasta, resto @ ..] = args.as_slice() else {
        return Err("faltam o projeto e a pasta".into());
    };
    let n: Vec<f32> = resto.iter().map(|v| v.parse()).collect::<Result<_, _>>()?;
    let [x, y, z, ax, ay, az, fov] = n[..] else {
        return Err("faltam a câmera e o ângulo".into());
    };
    std::fs::create_dir_all(pasta)?;
    let mut cfg = EngineConfig::new(projeto, EngineMode::Editor);
    cfg.scripts = ScriptHostMode::Off;
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    eng.step(90);
    let mut r = Renderer::new_headless()?;
    r.set_quality(QualityPreset::Alta);
    let mut cache = ExtractCache::default();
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
    for k in 0..300 {
        for _ in 0..2 {
            let anda = world::ext::rigidos::comando_velocidade("gente", Vec3::X * 1.7);
            eng.apply_input(anda).map_err(|e| e.to_string())?;
            eng.step(1);
        }
        let opts = ExtractOptions {
            esperar: k == 0,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut s = extract_scene(eng.world(), &opts, &mut cache);
        s.environment.time_of_day = 15.0;
        s.environment.cloud_cover = 0.2;
        let img = r.render_to_rgba(&s, &pose, 1280, 720)?;
        img.save(format!("{pasta}/{k:03}.png"))?;
    }
    let fim = eng.world().entities["gente"].transform.translation;
    println!("gente parou em {fim}");
    Ok(())
}

/// Duas versões de um projeto, das mesmas câmeras: quanto a segunda custa a mais na placa.
fn medir_cenas() -> Result<(), Erro> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let [antes, depois, vistas] = args.as_slice() else {
        return Err("faltam os dois projetos e as vistas".into());
    };
    let ctx = render::criar_contexto(render::placa::nome_do_ambiente().as_deref())?;
    let mut motores = Vec::new();
    for p in [antes, depois] {
        let mut cfg = EngineConfig::new(p, EngineMode::Editor);
        cfg.scripts = ScriptHostMode::Off;
        let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
        eng.step(60);
        motores.push((eng, ExtractCache::default()));
    }
    let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    r.set_quality(QualityPreset::Alta);
    let (device, queue) = (r.device().clone(), r.queue().clone());
    let alvo = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("medida"),
        size: wgpu::Extent3d {
            width: 1920,
            height: 1080,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let vista = alvo.create_view(&wgpu::TextureViewDescriptor::default());
    for linha in std::fs::read_to_string(vistas)?.lines() {
        let mut c = linha.split_whitespace();
        let Some(nome) = c.next() else { continue };
        let n: Vec<f32> = c.map(|v| v.parse()).collect::<Result<_, _>>()?;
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
        let mut tempos: [Vec<f64>; 2] = Default::default();
        for bloco in 0..8 {
            let (eng, cache) = &mut motores[bloco % 2];
            for k in 0..90 {
                let opts = ExtractOptions {
                    esperar: k < 2,
                    ..ExtractOptions::default()
                }
                .with_camera(&pose);
                let mut s = extract_scene(eng.world(), &opts, cache);
                s.environment.time_of_day = hora;
                r.render(&s, &pose, &vista, 1920, 1080)?;
                let fim = queue.submit([]);
                let _ = device.poll(wgpu::PollType::Wait {
                    submission_index: Some(fim),
                    timeout: None,
                });
                if let Some(t) = r.last_stats().etapas.filter(|_| k >= 30) {
                    tempos[bloco % 2].push(t.total());
                }
            }
        }
        let [a, b] = tempos.map(|mut v| {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
        });
        println!(
            "CENA;{nome};antes {a:.3} ms;depois {b:.3} ms;a mais {:.3} ms",
            b - a
        );
    }
    Ok(())
}

fn main() -> Result<(), Erro> {
    if std::env::args().any(|a| a == "--medir-cenas") {
        return medir_cenas();
    }
    if std::env::args().any(|a| a == "--medir") {
        return medir();
    }
    if std::env::args().any(|a| a == "--passar") {
        return passar();
    }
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
