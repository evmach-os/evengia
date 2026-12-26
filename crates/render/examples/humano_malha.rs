//! Humano com malha (MakeHuman, CC0) no mundo: em pé no chão (câmeras frontal e lateral), a
//! mesma pessoa acenando pelo `AnimationDriver` (controlador `animacao:acenar`), a comparação
//! com a visualização de depuração "Partículas" e a queda de um humano sem controle (boneco de
//! pano) com ligamentos: imprime a maior separação entre as âncoras das articulações durante a
//! queda (o corpo não se desmonta).
//!
//! Prints em `target/e-aparencia/prints/humano_*.png`.
//!
//! `cargo run -p render --example humano_malha --release`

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

fn humano(id: &str, pos: Vec3, controle: &str, extra: &[(&str, Value)]) -> SceneEntity {
    let mut m = vec![
        ("species", Value::from("Humanoid")),
        ("height", Value::from(1.75)),
        ("mass", Value::from(72.0)),
    ];
    m.extend(extra.iter().cloned());
    SceneEntity::new(
        id,
        EntityKind::Corpo {
            def: Value::map_from(m),
            controlador: Some(controle.into()),
        },
    )
    .at(pos)
}

fn cena(entidades: Vec<SceneEntity>) -> Scene {
    let mut c: Scene = Scene::new("Humano com malha", Dim::D3);
    c.seed = 11;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-8.0, -1.0, -8.0),
        Vec3::new(8.0, 8.0, 8.0),
    ));
    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades.extend(entidades);
    c
}

fn mundo(c: Scene) -> Result<World, Box<dyn std::error::Error>> {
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
            fov: 35f32.to_radians(),
            near: 0.05,
            far: 200.0,
        },
    )
}

fn print(
    r: &mut Renderer,
    w: &World,
    cache: &mut ExtractCache,
    pose: &CameraPose,
    hora: f32,
    nome: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let opts = ExtractOptions::default().with_camera(pose);
    let t = Instant::now();
    let mut cena = extract_scene(w, &opts, cache);
    let ext_ms = t.elapsed().as_secs_f64() * 1000.0;
    cena.environment.time_of_day = hora;
    cena.environment.cloud_cover = 0.15;
    let png = r.render_to_png(&cena, pose, 1280, 720)?;
    std::fs::write(pasta().join(format!("{nome}.png")), &png)?;
    let ms = cache.mesh_stats();
    let st = r.last_stats();
    println!(
        "  {nome}.png: extração {ext_ms:.1} ms (pele {:.2} ms, {} corpos, {} vértices), {} malhas, {} triângulos visuais, {} partículas escondidas, {} esferas",
        ms.skin_ms,
        ms.bodies,
        ms.skin_vertices,
        st.visual_meshes,
        st.visual_triangles,
        st.covered_particles,
        st.opaque_particles
    );
    Ok(())
}

