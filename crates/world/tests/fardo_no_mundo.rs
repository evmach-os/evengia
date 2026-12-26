//! O feno que solta do fardo ao queimar, no mundo: o save de antes da regra e o custo do capim em chamas.

use glam::Vec3;
use sim_core::{Dim, Motor, ParticleFlags};
use std::path::PathBuf;
use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};

/// O da cena padrão, m/s, para +X: da ponta que se acende para a outra.
const VENTO: f32 = 2.0;

fn mundo(tamanho: Vec3, raio: f32, rigido: bool, vento: f32, raiz: Option<PathBuf>) -> World {
    let ger = |id: &str, tipo: &str, params: Value, y: f32| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
        .at(Vec3::Y * y)
    };
    let mut c: Scene = Scene::new("fardo", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.ambiente.vento.velocidade = vento;
    c.ambiente.vento.rajada = 0.5 * vento;
    let bloco = Value::map_from([
        ("material", Value::from("grama")),
        ("tamanho", Value::from_serialize(&tamanho).expect("tamanho")),
        ("raio", Value::Float(f64::from(raio))),
        ("rigido", Value::Bool(rigido)),
    ]);
    c.entidades = vec![
        ger(
            "chao",
            "plano",
            Value::map_from([("material", "terra")]),
            0.0,
        ),
        ger("feno", "bloco", bloco, tamanho.y * 0.5),
    ];
    let o = WorldOptions {
        raiz,
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(c, o).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn passos(w: &mut World, n: u32) {
    for _ in 0..n {
        w.step();
    }
}

/// Fardo no meio da queima: três colunas presas com 10% da massa, em chamas, e o resto aceso há pouco. Devolve
/// também os grãos do fardo e os gastos.
fn no_meio_da_queima() -> (World, Vec<usize>, Vec<usize>) {
    let mut w = mundo(Vec3::new(1.61, 0.81, 0.61), 0.1, true, VENTO, None);
    passos(&mut w, 30);
    let ids: Vec<usize> = (w.entities["feno"].particulas.iter())
        .map(|&i| i as usize)
        .collect();
    let x0 = (ids.iter())
        .map(|&i| w.sim.particles.pos[i].x)
        .fold(f32::MAX, f32::min);
    let mut gastos = Vec::new();
    for &i in &ids {
        if w.sim.particles.pos[i].x > x0 + 0.5 {
            // o resto do fardo pegou fogo há pouco
            w.sim.wake(i as u32);
            w.sim.particles.temperature[i] = 450.0;
            w.sim.particles.moisture[i] = 0.0;
            continue;
        }
        gastos.push(i);
        w.sim.wake(i as u32);
        let p = &mut w.sim.particles;
        let m = 1.0 / p.inv_mass[i];
        p.fuel[i] = 0.05 * m;
        p.inv_mass[i] = 10.0 / m;
        p.radius[i] *= 0.1f32.cbrt();
        p.temperature[i] = 800.0;
        p.moisture[i] = 0.0;
        p.flags[i].insert(ParticleFlags::BURNING);
    }
    assert!((30..=40).contains(&gastos.len()), "{}", gastos.len());
    (w, ids, gastos)
}

/// Queima por mais um minuto e confere que o fogo acabou e que não sobrou feno.
fn queima_ate_o_fim(w: &mut World, ids: &[usize]) {
    passos(w, 60 * 60);
    let p = &w.sim.particles;
    let ardem = (p.alive())
        .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
        .count();
    let feno = w.materiais.id("grama");
    let sobra = ids.iter().filter(|&&i| p.material[i] == feno).count();
    println!(
        "60 s depois: {ardem} ardendo, {sobra} de {} ainda feno",
        ids.len()
    );
    assert_eq!(ardem, 0);
    assert_eq!(sobra, 0);
}

/// Save feito antes de o feno soltar (`dados/fardo_queimando.evsnap`): as regras vão dentro dele e têm de voltar
/// as mesmas, com o fogo seguindo até o fim.
#[test]
fn save_de_antes_da_soltura_reabre_e_acaba() {
    let bytes = include_bytes!("dados/fardo_queimando.evsnap");
    let s = Snapshot::from_bytes(bytes).expect("save");
    let mut w: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
    w.sim.definir_motor(Motor::Cpu);
    let ids: Vec<usize> = (w.entities["feno"].particulas.iter())
        .map(|&i| i as usize)
        .collect();
    let p = &w.sim.particles;
    let ardem = (ids.iter())
        .filter(|&&i| p.flags[i].contains(ParticleFlags::BURNING))
        .count();
    assert!(ardem >= 30, "{ardem} ardendo no save");
    queima_ate_o_fim(&mut w, &ids);
}

/// Save no meio da queima: reabre, o que já queimou demais solta, e o resto acaba.
#[test]
fn save_com_fardo_no_meio_da_queima_reabre_e_acaba() {
    let (w, ids, gastos) = no_meio_da_queima();
    let bytes = (w.snapshot("meio").and_then(|s| s.to_bytes())).expect("save");
    let s = Snapshot::from_bytes(&bytes).expect("save");
    let mut w: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
    w.sim.definir_motor(Motor::Cpu);
    let presos = |w: &World| {
        (gastos.iter())
            .filter(|&&i| w.sim.particles.body[i].is_some())
            .count()
    };
    assert_eq!(presos(&w), gastos.len());
    passos(&mut w, 60);
    assert_eq!(presos(&w), 0, "o que já queimou continua preso");
    queima_ate_o_fim(&mut w, &ids);
}

/// O que houve com o fardo comprido aceso numa ponta, em segundos depois de acender.
#[derive(Debug)]
struct Queima {
    solta: f32,
    outra_acende: f32,
    outra_solta: f32,
    /// Maior altura do que estava preso, m.
    topo: f32,
}

fn queimar_a_ponta(motor: Motor, vento: f32) -> Queima {
    let mut w = mundo(Vec3::new(2.41, 0.81, 0.61), 0.1, true, vento, None);
    w.sim.definir_motor(motor);
    passos(&mut w, 30);
    let ids: Vec<usize> = (w.entities["feno"].particulas.iter())
        .map(|&i| i as usize)
        .collect();
    let nasceu: Vec<f32> = ids.iter().map(|&i| w.sim.particles.pos[i].x).collect();
    for (&i, &x) in ids.iter().zip(&nasceu) {
        if x < -1.0 {
            w.sim.wake(i as u32);
            w.sim.particles.temperature[i] = 450.0;
        }
    }
    let (mut topo, mut solta, mut acende, mut outra) = (0f32, None, None, None);
    for passo in 1..=60 * 45 {
        w.step();
        let p = &w.sim.particles;
        // metade dos 12 grãos da ponta
        let metade = |lado: f32, f: &dyn Fn(usize) -> bool| {
            (ids.iter().zip(&nasceu))
                .filter(|&(&i, &x)| x * lado > 1.0 && f(i))
                .count()
                >= 6
        };
        let s = passo as f32 / 60.0;
        let solto = |i: usize| !p.body[i].is_some();
        let arde = |i: usize| p.flags[i].contains(ParticleFlags::BURNING);
        solta = solta.or(metade(-1.0, &solto).then_some(s));
        acende = acende.or(metade(1.0, &arde).then_some(s));
        outra = outra.or(metade(1.0, &solto).then_some(s));
        topo = (ids.iter())
            .filter(|&&i| p.body[i].is_some())
            .map(|&i| p.pos[i].y + p.radius[i])
            .fold(topo, f32::max);
    }
    let q = Queima {
        solta: solta.expect("a ponta solta"),
        outra_acende: acende.expect("a outra acende"),
        outra_solta: outra.expect("a outra solta"),
        topo,
    };
    println!("motor;{motor:?};{:?};vento {vento} m/s;{q:?}", w.sim.motor);
    q
}

/// O fardo comprido nos dois motores: sem vento, a ponta acesa cai antes de a outra acender; com o vento a
/// favor o fogo atravessa em menos tempo do que um grão leva para soltar, e ela cai antes da outra. O que está
/// preso não sobe.
#[test]
fn queima_na_direcao_do_fogo_nos_dois_motores() {
    for vento in [0.0, VENTO] {
        let mut soltura = Vec::new();
        for motor in [Motor::Cpu, Motor::Gpu] {
            if motor == Motor::Gpu
                && let Err(e) = sim_core::gpu::enable_shared(true)
            {
                println!("sem placa: {e}");
                break;
            }
            let q = queimar_a_ponta(motor, vento);
            if vento == 0.0 {
                assert!(q.solta + 5.0 < q.outra_acende, "{q:?}");
            }
            assert!(q.solta + 5.0 < q.outra_solta, "{q:?}");
            assert!(q.topo < 0.88, "o fardo subiu: {q:?}");
            soltura.push(q.solta);
        }
        assert!(
            soltura.iter().all(|x| (x - soltura[0]).abs() < 1.0),
            "{soltura:?}"
        );
    }
}

/// Custo do capim do vale (15 × 2,4 m) e de um fardo grande em chamas, com e sem a soltura.
#[test]
#[ignore = "medida, não aceite"]
fn custo_do_capim_em_chamas() {
    let sem = std::env::temp_dir().join(format!("evengia-sem-soltura-{}", std::process::id()));
    std::fs::create_dir_all(sem.join("regras")).expect("pasta");
    let regra = r#"Rules(version: 1, rules: [(name: "capim_solta", description: "desligada", materials: ["grama"], when: [Burning(true)], then: [Release], enabled: false)])"#;
    std::fs::write(sem.join("regras/sem.rules.ron"), regra).expect("regra");
    for (nome, tamanho, raio, rigido) in [
        ("capim do vale", Vec3::new(15.0, 0.1, 2.4), 0.05, false),
        ("fardo de 2 m", Vec3::new(2.01, 1.21, 1.21), 0.1, true),
    ] {
        for raiz in [Some(sem.clone()), None, Some(sem.clone()), None] {
            let com = raiz.is_none();
            let mut w = mundo(tamanho, raio, rigido, VENTO, raiz);
            passos(&mut w, 30);
            let feno = w.materiais.id("grama");
            let p = &w.sim.particles;
            let v: Vec<u32> = (p.alive())
                .filter(|&i| p.material[i as usize] == feno)
                .collect();
            for &i in &v {
                if w.sim.particles.pos[i as usize].x < -0.5 * tamanho.x + 0.25 {
                    w.sim.wake(i);
                    w.sim.particles.temperature[i as usize] = 450.0;
                }
            }
            let mut linha = Vec::new();
            for _ in 0..12 {
                let t = std::time::Instant::now();
                passos(&mut w, 300);
                let p = &w.sim.particles;
                let ardem = (p.alive())
                    .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
                    .count();
                let ms = t.elapsed().as_secs_f64() * 1000.0 / 300.0;
                linha.push(format!("{ms:.2} ({ardem})"));
            }
            println!(
                "custo;{nome};{} grãos;soltura {com};ms por passo (ardendo) a cada 5 s;{}",
                v.len(),
                linha.join(" ")
            );
        }
    }
    let _ = std::fs::remove_dir_all(&sem);
}
