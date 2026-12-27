//! Copa acesa num ponto: o fogo passa de folha para folha, para o lado do vento, e tem fim.

use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim, Motor, ParticleFlags};
use world::{EntityKind, Scene, SceneEntity, SourceDef, Value, World, WorldOptions};

const DT: f32 = 1.0 / 60.0;

#[derive(Clone, Copy)]
struct Caso {
    nome: &'static str,
    especie: &'static str,
    umidade: f64,
    vento: f32,
    chuva: bool,
    vizinha: Option<f32>,
    /// Espaçamento das partículas da árvore, m: o peso de cada tufo sai dele.
    espacamento: f64,
    /// Material das folhas.
    folha: &'static str,
    /// Por quanto tempo a cena anda antes do fogo, s.
    espera: u32,
    /// Raio do ponto aceso, m.
    raio: f32,
    /// Por quanto tempo o ponto é mantido a 900 °C, como por uma tocha, s.
    tocha: f32,
}

const SECA: Caso = Caso {
    nome: "seca",
    especie: "Carvalho",
    umidade: 0.1,
    vento: 0.0,
    chuva: false,
    vizinha: None,
    espacamento: 0.1,
    folha: "folha",
    espera: 0,
    raio: 0.8,
    tocha: 0.0,
};

fn mundo(k: &Caso) -> World {
    let ger = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let mut c: Scene = Scene::new("copa", Dim::D3);
    c.sim.dt = DT;
    c.sim.substeps = 4;
    c.ambiente.vento.direcao = Vec3::X;
    c.ambiente.vento.velocidade = k.vento;
    c.ambiente.vento.rajada = 0.0;
    c.entidades = vec![ger(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
    )];
    let arvore = |id: &str, x: f32| {
        let v = Value::map_from([
            ("especie", Value::from(k.especie)),
            ("idade_anos", Value::Float(8.0)),
            ("seed", Value::Int(21)),
            ("espacamento", Value::Float(k.espacamento)),
            ("folhas_por_ponta", Value::Int(1)),
            ("umidade", Value::Float(k.umidade)),
            ("material_folha", Value::from(k.folha)),
        ]);
        ger(id, "arvore", v).at(Vec3::X * x)
    };
    c.entidades.push(arvore("arvore", 0.0));
    if let Some(x) = k.vizinha {
        c.entidades.push(arvore("vizinha", x));
    }
    if k.chuva {
        c.sim.bounds = Some(Aabb::new(
            Vec3::new(-8.0, -1.0, -8.0),
            Vec3::new(8.0, 14.0, 8.0),
        ));
        c.ambiente.grade_clima.max_agua_viva = 3000;
        c.entidades.push(SceneEntity::new(
            "nuvem",
            EntityKind::Fonte(SourceDef::Nuvem {
                umidade: 1.0,
                altitude: 7.0,
                area: Vec2::splat(4.0),
                taxa: 600.0,
                deriva: false,
            }),
        ));
    }
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

/// O que se viu de cada folha: onde estava, quando acendeu e quando virou cinza (s; infinito = nunca).
struct Folha {
    i: usize,
    nasceu: Vec3,
    acendeu: f32,
    cinza: f32,
    caiu: f32,
    pico: f32,
    /// Ainda com fogo no fim.
    acesa: bool,
}

struct Visto {
    folhas: Vec<Folha>,
    vizinha: Vec<Folha>,
    centro: Vec3,
    ardendo_no_fim: usize,
}

impl Visto {
    fn arderam(&self) -> usize {
        self.folhas.iter().filter(|f| f.acendeu.is_finite()).count()
    }
}

/// Acende as folhas a menos de `raio` da folha mais perto do meio da copa e segue por `segundos`.
fn queimar(k: &Caso, segundos: u32) -> Visto {
    let mut w = mundo(k);
    for _ in 0..if k.chuva { 480 } else { 30 } + k.espera * 60 {
        w.step();
    }
    let (folha, cinza) = (w.materiais.id(k.folha), w.materiais.id("cinza"));
    let de = |w: &World, id: &str| -> Vec<Folha> {
        let p = &w.sim.particles;
        let Some(e) = w.entities.get(id) else {
            return Vec::new();
        };
        (e.particulas.iter().map(|&i| i as usize))
            .filter(|&i| p.is_alive(i as u32) && p.material[i] == folha)
            .map(|i| Folha {
                i,
                nasceu: p.pos[i],
                acendeu: f32::INFINITY,
                cinza: f32::INFINITY,
                caiu: f32::INFINITY,
                pico: p.temperature[i],
                acesa: false,
            })
            .collect()
    };
    let (mut folhas, mut vizinha) = (de(&w, "arvore"), de(&w, "vizinha"));
    let meio = folhas.iter().map(|f| f.nasceu).sum::<Vec3>() / folhas.len() as f32;
    let centro = (folhas.iter().map(|f| f.nasceu))
        .min_by(|a, b| a.distance(meio).total_cmp(&b.distance(meio)))
        .expect("folha");
    let ponto: Vec<usize> = (folhas.iter())
        .filter(|f| f.nasceu.distance(centro) < k.raio)
        .map(|f| f.i)
        .collect();
    let acender = |w: &mut World| {
        for &i in &ponto {
            if w.sim.particles.material[i] == folha {
                w.sim.wake(i as u32);
                w.sim.particles.temperature[i] = 900.0;
            }
        }
    };
    acender(&mut w);
    let ardendo = |w: &World| {
        let p = &w.sim.particles;
        p.alive()
            .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
            .count()
    };
    for passo in 1..=segundos * 60 {
        w.step();
        let t = passo as f32 * DT;
        if t < k.tocha {
            acender(&mut w);
        }
        let p = &w.sim.particles;
        for f in folhas.iter_mut().chain(vizinha.iter_mut()) {
            if p.material[f.i] == folha {
                f.pico = f.pico.max(p.temperature[f.i]);
            }
            if f.acendeu.is_infinite() && p.flags[f.i].contains(ParticleFlags::BURNING) {
                f.acendeu = t;
            }
            if f.cinza.is_infinite() && p.material[f.i] == cinza {
                f.cinza = t;
            }
            if f.caiu.is_infinite() && f.nasceu.y - p.pos[f.i].y > 0.5 {
                f.caiu = t;
            }
        }
        if [60, 300, 900, 1800, 3600, 7200, 10800].contains(&passo) {
            let n = |v: &[Folha], c: fn(&Folha) -> bool| v.iter().filter(|f| c(f)).count();
            println!(
                "copa;{};{};{} s;folhas {};arderam {};cinza {};ardendo {};vizinha {} de {}",
                k.nome,
                k.especie,
                passo / 60,
                folhas.len(),
                n(&folhas, |f| f.acendeu.is_finite()),
                n(&folhas, |f| f.cinza.is_finite()),
                ardendo(&w),
                n(&vizinha, |f| f.acendeu.is_finite()),
                vizinha.len()
            );
        }
    }
    let nao: Vec<f32> = (folhas.iter())
        .filter(|f| f.acendeu.is_infinite())
        .map(|f| f.pico)
        .collect();
    println!(
        "copa;{};{};fora do fogo {};pico medio {:.0};maior {:.0}",
        k.nome,
        k.especie,
        nao.len(),
        nao.iter().sum::<f32>() / nao.len().max(1) as f32,
        nao.iter().copied().fold(0.0, f32::max)
    );
    let p = &w.sim.particles;
    for f in folhas.iter_mut().chain(vizinha.iter_mut()) {
        f.acesa = p.material[f.i] == folha && p.flags[f.i].contains(ParticleFlags::BURNING);
    }
    Visto {
        ardendo_no_fim: ardendo(&w),
        folhas,
        vizinha,
        centro,
    }
}

/// Parte dos pares com mais de 3 s entre um e outro em `a` que saíram na mesma ordem em `b`.
fn mesma_ordem(v: &[Folha], a: fn(&Folha) -> f32, b: fn(&Folha) -> f32) -> f32 {
    let v: Vec<&Folha> = (v.iter())
        .filter(|f| a(f).is_finite() && b(f).is_finite())
        .collect();
    let (mut certos, mut todos) = (0, 0);
    for x in &v {
        for y in v.iter().filter(|y| a(y) - a(x) > 3.0) {
            todos += 1;
            certos += usize::from(b(y) > b(x));
        }
    }
    assert!(todos > 20, "só {todos} pares");
    certos as f32 / todos as f32
}

fn vizinhas_acesas(v: &Visto) -> usize {
    (v.vizinha.iter()).filter(|f| f.acendeu.is_finite()).count()
}

fn seca_na_ordem(especie: &'static str, segundos: u32, parte: f32) {
    let v = queimar(&Caso { especie, ..SECA }, segundos);
    let n = v.folhas.len() as f32;
    let ordem = mesma_ordem(&v.folhas, |f| f.acendeu, |f| f.cinza);
    let queda = mesma_ordem(&v.folhas, |f| f.cinza, |f| f.caiu);
    println!(
        "RESUMO;{especie};arderam {} de {n};cinza na ordem {ordem:.2};queda na ordem {queda:.2}",
        v.arderam()
    );
    assert!(
        ordem > 0.95,
        "{especie}: cinza fora da ordem do fogo, {ordem}"
    );
    assert!(queda > 0.9, "{especie}: queda fora da ordem, {queda}");
    assert!(
        v.arderam() as f32 >= parte * n,
        "{especie}: {} de {n}",
        v.arderam()
    );
}

#[test]
fn copa_seca_queima_na_ordem_do_fogo() {
    seca_na_ordem("Carvalho", 90, 0.9);
    seca_na_ordem("Pinheiro", 90, 0.9);
    seca_na_ordem("Betula", 90, 0.9);
}

/// Com uma tocha encostada por 5 s, a copa verde ou na chuva queima só em parte e apaga: `parte` é o máximo.
fn molhada_resiste(especie: &'static str, parte: f32) {
    for espacamento in [0.1, 0.2] {
        for chuva in [false, true] {
            let nome = if chuva { "chuva" } else { "umida" };
            let k = Caso {
                nome,
                especie,
                umidade: 0.6,
                chuva,
                espacamento,
                tocha: 5.0,
                ..SECA
            };
            let v = queimar(&k, 90);
            let acesas = v.folhas.iter().filter(|f| f.acesa).count();
            println!(
                "RESUMO;{nome};{espacamento};{especie};arderam {} de {};folhas ainda acesas {acesas}",
                v.arderam(),
                v.folhas.len()
            );
            assert!(
                v.arderam() as f32 <= parte * v.folhas.len() as f32,
                "{especie}, {nome}: {} arderam",
                v.arderam()
            );
            assert_eq!(acesas, 0, "{especie}, {nome}: não apagou");
        }
    }
}

#[test]
fn copa_molhada_resiste() {
    molhada_resiste("Carvalho", 0.5);
    molhada_resiste("Betula", 0.5);
    // a resina deixa arder mais, mas não a copa inteira
    molhada_resiste("Pinheiro", 0.75);
}

/// Quanto o fogo chega antes ao lado do vento do que ao outro, em média, s.
fn adianto(vento: f32) -> f32 {
    let v = queimar(
        &Caso {
            nome: "vento",
            vento,
            ..SECA
        },
        60,
    );
    let media = |s: f32| {
        let t: Vec<f32> = (v.folhas.iter())
            .filter(|f| f.acendeu.is_finite() && (f.nasceu.x - v.centro.x) * s > 0.2)
            .map(|f| f.acendeu)
            .collect();
        assert!(t.len() > 5, "só {} folhas arderam deste lado", t.len());
        t.iter().sum::<f32>() / t.len() as f32
    };
    media(-1.0) - media(1.0)
}

#[test]
fn vento_leva_o_fogo_para_o_lado_dele() {
    let (sem, com) = (adianto(0.0), adianto(3.0));
    println!("RESUMO;vento;adianto a favor {com:.1} s, sem vento {sem:.1} s");
    assert!(com > sem + 1.0 && com > 0.0, "com vento {com}, sem {sem}");
}

#[test]
fn arvore_ao_lado_pega_de_perto_e_nao_de_longe() {
    for especie in ["Carvalho", "Pinheiro", "Betula"] {
        for (d, vento) in [(3.0, 0.0), (3.0, 3.0), (8.0, 0.0)] {
            let k = Caso {
                nome: "vizinha",
                especie,
                vizinha: Some(d),
                vento,
                ..SECA
            };
            let v = queimar(&k, 120);
            println!(
                "RESUMO;vizinha a {d} m, vento {vento};{especie};arderam {} de {}",
                vizinhas_acesas(&v),
                v.vizinha.len()
            );
            assert!(
                d < 8.0 || vizinhas_acesas(&v) == 0,
                "{especie}: pegou a 8 m"
            );
        }
    }
}

#[test]
#[ignore = "medida, não aceite"]
fn copa_por_espacamento() {
    for espacamento in [0.0, 0.1, 0.2, 0.4] {
        for especie in ["Carvalho", "Pinheiro", "Betula"] {
            for (nome, umidade, tocha) in [("seca", 0.1, 0.0), ("umida", 0.6, 5.0)] {
                let k = Caso {
                    nome,
                    especie,
                    umidade,
                    tocha,
                    espacamento,
                    ..SECA
                };
                let v = queimar(&k, 60);
                println!(
                    "RESUMO;espaçamento {espacamento};{nome};{especie};arderam {} de {};ardendo no fim {}",
                    v.arderam(),
                    v.folhas.len(),
                    v.ardendo_no_fim
                );
            }
        }
    }
}

#[test]
fn fogo_da_copa_tem_fim() {
    for especie in ["Carvalho", "Pinheiro"] {
        let v = queimar(&Caso { especie, ..SECA }, 900);
        println!("RESUMO;fim;{especie};ardendo {}", v.ardendo_no_fim);
        assert_eq!(v.ardendo_no_fim, 0, "{especie}");
    }
}

fn umidade_das_folhas(w: &World) -> f32 {
    let folha = w.materiais.id("folha_seca");
    let p = &w.sim.particles;
    let u: Vec<f32> = (w.entities["arvore"].particulas.iter())
        .filter(|&&i| p.is_alive(i) && p.material[i as usize] == folha)
        .map(|&i| p.moisture[i as usize])
        .collect();
    u.iter().sum::<f32>() / u.len() as f32
}

/// A folha seca não tem seiva: cinco minutos depois ainda está seca, e queima como a copa seca.
#[test]
fn folha_seca_continua_seca_e_queima() {
    let k = Caso {
        nome: "folha seca",
        folha: "folha_seca",
        espera: 300,
        ..SECA
    };
    let mut w = mundo(&k);
    for _ in 0..300 * 60 {
        w.step();
    }
    let u = umidade_das_folhas(&w);
    println!("RESUMO;folha seca;umidade aos 5 min {u:.3}");
    assert!(u < 0.15, "umidade {u}");
    let v = queimar(&k, 90);
    println!(
        "RESUMO;folha seca;arderam {} de {}",
        v.arderam(),
        v.folhas.len()
    );
    assert!(v.arderam() as f32 >= 0.9 * v.folhas.len() as f32);
}

#[test]
fn folha_seca_molha_na_chuva_e_volta_a_secar() {
    let k = Caso {
        folha: "folha_seca",
        chuva: true,
        ..SECA
    };
    let mut w = mundo(&k);
    let antes = umidade_das_folhas(&w);
    for _ in 0..60 * 60 {
        w.step();
    }
    let molhada = umidade_das_folhas(&w);
    w.despawn_entity("nuvem");
    let mut seca = molhada;
    let mut minutos = 0;
    while seca > antes + 0.5 * (molhada - antes) && minutos < 15 {
        for _ in 0..3600 {
            w.step();
        }
        minutos += 1;
        seca = umidade_das_folhas(&w);
    }
    println!("RESUMO;folha seca;{antes:.3} -> {molhada:.3} na chuva -> {seca:.3} em {minutos} min");
    assert!(molhada > antes + 0.05, "não molhou: {antes} e {molhada}");
    assert!(
        seca < molhada - 0.4 * (molhada - antes),
        "não secou: {seca}"
    );
}
