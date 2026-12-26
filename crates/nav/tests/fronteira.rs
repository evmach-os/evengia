//! O caminho atravessa a fronteira entre regiões.

use glam::Vec3;
use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Aabb, Collider, Sim, SimConfig, StaticCollider};

#[test]
fn caminho_cruza_a_fronteira_das_regioes() {
    let bounds = Aabb::new(Vec3::new(-16.0, -2.0, -16.0), Vec3::new(16.0, 8.0, 16.0));
    let mut sim = Sim::new(SimConfig {
        bounds: Some(bounds),
        ..Default::default()
    });
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: Default::default(),
    });
    let mut n = NavWorld::for_sim(
        &sim,
        32.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    let regioes = n.regions_in(&bounds);
    n.build_regions(&sim, &regioes);
    for (de, para) in [
        (Vec3::new(1.0, 0.0, 1.0), Vec3::new(8.0, 0.0, 6.0)),
        (Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0)),
        (Vec3::ZERO, Vec3::new(-8.0, 0.0, 6.0)),
        (Vec3::new(1.0, 0.0, 1.0), Vec3::new(1.0, 0.0, -6.0)),
        (Vec3::new(-3.0, 0.0, -3.0), Vec3::new(8.0, 0.0, 6.0)),
    ] {
        let c = n.find_path(de, para, &AgentProfile::humano());
        let c = c.unwrap_or_else(|| panic!("sem caminho de {de} a {para} ({regioes:?})"));
        assert!(c.completo, "{de} a {para}: parcial");
    }
}
