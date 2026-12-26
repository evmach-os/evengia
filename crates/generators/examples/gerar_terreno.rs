//! Gera um terreno procedural, mostra estatísticas de altura e camadas, conta as partículas de
//! solo em regiões ativas e confere o perfil 2D.
//!
//! `cargo run -p generators --example gerar_terreno`

use generators::{Terrain, TerrainParams};
use glam::{Vec2, Vec3};
use materials::{MaterialDef, MaterialRegistry};
use sim_core::{Aabb, Collider, MaterialParams};
use std::time::Instant;

fn registry() -> MaterialRegistry {
    let mut r = MaterialRegistry::new();
    for (name, density, granular) in [
        ("pedra", 2600.0, false),
        ("terra", 1500.0, true),
        ("areia", 1600.0, true),
        ("neve", 300.0, true),
    ] {
        r.insert(MaterialDef {
            name: name.into(),
            physics: MaterialParams {
                density,
                granular,
                ..MaterialParams::default()
            },
            ..MaterialDef::default()
        });
    }
    r
}

fn region_around(x: f32, z: f32, half: f32) -> Aabb {
    Aabb::new(
        Vec3::new(x - half, -1.0e4, z - half),
        Vec3::new(x + half, 1.0e4, z + half),
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let params = TerrainParams::default();
    let t0 = Instant::now();
    let terrain = Terrain::generate(&params)?;
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    let hf = &terrain.heightfield;
    println!(
        "Terreno {} x {} amostras (célula {} m, {} x {} m) gerado em {ms:.1} ms",
        hf.nx, hf.nz, hf.cell, params.tamanho.x, params.tamanho.y
    );
    let st = terrain.stats();
    println!(
        "Altura: mín {:.2} m, máx {:.2} m, média {:.2} m, desvio {:.2} m; inclinação média {:.1}°",
        st.min, st.max, st.mean, st.std_dev, st.mean_slope_deg
    );
    println!("Material de superfície (fração da área):");
    for (m, f) in &st.surface_fraction {
        println!("  {m:<8} {:5.1}%", f * 100.0);
    }
    println!("Camadas de solo (cobertura, espessura média onde existe):");
    for (m, cover, mean) in &st.layers {
        println!("  {m:<8} {:5.1}%  {mean:.2} m", cover * 100.0);
    }
    let again = Terrain::generate(&params)?;
    println!("Determinístico (mesmo seed): {}", again == terrain);
    let other = Terrain::generate(&TerrainParams {
        seed: 2,
        ..params.clone()
    })?;
    println!(
        "Outro seed muda o relevo: {}",
        other.heightfield != terrain.heightfield
    );

    // regiões ativas: no centro, no ponto mais baixo (areia) e no mais alto (neve)
    let nx = hf.nx as usize;
    let (mut lo_k, mut hi_k) = (0, 0);
    for (k, h) in hf.heights.iter().enumerate() {
        if *h < hf.heights[lo_k] {
            lo_k = k;
        }
        if *h > hf.heights[hi_k] {
            hi_k = k;
        }
    }
    let at = |k: usize| {
        (
            hf.origin.x + (k % nx) as f32 * hf.cell,
            hf.origin.z + (k / nx) as f32 * hf.cell,
        )
    };
    let reg = registry();
    let spacing = 0.1;
    for (label, (x, z)) in [
        ("centro", (0.0, 0.0)),
        ("ponto mais baixo", at(lo_k)),
        ("ponto mais alto", at(hi_k)),
    ] {
        let region = region_around(x, z, 2.0);
        let soil = terrain.soil_particles(&region, spacing);
        let col = terrain.collider_with_active_region(&region, spacing, &reg);
        let Collider::Heightfield(rock) = &col.shape else {
            return Err("o colisor do terreno deveria ser um heightfield".into());
        };
        // folga entre a base de cada partícula e a rocha rebaixada
        let mut min_gap = f32::INFINITY;
        for p in &soil.particles {
            let gap = (p.pos.y - p.radius) - rock.height_at(p.pos.x, p.pos.z);
            min_gap = min_gap.min(gap);
        }
        println!(
            "Região ativa 4 x 4 m no {label} ({x:.1}, {z:.1}): superfície {:.2} m, inclinação {:.1}°, \
             solo granular {:.2} m, {} partículas",
            terrain.height_at(x, z),
            terrain.slope_deg_at(x, z),
            terrain.granular_depth(x, z),
            soil.particle_count()
        );
        for (m, n) in soil.material_counts() {
            println!("    {m:<8} {n}");
        }
        if !soil.particles.is_empty() {
            println!(
                "    menor folga partícula-rocha: {min_gap:+.3} m (rocha com material {:?})",
                col.material
            );
        }
    }
    println!(
        "Colisor da superfície: material {:?} (dominante)",
        terrain.collider(&reg).material
    );

    // perfil 2D
    let p2 = TerrainParams {
        perfil_2d: true,
        tamanho: Vec2::new(200.0, 0.0),
        origem: Vec3::new(-100.0, 0.0, 0.0),
        resolucao: 0.5,
        ..params
    };
    let t2 = Terrain::generate(&p2)?;
    let h2 = &t2.heightfield;
    println!(
        "Perfil 2D: {} x {} amostras; alturas em x = -50, 0, 50: {:.2}, {:.2}, {:.2} m (z ignorado: {:.2})",
        h2.nx,
        h2.nz,
        t2.height_at(-50.0, 0.0),
        t2.height_at(0.0, 0.0),
        t2.height_at(50.0, 0.0),
        t2.height_at(0.0, 37.0)
    );
    let soil2 = t2.soil_particles(
        &Aabb::new(Vec3::new(-5.0, -1.0e4, -1.0), Vec3::new(5.0, 1.0e4, 1.0)),
        0.1,
    );
    let all_in_plane = soil2.particles.iter().all(|p| p.pos.z == 0.0);
    println!(
        "Perfil 2D: {} partículas de solo em x ∈ [-5, 5] (todas em z = 0: {all_in_plane})",
        soil2.particle_count()
    );
    Ok(())
}
