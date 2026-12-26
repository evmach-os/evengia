//! Gera um humano (1,75 m, 70 kg), faz o spawn num chão plano, liga o controlador de
//! equilíbrio e imprime a altura do centro de massa a cada segundo por 10 s. No fim compara
//! com o controlador sem a ajuda externa (só músculos) por 3 s.
//!
//! `cargo run -p bodies --example humano_em_pe`

use bodies::{
    BalanceController, BodyDef, BodyInstance, BodyKinematics, BodyParams, BodySensors,
    MuscleDriver, SpawnOptions, body_from_ron, body_to_ron, ensure_body_materials, generate,
    recommended_sim_config, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::{BodyId, Collider, Sim, StaticCollider, Transform, Vec3};

fn scene(def: &BodyDef, registry: &MaterialRegistry) -> (Sim, BodyInstance) {
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registry.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: registry.id("terra"),
    });
    let inst = spawn_body(
        def,
        &mut sim,
        registry,
        &Transform::from_translation(Vec3::new(0.0, 0.005, 0.0)),
        BodyId(1),
        &SpawnOptions::default(),
    );
    (sim, inst)
}

fn main() {
    let mut registry = MaterialRegistry::builtin();
    ensure_body_materials(&mut registry);
    let params = BodyParams::default();
    let def = generate(&params, 7);
    // ida e volta pelo formato de arquivo (*.body.ron)
    let text = body_to_ron(&def).expect("RON do corpo");
    let def = body_from_ron(&text).expect("corpo lido de volta");
    println!(
        "corpo '{}': {} ossos, {} articulações, {} músculos; arquivo RON com {} bytes",
        def.name,
        def.bones.len(),
        def.joints.len(),
        def.muscles.len(),
        text.len()
    );
    let (mut sim, inst) = scene(&def, &registry);
    println!(
        "spawn: {} partículas, {} restrições, massa {:.1} kg (alvo {:.1}), altura {:.2} m",
        inst.particles.len(),
        sim.constraints.count(),
        sim.metrics().total_mass,
        params.mass,
        inst.height
    );

    let mut balance = BalanceController::new(&inst);
    let mut driver = MuscleDriver::for_body(&inst);
    let mut sensors = BodySensors::new(&inst);
    let dt = sim.config.dt;
    let per_s = (1.0 / dt).round() as u32;
    let com0 = inst.center_of_mass(&sim);
    println!(
        "controlador: ponto de equilíbrio + estratégias de tornozelo/quadril, ajuda externa {:.1}",
        balance.assist
    );
    println!("t =  0 s: centro de massa a {:.3} m", com0.y);
    let mut min_h = f32::INFINITY;
    for s in 1..=10 * per_s {
        balance.update(&inst, &mut sim, &mut driver, dt, None);
        sim.step();
        let com = inst.center_of_mass(&sim);
        min_h = min_h.min(com.y);
        if s % per_s == 0 {
            let kin = BodyKinematics::compute(&inst, &sim);
            sensors.update(&inst, &sim, &kin, dt);
            let (eye, _) = inst.head_eye_pose(&sim);
            println!(
                "t = {:>2} s: centro de massa a {:.3} m (desvio {:.3} m), olhos a {:.3} m, inclinação {:.1}°, contato dos pés {:.2}/{:.2}",
                s / per_s,
                com.y,
                balance.state.com_offset.length(),
                eye.y,
                balance.state.tilt.to_degrees(),
                kin.contact[inst.legs[0].foot],
                kin.contact[inst.legs[1].foot],
            );
        }
    }
    let com = inst.center_of_mass(&sim);
    let ok = com.y > 0.9 * com0.y && min_h > 0.8 * com0.y;
    println!(
        "resultado: {} (altura final {:.3} m = {:.0}% da inicial; mínima {:.3} m)",
        if ok { "continua em pé" } else { "caiu" },
        com.y,
        100.0 * com.y / com0.y,
        min_h
    );
    let obs = sensors.to_vec();
    println!(
        "observação para a IA: {} valores; dor {:.2}, temperatura da pele {:.1} °C",
        obs.len(),
        sensors.pain,
        sensors.skin_temperature
    );

    // comparação: só músculos (sem ajuda externa)
    let (mut sim, inst) = scene(&def, &registry);
    let mut balance = BalanceController::new(&inst);
    balance.assist = 0.0;
    let mut driver = MuscleDriver::for_body(&inst);
    let mut fell_at = None;
    for s in 1..=3 * per_s {
        balance.update(&inst, &mut sim, &mut driver, dt, None);
        sim.step();
        if fell_at.is_none() && inst.center_of_mass(&sim).y < 0.8 * com0.y {
            fell_at = Some(s as f32 * dt);
        }
    }
    match fell_at {
        Some(t) => println!("só músculos (ajuda 0): caiu em {t:.2} s"),
        None => println!(
            "só músculos (ajuda 0): em pé após 3 s (centro de massa a {:.3} m)",
            inst.center_of_mass(&sim).y
        ),
    }
}
