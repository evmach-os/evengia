//! Cenas de referência por fenômeno, em 2D e 3D, imprimindo métricas que mostram o
//! comportamento (massa, energia, quebras, hash e medidas específicas de cada cena).
//!
//! Uso: `cargo run -p sim-core --release --example cenas_referencia -- <cena> [--2d|--3d]`
//! Cenas: pilha, rigido, mole, bandeira, corda, liquido, granular, gas, musculo, misto, calor,
//! colisores (todos os tipos e limites do mundo), sono (partículas dormindo acordam), api (pino, ângulo, alvo cinemático, impulso, raio,
//! vizinhos, remoção e compactação),
//! todas (padrão). Sem `--2d`/`--3d`, roda as duas dimensões.

use sim_core::scenes::{self, Scene};
use sim_core::{Dim, Sim, SimEvent, Vec3};

fn header(nome: &str, dim: Dim) {
    println!();
    println!(
        "=== {nome} ({}) ===",
        if dim == Dim::D2 { "2D" } else { "3D" }
    );
}

fn linha(sim: &Sim, extra: &str) {
    let m = sim.metrics();
    println!(
        "t={:5.2}s n={:5} massa={:8.3}kg Ec={:9.3}J Ep={:10.2}J vmax={:6.2} sub={:2} quebras={:3} grupos={:3} hash={:016x} {extra}",
        sim.time,
        m.particles,
        m.total_mass,
        m.kinetic_energy,
        m.potential_energy,
        m.max_speed,
        m.substeps,
        m.broken,
        m.shape_groups,
        sim.state_hash(),
    );
    if m.non_finite {
        println!("  !! valores não finitos detectados");
    }
}

fn pos(sim: &Sim, i: u32) -> Vec3 {
    sim.particles.pos[i as usize]
}

fn media(sim: &Sim, ids: &[u32]) -> Vec3 {
    let alive: Vec<u32> = ids
        .iter()
        .copied()
        .filter(|&i| sim.particles.is_alive(i))
        .collect();
    if alive.is_empty() {
        return Vec3::ZERO;
    }
    alive.iter().map(|&i| pos(sim, i)).sum::<Vec3>() / alive.len() as f32
}

fn rodar(s: &mut Scene, segundos: f32, a_cada: f32, extra: impl FnMut(&Sim) -> String) {
    rodar_com(s, segundos, a_cada, |_| {}, extra);
}

/// Como `rodar`, chamando `cada` depois de todo passo (para acumular eventos).
fn rodar_com(
    s: &mut Scene,
    segundos: f32,
    a_cada: f32,
    mut cada: impl FnMut(&Sim),
    mut extra: impl FnMut(&Sim) -> String,
) {
    let passos = (segundos / s.sim.config.dt).round() as u32;
    let k = ((a_cada / s.sim.config.dt).round() as u32).max(1);
    linha(&s.sim, &extra(&s.sim));
    for p in 1..=passos {
        s.sim.step();
        cada(&s.sim);
        if p % k == 0 {
            linha(&s.sim, &extra(&s.sim));
        }
    }
}

fn pilha(dim: Dim) {
    header("pilha de partículas", dim);
    let mut s = scenes::pile(dim, if dim == Dim::D3 { 10 } else { 20 });
    let ids = s.tags["pile"].clone();
    rodar(&mut s, 4.0, 0.5, |sim| {
        let ymax = ids.iter().map(|&i| pos(sim, i).y).fold(0.0f32, f32::max);
        let ymin = ids.iter().map(|&i| pos(sim, i).y).fold(f32::MAX, f32::min);
        format!("altura={ymax:.3} base={ymin:.4}")
    });
}

