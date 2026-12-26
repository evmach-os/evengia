//! Modelo de Hill: imprime as curvas força-comprimento e força-velocidade e simula um braço
//! (úmero preso, antebraço com cotovelo em dobradiça, bíceps e tríceps) levantando um peso de
//! 3 kg na mão com o bíceps ativado em rampa.
//!
//! `cargo run -p bodies --example musculo_hill`

use bodies::muscle::{
    active_force_length, force_velocity, hill_force, passive_force_length, target_length,
};
use bodies::{
    BodyDef, BodyKinematics, BodyParams, BoneDef, JointDef, JointKind, MuscleDef, MuscleDriver,
    MusclePoint, SpawnOptions, ensure_body_materials, recommended_sim_config, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::{BodyId, Sim, Transform, Vec3};

fn arm() -> BodyDef {
    let bone = |name: &str, parent, head, tail, radius, mass| BoneDef {
        name: String::from(name),
        parent,
        head,
        tail,
        radius,
        mass,
        material: "osso".into(),
    };
    let mp = |bone, x: f32, y: f32, z: f32| MusclePoint {
        bone,
        pos: Vec3::new(x, y, z),
    };
    let muscle = |name: &str, pts: Vec<MusclePoint>, f: f32| {
        let rest: f32 = pts.windows(2).map(|w| (w[1].pos - w[0].pos).length()).sum();
        let tendon = 0.25 * rest;
        MuscleDef {
            name: name.into(),
            origin: pts[0].clone(),
            insertion: pts[pts.len() - 1].clone(),
            via: pts[1..pts.len() - 1].to_vec(),
            max_isometric_force: f,
            optimal_fiber_length: rest - tendon,
            tendon_slack_length: tendon,
            ..MuscleDef::default()
        }
    };
    BodyDef {
        version: bodies::BODY_FORMAT_VERSION,
        name: "braco".into(),
        params: BodyParams {
            mass: 6.2,
            ..BodyParams::default()
        },
        bones: vec![
            bone(
                "upperarm_r",
                None,
                Vec3::new(0.0, 1.5, 0.0),
                Vec3::new(0.0, 1.2, 0.0),
                0.015,
                2.0,
            ),
            bone(
                "lowerarm_r",
                Some(0),
                Vec3::new(0.0, 1.2, 0.0),
                Vec3::new(0.0, 0.95, 0.0),
                0.013,
                1.2,
            ),
            // mão segurando um peso de 3 kg, soldada ao antebraço
            bone(
                "hand_r",
                Some(1),
                Vec3::new(0.0, 0.95, 0.0),
                Vec3::new(0.0, 0.9, 0.0),
                0.03,
                3.0,
            ),
        ],
        joints: vec![
            JointDef {
                name: "elbow_r".into(),
                parent: 0,
                child: 1,
                anchor: Vec3::new(0.0, 1.2, 0.0),
                kind: JointKind::Hinge {
                    axis: -Vec3::X,
                    min: 0.0,
                    max: 2.5,
                },
            },
            JointDef {
                name: "wrist_r".into(),
                parent: 1,
                child: 2,
                anchor: Vec3::new(0.0, 0.95, 0.0),
                kind: JointKind::Fixed,
            },
        ],
        muscles: vec![
            muscle(
                "biceps_r",
                vec![mp(0, 0.0, 1.45, 0.03), mp(1, 0.0, 1.155, 0.02)],
                900.0,
            ),
            muscle(
                "triceps_r",
                vec![mp(0, 0.0, 1.44, -0.03), mp(1, 0.0, 1.212, -0.024)],
                1300.0,
            ),
        ],
        flesh: None,
        head_bone: None,
        eye_offset: Vec3::ZERO,
    }
}

fn main() {
    println!("curva força-comprimento ativa e passiva (l = fibra / fibra ótima):");
    for i in 0..=10 {
        let l = 0.5 + 0.1 * i as f32;
        println!(
            "  l = {l:.1}: ativa {:.3}  passiva {:.3}",
            active_force_length(l),
            passive_force_length(l)
        );
    }
    println!("curva força-velocidade (v = velocidade / máxima; negativa = encurtando):");
    for i in 0..=8 {
        let v = -1.0 + 0.25 * i as f32;
        println!("  v = {v:+.2}: {:.3}", force_velocity(v));
    }
    println!(
        "força de 900 N de máximo, ativação 0,5, l = 0,9, v = −0,1: {:.1} N",
        hill_force(900.0, 0.5, 0.9, -0.1)
    );

    let mut registry = MaterialRegistry::builtin();
    ensure_body_materials(&mut registry);
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registry.table();
    let def = arm();
    let opts = SpawnOptions {
        fixed_bones: vec![0],
        ..SpawnOptions::default()
    };
    let inst = spawn_body(
        &def,
        &mut sim,
        &registry,
        &Transform::IDENTITY,
        BodyId(1),
        &opts,
    );
    let hand = inst.bone_index("hand_r").unwrap_or(2);
    let biceps = inst.muscle_index("biceps_r").unwrap_or(0);
    let mut driver = MuscleDriver::for_body(&inst);
    let dt = sim.config.dt;
    println!("braço com 3 kg na mão; bíceps em rampa 0 → 1 em 2 s, mantém 1 s, relaxa:");
    let mut max_angle = 0.0f32;
    for s in 0..=(4.0 / dt) as u32 {
        let t = s as f32 * dt;
        let a = if t < 2.0 {
            t / 2.0
        } else if t < 3.0 {
            1.0
        } else {
            0.0
        };
        let mut u = vec![0.0; inst.muscles.len()];
        u[biceps] = a;
        driver.drive(&inst, &mut sim, &u, dt);
        sim.step();
        let angle = inst.joint_angles(&sim)[0];
        max_angle = max_angle.max(angle);
        if s % 15 == 0 {
            let kin = BodyKinematics::compute(&inst, &sim);
            let m = &sim.constraints.muscle[inst.muscles[biceps].segments[0].constraint];
            let l = inst.muscle_lengths(&sim)[biceps];
            println!(
                "  t = {t:.2} s: excitação {a:.2}, ativação {:.2}, cotovelo {:>6.1}°, bíceps {:.3} m (alvo do trecho {:.3}), tensão {:>6.1} N, peso a {:.3} m",
                driver.activation[biceps],
                angle.to_degrees(),
                l,
                target_length(m, m.activation),
                m.tension,
                kin.bones[hand].frame.centroid.y
            );
        }
    }
    println!(
        "flexão máxima do cotovelo: {:.1}° ({})",
        max_angle.to_degrees(),
        if max_angle > 0.5 {
            "o bíceps levantou o peso"
        } else {
            "o peso não subiu"
        }
    );
}
