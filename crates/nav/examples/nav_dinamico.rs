//! Exemplo: navegação dinâmica numa área de 64 × 64 m (4 regiões de 32 m) com chão de
//! partículas (terra granular) e um muro de pedra com uma porta. Quatro mudanças no mundo, cada uma reconstruindo só a área
//! afetada, com o tempo medido (critério: < 1 s) e o caminho novo:
//!
//! 1. parede destruída (`mark_dirty` + `rebuild_dirty`) → o caminho passa pelo buraco;
//! 2. construção nova (detecção automática com `update_from_sim`, sem marcar nada);
//! 3. enchente num canal (varredura com orçamento determinístico de colunas, em várias chamadas)
//!    → quem não nada fica sem caminho; o nadador atravessa nadando;
//! 4. desabamento: monte de rochas e terreno afundado (diff do heightfield) e reconstrução da
//!    área inteira de 64 × 64 m.
//!
//! `cargo run -p nav --example nav_dinamico --release`

use materials::MaterialRegistry;
use nav::{
    AgentProfile, Movimento, NavConfig, NavWorld, Orcamento, Path, RelatorioNav, TabelaCustos,
};
use sim_core::{
    Aabb, Collider, Heightfield, ParticleDesc, ParticleFlags, Phase, Sim, SimConfig,
    StaticCollider, Vec3,
};
use sim_lod::{RegionCoord, RegionGrid};
use std::time::Instant;

const S: f32 = 64.0;