fn rigido(dim: Dim) {
    header("sólido rígido com fratura", dim);
    let mut s = scenes::rigid_fracture(dim);
    let low = s.tags["pedra_baixa"].clone();
    let high = s.tags["pedra_alta"].clone();
    let wood = s.tags["madeira"].clone();
    let cont = std::cell::Cell::new((0usize, 0usize, 0.0f32));
    let cada = |sim: &Sim| {
        let (mut q, mut i, mut imax) = cont.get();
        for e in &sim.events {
            match e {
                SimEvent::Break { .. } => q += 1,
                SimEvent::Impact { impulse, .. } => {
                    i += 1;
                    imax = imax.max(*impulse);
                }
                _ => {}
            }
        }
        cont.set((q, i, imax));
    };
    rodar_com(&mut s, 3.0, 0.25, cada, |sim| {
        let (eventos, impactos, imax) = cont.get();
        let grupos_de = |ids: &[u32]| {
            sim.constraints
                .shape
                .iter()
                .filter(|g| g.particles.iter().any(|p| ids.contains(p)))
                .count()
        };
        format!(
            "pedaços: baixa={} alta={} madeira={} | y_alta={:.2} | eventos quebra={eventos} impacto={impactos} (máx {imax:.1} N·s)",
            grupos_de(&low),
            grupos_de(&high),
            grupos_de(&wood),
            media(sim, &high).y
        )
    });
    // a pedra baixa deve continuar rígida: distâncias internas preservadas
    let sim = &s.sim;
    let g = sim
        .constraints
        .shape
        .iter()
        .find(|g| g.particles.contains(&low[0]))
        .cloned();
    if let Some(g) = g {
        let mut err = 0.0f32;
        let p0 = sim.particles.pos[g.particles[0] as usize];
        let q0 = g.rest_offsets[0];
        for (k, &pi) in g.particles.iter().enumerate() {
            let d = (sim.particles.pos[pi as usize] - p0).length();
            let r = (g.rest_offsets[k] - q0).length();
            err = err.max((d - r).abs());
        }
        println!(
            "pedra baixa: {} partículas no grupo, erro máx. de forma {err:.5} m",
            g.particles.len()
        );
    }
}

fn mole(dim: Dim) {
    header("corpo mole (carne)", dim);
    let mut s = scenes::soft_body(dim);
    let ids = s.tags["carne"].clone();
    let vol0: f32 = s.sim.constraints.volume.iter().map(|v| v.rest.abs()).sum();
    rodar(&mut s, 3.0, 0.25, |sim| {
        let ymax = ids.iter().map(|&i| pos(sim, i).y).fold(0.0f32, f32::max);
        let ymin = ids.iter().map(|&i| pos(sim, i).y).fold(f32::MAX, f32::min);
        let vol: f32 = sim
            .constraints
            .volume
            .iter()
            .map(|v| {
                let x: Vec<Vec3> =
                    v.p.iter()
                        .filter(|&&k| k != sim_core::NONE_INDEX)
                        .map(|&k| pos(sim, k))
                        .collect();
                if x.len() == 4 {
                    ((x[1] - x[0]).dot((x[2] - x[0]).cross(x[3] - x[0])) / 6.0).abs()
                } else {
                    ((x[1] - x[0]).cross(x[2] - x[0]).z * 0.5).abs()
                }
            })
            .sum();
        format!(
            "altura={:.3} base={ymin:.3} volume/repouso={:.4}",
            ymax - ymin,
            if vol0 > 0.0 { vol / vol0 } else { 0.0 }
        )
    });
}

fn bandeira(dim: Dim) {
    header("bandeira (tecido preso com vento)", dim);
    let mut s = scenes::flag(dim);
    let tip = s.tags["ponta"].clone();
    let mut hist: Vec<f32> = Vec::new();
    rodar(&mut s, 4.0, 0.25, |sim| {
        let t = media(sim, &tip);
        hist.push(if dim == Dim::D3 { t.z } else { t.y });
        let mut stretch = 0.0f32;
        for d in &sim.constraints.distance {
            if d.kind == sim_core::DistanceKind::Structural {
                let l = (pos(sim, d.a) - pos(sim, d.b)).length();
                stretch = stretch.max((l - d.rest) / d.rest);
            }
        }
        format!(
            "ponta=({:.2},{:.2},{:.2}) estiramento_max={:.3}",
            t.x, t.y, t.z, stretch
        )
    });
    // tremulação: desvio padrão da posição lateral da ponta depois de 1 s
    let tail: Vec<f32> = hist.iter().skip(4).copied().collect();
    let m = tail.iter().sum::<f32>() / tail.len().max(1) as f32;
    let sd =
        (tail.iter().map(|x| (x - m) * (x - m)).sum::<f32>() / tail.len().max(1) as f32).sqrt();
    println!("tremulação (desvio da ponta): {sd:.3} m");
}

