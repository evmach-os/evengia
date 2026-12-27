//! Construção que nasce assentada: entra no mundo dormindo, na pose em que pararia sozinha, e reage a tudo como
//! uma que nunca dormiu.

use glam::Vec3;
use sim_core::{Aabb, BodyId, Dim, ForceField, Motor, ParticleDesc, ParticleFlags, Phase};
use std::collections::BTreeMap;
use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};

fn gerador(id: &str, tipo: &str, p: &[(&str, Value)]) -> SceneEntity {
    let params: BTreeMap<String, Value> =
        p.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params: Value::Map(params),
        },
    )
}

fn casa(id: &str, em: Vec3) -> SceneEntity {
    gerador(
        id,
        "construcao",
        &[
            ("montagem", "casa".into()),
            ("material", "madeira".into()),
            ("comprimento", Value::Float(3.0)),
            ("largura", Value::Float(3.0)),
            ("altura", Value::Float(2.6)),
        ],
    )
    .at(em)
}

fn cena(quem: Vec<SceneEntity>) -> Scene {
    let mut c: Scene = Scene::new("assentada", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.iterations = 1;
    c.sim.bounds = Some(Aabb::new(Vec3::splat(-200.0), Vec3::splat(200.0)));
    c.ambiente.vento.velocidade = 0.0;
    c.ambiente.vento.rajada = 0.0;
    c.entidades = vec![gerador("chao", "plano", &[("material", "terra".into())])];
    c.entidades.extend(quem);
    c
}

fn mundo(c: Scene, opcoes: WorldOptions) -> World {
    let mut w = World::from_scene(c, opcoes).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn corpo(w: &World, id: &str) -> BodyId {
    w.entities[id].corpo
}

fn altura(w: &World, corpo: BodyId) -> f32 {
    w.sim.body_center_of_mass(corpo).expect("corpo").y
}

#[test]
fn casa_nasce_dormindo_na_pose_em_que_pararia() {
    let mut w = mundo(
        cena(vec![casa("casa", Vec3::ZERO)]),
        WorldOptions::default(),
    );
    let c = corpo(&w, "casa");
    let inicio = w.sim.particles.pos.clone();
    for passo in 0..30 {
        w.step();
        assert!(w.sim.corpo_dormindo(c), "acordou no passo {passo}");
    }
    assert_eq!(inicio, w.sim.particles.pos);
    // acordada sem que nada a perturbe, continua no lugar e volta a dormir
    w.sim.acordar_corpo(c);
    let y = altura(&w, c);
    let mut rapida = 0.0f32;
    for _ in 0..45 {
        w.step();
        rapida = w
            .sim
            .particles
            .vel
            .iter()
            .map(|v| v.length())
            .fold(rapida, f32::max);
    }
    assert!(rapida < w.sim.config.limiar_sono, "{rapida} m/s ao acordar");
    assert!((altura(&w, c) - y).abs() < 1e-3);
    assert!(w.sim.corpo_dormindo(c));
}

fn longe(pasta: Option<std::path::PathBuf>) -> World {
    let mut o = WorldOptions::default();
    o.lod.pasta_regioes = pasta;
    o.lod.politica.active_radius = 4.0;
    o.lod.politica.reduced_radius = 16.0;
    o.lod.politica.load_radius = 24.0;
    o.lod.politica.unload_radius = 32.0;
    let mut w =
        World::from_scene(cena(vec![casa("casa", Vec3::new(60.0, 0.0, 0.0))]), o).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

/// O foco vai até a casa a uns 9 m/s e fica.
fn chegar(w: &mut World, passos: std::ops::Range<u64>) -> Vec<u64> {
    passos
        .map(|p| {
            w.lod_set_focus("teste", Vec3::new((0.15 * p as f32).min(60.0), 1.0, 0.0));
            w.step();
            w.state_hash()
        })
        .collect()
}

#[test]
fn quem_chega_perto_encontra_a_casa_dormindo() {
    let mut w = longe(None);
    let (mut entrou, mut acordadas) = (None, 0);
    for p in 0..460 {
        chegar(&mut w, p..p + 1);
        let c = corpo(&w, "casa");
        if entrou.is_none() && c.is_some() && !w.sim.body_particles(c).is_empty() {
            entrou = Some(p);
        }
        if entrou.is_some() {
            acordadas += u32::from(!w.sim.corpo_dormindo(c));
        }
    }
    assert!(entrou.is_some(), "a casa entrou no Sim");
    assert_eq!(
        acordadas, 0,
        "passos com a casa acordada (entrou no {entrou:?})"
    );
}

#[test]
fn chegada_igual_com_1_e_7_threads_e_com_save_no_meio() {
    let correr = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .expect("pool")
            .install(|| chegar(&mut longe(None), 0..440))
    };
    let um = correr(1);
    assert_eq!(um, correr(7));
    // um save antes de a casa ser construída, um com ela assentando e um com ela entrando
    let mut w = longe(None);
    let mut feito = 0;
    for corte in [120u64, 260, 372, 376] {
        chegar(&mut w, feito..corte);
        feito = corte;
        let s = w.snapshot("corte").expect("snapshot");
        let mut b = longe(None);
        b.restore(&s).expect("restaurar");
        let fim = (corte + 40).min(440);
        assert_eq!(
            chegar(&mut b, corte..fim),
            um[corte as usize..fim as usize],
            "passo {corte}"
        );
    }
}

/// O que sobra de um corpo depois de um golpe.
#[derive(Debug)]
struct Fim {
    ligacoes: usize,
    grupos: usize,
    vivas: usize,
    queimou: usize,
    centro: Vec3,
}

fn fim(w: &World, c: BodyId) -> Fim {
    let (p, r) = (&w.sim.particles, &w.sim.constraints);
    let ids = w.sim.body_particles(c);
    Fim {
        ligacoes: (r.distance.iter())
            .filter(|d| !d.broken && p.body[d.a as usize] == c)
            .count(),
        grupos: r
            .shape
            .iter()
            .filter(|g| p.body[g.particles[0] as usize] == c)
            .count(),
        vivas: ids.len(),
        queimou: (ids.iter())
            .filter(|&&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
            .count(),
        centro: w.sim.body_center_of_mass(c).unwrap_or_default(),
    }
}

/// Quem nunca dormiu: nem o sono do solver, nem o repouso das estruturas presas.
fn opcoes(sono: bool) -> WorldOptions {
    let mut o = WorldOptions::default();
    o.padrao.repouso = sono;
    o
}

/// Um golpe: chamado antes de cada passo com o corpo, o passo e um desvio de posição, m.
type Golpe<'a> = &'a dyn Fn(&mut World, BodyId, u32, f32);

/// Faz `golpe` numa cópia da que dorme e numa da que nunca dormiu e confere que dão no mesmo. O resultado da que
/// nunca dormiu varia sozinho com um golpe 0,1 mm ao lado: é a tolerância, além de 10% do que se rompe. Devolve
/// (antes, dormia, nunca dormiu).
fn comparar(
    nome: &str,
    cena: &Scene,
    saves: &[Snapshot; 2],
    passos: u32,
    golpe: Golpe,
) -> (Fim, Fim, Fim) {
    let roda = |sono: bool, desvio: f32| {
        let mut w = mundo(cena.clone(), opcoes(sono));
        w.restore(&saves[usize::from(!sono)]).expect("restaurar");
        w.sim.definir_motor(Motor::Cpu);
        let c = corpo(&w, "alvo");
        assert_eq!(w.sim.corpo_dormindo(c), sono, "{nome}: estado de partida");
        let antes = fim(&w, c);
        for passo in 0..passos {
            golpe(&mut w, c, passo, desvio);
            w.step();
        }
        (antes, fim(&w, c))
    };
    let ((antes, a), (_, b), (_, ao_lado)) = (roda(true, 0.0), roda(false, 0.0), roda(false, 1e-4));
    println!(
        "{nome}: antes {antes:?}\n  dormia       {a:?}\n  nunca dormiu {b:?}\n  0,1 mm ao lado {ao_lado:?}"
    );
    let rompidas = |f: &Fim| antes.ligacoes - f.ligacoes;
    let folga = (0.1 * rompidas(&b) as f32).max(b.ligacoes.abs_diff(ao_lado.ligacoes) as f32);
    assert!(
        a.ligacoes.abs_diff(b.ligacoes) as f32 <= folga,
        "{nome}: rompe {} dormindo e {} acordada, folga {folga}",
        rompidas(&a),
        rompidas(&b)
    );
    let grupos = 1.max(b.grupos.abs_diff(ao_lado.grupos));
    assert!(
        a.grupos.abs_diff(b.grupos) <= grupos,
        "{nome}: peças soltas"
    );
    assert_eq!(a.vivas, b.vivas, "{nome}: partículas");
    assert!(perto(a.queimou, b.queimou, b.queimou, 0.05), "{nome}: fogo");
    let centro = 0.02f32.max(b.centro.distance(ao_lado.centro));
    assert!(a.centro.distance(b.centro) < centro, "{nome}: lugar");
    (antes, a, b)
}

/// Uma ventania de 30 m/s arranca a construção, e um vento 1 mm/s mais forte já muda quantas ligações se rompem
/// (de 800 a 859 na casa que nunca dormiu): uma rodada só não compara nada. São cinco de cada lado, cada uma 1 mm/s
/// mais forte que a anterior, e o que tem de bater é a média.
fn ventar(nome: &str, cena: &Scene, saves: &[Snapshot; 2], passos: u32) {
    const VEZES: usize = 5;
    let [dormia, acordada] = [true, false].map(|sono| {
        let (mut rompidas, mut centros) = (Vec::new(), Vec::new());
        for k in 0..VEZES {
            let mut w = mundo(cena.clone(), opcoes(sono));
            w.restore(&saves[usize::from(!sono)]).expect("restaurar");
            w.sim.definir_motor(Motor::Cpu);
            let c = corpo(&w, "alvo");
            assert_eq!(w.sim.corpo_dormindo(c), sono, "{nome}: estado de partida");
            let antes = fim(&w, c).ligacoes;
            for passo in 0..passos {
                ventania(&mut w, c, passo, 1e-4 * k as f32);
                w.step();
                assert!(
                    passo > 0 || !w.sim.corpo_dormindo(c),
                    "{nome}: acorda com a rajada"
                );
            }
            let f = fim(&w, c);
            rompidas.push((antes - f.ligacoes) as f32);
            centros.push(f.centro.x);
        }
        println!("{nome}, dormia {sono}: rompe {rompidas:?}, anda até {centros:?}");
        let media = |v: &[f32]| v.iter().sum::<f32>() / VEZES as f32;
        let faixa = |v: &[f32]| {
            v.iter().copied().fold(f32::MIN, f32::max) - v.iter().copied().fold(f32::MAX, f32::min)
        };
        (media(&rompidas), media(&centros), faixa(&centros))
    });
    assert!(acordada.0 > 100.0, "{nome}: o vento arranca");
    assert!(
        (dormia.0 - acordada.0).abs() <= 0.1 * acordada.0,
        "{nome}: rompe {dormia:?} {acordada:?}"
    );
    assert!(
        (dormia.1 - acordada.1).abs() <= acordada.2,
        "{nome}: anda {dormia:?} {acordada:?}"
    );
}

/// A cena com o alvo já parado: dormindo, e com o sono desligado desde o começo.
fn parados(cena: &Scene, passos: u32) -> [Snapshot; 2] {
    [true, false].map(|sono| {
        let mut w = mundo(cena.clone(), opcoes(sono));
        w.sim.config.sono = sono;
        for _ in 0..passos {
            w.step();
        }
        assert_eq!(w.sim.corpo_dormindo(corpo(&w, "alvo")), sono);
        w.snapshot("parado").expect("snapshot")
    })
}

fn perto(a: usize, b: usize, antes: usize, folga: f32) -> bool {
    a.abs_diff(b) as f32 <= folga * antes as f32
}

/// Partículas do corpo que satisfazem `f`.
fn quais(w: &World, c: BodyId, f: impl Fn(Vec3) -> bool) -> Vec<u32> {
    let p = &w.sim.particles;
    let mut v = w.sim.body_particles(c);
    v.retain(|&i| p.inv_mass[i as usize] > 0.0 && f(p.pos[i as usize]));
    v
}

#[test]
fn casa_que_dormia_reage_como_a_que_nunca_dormiu() {
    let cena = cena(vec![casa("alvo", Vec3::ZERO)]);
    let saves = parados(&cena, 60);
    // bater: um bloco de pedra a 15 m/s na parede
    let bate = |w: &mut World, _: BodyId, passo: u32, desvio: f32| {
        if passo == 0 {
            let pedra = w.materiais.id("pedra");
            for k in 0..27 {
                let d = Vec3::new((k % 3) as f32, (k / 3 % 3) as f32, (k / 9) as f32) * 0.2;
                w.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(-2.6, 1.0, -0.2 + desvio) + d,
                    vel: Vec3::X * 15.0,
                    radius: 0.1,
                    material: pedra,
                    ..Default::default()
                });
            }
        }
    };
    let (antes, a, b) = comparar("bater", &cena, &saves, 45, &bate);
    assert!(
        a.ligacoes < antes.ligacoes && b.ligacoes < antes.ligacoes,
        "a pancada quebra"
    );
    // cortar: a parede de um lado sem uma fatia de 10 cm, inclusive o pilar do canto
    let corta = |w: &mut World, c: BodyId, passo: u32, _: f32| {
        if passo == 0 {
            let ids = quais(w, c, |x| x.x < -1.2 && (1.0..1.1).contains(&x.y));
            assert!(ids.len() > 20);
            w.sim.despawn_particles(&ids);
        }
    };
    let (antes, a, b) = comparar("cortar", &cena, &saves, 60, &corta);
    assert!(a.vivas < antes.vivas && b.vivas < antes.vivas);
    // fogo num canto do telhado
    let queima = |w: &mut World, c: BodyId, passo: u32, _: f32| {
        if passo == 0 {
            for i in quais(w, c, |x| x.y > 2.6 && x.x < -1.0) {
                w.sim.particles.temperature[i as usize] = 700.0;
                w.sim.wake(i);
            }
        }
    };
    let (_, a, b) = comparar("queimar", &cena, &saves, 60, &queima);
    assert!(a.queimou > 0 && b.queimou > 0, "pega fogo");
    // molhar: água caindo no telhado
    let molha = |w: &mut World, _: BodyId, passo: u32, desvio: f32| {
        if passo.is_multiple_of(3) {
            let agua = w.materiais.id("agua");
            for k in 0..9 {
                w.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new((k % 3) as f32 * 0.3 + desvio, 4.6, (k / 3) as f32 * 0.3),
                    vel: Vec3::Y * -4.0,
                    radius: 0.05,
                    material: agua,
                    phase: Phase::Liquid,
                    ..Default::default()
                });
            }
        }
    };
    comparar("molhar", &cena, &saves, 60, &molha);
    // ventar forte
    ventar("casa", &cena, &saves, 60);
}

