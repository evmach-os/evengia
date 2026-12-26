//! O rodízio de quem bebe e evapora: a mesma água por segundo em qualquer passo, e a mesma da conta feita a
//! cada passo.

use materials::{MaterialLibrary, TransitionEngine, water_fraction};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::{BodyId, Dim, Sim, Vec3, scenes};

const R: f32 = 0.05;
/// Os primeiros pegam o solo no meio de beber; ele se enche antes de meio segundo.
const INSTANTES: [f32; 7] = [0.07, 0.14, 0.2, 0.3, 0.5, 2.0, 5.0];

/// Partículas paradas: só as regras mexem na água. Devolve (água solta, água guardada, massa) nos instantes.
fn rodar(dt: f32, rodizio: bool, montar: impl Fn(&mut Sim, &MaterialLibrary)) -> Vec<[f64; 3]> {
    let lib = MaterialLibrary::builtin();
    let mut sim = scenes::empty(Dim::D3, 7).sim;
    sim.materials = lib.registry().table();
    sim.config.dt = dt;
    montar(&mut sim, &lib);
    let mut regras = TransitionEngine::from_library(&lib);
    let agua = lib.registry().id("agua");
    let mut out = Vec::new();
    let mut passo = 0u64;
    for t in INSTANTES {
        while (passo as f32 + 0.5) * dt < t {
            passo += 1;
            if rodizio {
                regras.apply_no_passo(&mut sim, lib.registry(), dt, passo);
            } else {
                regras.apply(&mut sim, lib.registry(), dt);
            }
        }
        let p = &sim.particles;
        out.push(p.alive().fold([0.0; 3], |s, i| {
            let k = i as usize;
            let m = 1.0 / f64::from(p.inv_mass[k]);
            if p.material[k] == agua {
                [s[0] + m, s[1], s[2] + m]
            } else {
                let w = f64::from(water_fraction(p.moisture[k]));
                [s[0], s[1] + m * w, s[2] + m]
            }
        }));
    }
    out
}

/// Os três ritmos do jogo contra a conta de todas as partículas a cada 1/120 s. `tolerancia` é da água da
/// cena.
fn conferir(nome: &str, tolerancia: f64, montar: impl Fn(&mut Sim, &MaterialLibrary)) {
    let certa = rodar(1.0 / 120.0, false, &montar);
    let agua = certa[0][0] + certa[0][1];
    let mudou = (certa[0][1] - certa[6][1]).abs() / agua;
    assert!(
        mudou > 0.005,
        "a água guardada só mudou {mudou}: a prova não prova nada"
    );
    for dt in [0.008f32, 1.0 / 60.0, 0.033] {
        let v = rodar(dt, true, &montar);
        for (k, t) in INSTANTES.iter().enumerate() {
            let d = [0, 1].map(|q| (v[k][q] - certa[k][q]) / agua);
            println!(
                "{nome}, {:.1} ms, {t} s: solta {:.1}% ({:+.2}), guardada {:+.2}",
                dt * 1e3,
                100.0 * v[k][0] / agua,
                100.0 * d[0],
                100.0 * d[1]
            );
            assert!(
                d.iter().all(|x| x.abs() < tolerancia),
                "{nome}, passo de {dt} s, aos {t} s: {d:?}"
            );
        }
    }
}

#[test]
fn solo_bebe_igual_em_qualquer_passo() {
    let poca = |sim: &mut Sim, lib: &MaterialLibrary| {
        let de = |n: &str| particle_of(sim, lib.registry().id(n), BodyId::NONE);
        let (terra, agua) = (de("terra"), de("agua"));
        spawn_lattice(sim, Vec3::ZERO, [14, 3, 14], R, terra, 0.0);
        spawn_lattice(sim, Vec3::new(0.0, 0.3, 0.0), [14, 1, 14], R, agua, 0.0);
    };
    conferir("poça", 0.05, poca);
    // sem sair do lugar, nenhuma água some
    for dt in [0.008f32, 1.0 / 60.0, 0.033] {
        let v = rodar(dt, true, poca);
        let antes = rodar(1e-3, true, poca)[0][2];
        // a terra que vira lama evapora um pouco: só pode cair, e pouco
        let perda = (antes - v[6][2]) / antes;
        assert!((-1e-4..0.02).contains(&perda), "massa mudou {perda}");
    }
}

#[test]
fn lama_seca_igual_em_qualquer_passo() {
    conferir("lama", 0.01, |sim, lib| {
        let mut lama = particle_of(sim, lib.registry().id("lama"), BodyId::NONE);
        lama.moisture = 0.6;
        spawn_lattice(sim, Vec3::ZERO, [10, 10, 10], R, lama, 0.0);
    });
}