fn corda(dim: Dim) {
    header("corda com peso", dim);
    let mut s = scenes::rope(dim);
    let end = s.tags["ponta"][0];
    rodar(&mut s, 4.0, 0.25, |sim| {
        let mut stretch = 0.0f32;
        for d in &sim.constraints.distance {
            if d.kind == sim_core::DistanceKind::Structural {
                let l = (pos(sim, d.a) - pos(sim, d.b)).length();
                stretch = stretch.max((l - d.rest) / d.rest);
            }
        }
        let p = pos(sim, end);
        format!("ponta=({:.2},{:.2}) estiramento_max={stretch:.4}", p.x, p.y)
    });
}

fn liquido(dim: Dim) {
    header("líquido em caixa (PBF)", dim);
    let mut s = scenes::liquid_box(dim, if dim == Dim::D3 { 12 } else { 24 });
    let ids = s.tags["agua"].clone();
    let respingos = std::cell::Cell::new((0usize, 0.0f32));
    let cada = |sim: &Sim| {
        let (mut n, mut vmax) = respingos.get();
        for e in &sim.events {
            if let SimEvent::Splash { speed, .. } = e {
                n += 1;
                vmax = vmax.max(*speed);
            }
        }
        respingos.set((n, vmax));
    };
    rodar_com(&mut s, 4.0, 0.5, cada, |sim| {
        let m = sim.metrics();
        let ymax = ids.iter().map(|&i| pos(sim, i).y).fold(0.0f32, f32::max);
        let (n, vmax) = respingos.get();
        format!(
            "compressão_média={:.2}% densidade_max={:.3} superfície={ymax:.3} respingos={n} (até {vmax:.1} m/s)",
            m.liquid_compression * 100.0,
            m.liquid_density_max
        )
    });
}

fn angulo(sim: &Sim, ids: &[u32]) -> (f32, f32, f32) {
    let alive: Vec<Vec3> = ids
        .iter()
        .filter(|&&i| sim.particles.is_alive(i))
        .map(|&i| pos(sim, i))
        .collect();
    let h = alive.iter().map(|p| p.y).fold(0.0f32, f32::max);
    // raio do monte: percentil 95 da distância horizontal ao eixo
    let mut rr: Vec<f32> = alive
        .iter()
        .map(|p| (p.x * p.x + p.z * p.z).sqrt())
        .collect();
    rr.sort_by(|a, b| a.total_cmp(b));
    let r = rr[((rr.len() as f32 * 0.95) as usize).min(rr.len() - 1)];
    (h, r, (h / r.max(1e-3)).atan().to_degrees())
}

fn granular(dim: Dim) {
    for wet in [false, true] {
        header(
            if wet {
                "granular MOLHADO (terra)"
            } else {
                "granular SECO (terra)"
            },
            dim,
        );
        let mut s = scenes::granular_column(dim, wet);
        let ids = s.tags["terra"].clone();
        rodar(&mut s, 3.0, 0.5, |sim| {
            let (h, r, a) = angulo(sim, &ids);
            format!("altura={h:.3} raio={r:.3} ângulo={a:.1}°")
        });
        let (_, _, a) = angulo(&s.sim, &ids);
        println!(
            "ângulo de repouso {}: {a:.1}°",
            if wet { "molhado" } else { "seco" }
        );
    }
}

