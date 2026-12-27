//! Fotos e custo das árvores: as três espécies de perto (3 m), a 15 m e a 60 m, de dia e no fim da
//! tarde, sempre das mesmas câmeras, e o tempo de quadro com 50 delas à vista.
//!
//! ```text
//! arvores --saida <pasta> [--idade 8] [--so perto|quinze|sessenta|adulta]
//! arvores --medir [--quadros 600] [--sem-arvores] [--floresta]
//!     [--vento 20 | --tombar | --jogo] [--espacamento 0.2] [--assentar 480]
//! arvores --fogo <pasta> [--vento 3] [--espacamento 0.1] [--folha folha_seca]   copa seca acesa num ponto, no meio, aos 0, 5, 15, 30 e 60 s
//! arvores --madeira <pasta> [--projeto <raiz>] [--tempos 0,30,60]   tora fina e grossa acesas numa ponta
//! arvores --fardo <pasta> [--projeto <raiz>] [--feno grama]   fardo comprido aceso só na ponta esquerda
//! arvores --fogueira <pasta>   seis toras acesas no pé, a cada 3 s
//! arvores --casa <pasta> [--projeto <raiz>]   casinha de madeira acesa por dentro, aos 0, 20, 40 e 60 s
//! arvores --esqueletos
//! arvores --maduras [--idade 30]   partículas, custo e o que saiu do lugar, por espaçamento
//! ```
//!
//! A placa sai de `EVENGIA_PLACA`; sem ela, a mais potente.

use generators::{TreeParams, TreeSpecies};
use glam::Vec3;
use render::{
    CameraPose, ExtractCache, ExtractOptions, Projection, QualityPreset, Renderer, extract_scene,
};
use sim_core::{Aabb, Dim};
use std::path::{Path, PathBuf};
use std::time::Instant;
use world::quadro::RitmoQuadro;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

type Erro = Box<dyn std::error::Error>;

const ESPECIES: [TreeSpecies; 3] = [
    TreeSpecies::Carvalho,
    TreeSpecies::Pinheiro,
    TreeSpecies::Betula,
];

fn arg(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == nome)?;
    args.get(i + 1).cloned()
}

fn tem(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

fn mundo(arvores: &[(TreeSpecies, f32, u64, Vec3)]) -> Result<World, Erro> {
    mundo_com(arvores, 0.0)
}

/// Mundo de terra com uma árvore em cada ponto.
fn mundo_com(arvores: &[(TreeSpecies, f32, u64, Vec3)], espacamento: f32) -> Result<World, Erro> {
    let mut c = Scene::new("Árvores", Dim::D3);
    c.seed = 3;
    let lado = if tem("--floresta") { 220.0 } else { 80.0 };
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-lado, -1.0, -lado),
        Vec3::new(lado, 40.0, lado),
    ));
    if let Some(v) = arg("--vento").and_then(|v| v.parse().ok()) {
        c.ambiente.vento.direcao = Vec3::X;
        c.ambiente.vento.velocidade = v;
    }
    let gerador = |id: &str, tipo: &str, params: Value, p: Vec3| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
        .at(p)
    };
    c.entidades.push(gerador(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
        Vec3::ZERO,
    ));
    for (k, &(especie, idade_anos, seed, p)) in arvores.iter().enumerate() {
        let t = TreeParams {
            especie,
            idade_anos,
            seed,
            folhas_por_ponta: 1,
            espacamento,
            ..TreeParams::default()
        };
        let mut v = Value::from_serialize(&t)?;
        if tem("--fogo")
            && let Value::Map(m) = &mut v
        {
            m.insert("umidade".into(), Value::Float(0.1));
            if let Some(folha) = arg("--folha") {
                m.insert("material_folha".into(), Value::from(folha.as_str()));
            }
        }
        c.entidades
            .push(gerador(&format!("arvore_{k}"), "arvore", v, p));
    }
    let o = if arg("--projeto").is_some() {
        do_projeto()
    } else {
        WorldOptions {
            materiais: Some(materials::MaterialRegistry::builtin()),
            ..WorldOptions::default()
        }
    };
    Ok(World::from_scene(c, o)?)
}

