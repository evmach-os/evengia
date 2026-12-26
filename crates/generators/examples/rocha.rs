//! Gera rochas procedurais (SDF deformado por ruído), mostra as estatísticas e solta uma delas
//! sobre o chão para ver a fratura.
//!
//! `cargo run -p generators --example rocha`

use generators::{RockParams, generate_rock};
use glam::Vec3;
use materials::{MaterialDef, MaterialRegistry};
use sim_core::{
    BodyId, Collider, MaterialParams, Sim, SimConfig, SimEvent, StaticCollider, Transform,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut reg = MaterialRegistry::new();
    reg.insert(MaterialDef {
        name: "pedra".into(),
        physics: MaterialParams {
            density: 2600.0,
            friction: 0.7,
            ..MaterialParams::default()
        },
        ..MaterialDef::default()
    });

    for seed in [7u64, 8, 9] {
        let p = RockParams {
            seed,
            ..RockParams::default()
        };
        let rock = generate_rock(&p)?;
        rock.validate()?;
        let b = rock.bounds();
        let s = p.espacamento;
        let vol = rock.particle_count() as f32 * s * s * s;
        println!(
            "Rocha seed {seed}: {} partículas, {} ligações quebráveis, {} grupo(s) (fratura: {}), \
             caixa {:.2} x {:.2} x {:.2} m, volume ≈ {:.3} m³, massa ≈ {:.0} kg",
            rock.particle_count(),
            rock.link_count(),
            rock.shape_groups.len(),
            rock.shape_groups.first().is_some_and(|g| g.fracture),
            b.size().x,
            b.size().y,
            b.size().z,
            vol,
            vol * 2600.0
        );
        let again = generate_rock(&p)?;
        println!("  determinístico: {}", again == rock);
    }
    let p2 = RockParams {
        seed: 7,
        plano_z: Some(0.0),
        ..RockParams::default()
    };
    let rock2 = generate_rock(&p2)?;
    println!(
        "Rocha 2D (fatia z = 0): {} partículas",
        rock2.particle_count()
    );

    // queda a 10 m/s sobre o chão
    let rock = generate_rock(&RockParams {
        seed: 7,
        deformacao_quebra: 0.01,
        ..RockParams::default()
    })?;
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: reg.id("pedra"),
    });
    let spawned = rock.spawn_with(
        &mut sim,
        &reg,
        &Transform::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        BodyId(1),
        &generators::SpawnOptions {
            velocity: Vec3::new(0.0, -10.0, 0.0),
            ..Default::default()
        },
    );
    let mut breaks = 0usize;
    for _ in 0..60 {
        sim.step();
        breaks += sim
            .events
            .iter()
            .filter(|e| matches!(e, SimEvent::Break { .. }))
            .count();
    }
    let pieces = sim
        .constraints
        .shape
        .iter()
        .filter(|g| g.body == BodyId(1))
        .count();
    let miny = spawned
        .particles
        .iter()
        .map(|&i| sim.particles.pos[i as usize].y - sim.particles.radius[i as usize])
        .fold(f32::INFINITY, f32::min);
    println!(
        "Queda a 10 m/s: {breaks} de {} ligações quebradas em 1 s, {} grupo(s) rígido(s) → {pieces} pedaço(s); menor y {miny:.3} m",
        spawned.distance.len(),
        spawned.shape_groups.len()
    );
    Ok(())
}