#[test]
fn lona_da_tenda_que_dormia_queima_e_se_solta_como_a_que_nunca_dormiu() {
    let tenda = gerador("alvo", "construcao", &[("montagem", "tenda".into())]);
    let cena = cena(vec![tenda]);
    let saves = parados(&cena, 420);
    let lona = |w: &World, c: BodyId| {
        let tecido = w.materiais.id("tecido");
        let mut v = quais(w, c, |_| true);
        v.retain(|&i| w.sim.particles.material[i as usize] == tecido);
        v
    };
    let queima = |w: &mut World, c: BodyId, passo: u32, _: f32| {
        if passo == 0 {
            let ids = lona(w, c);
            assert!(ids.len() > 100);
            for &i in &ids[..ids.len() / 4] {
                w.sim.particles.temperature[i as usize] = 700.0;
                w.sim.wake(i);
            }
        }
    };
    let (antes, a, b) = comparar("queimar a lona", &cena, &saves, 600, &queima);
    assert!(
        a.ligacoes < antes.ligacoes && b.ligacoes < antes.ligacoes,
        "a lona queimada se rompe"
    );
    ventar("tenda", &cena, &saves, 240);
}

fn ventania(w: &mut World, _: BodyId, passo: u32, desvio: f32) {
    if passo == 0 {
        w.sim.force_fields.push(ForceField::Wind {
            region: Aabb::new(Vec3::splat(-50.0), Vec3::splat(50.0)),
            velocity: Vec3::X * (30.0 + 10.0 * desvio),
        });
    }
}

