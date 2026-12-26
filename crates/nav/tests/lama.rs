//! Granular encharcado escoa: conta como líquido, não como piso.

use materials::MaterialRegistry;
use nav::{NavConfig, NavWorld, TabelaCustos};
use sim_core::{
    Aabb, Collider, MaterialId, ParticleDesc, ParticleFlags, Sim, SimConfig, StaticCollider, Vec3,
};

/// Chão em y = 0 com uma camada de partículas por cima, seca ou encharcada.
fn piso_sobre_camada(encharcada: bool) -> f32 {
    let area = Aabb::new(Vec3::new(-4.0, -1.0, -4.0), Vec3::new(4.0, 4.0, 4.0));
    let mut sim = Sim::new(SimConfig {
        bounds: Some(area),
        ..SimConfig::default()
    });
    // terra: granular, então sustenta mesmo com partículas leves
    let mut params = *sim.materials.get(MaterialId::UNKNOWN);
    params.granular = true;
    let terra = sim.materials.push(params);
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: MaterialId::UNKNOWN,
    });
    for x in -10..=10 {
        for z in -10..=10 {
            for y in 0..3 {
                let i = sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x as f32 * 0.2, 0.1 + y as f32 * 0.2, z as f32 * 0.2),
                    radius: 0.1,
                    material: terra,
                    ..ParticleDesc::default()
                });
                if encharcada {
                    sim.particles.flags[i as usize].insert(ParticleFlags::FLUIDA);
                }
            }
        }
    }
    let mut n = NavWorld::for_sim(
        &sim,
        8.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    n.build_area(&sim, area);
    n.celula_em(Vec3::new(0.05, 1.0, 0.05))
        .expect("célula")
        .piso
}

#[test]
fn lama_nao_e_piso() {
    let (seca, lama) = (piso_sobre_camada(false), piso_sobre_camada(true));
    assert!(seca > 0.4, "camada seca sustenta: {seca}");
    assert!(lama < 0.1, "na lama se pisa no fundo: {lama}");
}
