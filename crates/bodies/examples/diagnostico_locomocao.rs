//! Diagnóstico físico da locomoção num chão rígido plano (colisor de terra, sem lama): por que um
//! passo não gera avanço. Mede, para a criatura de quatro patas da cena da Fase 2 (e para o
//! humanoide do gerador):
//!
//! 1. `carga`: em pé com a pose de repouso por ponto de equilíbrio — quanto as articulações cedem
//!    (erro de ângulo), folga das âncoras das juntas, altura do centro de massa;
//! 2. `capacidade`: torque máximo dos músculos por articulação (ativação 1 e ativação de
//!    repouso) contra o torque estático que o peso pede no apoio de 4 e de 2 patas;
//! 3. `atrito`: inclina a gravidade devagar até o corpo escorregar (atrito efetivo pé-chão);
//! 4. `rastreamento`: tronco preso no ar, alvo senoidal no quadril e degrau no joelho — quanto
//!    da amplitude pedida a perna faz e com que atraso;
//! 5. `empurrao`: em pé, todos os quadris estendem devagar — o corpo avança ou os pés escorregam?
//! 6. `marcha`: o `GaitController` como a extensão de corpos usa (velocidade 1) por 10 s —
//!    distância, escorregamento dos pés no apoio, altura do pé no balanço, amplitude real.
//!
//! 7. `varredura`: grade de parâmetros da marcha (uma linha por combinação).
//!
//! `cargo run -p bodies --release --example diagnostico_locomocao -- [teste|todos]
//!  [subpassos] [iterações] [iterações_com_contato] [primeiro] [humano]`
//!
//! `primeiro` usa a ordem antiga dos contatos (antes do shape matching e dos músculos; o padrão
//! é `ContactOrder::Auto`, contatos por último com músculos). Variáveis de ambiente:
//! `DIAG_PRE` (pré-tensão dos testes por ponto de equilíbrio), `DIAG_OPCOES` (`sem_ligamentos`,
//! `sem_pele`, `sola_mole`, `amortecimento=x`), `DIAG_FORCA` (força muscular da criatura),
//! `DIAG_PADRAO`/`DIAG_PADROES` (`walk`, `trot`, `pace`, `bound`, `auto`), `DIAG_MARCHA`
//! (`chave=valor` separados por vírgula: `vel`, `freq`, `amp`, `apoio`, `balanco`, `ajuda`,
//! `pre`, `vies`, `altura`, `nivel`, `alt`, `cd`, `cv`, `giro`, `forca`, `forca_balanco`,
//! `puxa`, `rumo`, `reflexo`), `DIAG_GRADE` (eixos `a=1;a=2|b=3;b=4`), `DIAG_TRACO=ini,fim`
//! (alvo/medido por perna), `DIAG_GEOM`, `DIAG_ALTURA`, `DIAG_BLOCO`.
//!
//! Achados (16 × 3, dezembro de 2026): com os contatos antes do shape matching, um bloco de pele
//! sozinho escorrega a 36° (μ 0,73, o do material) mas o mesmo bloco carregando 10 kg por juntas
//! escorrega a 1° (μ 0,02) e a criatura em pé a 1–2°; com os contatos por último, 12–17° (μ
//! 0,21–0,31). Músculos antagonistas co-contraídos (pré-tensão 0,05) fazem o pé vibrar a 0,1 m/s
//! (0 sem pré-tensão). A marcha antiga (ângulos por perna, joelho sem levantar) andava 0,13 m em
//! 10 s com o pé de apoio escorregando; a marcha por cinemática inversa com postura e força
//! separadas anda 0,8–2,6 m em 10 s.

use bodies::control::{MomentArms, equilibrium_activations, gravity_torques, hinge_axis_world};
use bodies::geom::twist_angle;
use bodies::{
    BodyDef, BodyInstance, BodyKinematics, BodyParams, GaitController, GaitPattern, MuscleDriver,
    SpawnOptions, Species, ensure_body_materials, generate, spawn_body,
};
use glam::Quat;
use materials::MaterialRegistry;
use sim_core::{BodyId, Collider, Sim, SimConfig, StaticCollider, Transform, Vec3};
use std::f32::consts::TAU;

struct Cena {
    sim: Sim,
    inst: BodyInstance,
    driver: MuscleDriver,
}

fn config(sub: u32, it: u32, col: u32, primeiro: bool) -> SimConfig {
    SimConfig {
        contact_order: if primeiro {
            sim_core::ContactOrder::First
        } else {
            sim_core::ContactOrder::Auto
        },
        substeps: sub,
        iterations: it,
        collision_iterations: col,
        adaptive_substeps: false,
        thermal: false,
        ..SimConfig::default()
    }
}

/// Opções de spawn ajustadas pela variável `DIAG_OPCOES` (lista separada por vírgulas:
/// `sem_ligamentos`, `sem_pele` (carne por cápsulas), `sola_mole`, `amortecimento=<N·s/m>`).
fn ajusta(opts: &SpawnOptions) -> SpawnOptions {
    let mut o = opts.clone();
    if let Ok(v) = std::env::var("DIAG_OPCOES") {
        for item in v.split(',') {
            match item.trim() {
                "sem_ligamentos" => o.ligaments = false,
                "sem_pele" => o.flesh_from_skin = false,
                "sola_mole" => o.rigid_support = false,
                x if x.starts_with("amortecimento=") => {
                    o.muscle_damping = x[14..].parse().unwrap_or(o.muscle_damping)
                }
                _ => {}
            }
        }
    }
    o
}