/// Opções do mundo com as regras e os materiais do projeto em `--projeto`, se houver.
fn do_projeto() -> WorldOptions {
    WorldOptions {
        raiz: arg("--projeto").map(PathBuf::from),
        ..WorldOptions::default()
    }
}

fn camera(olho: Vec3, alvo: Vec3) -> CameraPose {
    CameraPose::look_at(
        olho,
        alvo,
        Vec3::Y,
        Projection::Perspectiva {
            fov: 50f32.to_radians(),
            near: 0.05,
            far: 2000.0,
        },
    )
}

fn renderer() -> Result<Renderer, Erro> {
    let ctx = render::criar_contexto(render::placa::nome_do_ambiente().as_deref())?;
    println!("placa: {}", ctx.info.name);
    let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    r.set_quality(QualityPreset::Alta);
    Ok(r)
}

fn fotos(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let idade: f32 = arg("--idade").and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let so = arg("--so");
    let lugares: Vec<_> = ESPECIES
        .iter()
        .enumerate()
        .map(|(k, &e)| {
            (
                e,
                idade,
                11 + k as u64,
                Vec3::new((k as f32 - 1.0) * 6f32.max(idade * 0.55), 0.0, 0.0),
            )
        })
        .collect();
    let mut w = mundo(&lugares)?;
    println!("{} partículas", w.sim.particles.alive_count());
    // o custo das três acordadas, na CPU, e depois de repousarem
    for fase in ["acordadas", "depois de 5 s"] {
        let t = Instant::now();
        w.step_n(60);
        println!(
            "  física ({fase}): {:.2} ms por passo",
            t.elapsed().as_secs_f64() * 1000.0 / 60.0
        );
        w.step_n(240);
    }
    let mut r = renderer()?;
    let mut cache = ExtractCache::new();
    let mut vistas = Vec::new();
    for (e, _, _, p) in &lugares {
        vistas.push((
            format!("perto-{e:?}").to_lowercase(),
            camera(*p + Vec3::new(0.9, 1.6, 2.9), *p + Vec3::Y * 1.6),
        ));
        vistas.push((
            format!("tronco-{e:?}").to_lowercase(),
            camera(*p + Vec3::new(-0.7, 0.9, 1.0), *p + Vec3::Y * 0.45),
        ));
        // de quem está debaixo dela e olha para cima
        let copa = e.height_at_age(idade) * 0.7;
        vistas.push((
            format!("debaixo-{e:?}").to_lowercase(),
            camera(
                *p + Vec3::new(-0.9, 0.4, 1.1),
                *p + Vec3::new(0.3, copa, -0.3),
            ),
        ));
    }
    let maior = ESPECIES.iter().map(|e| e.height_at_age(idade));
    let alto = maior.fold(0.0, f32::max) * 0.45;
    for (nome, d) in [("quinze", 15.0), ("sessenta", 60.0)] {
        vistas.push((
            nome.into(),
            camera(Vec3::new(1.5, 1.7, d), Vec3::Y * alto.min(d * 0.35)),
        ));
    }
    for (hora, luz) in [(11.0, "dia"), (17.4, "tarde")] {
        for (nome, pose) in &vistas {
            if so.as_ref().is_some_and(|s| !nome.starts_with(s.as_str())) {
                continue;
            }
            let opts = ExtractOptions {
                esperar: true,
                ..ExtractOptions::default()
            }
            .with_camera(pose);
            let mut s = extract_scene(&w, &opts, &mut cache);
            s.environment.time_of_day = hora;
            s.environment.cloud_cover = 0.2;
            let png = r.render_to_png(&s, pose, 1600, 900)?;
            let arquivo = pasta.join(format!("{nome}-{luz}.png"));
            std::fs::write(&arquivo, &png)?;
            let m = cache.mesh_stats();
            println!(
                "{}: {} triângulos, {} segmentos, {} folhas",
                arquivo.display(),
                m.triangles,
                m.tree_segments,
                m.leaves
            );
        }
    }
    Ok(())
}

