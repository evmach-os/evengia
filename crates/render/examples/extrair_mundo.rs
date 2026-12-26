//! Extração `World` → `RenderScene`: monta os mundos das cenas do modelo de projeto
//! (`templates/projeto/cenas/*.scene.ron`), roda alguns passos, extrai e grava PNGs pela câmera
//! ativa da cena e por uma câmera em órbita (e, na cena 3D, nas visualizações de temperatura,
//! tensão e vento). Por fim mede a extração com ~100 mil partículas.
//!
//! `cargo run -p render --example extrair_mundo --release`

use glam::Vec3;
use render::{
    CameraPose, CameraRig, CameraSwitcher, DebugView, ExtractCache, ExtractOptions, Renderer,
    WorldCameraView, active_camera_pose, extract_scene, overview_pose,
};
use sim_core::{ParticleDesc, Phase};
use std::path::{Path, PathBuf};
use std::time::Instant;
use world::camera::{CameraDef, CameraMode, OrbitCenter};
use world::{Scene, World, WorldOptions};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn pasta_prints() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-render/prints");
    let _ = std::fs::create_dir_all(&p);
    p
}

/// Extrai várias vezes e devolve (primeira em ms, média das seguintes em ms).
fn medir_extracao(
    world: &World,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
) -> (render::RenderScene, f64, f64) {
    let t = Instant::now();
    let mut cena = extract_scene(world, opts, cache);
    let primeira = ms(t);
    let n = 10;
    let t = Instant::now();
    for _ in 0..n {
        cache.recycle(cena);
        cena = extract_scene(world, opts, cache);
    }
    (cena, primeira, ms(t) / n as f64)
}

fn print(
    renderer: &mut Renderer,
    cena: &render::RenderScene,
    pose: &CameraPose,
    nome: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let t = Instant::now();
    let png = renderer.render_to_png(cena, pose, 1280, 720)?;
    let tempo = ms(t);
    let st = renderer.last_stats();
    std::fs::write(pasta_prints().join(format!("{nome}.png")), &png)?;
    println!(
        "    print {nome}.png: {tempo:.1} ms (opacas {}, gás {}, água {} tri, estático {} tri)",
        st.opaque_particles, st.gas_particles, st.water_triangles, st.terrain_triangles
    );
    Ok(())
}

fn camera_orbita(world: &World) -> CameraDef {
    let centro = overview_pose(world);
    // centro do enquadramento geral: onde a pose geral olha
    let alvo = centro.position + centro.forward() * 22.0;
    CameraDef {
        id: "orbita_extra".into(),
        name: "Órbita".into(),
        mode: CameraMode::Orbit {
            center: OrbitCenter::Point(Vec3::new(alvo.x, 0.0, alvo.z)),
            radius: 22.0,
            height: 10.0,
            speed_deg_s: 30.0,
        },
        fov_deg: 55.0,
        near: 0.05,
        far: 800.0,
    }
}

