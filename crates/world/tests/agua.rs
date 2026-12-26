//! A água que não cabe no limite de partículas volta para o céu em vez de sumir.

mod comum;

use comum::{cena, mundo};
use glam::{Vec2, Vec3};
use sim_core::{Aabb, Phase};
use world::{EntityKind, SceneEntity, SourceDef, World};

fn chuva(max_agua_viva: u32) -> World {
    let mut c = cena();
    c.entidades.retain(|e| e.id != "monte");
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-8.0, -1.0, -8.0),
        Vec3::new(8.0, 14.0, 8.0),
    ));
    c.ambiente.vento.velocidade = 0.0;
    c.ambiente.vento.rajada = 0.0;
    let g = &mut c.ambiente.grade_clima;
    g.celula = 8.0;
    g.passo = 0.5;
    g.taxa_evaporacao = 0.0;
    g.tau_umidade = 1.0e12;
    g.ganho_pressao = 0.0;
    g.max_agua_viva = max_agua_viva;
    c.entidades.push(SceneEntity::new(
        "nuvem",
        EntityKind::Fonte(SourceDef::Nuvem {
            umidade: 1.0,
            altitude: 6.0,
            area: Vec2::new(4.0, 4.0),
            taxa: 600.0,
            deriva: false,
        }),
    ));
    mundo(c)
}

/// Água nas nuvens, no ar e no chão, kg.
fn agua_total(w: &World) -> f64 {
    let c = &w.climate;
    let ar: f64 = c
        .celulas
        .iter()
        .map(|x| (x.vapor + x.agua_nuvem) as f64 * c.column_area() as f64)
        .sum();
    let nuvens: f64 = c
        .nuvens
        .iter()
        .map(|n| {
            let area = 4.0 * n.meia_area.x * n.meia_area.y;
            (n.agua * area) as f64
        })
        .sum();
    let r = c.config.raio_gota as f64;
    let gota = 4.0 / 3.0 * std::f64::consts::PI * r * r * r * 1000.0;
    let chao = w
        .sim
        .particles
        .alive()
        .filter(|&i| w.sim.particles.phase[i as usize] == Phase::Liquid)
        .count() as f64;
    ar + nuvens + chao * gota
}

#[test]
fn no_teto_a_agua_volta_para_o_ceu() {
    let mut w = chuva(40);
    let inicio = agua_total(&w);
    for _ in 0..900 {
        w.step();
    }
    let s = &w.climate.stats;
    assert!(s.gotas_criadas >= 40, "chegou ao teto");
    assert!(s.massa_devolvida_kg > 0.0, "devolveu o que não coube");
    let fim = agua_total(&w);
    // 600 mm/h em 15 s sobre 64 m² são 160 kg; perder o que não coube seria perder quase tudo
    assert!(
        (fim - inicio).abs() < 16.0,
        "a água total mudou: {inicio:.2} → {fim:.2} kg"
    );
}