fn gas(dim: Dim) {
    header("gás quente subindo", dim);
    let mut s = scenes::hot_gas(dim);
    let ids = s.tags["fumaca"].clone();
    rodar(&mut s, 4.0, 0.5, |sim| {
        let c = media(sim, &ids);
        let t: f32 = ids
            .iter()
            .map(|&i| sim.particles.temperature[i as usize])
            .sum::<f32>()
            / ids.len() as f32;
        let v: f32 = ids
            .iter()
            .map(|&i| sim.particles.vel[i as usize].y)
            .sum::<f32>()
            / ids.len() as f32;
        format!("altura_média={:.2} vy_média={v:.2} T_média={t:.1}°C", c.y)
    });
}

fn musculo(dim: Dim) {
    header("músculo contraindo dois blocos", dim);
    let mut s = scenes::muscle(dim);
    let a = s.tags["bloco_a"].clone();
    let b = s.tags["bloco_b"].clone();
    let passos = (3.0 / s.sim.config.dt) as u32;
    let d0 = (media(&s.sim, &a) - media(&s.sim, &b)).length();
    println!("distância inicial entre centros: {d0:.3} m");
    for p in 0..=passos {
        let t = p as f32 * s.sim.config.dt;
        // ativação: 0 até 0,5 s, 1 até 2 s, depois 0
        s.sim.constraints.muscle[0].activation = if (0.5..2.0).contains(&t) { 1.0 } else { 0.0 };
        if p > 0 {
            s.sim.step();
        }
        if p % 15 == 0 {
            let m = s.sim.constraints.muscle[0];
            let d = (media(&s.sim, &a) - media(&s.sim, &b)).length();
            linha(
                &s.sim,
                &format!(
                    "ativação={:.0} comprimento={:.3} alvo={:.3} tensão={:.1}N dist_blocos={d:.3}",
                    m.activation,
                    m.length,
                    m.target_length(),
                    m.tension
                ),
            );
        }
    }
}

fn misto(dim: Dim) {
    header("cena mista fogo + tecido + água + madeira", dim);
    let mut s = scenes::mixed(dim);
    let pano = s.tags["pano"].clone();
    rodar(&mut s, 5.0, 0.5, |sim| {
        let m = sim.metrics();
        let tp = pano
            .iter()
            .filter(|&&i| sim.particles.is_alive(i))
            .map(|&i| sim.particles.temperature[i as usize])
            .fold(f32::MIN, f32::max);
        let um = pano
            .iter()
            .filter(|&&i| sim.particles.is_alive(i))
            .map(|&i| sim.particles.moisture[i as usize])
            .sum::<f32>()
            / pano.len() as f32;
        format!(
            "Tmax={:.0}°C T_pano_max={tp:.0}°C umidade_pano={um:.3} eventos={} finito={}",
            m.max_temperature, m.events, !m.non_finite
        )
    });
}

fn calor(dim: Dim) {
    header("difusão de calor (sistema isolado)", dim);
    let mut s = scenes::heat_diffusion(dim);
    let q = s.tags["quente"].clone();
    let f = s.tags["frio"].clone();
    let e0 = s.sim.total_thermal_energy();
    let media_t = |sim: &Sim, ids: &[u32]| {
        ids.iter()
            .map(|&i| sim.particles.temperature[i as usize])
            .sum::<f32>()
            / ids.len() as f32
    };
    rodar(&mut s, 60.0, 6.0, |sim| {
        let e = sim.total_thermal_energy();
        format!(
            "T_quente={:.2} T_frio={:.2} energia_térmica={e:.1}J erro_rel={:.2e}",
            media_t(sim, &q),
            media_t(sim, &f),
            (e - e0) / e0
        )
    });
}

