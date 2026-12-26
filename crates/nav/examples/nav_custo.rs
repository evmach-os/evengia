//! Custo da navegação numa vila de casas com portas: montar o campo e achar caminhos.
//!
//! `cargo run --release -p nav --example nav_custo`

use glam::{Quat, Vec3};
use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Aabb, Collider, Sim, SimConfig, StaticCollider};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let area = Aabb::new(Vec3::new(-64.0, -2.0, -64.0), Vec3::new(64.0, 10.0, 64.0));
    let mut sim = Sim::new(SimConfig {
        bounds: Some(area),
        ..SimConfig::default()
    });
    let mut por = |shape| {
        sim.colliders.push(StaticCollider {
            shape,
            material: Default::default(),
        })
    };
    por(Collider::Plane {
        normal: Vec3::Y,
        offset: 0.0,
    });
    // casas de 6 m com uma porta de 2 m (passa também na malha antiga), giradas de vários jeitos
    for k in 0..64 {
        let c = Vec3::new(
            (k % 8) as f32 * 14.0 - 49.0,
            1.5,
            (k / 8) as f32 * 14.0 - 49.0,
        );
        let giro = Quat::from_rotation_y(k as f32 * 0.4);
        for (x, z, hx, hz) in [
            (-2.0, -3.0, 1.0, 0.15),
            (2.0, -3.0, 1.0, 0.15),
            (0.0, 3.0, 3.0, 0.15),
            (-3.0, 0.0, 0.15, 3.0),
            (3.0, 0.0, 0.15, 3.0),
        ] {
            por(Collider::Box {
                center: c + giro * Vec3::new(x, 0.0, z),
                half: Vec3::new(hx, 1.5, hz),
                rotation: giro,
            });
        }
    }
    // tudo; sem encurtar o caminho; e com um corpo tão fino que quase nada fica apertado
    for (nome, suavizar, raio) in [
        ("completo", true, 0.3),
        ("sem encurtar", false, 0.3),
        ("corpo de 5 cm", true, 0.05),
    ] {
        medir(&sim, area, nome, suavizar, raio)?;
    }
    refazer(&sim, area)
}

fn medir(
    sim: &Sim,
    area: Aabb,
    nome: &str,
    suavizar: bool,
    raio: f32,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut n = NavWorld::for_sim(
        sim,
        32.0,
        NavConfig {
            suavizar,
            ..NavConfig::default()
        },
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )?;
    let mut montar = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        n.build_area(sim, area);
        montar.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let perfil = AgentProfile {
        raio,
        ..AgentProfile::humano()
    };
    let mut piores: Vec<(f64, f32, bool)> = Vec::new();
    let (mut tempos, mut nos, mut achados) = (Vec::new(), 0u64, 0);
    for k in 0..400u32 {
        let p = |a: u32| {
            Vec3::new(
                (a * 37 % 113) as f32 - 56.0,
                0.0,
                (a * 61 % 109) as f32 - 54.0,
            )
        };
        let t = Instant::now();
        let c = n.find_path(p(k), p(k * 7 + 3), &perfil);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        tempos.push(ms);
        let d = p(k).distance(p(k * 7 + 3));
        piores.push((ms, d, c.is_some()));
        if let Some(c) = c {
            nos += u64::from(c.nos_expandidos);
            achados += 1;
        }
    }
    montar.sort_by(f64::total_cmp);
    // as primeiras medem tudo; as seguintes aproveitam o que ficou guardado
    let media = |t: &[f64]| t.iter().sum::<f64>() / t.len() as f64;
    let (frias, quentes) = (media(&tempos[..40]), media(&tempos[200..]));
    tempos.sort_by(f64::total_cmp);
    println!(
        "{nome}: montar {:.1} ms | caminho: média {:.3} ms, p50 {:.3}, p99 {:.3} (40 primeiras {frias:.3}, 200 últimas {quentes:.3}) | {achados} achados, {nos} nós",
        montar[1],
        media(&tempos),
        tempos[tempos.len() / 2],
        tempos[tempos.len() * 99 / 100]
    );
    piores.sort_by(|a, b| b.0.total_cmp(&a.0));
    for achou in [true, false] {
        let v: Vec<_> = piores.iter().filter(|x| x.2 == achou).collect();
        let soma: f64 = v.iter().map(|x| x.0).sum();
        println!(
            "    {} {}: média {:.2} ms, pior {:.1} ms a {:.0} m",
            v.len(),
            if achou { "com caminho" } else { "sem caminho" },
            soma / v.len().max(1) as f64,
            v.first().map_or(0.0, |x| x.0),
            v.first().map_or(0.0, |x| x.1)
        );
    }
    Ok(())
}

/// Conferir o campo antes de um pedido: com os colisores, e só com as partículas.
fn refazer(sim: &Sim, area: Aabb) -> Result<(), Box<dyn std::error::Error>> {
    let mut n = NavWorld::for_sim(
        sim,
        32.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )?;
    n.build_area(sim, area);
    for lado in [12.0f32, 60.0] {
        let b = Aabb::new(Vec3::splat(-lado), Vec3::splat(lado));
        let t = Instant::now();
        n.mark_dirty(b);
        n.rebuild_dirty(sim);
        let tudo = t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let r = n.refazer_particulas(sim, &[b]);
        println!(
            "caixa de {:.0} m ({} colunas): com colisores {tudo:.1} ms, só partículas {:.1} ms",
            2.0 * lado,
            r.colunas,
            t.elapsed().as_secs_f64() * 1e3
        );
    }
    Ok(())
}
