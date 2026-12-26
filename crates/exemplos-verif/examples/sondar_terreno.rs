//! Ferramenta de autoria: monta a cena de um projeto (sem rodar) e imprime a altura do chão
//! (colisores: terreno, mapa de alturas, planos, caixas) numa grade, para posicionar à mão
//! marcadores, gatilhos, lagos e nascentes sobre o terreno gerado.
//!
//! `cargo run -p exemplos-verif --release --example sondar_terreno -- <projeto> [cena] [passo_m] [x0 x1 z0 z1]`
//!
//! Exemplo: `... -- exemplos/fase-3d cenas/vale.scene.ron 2 -20 20 -20 20`.
//!
//! `... -- <projeto> <cena> --corte <z> <x0> <x1> <segundos...>`: roda a cena e imprime, em cada tempo, um corte
//! em `z` com o chão, o topo e o raio das partículas de líquido e de material solto e a altura da superfície
//! desenhada, para ver quem para antes da margem. Usa a placa de vídeo. A água longe da câmera da cena adormece.

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::{Quat, Vec3};
use render::{
    CameraPose, ExtractCache, ExtractOptions, Projection, QualityPreset, RenderScene, Renderer,
    extract_scene,
};
use sim_core::Phase;
use sim_lod::TerrainHeight;
use world::ext::lod::ColliderTerrain;

/// Lado do pixel do corte da superfície desenhada, m.
const PIXEL: f32 = 0.05;

/// Altura da superfície do líquido como o renderer a desenha, a cada [`PIXEL`] de `x0` a `x1` em `z`: vista de cima
/// só com o líquido, subindo o plano distante; a coluna deixa de aparecer quando ele passa da superfície.
fn desenhada(
    r: &mut Renderer,
    w: &world::World<game::GameRules>,
    z: f32,
    (x0, x1): (f32, f32),
    (y0, y1): (f32, f32),
) -> anyhow::Result<Vec<Option<f32>>> {
    let meio = Vec3::new((x0 + x1) * 0.5, y1 + 5.0, z);
    let mut pose = CameraPose {
        position: meio,
        rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        ..CameraPose::default()
    };
    let opts = ExtractOptions {
        grama: 0.0,
        horizonte: false,
        ..ExtractOptions::default().with_camera(&pose)
    };
    let inteira = extract_scene(w, &opts, &mut ExtractCache::new());
    let cena = RenderScene {
        particles: (inteira.particles.iter())
            .filter(|p| p.kind.e_liquido())
            .copied()
            .collect(),
        solidos: inteira.solidos.clone(),
        reconstruct_liquids: true,
        ..RenderScene::default()
    };
    let vazia = RenderScene::default();
    let (larg, alt) = (((x1 - x0) / PIXEL).round() as u32, 48);
    let mut topo = vec![None; larg as usize];
    let mut y = y0;
    while y < y1 {
        pose.projection = Projection::Ortografica {
            meia_altura: alt as f32 * PIXEL * 0.5,
            near: 0.1,
            far: meio.y - y,
        };
        let com = r.render_to_rgba(&cena, &pose, larg, alt)?;
        let sem = r.render_to_rgba(&vazia, &pose, larg, alt)?;
        for (i, h) in topo.iter_mut().enumerate() {
            let (p, q) = (
                com.get_pixel(i as u32, alt / 2),
                sem.get_pixel(i as u32, alt / 2),
            );
            if (0..3).any(|c| p.0[c].abs_diff(q.0[c]) > 6) {
                *h = Some(y);
            }
        }
        y += 0.02;
    }
    Ok(topo)
}

fn corte(
    projeto: &str,
    cena: &str,
    z: f32,
    (x0, x1): (f32, f32),
    tempos: &[f32],
) -> anyhow::Result<()> {
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless).with_scene(cena);
    cfg.scripts = ScriptHostMode::Off;
    let mut e = Engine::open(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut r = Renderer::new_headless()?;
    r.set_quality(QualityPreset::Alta);
    for t in tempos {
        while (e.world().sim.time as f32) < *t {
            e.step_once();
        }
        imprimir_corte(&mut r, e.world(), z, (x0, x1))?;
    }
    Ok(())
}

