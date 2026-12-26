//! A triagem e o rodízio dão o mesmo fogo, gelo, vapor e secagem que avaliar todas as partículas
//! a cada passo.
//!
//! Tolerância: em qualquer instante, a massa de cada material e a água guardada diferem da referência em no
//! máximo [`TOLERANCIA`] da massa da cena, com até [`ATRASO`] passos de diferença no tempo (um bloco
//! uniforme derrete inteiro num passo só). As partículas ficam paradas e o calor vem de fora, em taxa
//! fixa: a diferença medida é só das transições.

use materials::{MaterialLibrary, TransitionEngine};
use sim_core::builders::particle_of;
use sim_core::sim::Dim;
use sim_core::{BodyId, ParticleDesc, ParticleFlags, Sim, Vec3, scenes};
use std::collections::BTreeMap;

const DT: f32 = 1.0 / 60.0;
const TOLERANCIA: f64 = 0.02;
const ATRASO: usize = 2;

/// Bloco de partículas de um material: nome, onde, lado, temperatura, umidade e °C/s vindos de fora.
type Bloco = (&'static str, Vec3, u32, f32, f32, f32);

struct Cena {
    sim: Sim,
    lib: MaterialLibrary,
    aquece: Vec<f32>,
}

fn cena(blocos: &[Bloco]) -> Cena {
    let lib = MaterialLibrary::builtin();
    let mut sim = scenes::empty(Dim::D3, 3).sim;
    sim.materials = lib.registry().table();
    let mut aquece = Vec::new();
    let r = 0.05;
    for &(nome, onde, lado, temperatura, umidade, taxa) in blocos {
        let m = lib.registry().id(nome);
        for k in 0..lado * lado * lado {
            let c = Vec3::new(
                (k % lado) as f32,
                (k / lado % lado) as f32,
                (k / (lado * lado)) as f32,
            );
            let d = ParticleDesc {
                pos: onde + c * 2.0 * r,
                radius: r,
                temperature: temperatura,
                moisture: umidade,
                ..particle_of(&sim, m, BodyId::NONE)
            };
            sim.spawn_particle(d);
            aquece.push(taxa);
        }
    }
    Cena { sim, lib, aquece }
}

/// Massa por material e água guardada (kg), a cada passo. `ritmo`: com o rodízio do jogo.
fn rodar(blocos: &[Bloco], segundos: f32, ritmo: bool, todas: bool) -> Vec<BTreeMap<String, f64>> {
    let mut c = cena(blocos);
    let mut motor = TransitionEngine::from_library(&c.lib);
    motor.avaliar_todas(todas);
    let mut out = Vec::new();
    for k in 0..(segundos / DT) as u64 {
        for (i, taxa) in c.aquece.iter().enumerate() {
            if c.sim.particles.is_alive(i as u32) {
                c.sim.particles.temperature[i] += taxa * DT;
            }
        }
        if ritmo {
            motor.apply_no_passo(&mut c.sim, c.lib.registry(), DT, k);
        } else {
            motor.apply(&mut c.sim, c.lib.registry(), DT);
        }
        {
            let p = &c.sim.particles;
            let mut m: BTreeMap<String, f64> = BTreeMap::new();
            for i in p.alive() {
                let i = i as usize;
                let kg = 1.0 / f64::from(p.inv_mass[i]);
                let nome = c.lib.registry().name(p.material[i]);
                *m.entry(nome.to_string()).or_default() += kg;
                let agua = f64::from(materials::water_fraction(p.moisture[i]));
                *m.entry("(água guardada)".into()).or_default() += kg * agua;
            }
            out.push(m);
        }
    }
    out
}

fn conferir(nome: &str, blocos: &[Bloco], segundos: f32, precisa: &[&str]) {
    let referencia = rodar(blocos, segundos, false, true);
    let total: f64 = referencia[0]
        .iter()
        .filter(|(k, _)| !k.starts_with('('))
        .map(|x| x.1)
        .sum();
    for m in precisa {
        assert!(
            referencia.iter().any(|x| x.contains_key(*m)),
            "{nome}: a referência não passou por '{m}'"
        );
    }
    for (rotulo, ritmo) in [("triagem", false), ("triagem no ritmo próprio", true)] {
        let v = rodar(blocos, segundos, ritmo, false);
        let mut pior = (0.0f64, String::new(), 0);
        let diferenca = |a: &BTreeMap<String, f64>, b: &BTreeMap<String, f64>| {
            a.keys()
                .chain(b.keys())
                .map(|n| {
                    let d = (a.get(n).unwrap_or(&0.0) - b.get(n).unwrap_or(&0.0)).abs() / total;
                    (d, n.clone())
                })
                .fold((0.0, String::new()), |m, x| if x.0 > m.0 { x } else { m })
        };
        for (k, b) in v.iter().enumerate().skip(ATRASO).step_by(15) {
            let perto = &referencia[k - ATRASO..(k + ATRASO + 1).min(referencia.len())];
            let d = perto
                .iter()
                .map(|a| diferenca(a, b))
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .expect("referência");
            if d.0 > pior.0 {
                pior = (d.0, d.1, k);
            }
        }
        println!(
            "{nome}, {rotulo}: pior diferença {:.3}% ({} em {:.1} s)",
            pior.0 * 100.0,
            pior.1,
            pior.2 as f32 * DT
        );
        assert!(pior.0 <= TOLERANCIA, "{nome}, {rotulo}: {pior:?}");
    }
}

#[test]
fn gelo_vira_agua_e_vapor() {
    let b = [("gelo", Vec3::ZERO, 5, -10.0, 0.0, 60.0)];
    conferir("derreter e ferver", &b, 40.0, &["agua", "vapor"]);
}

#[test]
fn agua_congela() {
    let b = [("agua", Vec3::ZERO, 5, 10.0, 0.0, -20.0)];
    conferir("congelar", &b, 12.0, &["gelo"]);
}

#[test]
fn lama_seca() {
    let b = [("lama", Vec3::ZERO, 5, 40.0, 0.3, 4.0)];
    conferir("secar", &b, 40.0, &["terra"]);
}

#[test]
fn terra_bebe_agua_e_vira_lama() {
    let b = [
        ("terra", Vec3::ZERO, 5, 20.0, 0.3, 0.0),
        ("agua", Vec3::new(0.0, 0.5, 0.0), 5, 20.0, 0.0, 0.0),
    ];
    conferir("encharcar", &b, 10.0, &["lama"]);
}

#[test]
fn capim_queima_ate_a_cinza() {
    // só uma ponta é aquecida: o resto acende pelo fogo
    let b = [
        ("grama", Vec3::ZERO, 3, 250.0, 0.02, 40.0),
        ("grama", Vec3::new(0.3, 0.0, 0.0), 5, 20.0, 0.05, 0.0),
    ];
    conferir("queimar", &b, 40.0, &["fumaca", "cinza"]);
}

#[test]
fn cena_parada_nao_avalia_ninguem() {
    let mut c = cena(&[
        ("terra", Vec3::ZERO, 10, 20.0, 0.05, 0.0),
        ("pedra", Vec3::new(2.0, 0.0, 0.0), 10, 20.0, 0.0, 0.0),
        ("madeira", Vec3::new(4.0, 0.0, 0.0), 10, 20.0, 0.1, 0.0),
        // longe da terra e da madeira
        ("agua", Vec3::new(8.0, 0.0, 0.0), 10, 20.0, 0.0, 0.0),
    ]);
    let mut motor = TransitionEngine::from_library(&c.lib);
    for _ in 0..5 {
        motor.apply(&mut c.sim, c.lib.registry(), DT);
        assert_eq!(motor.avaliadas(), 0);
    }
    // uma esquenta: só ela entra
    c.sim.particles.temperature[1500] = 400.0;
    motor.apply(&mut c.sim, c.lib.registry(), DT);
    assert_eq!(motor.avaliadas(), 1);
}

/// O que a tela mostra do fogo, a cada passo da simulação: temperatura (é ela que dá a cor e o brilho) e
/// raio de cada partícula acesa.
fn chama(ritmo: bool) -> (f32, f32, u32) {
    let mut c = cena(&[
        ("grama", Vec3::new(0.0, 0.05, 0.0), 3, 450.0, 0.02, 0.0),
        ("madeira", Vec3::new(0.3, 0.05, 0.0), 4, 450.0, 0.02, 0.0),
    ]);
    // paradas: só o calor, a queima e a troca com o ar
    for w in &mut c.sim.particles.flags {
        w.insert(ParticleFlags::KINEMATIC);
    }
    let mut motor = TransitionEngine::from_library(&c.lib);
    let n = c.aquece.len();
    let mut antes: Vec<[(f32, f32); 2]> = vec![[(0.0, 0.0); 2]; n];
    let (mut tremor, mut salto, mut acesas) = (0.0f32, 0.0f32, 0);
    for passo in 1..=600u32 {
        c.sim.step();
        if ritmo {
            motor.apply_no_passo(&mut c.sim, c.lib.registry(), DT, u64::from(passo));
        } else {
            motor.apply(&mut c.sim, c.lib.registry(), DT);
        }
        let p = &c.sim.particles;
        for (i, v) in antes.iter_mut().enumerate() {
            let agora = (p.temperature[i], p.radius[i]);
            // três quadros seguidos com a mesma partícula acesa, passado o clarão de acender
            if passo > 60 && p.is_alive(i as u32) && p.flags[i].contains(ParticleFlags::BURNING) {
                acesas += 1;
                tremor = tremor.max((agora.0 - 2.0 * v[1].0 + v[0].0).abs());
                salto = salto.max((agora.1 / v[1].1 - 1.0).abs());
            }
            *v = [v[1], agora];
        }
    }
    (tremor, salto, acesas)
}

#[test]
fn chama_visivel_nao_treme_no_ritmo_proprio() {
    let (t1, r1, n1) = chama(false);
    let (t2, r2, n2) = chama(true);
    println!(
        "a cada passo: {t1:.2} °C, raio {:.3}% ({n1} amostras)",
        r1 * 100.0
    );
    println!(
        "no ritmo próprio: {t2:.2} °C, raio {:.3}% ({n2} amostras)",
        r2 * 100.0
    );
    assert!(n1 > 1000 && n2 > 1000, "a cena queimou");
    // 850 °C de chama: 12 °C de ida e volta mudam a cor em menos de 2%, abaixo do que se percebe
    assert!(
        t2 < t1.max(12.0),
        "a cor pisca: {t2} °C entre quadros, contra {t1}"
    );
    assert!(r2 < 0.01, "o tamanho salta {r2}");
}
