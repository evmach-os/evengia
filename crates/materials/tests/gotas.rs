//! A absorção não deixa gota minúscula: ela pediria dezenas de subpassos da cena toda.

use materials::{
    GOTA_MINIMA, MaterialLibrary, TransitionEngine, juntar_minusculas, water_fraction,
};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::sim::Dim;
use sim_core::{BodyId, Collider, ParticleDesc, Sim, StaticCollider, Vec3, scenes};

const R: f32 = 0.06;

fn cena() -> (Sim, MaterialLibrary) {
    let lib = MaterialLibrary::builtin();
    let mut sim = scenes::empty(Dim::D3, 3).sim;
    sim.materials = lib.registry().table();
    sim.config.substeps = 4;
    sim.config.ambient_exchange = 0.0;
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: lib.registry().id("pedra"),
    });
    (sim, lib)
}

/// Massa total e água (a solta mais a contida), kg.
fn contas(sim: &Sim, lib: &MaterialLibrary) -> (f64, f64) {
    let agua = lib.registry().id("agua");
    let p = &sim.particles;
    p.alive().map(|i| i as usize).fold((0.0, 0.0), |s, i| {
        let m = 1.0 / p.inv_mass[i] as f64;
        let a = if p.material[i] == agua {
            m
        } else {
            m * water_fraction(p.moisture[i]) as f64
        };
        (s.0 + m, s.1 + a)
    })
}

#[test]
fn solo_e_madeira_bebem_por_um_minuto_sem_gota_minuscula() {
    let (mut sim, lib) = cena();
    let id = |n: &str| lib.registry().id(n);
    let solto = |sim: &Sim, n: &str| particle_of(sim, id(n), BodyId::NONE);
    let terra = solto(&sim, "terra");
    spawn_lattice(&mut sim, Vec3::splat(R), [10, 3, 10], R, terra, 0.05);
    let madeira = ParticleDesc {
        moisture: 0.0,
        ..solto(&sim, "pinho")
    };
    let topo = Vec3::new(0.24, 7.2 * R, 0.24);
    spawn_lattice(&mut sim, topo, [4, 1, 4], 0.03, madeira, 0.02);
    let agua = solto(&sim, "agua");
    let nuvem = Vec3::new(0.2, 1.2, 0.2);
    spawn_lattice(&mut sim, nuvem, [6, 2, 6], R, agua, 0.05);
    let mut regras = TransitionEngine::from_library(&lib);
    let antes = contas(&sim, &lib);
    let (mut menor, mut subpassos) = (f32::INFINITY, 0);
    // só o que as regras fazem: o solver também troca umidade entre as vizinhas
    let (mut massa, mut agua_solta) = (0.0, 0.0);
    for _ in 0..60 * 60 {
        sim.step();
        subpassos = subpassos.max(sim.metrics().substeps);
        let m0 = contas(&sim, &lib);
        let sim_passo = sim.step_index;
        regras.apply_no_passo(&mut sim, lib.registry(), 1.0 / 60.0, sim_passo);
        let m1 = contas(&sim, &lib);
        massa += m1.0 - m0.0;
        agua_solta += m1.1 - m0.1;
        let p = &sim.particles;
        for i in p.alive().map(|i| i as usize) {
            if p.material[i] == id("agua") {
                menor = menor.min(p.radius[i]);
            }
        }
    }
    // a lama seca ao ar: é a única água que sai
    let secou = regras.total.evaporated_kg;
    println!(
        "menor gota {menor:.4} m, até {subpassos} subpassos; {antes:?} -> {:?}; regras {massa:.4} kg e {agua_solta:.4} kg \
         de água, secou {secou:.4}",
        contas(&sim, &lib)
    );
    assert!(menor < R, "nada foi absorvido");
    assert!(menor >= 0.98 * GOTA_MINIMA * R, "gota de {menor} m");
    assert!((massa + secou).abs() < 1e-3 * antes.0, "massa {massa}");
    assert!(
        (agua_solta + secou).abs() < 1e-2 * antes.1,
        "água {agua_solta}"
    );
    assert!(subpassos < 32, "chegou ao teto de subpassos");
}

#[test]
fn minusculas_de_save_antigo_vao_para_a_vizinha() {
    let (mut sim, lib) = cena();
    let agua = particle_of(&sim, lib.registry().id("agua"), BodyId::NONE);
    spawn_lattice(&mut sim, Vec3::splat(R), [4, 1, 4], R, agua, 0.0);
    // chuva mais fina que o rio não é gota encolhida
    let chuva = sim.spawn_particle(ParticleDesc {
        pos: Vec3::new(0.2, 1.0, 0.2),
        radius: 0.4 * R,
        ..agua
    });
    let x = Vec3::new(0.3, 0.2, 0.3);
    let gota = sim.spawn_particle(ParticleDesc {
        pos: x,
        radius: 0.003,
        vel: Vec3::new(5.0, 0.0, 0.0),
        ..agua
    });
    let quantidade = |sim: &Sim| {
        let p = &sim.particles;
        p.alive().fold((0.0, Vec3::ZERO), |s, i| {
            let m = 1.0 / p.inv_mass[i as usize];
            (s.0 + m, s.1 + p.vel[i as usize] * m)
        })
    };
    let antes = quantidade(&sim);
    assert_eq!(juntar_minusculas(&mut sim), 1);
    let fim = quantidade(&sim);
    assert!(!sim.particles.is_alive(gota) && sim.particles.is_alive(chuva));
    assert!((fim.0 - antes.0).abs() < 1e-3 * antes.0);
    assert!((fim.1 - antes.1).length() < 1e-4);
    assert_eq!(juntar_minusculas(&mut sim), 0);
}
