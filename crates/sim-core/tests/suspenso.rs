//! Nenhum corpo ligado dorme sem ter o que o segure: nem no ar, nem boiando, nem depois que a água debaixo dele sai.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

const R: f32 = 0.05;

fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

/// Tanque de 1,2 m de lado com `camadas` de água, e um bloco de madeira com a base em `y`.
fn tanque(motor: Motor, camadas: u32, y: f32) -> (Sim, Vec<u32>, Vec<u32>) {
    let mut s = scenes::empty(Dim::D3, 5);
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, -0.6),
        (Vec3::NEG_X, -0.6),
        (Vec3::Z, -0.6),
        (Vec3::NEG_Z, -0.6),
    ] {
        let (shape, material) = (Collider::Plane { normal, offset }, s.mats.ground);
        s.sim.colliders.push(StaticCollider { shape, material });
    }
    s.sim.definir_motor(motor);
    let agua: Vec<u32> = if camadas > 0 {
        let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
        let ini = Vec3::new(R - 0.6, R, R - 0.6);
        spawn_lattice(&mut s.sim, ini, [12, camadas, 12], R, t, 0.01);
        s.sim.particles.alive().collect()
    } else {
        Vec::new()
    };
    let t = particle_of(&s.sim, s.mats.wood, BodyId(2));
    let em = Vec3::new(-0.2, y + R, -0.2);
    let b = spawn_rigid_block(&mut s.sim, em, [4, 3, 4], R, t, 1.0, None).particles;
    // leve, para boiar alto com qualquer número de subpassos
    for &i in &b {
        s.sim.particles.inv_mass[i as usize] *= 3.0;
    }
    (s.sim, agua, b)
}

fn base(sim: &Sim, ids: &[u32]) -> f32 {
    ids.iter()
        .map(|&i| sim.particles.pos[i as usize].y)
        .fold(f32::MAX, f32::min)
        - R
}

fn dormem(sim: &Sim, ids: &[u32]) -> usize {
    ids.iter().filter(|&&i| sim.dormindo(i)).count()
}

#[test]
fn corpo_lancado_nao_dorme_no_ar() {
    for motor in motores() {
        let (mut s, _, b) = tanque(motor, 0, 0.3);
        for &i in &b {
            s.particles.vel[i as usize] = Vec3::Y * 4.0;
        }
        let mut alto = 0.0f32;
        for k in 0..600 {
            s.step();
            let y = base(&s, &b);
            alto = alto.max(y);
            assert!(
                y < 0.03 || dormem(&s, &b) == 0,
                "{motor:?}: dorme a {y} m no passo {k}"
            );
        }
        assert!(alto > 0.8, "{motor:?}: subiu só {alto}");
        assert_eq!(dormem(&s, &b), b.len(), "{motor:?}: no chão, dorme");
    }
}

/// O pedido de repouso vale para quem balança preso; quem cai ou boia não fica parado no lugar.
#[test]
fn repousar_recusa_quem_cai_e_quem_boia() {
    for motor in motores() {
        for (caso, camadas, y, passos) in [("caindo", 0, 1.5, 10), ("boiando", 6, 0.65, 240)] {
            let (mut s, _, b) = tanque(motor, camadas, y);
            s.step_n(passos);
            s.acordar_particulas(&b);
            assert_eq!(s.repousar(&b), None, "{motor:?}: {caso}");
            assert_eq!(dormem(&s, &b), 0, "{motor:?}: {caso}");
        }
        // no chão, pode
        let (mut s, _, b) = tanque(motor, 0, 0.0);
        s.step_n(10);
        assert!(s.repousar(&b).is_some(), "{motor:?}: no chão");
    }
}

/// A água sai de uma vez, ou aos poucos por baixo: o corpo que boiava, mesmo já dormindo, desce com ela.
#[test]
fn quem_boiava_desce_quando_a_agua_sai() {
    for motor in motores() {
        for aos_poucos in [false, true] {
            let (mut s, mut agua, b) = tanque(motor, 6, 0.65);
            let mut dormiu = None;
            for k in 0..1500 {
                s.step();
                if dormem(&s, &b) > 0 {
                    dormiu = Some(k);
                    break;
                }
            }
            s.step_n(60);
            let y0 = base(&s, &b);
            assert!(y0 > 0.1, "{motor:?}: não boiou: {y0}");
            println!("{motor:?}, aos poucos {aos_poucos}: boia a {y0:.3} m, dormiu em {dormiu:?}");
            if aos_poucos {
                while !agua.is_empty() {
                    agua.sort_by(|&a, &b| {
                        let y = |i: u32| s.particles.pos[i as usize].y;
                        y(b).total_cmp(&y(a)).then(a.cmp(&b))
                    });
                    for i in agua.split_off(agua.len().saturating_sub(8)) {
                        s.despawn_particle(i);
                    }
                    s.step_n(3);
                }
            } else {
                agua.iter().for_each(|&i| s.despawn_particle(i));
            }
            s.step_n(180);
            let y = base(&s, &b);
            assert!(
                y < 0.03,
                "{motor:?}, aos poucos {aos_poucos}: ficou suspenso a {y} m"
            );
        }
    }
}