#[test]
fn vento_forte_acorda_o_que_e_leve_e_nao_o_pesado() {
    let caixa = |id: &str, material: &str, x: f32| {
        SceneEntity::new(
            id,
            EntityKind::Sdf {
                forma: Value::map_from([
                    ("tipo", Value::from("caixa")),
                    ("meia", Value::Vec3(Vec3::splat(0.4))),
                    ("rigido", Value::from(true)),
                    ("raio_particula", Value::from(0.05)),
                ]),
                material: material.into(),
            },
        )
        .at(Vec3::new(x, 0.45, 0.0))
    };
    let mut w = mundo(
        cena(vec![
            caixa("leve", "tecido", -3.0),
            caixa("pesada", "pedra", 3.0),
        ]),
        WorldOptions::default(),
    );
    let (l, p) = (corpo(&w, "leve"), corpo(&w, "pesada"));
    for _ in 0..600 {
        w.step();
    }
    assert!(
        w.sim.corpo_dormindo(l) && w.sim.corpo_dormindo(p),
        "os dois dormem"
    );
    let x = w.sim.body_center_of_mass(l).expect("leve").x;
    ventania(&mut w, l, 0, 0.0);
    for _ in 0..60 {
        w.step();
    }
    assert!(w.sim.corpo_dormindo(p), "a pedra segue dormindo");
    assert!(
        w.sim.body_center_of_mass(l).expect("leve").x > x + 0.01,
        "o leve anda com o vento"
    );
}