fn cena(
    def: &BodyDef,
    reg: &MaterialRegistry,
    cfg: SimConfig,
    opts: &SpawnOptions,
    y: f32,
) -> Cena {
    let opts = &ajusta(opts);
    let mut sim = Sim::new(cfg);
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: reg.id("terra"),
    });
    let inst = spawn_body(
        def,
        &mut sim,
        reg,
        &Transform::from_translation(Vec3::new(0.0, y, 0.0)),
        BodyId(1),
        opts,
    );
    let driver = MuscleDriver::for_body(&inst);
    Cena { sim, inst, driver }
}

/// Excitações de ponto de equilíbrio para os alvos dados.
fn ep(c: &Cena, kin: &BodyKinematics, alvo: &[Quat], pre: f32) -> Vec<f32> {
    let mut ex = vec![0.0; c.inst.muscles.len()];
    equilibrium_activations(&c.inst, &c.sim, kin, alvo, pre, &mut ex);
    for x in &mut ex {
        *x = x.clamp(0.0, 1.0);
    }
    ex
}

/// Pré-tensão global dos testes (`DIAG_PRE`, padrão 0).
fn pre_global() -> f32 {
    std::env::var("DIAG_PRE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0)
}

fn passo(c: &mut Cena, alvo: &[Quat], _pre: f32) -> BodyKinematics {
    let pre = pre_global();
    let kin = BodyKinematics::compute(&c.inst, &c.sim);
    let ex = ep(c, &kin, alvo, pre);
    let dt = c.sim.config.dt;
    c.driver.drive(&c.inst, &mut c.sim, &ex, dt);
    c.sim.step();
    kin
}

/// Ângulo de cada dobradiça (rad) na cinemática.
fn angulo(inst: &BodyInstance, kin: &BodyKinematics, j: usize) -> f32 {
    match inst.joints[j].hinge_axis() {
        Some(a) => twist_angle(kin.joint_rel[j], a),
        None => 0.0,
    }
}

fn folga_juntas(c: &Cena) -> f32 {
    let p = &c.sim.particles.pos;
    c.inst
        .joints
        .iter()
        .flat_map(|j| j.anchors.iter())
        .map(|&[a, b]| (p[a as usize] - p[b as usize]).length())
        .fold(0.0, f32::max)
}

fn criatura(reg: &MaterialRegistry) -> BodyDef {
    let mut params = BodyParams {
        species: Species::Critter,
        height: 0.5,
        mass: 10.0,
        ..BodyParams::default()
    };
    params.proportions.insert("legs".into(), 4.0);
    if let Some(f) = std::env::var("DIAG_FORCA")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        params.muscle_strength = f;
    }
    let _ = reg;
    generate(&params, 3)
}

fn carga(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig, pre: f32) {
    let mut c = cena(def, reg, cfg, &SpawnOptions::default(), 0.005);
    let rest = vec![Quat::IDENTITY; c.inst.joints.len()];
    let com0 = c.inst.center_of_mass(&c.sim);
    let n = (3.0 / c.sim.config.dt) as u32;
    let mut pior_folga = 0.0f32;
    for _ in 0..n {
        passo(&mut c, &rest, pre);
        pior_folga = pior_folga.max(folga_juntas(&c));
    }
    let kin = BodyKinematics::compute(&c.inst, &c.sim);
    let com = c.inst.center_of_mass(&c.sim);
    let mut erros = String::new();
    for (j, jt) in c.inst.joints.iter().enumerate() {
        if jt.hinge_axis().is_some() {
            erros += &format!(
                " {}={:+.1}°",
                jt.name,
                angulo(&c.inst, &kin, j).to_degrees()
            );
        }
    }
    println!(
        "  [carga pré {pre:.2}] centro de massa {:.3} → {:.3} m ({:+.1}%), folga máx. das âncoras {:.1} mm; ângulos (alvo 0):{erros}",
        com0.y,
        com.y,
        100.0 * (com.y - com0.y) / com0.y,
        pior_folga * 1000.0
    );
}

