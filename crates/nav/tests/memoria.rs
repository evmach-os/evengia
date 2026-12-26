//! O que a navegação guarda entre buscas não muda resultado: caminho igual ao de um mundo recém-montado,
//! em qualquer ordem de perguntas e depois de qualquer mudança.

use glam::{Quat, Vec3};
use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Aabb, Collider, ParticleDesc, ParticleFlags, Sim, SimConfig, StaticCollider};

fn caixa(centro: Vec3, half: Vec3, graus: f32) -> StaticCollider {
    StaticCollider {
        shape: Collider::Box {
            center: centro,
            half,
            rotation: Quat::from_rotation_y(graus.to_radians()),
        },
        material: Default::default(),
    }
}

fn area() -> Aabb {
    Aabb::new(Vec3::new(-15.0, -1.0, -15.0), Vec3::new(15.0, 4.0, 15.0))
}

/// Três paredes tortas com vãos de 0,9 m, em regiões de 8 m: há vãos na divisa entre elas.
fn cena() -> Sim {
    let mut sim = Sim::new(SimConfig {
        bounds: Some(Aabb::new(Vec3::splat(-16.0), Vec3::splat(16.0))),
        ..SimConfig::default()
    });
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: Default::default(),
    });
    for (k, z) in [-8.0f32, 0.1, 7.9].into_iter().enumerate() {
        let graus = k as f32 * 7.0 - 5.0;
        let giro = Quat::from_rotation_y(graus.to_radians());
        for x in [-7.95f32, 7.95] {
            let c = Vec3::new(0.0, 1.5, z) + giro * Vec3::new(x, 0.0, 0.0);
            sim.colliders
                .push(caixa(c, Vec3::new(7.5, 1.5, 0.12), graus));
        }
    }
    sim
}

fn mundo(sim: &Sim) -> NavWorld {
    let mut n = NavWorld::for_sim(
        sim,
        8.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    n.build_area(sim, area());
    n
}

fn conferir(guardado: &NavWorld, sim: &Sim, quando: &str) {
    let corpos = [0.3f32, 0.4, 0.6].map(|raio| AgentProfile {
        raio,
        ..AgentProfile::humano()
    });
    for k in 0..12i32 {
        let de = Vec3::new((k * 5 % 23) as f32 - 11.0, 0.0, -12.0);
        let para = Vec3::new((k * 7 % 23) as f32 - 11.0, 0.0, 11.5);
        // de lá para cá também: a reta entre duas células é pedida nos dois sentidos
        let (de, para) = if k % 2 == 0 { (de, para) } else { (para, de) };
        let p = &corpos[k as usize % 3];
        let novo = mundo(sim).find_path(de, para, p).map(|c| c.pontos);
        let velho = guardado.find_path(de, para, p).map(|c| c.pontos);
        assert_eq!(velho, novo, "{quando}, busca {k}");
        if p.raio == 0.6 {
            assert_eq!(novo, None, "{quando}: 1,2 m de corpo em vão de 0,9");
        }
    }
}

#[test]
fn sala_fechada_nao_varre_o_mapa() {
    // 80 m de chão aberto e, no fundo, uma sala de 4 m sem porta
    let mut sim = Sim::new(SimConfig {
        bounds: Some(Aabb::new(Vec3::splat(-42.0), Vec3::splat(42.0))),
        ..SimConfig::default()
    });
    sim.colliders = cena().colliders[..1].to_vec();
    let c = Vec3::new(30.0, 1.5, 30.0);
    for (x, z, hx, hz) in [
        (0.0, -2.0, 2.2, 0.2),
        (0.0, 2.0, 2.2, 0.2),
        (-2.0, 0.0, 0.2, 2.2),
        (2.0, 0.0, 0.2, 2.2),
    ] {
        let half = Vec3::new(hx, 1.5, hz);
        sim.colliders
            .push(caixa(c + Vec3::new(x, 0.0, z), half, 0.0));
    }
    let mut n = NavWorld::for_sim(
        &sim,
        32.0,
        NavConfig::default(),
        &TabelaCustos::default(),
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    let lado = Vec3::new(40.0, 4.0, 40.0);
    n.build_area(&sim, Aabb::new(-lado, lado));
    let nos = |de: Vec3, para: Vec3| {
        let soma = std::cell::Cell::new(0);
        let contar = |k: u32| soma.set(soma.get() + k);
        let c = n.find_path_contando(de, para, &AgentProfile::humano(), &contar);
        (c.is_ok(), soma.get())
    };
    let fora = Vec3::new(-30.0, 0.0, -30.0);
    let dentro = c.with_y(0.0);
    let (achou, k) = nos(fora, dentro);
    assert!(!achou && k < 3000, "{k} nós para dizer que não há caminho");
    let (achou, k) = nos(dentro, fora);
    assert!(!achou && k < 200, "{k} nós saindo da sala");
    let (achou, _) = nos(fora, Vec3::new(25.0, 0.0, 30.0));
    assert!(achou, "ao lado da sala há caminho");
}

#[test]
fn memoria_nao_muda_caminho() {
    let mut sim = cena();
    let mut n = mundo(&sim);
    conferir(&n, &sim, "aberta");
    conferir(&n, &sim, "de novo");
    let copia = n.clone();

    // a porta do meio fecha
    sim.colliders.push(caixa(
        Vec3::new(0.0, 1.5, 0.1),
        Vec3::new(0.6, 1.5, 0.1),
        2.0,
    ));
    n.rebuild_dirty(&sim);
    conferir(&n, &sim, "porta fechada");
    // a cópia de antes divide a memória e continua vendo a porta aberta
    conferir(&copia, &cena(), "cópia de antes");

    // abre, mas sobra um poste de partículas no vão, que estreita a passagem
    sim.colliders.pop();
    n.rebuild_dirty(&sim);
    conferir(&n, &sim, "reaberta");
    for y in 0..12 {
        sim.spawn_particle(ParticleDesc {
            pos: Vec3::new(0.4, 0.1 + 0.2 * y as f32, -7.95),
            radius: 0.1,
            flags: ParticleFlags::FIXED,
            ..ParticleDesc::default()
        });
    }
    n.mark_dirty(Aabb::new(
        Vec3::new(0.2, 0.0, -8.2),
        Vec3::new(0.6, 3.0, -7.7),
    ));
    n.rebuild_dirty(&sim);
    conferir(&n, &sim, "com o poste");

    // o poste sai: basta conferir as partículas em volta da rota
    for i in 0..12 {
        sim.despawn_particle(i);
    }
    let r = n.refazer_particulas(&sim, &[area()]);
    assert!(!r.areas_alteradas.is_empty());
    conferir(&n, &sim, "sem o poste");

    // o primeiro colisor some: os índices dos outros mudam
    sim.colliders.remove(1);
    n.rebuild_dirty(&sim);
    conferir(&n, &sim, "sem uma parede");
}