fn colisores(dim: Dim) {
    header(
        "colisores: terreno, caixa girada, esfera, cápsula e limites do mundo",
        dim,
    );
    let mut s = scenes::colliders(dim);
    let ids = s.tags["pedras"].clone();
    rodar(&mut s, 3.0, 0.5, |sim| {
        let vivas = ids.iter().filter(|&&i| sim.particles.is_alive(i)).count();
        let mut dentro = 0;
        for &i in &ids {
            if sim.particles.is_alive(i) {
                let x = pos(sim, i);
                let r = sim.particles.radius[i as usize];
                for c in &sim.colliders {
                    if c.shape.signed_distance(x).0 < -0.5 * r {
                        dentro += 1;
                    }
                }
            }
        }
        format!("vivas={vivas}/{} penetrando_colisor={dentro}", ids.len())
    });
}

fn sono(dim: Dim) {
    header("partículas dormindo acordam com impacto", dim);
    let mut s = scenes::empty(dim, 61);
    scenes::add_box(&mut s.sim, s.mats.ground, 0.0);
    let r = 0.05;
    let base = sim_core::builders::particle_of(&s.sim, s.mats.stone, sim_core::BodyId(1));
    let pilha = sim_core::builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-0.2, r, 0.0),
        [5, 3, 3],
        r,
        base,
        1.0,
        None,
    );
    // assenta e põe para dormir
    s.sim.step_n(60);
    for &i in &pilha.particles {
        s.sim.sleep(i);
    }
    let bola = sim_core::builders::particle_of(&s.sim, s.mats.metal, sim_core::BodyId(2));
    sim_core::builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-0.05, 2.0, 0.0),
        [2, 2, 2],
        r,
        bola,
        1.0,
        None,
    );
    let ids = pilha.particles.clone();
    rodar(&mut s, 1.5, 0.125, |sim| {
        let dormindo = ids
            .iter()
            .filter(|&&i| {
                sim.particles.flags[i as usize].contains(sim_core::ParticleFlags::SLEEPING)
            })
            .count();
        format!("bloco dormindo: {dormindo}/{}", ids.len())
    });
}

