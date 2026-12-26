//! Fogo na árvore de hoje, aceso pelo calor como o de uma chama encostada (sem pôr a marca à mão).

use glam::Vec3;
use sim_core::{Dim, Motor, ParticleFlags};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

const DT: f32 = 1.0 / 60.0;

fn mundo(especie: &str, vento: f32) -> World {
    let ger = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let mut c: Scene = Scene::new("fogo", Dim::D3);
    c.sim.dt = DT;
    c.sim.substeps = 4;
    c.ambiente.vento.direcao = Vec3::X;
    c.ambiente.vento.velocidade = vento;
    c.ambiente.vento.rajada = 0.0;
    let arvore = Value::map_from([
        ("especie", Value::from(especie)),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(21)),
        ("espacamento", Value::Float(0.1)),
        ("folhas_por_ponta", Value::Int(1)),
        ("umidade", Value::Float(0.1)),
    ]);
    c.entidades = vec![
        ger("chao", "plano", Value::map_from([("material", "terra")])),
        ger("arvore", "arvore", arvore),
    ];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn rodar(w: &mut World, s: f32) {
    for _ in 0..(s / DT).round() as u32 {
        w.step();
    }
}

/// O quinto de baixo da copa esquenta a 900 °C e o fogo segue sozinho por 60 s. Mostra quem ardeu, quem virou
/// cinza e até quanto esquentou o resto, pela distância à folha acesa mais próxima.
#[test]
fn folha_acesa_vira_cinza_e_o_fogo_na_copa() {
    for e in ["Carvalho", "Pinheiro", "Betula"] {
        for vento in [0.0, 2.0] {
            let mut w = mundo(e, vento);
            rodar(&mut w, 0.5);
            let (folha, cinza) = (w.materiais.id("folha"), w.materiais.id("cinza"));
            let p = &w.sim.particles;
            let mut folhas: Vec<usize> = (w.entities["arvore"].particulas.iter())
                .map(|&i| i as usize)
                .filter(|&i| p.is_alive(i as u32) && p.material[i] == folha)
                .collect();
            folhas.sort_by(|a, b| p.pos[*a].y.total_cmp(&p.pos[*b].y).then(a.cmp(b)));
            let n = folhas.len();
            let acesas = folhas[..n / 5].to_vec();
            let onde: Vec<Vec3> = acesas.iter().map(|&i| p.pos[i]).collect();
            let perto: Vec<f32> = (folhas.iter())
                .map(|&i| {
                    (onde.iter())
                        .map(|q| q.distance(p.pos[i]))
                        .fold(f32::INFINITY, f32::min)
                })
                .collect();
            println!(
                "copa;{e};{vento};{n} folhas;raio {:.3}",
                p.radius[folhas[0]]
            );
            for &i in &acesas {
                w.sim.wake(i as u32);
                w.sim.particles.temperature[i] = 900.0;
            }
            let mut pico = vec![0.0f32; n];
            let mut ardeu = vec![false; n];
            for s in 1..=60 {
                for _ in 0..60 {
                    w.step();
                    let p = &w.sim.particles;
                    for (k, &i) in folhas.iter().enumerate() {
                        pico[k] = pico[k].max(p.temperature[i]);
                        ardeu[k] |= p.flags[i].contains(ParticleFlags::BURNING);
                    }
                }
                if [1, 5, 15, 30, 60].contains(&s) {
                    let p = &w.sim.particles;
                    let conta =
                        |f: &dyn Fn(usize) -> bool| folhas.iter().filter(|&&i| f(i)).count();
                    println!(
                        "copa;{e};{vento};{s};ardendo {};cinza {};ainda folha {};ja arderam {}",
                        conta(&|i| p.flags[i].contains(ParticleFlags::BURNING)),
                        conta(&|i| p.material[i] == cinza),
                        conta(&|i| p.material[i] == folha),
                        ardeu.iter().filter(|x| **x).count()
                    );
                }
            }
            for faixa in [(0.01, 0.2), (0.2, 0.4), (0.4, 0.8), (0.8, 9.0)] {
                let v: Vec<usize> = (n / 5..n)
                    .filter(|&k| (faixa.0..faixa.1).contains(&perto[k]))
                    .collect();
                let maior = v.iter().map(|&k| pico[k]).fold(0.0, f32::max);
                let media = v.iter().map(|&k| pico[k]).sum::<f32>() / v.len().max(1) as f32;
                println!(
                    "copa;{e};{vento};resto a {}-{} m;{} folhas;pico medio {media:.0};maior {maior:.0}",
                    faixa.0,
                    faixa.1,
                    v.len()
                );
            }
            let p = &w.sim.particles;
            let sobrou = (acesas.iter())
                .filter(|&&i| p.flags[i].contains(ParticleFlags::BURNING) || p.material[i] == folha)
                .count();
            assert_eq!(sobrou, 0, "{e}, vento {vento}: folha acesa que não acabou");
        }
    }
}

