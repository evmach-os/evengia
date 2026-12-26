//! Lê uma forma SDF em RON (união suave + subtração), gera o asset, spawna no sim e simula a
//! queda sobre um plano.
//!
//! `cargo run -p generators --example sdf`

use generators::{SdfNode, SdfSpec};
use glam::Vec3;
use materials::{MaterialDef, MaterialRegistry};
use sim_core::{
    BodyId, Collider, MaterialParams, Sim, SimConfig, SimEvent, StaticCollider, Transform,
};

fn registry() -> MaterialRegistry {
    let mut r = MaterialRegistry::new();
    for (name, density) in [("pedra", 2600.0), ("granito", 2750.0), ("terra", 1500.0)] {
        r.insert(MaterialDef {
            name: name.into(),
            physics: MaterialParams {
                density,
                friction: 0.6,
                ..MaterialParams::default()
            },
            ..MaterialDef::default()
        });
    }
    r
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/samples/forma.sdf.ron"
    );
    let spec = SdfSpec::from_ron(&std::fs::read_to_string(path)?)?;
    let sdf = spec.forma.compile();
    println!("Forma `{}` lida de forma.sdf.ron", spec.nome);
    if let Some(b) = sdf.bounds() {
        println!(
            "  limites: ({:.2}, {:.2}, {:.2}) a ({:.2}, {:.2}, {:.2})",
            b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z
        );
    }
    for p in [
        Vec3::ZERO,
        Vec3::new(0.0, 0.2, 0.0),
        Vec3::new(0.3, -0.25, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
    ] {
        let g = sdf.gradient(p);
        println!(
            "  d({:.2}, {:.2}, {:.2}) = {:+.4} m, |∇d| = {:.3}",
            p.x,
            p.y,
            p.z,
            sdf.eval(p),
            g.length()
        );
    }
    let sphere = SdfNode::Esfera { raio: 1.0 };
    println!(
        "  conferência: esfera r = 1 em (2, 0, 0) → {:.4} (esperado 1), gradiente {:?}",
        sphere.eval(Vec3::new(2.0, 0.0, 0.0)),
        sphere.compile().gradient(Vec3::new(2.0, 0.0, 0.0))
    );

    let asset = spec.build()?;
    asset.validate()?;
    let b = asset.bounds();
    let s = spec.espacamento;
    println!(
        "Asset: {} partículas, {} ligações, {} grupo(s) rígido(s); volume ≈ {:.4} m³; caixa {:.2} x {:.2} x {:.2} m",
        asset.particle_count(),
        asset.link_count(),
        asset.shape_groups.len(),
        asset.particle_count() as f32 * s * s * s,
        b.size().x,
        b.size().y,
        b.size().z
    );
    for (m, n) in asset.material_counts() {
        println!("  {m:<8} {n}");
    }

    let reg = registry();
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: reg.id("terra"),
    });
    let xf = Transform::from_translation(Vec3::new(0.0, 1.5, 0.0));
    let spawned = asset.spawn(&mut sim, &reg, &xf, BodyId(1));
    let m = sim.metrics();
    println!(
        "Spawn: {} partículas, {} restrições de distância, {} grupos; massa {:.1} kg",
        spawned.particle_count(),
        spawned.distance.len(),
        spawned.shape_groups.len(),
        m.total_mass
    );
    println!("  passo   t (s)   centro y   menor y   v média y   quebradas");
    let mut broken = 0usize;
    for step in 0..=150 {
        if step % 15 == 0 {
            let n = spawned.particles.len() as f32;
            let (mut cy, mut miny, mut vy) = (0.0, f32::INFINITY, 0.0);
            for &i in &spawned.particles {
                let p = sim.particles.pos[i as usize];
                cy += p.y / n;
                miny = miny.min(p.y - sim.particles.radius[i as usize]);
                vy += sim.particles.vel[i as usize].y / n;
            }
            println!(
                "  {step:5}  {:6.3}   {cy:8.3}  {miny:8.3}  {vy:9.3}   {broken:9}",
                sim.time
            );
        }
        sim.step();
        broken += sim
            .events
            .iter()
            .filter(|e| matches!(e, SimEvent::Break { .. }))
            .count();
    }
    Ok(())
}