fn capacidade(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig) {
    let c = cena(def, reg, cfg, &SpawnOptions::default(), 0.005);
    let kin = BodyKinematics::compute(&c.inst, &c.sim);
    let arms = MomentArms::compute(&c.inst, &c.sim, &kin);
    let rest = vec![Quat::IDENTITY; c.inst.joints.len()];
    let a_rest = ep(&c, &kin, &rest, 0.01);
    let todas: Vec<usize> = (0..c.inst.legs.len()).collect();
    let duas: Vec<usize> = if c.inst.legs.len() >= 4 {
        // par diagonal (frente-esquerda + trás-direita)
        let fl = (0..c.inst.legs.len())
            .max_by(|&a, &b| {
                (c.inst.legs[a].front + c.inst.legs[a].side)
                    .total_cmp(&(c.inst.legs[b].front + c.inst.legs[b].side))
            })
            .unwrap_or(0);
        let br = (0..c.inst.legs.len())
            .min_by(|&a, &b| {
                (c.inst.legs[a].front + c.inst.legs[a].side)
                    .total_cmp(&(c.inst.legs[b].front + c.inst.legs[b].side))
            })
            .unwrap_or(0);
        vec![fl, br]
    } else {
        vec![0]
    };
    let g = c.sim.config.gravity;
    let t4 = gravity_torques(&c.inst, &kin, g, &todas);
    let t2 = gravity_torques(&c.inst, &kin, g, &duas);
    println!(
        "  massa {:.1} kg, peso {:.1} N; ativação de repouso média {:.2}",
        c.inst.total_mass,
        c.inst.total_mass * 9.81,
        a_rest.iter().sum::<f32>() / a_rest.len().max(1) as f32
    );
    println!(
        "  articulação      | braço máx. | capacidade +eixo / −eixo (a=1) | na ativação de repouso +/− | peso: 4 apoios / 2 apoios"
    );
    for (j, jt) in c.inst.joints.iter().enumerate() {
        let Some(k) = hinge_axis_world(&c.inst, &kin, j) else {
            continue;
        };
        let cap_p = arms.capacity(&c.inst, j, k);
        let cap_n = arms.capacity(&c.inst, j, -k);
        let (mut rp, mut rn) = (0.0f32, 0.0f32);
        for &(m, jj, r) in &arms.entries {
            if jj != j {
                continue;
            }
            let t = r.dot(k) * c.inst.muscles[m].max_force * a_rest[m];
            if t > 0.0 {
                rp += t;
            } else {
                rn -= t;
            }
        }
        println!(
            "  {:16} | {:6.1} mm  | {:7.2} / {:7.2} N·m            | {:6.2} / {:6.2} N·m         | {:+6.2} / {:+6.2} N·m",
            jt.name,
            arms.joint_max[j] * 1000.0,
            cap_p,
            cap_n,
            rp,
            rn,
            t4[j].dot(k),
            t2[j].dot(k)
        );
    }
    for (m, mu) in c.inst.muscles.iter().enumerate() {
        if m < 8 {
            println!(
                "    músculo {:14} F {:6.1} N, ativação de repouso {:.2}, ótimo {:.3} m, folga {:.3} m, repouso {:.3} m",
                mu.name,
                mu.max_force,
                a_rest[m],
                mu.optimal_length,
                mu.tendon_slack,
                mu.rest_length
            );
        }
    }
}

fn atrito(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig, opts: &SpawnOptions) {
    let mut c = cena(def, reg, cfg, opts, 0.005);
    let rest = vec![Quat::IDENTITY; c.inst.joints.len()];
    let dt = c.sim.config.dt;
    for _ in 0..(1.0 / dt) as u32 {
        passo(&mut c, &rest, 0.05);
    }
    // sola: partículas dos ossos de apoio encostadas no chão no início (o centroide do osso anda
    // quando a canela gira em volta do pé, sem escorregar)
    let sola: Vec<u32> = c
        .inst
        .support_bones
        .iter()
        .flat_map(|&b| {
            c.inst.bones[b]
                .particles
                .iter()
                .chain(c.inst.bones[b].flesh.iter())
        })
        .copied()
        .filter(|&i| c.sim.particles.pos[i as usize].y - c.sim.particles.radius[i as usize] < 0.004)
        .collect();
    let pes = |c: &Cena| -> f32 {
        sola.iter()
            .map(|&i| c.sim.particles.pos[i as usize].z)
            .sum::<f32>()
            / sola.len().max(1) as f32
    };
    let mut theta = 0.0f32;
    let mut escorregou = None;
    let mut ultimo = pes(&c);
    // inclina 1° a cada 0,25 s
    for k in 0..(60.0 / 0.25) as u32 {
        theta = (k as f32).to_radians();
        c.sim.config.gravity = Vec3::new(0.0, -9.81 * theta.cos(), 9.81 * theta.sin());
        for _ in 0..(0.25 / dt) as u32 {
            passo(&mut c, &rest, 0.05);
        }
        let x = pes(&c);
        let v = (x - ultimo) / 0.25;
        ultimo = x;
        if v > 0.01 && escorregou.is_none() {
            escorregou = Some(theta);
            break;
        }
    }
    let feet: Vec<String> = c
        .inst
        .support_bones
        .iter()
        .map(|&b| {
            let m = c.sim.particles.material[c.inst.bones[b].contact[0] as usize];
            format!("{} ({})", c.inst.bones[b].name, reg.get(m).name)
        })
        .collect();
    match escorregou {
        Some(t) => println!(
            "  escorregou a {:.0}° → atrito estático efetivo tan θ = {:.2} (pés: {}; chão terra 0,6; pele 0,7 → μk = 0,65, μs = 0,85)",
            t.to_degrees(),
            t.tan(),
            feet.join(", ")
        ),
        None => println!("  não escorregou até {:.0}°", theta.to_degrees()),
    }
}