fn imprimir_corte(
    r: &mut Renderer,
    w: &world::World<game::GameRules>,
    z: f32,
    (x0, x1): (f32, f32),
) -> anyhow::Result<()> {
    let sim = &w.sim;
    let chao = ColliderTerrain::from_sim(sim);
    let p = &sim.particles;
    // partículas numa faixa de 0,3 m para cada lado do corte
    let na_faixa: Vec<usize> = (0..p.pos.len() as u32)
        .filter(|i| p.is_alive(*i))
        .map(|i| i as usize)
        .filter(|i| {
            let q = p.pos[*i];
            (q.z - z).abs() < 0.3 && q.x > x0 - 1.0 && q.x < x1 + 1.0
        })
        .collect();
    let liquidas = || {
        (na_faixa.iter())
            .copied()
            .filter(|i| p.phase[*i] == Phase::Liquid)
    };
    let (y0, y1) = liquidas().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), i| {
        (a.min(p.pos[i].y), b.max(p.pos[i].y + p.radius[i]))
    });
    println!(
        "\ncorte em z = {z}, t = {:.1} s (alturas, raio e vão em m; velocidade em m/s), {} partículas líquidas na faixa",
        sim.time,
        liquidas().count()
    );
    let desenho = if y0 < y1 {
        desenhada(r, w, z, (x0, x1), (y0 - 0.5, y1 + 0.5))?
    } else {
        Vec::new()
    };
    println!(
        "      x   chão   gotas  raio  vão/raio quantas  veloc desenhada (desenhada-gotas)/raio    solto  raio"
    );
    let passo = 0.25;
    for k in 0..=((x1 - x0) / passo) as u32 {
        let x = x0 + k as f32 * passo;
        let h = chao.height_at(x, z);
        let em_cima = |i: &usize| (p.pos[*i].x - x).abs() <= p.radius[*i];
        let topo = |fase: Phase| {
            (na_faixa.iter().copied())
                .filter(|i| p.phase[*i] == fase && em_cima(i))
                .max_by(|a, b| {
                    (p.pos[*a].y + p.radius[*a]).total_cmp(&(p.pos[*b].y + p.radius[*b]))
                })
                .map(|i| (p.pos[i].y + p.radius[i], p.radius[i]))
        };
        let superficie = (desenho.get((k as f32 * passo / PIXEL).round() as usize))
            .copied()
            .flatten();
        print!("{x:>7.2} {h:>6.2}");
        let agua = topo(Phase::Liquid);
        match agua {
            Some((y, raio)) => {
                let n = liquidas().filter(em_cima).count();
                let v = liquidas()
                    .filter(em_cima)
                    .map(|i| p.vel[i].length())
                    .sum::<f32>()
                    / n as f32;
                print!(
                    " {y:>7.2} {raio:>5.3} {:>9.1} {n:>7} {v:>6.2}",
                    (y - h) / raio
                );
            }
            None => print!("       -     -         -       0      -"),
        }
        match (superficie, agua) {
            (Some(s), Some((y, raio))) => print!(" {s:>9.2} {:>23.1}", (s - y) / raio),
            (Some(s), None) => print!(" {s:>9.2}                       -"),
            _ => print!("         -                       -"),
        }
        match topo(Phase::Solid) {
            Some((y, raio)) => println!(" {y:>8.2} {raio:>5.3}"),
            None => println!("        -     -"),
        }
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let projeto = a.first().ok_or_else(|| {
        anyhow::anyhow!("uso: sondar_terreno <projeto> [cena] [passo] [x0 x1 z0 z1]")
    })?;
    let cena = a.get(1).cloned();
    if a.get(2).is_some_and(|x| x == "--corte") {
        let n: Vec<f32> = a[3..].iter().filter_map(|x| x.parse().ok()).collect();
        let [z, x0, x1, ref tempos @ ..] = n[..] else {
            anyhow::bail!(
                "uso: sondar_terreno <projeto> <cena> --corte <z> <x0> <x1> <segundos...>"
            );
        };
        return corte(
            projeto,
            cena.as_deref().unwrap_or_default(),
            z,
            (x0, x1),
            tempos,
        );
    }
    let passo: f32 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(2.0);
    let num = |i: usize, p: f32| a.get(i).and_then(|s| s.parse().ok()).unwrap_or(p);
    let (x0, x1, z0, z1) = (num(3, -20.0), num(4, 20.0), num(5, -20.0), num(6, 20.0));
    let raiz = std::path::Path::new(projeto);
    let proj = world::Project::open(raiz)?.0;
    let rel = cena.unwrap_or_else(|| proj.manifesto.cena_inicial.clone());
    let s: world::Scene<game::GameRules> = world::Scene::load(&proj.resolve(&rel)?)?;
    let mut opts = world::WorldOptions::for_project(&proj.raiz);
    opts.cena_caminho = Some(rel.clone());
    let w = world::World::from_scene(s, opts)?;
    let t = ColliderTerrain::from_sim(&w.sim);
    print!("   z\\x ");
    let mut x = x0;
    while x <= x1 + 1e-3 {
        print!("{x:>6.0}");
        x += passo;
    }
    println!();
    let mut z = z0;
    while z <= z1 + 1e-3 {
        print!("{z:>7.1}");
        let mut x = x0;
        while x <= x1 + 1e-3 {
            print!("{:>6.2}", t.height_at(x, z));
            x += passo;
        }
        println!();
        z += passo;
    }
    println!(
        "{} partículas, {} colisores, {} entidades",
        w.sim.particles.alive_count(),
        w.sim.colliders.len(),
        w.entities.len()
    );
    Ok(())
}
