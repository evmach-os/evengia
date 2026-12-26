//! Gera árvores por espécie e idade e mostra altura, diâmetro e partículas por material.
//!
//! `cargo run -p generators --example gerar_arvore`

use generators::{GeneratorSpec, TreeParams, TreeSpecies, generate_tree};
use materials::{MaterialDef, MaterialRegistry};
use sim_core::{
    BodyId, Collider, MaterialParams, Sim, SimConfig, SimEvent, StaticCollider, Transform,
};

fn registry() -> MaterialRegistry {
    let mut r = MaterialRegistry::new();
    for (name, density, ignition) in [
        ("casca", 500.0, 280.0),
        ("carvalho", 750.0, 300.0),
        ("pinho", 520.0, 280.0),
        ("madeira", 650.0, 300.0),
        ("folha", 300.0, 250.0),
        ("terra", 1500.0, f32::INFINITY),
    ] {
        r.insert(MaterialDef {
            name: name.into(),
            physics: MaterialParams {
                density,
                ignition_point: ignition,
                ..MaterialParams::default()
            },
            ..MaterialDef::default()
        });
    }
    r
}

fn report(label: &str, params: &TreeParams) -> Result<(), Box<dyn std::error::Error>> {
    let tree = generate_tree(params)?;
    let a = &tree.asset;
    let b = a.bounds();
    let sk = &tree.skeleton;
    println!(
        "== {label} ({:?}, {} anos, seed {}) ==",
        params.especie, params.idade_anos, params.seed
    );
    println!(
        "  altura pela curva {:.2} m, altura gerada {:.2} m (caixa {:.2} m); DAP {:.1} cm; copa raio {:.2} m",
        sk.target_height,
        sk.height(),
        b.max.y,
        sk.dbh * 100.0,
        sk.crown_radius()
    );
    println!(
        "  {} galhos, {} segmentos, {} pontas com folhas; espaçamento {:.3} m; casca do tronco {:.3} m",
        sk.branch_count,
        sk.segments.len(),
        sk.leaf_tips.len(),
        tree.spacing,
        tree.layers.layers[0].0
    );
    let breakable = a
        .links
        .iter()
        .filter(|l| l.break_strain.is_finite())
        .count();
    println!(
        "  {} partículas, {} ligações ({} quebráveis), {} grupos rígidos ({:?}), {} âncoras na base",
        a.particle_count(),
        a.link_count(),
        breakable,
        a.shape_groups.len(),
        params.agrupamento,
        a.anchors.len()
    );
    for (m, n) in a.material_counts() {
        println!("    {m:<9} {n}");
    }
    let again = generate_tree(params)?;
    println!("  determinístico: {}", again.asset == tree.asset);
    a.validate()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    report(
        "Carvalho de 30 anos",
        &TreeParams {
            especie: TreeSpecies::Carvalho,
            idade_anos: 30.0,
            seed: 42,
            ..TreeParams::default()
        },
    )?;
    report(
        "Pinheiro de 10 anos",
        &TreeParams {
            especie: TreeSpecies::Pinheiro,
            idade_anos: 10.0,
            seed: 42,
            ..TreeParams::default()
        },
    )?;
    report(
        "Bétula de 15 anos",
        &TreeParams {
            especie: TreeSpecies::Betula,
            idade_anos: 15.0,
            seed: 42,
            ..TreeParams::default()
        },
    )?;
    report(
        "Carvalho 2D (plano z = 0)",
        &TreeParams {
            especie: TreeSpecies::Carvalho,
            idade_anos: 30.0,
            seed: 42,
            plano_z: Some(0.0),
            ..TreeParams::default()
        },
    )?;

    println!("Curvas de crescimento (altura m / DAP cm):");
    for age in [5.0, 10.0, 20.0, 30.0, 60.0, 100.0] {
        print!("  {age:>3} anos:");
        for sp in [
            TreeSpecies::Carvalho,
            TreeSpecies::Pinheiro,
            TreeSpecies::Betula,
        ] {
            print!(
                "  {:?} {:.1}/{:.0}",
                sp,
                sp.height_at_age(age),
                sp.dbh_at_age(age) * 100.0
            );
        }
        println!();
    }

    // gerador em RON (assets/samples/pinheiro.gen.ron) e spawn no sim com a base presa
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/samples/pinheiro.gen.ron"
    );
    let spec = GeneratorSpec::from_ron(&std::fs::read_to_string(path)?)?;
    let asset = spec.build()?;
    let reg = registry();
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: glam::Vec3::Y,
            offset: 0.0,
        },
        material: reg.id("terra"),
    });
    let spawned = asset.spawn(&mut sim, &reg, &Transform::IDENTITY, BodyId(1));
    // partícula de madeira mais alta (folhas soltas não contam)
    let leaf = asset.materials.iter().position(|m| m == "folha");
    let top = spawned
        .particles
        .iter()
        .enumerate()
        .filter(|(k, _)| Some(asset.particles[*k].material as usize) != leaf)
        .map(|(_, &i)| i)
        .max_by(|&a, &b| {
            sim.particles.pos[a as usize]
                .y
                .total_cmp(&sim.particles.pos[b as usize].y)
        })
        .unwrap_or(0);
    let y0 = sim.particles.pos[top as usize].y;
    let fixed = spawned
        .particles
        .iter()
        .filter(|&&i| sim.particles.inv_mass[i as usize] == 0.0)
        .count();
    let fuel: f32 = spawned
        .particles
        .iter()
        .map(|&i| sim.particles.fuel[i as usize])
        .sum();
    println!(
        "pinheiro.gen.ron no sim: {} partículas ({} fixas), {} restrições de distância, {} grupos, \
         combustível {:.1} kg, topo da madeira y = {:.2} m",
        spawned.particle_count(),
        fixed,
        spawned.distance.len(),
        spawned.shape_groups.len(),
        fuel,
        y0
    );
    let mut broken = 0usize;
    for k in 1..=4 {
        for _ in 0..15 {
            sim.step();
            broken += sim
                .events
                .iter()
                .filter(|e| matches!(e, SimEvent::Break { .. }))
                .count();
        }
        println!(
            "  t = {:.2} s: topo da madeira y = {:.2} m, ligações quebradas {broken}",
            k as f32 * 0.25,
            sim.particles.pos[top as usize].y
        );
    }
    Ok(())
}
