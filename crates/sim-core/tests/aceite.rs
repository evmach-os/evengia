//! Critérios de aceite do solver (Fase 10): a água escoa como líquido (rompimento de barragem
//! contra Martin & Moyce), a reologia por umidade muda o comportamento do solo (seco segura o
//! monte, lodo espalha) e o passo é determinístico (mesmo hash em execuções e números de threads
//! diferentes).

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
use sim_core::scenes;
use sim_core::sim::Dim;
use sim_core::{Rheology, RheologyPoint, Sim};

fn plano(s: &mut scenes::Scene, normal: Vec3, offset: f32) {
    let material = s.mats.ground;
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Plane { normal, offset },
        material,
    });
}

fn vivas(sim: &Sim, ids: &[u32]) -> impl Iterator<Item = usize> {
    ids.iter()
        .map(|&i| i as usize)
        .filter(|&i| !sim.particles.flags[i].contains(ParticleFlags::DEAD))
}

/// Coluna de água de largura `a` e altura `2a` desaba num canal. A frente da onda (Z = frente/a)
/// contra o tempo adimensional T = t·√(2g/a) do experimento de Martin & Moyce (1952): Z = 2 em
/// T ≈ 1,4 e Z = 3 em T ≈ 2,2. Água "de geleia" (coesa ou viscosa demais) fica muito atrás; um
/// solver que explode chega antes do que a física permite.
#[test]
fn barragem_escoa_como_liquido() {
    let r = 0.125f32;
    let n_a = 12u32;
    let a = n_a as f32 * 2.0 * r;
    let mut s = scenes::empty(Dim::D3, 5);
    s.sim.config.substeps = 8;
    s.sim.config.iterations = 1;
    plano(&mut s, Vec3::Y, 0.0);
    plano(&mut s, Vec3::X, 0.0);
    plano(&mut s, Vec3::NEG_X, -5.0 * a);
    plano(&mut s, Vec3::Z, 0.0);
    plano(&mut s, Vec3::NEG_Z, -12.0 * r);
    let t = ParticleDesc {
        moisture: 1.0,
        ..particle_of(&s.sim, s.mats.water, BodyId::NONE)
    };
    let ids = spawn_lattice(&mut s.sim, Vec3::splat(r), [n_a, 2 * n_a, 6], r, t, 0.02);
    let escala_t = (2.0 * 9.81 / a).sqrt();
    let dt = s.sim.config.dt;
    let mut t_z2 = None;
    let mut t_z3 = None;
    let passos = (3.6 / escala_t / dt).ceil() as u32;
    for k in 1..=passos {
        s.sim.step();
        let p = &s.sim.particles;
        let frente = vivas(&s.sim, &ids)
            .filter(|&i| p.pos[i].y < 0.5 * a)
            .map(|i| p.pos[i].x + r)
            .fold(0.0f32, f32::max);
        let tt = k as f32 * dt * escala_t;
        if t_z2.is_none() && frente / a >= 2.0 {
            t_z2 = Some(tt);
        }
        if t_z3.is_none() && frente / a >= 3.0 {
            t_z3 = Some(tt);
        }
    }
    for i in vivas(&s.sim, &ids) {
        assert!(
            s.sim.particles.pos[i].is_finite(),
            "posição inválida na partícula {i}"
        );
    }
    let t_z2 = t_z2.expect("a frente não chegou a Z = 2: a água não escoa (geleia)");
    let t_z3 = t_z3.expect("a frente não chegou a Z = 3: a água não escoa (geleia)");
    // experimento: 1,4 e 2,2; medido: 1,66 e 2,56 (8 subpassos). Folga para ±30%.
    assert!(
        (1.0..=2.0).contains(&t_z2),
        "Z = 2 em T {t_z2:.2} (experimento 1,4)"
    );
    assert!(
        (1.6..=3.0).contains(&t_z3),
        "Z = 3 em T {t_z3:.2} (experimento 2,2)"
    );
}