/// Atrito de blocos rígidos isolados: um bloco de pele sozinho e um "pé" leve de pele preso por
/// distâncias rígidas (como uma junta) a um "corpo" pesado que não toca o chão.
fn atrito_bloco(reg: &MaterialRegistry, cfg: SimConfig) {
    for carga in [false, true] {
        let mut sim = Sim::new(cfg.clone());
        sim.materials = reg.table();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: reg.id("terra"),
        });
        let r = 0.01;
        let mut t = sim_core::builders::particle_of(&sim, reg.id("pele"), BodyId(5));
        t.mass = 0.1 / 32.0;
        t.radius = r;
        let pe = sim_core::builders::spawn_rigid_block(
            &mut sim,
            Vec3::new(-0.04, r, -0.04),
            [4, 2, 4],
            r,
            t,
            1.0,
            None,
        );
        if carga {
            let mut t2 = t;
            t2.mass = 10.0 / 32.0;
            t2.flags = sim_core::ParticleFlags::NO_COLLIDE;
            let corpo = sim_core::builders::spawn_rigid_block(
                &mut sim,
                Vec3::new(-0.04, 0.1, -0.04),
                [4, 2, 4],
                r,
                t2,
                1.0,
                None,
            );
            // quatro "colunas" rígidas do topo do pé à base do corpo
            for k in [0usize, 3, 12, 15] {
                let a = pe.particles[16 + k];
                let b = corpo.particles[k];
                let d = (sim.particles.pos[a as usize] - sim.particles.pos[b as usize]).length();
                sim.add_distance(sim_core::DistanceConstraint::new(a, b, d, 0.0));
                let a2 = pe.particles[16 + (k + 1) % 16];
                let d2 = (sim.particles.pos[a2 as usize] - sim.particles.pos[b as usize]).length();
                sim.add_distance(sim_core::DistanceConstraint::new(a2, b, d2, 0.0));
            }
            sim.invalidate_topology();
        }
        let dt = sim.config.dt;
        sim.step_n((0.5 / dt) as u32);
        if carga && std::env::var("DIAG_BLOCO").is_ok() {
            let mut s2 = sim.clone();
            let th = 5f32.to_radians();
            s2.config.gravity = Vec3::new(0.0, -9.81 * th.cos(), 9.81 * th.sin());
            let media = |s: &Sim, ids: &[u32]| {
                ids.iter()
                    .map(|&i| s.particles.pos[i as usize])
                    .sum::<Vec3>()
                    / ids.len() as f32
            };
            let base: Vec<u32> = (0..32)
                .filter(|k| (k / 4) % 2 == 0)
                .map(|k| pe.particles[k])
                .collect();
            let topo: Vec<u32> = (0..32)
                .filter(|k| (k / 4) % 2 == 1)
                .map(|k| pe.particles[k])
                .collect();
            for k in 0..6 {
                let b = media(&s2, &base);
                let t2 = media(&s2, &topo);
                let pen = base
                    .iter()
                    .map(|&i| s2.particles.radius[i as usize] - s2.particles.pos[i as usize].y)
                    .fold(f32::NEG_INFINITY, f32::max);
                println!(
                    "    passo {k}: base z {:+.5} y {:+.5} | topo z {:+.5} | pen máx {:.6} m | v base z {:+.4}",
                    b.z,
                    b.y,
                    t2.z,
                    pen,
                    base.iter()
                        .map(|&i| s2.particles.vel[i as usize].z)
                        .sum::<f32>()
                        / base.len() as f32
                );
                s2.step_n(10);
            }
        }
        let z = |sim: &Sim| {
            pe.particles
                .iter()
                .map(|&i| sim.particles.pos[i as usize].z)
                .sum::<f32>()
                / pe.particles.len() as f32
        };
        let mut ultimo = z(&sim);
        let mut res = None;
        for k in 0..60u32 {
            let th = (k as f32).to_radians();
            sim.config.gravity = Vec3::new(0.0, -9.81 * th.cos(), 9.81 * th.sin());
            sim.step_n((0.25 / dt) as u32);
            let x = z(&sim);
            if (x - ultimo) / 0.25 > 0.01 {
                res = Some(th);
                break;
            }
            ultimo = x;
        }
        println!(
            "  bloco de pele {}: {}",
            if carga {
                "leve (0,1 kg) carregando 10 kg por juntas rígidas"
            } else {
                "sozinho (0,1 kg)"
            },
            match res {
                Some(t) => format!(
                    "escorregou a {:.0}° (μ efetivo {:.2})",
                    t.to_degrees(),
                    t.tan()
                ),
                None => "não escorregou até 59°".into(),
            }
        );
    }
}

/// Vibração do pé com o tronco preso no ar (sem chão): `musculos` liga o ponto de equilíbrio.
fn pe_no_ar(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig, musculos: u8) {
    let probe = cena(def, reg, cfg.clone(), &SpawnOptions::default(), 0.3);
    let opts = SpawnOptions {
        fixed_bones: vec![probe.inst.root],
        ..SpawnOptions::default()
    };
    let mut c = cena(def, reg, cfg, &opts, 0.3);
    let rest = vec![Quat::IDENTITY; c.inst.joints.len()];
    let dt = c.sim.config.dt;
    let foot = c.inst.legs[0].foot;
    let todos: Vec<u32> = c.inst.bones[foot].particles.clone();
    let (mut vy2, mut n) = (0.0f32, 0);
    let kin0 = BodyKinematics::compute(&c.inst, &c.sim);
    let pre = pre_global();
    let fixas = ep(&c, &kin0, &rest, pre);
    for s in 0..(3.0 / dt) as u32 {
        match musculos {
            1 => {
                passo(&mut c, &rest, pre);
            }
            2 => {
                c.driver.drive(&c.inst, &mut c.sim, &fixas, dt);
                c.sim.step();
            }
            _ => {
                c.driver.drive(&c.inst, &mut c.sim, &[], dt);
                c.sim.step();
            }
        }
        if s as f32 * dt > 1.0 {
            let v = todos
                .iter()
                .map(|&i| c.sim.particles.vel[i as usize])
                .sum::<Vec3>()
                / todos.len() as f32;
            vy2 += v.length_squared();
            n += 1;
        }
    }
    println!(
        "  pé no ar (tronco preso), músculos {}: velocidade rms do pé {:.4} m/s",
        match musculos {
            1 => "no ponto de equilíbrio recalculado a cada passo",
            2 => "com as ativações de repouso fixas",
            _ => "desligados",
        },
        (vy2 / n.max(1) as f32).sqrt()
    );
}