/// O quinto de baixo da copa esquenta a 900 °C e o fogo segue sozinho.
fn fogo(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let mut r = renderer()?;
    for e in ESPECIES {
        let espacamento = arg("--espacamento").map_or(Ok(0.1), |v| v.parse())?;
        let mut w = mundo_com(&[(e, 8.0, 21, Vec3::ZERO)], espacamento)?;
        w.step_n(30);
        let folha = (w.materiais).id(arg("--folha").as_deref().unwrap_or("folha"));
        let p = &w.sim.particles;
        let mut f: Vec<usize> = (p.alive().map(|i| i as usize))
            .filter(|&i| p.material[i] == folha)
            .collect();
        let meio = f.iter().map(|&i| p.pos[i]).sum::<Vec3>() / f.len().max(1) as f32;
        let centro = (f.iter().map(|&i| p.pos[i]))
            .min_by(|a, b| a.distance(meio).total_cmp(&b.distance(meio)))
            .ok_or("árvore sem folha")?;
        f.retain(|&i| p.pos[i].distance(centro) < 0.8);
        for &i in &f {
            w.sim.wake(i as u32);
            w.sim.particles.temperature[i] = 900.0;
        }
        let alto = e.height_at_age(8.0);
        let mut cache = ExtractCache::new();
        let mut antes = 0;
        for s in [0u32, 5, 15, 30, 60] {
            // o primeiro passo já acende
            w.step_n((s * 60 - antes).max(1));
            antes = s * 60;
            let pose = camera(
                Vec3::new(alto * 0.25, alto * 0.35, alto * 1.15),
                Vec3::Y * alto * 0.42,
            );
            let opts = ExtractOptions {
                esperar: true,
                ..ExtractOptions::default()
            }
            .with_camera(&pose);
            let mut q = extract_scene(&w, &opts, &mut cache);
            q.environment.time_of_day = 11.0;
            q.environment.cloud_cover = 0.2;
            let nome = format!("{e:?}-{s:02}.png").to_lowercase();
            std::fs::write(pasta.join(nome), r.render_to_png(&q, &pose, 720, 900)?)?;
            let p = &w.sim.particles;
            let cinza = w.materiais.id("cinza");
            let c: Vec<usize> = (p.alive().map(|i| i as usize))
                .filter(|&i| p.material[i] == cinza)
                .collect();
            println!(
                "fogo;{e:?};{s};estado {};ainda folha {};ardendo {};cinza {};no chão {}",
                w.state_hash_hex(),
                p.alive()
                    .filter(|&i| p.material[i as usize] == folha)
                    .count(),
                p.alive()
                    .filter(|&i| p.flags[i as usize].contains(sim_core::ParticleFlags::BURNING))
                    .count(),
                c.len(),
                c.iter().filter(|&&i| p.pos[i].y < 0.2).count()
            );
        }
    }
    Ok(())
}

/// Fardo de 12 colunas com a ponta esquerda a 450 °C, a cada 2 s por 40 s. As regras e os materiais do
/// projeto dado somam-se aos da engine.
fn fardo(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let mut r = renderer()?;
    let feno = arg("--feno").unwrap_or_else(|| "grama".into());
    let mut c = Scene::new("Fardo", Dim::D3);
    c.seed = 3;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)));
    let gerador = |id: &str, tipo: &str, params: Value, p: Vec3| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
        .at(p)
    };
    c.entidades.push(gerador(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
        Vec3::ZERO,
    ));
    let mut v = std::collections::BTreeMap::new();
    v.insert("material".to_string(), Value::from_serialize(&feno)?);
    v.insert(
        "tamanho".to_string(),
        Value::from_serialize(&Vec3::new(2.41, 0.81, 0.61))?,
    );
    v.insert("raio".to_string(), Value::from_serialize(&0.1f32)?);
    v.insert("rigido".to_string(), Value::from_serialize(&true)?);
    c.entidades.push(gerador(
        "fardo",
        "bloco",
        Value::from_serialize(&v)?,
        Vec3::Y * 0.41,
    ));
    let o = WorldOptions {
        raiz: arg("--projeto").map(PathBuf::from),
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(c, o)?;
    w.step_n(30);
    let id = w.materiais.id(&feno);
    let p = &w.sim.particles;
    let todas: Vec<usize> = (p.alive().map(|i| i as usize))
        .filter(|&i| p.material[i] == id)
        .collect();
    let x0 = todas.iter().map(|&i| p.pos[i].x).fold(f32::MAX, f32::min);
    let ponta: Vec<usize> = (todas.iter().copied())
        .filter(|&i| p.pos[i].x < x0 + 0.1)
        .collect();
    for i in ponta {
        w.sim.wake(i as u32);
        w.sim.particles.temperature[i] = 450.0;
    }
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(0.0, 1.2, 3.4), Vec3::Y * 0.4);
    for s in (0..=40).step_by(2) {
        w.step_n(if s == 0 { 1 } else { 120 });
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut q = extract_scene(&w, &opts, &mut cache);
        q.environment.time_of_day = 11.0;
        q.environment.cloud_cover = 0.2;
        let nome = format!("{feno}-{s:02}.png");
        std::fs::write(pasta.join(nome), r.render_to_png(&q, &pose, 640, 400)?)?;
        let p = &w.sim.particles;
        println!(
            "fardo;{feno};{s};ardendo {};ainda feno {}",
            p.alive()
                .filter(|&i| p.flags[i as usize].contains(sim_core::ParticleFlags::BURNING))
                .count(),
            p.alive().filter(|&i| p.material[i as usize] == id).count()
        );
    }
    Ok(())
}