fn rodar_cena(
    raiz: &Path,
    arquivo: &str,
    nome: &str,
    renderer: &mut Renderer,
) -> Result<World, Box<dyn std::error::Error>> {
    println!("== {arquivo}");
    let scene = Scene::<()>::load(&raiz.join(arquivo))?;
    let mut opcoes = WorldOptions::for_project(raiz);
    opcoes.cena_caminho = Some(arquivo.into());
    // biblioteca padrão da engine embutida no crate `materials` (o carregador de pasta do
    // `world` ainda não lê o formato `Material(...)` dos arquivos da biblioteca)
    opcoes.materiais = Some(materials::MaterialRegistry::builtin());
    let t = Instant::now();
    let mut world = World::from_scene(scene, opcoes)?;
    println!(
        "    mundo montado em {:.0} ms: {} partículas, {} colisores, {} entidades, {} avisos",
        ms(t),
        world.sim.particles.alive_count(),
        world.sim.colliders.len(),
        world.entities.len(),
        world.diagnosticos.len()
    );
    let t = Instant::now();
    world.step_n(120);
    println!(
        "    120 passos em {:.0} ms ({}; {} partículas)",
        ms(t),
        world.clock.label(),
        world.sim.particles.alive_count()
    );

    let mut rig = CameraRig::new();
    let mut troca = CameraSwitcher::new("");
    let pose = active_camera_pose(&world, &mut rig, &mut troca, 1.0 / 60.0);
    println!(
        "    câmera ativa '{}' em ({:.1}, {:.1}, {:.1})",
        troca.active(),
        pose.position.x,
        pose.position.y,
        pose.position.z
    );
    let mut cache = ExtractCache::new();
    let mut opts = ExtractOptions::default().with_camera(&pose);
    // destaque de seleção na primeira entidade com partículas
    if let Some(e) = world.entities.values().find(|e| !e.particulas.is_empty()) {
        opts.selected.insert(e.id.clone());
        println!("    selecionada: '{}'", e.id);
    }
    let (cena, primeira, media) = medir_extracao(&world, &opts, &mut cache);
    let st = *cache.stats();
    println!(
        "    extração: {primeira:.2} ms na primeira (estático {:.2} ms, {} tri), {media:.3} ms nas seguintes | {} partículas, ambiente {:.1} h dia {:.0} nuvens {:.2} chuva {:.2} névoa {:.2}",
        st.static_ms,
        st.static_triangles,
        st.particles,
        cena.environment.time_of_day,
        cena.environment.day_of_year,
        cena.environment.cloud_cover,
        cena.environment.rain,
        cena.environment.fog,
    );
    print(renderer, &cena, &pose, &format!("mundo_{nome}_ativa"))?;

    let orbita = camera_orbita(&world);
    let view = WorldCameraView::new(&world);
    let mut pose_orbita = rig.evaluate(&orbita, &view, 0.0);
    for _ in 0..60 {
        pose_orbita = rig.evaluate(&orbita, &view, 1.0 / 30.0);
    }
    let opts_orbita = ExtractOptions::default().with_camera(&pose_orbita);
    let cena = extract_scene(&world, &opts_orbita, &mut cache);
    print(
        renderer,
        &cena,
        &pose_orbita,
        &format!("mundo_{nome}_orbita"),
    )?;

    if let Some(nuvem) = world.climate.nuvens.first() {
        // a nuvem de chuva da cena (fonte do clima), vista de baixo
        let alvo = Vec3::new(nuvem.centro.x, nuvem.altitude * 0.55, nuvem.centro.y);
        let pose = CameraPose::look_at(
            Vec3::new(alvo.x - 14.0, 3.0, alvo.z + 26.0),
            alvo,
            Vec3::Y,
            render::Projection::Perspectiva {
                fov: 60f32.to_radians(),
                near: 0.05,
                far: 800.0,
            },
        );
        let o = ExtractOptions::default().with_camera(&pose);
        let cena = extract_scene(&world, &o, &mut cache);
        println!(
            "    nuvem '{}': umidade {:.2}, chovendo {}, chuva no céu {:.2}",
            nuvem.id,
            nuvem.humidity(),
            nuvem.chovendo,
            cena.environment.rain
        );
        print(renderer, &cena, &pose, &format!("mundo_{nome}_nuvem"))?;
    }

    if world.sim.config.dim == sim_core::Dim::D3 {
        for view in [DebugView::Temperatura, DebugView::Tensao, DebugView::Vento] {
            let o = opts_orbita.clone().with_debug_view(view);
            let t = Instant::now();
            let cena = extract_scene(&world, &o, &mut cache);
            println!(
                "    extração '{}' {:.2} ms ({} linhas de restrição, {} vetores de vento)",
                view.nome(),
                ms(t),
                cache.stats().constraint_lines,
                cena.overlays.wind.len()
            );
            renderer.set_debug_view(view);
            print(
                renderer,
                &cena,
                &pose_orbita,
                &format!("mundo_{nome}_{}", view.nome()),
            )?;
        }
        renderer.set_debug_view(DebugView::Nenhuma);
    }
    Ok(world)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let mut renderer = Renderer::new_headless()?;
    let mut world3d = rodar_cena(&raiz, "cenas/inicial.scene.ron", "inicial", &mut renderer)?;
    rodar_cena(
        &raiz,
        "cenas/inicial_2d.scene.ron",
        "inicial_2d",
        &mut renderer,
    )?;

    // ~100 mil partículas: um bloco de areia de 46³ ao lado da cena 3D (sem passos)
    println!("== extração com ~100 mil partículas");
    let areia = world3d.material_id("areia");
    let n = 46;
    let r = 0.05;
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                world3d.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(9.0, r, 6.0) + Vec3::new(i as f32, j as f32, k as f32) * 2.0 * r,
                    radius: r,
                    material: areia,
                    phase: Phase::Solid,
                    moisture: if j < 10 { 0.25 } else { 0.0 },
                    ..ParticleDesc::default()
                });
            }
        }
    }
    let mut rig = CameraRig::new();
    let orbita = camera_orbita(&world3d);
    let pose = rig.evaluate(&orbita, &WorldCameraView::new(&world3d), 1.2);
    let mut cache = ExtractCache::new();
    let opts = ExtractOptions::default().with_camera(&pose);
    let (cena, primeira, media) = medir_extracao(&world3d, &opts, &mut cache);
    let st = *cache.stats();
    println!(
        "    {} partículas: {primeira:.2} ms na primeira, {media:.3} ms nas seguintes (partículas {:.2} ms, estático {:.3} ms)",
        st.particles, st.particles_ms, st.static_ms
    );
    print(&mut renderer, &cena, &pose, "mundo_inicial_100k")?;
    println!("prints em {}", pasta_prints().display());
    Ok(())
}
