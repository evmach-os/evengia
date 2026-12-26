//! Exemplo: navegação 2D (plano XY, X horizontal) num nível de plataforma de 64 m (2 regiões
//! de 32 m, células de 0,25 m): chão com um poço, uma plataforma de partículas, um muro alto,
//! uma poça de lava e um teto baixo. A mesma API `find_path` anda pelos segmentos e usa ligações
//! de pulo e queda dentro dos limites do perfil (altura e distância de pulo, queda máxima).
//!
//! `cargo run -p nav --example nav_2d --release`

use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, Path, TabelaCustos};
use sim_core::{
    Collider, Dim, MaterialId, ParticleDesc, ParticleFlags, Phase, Quat, Sim, SimConfig,
    StaticCollider, Vec3,
};
use sim_lod::RegionCoord;
use std::time::Instant;

fn caixa(sim: &mut Sim, x0: f32, x1: f32, y0: f32, y1: f32, mat: MaterialId) {
    sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center: Vec3::new(0.5 * (x0 + x1), 0.5 * (y0 + y1), 0.0),
            half: Vec3::new(0.5 * (x1 - x0), 0.5 * (y1 - y0), 1.0),
            rotation: Quat::IDENTITY,
        },
        material: mat,
    });
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let mut sim = Sim::new(SimConfig {
        dim: Dim::D2,
        ..SimConfig::default()
    });
    sim.materials = reg.table();
    let pedra = reg.id("pedra");
    let terra = reg.id("terra");
    let lava = reg.id("lava");

    caixa(&mut sim, 0.0, 10.0, -1.0, 0.0, terra); // chão A
    // poço de 10 a 12,5 m (sem chão)
    caixa(&mut sim, 12.5, 24.0, -1.0, 0.0, terra); // chão B
    caixa(&mut sim, 24.0, 25.5, -1.0, 3.5, pedra); // muro de 3,5 m
    caixa(&mut sim, 25.5, 40.0, -1.0, 1.0, terra); // chão C (1 m)
    caixa(&mut sim, 40.0, 43.0, -2.0, -1.0, pedra); // fundo da poça de lava
    caixa(&mut sim, 43.0, 64.0, -1.0, 1.0, terra); // chão E
    caixa(&mut sim, 50.0, 54.0, 2.4, 4.0, pedra); // teto baixo (vão de 1,4 m)
    // plataforma de partículas fixas em x 18,5..21,5, topo em 1,8 m
    let r = 0.1;
    let mut x = 18.5 + r;
    while x < 21.5 {
        sim.spawn_particle(ParticleDesc {
            pos: Vec3::new(x, 1.8 - r, 0.0),
            radius: r,
            material: pedra,
            flags: ParticleFlags::FIXED,
            ..Default::default()
        });
        x += 2.0 * r;
    }
    // lava: líquido letal de -1 a 0,6 m
    let mut x = 40.0 + r;
    while x < 43.0 {
        let mut y = -1.0 + r;
        while y < 0.6 {
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(x, y, 0.0),
                radius: r,
                material: lava,
                phase: Phase::Liquid,
                temperature: 1100.0,
                ..Default::default()
            });
            y += 2.0 * r;
        }
        x += 2.0 * r;
    }
    println!(
        "nível 2D: {} colisores, {} partículas (plataforma e lava)",
        sim.colliders.len(),
        sim.particles.alive_count()
    );

    let mut nav = NavWorld::for_sim(
        &sim,
        32.0,
        NavConfig {
            celula: 0.25,
            ..NavConfig::default()
        },
        &TabelaCustos::default(),
        &reg,
    )
    .expect("configuração válida");
    let rel = nav.build_regions(
        &sim,
        &[RegionCoord::new(0, 0, 0), RegionCoord::new(1, 0, 0)],
    );
    println!(
        "campo 2D ({:?}): {} colunas, {} pisos, {:.2} ms",
        nav.dim(),
        rel.colunas,
        nav.quantidade_celulas(),
        rel.tempo_ms
    );

    let de = Vec3::new(2.0, 0.0, 0.0);
    let para = Vec3::new(60.0, 1.0, 0.0);
    let heroi = AgentProfile::plataforma();
    let humano = AgentProfile::humano();

    mostrar(&nav, de, para, &heroi, "nível inteiro");
    // o humano pula só 1,2 m: não sobe na plataforma de 1,8 m
    mostrar(
        &nav,
        de,
        para,
        &humano,
        "nível inteiro (pulo de 1,2 m não alcança a plataforma)",
    );
    mostrar(
        &nav,
        de,
        Vec3::new(16.0, 0.0, 0.0),
        &humano,
        "até antes da plataforma (pula o poço)",
    );
    // sob a plataforma o vão é 1,6 m: o humano (1,75 m) não passa; o herói (1,2 m) passa
    mostrar(
        &nav,
        de,
        Vec3::new(22.5, 0.0, 0.0),
        &humano,
        "passando sob a plataforma (vão 1,6 m)",
    );
    mostrar(
        &nav,
        Vec3::new(44.0, 1.0, 0.0),
        para,
        &humano,
        "sob o teto baixo (vão 1,4 m)",
    );
    let baixinho = AgentProfile {
        nome: "baixinho".into(),
        altura: 1.0,
        ..AgentProfile::humano()
    };
    mostrar(
        &nav,
        Vec3::new(44.0, 1.0, 0.0),
        para,
        &baixinho,
        "sob o teto baixo (vão 1,4 m)",
    );
    mostrar(
        &nav,
        de,
        Vec3::new(41.5, 0.0, 0.0),
        &heroi,
        "até a lava (destino letal encaixa na borda segura)",
    );
    // na volta, o muro fica 2,5 m acima do chão C: passa do pulo de 2,2 m
    mostrar(
        &nav,
        Vec3::new(60.0, 1.0, 0.0),
        de,
        &heroi,
        "volta até o início (muro alto demais)",
    );
    mostrar(
        &nav,
        Vec3::new(60.0, 1.0, 0.0),
        Vec3::new(30.0, 1.0, 0.0),
        &heroi,
        "volta até o chão C",
    );
}

fn mostrar(nav: &NavWorld, de: Vec3, para: Vec3, p: &AgentProfile, nome: &str) -> Option<Path> {
    let t0 = Instant::now();
    let r = nav.try_find_path(de, para, p);
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(path) => {
            println!(
                "\n[{}] {nome}: custo {:.1}, comprimento {:.1} m, {} nós, {:.2} ms",
                p.nome, path.custo, path.comprimento, path.nos_expandidos, ms
            );
            for (k, w) in path.pontos.windows(2).enumerate() {
                println!(
                    "   ({:5.2}, {:5.2}) → ({:5.2}, {:5.2})  {:?}",
                    w[0].x, w[0].y, w[1].x, w[1].y, path.movimentos[k]
                );
            }
            Some(path)
        }
        Err(e) => {
            println!("\n[{}] {nome}: sem caminho — {e} ({ms:.2} ms)", p.nome);
            None
        }
    }
}
