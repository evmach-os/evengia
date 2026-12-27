//! A mesma cena, na origem e longe dela, tem de dar o mesmo resultado: o mundo é grande, e a posição em `f32` perde
//! casas com a distância (a 3 km ela anda de 0,24 em 0,24 mm).

use bodies::{
    BalanceController, BodyInstance, BodyParams, MuscleDriver, SpawnOptions, ensure_body_materials,
    generate, recommended_sim_config, spawn_body,
};
use glam::DVec3;
use materials::MaterialRegistry;
use sim_core::builders::{ClothDesc, particle_of, spawn_cloth, spawn_lattice, spawn_rigid_block};
use sim_core::sim::Dim;
use sim_core::{
    BodyId, Collider, Motor, ParticleFlags, Quat, Sim, StaticCollider, Transform, Vec3, scenes,
};

const R: f32 = 0.05;

fn caixa(sim: &mut Sim, material: sim_core::MaterialId, center: Vec3, half: Vec3) {
    sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center,
            half,
            rotation: Quat::IDENTITY,
        },
        material,
    });
}

/// Cena com chão em volta de `o`.
fn base(o: Vec3) -> scenes::Scene {
    let mut s = scenes::empty(Dim::D3, 21);
    let m = s.mats.ground;
    caixa(&mut s.sim, m, o - Vec3::Y, Vec3::new(5.0, 1.0, 5.0));
    s
}

/// Água num recipiente de 1 m, três camadas.
fn agua(o: Vec3) -> Sim {
    let mut s = base(o);
    let m = s.mats.ground;
    for e in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        let half = Vec3::new(0.7, 0.5, 0.7) * (Vec3::ONE - e.abs()) + e.abs() * 0.1;
        caixa(&mut s.sim, m, o + e * 0.6 + Vec3::Y * 0.5, half);
    }
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let canto = o + Vec3::new(-0.45, R, -0.45);
    spawn_lattice(&mut s.sim, canto, [10, 3, 10], R, t, 0.02);
    s.sim
}

/// Lona deitada, presa nos quatro cantos, com vento fraco.
fn lona(o: Vec3) -> Sim {
    let mut s = base(o);
    s.sim.config.wind = Vec3::new(1.0, 0.0, 0.3);
    let c = ClothDesc {
        origin: o + Vec3::new(-0.4, 1.0, -0.4),
        u: Vec3::X * 0.05,
        v: Vec3::Z * 0.05,
        size: (17, 17),
        stretch_compliance: 1e-7,
        bend_compliance: 2e-3,
        tear_strain: f32::INFINITY,
        aero: Some((1.0, 0.2)),
        areal_density: 0.3,
    };
    let t = particle_of(&s.sim, s.mats.cloth, BodyId(1));
    let b = spawn_cloth(&mut s.sim, &c, 0.025, t);
    for k in [0, 16, 16 * 17, 17 * 17 - 1] {
        let i = b.particles[k] as usize;
        s.sim.particles.flags[i].insert(ParticleFlags::FIXED);
        s.sim.particles.inv_mass[i] = 0.0;
    }
    s.sim
}

/// Blocos empilhados, cada um menor que o de baixo.
fn blocos(o: Vec3, n: u32) -> Sim {
    let mut s = base(o);
    for k in 0..n {
        let t = particle_of(&s.sim, s.mats.stone, BodyId(k + 1));
        let l = 2 + 2 * (n - k);
        let canto = o + Vec3::new(1.0 - l as f32, 1.0 + 6.0 * k as f32, 1.0 - l as f32) * R;
        spawn_rigid_block(&mut s.sim, canto, [l, 3, l], R, t, 1.0, None);
    }
    s.sim
}

/// Grãos soltos amontoados.
fn graos(o: Vec3) -> Sim {
    let mut s = base(o);
    let t = particle_of(&s.sim, s.mats.stone, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        o + Vec3::new(-0.25, R, -0.25),
        [6, 6, 6],
        R,
        t,
        0.1,
    );
    s.sim
}

type Humano = (BodyInstance, BalanceController, MuscleDriver);