fn motores() -> Vec<Motor> {
    let mut v = vec![Motor::Cpu];
    if sim_core::gpu::enable_shared(true).is_ok() {
        v.push(Motor::Gpu);
    }
    v
}

/// Solta `n` partículas de `raio` a `v` m/s para baixo, encostadas umas nas outras, logo acima do telhado, a partir de
/// `canto` (contado do meio dele).
fn cair(w: &mut World, material: &str, raio: f32, v: f32, n: u32, canto: (f32, f32)) {
    let c = corpo(w, "alvo");
    let topo = |w: &World, x: Vec3| {
        let p = &w.sim.particles;
        (w.sim
            .body_particles(c)
            .into_iter()
            .map(|i| p.pos[i as usize]))
        .filter(|q| (*q - x).with_y(0.0).length() < 0.1 + raio)
        .map(|q| q.y)
        .fold(0.0, f32::max)
    };
    let material = w.materiais.id(material);
    let phase = w.sim.materials.get(material).default_phase;
    let meio = w.sim.body_center_of_mass(c).expect("corpo");
    for k in 0..n {
        let (a, b) = ((k % 8) as f32, (k / 8 % 8) as f32);
        let x = meio + Vec3::new(canto.0 + 2.0 * raio * a, 0.0, canto.1 + 2.0 * raio * b);
        let y = topo(w, x) + 0.05 + raio * (1.1 + 2.0 * (k / 64) as f32);
        w.sim.spawn_particle(sim_core::ParticleDesc {
            pos: x.with_y(y),
            vel: Vec3::NEG_Y * v,
            radius: raio,
            material,
            phase,
            moisture: if phase == sim_core::Phase::Liquid {
                1.0
            } else {
                0.0
            },
            ..Default::default()
        });
    }
}