/// Monte de solo granular solto na mesma posição com quatro umidades da curva da terra: seco e
/// úmido seguram o monte; lodo (fluidez alta) escorre e fica bem mais baixo e largo.
#[test]
fn reologia_por_umidade_muda_o_solo() {
    let curva = Rheology::new(&[
        RheologyPoint {
            saturation: 0.0,
            cohesion: 0.15,
            ..RheologyPoint::default()
        },
        RheologyPoint {
            saturation: 0.3,
            cohesion: 0.55,
            viscosity: 0.15,
            ..RheologyPoint::default()
        },
        RheologyPoint {
            saturation: 1.0,
            cohesion: 0.1,
            viscosity: 0.2,
            fluidity: 0.9,
            ..RheologyPoint::default()
        },
    ]);
    let monte = |saturacao: f32| -> (f32, f32) {
        let r = 0.05f32;
        let mut s = scenes::empty(Dim::D3, 3);
        plano(&mut s, Vec3::Y, 0.0);
        let solo = s.mats.soil;
        s.sim.materials.params[solo.index()].rheology = curva;
        let abs = s.sim.materials.params[solo.index()].water_absorption;
        let t = ParticleDesc {
            moisture: saturacao * abs,
            ..particle_of(&s.sim, solo, BodyId::NONE)
        };
        let ids = spawn_lattice(
            &mut s.sim,
            Vec3::new(-0.25, r, -0.25),
            [6, 12, 6],
            r,
            t,
            0.05,
        );
        for _ in 0..150 {
            s.sim.step();
        }
        let p = &s.sim.particles;
        let altura = vivas(&s.sim, &ids)
            .map(|i| p.pos[i].y + r)
            .fold(0.0f32, f32::max);
        let largura = vivas(&s.sim, &ids)
            .map(|i| p.pos[i].x.abs().max(p.pos[i].z.abs()))
            .fold(0.0f32, f32::max);
        (altura, largura)
    };
    let (h_seco, _) = monte(0.0);
    let (h_umido, _) = monte(0.3);
    let (h_lodo, l_lodo) = monte(1.0);
    let altura_inicial = 12.0 * 2.0 * 0.05;
    assert!(
        h_umido > altura_inicial * 0.45,
        "solo úmido (coeso) desmontou: altura {h_umido:.2} m de {altura_inicial:.2}"
    );
    assert!(
        h_lodo < h_seco.min(h_umido) * 0.6,
        "lodo não escorreu: altura {h_lodo:.2} m (seco {h_seco:.2}, úmido {h_umido:.2})"
    );
    assert!(l_lodo > 0.4, "lodo não espalhou: raio {l_lodo:.2} m");
}

/// Cena mista (rígidos, granular, água, tecido) deve dar o mesmo hash em duas execuções e com
/// 1 ou 4 threads.
#[test]
fn passo_deterministico() {
    let rodar = |threads: usize| -> u64 {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool do rayon");
        pool.install(|| {
            let mut s = scenes::empty(Dim::D3, 11);
            plano(&mut s, Vec3::Y, 0.0);
            let r = 0.05;
            for (k, mat) in [s.mats.water, s.mats.sand, s.mats.soil]
                .into_iter()
                .enumerate()
            {
                let t = particle_of(&s.sim, mat, BodyId::NONE);
                spawn_lattice(
                    &mut s.sim,
                    Vec3::new(k as f32 * 0.5, 0.3, 0.0),
                    [6, 6, 6],
                    r,
                    t,
                    0.1,
                );
            }
            for _ in 0..40 {
                s.sim.step();
            }
            s.sim.state_hash()
        })
    };
    let a = rodar(4);
    assert_eq!(a, rodar(4), "duas execuções iguais deram hashes diferentes");
    assert_eq!(a, rodar(1), "1 e 4 threads deram hashes diferentes");
}

/// Partícula solta que nasce enterrada num colisor (água na margem inclinada de um rio, solo na
/// borda de uma região ativa) já sai dele ao nascer, só de posição: antes, o solver resolvia a
/// sobreposição num subpasso e ela partia a metros por segundo (1 cm em 1,7 ms ≈ 6 m/s).
#[test]
fn solta_nasce_fora_do_colisor() {
    let mut s = scenes::empty(Dim::D3, 3);
    // rampa de 30° e chão
    let n = Vec3::new(0.0, 30f32.to_radians().cos(), 30f32.to_radians().sin());
    plano(&mut s, n, 0.0);
    plano(&mut s, Vec3::Y, -0.5);
    let agua = s.mats.water;
    let r = 0.1;
    let mut ids = Vec::new();
    for k in 0..20 {
        let x = k as f32 * 0.25;
        // centro a meio raio da rampa: enterrada 5 cm
        let p = n * (r * 0.5) + Vec3::X * x;
        ids.push(s.sim.spawn_particle(ParticleDesc {
            pos: p,
            radius: r,
            ..particle_of(&s.sim, agua, BodyId::NONE)
        }));
    }
    for &i in &ids {
        let d = s.sim.particles.pos[i as usize].dot(n);
        assert!(
            d >= r - 1e-4,
            "nasceu enterrada: distância {d:.4} < raio {r}"
        );
    }
    s.sim.step();
    let vmax = vivas(&s.sim, &ids)
        .map(|i| s.sim.particles.vel[i].length())
        .fold(0.0f32, f32::max);
    // só a gravidade de um passo (≈ 0,16 m/s) e o começo da descida da rampa
    assert!(
        vmax < 0.6,
        "partícula expulsa a {vmax:.2} m/s no primeiro passo"
    );
}