/// Seis toras cruzadas, com as de baixo a 700 °C.
fn fogueira(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let mut r = renderer()?;
    let mut c = Scene::new("Fogueira", Dim::D3);
    c.seed = 3;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)));
    let gerador = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    c.entidades.push(gerador(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
    ));
    for k in 0..6 {
        let lado = if k % 2 == 0 { -0.25 } else { 0.25 };
        let ao_longo = (k / 2) % 2 == 0;
        let y = 0.1 + (k / 2) as f32 * 0.2;
        let v = Value::map_from([
            ("material", Value::from("madeira")),
            (
                "tamanho",
                Value::from_serialize(&Vec3::new(1.01, 0.21, 0.21))?,
            ),
            ("raio", Value::Float(0.05)),
            ("rigido", Value::Bool(true)),
            ("umidade", Value::Float(0.05)),
        ]);
        let mut e = gerador(&format!("tora{k}"), "bloco", v).at(if ao_longo {
            Vec3::new(0.0, y, lado)
        } else {
            Vec3::new(lado, y, 0.0)
        });
        if !ao_longo {
            e.transform.rotation = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        }
        c.entidades.push(e);
    }
    let mut w: World = World::from_scene(c, do_projeto())?;
    w.step_n(30);
    let quentes: Vec<u32> = (w.sim.particles.alive())
        .filter(|&i| w.sim.particles.pos[i as usize].y < 0.2)
        .collect();
    for i in quentes {
        w.sim.wake(i);
        w.sim.particles.temperature[i as usize] = 700.0;
    }
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(1.6, 1.3, 2.8), Vec3::Y * 0.7);
    for s in (0..=30).step_by(3) {
        w.step_n(if s == 0 { 1 } else { 180 });
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut q = extract_scene(&w, &opts, &mut cache);
        q.environment.time_of_day = 11.0;
        q.environment.cloud_cover = 0.2;
        let foto = r.render_to_png(&q, &pose, 640, 560)?;
        std::fs::write(pasta.join(format!("fogueira-{s:02}.png")), foto)?;
        let p = &w.sim.particles;
        println!(
            "fogueira;{s};estado {};ardendo {}",
            w.state_hash_hex(),
            p.alive()
                .filter(|&i| p.flags[i as usize].contains(sim_core::ParticleFlags::BURNING))
                .count()
        );
    }
    Ok(())
}