/// Maior distância entre as âncoras pareadas (pai, filho) das articulações do corpo.
fn maior_separacao(w: &World, id: &str) -> (f32, String) {
    let Some(r) = w.bodies_extension().and_then(|b| b.body(id)) else {
        return (0.0, String::new());
    };
    let p = &w.sim.particles.pos;
    let mut m = (0.0f32, String::new());
    for j in &r.instancia.joints {
        for a in &j.anchors {
            let d = (p[a[0] as usize] - p[a[1] as usize]).length();
            if d > m.0 {
                m = (d, j.name.clone());
            }
        }
    }
    m
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = bodies::HumanBase::embedded();
    println!(
        "malha base: {}",
        base.map_or("ausente (pele procedural)".to_string(), |b| format!(
            "{} vértices, {} alvos — {}",
            b.positions.len(),
            b.targets.len(),
            b.license
        ))
    );
    let mut r = Renderer::new_headless()?;

    // ---- em pé ----
    println!("== em pé (equilíbrio)");
    let t = Instant::now();
    let mut w = mundo(cena(vec![humano(
        "ana",
        Vec3::new(0.0, 0.02, 0.0),
        "equilibrio",
        &[],
    )]))?;
    println!(
        "  mundo montado em {:.0} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    if let Some(b) = w.bodies_extension().and_then(|b| b.body("ana")) {
        let carne: usize = b.instancia.bones.iter().map(|o| o.flesh.len()).sum();
        let lig: usize = b.instancia.joints.iter().map(|j| j.ligaments.len()).sum();
        println!(
            "  corpo: {} partículas ({} de carne pelo volume da pele), {} ligamentos, massa {:.1} kg",
            b.instancia.particles.len(),
            carne,
            lig,
            b.instancia.total_mass
        );
    }
    w.step_n(60);
    let mut cache = ExtractCache::new();
    let alvo = Vec3::new(0.0, 0.95, 0.0);
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(0.0, 1.2, 4.2), alvo),
        11.0,
        "humano_frente",
    )?;
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(4.2, 1.2, 0.0), alvo),
        11.0,
        "humano_lado",
    )?;
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(0.0, 1.65, 1.1), Vec3::new(0.0, 1.55, 0.0)),
        11.0,
        "humano_rosto",
    )?;
    r.set_visual_mode(VisualMode::Particulas);
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(0.0, 1.2, 4.2), alvo),
        11.0,
        "humano_particulas",
    )?;
    r.set_visual_mode(VisualMode::Malhas);

    // custo do skinning
    let n = 30;
    let t = Instant::now();
    let opts = ExtractOptions::default();
    let mut s = extract_scene(&w, &opts, &mut cache);
    for _ in 0..n {
        cache.recycle(s);
        s = extract_scene(&w, &opts, &mut cache);
    }
    let ms = cache.mesh_stats();
    println!(
        "  extração média {:.2} ms; pele (skinning + normais) {:.2} ms para {} vértices",
        t.elapsed().as_secs_f64() * 1000.0 / n as f64,
        ms.skin_ms,
        ms.skin_vertices
    );

    // ---- acenando ----
    println!("== acenando (animação 'acenar' como alvo dos músculos)");
    let mut w = mundo(cena(vec![humano(
        "ana",
        Vec3::new(0.0, 0.02, 0.0),
        "animacao:acenar",
        &[],
    )]))?;
    let mut cache = ExtractCache::new();
    for k in 0..3 {
        w.step_n(30);
        print(
            &mut r,
            &w,
            &mut cache,
            &camera(Vec3::new(1.2, 1.3, 3.8), alvo),
            15.0,
            &format!("humano_aceno_{k}"),
        )?;
    }

    // ---- variações (gênero, idade, peso) ----
    println!("== variações pelos parâmetros (gênero, idade, peso)");
    let mut w = mundo(cena(vec![
        humano(
            "mulher",
            Vec3::new(-1.5, 0.02, 0.0),
            "equilibrio",
            &[
                ("height", Value::from(1.63)),
                ("mass", Value::from(58.0)),
                (
                    "proportions",
                    Value::map_from([("gender", Value::from(0.0))]),
                ),
            ],
        ),
        humano(
            "homem",
            Vec3::new(-0.5, 0.02, 0.0),
            "equilibrio",
            &[
                ("height", Value::from(1.80)),
                ("mass", Value::from(80.0)),
                ("muscle_strength", Value::from(1.3)),
                (
                    "proportions",
                    Value::map_from([("gender", Value::from(1.0))]),
                ),
            ],
        ),
        humano(
            "idoso",
            Vec3::new(0.5, 0.02, 0.0),
            "equilibrio",
            &[
                ("height", Value::from(1.68)),
                ("mass", Value::from(95.0)),
                ("age", Value::from(75.0)),
                (
                    "proportions",
                    Value::map_from([("gender", Value::from(1.0))]),
                ),
            ],
        ),
        humano(
            "crianca",
            Vec3::new(1.5, 0.02, 0.0),
            "equilibrio",
            &[
                ("height", Value::from(1.25)),
                ("mass", Value::from(26.0)),
                ("age", Value::from(9.0)),
                (
                    "proportions",
                    Value::map_from([("gender", Value::from(0.3))]),
                ),
            ],
        ),
    ]))?;
    w.step_n(30);
    let mut cache = ExtractCache::new();
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(0.0, 1.2, 6.0), Vec3::new(0.0, 0.9, 0.0)),
        10.0,
        "humano_variacoes",
    )?;

    // ---- outras espécies: pele procedural (campo de distância dos ossos) ----
    println!("== quadrúpede, criatura e verme (pele procedural)");
    let especie = |id: &str, sp: &str, h: f32, kg: f32, x: f32, extra: Vec<(&str, Value)>| {
        let mut m = vec![
            ("species", Value::from(sp)),
            ("height", Value::from(h)),
            ("mass", Value::from(kg)),
        ];
        m.extend(extra);
        SceneEntity::new(
            id,
            EntityKind::Corpo {
                def: Value::map_from(m),
                controlador: Some("equilibrio".into()),
            },
        )
        .at(Vec3::new(x, 0.02, 0.0))
    };
    let mut w = mundo(cena(vec![
        especie("cavalo", "Quadruped", 1.2, 180.0, -1.6, vec![]),
        especie(
            "lagarto",
            "Critter",
            0.45,
            8.0,
            0.3,
            vec![("proportions", Value::map_from([("legs", Value::from(4.0))]))],
        ),
        especie("minhoca", "Worm", 1.4, 4.0, 1.5, vec![]),
    ]))?;
    for id in ["cavalo", "lagarto", "minhoca"] {
        if let Some(b) = w.bodies_extension().and_then(|b| b.body(id)) {
            let pele = bodies::skin_for_def(&b.def, &bodies::SkinOptions::default());
            let carne: usize = b.instancia.bones.iter().map(|o| o.flesh.len()).sum();
            println!(
                "  {id}: {} ossos, pele {:?} com {} vértices / {} triângulos, {} partículas de carne",
                b.instancia.bones.len(),
                pele.source,
                pele.positions.len(),
                pele.triangles.len(),
                carne
            );
        }
    }
    w.step_n(30);
    let mut cache = ExtractCache::new();
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(1.0, 1.6, 4.6), Vec3::new(0.0, 0.5, 0.0)),
        10.0,
        "especies_malha",
    )?;
    r.set_visual_mode(VisualMode::Particulas);
    print(
        &mut r,
        &w,
        &mut cache,
        &camera(Vec3::new(1.0, 1.6, 4.6), Vec3::new(0.0, 0.5, 0.0)),
        10.0,
        "especies_particulas",
    )?;
    r.set_visual_mode(VisualMode::Malhas);

    // ---- queda com e sem ligamentos ----
    for lig in [true, false] {
        println!(
            "== queda sem controle (boneco de pano) {} ligamentos",
            if lig { "com" } else { "sem" }
        );
        let mut w = mundo(cena(vec![humano(
            "queda",
            Vec3::new(0.0, 1.2, 0.0),
            "nenhum",
            &[("ligamentos", Value::from(lig))],
        )]))?;
        if let Some(b) = w.bodies_extension().and_then(|b| b.body("queda")) {
            let inst = b.instancia.clone();
            // empurrão para cair de lado
            inst.apply_impulse(&mut w.sim, Vec3::new(40.0, 0.0, 12.0), None);
        }
        let mut maior = (0.0f32, String::new(), 0u32);
        for passo in 0..240 {
            w.step();
            let (d, j) = maior_separacao(&w, "queda");
            if d > maior.0 {
                maior = (d, j, passo);
            }
        }
        let (final_d, _) = maior_separacao(&w, "queda");
        println!(
            "  maior separação entre âncoras de articulação durante a queda: {:.1} mm ({} no passo {}); no fim: {:.1} mm",
            maior.0 * 1000.0,
            maior.1,
            maior.2,
            final_d * 1000.0
        );
        if lig {
            let mut cache = ExtractCache::new();
            let c = w
                .bodies_extension()
                .and_then(|b| b.body("queda"))
                .map(|b| b.instancia.center_of_mass(&w.sim))
                .unwrap_or(Vec3::ZERO);
            print(
                &mut r,
                &w,
                &mut cache,
                &camera(c + Vec3::new(0.5, 1.6, 3.0), c),
                13.0,
                "humano_queda",
            )?;
        }
    }
    Ok(())
}
