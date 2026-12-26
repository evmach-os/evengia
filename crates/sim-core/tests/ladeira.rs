//! Corpo apoiado numa ladeira: o atrito que basta o segura no lugar, e o que não basta o deixa descer no ritmo certo.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_rigid_block, spawn_soft_block};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::{BodyId, ParticleDesc};
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

const R: f32 = 0.1;
const G: f32 = 9.81;
const ATRITO: f32 = 0.5;

fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

/// Uma ladeira de `graus` que desce para +X, com um corpo de 200 kg apoiado nela. O chão é plano e a gravidade, inclinada.
fn ladeira(motor: Motor, subpassos: u32, graus: f32, n: [u32; 3], mole: bool) -> (Sim, Vec<usize>) {
    let mut s = scenes::empty(Dim::D3, 7);
    let mut aspero = *s.sim.materials.get(s.mats.ground);
    (aspero.friction, aspero.restitution) = (ATRITO, 0.0);
    let material = s.sim.materials.push(aspero);
    let sim = &mut s.sim;
    let shape = Collider::Plane {
        normal: Vec3::Y,
        offset: 0.0,
    };
    sim.colliders.push(StaticCollider { shape, material });
    sim.definir_motor(motor);
    sim.config.substeps = subpassos;
    let (seno, cosseno) = graus.to_radians().sin_cos();
    sim.config.gravity = Vec3::new(seno, -cosseno, 0.0) * G;
    let t = ParticleDesc {
        mass: 200.0 / (n[0] * n[1] * n[2]) as f32,
        ..particle_of(sim, material, BodyId(1))
    };
    let em = Vec3::Y * R;
    let b = if mole {
        spawn_soft_block(sim, em, n, R, t, 1e-7, Some(1e-7))
    } else {
        spawn_rigid_block(sim, em, n, R, t, 1.0, None)
    };
    let ids = b.particles.iter().map(|&i| i as usize).collect();
    (s.sim, ids)
}

fn media(v: &[Vec3], ids: &[usize]) -> Vec3 {
    ids.iter().map(|&i| v[i]).sum::<Vec3>() / ids.len() as f32
}

#[test]
fn atrito_que_basta_segura_o_corpo_na_ladeira() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for mole in [false, true] {
                for graus in [0.0, 10.0, 20.0, 25.0] {
                    let (mut s, ids) = ladeira(motor, subpassos, graus, [4, 4, 4], mole);
                    s.config.tempo_sono = 1e3;
                    let x0 = media(&s.particles.pos, &ids);
                    s.step_n(600);
                    let d = media(&s.particles.pos, &ids) - x0;
                    let v = media(&s.particles.vel, &ids).length();
                    println!(
                        "{motor:?} {subpassos} subpassos, {graus} graus, mole {mole}: anda {:.2} mm em 10 s, afunda \
                         {:.2}, a {v:.4} m/s",
                        d.x.hypot(d.z) * 1e3,
                        -d.y * 1e3
                    );
                    // 1 cm em 10 s
                    if d.x.hypot(d.z) > 0.01 {
                        ruins.push(format!("{motor:?} {subpassos} {graus} {mole}: {d}"));
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

#[test]
fn atrito_que_nao_basta_deixa_descer_no_ritmo_da_fisica() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for graus in [36.0f32, 40.0, 50.0] {
                let (mut s, ids) = ladeira(motor, subpassos, graus, [4, 4, 4], false);
                let vx = |s: &Sim| media(&s.particles.vel, &ids).x;
                s.step_n(30);
                let v0 = vx(&s);
                s.step_n(60);
                let a = vx(&s) - v0;
                let (seno, cosseno) = graus.to_radians().sin_cos();
                let certa = G * (seno - ATRITO * cosseno);
                println!(
                    "{motor:?} {subpassos} subpassos, {graus} graus: desce a {a:.3} m/s², certo {certa:.3}"
                );
                if (a / certa - 1.0).abs() > 0.1 {
                    ruins.push(format!("{motor:?} {subpassos} {graus}: {a} {certa}"));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Segurar o apoio não segura o resto: a torre estreita (5,7 graus de equilíbrio) ainda tomba para o lado da descida.
/// Com 4 subpassos o chão cede mais e ela tomba já a 4 graus; com 24, a 6.
#[test]
fn torre_estreita_ainda_tomba() {
    for motor in motores() {
        for subpassos in [4, 24] {
            for (graus, cai) in [(3.0, false), (20.0, true)] {
                let (mut s, ids) = ladeira(motor, subpassos, graus, [2, 10, 2], false);
                let y0 = media(&s.particles.pos, &ids).y;
                s.step_n(180);
                let y = media(&s.particles.pos, &ids).y;
                println!(
                    "{motor:?} {subpassos} subpassos, torre a {graus} graus: de {y0:.3} a {y:.3} m"
                );
                let certo = if cai { y < 0.5 * y0 } else { y > 0.95 * y0 };
                assert!(certo, "{motor:?} {subpassos} {graus}: {y0} {y}");
            }
        }
    }
}

#[test]
fn parado_na_ladeira_dorme() {
    for motor in motores() {
        for subpassos in [4, 24] {
            for mole in [false, true] {
                let (mut s, ids) = ladeira(motor, subpassos, 20.0, [4, 4, 4], mole);
                let todas = ids.len() as u32;
                let dormiu = (0..600).find(|_| {
                    s.step();
                    s.total_dormindo() == todas
                });
                println!("{motor:?} {subpassos} subpassos, mole {mole}: dorme no passo {dormiu:?}");
                assert!(dormiu.is_some(), "{motor:?} {subpassos} {mole}");
            }
        }
    }
}