/// A chuva molha a casa sem a acordar; a pedra e a enxurrada a acordam. Pela velocidade só, uma gota já a acordava, e
/// chovendo ela nunca dormia.
#[test]
fn chuva_molha_a_casa_que_dorme_e_pedra_a_acorda() {
    for motor in motores() {
        let mut c = cena(vec![casa("alvo", Vec3::ZERO)]);
        c.sim.thermal = true;
        let nova = || {
            let mut w = mundo(c.clone(), WorldOptions::default());
            w.sim.definir_motor(motor);
            for _ in 0..10 {
                w.step();
            }
            assert!(
                w.sim.corpo_dormindo(corpo(&w, "alvo")),
                "{motor:?}: partida"
            );
            w
        };
        let agua = |w: &World| {
            let (p, m) = (&w.sim.particles, &w.sim.materials);
            (w.sim
                .body_particles(corpo(w, "alvo"))
                .into_iter()
                .map(|i| i as usize))
            .filter(|&i| p.inv_mass[i] > 0.0 && m.get(p.material[i]).water_absorption > 0.0)
            .map(|i| p.moisture[i] / p.inv_mass[i])
            .sum::<f32>()
        };
        let mut w = nova();
        let seca = agua(&w);
        let mut acordou = 0;
        for passo in 0..240 {
            // umas 8 gotas por segundo numa casa de 9 m²: um temporal
            if passo % 7 == 0 {
                let k = passo / 7;
                let em = |k: u32| (k % 11) as f32 * 0.25 - 1.25;
                cair(
                    &mut w,
                    "agua",
                    0.05,
                    10.5,
                    1,
                    (em(k * 3), em(k * 7 + k / 11)),
                );
            }
            w.step();
            acordou += u32::from(!w.sim.corpo_dormindo(corpo(&w, "alvo")));
        }
        let molhada = agua(&w);
        println!(
            "{motor:?}: chuva acorda {acordou} de 240 passos, água na casa {seca:.4} -> {molhada:.4} kg"
        );
        assert_eq!(acordou, 0, "{motor:?}: a chuva acordou a casa");
        assert!(molhada > seca + 0.001, "{motor:?}: não molhou");
        for (nome, material, raio, v, n) in [
            ("pedra pequena", "pedra", 0.05, 10.0, 1),
            ("pedra média", "pedra", 0.1, 6.0, 1),
            ("enxurrada", "agua", 0.05, 8.0, 256),
        ] {
            let mut w = nova();
            cair(&mut w, material, raio, v, n, (0.4, 0.3));
            let em = (1..=30).find(|_| {
                w.step();
                !w.sim.corpo_dormindo(corpo(&w, "alvo"))
            });
            println!("{motor:?}: {nome} acorda no passo {em:?}");
            assert!(em.is_some(), "{motor:?}: {nome} não acordou a casa");
        }
    }
}