fn main() {
    let reg = MaterialRegistry::builtin();
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    let terra = reg.id("terra");
    let pedra = reg.id("pedra");
    let agua = reg.id("agua");

    let n = S as u32 + 1;
    sim.colliders.push(StaticCollider {
        shape: Collider::Heightfield(Heightfield {
            origin: Vec3::ZERO,
            cell: 1.0,
            nx: n,
            nz: n,
            heights: vec![0.0; (n * n) as usize],
        }),
        material: terra,
    });
    let r = 0.25f32;
    // chão de partículas (terra granular dormindo)
    for iz in 0..128 {
        for ix in 0..128 {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(ix as f32 * 0.5 + r, r, iz as f32 * 0.5 + r),
                radius: r,
                material: terra,
                flags: ParticleFlags::SLEEPING,
                ..Default::default()
            });
        }
    }
    // muro em x = 32 com porta em z ∈ [56, 58)
    let muro = |sim: &mut Sim, x: f32, z0: f32, z1: f32, porta: Option<(f32, f32)>| {
        let mut z = z0 + r;
        while z < z1 {
            if !porta.is_some_and(|(a, b)| z >= a && z < b) {
                for k in 0..5 {
                    sim.spawn_particle(ParticleDesc {
                        pos: Vec3::new(x + r, 0.75 + k as f32 * 0.5, z),
                        radius: r,
                        material: pedra,
                        flags: ParticleFlags::FIXED,
                        ..Default::default()
                    });
                }
            }
            z += 0.5;
        }
    };
    muro(&mut sim, 32.0, 0.0, S, Some((56.0, 58.0)));
    println!(
        "cena: {} partículas (chão de terra + muro de pedra com porta)",
        sim.particles.alive_count()
    );

    let mut nav = NavWorld::new(
        RegionGrid::new_columns(32.0),
        NavConfig::default(),
        &TabelaCustos::default(),
        &reg,
    )
    .expect("configuração válida");
    let regioes: Vec<RegionCoord> = (0..2)
        .flat_map(|z| (0..2).map(move |x| RegionCoord::new(x, 0, z)))
        .collect();
    let rel = nav.build_regions(&sim, &regioes);
    println!(
        "construção inicial: {} regiões, {} colunas, {} células, {} partículas, {:.1} ms",
        rel.regioes.len(),
        rel.colunas,
        nav.quantidade_celulas(),
        rel.particulas,
        rel.tempo_ms
    );

    let humano = AgentProfile::humano();
    let nadador = AgentProfile::nadador();
    let a = Vec3::new(10.0, 0.5, 20.0);
    let b = Vec3::new(54.0, 0.5, 20.0);
    let p0 = caminho(&nav, a, b, &humano, "inicial (pela porta)");

    // 1. parede destruída
    let buraco = Aabb::new(Vec3::new(31.5, 0.6, 18.0), Vec3::new(33.5, 5.0, 22.0));
    let ids = sim.particles_in(&buraco);
    for &i in &ids {
        sim.despawn_particle(i);
    }
    nav.mark_dirty(buraco);
    let rel = nav.rebuild_dirty(&sim);
    linha("1. parede destruída (mark_dirty)", &rel, ids.len());
    let p1 = caminho(&nav, a, b, &humano, "depois do buraco");
    println!(
        "   caminho encurtou {:.1} m; o anterior está desatualizado: {}",
        p0.as_ref().map_or(0.0, |p| p.comprimento) - p1.as_ref().map_or(0.0, |p| p.comprimento),
        p0.as_ref().is_some_and(|p| p.desatualizado(&nav))
    );

    // 2. construção nova: muro em x = 40 de z = 4 a 36 (detecção automática)
    let antes = sim.particles.alive_count();
    muro(&mut sim, 40.0, 4.0, 36.0, None);
    let rel = nav.update_from_sim(&sim, Orcamento::ilimitado());
    linha(
        "2. construção nova (update_from_sim)",
        &rel,
        sim.particles.alive_count() - antes,
    );
    caminho(&nav, a, b, &humano, "contornando a construção");

    // 3. enchente: canal de água em x ∈ [44, 48), 1 m acima do chão, em toda a região
    let antes = sim.particles.alive_count();
    for iz in 0..128 {
        for ix in 0..8 {
            for k in 0..2 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(
                        44.0 + ix as f32 * 0.5 + r,
                        0.75 + k as f32 * 0.5,
                        iz as f32 * 0.5 + r,
                    ),
                    radius: r,
                    material: agua,
                    phase: Phase::Liquid,
                    ..Default::default()
                });
            }
        }
    }
    let novas = sim.particles.alive_count() - antes;
    // orçamento determinístico: 2 regiões (8192 colunas) por chamada → 2 chamadas cobrem tudo
    let mut total = RelatorioNav::default();
    for chamada in 1..=2 {
        let rel = nav.update_from_sim(&sim, Orcamento::colunas(8192));
        println!(
            "   chamada {chamada}: regiões {:?}, {} colunas alteradas, {:.2} ms",
            rel.regioes.iter().map(|c| (c.x, c.z)).collect::<Vec<_>>(),
            rel.colunas_alteradas,
            rel.tempo_ms
        );
        let t = total.tempo_ms + rel.tempo_ms;
        total.colunas += rel.colunas;
        total.colunas_alteradas += rel.colunas_alteradas;
        total.celulas_alteradas += rel.celulas_alteradas;
        total.areas_alteradas.extend(rel.areas_alteradas);
        total.particulas = rel.particulas;
        total.tempo_ms = t;
    }
    linha(
        "3. enchente (2 chamadas com orçamento de 8192 colunas)",
        &total,
        novas,
    );
    caminho(&nav, a, b, &humano, "humano depois da enchente");
    if let Some(p) = caminho(&nav, a, b, &nadador, "nadador depois da enchente") {
        let nado: f32 = p
            .pontos
            .windows(2)
            .zip(&p.movimentos)
            .filter(|(_, m)| **m == Movimento::Nadar)
            .map(|(w, _)| (w[1] - w[0]).length())
            .sum();
        println!("   trecho nadando: {nado:.1} m");
    }

    // 4. desabamento: monte de rochas (cone de 9 m de raio e 3 m) e terreno afundado no sul
    let antes = sim.particles.alive_count();
    let (cx, cz) = (16.0f32, 44.0f32);
    let mut x = cx - 9.0;
    while x <= cx + 9.0 {
        let mut z = cz - 9.0;
        while z <= cz + 9.0 {
            let d = ((x - cx).powi(2) + (z - cz).powi(2)).sqrt();
            let topo = 0.5 + 3.0 * (1.0 - d / 9.0);
            // pilha de rochas: a de cima fica exatamente no topo do cone (encosta contínua) e as
            // outras descem de 0,5 em 0,5 m até o chão
            let mut y = topo - r;
            while topo > 0.55 && y > 0.5 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x + r, y, z + r),
                    radius: r,
                    material: pedra,
                    flags: ParticleFlags::SLEEPING,
                    ..Default::default()
                });
                y -= 0.5;
            }
            z += 0.5;
        }
        x += 0.5;
    }
    if let Collider::Heightfield(h) = &mut sim.colliders[0].shape {
        for iz in 2..12u32 {
            for ix in 20..30u32 {
                h.heights[(iz * h.nx + ix) as usize] = -1.2;
            }
        }
    }
    // o terreno afundado leva o chão de partículas junto
    for i in sim.particles_in(&Aabb::new(
        Vec3::new(20.0, 0.0, 2.0),
        Vec3::new(29.0, 0.6, 11.0),
    )) {
        sim.particles.pos[i as usize].y -= 1.2;
    }
    let novas = sim.particles.alive_count() - antes;
    nav.mark_dirty(Aabb::new(
        Vec3::ZERO - Vec3::Y * 5.0,
        Vec3::new(S - 0.01, 10.0, S - 0.01),
    ));
    let rel = nav.rebuild_dirty(&sim);
    linha("4. desabamento (área inteira de 64 × 64 m)", &rel, novas);
    println!(
        "   critério < 1 s para a área afetada: {} ({:.1} ms para {} colunas e {} partículas)",
        if rel.tempo_ms < 1000.0 {
            "OK"
        } else {
            "FALHOU"
        },
        rel.tempo_ms,
        rel.colunas,
        rel.particulas
    );
    caminho(&nav, a, b, &nadador, "nadador depois do desabamento");
    let topo = Vec3::new(cx + 0.25, 4.0, cz + 0.25);
    caminho(
        &nav,
        a,
        topo,
        &humano,
        "humano até o topo do monte de rochas",
    );
    if let Some(c) = nav.celula_em(Vec3::new(24.0, 0.0, 6.0)) {
        println!("   piso no terreno afundado: {:.2} m (era 0,50 m)", c.piso);
    }
}