fn humano(o: Vec3) -> (Sim, Option<Humano>) {
    let mut registro = MaterialRegistry::builtin();
    ensure_body_materials(&mut registro);
    let def = generate(&BodyParams::default(), 7);
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registro.table();
    let m = registro.id("terra");
    caixa(&mut sim, m, o - Vec3::Y, Vec3::new(5.0, 1.0, 5.0));
    let inst = spawn_body(
        &def,
        &mut sim,
        &registro,
        &Transform::from_translation(o + Vec3::Y * 0.005),
        BodyId(1),
        &SpawnOptions::default(),
    );
    let (b, d) = (BalanceController::new(&inst), MuscleDriver::for_body(&inst));
    (sim, Some((inst, b, d)))
}

/// O que se mede no segundo final.
#[derive(Clone, Copy, Debug, Default)]
struct Medida {
    /// Velocidade quadrática média, m/s.
    v: f32,
    vmax: f32,
    /// Fração que dorme.
    dorme: f32,
    /// Altura média e a do topo (95%) sobre o chão, m.
    media: f32,
    topo: f32,
    /// Quanto o centro andou desde o começo da medida, m.
    andou: f32,
}

fn centro(sim: &Sim, o: Vec3) -> Vec3 {
    let p = &sim.particles;
    p.alive().map(|i| p.pos[i as usize] - o).sum::<Vec3>() / p.alive_count() as f32
}

fn medir(cena: &str, o: Vec3, motor: Motor, segundos: u32) -> Medida {
    let (mut sim, mut h) = match cena {
        "agua" => (agua(o), None),
        "lona" => (lona(o), None),
        "bloco" => (blocos(o, 1), None),
        "pilha" => (blocos(o, 3), None),
        "graos" => (graos(o), None),
        _ => humano(o),
    };
    sim.definir_motor(motor);
    let mut m = Medida::default();
    let mut c0 = Vec3::ZERO;
    let total = segundos * 60;
    for k in 0..total {
        if let Some((inst, b, d)) = &mut h {
            b.update(inst, &mut sim, d, 1.0 / 60.0, None);
        }
        sim.step();
        if k + 60 == total {
            c0 = centro(&sim, o);
        }
        if k + 60 >= total {
            let p = &sim.particles;
            let n = p.alive_count() as f32;
            let soma: f32 = p.alive().map(|i| p.vel[i as usize].length_squared()).sum();
            m.v += (soma / n).sqrt() / 60.0;
            m.vmax = p
                .alive()
                .map(|i| p.vel[i as usize].length())
                .fold(m.vmax, f32::max);
            m.dorme += sim.total_dormindo() as f32 / n / 60.0;
        }
    }
    let p = &sim.particles;
    let mut y: Vec<f32> = p
        .alive()
        .map(|i| p.pos[i as usize].y + p.radius[i as usize])
        .collect();
    y.sort_by(f32::total_cmp);
    m.media = y.iter().sum::<f32>() / y.len() as f32;
    m.topo = y[y.len() * 95 / 100];
    m.andou = (centro(&sim, o) - c0).length();
    m
}

/// O corpo humano só fica de pé alguns segundos, em qualquer lugar.
fn segundos(cena: &str) -> u32 {
    if cena == "humano" { 2 } else { 6 }
}

fn em(d: f32) -> Vec3 {
    Vec3::new(0.6 * d, 0.0, 0.8 * d)
}

fn tabela(motor: Motor, distancias: &[f32]) {
    println!(
        "cena   | dist (m) | v rms (mm/s) | v máx (mm/s) | dorme | média (mm) | topo (mm) | andou (mm)"
    );
    for cena in ["agua", "lona", "bloco", "pilha", "graos", "humano"] {
        for &d in distancias {
            let m = medir(cena, em(d), motor, segundos(cena));
            println!(
                "{cena:<6} | {d:>8} | {:>12.2} | {:>12.1} | {:>4.0}% | {:>10.2} | {:>9.2} | {:>8.2}",
                m.v * 1e3,
                m.vmax * 1e3,
                m.dorme * 100.0,
                m.media * 1e3,
                m.topo * 1e3,
                m.andou * 1e3
            );
        }
    }
}