/// Uma tora fina (10 cm) e uma grossa (30 cm), com 1,5 m, acesas na ponta esquerda.
fn madeira(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let mut r = renderer()?;
    let mut c = Scene::new("Madeira", Dim::D3);
    c.seed = 3;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-10.0), Vec3::splat(10.0)));
    let gerador = |id: &str, tipo: &str, params: Value, p: Vec3| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
        .at(p)
    };
    let terra = Value::map_from([("material", "terra")]);
    c.entidades
        .push(gerador("chao", "plano", terra, Vec3::ZERO));
    for (id, g, z) in [("fina", 0.1f32, 0.7f32), ("grossa", 0.3, -0.5)] {
        let v = Value::map_from([
            ("material", Value::from("madeira")),
            (
                "tamanho",
                Value::from_serialize(&Vec3::new(1.51, g + 0.01, g + 0.01))?,
            ),
            ("raio", Value::Float(0.05)),
            ("rigido", Value::Bool(true)),
            ("umidade", Value::Float(0.05)),
        ]);
        let p = Vec3::new(0.0, g * 0.5 + 0.01, z);
        c.entidades.push(gerador(id, "bloco", v, p));
    }
    let o = WorldOptions {
        raiz: arg("--projeto").map(PathBuf::from),
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(c, o)?;
    w.step_n(30);
    let ids = ["madeira", "brasa", "cinza"].map(|m| w.materiais.id(m));
    let toras: Vec<(&str, Vec<usize>, f32)> = (["fina", "grossa"].into_iter())
        .map(|id| {
            let v: Vec<usize> = (w.entities[id].particulas.iter())
                .map(|&i| i as usize)
                .collect();
            let m = v.iter().map(|&i| w.sim.particles.radius[i].powi(3)).sum();
            (id, v, m)
        })
        .collect();
    for i in toras.iter().flat_map(|t| t.1.iter().copied()) {
        if w.sim.particles.pos[i].x < -0.5 {
            w.sim.wake(i as u32);
            w.sim.particles.temperature[i] = 700.0;
        }
    }
    let tempos: Vec<u32> = (arg("--tempos").unwrap_or_else(|| "0,15,30,60,120,240,360".into()))
        .split(',')
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(0.0, 1.3, 2.7), Vec3::new(0.0, 0.05, 0.0));
    let mut antes = 0;
    for s in tempos {
        while antes < s {
            w.step_n(300.min((s - antes) * 60));
            antes += (s - antes).min(5);
            let p = &w.sim.particles;
            for (id, v, m0) in &toras {
                let n = |m: usize| {
                    (v.iter())
                        .filter(|&&i| p.is_alive(i as u32) && p.material[i] == ids[m])
                        .count()
                };
                let arde = (v.iter())
                    .filter(|&&i| p.flags[i].contains(sim_core::ParticleFlags::BURNING))
                    .count();
                let m: f32 = v.iter().map(|&i| p.radius[i].powi(3)).sum();
                println!(
                    "madeira;{id};{antes};madeira {};brasa {};cinza {};ardendo {arde};volume {:.2}",
                    n(0),
                    n(1),
                    n(2),
                    m / m0
                );
            }
        }
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut q = extract_scene(&w, &opts, &mut cache);
        q.environment.time_of_day = 11.0;
        q.environment.cloud_cover = 0.2;
        let foto = r.render_to_png(&q, &pose, 640, 480)?;
        std::fs::write(pasta.join(format!("madeira-{s:03}.png")), foto)?;
        println!("madeira;{s};estado {}", w.state_hash_hex());
    }
    Ok(())
}

/// Casinha de madeira do gerador com o assoalho aceso no meio da sala.
fn casa(pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let mut r = renderer()?;
    let mut c = Scene::new("Casa", Dim::D3);
    c.seed = 3;
    let gerador = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let spec = generators::ConstrucaoSpec {
        material: "madeira".into(),
        comprimento: 2.6,
        largura: 2.4,
        altura: 2.2,
        com_chamine: false,
        seed: 7,
        ..generators::ConstrucaoSpec::default()
    };
    c.entidades = vec![
        gerador("chao", "plano", Value::map_from([("material", "terra")])),
        gerador("casa", "construcao", Value::from_serialize(&spec)?),
    ];
    let mut w: World = World::from_scene(c, do_projeto())?;
    w.step_n(30);
    let quentes: Vec<u32> = (w.sim.particles.alive())
        .filter(|&i| w.sim.particles.pos[i as usize].distance(Vec3::Y * 0.5) < 0.9)
        .collect();
    let madeira = w.materiais.id("madeira");
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(3.2, 2.6, 4.6), Vec3::Y * 1.1);
    let mut antes = 0;
    for s in [0u32, 20, 40, 60] {
        while antes < s {
            for &i in quentes.iter() {
                let p = &mut w.sim.particles;
                if p.is_alive(i) && p.material[i as usize] == madeira {
                    p.temperature[i as usize] = p.temperature[i as usize].max(900.0);
                }
            }
            w.step_n(60);
            antes += 1;
        }
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut q = extract_scene(&w, &opts, &mut cache);
        q.environment.time_of_day = 11.0;
        q.environment.cloud_cover = 0.2;
        let foto = r.render_to_png(&q, &pose, 640, 560)?;
        std::fs::write(pasta.join(format!("casa-{s:02}.png")), foto)?;
        println!("casa;{s};estado {}", w.state_hash_hex());
    }
    Ok(())
}