/// Amarras (ligações entre a lona e a madeira) no começo e depois de 6 s de vento.
fn amarras(vento: f32, dt: f32) -> (usize, usize) {
    let mut c = cena(vec![gerador(
        "alvo",
        "construcao",
        &[("montagem", "tenda".into()), ("material", "pinho".into())],
    )]);
    c.sim.dt = dt;
    c.sim.substeps = 8;
    c.ambiente.vento.velocidade = vento;
    c.ambiente.vento.rajada = 0.5 * vento;
    let mut w = mundo(c, WorldOptions::default());
    let quem = corpo(&w, "alvo");
    let conta = |w: &World| {
        let p = &w.sim.particles;
        (w.sim.constraints.distance.iter())
            .filter(|d| !d.broken && p.body[d.a as usize] == quem)
            .filter(|d| p.material[d.a as usize] != p.material[d.b as usize])
            .count()
    };
    let antes = conta(&w);
    w.step_n((6.0 / dt) as u32);
    (antes, conta(&w))
}

#[test]
fn tenda_aguenta_a_brisa_e_o_vento_forte_a_derruba() {
    for dt in [1.0 / 60.0, 0.033] {
        let (antes, depois) = amarras(2.5, dt);
        println!(
            "brisa, passo de {:.1} ms: {depois} de {antes} amarras",
            dt * 1000.0
        );
        assert!(antes >= 24 && depois == antes, "{depois} de {antes}");
    }
    let (antes, depois) = amarras(25.0, 1.0 / 60.0);
    println!("vento de 25 m/s: {depois} de {antes} amarras");
    assert!(depois < antes / 2);
}
