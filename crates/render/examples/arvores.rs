//! Fotos e custo das árvores: as três espécies de perto (3 m), a 15 m e a 60 m, de dia e no fim da
//! tarde, sempre das mesmas câmeras, e o tempo de quadro com 50 delas à vista.
//!
//! ```text
//! arvores --saida <pasta> [--idade 8] [--so perto|quinze|sessenta|adulta]
//! arvores --medir [--quadros 600] [--sem-arvores] [--floresta]
//!     [--vento 20 | --tombar | --jogo] [--espacamento 0.2] [--assentar 480]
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
        c.entidades.push(gerador(
            &format!("arvore_{k}"),
            "arvore",
            Value::from_serialize(&t)?,
            p,
        ));
    }
    let o = WorldOptions {
        materiais: Some(materials::MaterialRegistry::builtin()),
        ..WorldOptions::default()
    };
    Ok(World::from_scene(c, o)?)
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
