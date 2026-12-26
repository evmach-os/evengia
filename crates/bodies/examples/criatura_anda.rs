//! Criatura simples de 4 patas (quadril e joelho em dobradiça) andando com o controlador de
//! marcha por CPG (um oscilador por perna, passo lateral). Imprime a distância percorrida.
//!
//! `cargo run -p bodies --example criatura_anda`

use bodies::{
    BodyParams, GaitController, GaitPattern, MuscleDriver, SpawnOptions, Species,
    ensure_body_materials, generate, recommended_sim_config, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::{BodyId, Collider, Sim, StaticCollider, Transform, Vec3};

fn main() {
    let mut registry = MaterialRegistry::builtin();
    ensure_body_materials(&mut registry);
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registry.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: registry.id("terra"),
    });
    let mut params = BodyParams {
        species: Species::Critter,
        height: 0.5,
        mass: 10.0,
        ..BodyParams::default()
    };
    params.proportions.insert("legs".into(), 4.0);
    let def = generate(&params, 3);
    let inst = spawn_body(
        &def,
        &mut sim,
        &registry,
        &Transform::from_translation(Vec3::new(0.0, 0.005, 0.0)),
        BodyId(1),
        &SpawnOptions::default(),
    );
    println!(
        "criatura: {} ossos, {} músculos, {} pernas, {} partículas, massa {:.1} kg, altura {:.2} m",
        def.bones.len(),
        def.muscles.len(),
        inst.legs.len(),
        inst.particles.len(),
        sim.metrics().total_mass,
        inst.height
    );
    let mut gait = GaitController::new(&inst, GaitPattern::Auto);
    let mut driver = MuscleDriver::for_body(&inst);
    let dt = sim.config.dt;
    let per_s = (1.0 / dt).round() as u32;
    // 1 s parada para assentar, depois 20 s andando
    gait.speed = 0.0;
    for _ in 0..per_s {
        gait.update(&inst, &mut sim, &mut driver, dt);
        sim.step();
    }
    let start = inst.center_of_mass(&sim);
    println!(
        "padrão {:?}, {:.2} Hz; centro de massa inicial ({:.3}, {:.3}, {:.3})",
        gait.pattern, gait.frequency, start.x, start.y, start.z
    );
    gait.speed = 1.0;
    let mut min_h = f32::INFINITY;
    for s in 1..=20 * per_s {
        gait.update(&inst, &mut sim, &mut driver, dt);
        sim.step();
        let c = inst.center_of_mass(&sim);
        min_h = min_h.min(c.y);
        if s % (2 * per_s) == 0 {
            println!(
                "t = {:>2} s: avançou {:+.3} m (lateral {:+.3} m), altura do centro de massa {:.3} m",
                s / per_s,
                c.z - start.z,
                c.x - start.x,
                c.y
            );
        }
    }
    let end = inst.center_of_mass(&sim);
    let fwd = end.z - start.z;
    println!(
        "distância percorrida em 20 s: {:+.3} m ({:.3} m/s), altura mínima {:.3} m -> {}",
        fwd,
        fwd / 20.0,
        min_h,
        if fwd > 0.0 {
            "andou para a frente"
        } else {
            "não avançou"
        }
    );
}
