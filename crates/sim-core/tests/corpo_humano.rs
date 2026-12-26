//! O corpo humano do `bodies` no solver: teto de cores (era 197, o que dominava as cenas lentas) e
//! firmeza das juntas com as ligações excedentes resolvidas por divisão de massa.

use bodies::{
    BodyParams, SpawnOptions, ensure_body_materials, generate, recommended_sim_config, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::{BodyId, Collider, DistanceKind, Sim, StaticCollider, Transform, Vec3};

/// Passadas de restrições por iteração completa: cores mais sobras.
const TETO_DISTANCIAS: usize = 48;
/// Passadas das iterações extras (só rígidas), que rodam em toda iteração.
const TETO_RIGIDAS: usize = 24;

fn humano(altura: f32) -> Sim {
    let mut registry = MaterialRegistry::builtin();
    ensure_body_materials(&mut registry);
    let def = generate(&BodyParams::default(), 7);
    let mut sim = Sim::new(recommended_sim_config());
    sim.materials = registry.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: registry.id("terra"),
    });
    spawn_body(
        &def,
        &mut sim,
        &registry,
        &Transform::from_translation(Vec3::Y * altura),
        BodyId(1),
        &SpawnOptions::default(),
    );
    sim
}

#[test]
fn corpo_humano_tem_poucas_cores() {
    let mut sim = humano(0.005);
    sim.step();
    let c = &sim.cache;
    let [rigidas, moles, musculos] = c.sobras();
    let cheias = |b: &&sim_core::solver::ColorBatch| b.stiff != [0; 4];
    let n_rigidas = c.color_batches().iter().filter(cheias).count();
    let resumo = format!(
        "{} cores ({n_rigidas} rígidas), {} de músculo; sobras: {} rígidas, {} moles, {} músculos",
        c.color_batches().len(),
        c.muscle_colors().len(),
        rigidas.itens.len(),
        moles.itens.len(),
        musculos.itens.len()
    );
    println!("{resumo}");
    assert!(c.color_batches().len() + 2 <= TETO_DISTANCIAS, "{resumo}");
    assert!(n_rigidas < TETO_RIGIDAS, "{resumo}");
    assert!(c.muscle_colors().len() <= 8, "{resumo}");
    assert_eq!(sim.metrics().colors as usize, {
        let s = [rigidas, moles].iter().filter(|s| !s.is_empty()).count();
        c.color_batches().len() + s
    });

    // cada restrição é resolvida exatamente uma vez
    let mut vezes = vec![0u32; sim.constraints.distance.len()];
    let cores = c.color_batches().iter().flat_map(|b| &b.distance);
    for &k in cores.chain(&rigidas.itens).chain(&moles.itens) {
        vezes[k as usize] += 1;
    }
    assert!(vezes.iter().all(|&v| v == 1));
    // juntas nunca saem do Gauss-Seidel
    for &k in rigidas.itens.iter().chain(&moles.itens) {
        let tipo = sim.constraints.distance[k as usize].kind;
        assert_ne!(tipo, DistanceKind::Joint);
    }
}

/// O corpo cai de meio metro e se amontoa: as juntas não abrem e nada explode.
#[test]
fn juntas_firmes_na_queda() {
    let mut sim = humano(0.5);
    let abertura = |s: &Sim| {
        s.constraints
            .distance
            .iter()
            .filter(|d| d.kind == DistanceKind::Joint)
            .map(|d| (s.particles.pos[d.a as usize] - s.particles.pos[d.b as usize]).length())
            .fold(0.0f32, f32::max)
    };
    let mut pior = 0.0f32;
    for _ in 0..180 {
        sim.step();
        pior = pior.max(abertura(&sim));
    }
    let m = sim.metrics();
    assert!(!m.non_finite && m.nan_corrigidos == 0);
    assert!(pior < 0.03, "junta abriu {pior} m na queda");
    assert!(abertura(&sim) < 0.01, "junta aberta em repouso");
    assert!(m.max_speed < 6.0, "não assentou: {} m/s", m.max_speed);
    // a carne continua no osso
    for d in &sim.constraints.distance {
        if d.kind == DistanceKind::Attachment {
            let l = (sim.particles.pos[d.a as usize] - sim.particles.pos[d.b as usize]).length();
            assert!(l < d.rest * 2.0 + 0.02, "carne solta: {l} de {}", d.rest);
        }
    }
}

/// A sobra dá o mesmo resultado em qualquer número de threads.
#[test]
fn corpo_deterministico() {
    let rodar = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool do rayon")
            .install(|| {
                let mut s = humano(0.1);
                s.step_n(20);
                s.state_hash()
            })
    };
    assert_eq!(rodar(1), rodar(6));
}
