//! Humano acenando (clipe "acenar" com peso 0,6 entre animação e física) leva um empurrão
//! lateral no meio do gesto; imprime o quanto cambaleou e se recuperou.
//!
//! `cargo run -p bodies --example empurrao_gesto`

use bodies::{
    AnimationDriver, BalanceController, BodyKinematics, BodyParams, MuscleDriver, SpawnOptions,
    builtin_clip, ensure_body_materials, generate, recommended_sim_config, spawn_body,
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
    let def = generate(&BodyParams::default(), 11);
    let inst = spawn_body(
        &def,
        &mut sim,
        &registry,
        &Transform::from_translation(Vec3::new(0.0, 0.005, 0.0)),
        BodyId(1),
        &SpawnOptions::default(),
    );
    let mut balance = BalanceController::new(&inst);
    let mut driver = MuscleDriver::for_body(&inst);
    let mut anim = AnimationDriver::new(0.6);
    let clip = builtin_clip("acenar").expect("clipe embutido");
    let dt = sim.config.dt;
    let hand = inst.bone_index("hand_r").unwrap_or(0);
    let shoulder = inst.joint_index("shoulder_r").unwrap_or(0);
    let push_bones: Vec<usize> = ["pelvis", "spine_01", "spine_02"]
        .iter()
        .filter_map(|n| inst.bone_index(n))
        .collect();
    let push = Vec3::X * 40.0; // N·s, lateral (para a esquerda do personagem)
    let t_play = 0.5;
    let t_push = 1.6;
    let t_end = 5.0;
    let com0 = inst.center_of_mass(&sim);
    let mut base_x = com0.x;
    let mut max_dx = 0.0f32;
    let mut max_vx = 0.0f32;
    let mut vx_before = 0.0f32;
    let mut max_tilt = 0.0f32;
    let mut hand_max = f32::NEG_INFINITY;
    let mut shoulder_max = 0.0f32;
    let mut played = false;
    let mut pushed = false;
    println!(
        "humano com clipe '{}' ({:.1} s), peso da animação {:.1}; empurrão de {:.0} N·s em t = {:.1} s",
        clip.name,
        clip.duration,
        anim.weight,
        push.length(),
        t_push
    );
    let steps = (t_end / dt).round() as u32;
    for s in 1..=steps {
        let t = s as f32 * dt;
        if !played && t >= t_play {
            anim.play(clip.clone(), 0.3);
            played = true;
        }
        if !pushed && t >= t_push {
            base_x = inst.center_of_mass(&sim).x;
            vx_before = inst.com_velocity(&sim).x.abs();
            inst.apply_impulse(&mut sim, push, Some(&push_bones));
            pushed = true;
            println!("t = {t:.2} s: empurrão aplicado no tronco");
        }
        let kin = BodyKinematics::compute(&inst, &sim);
        let overlay = anim.update(&inst, &mut sim, &kin, dt);
        for e in &anim.events {
            println!("t = {t:.2} s: evento '{}' ({})", e.name, e.payload);
        }
        let st = balance.update(&inst, &mut sim, &mut driver, dt, Some(&overlay));
        sim.step();
        let kin = BodyKinematics::compute(&inst, &sim);
        hand_max = hand_max.max(kin.bones[hand].frame.centroid.y);
        let q = crate_rotation_angle(kin.joint_rel[shoulder]);
        shoulder_max = shoulder_max.max(q);
        if pushed && t < t_push + 1.0 {
            max_dx = max_dx.max((kin.com.x - base_x).abs());
            max_vx = max_vx.max(kin.com_vel.x.abs());
            max_tilt = max_tilt.max(st.tilt);
        }
        if s % 30 == 0 {
            println!(
                "t = {:.1} s: centro de massa ({:+.3}, {:.3}) m, inclinação {:.1}°, mão direita a {:.2} m, ombro {:.0}°",
                t,
                kin.com.x - com0.x,
                kin.com.y,
                st.tilt.to_degrees(),
                kin.bones[hand].frame.centroid.y,
                q.to_degrees()
            );
        }
    }
    let kin = BodyKinematics::compute(&inst, &sim);
    let final_tilt = balance.state.tilt;
    // cambaleio: pelo menos 0,1 m/s de velocidade lateral a mais que a deriva anterior
    let stumbled = max_vx > vx_before + 0.1;
    let recovered =
        final_tilt < 5f32.to_radians() && kin.com.y > 0.9 * com0.y && kin.com_vel.length() < 0.1;
    println!(
        "gesto: mão direita subiu até {:.2} m, ombro até {:.0}° (pinos ativos: {})",
        hand_max,
        shoulder_max.to_degrees(),
        anim.pinned.len()
    );
    println!(
        "empurrão (1 s seguinte): velocidade lateral do centro de massa {:.3} m/s (antes {:.3}), deslocamento {:.3} m, inclinação máxima {:.1}° -> {}",
        max_vx,
        vx_before,
        max_dx,
        max_tilt.to_degrees(),
        if stumbled {
            "cambaleou"
        } else {
            "quase não se mexeu"
        }
    );
    println!(
        "fim: inclinação {:.1}°, centro de massa a {:.3} m ({:.0}% da inicial), velocidade {:.3} m/s -> {}",
        final_tilt.to_degrees(),
        kin.com.y,
        100.0 * kin.com.y / com0.y,
        kin.com_vel.length(),
        if recovered {
            "recuperou"
        } else {
            "não recuperou"
        }
    );
}

/// Ângulo total de uma rotação, rad.
fn crate_rotation_angle(q: sim_core::Quat) -> f32 {
    bodies::geom::rotation_vector(q).length()
}