/// Em pé parado (pose de repouso): o pé fica quieto no chão ou "vibra"?
fn pe_parado(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig) {
    for m in 0..3 {
        pe_no_ar(def, reg, cfg.clone(), m);
    }
    let mut c = cena(def, reg, cfg, &SpawnOptions::default(), 0.005);
    let rest = vec![Quat::IDENTITY; c.inst.joints.len()];
    let dt = c.sim.config.dt;
    for _ in 0..(1.0 / dt) as u32 {
        passo(&mut c, &rest, 0.05);
    }
    let foot = c.inst.legs[0].foot;
    for b in &c.inst.bones {
        let yr = |ids: &[u32]| {
            ids.iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &i| {
                    let y = c.sim.particles.pos[i as usize].y;
                    (lo.min(y), hi.max(y))
                })
        };
        let (a, bb) = yr(&b.particles);
        let (ca, cb) = yr(&b.contact);
        println!(
            "    osso {:10} partículas {:4} (y {:.3}..{:.3}) carne {:4} contato {:4} (y {:.3}..{:.3})",
            b.name,
            b.particles.len(),
            a,
            bb,
            b.flesh.len(),
            b.contact.len(),
            ca,
            cb
        );
    }
    let ids: Vec<u32> = c.inst.bones[foot].contact.clone();
    let todos: Vec<u32> = c.inst.bones[foot].particles.clone();
    let (mut vy2, mut vt2, mut n, mut com_contato, mut contato) = (0.0f32, 0.0f32, 0, 0, 0.0f32);
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for _ in 0..(2.0 / dt) as u32 {
        let kin = passo(&mut c, &rest, 0.05);
        let v = todos
            .iter()
            .map(|&i| c.sim.particles.vel[i as usize])
            .sum::<Vec3>()
            / todos.len() as f32;
        vy2 += v.y * v.y;
        vt2 += v.x * v.x + v.z * v.z;
        n += 1;
        let low = ids
            .iter()
            .map(|&i| c.sim.particles.pos[i as usize].y - c.sim.particles.radius[i as usize])
            .fold(f32::INFINITY, f32::min);
        min_y = min_y.min(low);
        max_y = max_y.max(low);
        if kin.contact[foot] > 0.0 {
            com_contato += 1;
        }
        contato += kin.contact[foot];
    }
    println!(
        "  pé {} parado por 2 s: velocidade rms vertical {:.4} m/s, horizontal {:.4} m/s; sola de {:+.2} a {:+.2} mm; em contato em {:.0}% dos passos, fração média das partículas de contato {:.2}; massa do pé {:.2} kg de {:.1} kg",
        c.inst.bones[foot].name,
        (vy2 / n as f32).sqrt(),
        (vt2 / n as f32).sqrt(),
        min_y * 1000.0,
        max_y * 1000.0,
        100.0 * com_contato as f32 / n as f32,
        contato / n as f32,
        c.inst.bones[foot].mass,
        c.inst.total_mass
    );
}

fn rastreamento(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig, freq: f32, amp: f32) {
    let probe = cena(def, reg, cfg.clone(), &SpawnOptions::default(), 0.3);
    let root = probe.inst.root;
    let opts = SpawnOptions {
        fixed_bones: vec![root],
        ..SpawnOptions::default()
    };
    let mut c = cena(def, reg, cfg, &opts, 0.3);
    let leg = c.inst.legs[0].clone();
    let (jh, jk) = (leg.joints[0], leg.joints[1]);
    let g = GaitController::new(&c.inst, GaitPattern::Auto);
    let gl = g
        .legs
        .iter()
        .find(|l| l.leg == 0)
        .cloned()
        .expect("perna 0");
    let dt = c.sim.config.dt;
    let n = (3.0 / dt) as u32;
    let mut alvo = vec![Quat::IDENTITY; c.inst.joints.len()];
    let (mut max_h, mut min_h) = (f32::NEG_INFINITY, f32::INFINITY);
    let mut lag_acc = 0.0f32;
    let mut lag_n = 0;
    let mut joelho = 0.0;
    for s in 0..n {
        let t = s as f32 * dt;
        let q = amp * (TAU * freq * t).sin();
        alvo[jh] = Quat::from_axis_angle(gl.hip_axis, gl.hip_forward * q);
        // degrau de joelho em t = 1,5 s
        let kq = if t > 1.5 { 0.8 } else { 0.0 };
        alvo[jk] = Quat::from_axis_angle(gl.knee_axis, gl.knee_flex * kq);
        let kin = passo(&mut c, &alvo, 0.01);
        let a = angulo(&c.inst, &kin, jh) * gl.hip_forward;
        if t > 1.0 && t < 1.5 {
            max_h = max_h.max(a);
            min_h = min_h.min(a);
            lag_acc += (q - a).abs();
            lag_n += 1;
        }
        if (t - 1.75).abs() < dt * 0.5 {
            joelho = angulo(&c.inst, &kin, jk) * gl.knee_flex;
        }
    }
    let kin = BodyKinematics::compute(&c.inst, &c.sim);
    let joelho_final = angulo(&c.inst, &kin, jk) * gl.knee_flex;
    println!(
        "  quadril ±{amp:.2} rad a {freq:.1} Hz: feito {:+.2}..{:+.2} rad (amplitude {:.0}%), erro médio {:.2} rad; joelho degrau 0,8 rad: {:.2} rad em 0,25 s, {:.2} rad em 1,5 s",
        min_h,
        max_h,
        100.0 * 0.5 * (max_h - min_h) / amp,
        lag_acc / lag_n.max(1) as f32,
        joelho,
        joelho_final
    );
}

