//! Cena com malhas: casa de tijolos do sistema de construção (peças reais: tijolos, vergas,
//! tesouras, ripas e telhas), árvore, rocha, tanque de pedra com água, um humano e um bloco de
//! barro ligado (sólido sem grupo, superfície reconstruída). Prints ao meio-dia e ao
//! entardecer, e a mesma vista na visualização de depuração "Partículas" para comparar.
//!
//! Prints em `target/e-aparencia/prints/cena_*.png`.
//!
//! `cargo run -p render --example cena_malhas --release`

use generators::construcao::{ConstrucaoSpec, Montagem};
use generators::{GeneratorSpec, RockParams, TreeParams, TreeSpecies};
use glam::Vec3;
use render::{
    CameraPose, ExtractCache, ExtractOptions, Projection, Renderer, VisualMode, extract_scene,
};
use sim_core::{Aabb, Dim};
use std::path::PathBuf;
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

fn pasta() -> PathBuf {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/e-aparencia/prints");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn gerador(id: &str, tipo: &str, params: Value, pos: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params,
        },
    )
    .at(pos)
}

fn sdf(id: &str, forma: Value, material: &str, pos: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Sdf {
            forma,
            material: material.into(),
        },
    )
    .at(pos)
}

fn cena() -> Result<Scene, Box<dyn std::error::Error>> {
    let mut c: Scene = Scene::new("Cena com malhas", Dim::D3);
    c.seed = 21;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-14.0, -1.0, -14.0),
        Vec3::new(14.0, 14.0, 14.0),
    ));
    c.entidades.push(gerador(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
        Vec3::ZERO,
    ));
    // casa de tijolos (sistema de construção)
    let casa = ConstrucaoSpec {
        montagem: Montagem::Casa,
        material: "tijolo".into(),
        material_telhado: "telha".into(),
        seed: 7,
        ..ConstrucaoSpec::default()
    };
    c.entidades.push(gerador(
        "casa",
        "spec",
        Value::from_serialize(&GeneratorSpec::Construcao(casa))?,
        Vec3::new(-0.5, 0.0, -4.5),
    ));
    // árvore
    let arvore = TreeParams {
        especie: TreeSpecies::Carvalho,
        idade_anos: 14.0,
        seed: 4,
        ..TreeParams::default()
    };
    c.entidades.push(gerador(
        "arvore",
        "arvore",
        Value::from_serialize(&arvore)?,
        Vec3::new(5.5, 0.0, -2.0),
    ));
    // rocha
    let rocha = RockParams {
        seed: 9,
        tamanho: Vec3::new(1.3, 0.8, 1.1),
        // não lasca no assentamento (o padrão 0,02 trinca com o contato do chão)
        deformacao_quebra: 0.2,
        ..RockParams::default()
    };
    // apoiada no chão: a base da rocha (com o ruído das facetas) logo acima de y = 0
    let base = generators::generate_rock(&rocha)?.bounds().min.y;
    c.entidades.push(gerador(
        "rocha",
        "rocha",
        Value::from_serialize(&rocha)?,
        Vec3::new(-3.6, -base + 0.01, 1.6),
    ));
    // tanque de pedra (SDF rígido: superfície reconstruída) com água
    c.entidades.push(sdf(
        "tanque",
        Value::map_from([
            ("tipo", Value::from("subtracao")),
            (
                "a",
                Value::map_from([
                    ("tipo", Value::from("caixa")),
                    ("meia", Value::Vec3(Vec3::new(1.0, 0.3, 0.8))),
                ]),
            ),
            (
                "b",
                Value::map_from([
                    ("tipo", Value::from("caixa")),
                    ("meia", Value::Vec3(Vec3::new(0.85, 0.4, 0.65))),
                    ("pos", Value::Vec3(Vec3::new(0.0, 0.18, 0.0))),
                ]),
            ),
            ("raio_particula", Value::from(0.05)),
            ("rigido", Value::from(true)),
        ]),
        "pedra",
        Vec3::new(3.2, 0.3, 2.6),
    ));
    c.entidades.push(gerador(
        "agua",
        "agua",
        Value::map_from([
            ("tipo", Value::from("caixa")),
            ("meia", Value::Vec3(Vec3::new(0.78, 0.17, 0.58))),
            ("espacamento", Value::from(0.06)),
        ]),
        Vec3::new(3.2, 0.36, 2.6),
    ));
    // bloco de barro ligado (sem grupo rígido)
    c.entidades.push(sdf(
        "barro",
        Value::map_from([
            ("tipo", Value::from("esfera")),
            ("raio", Value::from(0.35)),
            ("raio_particula", Value::from(0.05)),
            ("ligado", Value::from(true)),
            ("rigidez", Value::from(0.9)),
        ]),
        "barro",
        Vec3::new(-1.8, 0.36, 3.2),
    ));
    // humano
    c.entidades.push(
        SceneEntity::new(
            "ana",
            EntityKind::Corpo {
                def: Value::map_from([
                    ("species", Value::from("Humanoid")),
                    ("height", Value::from(1.7)),
                    ("mass", Value::from(64.0)),
                    (
                        "proportions",
                        Value::map_from([("gender", Value::from(0.0))]),
                    ),
                ]),
                controlador: Some("equilibrio".into()),
            },
        )
        .at(Vec3::new(0.6, 0.02, 1.8)),
    );
    Ok(c)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t = Instant::now();
    let o = WorldOptions {
        materiais: Some(materials::MaterialRegistry::builtin()),
        ..WorldOptions::default()
    };
    let mut w = World::from_scene(cena()?, o)?;
    println!(
        "mundo montado em {:.0} ms: {} partículas, {} grupos rígidos, {} avisos",
        t.elapsed().as_secs_f64() * 1000.0,
        w.sim.particles.alive_count(),
        w.sim.constraints.shape.len(),
        w.diagnosticos.len()
    );
    for d in w.diagnosticos.iter().take(6) {
        println!("  aviso: {d:?}");
    }
    let t = Instant::now();
    w.step_n(40);
    println!("40 passos em {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);

    let mut r = Renderer::new_headless()?;
    let pose = CameraPose::look_at(
        Vec3::new(3.2, 3.0, 10.5),
        Vec3::new(0.3, 1.4, -1.8),
        Vec3::Y,
        Projection::Perspectiva {
            fov: 50f32.to_radians(),
            near: 0.05,
            far: 400.0,
        },
    );
    let mut cache = ExtractCache::new();
    let opts = ExtractOptions::default().with_camera(&pose);
    for (hora, nome, modo) in [
        (12.0, "cena_meio_dia", VisualMode::Malhas),
        (17.6, "cena_entardecer", VisualMode::Malhas),
        (12.0, "cena_particulas", VisualMode::Particulas),
    ] {
        let t = Instant::now();
        let mut s = extract_scene(&w, &opts, &mut cache);
        let ext_ms = t.elapsed().as_secs_f64() * 1000.0;
        s.environment.time_of_day = hora;
        s.environment.cloud_cover = 0.25;
        r.set_visual_mode(modo);
        let png = r.render_to_png(&s, &pose, 1600, 900)?;
        std::fs::write(pasta().join(format!("{nome}.png")), &png)?;
        let ms = cache.mesh_stats();
        let st = r.last_stats();
        println!(
            "{nome}.png: extração {ext_ms:.1} ms (malhas {:.1} ms: pele {:.2}, peças {:.2}, grupos {:.2}, soltos+folhas {:.2})",
            ms.total_ms, ms.skin_ms, ms.pieces_ms, ms.groups_ms, ms.solids_ms
        );
        println!(
            "  corpos {}, peças {} (perderam a forma {}), galhos {}, rochas {}, formas SDF {}, grupos reconstruídos {}, sólidos reconstruídos {}, folhas {}; {} partículas cobertas",
            ms.bodies,
            ms.pieces,
            ms.broken_pieces,
            ms.tree_segments,
            ms.rocks,
            ms.sdf_shapes,
            ms.reconstructed_groups,
            ms.reconstructed_solids,
            ms.leaves,
            ms.covered
        );
        println!(
            "  quadro {:.1} ms: {} malhas visuais ({} triângulos), {} esferas, água {} tri",
            st.total_ms,
            st.visual_meshes,
            st.visual_triangles,
            st.opaque_particles,
            st.water_triangles
        );
        cache.recycle(s);
    }
    // detalhes: parede e telhado da casa, rocha e barro, árvore
    r.set_visual_mode(VisualMode::Malhas);
    for (nome, olho, alvo) in [
        (
            "cena_casa_perto",
            Vec3::new(1.6, 1.6, -0.6),
            Vec3::new(0.4, 2.0, -2.6),
        ),
        (
            "cena_rocha_perto",
            Vec3::new(-2.2, 1.1, 3.9),
            Vec3::new(-3.0, 0.35, 2.0),
        ),
        (
            "cena_arvore_perto",
            Vec3::new(3.0, 2.2, 1.5),
            Vec3::new(5.5, 2.4, -2.0),
        ),
    ] {
        let pose = CameraPose::look_at(
            olho,
            alvo,
            Vec3::Y,
            Projection::Perspectiva {
                fov: 55f32.to_radians(),
                near: 0.03,
                far: 300.0,
            },
        );
        let mut s = extract_scene(
            &w,
            &ExtractOptions::default().with_camera(&pose),
            &mut cache,
        );
        s.environment.time_of_day = 10.5;
        let png = r.render_to_png(&s, &pose, 1280, 720)?;
        std::fs::write(pasta().join(format!("{nome}.png")), &png)?;
        println!("{nome}.png");
        cache.recycle(s);
    }
    // custo em regime (caches cheios)
    let n = 10;
    let t = Instant::now();
    for _ in 0..n {
        let s = extract_scene(&w, &opts, &mut cache);
        cache.recycle(s);
    }
    let ms = cache.mesh_stats();
    println!(
        "extração em regime: {:.1} ms por quadro (malhas {:.1} ms)",
        t.elapsed().as_secs_f64() * 1000.0 / n as f64,
        ms.total_ms
    );
    Ok(())
}