fn resumo(nome: &str, v: &mut [f64]) {
    v.sort_by(f64::total_cmp);
    let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!(
        "  {nome:<24} mediana {:6.3}  p95 {:6.3} ms",
        p(0.5),
        p(0.95)
    );
}

/// Corta todos os troncos a 80 cm e empurra.
fn cortar(w: &mut World) {
    let p = &w.sim.particles;
    let y = |i: u32| p.pos[i as usize].y - 0.8;
    let ks: Vec<usize> = (w.sim.constraints.distance.iter().enumerate())
        .filter(|(_, d)| y(d.a) * y(d.b) <= 0.0)
        .map(|(k, _)| k)
        .collect();
    w.sim.break_distances(&ks);
    for i in 0..w.sim.particles.pos.len() {
        let h = w.sim.particles.pos[i].y;
        if h > 0.8 && w.sim.particles.inv_mass[i] > 0.0 {
            w.sim.particles.vel[i].x += h * 0.5;
        }
    }
}

/// 50 árvores entre 6 e 60 m (`--floresta`: 200 até 200 m), câmera andando devagar.
fn medir() -> Result<(), Erro> {
    let quadros: usize = arg("--quadros").and_then(|v| v.parse().ok()).unwrap_or(600);
    let mut lugares = Vec::new();
    for k in 0..50usize {
        let (linha, col) = (k / 10, k % 10);
        let z = -(6.0 + linha as f32 * 11.0);
        let x = (col as f32 - 4.5) * (2.2 + linha as f32 * 1.3) + (k * 7 % 5) as f32 * 0.4;
        let idade = [6.0, 8.0, 5.0][k / 3 % 3];
        lugares.push((ESPECIES[k % 3], idade, 100 + k as u64, Vec3::new(x, 0.0, z)));
    }
    let floresta = tem("--floresta");
    if floresta {
        lugares.clear();
        for k in 0..200usize {
            let z = 6.0 + 194.0 * (k as f32 / 199.0).powf(0.7);
            let x = ((k as f32 * 0.618_034).fract() - 0.5) * 1.3 * z;
            let idade = [6.0, 8.0, 5.0][k / 3 % 3];
            lugares.push((
                ESPECIES[k % 3],
                idade,
                100 + k as u64,
                Vec3::new(x, 0.0, -z),
            ));
        }
    }
    if tem("--sem-arvores") {
        lugares.clear();
    }
    // o mundo anda durante a medida quando há o que se mexer
    let anda = tem("--vento") || tem("--tombar") || tem("--jogo");
    let mut w = if floresta || anda {
        mundo_com(&lugares, 0.2)?
    } else {
        mundo(&lugares)?
    };
    println!("{} partículas", w.sim.particles.alive_count());
    let passos = arg("--assentar").and_then(|v| v.parse().ok());
    w.step_n(passos.unwrap_or(if floresta { 2 } else { 30 }));
    // como no jogo: quem simula publica o quadro, e a extração só o lê
    let mut publicador = world::quadro::Publicador::default();
    publicador.publicar(&w, RitmoQuadro::default(), None);
    if tem("--tombar") {
        cortar(&mut w);
    }
    let mut r = renderer()?;
    let mut cache = ExtractCache::new();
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
    let mut v: [Vec<f64>; 13] = Default::default();
    for k in 0..quadros + 60 {
        let a = k as f32 * 0.004;
        let pose = camera(
            Vec3::new(a.sin() * 2.0, 1.7, 0.0),
            Vec3::new(0.0, 2.2, -20.0),
        );
        let opts = ExtractOptions {
            esperar: k == 0,
            // entre dois passos, como a tela mais rápida que a física
            alpha: Some(if anda { 0.5 } else { 1.0 }),
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        if anda {
            w.step();
        }
        let t = Instant::now();
        if anda {
            publicador.publicar(&w, RitmoQuadro::default(), None);
        }
        let publicar = t.elapsed().as_secs_f64() * 1000.0;
        let par = publicador.vitrine().par();
        let t = Instant::now();
        let mut s = render::extract_quadro(&par, &opts, &mut cache);
        let extrair = t.elapsed().as_secs_f64() * 1000.0;
        s.environment.time_of_day = 11.0;
        s.environment.cloud_cover = 0.2;
        r.render(&s, &pose, &vista, 1920, 1080)?;
        let fim = queue.submit([]);
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: Some(fim),
            timeout: None,
        });
        let st = *r.last_stats();
        if k == quadros {
            println!("  {} triângulos na cena", cache.mesh_stats().triangles);
        }
        if let (true, Some(g), Some(e)) = (k >= 60, st.gpu_ms, st.etapas) {
            let (x, m) = (*cache.stats(), cache.mesh_stats());
            let resto = x.total_ms - x.particles_ms - x.overlays_ms - x.static_ms - m.total_ms;
            let soma = m.skin_ms + m.pieces_ms + m.outside_ms + m.solids_ms;
            for (v, x) in v.iter_mut().zip([
                g,
                e.sombras,
                e.opaca,
                extrair,
                publicar,
                x.particles_ms,
                resto,
                m.skin_ms,
                m.pieces_ms,
                m.outside_ms,
                m.solids_ms,
                m.total_ms - soma,
                st.cpu_ms,
            ]) {
                v.push(x);
            }
        }
        cache.recycle(s);
    }
    if v[0].is_empty() {
        return Err("a placa não mede o tempo".into());
    }
    for (nome, v) in [
        "gpu",
        "sombras",
        "opaca",
        "extração",
        "publicar (outra thread)",
        "  partículas",
        "  resto",
        "  corpos",
        "  plantas",
        "  fora",
        "  soltos",
        "  cobertura",
        "render (cpu)",
    ]
    .iter()
    .zip(&mut v)
    {
        resumo(nome, v);
    }
    Ok(())
}