fn empurrao(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig) {
    let mut c = cena(def, reg, cfg, &SpawnOptions::default(), 0.005);
    let g = GaitController::new(&c.inst, GaitPattern::Auto);
    let dt = c.sim.config.dt;
    let mut alvo = vec![Quat::IDENTITY; c.inst.joints.len()];
    for _ in 0..(1.0 / dt) as u32 {
        passo(&mut c, &alvo, 0.05);
    }
    let x0 = c.inst.center_of_mass(&c.sim);
    let pes0: Vec<Vec3> = c
        .inst
        .legs
        .iter()
        .map(|l| c.inst.bone_frame(&c.sim, l.foot).centroid)
        .collect();
    let n = (1.0 / dt) as u32;
    for s in 0..=n {
        let q = -0.3 * s as f32 / n as f32;
        for gl in &g.legs {
            let leg = &c.inst.legs[gl.leg];
            alvo[leg.joints[0]] = Quat::from_axis_angle(gl.hip_axis, gl.hip_forward * q);
        }
        passo(&mut c, &alvo, 0.05);
    }
    let x = c.inst.center_of_mass(&c.sim);
    let desl: Vec<String> = c
        .inst
        .legs
        .iter()
        .zip(&pes0)
        .map(|(l, p0)| {
            format!(
                "{:+.1}",
                (c.inst.bone_frame(&c.sim, l.foot).centroid.z - p0.z) * 100.0
            )
        })
        .collect();
    println!(
        "  quadris de 0 a −0,3 rad (pé para trás) em 1 s: corpo avançou {:+.3} m (altura {:+.3} m); pés deslizaram (cm, z): {}",
        x.z - x0.z,
        x.y - x0.y,
        desl.join(" ")
    );
}

fn padrao_de(nome: &str) -> GaitPattern {
    match nome {
        "walk" => GaitPattern::Walk,
        "trot" => GaitPattern::Trot,
        "pace" => GaitPattern::Pace,
        "bound" => GaitPattern::Bound,
        _ => GaitPattern::Auto,
    }
}

fn marcha(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig, segundos: f32) {
    let padrao = padrao_de(std::env::var("DIAG_PADRAO").as_deref().unwrap_or("auto"));
    let ajustes = std::env::var("DIAG_MARCHA").unwrap_or_default();
    marcha_com(def, reg, cfg, segundos, padrao, &ajustes, true);
}

/// Varredura de parâmetros da marcha (uma linha por combinação).
fn varredura(def: &BodyDef, reg: &MaterialRegistry, cfg: SimConfig) {
    let base = std::env::var("DIAG_MARCHA").unwrap_or_default();
    let grade: Vec<String> = std::env::var("DIAG_GRADE")
        .unwrap_or_else(|_| {
            "amp=0.2;amp=0.3|joelho=0.4;joelho=0.7|apoio=0.05;apoio=-0.1|freq=0.8;freq=1.2".into()
        })
        .split('|')
        .map(String::from)
        .collect();
    let mut combos: Vec<String> = vec![String::new()];
    for eixo in &grade {
        let mut novo = Vec::new();
        for c in &combos {
            for v in eixo.split(';') {
                novo.push(if c.is_empty() {
                    v.to_string()
                } else {
                    format!("{c},{v}")
                });
            }
        }
        combos = novo;
    }
    let padroes: Vec<String> = std::env::var("DIAG_PADROES")
        .unwrap_or_else(|_| "walk,trot".into())
        .split(',')
        .map(String::from)
        .collect();
    for p in padroes.iter().map(String::as_str) {
        for c in &combos {
            let ajustes = format!("{base},{c}");
            let (d, lat, caiu, slip) =
                marcha_com(def, reg, cfg.clone(), 10.0, padrao_de(p), &ajustes, false);
            println!(
                "  {p:5} {c:44} → {d:+.2} m, lateral {lat:+.2}{}, desliza {slip:.3} m/s",
                if caiu { " TOMBOU" } else { "" }
            );
        }
    }
}