fn api(dim: Dim) {
    header(
        "API: pino, ângulo, alvo cinemático, impulso, raio, vizinhos, remoção",
        dim,
    );
    let mut s = scenes::empty(dim, 67);
    scenes::add_box(&mut s.sim, s.mats.ground, 0.0);
    let r = 0.04;
    // pêndulo de 6 elos: pino no topo e limites de ângulo de 150° a 180° entre elos
    let t = sim_core::builders::particle_of(&s.sim, s.mats.wood, sim_core::BodyId(1));
    let elo = sim_core::builders::spawn_rope(
        &mut s.sim,
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(0.6, 2.0, 0.0),
        6,
        r,
        t,
        0.0,
        f32::INFINITY,
        false,
    );
    let topo = elo.particles[0];
    s.sim.add_pin(topo, Vec3::new(0.0, 2.0, 0.0), 0.0);
    for w in elo.particles.windows(3) {
        s.sim.add_angle(
            w[0],
            w[1],
            w[2],
            150f32.to_radians(),
            std::f32::consts::PI,
            1e-6,
        );
    }
    // plataforma cinemática com uma caixa em cima (o atrito arrasta a caixa)
    let pt = sim_core::builders::particle_of(&s.sim, s.mats.stone, sim_core::BodyId(2));
    let plataforma = sim_core::builders::spawn_lattice(
        &mut s.sim,
        Vec3::new(-2.0, 0.3, 0.0),
        [8, 1, 1],
        0.05,
        pt,
        0.0,
    );
    for &i in &plataforma {
        s.sim.particles.flags[i as usize].insert(sim_core::ParticleFlags::KINEMATIC);
    }
    let ct = sim_core::builders::particle_of(&s.sim, s.mats.wood, sim_core::BodyId(3));
    sim_core::builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-1.75, 0.4, 0.0),
        [2, 2, 1],
        0.05,
        ct,
        1.0,
        None,
    );
    let x0 = s
        .sim
        .body_center_of_mass(sim_core::BodyId(3))
        .unwrap_or(Vec3::ZERO);
    for passo in 0..120 {
        // a plataforma anda 1 m/s para +x
        for &i in &plataforma {
            let alvo = s.sim.particles.pos[i as usize] + Vec3::new(1.0 / 60.0, 0.0, 0.0);
            s.sim.set_kinematic_target(i, alvo);
        }
        if passo == 30 {
            // empurrão lateral no pêndulo
            let ponta = *elo.particles.last().unwrap_or(&topo);
            s.sim.apply_impulse(ponta, Vec3::new(0.0, 2.0, 0.0));
        }
        s.sim.step();
    }
    let x1 = s
        .sim
        .body_center_of_mass(sim_core::BodyId(3))
        .unwrap_or(Vec3::ZERO);
    println!(
        "caixa sobre a plataforma andou {:.3} m (plataforma andou 2,000 m)",
        x1.x - x0.x
    );
    let mut ang_min = std::f32::consts::PI;
    for w in elo.particles.windows(3) {
        let (a, b, c) = (pos(&s.sim, w[0]), pos(&s.sim, w[1]), pos(&s.sim, w[2]));
        let u = (a - b).normalize_or_zero();
        let v = (c - b).normalize_or_zero();
        ang_min = ang_min.min(u.dot(v).clamp(-1.0, 1.0).acos());
    }
    println!(
        "pêndulo: topo preso a {:.4} m do pino, menor ângulo entre elos {:.1}° (limite 150°)",
        (pos(&s.sim, topo) - Vec3::new(0.0, 2.0, 0.0)).length(),
        ang_min.to_degrees()
    );
    let hit = s.sim.raycast(Vec3::new(x1.x, 3.0, x1.z), Vec3::NEG_Y, 10.0);
    match hit {
        Some(h) => println!(
            "raio de cima da caixa: acertou {:?} a {:.3} m, normal {:.2?}",
            h.target, h.t, h.normal
        ),
        None => println!("raio de cima da caixa: nada"),
    }
    let ign = s.sim.raycast_ignoring(
        Vec3::new(x1.x, 3.0, x1.z),
        Vec3::NEG_Y,
        10.0,
        sim_core::BodyId(3),
    );
    if let Some(h) = ign {
        println!("ignorando a caixa: acertou {:?} a {:.3} m", h.target, h.t);
    }
    let viz = s.sim.neighbors_within(x1, 0.2);
    println!("vizinhos a 0,2 m do centro da caixa: {}", viz.len());
    let antes = s.sim.particles.alive_count();
    let removidas = s.sim.remove_body(sim_core::BodyId(3));
    let compactadas = s.sim.compact();
    println!(
        "remove_body(caixa): {removidas} partículas ({} → {}), compact removeu {compactadas} restrições",
        antes,
        s.sim.particles.alive_count()
    );
    s.sim.step_n(30);
    linha(&s.sim, "depois de remover");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cena = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "todas".into());
    let dims: Vec<Dim> = if args.iter().any(|a| a == "--2d") {
        vec![Dim::D2]
    } else if args.iter().any(|a| a == "--3d") {
        vec![Dim::D3]
    } else {
        vec![Dim::D2, Dim::D3]
    };
    let todas: &[(&str, fn(Dim))] = &[
        ("pilha", pilha),
        ("rigido", rigido),
        ("mole", mole),
        ("bandeira", bandeira),
        ("corda", corda),
        ("liquido", liquido),
        ("granular", granular),
        ("gas", gas),
        ("musculo", musculo),
        ("misto", misto),
        ("calor", calor),
        ("colisores", colisores),
        ("sono", sono),
        ("api", api),
    ];
    let mut achou = false;
    for (nome, f) in todas {
        if cena == "todas" || cena == *nome {
            achou = true;
            for &d in &dims {
                f(d);
            }
        }
    }
    if !achou {
        eprintln!(
            "cena desconhecida: {cena}. Use: {} ou todas",
            todas.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")
        );
        std::process::exit(2);
    }
}