/// Parede de madeira úmida acesa no pé: o fogo tem fim. Vale também para o save de antes do conserto, com a
/// madeira acesa e mais combustível do que massa seca.
#[test]
fn parede_de_madeira_umida_para_de_queimar() {
    let bloco = Value::map_from([
        ("material", Value::from("madeira")),
        (
            "tamanho",
            Value::map_from([
                ("x", Value::Float(1.0)),
                ("y", Value::Float(1.2)),
                ("z", Value::Float(0.1)),
            ]),
        ),
        ("raio", Value::Float(0.05)),
        ("ligado", Value::Bool(true)),
        ("umidade", Value::Float(0.12)),
    ]);
    let ger = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let mut c: Scene = Scene::new("parede", Dim::D3);
    c.sim.dt = DT;
    c.sim.substeps = 4;
    let chao = ger("chao", "plano", Value::map_from([("material", "terra")]));
    c.entidades = vec![
        chao,
        ger("parede", "bloco", bloco).at(Vec3::new(0.0, 0.6, 0.0)),
    ];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    rodar(&mut w, 0.5);
    let ids: Vec<usize> = (w.entities["parede"].particulas.iter())
        .map(|&i| i as usize)
        .collect();
    assert!(ids.len() > 80, "{} partículas", ids.len());
    for &i in &ids {
        if w.sim.particles.pos[i].y < 0.35 {
            w.sim.wake(i as u32);
            w.sim.particles.temperature[i] = 600.0;
        }
    }
    let acesas = |w: &World| {
        let p = &w.sim.particles;
        p.alive()
            .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
            .count()
    };
    let topo = |w: &World| {
        let p = &w.sim.particles;
        (ids.iter())
            .filter(|&&i| p.is_alive(i as u32))
            .map(|&i| p.pos[i].y)
            .fold(0.0, f32::max)
    };
    rodar(&mut w, 60.0);
    assert!(acesas(&w) > 10, "não pegou fogo");
    // como estava num save antigo: a massa já caiu e o combustível ainda é o do nascimento
    let mut velho = {
        let mut w0: World = World::from_snapshot(
            &w.snapshot("meio").expect("retrato"),
            WorldOptions::default(),
        )
        .expect("mundo");
        let p = &mut w0.sim.particles;
        for &i in &ids {
            if p.flags[i].contains(ParticleFlags::BURNING) {
                p.fuel[i] = 0.5;
            }
        }
        let bytes = (w0.snapshot("velho").and_then(|s| s.to_bytes())).expect("save");
        let s = world::Snapshot::from_bytes(&bytes).expect("save");
        let mut v: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
        v.sim.definir_motor(Motor::Cpu);
        v
    };
    for (nome, w) in [("nova", &mut w), ("save antigo", &mut velho)] {
        let mut fim = None;
        for m in 2..=20 {
            rodar(w, 60.0);
            println!(
                "parede;{nome};{m} min;{} acesas;topo {:.2} m",
                acesas(w),
                topo(w)
            );
            if acesas(w) == 0 {
                fim = Some(m);
                break;
            }
        }
        assert!(fim.is_some(), "{nome}: {} ainda acesas", acesas(w));
    }
}
