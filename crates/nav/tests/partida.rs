//! Quem está embaixo de um piso parte de onde está, e não de cima dele.

use glam::{Quat, Vec3};
use materials::MaterialRegistry;
use nav::{AgentProfile, AguaDefinida, NavConfig, NavWorld, Path, TabelaCustos};
use sim_core::{Aabb, Collider, MaterialId, Sim, SimConfig, StaticCollider};
use std::sync::Arc;

fn caixa(min: Vec3, max: Vec3) -> StaticCollider {
    StaticCollider {
        shape: Collider::Box {
            center: 0.5 * (min + max),
            half: 0.5 * (max - min),
            rotation: Quat::IDENTITY,
        },
        material: MaterialId::default(),
    }
}

/// Chão em y = 0 e as caixas dadas, com água por toda parte até `agua`.
fn mundo(caixas: Vec<StaticCollider>, agua: Option<f32>) -> NavWorld {
    let area = Aabb::new(Vec3::new(-14.0, -2.0, -14.0), Vec3::new(14.0, 8.0, 14.0));
    let mut sim = Sim::new(SimConfig {
        bounds: Some(area),
        ..SimConfig::default()
    });
    sim.colliders = caixas;
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: MaterialId::default(),
    });
    // sem registro de materiais, a água é do material comum
    let mut custos = TabelaCustos::default();
    custos.solido.nadavel = true;
    let mut n = NavWorld::for_sim(
        &sim,
        32.0,
        NavConfig::default(),
        &custos,
        &MaterialRegistry::new(),
    )
    .expect("navegação");
    if let Some(y) = agua {
        n.definir_aguas(vec![AguaDefinida {
            chave: 1,
            caixa: area,
            material: MaterialId::default(),
            nivel: Arc::new(move |_, _| Some(y)),
        }]);
    }
    n.build_area(&sim, area);
    n
}

fn ir(n: &NavWorld, de: Vec3, para: Vec3, nada: bool) -> Option<Path> {
    let perfil = AgentProfile {
        nada,
        ..AgentProfile::humano()
    };
    n.find_path(de, para, &perfil)
}

fn mais_alto(c: &Path) -> f32 {
    c.pontos.iter().map(|p| p.y).fold(f32::MIN, f32::max)
}

/// Um piso de 3 m de largura, baixo demais para se ficar em pé embaixo, e quem está agachado ali.
#[test]
fn quem_esta_embaixo_de_um_piso_parte_de_baixo() {
    let piso =
        |x: f32, y: f32, alto: f32| caixa(Vec3::new(-x, y, -1.5), Vec3::new(x, y + alto, 1.5));
    let parede = |z: f32| caixa(Vec3::new(-6.0, 0.0, z - 0.1), Vec3::new(6.0, 4.0, z + 0.1));
    for (nome, caixas) in [
        ("tabuleiro", vec![piso(6.0, 1.7, 0.2)]),
        // o andar de cima tem paredes, e o de baixo sai pelos lados
        (
            "andar de cima",
            vec![piso(6.0, 1.7, 0.3), parede(-1.6), parede(1.6)],
        ),
        ("marquise", vec![piso(1.5, 1.6, 0.1), parede(1.6)]),
        // terra por cima e dos dois lados
        (
            "túnel",
            vec![
                piso(6.0, 1.7, 0.7),
                caixa(Vec3::new(-6.0, 0.0, -5.0), Vec3::new(6.0, 2.4, -1.5)),
                caixa(Vec3::new(-6.0, 0.0, 1.5), Vec3::new(6.0, 2.4, 5.0)),
            ],
        ),
    ] {
        let n = mundo(caixas, None);
        let de = Vec3::new(if nome == "marquise" { 0.1 } else { 4.9 }, 0.0, 0.1);
        let c = ir(&n, de, Vec3::new(10.0, 0.0, 0.0), false)
            .unwrap_or_else(|| panic!("{nome}: sem caminho"));
        println!("{nome}: {:.2} m, {:?}", mais_alto(&c), c.pontos);
        assert!(mais_alto(&c) < 0.1, "{nome}: partiu de cima");
    }
}

/// Água funda embaixo do tabuleiro: só a nado se sai dali, e pela água.
#[test]
fn quem_esta_na_agua_embaixo_da_ponte_nao_parte_do_tabuleiro() {
    let ponte = caixa(Vec3::new(-6.0, 2.2, -1.5), Vec3::new(6.0, 2.4, 1.5));
    let n = mundo(vec![ponte], Some(1.5));
    let para = Vec3::new(10.0, 0.0, 0.0);
    // no fundo e à tona
    for y in [0.0, 0.3] {
        let de = Vec3::new(0.1, y, 0.1);
        let c = ir(&n, de, para, false);
        assert!(c.is_none(), "a pé, de y = {y}: {:?}", c.map(|c| c.pontos));
        let c = ir(&n, de, para, true).expect("a nado");
        assert!(mais_alto(&c) < 0.5, "a nado, de y = {y}: {:?}", c.pontos);
    }
    // em cima dela, parte dela
    let c = ir(
        &n,
        Vec3::new(0.1, 2.4, 0.1),
        Vec3::new(5.0, 2.4, 0.0),
        false,
    )
    .expect("na ponte");
    assert!(c.pontos.iter().all(|p| p.y > 2.3), "{:?}", c.pontos);
}

/// A céu aberto, quem está na água ao lado da margem ainda parte dela.
#[test]
fn da_agua_para_a_margem() {
    let margem = caixa(Vec3::new(1.0, 0.0, -14.0), Vec3::new(14.0, 1.4, 14.0));
    let n = mundo(vec![margem], Some(1.0));
    let c = ir(
        &n,
        Vec3::new(0.1, 0.0, 0.0),
        Vec3::new(10.0, 1.4, 0.0),
        false,
    )
    .expect("margem");
    assert!((mais_alto(&c) - 1.4).abs() < 0.01, "{:?}", c.pontos);
}