fn esqueletos() -> Result<(), Erro> {
    for especie in ESPECIES {
        for idade_anos in [1.0, 5.0, 6.0, 8.0, 14.0, 30.0] {
            for espacamento in [0.0, 0.2] {
                let p = TreeParams {
                    especie,
                    idade_anos,
                    espacamento,
                    folhas_por_ponta: 1,
                    ..TreeParams::default()
                };
                let t = generators::generate_tree(&p)?;
                let v = generators::tree::tree_visual(&t, &p);
                println!(
                    "{especie:?} {idade_anos} anos, passo {:.3}: {:.2} m, copa {:.2} m, DAP {:.1} cm, {} galhos, {} segmentos, {} pontas, {} folhas, {} partículas",
                    t.spacing,
                    t.skeleton.height(),
                    t.skeleton.crown_radius(),
                    t.skeleton.dbh * 100.0,
                    t.skeleton.branch_count,
                    v.segments.len(),
                    t.skeleton.leaf_tips.len(),
                    v.leaves.len(),
                    t.asset.particles.len()
                );
            }
        }
    }
    Ok(())
}

/// Quantas células a madeira de raio até `corte` ou maior ocupa numa retícula de passo `s`.
fn celulas(t: &generators::TreeSkeleton, s: f32, corte: f32) -> usize {
    let mut v = std::collections::BTreeSet::new();
    let cel = |p: Vec3| (p / s).floor().as_ivec3().to_array();
    for g in t.segments.iter().filter(|g| g.ra.max(g.rb) >= corte) {
        let (ab, r) = (g.b - g.a, g.ra.max(g.rb));
        for q in 0..=(ab.length() / (s * 0.5)).ceil() as u32 {
            let p = g.a + ab * (q as f32 * s * 0.5 / ab.length().max(1e-4)).min(1.0);
            v.insert(cel(p));
            let n = (r / s).ceil() as i32;
            for (i, j, k) in
                (-n..=n).flat_map(|i| (-n..=n).flat_map(move |j| (-n..=n).map(move |k| (i, j, k))))
            {
                let c = (cel(p + Vec3::new(i as f32, j as f32, k as f32) * s)
                    .map(|x| x as f32 + 0.5))
                .map(|x| x * s);
                if (Vec3::from_array(c) - p).length() <= r {
                    v.insert(cel(Vec3::from_array(c)));
                }
            }
        }
    }
    v.len()
}