/// As três primeiras usam as posições do mundo: mostram quanto cada cena varia só por mudar de lugar.
const TODAS: [f32; 7] = [0.0, 60.0, 100.0, 500.0, 1500.0, 3000.0, 8000.0];

#[test]
#[ignore = "só imprime a tabela"]
fn tabela_na_cpu() {
    tabela(Motor::Cpu, &TODAS);
}

#[test]
#[ignore = "só imprime a tabela"]
fn tabela_na_gpu() {
    if motores().len() > 1 {
        tabela(Motor::Gpu, &TODAS);
    }
}

fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

/// O repouso a 3 km é o da origem, e a 8 km também: a mesma velocidade, o mesmo sono, a mesma altura.
#[test]
fn repouso_igual_longe_da_origem() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for cena in ["agua", "lona", "bloco", "pilha", "graos"] {
            let a = medir(cena, Vec3::ZERO, motor, 5);
            // no monte, um ou outro grão ainda se ajeita, em qualquer lugar
            let (v, dorme) = if cena == "graos" {
                (0.03, 0.15)
            } else {
                (2e-3, 0.05)
            };
            for d in [3000.0, 8000.0] {
                let b = medir(cena, em(d), motor, 5);
                let perto = |x: f32, y: f32, folga: f32| (x - y).abs() <= folga + 0.1 * x.abs();
                let ok = perto(a.v, b.v, v)
                    && perto(a.dorme, b.dorme, dorme)
                    && perto(a.media, b.media, 0.0)
                    && perto(a.topo, b.topo, 0.0);
                if !ok {
                    ruins.push(format!("{motor:?} {cena} a {d} m: {b:?}, na origem {a:?}"));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Passos curtos (32 subpassos) são o pior caso: o que a gravidade soma some no arredondamento.
#[test]
fn movimento_igual_longe_da_origem() {
    let ensaio = |motor: Motor, o: Vec3| {
        let mut s = base(o);
        s.sim.definir_motor(motor);
        s.sim.config.substeps = 32;
        s.sim.config.adaptive_substeps = false;
        let t = particle_of(&s.sim, s.mats.wood, BodyId(1));
        let canto = o + Vec3::new(-2.0, R, -0.15);
        let bloco = spawn_rigid_block(&mut s.sim, canto, [4, 2, 4], R, t, 1.0, None).particles;
        for &i in &bloco {
            s.sim.particles.vel[i as usize] = Vec3::X * 3.0;
        }
        let t = particle_of(&s.sim, s.mats.wood, BodyId(2));
        let solta = s.sim.spawn_particle(sim_core::ParticleDesc {
            pos: o + Vec3::new(0.0, 60.0, 3.0),
            vel: Vec3::new(1.0, 7.8, 0.0),
            radius: 0.025,
            ..t
        }) as usize;
        s.sim.step_n(60);
        let p = &s.sim.particles;
        let x = bloco
            .iter()
            .map(|&i| p.pos[i as usize].x - o.x)
            .sum::<f32>();
        [x / bloco.len() as f32, p.pos[solta].y, p.vel[solta].y]
    };
    for motor in motores() {
        let a = ensaio(motor, Vec3::ZERO);
        for d in [500.0, 3000.0, 8000.0] {
            let b = ensaio(motor, em(d));
            println!("{motor:?} a {d} m: {b:?}, na origem {a:?}");
            assert!(
                (0..3).all(|k| (a[k] - b[k]).abs() < 0.05),
                "{motor:?} a {d} m: {b:?} e {a:?}"
            );
        }
    }
}

/// Um bloco solto no ar com a velocidade `v`.
fn solto(s: &mut scenes::Scene, corpo: u32, centro: Vec3, v: Vec3) -> Vec<u32> {
    let t = particle_of(&s.sim, s.mats.wood, BodyId(corpo));
    let canto = centro - Vec3::splat(3.0 * R);
    let ids = spawn_rigid_block(&mut s.sim, canto, [4, 4, 4], R, t, 1.0, None).particles;
    for &i in &ids {
        s.sim.particles.vel[i as usize] = v;
    }
    ids
}

fn meio(sim: &Sim, ids: &[u32]) -> DVec3 {
    let soma: DVec3 = (ids.iter())
        .map(|&i| sim.particles.pos[i as usize].as_dvec3())
        .sum();
    soma / ids.len() as f64
}

/// Quem sai de perto da origem não sente a passagem: anda a cada passo o que a velocidade manda.
#[test]
fn passar_da_fronteira_nao_da_salto() {
    for motor in motores() {
        let mut s = scenes::empty(Dim::D3, 3);
        s.sim.config.gravity = Vec3::ZERO;
        s.sim.config.air_density = 0.0;
        s.sim.definir_motor(motor);
        let v = Vec3::new(12.0, 0.0, 5.0);
        let ids = solto(&mut s, 1, Vec3::new(120.0, 1.0, 0.0), v);
        s.sim.step();
        let mut x = meio(&s.sim, &ids);
        let mut andou = v.as_dvec3() / 60.0;
        // passa dos 128 m e de várias trocas de centro
        for k in 0..1200 {
            s.sim.step();
            let y = meio(&s.sim, &ids);
            let salto = (y - x - andou).length();
            assert!(
                salto < 1e-4,
                "{motor:?}, passo {k}: salto de {salto} m em {y}"
            );
            (andou, x) = (y - x, y);
        }
        assert!(
            (andou * 60.0 - v.as_dvec3()).length() < 0.05,
            "{motor:?}: {andou}"
        );
        let forma = (0..ids.len()).map(|k| {
            let p = &s.sim.particles;
            let d = (p.pos[ids[k] as usize] - p.pos[ids[0] as usize]).length();
            let c = [k as f32 % 4.0, (k / 4) as f32 % 4.0, (k / 16) as f32];
            (d - Vec3::from(c).length() * 2.0 * R).abs()
        });
        assert!(
            forma.fold(0.0, f32::max) < 1e-3,
            "{motor:?}: o bloco se deformou"
        );
    }
}

/// Dois grupos distantes se encontram, batem e se separam: ninguém se atravessa, o movimento total se conserva e a
/// separação não dá salto.
#[test]
fn grupos_que_se_encontram_e_se_separam() {
    for motor in motores() {
        for d in [0.0, 3000.0] {
            let o = em(d);
            let mut s = scenes::empty(Dim::D3, 3);
            s.sim.config.gravity = Vec3::ZERO;
            s.sim.config.air_density = 0.0;
            s.sim.definir_motor(motor);
            let a = solto(&mut s, 1, o - Vec3::X * 60.0, Vec3::X * 20.0);
            let b = solto(&mut s, 2, o + Vec3::X * 60.0, Vec3::NEG_X * 20.0);
            let mut perto = f64::INFINITY;
            for _ in 0..240 {
                s.sim.step();
                perto = perto.min((meio(&s.sim, &a) - meio(&s.sim, &b)).length());
            }
            let total = s.sim.metrics().momentum.length() / s.sim.metrics().total_mass as f32;
            println!("{motor:?} a {d} m: a menor distância foi {perto:.3} m, sobrou {total} m/s");
            assert!((0.38..0.55).contains(&perto) && total < 0.05);
            for (ids, v) in [(&a, -20.0), (&b, 20.0)] {
                for &i in ids {
                    s.sim.wake(i);
                    s.sim.particles.vel[i as usize] = Vec3::X * v;
                }
            }
            // na GPU a edição vale um passo depois
            s.sim.step_n(2);
            let (xa, xb) = (meio(&s.sim, &a), meio(&s.sim, &b));
            s.sim.step_n(180);
            for (ids, x, v) in [(&a, xa, -20.0), (&b, xb, 20.0)] {
                let e = (meio(&s.sim, ids) - x - DVec3::X * v * 3.0).length();
                assert!(e < 1e-2, "{motor:?} a {d} m: {e} m fora do lugar");
            }
        }
    }
}

/// Duas poças a quilômetros uma da outra, e uma perto da origem, ao mesmo tempo, cada uma com um caixote no meio: cada
/// lugar é como se fosse o único, e o caixote de um não toca a água dos outros.
#[test]
fn tres_lugares_ao_mesmo_tempo() {
    for motor in motores() {
        let mut s = base(Vec3::ZERO);
        let lugares = [Vec3::ZERO, em(1500.0), em(-3000.0)];
        let mut poca: [Vec<usize>; 3] = Default::default();
        for (&o, ids) in lugares.iter().zip(&mut poca) {
            let so = agua(o);
            s.sim.colliders.extend(so.colliders);
            for &pos in &so.particles.pos {
                // fora do caixote
                if (pos - o - Vec3::Y * 0.2).abs().max_element() < 0.2 + R {
                    continue;
                }
                ids.push(s.sim.spawn_particle(sim_core::ParticleDesc {
                    pos,
                    radius: R,
                    ..particle_of(&s.sim, s.mats.water, BodyId::NONE)
                }) as usize);
            }
        }
        s.sim.moveis = (lugares.iter().enumerate())
            .map(|(k, &o)| sim_core::ColisorMovel {
                chave: k as u64,
                shape: Collider::Box {
                    center: o + Vec3::Y * 0.2,
                    half: Vec3::splat(0.2),
                    rotation: Quat::IDENTITY,
                },
                material: s.mats.wood,
                centro: o + Vec3::Y * 0.2,
                velocidade: Vec3::ZERO,
                angular: Vec3::ZERO,
                campo: None,
                pe: false,
            })
            .collect();
        s.sim.definir_motor(motor);
        s.sim.step_n(360);
        let p = &s.sim.particles;
        let vmax = p
            .alive()
            .map(|i| p.vel[i as usize].length())
            .fold(0.0, f32::max);
        assert!(vmax < 0.1, "{motor:?}: a água não parou, {vmax} m/s");
        let mut topo = [0.0f32; 3];
        for (k, (&o, ids)) in lugares.iter().zip(&poca).enumerate() {
            let dentro = (ids.iter())
                .map(|&i| (p.pos[i] - o - Vec3::Y * 0.2).abs().max_element())
                .fold(f32::INFINITY, f32::min);
            assert!(dentro > 0.2, "{motor:?}: gota dentro do caixote {k}");
            topo[k] = ids.iter().map(|&i| p.pos[i].y).fold(0.0, f32::max);
        }
        println!("{motor:?}: topos {topo:?}");
        assert!(topo.iter().all(|t| (t - topo[0]).abs() < 0.03), "{topo:?}");
    }
}

/// O que cai para sempre no vazio não mexe em nada do que ficou perto da origem: nem ligando as posições locais (num
/// grupo só, ou em mais grupos que salas).
#[test]
fn quem_cai_no_vazio_nao_muda_quem_ficou() {
    for motor in motores() {
        let rodar = |altura: f32, passo: f32| {
            let mut sim = agua(Vec3::ZERO);
            for k in 0..40 {
                sim.spawn_particle(sim_core::ParticleDesc {
                    pos: Vec3::new(9.0, altura - passo * k as f32, 0.0),
                    ..particle_of(&sim, sim_core::MaterialId(0), BodyId::NONE)
                });
            }
            sim.definir_motor(motor);
            sim.step_n(90);
            sim.particles.pos[..300].to_vec()
        };
        let perto = rodar(-20.0, 2.0);
        for (altura, passo) in [(-200.0, 20.0), (-900.0, 100.0)] {
            assert!(
                rodar(altura, passo) == perto,
                "{motor:?}: caindo de {altura} m, a poça mudou"
            );
        }
    }
}

/// O mesmo com 1 e 7 threads, e um estado salvo no meio do movimento continua igual.
#[test]
fn longe_deterministico_e_salvo_no_meio() {
    let com = |threads: usize, salva: bool| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("threads")
            .install(|| {
                let mut sim = agua(em(3000.0));
                sim.step_n(20);
                if salva {
                    let b = postcard::to_allocvec(&sim).expect("salvar");
                    sim = postcard::from_bytes(&b).expect("abrir");
                }
                sim.step_n(40);
                sim.state_hash()
            })
    };
    let a = com(1, false);
    assert_eq!(a, com(7, false));
    assert_eq!(a, com(7, true));
}