fn marcha_com(
    def: &BodyDef,
    reg: &MaterialRegistry,
    cfg: SimConfig,
    segundos: f32,
    padrao: GaitPattern,
    ajustes: &str,
    falar: bool,
) -> (f32, f32, bool, f32) {
    let mut c = cena(def, reg, cfg, &SpawnOptions::default(), 0.005);
    let mut g = GaitController::new(&c.inst, padrao);
    {
        for item in ajustes.split(',') {
            let mut kv = item.split('=');
            let (Some(k), Some(x)) = (kv.next(), kv.next().and_then(|x| x.parse::<f32>().ok()))
            else {
                continue;
            };
            match k.trim() {
                "freq" => g.frequency = x,
                "amp" => g.hip_amplitude = x,
                "joelho" => g.knee_amplitude = x,
                "apoio" => g.stance_knee = x,
                "balanco" => g.duty_swing = x,
                "ajuda" => g.assist = x,
                "pre" => g.pretension = x,
                "vies" => g.hip_bias = x,
                "vel" => g.speed = x,
                "altura" => g.step_height = x,
                "nivel" => g.level_gain = x,
                "alt" => g.height_gain = x,
                "cd" => g.balance_cd = x,
                "cv" => g.balance_cv = x,
                "giro" => g.turn = x,
                "forca" => g.stance_strength = x,
                "puxa" => g.stance_pull = x,
                "rumo" => g.heading_gain = x,
                "reflexo" => g.roll_reflex = x,
                "forca_balanco" => g.swing_strength = x,
                _ => {}
            }
        }
    }
    let dt = c.sim.config.dt;
    let vel = g.speed;
    g.speed = 0.0;
    for s in 0..(1.0 / dt) as u32 {
        g.update(&c.inst, &mut c.sim, &mut c.driver, dt);
        if falar && std::env::var("DIAG_GEOM").is_ok() && s % 3 == 0 && s <= 30 {
            let kin = BodyKinematics::compute(&c.inst, &c.sim);
            let r = kin.bones[c.inst.root].frame;
            println!(
                "  s {s}: raiz y {:.3} cima {:.3} | ângulos medidos perna 0: {:+.3} {:+.3}",
                r.centroid.y,
                r.rotation * Vec3::Y,
                angulo(&c.inst, &kin, c.inst.legs[0].joints[0]),
                angulo(&c.inst, &kin, c.inst.legs[0].joints[1])
            );
            for gl in g.legs.iter().take(1) {
                println!(
                    "    perna {} eixo {:.2} quadril {:.3} fim {:.3} L {:.3},{:.3} dirs {:.2},{:.2} dobra {} alvo {:+.3} {:+.3} {:+.3}",
                    gl.leg,
                    gl.plane_axis,
                    gl.hip_anchor,
                    gl.end_rest,
                    gl.lengths[0],
                    gl.lengths[1],
                    gl.rest_dirs[0],
                    gl.rest_dirs[1],
                    gl.bend,
                    gl.target[0],
                    gl.target[1],
                    gl.target[2]
                );
            }
        }
        c.sim.step();
    }
    g.speed = vel;
    let x0 = c.inst.center_of_mass(&c.sim);
    let y_pe = x0.y;
    let mut y_min = f32::INFINITY;
    let n = (segundos / dt) as u32;
    let mut slip_acc = 0.0f32;
    let mut slip_n = 0usize;
    let mut clear = vec![0.0f32; c.inst.legs.len()];
    let mut hip_min = vec![f32::INFINITY; c.inst.legs.len()];
    let mut hip_max = vec![f32::NEG_INFINITY; c.inst.legs.len()];
    let mut queda = false;
    for s in 0..n {
        g.update(&c.inst, &mut c.sim, &mut c.driver, dt);
        c.sim.step();
        let kin = BodyKinematics::compute(&c.inst, &c.sim);
        for (l, leg) in c.inst.legs.iter().enumerate() {
            let foot = &c.inst.bones[leg.foot];
            let tocando: Vec<u32> = foot
                .particles
                .iter()
                .chain(foot.flesh.iter())
                .copied()
                .filter(|&i| {
                    c.sim.particles.pos[i as usize].y - c.sim.particles.radius[i as usize] < 0.003
                })
                .collect();
            if !tocando.is_empty() {
                let v = tocando
                    .iter()
                    .map(|&i| c.sim.particles.vel[i as usize])
                    .sum::<Vec3>()
                    / tocando.len() as f32;
                slip_acc += Vec3::new(v.x, 0.0, v.z).length();
                slip_n += 1;
            } else {
                let low = foot
                    .particles
                    .iter()
                    .chain(foot.flesh.iter())
                    .map(|&i| {
                        c.sim.particles.pos[i as usize].y - c.sim.particles.radius[i as usize]
                    })
                    .fold(f32::INFINITY, f32::min);
                clear[l] = clear[l].max(low);
            }
            let a = angulo(&c.inst, &kin, leg.joints[0]);
            if s as f32 * dt > 2.0 {
                hip_min[l] = hip_min[l].min(a);
                hip_max[l] = hip_max[l].max(a);
            }
        }
        let up = kin.bones[c.inst.root].frame.rotation * Vec3::Y;
        queda |= up.y < 0.3;
        y_min = y_min.min(kin.com.y);
        let janela: Vec<f32> = std::env::var("DIAG_TRACO")
            .ok()
            .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
            .unwrap_or_default();
        if janela.len() == 2
            && (s as f32 * dt) >= janela[0]
            && (s as f32 * dt) < janela[1]
            && s % 4 == 0
        {
            let t = g.targets(&c.inst);
            let mut linha = format!(
                "    t {:5.2} x {:+.3} y {:.3}",
                s as f32 * dt,
                kin.com.z - x0.z,
                kin.com.y
            );
            for (l, leg) in c.inst.legs.iter().enumerate() {
                let gl = g.legs.iter().find(|gl| gl.leg == l).expect("perna");
                let (jh, jk) = (leg.joints[0], leg.joints[1]);
                let alvo_h = twist_angle(t.rotation[jh], gl.hip_axis) * gl.hip_forward;
                let alvo_k = twist_angle(t.rotation[jk], gl.knee_axis) * gl.knee_flex;
                let h = angulo(&c.inst, &kin, jh) * gl.hip_forward;
                let k = angulo(&c.inst, &kin, jk) * gl.knee_flex;
                let toca = c.inst.bones[leg.foot].particles.iter().any(|&i| {
                    c.sim.particles.pos[i as usize].y - c.sim.particles.radius[i as usize] < 0.003
                });
                linha += &format!(
                    " | {} f{:.2} q {:+.2}/{:+.2} j {:+.2}/{:+.2}{}",
                    c.inst.bones[leg.foot].name,
                    gl.phase,
                    alvo_h,
                    h,
                    alvo_k,
                    k,
                    if toca { " A" } else { " -" }
                );
            }
            println!("{linha}");
        }
    }
    let x = c.inst.center_of_mass(&c.sim);
    let v_corpo = (x.z - x0.z) / segundos;
    let slip = slip_acc / slip_n.max(1) as f32;
    if !falar {
        let kin = BodyKinematics::compute(&c.inst, &c.sim);
        let f = kin.bones[c.inst.root].frame.rotation * g.forward;
        println!("    (rumo final {:+.0}°)", (-f.x).atan2(f.z).to_degrees());
        if std::env::var("DIAG_ALTURA").is_ok() {
            println!("    (centro de massa em pé {y_pe:.3} m, mínimo andando {y_min:.3} m)");
        }
        return (x.z - x0.z, x.x - x0.x, queda, slip);
    }
    let amp: Vec<String> = hip_min
        .iter()
        .zip(&hip_max)
        .map(|(a, b)| format!("{:.2}", 0.5 * (b - a)))
        .collect();
    let cl: Vec<String> = clear.iter().map(|h| format!("{:.1}", h * 100.0)).collect();
    println!(
        "  marcha {:?} {:.2} Hz quadril ±{:.2} joelho {:.2}: {:+.3} m em {segundos} s ({:+.3} m/s), lateral {:+.3} m{}; pé no apoio desliza {:.3} m/s em média; altura máx. do pé no balanço (cm): {}; amplitude real do quadril (rad): {}",
        g.pattern,
        g.frequency,
        g.hip_amplitude,
        g.knee_amplitude,
        x.z - x0.z,
        v_corpo,
        x.x - x0.x,
        if queda { " (TOMBOU)" } else { "" },
        slip_acc / slip_n.max(1) as f32,
        cl.join(" "),
        amp.join(" ")
    );
    (x.z - x0.z, x.x - x0.x, queda, slip)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let teste = args.first().cloned().unwrap_or_else(|| "todos".into());
    let sub: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(16);
    let it: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3);
    let col: u32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1);
    let humano = args.iter().any(|a| a == "humano");
    let mut reg = MaterialRegistry::builtin();
    ensure_body_materials(&mut reg);
    let def = if humano {
        generate(&BodyParams::default(), 7)
    } else {
        criatura(&reg)
    };
    let primeiro = args.iter().any(|a| a == "primeiro");
    let cfg = config(sub, it, col, primeiro);
    println!(
        "corpo '{}' ({} ossos, {} músculos), Sim {}×{} (subpassos × iterações), contatos em {} iteração(ões) {}; chão: colisor plano de terra",
        def.name,
        def.bones.len(),
        def.muscles.len(),
        sub,
        it,
        col,
        if primeiro {
            "antes do shape matching (ordem antiga)"
        } else {
            "por último (Auto)"
        }
    );
    let todos = teste == "todos";
    if todos || teste == "capacidade" {
        println!("[capacidade]");
        capacidade(&def, &reg, cfg.clone());
    }
    if todos || teste == "carga" {
        println!("[carga]");
        for pre in [0.01, 0.05, 0.15] {
            carga(&def, &reg, cfg.clone(), pre);
        }
    }
    if todos || teste == "pe" {
        println!("[pé parado]");
        pe_parado(&def, &reg, cfg.clone());
    }
    if todos || teste == "atrito" {
        println!("[atrito]");
        atrito_bloco(&reg, cfg.clone());
        atrito(&def, &reg, cfg.clone(), &SpawnOptions::default());
        println!("  (sola mole: rigid_support = false)");
        atrito(
            &def,
            &reg,
            cfg.clone(),
            &SpawnOptions {
                rigid_support: false,
                ..SpawnOptions::default()
            },
        );
    }
    if todos || teste == "rastreamento" {
        println!("[rastreamento] (tronco preso no ar)");
        for (f, a) in [(1.0, 0.3), (2.0, 0.3), (2.0, 0.6)] {
            rastreamento(&def, &reg, cfg.clone(), f, a);
        }
    }
    if todos || teste == "empurrao" {
        println!("[empurrão no apoio]");
        empurrao(&def, &reg, cfg.clone());
    }
    if teste == "varredura" {
        println!("[varredura da marcha]");
        varredura(&def, &reg, cfg.clone());
    }
    if todos || teste == "marcha" {
        println!("[marcha atual]");
        marcha(&def, &reg, cfg.clone(), 10.0);
    }
}