/// Uma árvore por vez: partículas, custo da física e quem saiu do lugar sozinho.
fn maduras() -> Result<(), Erro> {
    let idade: f32 = arg("--idade").and_then(|v| v.parse().ok()).unwrap_or(30.0);
    let so: Option<f32> = arg("--passo").and_then(|v| v.parse().ok());
    for (n, especie) in ESPECIES.into_iter().enumerate() {
        let esqueleto = generators::tree::grow_tree(&TreeParams {
            especie,
            idade_anos: idade,
            seed: 11 + n as u64,
            ..TreeParams::default()
        })?;
        for s in [0.2, 0.3] {
            let conta: Vec<_> = [0.0, 0.015, 0.025, 0.04]
                .iter()
                .map(|&c| format!("raio >= {:.1} cm: {}", c * 100.0, celulas(&esqueleto, s, c)))
                .collect();
            println!(
                "{especie:?} {idade} anos, estimativa a {s} m: {}",
                conta.join(", ")
            );
        }
        for passo in [0.0, 0.2, 0.3, 0.4] {
            if so.is_some_and(|q| q != passo) {
                continue;
            }
            let mut w = mundo_com(&[(especie, idade, 11 + n as u64, Vec3::ZERO)], passo)?;
            let antes = w.sim.particles.pos.clone();
            let mut tempos = Vec::new();
            for parte in [60, 240, 60] {
                let t = Instant::now();
                w.step_n(parte);
                tempos.push(t.elapsed().as_secs_f64() * 1000.0 / f64::from(parte));
            }
            let p = &w.sim.particles;
            let mut fora: Vec<(f32, usize)> = (antes.iter().enumerate())
                .map(|(k, a)| (a.distance(p.pos[k]), k))
                .filter(|x| x.0 > 0.4)
                .collect();
            fora.sort_by(|a, b| b.0.total_cmp(&a.0));
            println!(
                "{especie:?} {idade} anos, passo {passo}: {} partículas, {:.2} ms acordada, {:.2} ms aos 6 s, {} fora do lugar",
                p.alive_count(),
                tempos[0],
                tempos[2],
                fora.len()
            );
            for &(d, k) in fora.iter().take(6) {
                println!(
                    "    {k}: material {:?}, de {} para {} ({d:.2} m)",
                    p.material[k], antes[k], p.pos[k]
                );
            }
            let alto = (0..antes.len()).max_by(|&a, &b| p.pos[a].y.total_cmp(&p.pos[b].y));
            if let Some(k) = alto {
                println!(
                    "    a mais alta: {k}, material {:?}, em {} (nasceu em {})",
                    p.material[k], p.pos[k], antes[k]
                );
            }
        }
    }
    Ok(())
}

fn main() -> Result<(), Erro> {
    if tem("--esqueletos") {
        return esqueletos();
    }
    // a física sempre na CPU: a escolha automática muda com a máquina ocupada, e o antes e o depois
    // assentariam em poses diferentes
    let _ = sim_core::gpu::enable_shared(false);
    if let Some(p) = arg("--fogo") {
        return fogo(Path::new(&p));
    }
    if let Some(p) = arg("--madeira") {
        return madeira(Path::new(&p));
    }
    if let Some(p) = arg("--casa") {
        return casa(Path::new(&p));
    }
    if let Some(p) = arg("--fogueira") {
        return fogueira(Path::new(&p));
    }
    if let Some(p) = arg("--fardo") {
        return fardo(Path::new(&p));
    }
    if tem("--maduras") {
        return maduras();
    }
    if tem("--medir") {
        return medir();
    }
    fotos(&PathBuf::from(
        arg("--saida").ok_or("diga --saida <pasta>")?,
    ))
}
