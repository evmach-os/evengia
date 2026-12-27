//! Um mundo de vários mapas de alturas: cada ponto tem o chão do mapa em que está, e a emenda não tem fresta.

use glam::Vec3;
use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Collider, Heightfield, MaterialId, Sim, SimConfig, StaticCollider};

fn mapa(x: f32, altura: f32) -> StaticCollider {
    StaticCollider {
        shape: Collider::Heightfield(Heightfield {
            origin: Vec3::new(x, 0.0, 1008.0),
            cell: 8.0,
            nx: 64,
            nz: 64,
            heights: vec![altura; 64 * 64],
        }),
        material: MaterialId::default(),
    }
}

#[test]
fn cada_ponto_tem_o_chao_do_seu_mapa() {
    let mut sim = Sim::new(SimConfig::default());
    // dois vizinhos que dividem a borda x = 1512, e uma serra longe
    sim.colliders = vec![mapa(1008.0, 0.3), mapa(1512.0, 0.4), mapa(3528.0, 716.8)];
    let mut n = NavWorld::for_sim(
        &sim,
        32.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    let (a, b) = (
        Vec3::new(1500.0, 0.3, 1200.0),
        Vec3::new(1524.0, 0.4, 1200.0),
    );
    let regioes = n.regions_in(&sim_core::Aabb::new(a - Vec3::ONE, b + Vec3::ONE));
    n.build_regions(&sim, &regioes);
    let mut x = a.x;
    while x <= b.x {
        for q in [x, x.next_down(), x.next_up()] {
            let c = n.celulas_em(Vec3::new(q, 0.0, 1200.0));
            assert_eq!(c.len(), 1, "sem chão em x = {q}");
            assert!((0.29..0.41).contains(&c[0].piso), "x = {q}: {}", c[0].piso);
        }
        x += 0.25;
    }
    let c = n.find_path(a, b, &AgentProfile::humano()).expect("caminho");
    assert!(c.pontos.iter().all(|p| p.y < 0.41), "{:?}", c.pontos);
}