fn caminho(nav: &NavWorld, a: Vec3, b: Vec3, p: &AgentProfile, nome: &str) -> Option<Path> {
    let t0 = Instant::now();
    let r = nav.try_find_path(a, b, p);
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(path) => {
            let pts: Vec<String> = path
                .pontos
                .iter()
                .map(|q| format!("({:.1},{:.1})", q.x, q.z))
                .collect();
            println!(
                "   caminho {nome} [{}]: custo {:.1}, comprimento {:.1} m, {} nós, {:.2} ms: {}",
                p.nome,
                path.custo,
                path.comprimento,
                path.nos_expandidos,
                ms,
                pts.join(" → ")
            );
            Some(path)
        }
        Err(e) => {
            println!(
                "   caminho {nome} [{}]: nenhum ({e}) em {:.2} ms",
                p.nome, ms
            );
            None
        }
    }
}

fn linha(nome: &str, rel: &RelatorioNav, particulas_mudadas: usize) {
    println!(
        "\n{nome}: {} partículas mudaram; {} colunas reexaminadas, {} alteradas ({} células), {} partículas lidas, {:.2} ms{}",
        particulas_mudadas,
        rel.colunas,
        rel.colunas_alteradas,
        rel.celulas_alteradas,
        rel.particulas,
        rel.tempo_ms,
        if rel.pendente {
            " (varredura pendente)"
        } else {
            ""
        }
    );
    for a in &rel.areas_alteradas {
        println!(
            "   área alterada: x {:.1}..{:.1}, z {:.1}..{:.1}",
            a.min.x, a.max.x, a.min.z, a.max.z
        );
    }
}
