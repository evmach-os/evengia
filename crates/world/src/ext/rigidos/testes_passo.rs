//! Os pés no mundo: na água rasa quem toca é o pé, não o corpo inteiro.

use super::testes::{agir, chao, encher, heroi, mundo, pos, rodar};
use super::*;
use crate::scene::{EntityKind, PersonagemDef, Scene};
use crate::world::WorldOptions;

fn olhar_e_andar(w: &mut World, anda: bool) {
    let p = [("yaw", -90.0f32), ("pitch", 0.0)]
        .map(|(k, v)| (k.to_string(), Value::from(v)))
        .into_iter()
        .collect();
    agir(w, "olhar", 1.0, glam::Vec2::ZERO, p);
    let v = if anda { 1.0 } else { 0.0 };
    agir(w, "mover", v, glam::Vec2::Y * v, ValueMap::new());
}

/// Formas do herói no fim do passo.
fn formas(w: &World) -> Vec<ColisorMovel> {
    let e = &w
        .extension::<RigidosExtension>()
        .and_then(|r| r.estado.as_ref())
        .expect("estado")
        .entes["heroi"];
    let c = e.corpo.expect("corpo").0;
    w.sim
        .moveis
        .iter()
        .filter(|m| m.chave == c)
        .map(|m| ColisorMovel {
            shape: m.em(w.sim.config.dt),
            centro: m.centro + m.velocidade * w.sim.config.dt,
            ..m.clone()
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Quem {
    Ninguem,
    /// Longe do foco: o corpo inteiro como uma forma só, como era.
    Capsula,
    Pes,
}

const RAIO: f32 = 0.05;

/// O que a travessia fez com a água.
#[derive(Debug)]
struct Rastro {
    /// Parte da faixa do corpo que ficou sem água logo atrás dele.
    seco: f32,
    /// Da maior velocidade de cada gota da faixa, m/s.
    p50: f32,
    p99: f32,
    maior: f32,
    /// Gotas da faixa que passaram de 2 e de 4 m/s, e quantas são.
    acima: [usize; 2],
    de: usize,
    /// Topo da gota que subiu mais, m.
    alto: f32,
    /// Maior distância na horizontal entre uma gota e o lugar de onde saiu, m.
    longe: f32,
    /// Maior velocidade do que tocou a água, m/s.
    toque: f32,
    /// Quanto uma gota passou do que esse toque e a queda da lâmina dão, m/s.
    sobra: f32,
}

/// Atravessa a `v` m/s uma lâmina de uma camada de gotas.
fn atravessar(quem: Quem, v: f32) -> Rastro {
    let mut s: Scene = Scene::new("lamina", Dim::D3);
    (s.sim.dt, s.sim.substeps) = (1.0 / 60.0, 4);
    let mut h = heroi(Vec3::new(-2.5, 0.0, 0.0));
    let EntityKind::Modelo(d) = &mut h.kind else {
        panic!("{h:?}")
    };
    d.personagem.as_mut().expect("personagem").velocidade = v;
    s.entidades = vec![chao(), h];
    let mut o = WorldOptions::default();
    // com o foco longe, a água continua na simulação
    o.lod.politica.active_radius = 5000.0;
    let mut w = World::from_scene(s, o).expect("mundo");
    encher(
        &mut w,
        "agua",
        Vec3::new(-1.45, 0.05, -0.55),
        [30, 1, 12],
        RAIO,
    );
    rodar(&mut w, 120);
    if quem == Quem::Capsula {
        w.entities.get_mut("heroi").expect("herói").tags.clear();
        w.lod_set_focus("longe", Vec3::X * 1000.0);
    }
    let antes = w.sim.particles.pos.clone();
    let topo = antes.iter().map(|p| p.y).fold(0.0, f32::max) + RAIO;
    // o que a lâmina ganha ao cair da própria altura
    let queda = (2.0 * 9.81 * topo).sqrt();
    olhar_e_andar(&mut w, quem != Quem::Ninguem);
    let mut pico = vec![0.0f32; antes.len()];
    let mut r = Rastro {
        seco: 0.0,
        p50: 0.0,
        p99: 0.0,
        maior: 0.0,
        acima: [0; 2],
        de: 0,
        alto: 0.0,
        longe: 0.0,
        toque: 0.0,
        sobra: f32::MIN,
    };
    let (mut seco, mut casas, mut x) = (0, 0, -1.0f32);
    for k in 0..(5.0 / v * 60.0) as usize {
        w.step();
        for f in formas(&w) {
            let Collider::Capsule { a, b, radius } = f.shape else {
                panic!("{f:?}")
            };
            if a.y.min(b.y) - radius < topo {
                r.toque = r.toque.max(f.velocidade_em(a).length());
            }
        }
        let p = &w.sim.particles;
        for i in p.alive().map(|i| i as usize) {
            let u = p.vel[i].length();
            pico[i] = pico[i].max(u);
            r.sobra = r.sobra.max(u - r.toque - queda);
            r.alto = r.alto.max(p.pos[i].y + RAIO);
            r.longe = r.longe.max((p.pos[i] - antes[i]).with_y(0.0).length());
        }
        // 0,3 m atrás do corpo; sem ninguém, as mesmas casas nos mesmos instantes
        let corpo = if quem == Quem::Ninguem {
            -2.5 + v / 60.0 * k as f32
        } else {
            pos(&w, "heroi").x
        };
        while x < 1.0 && corpo > x + 0.3 {
            for z in -5..=5 {
                let c = Vec3::new(x, 0.0, z as f32 * 0.05);
                casas += 1;
                let molhada = p
                    .alive()
                    .any(|i| (p.pos[i as usize] - c).with_y(0.0).length() < 1.5 * RAIO);
                seco += usize::from(!molhada);
            }
            x += 0.05;
        }
    }
    let mut faixa: Vec<f32> = (0..antes.len())
        .filter(|&i| antes[i].z.abs() < 0.3 && antes[i].x.abs() < 1.2)
        .map(|i| pico[i])
        .collect();
    faixa.sort_by(f32::total_cmp);
    assert!(
        faixa.len() > 100 && casas > 400,
        "{} gotas, {casas} casas",
        faixa.len()
    );
    let n = formas(&w).len();
    assert_eq!(n, if quem == Quem::Capsula { 1 } else { 5 });
    r.seco = seco as f32 / casas as f32;
    r.de = faixa.len();
    (r.p50, r.p99) = (faixa[r.de / 2], faixa[r.de * 99 / 100]);
    r.maior = pico.iter().copied().fold(0.0, f32::max);
    r.acima = [2.0, 4.0].map(|u| faixa.iter().filter(|&&p| p > u).count());
    assert!(
        quem == Quem::Ninguem || r.maior > 0.0,
        "a água saiu da simulação"
    );
    println!("{quem:?} a {v} m/s: {r:?}");
    r
}

/// O caminho não seca atrás de quem passa, e a água não sai mais rápida do que a curva do pé, por ritmo, deixou.
#[test]
fn na_lamina_dagua_so_o_pe_toca() {
    let mut erros = Vec::new();
    for (v, limite) in [(1.4, 2.8), (4.0, 2.8), (6.0, 5.5)] {
        let nada = atravessar(Quem::Ninguem, v).seco;
        let inteiro = atravessar(Quem::Capsula, v);
        let p = atravessar(Quem::Pes, v);
        let mut exigir = |ok: bool, o_que: &str| {
            if !ok {
                erros.push(format!("a {v} m/s, {o_que}: {p:?}"));
            }
        };
        exigir(
            p.seco - nada < 0.5 * (inteiro.seco - nada),
            "abre caminho seco",
        );
        exigir(p.p99 <= limite, "gota rápida demais");
        exigir(
            v < 2.0 || p.p99 < inteiro.p99,
            "gota mais rápida do que com o corpo inteiro",
        );
    }
    assert!(erros.is_empty(), "{}", erros.join("\n"));
}

/// O que ainda falta. Os limites saem do que o pé pode dar à água, e não do que o solver faz: empurrada, ela não sai
/// mais rápida do que quem a toca, fora o que ganha caindo da própria altura, e o respingo fica a menos de uma passada.
/// Hoje, andando a 1,4 m/s, há gota a 2,7 m/s e a 2,1 m do lugar; a 6 m/s, uma passa 0,8 m/s do que o pé dá.
#[test]
#[ignore = "limites ainda não alcançados"]
fn a_agua_nao_passa_do_que_o_pe_da() {
    let mut erros = Vec::new();
    for v in [1.4, 4.0, 6.0] {
        let p = atravessar(Quem::Pes, v);
        let m = Medidas::de(PersonagemDef::default().altura);
        let mut exigir = |ok: bool, o_que: &str| {
            if !ok {
                erros.push(format!("a {v} m/s, {o_que}: {p:?}"));
            }
        };
        exigir(p.sobra <= 0.0, "gota mais rápida do que o pé dá");
        exigir(p.longe <= m.passada(v), "gota longe");
        if v < 2.0 {
            // andando, a água só cede e fecha
            exigir(p.p99 <= v, "gota mais rápida do que quem anda");
            exigir(p.alto <= 0.07 * m.altura + 2.0 * RAIO, "gota acima do pé");
        }
    }
    assert!(erros.is_empty(), "{}", erros.join("\n"));
}

/// Pés, canelas e o tronco do joelho para cima; morto, uma forma só.
#[test]
fn formas_do_joelho_para_baixo_sao_os_pes() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::ZERO)]);
    rodar(&mut w, 30);
    let v = formas(&w);
    assert_eq!(v.len(), 5);
    let baixo = |c: &ColisorMovel| match c.shape {
        Collider::Capsule { a, b, radius } => a.y.min(b.y) - radius,
        _ => panic!("{c:?}"),
    };
    assert!((baixo(&v[0]) - 0.28 * 1.8).abs() < 0.03, "{}", baixo(&v[0]));
    assert!(v[1..].iter().all(|c| baixo(c).abs() < 0.03));
    w.entities.get_mut("heroi").expect("herói").vivo = false;
    // as formas são publicadas no começo do passo seguinte
    rodar(&mut w, 2);
    let v = formas(&w);
    assert_eq!(v.len(), 1);
    assert!(baixo(&v[0]) < 0.03);
}

/// A pisada avisa uma vez por pé, no lugar em que o pé está, e parado não há nenhuma.
#[test]
fn a_pisada_e_do_instante_e_do_lugar_do_pe() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::ZERO)]);
    assert!(
        rodar(&mut w, 60)
            .iter()
            .all(|e| e.tipo != "personagem.pisou" || e.passo < 30)
    );
    olhar_e_andar(&mut w, true);
    let mut n = 0;
    for _ in 0..120 {
        let ev = w.step().to_vec();
        for e in ev.iter().filter(|e| e.tipo == "personagem.pisou") {
            n += 1;
            let p = e.dados.get("pos").and_then(Value::as_vec3).expect("pos");
            let perto = formas(&w)[1..]
                .iter()
                .map(|f| match f.shape {
                    Collider::Capsule { a, b, radius } => {
                        let u = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                        p.distance(a.lerp(b, u)) - radius
                    }
                    _ => f32::MAX,
                })
                .fold(f32::MAX, f32::min);
            assert!(perto < 0.02, "pisada a {perto} m do pé");
        }
    }
    // 8 m a 1,1 m cada
    assert!((5..=10).contains(&n), "{n} pisadas");
}

/// Salvo no meio de uma passada na água, segue igual.
#[test]
fn salvo_no_meio_da_passada_na_agua_segue_igual() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::new(-2.0, 0.0, 0.0))]);
    encher(
        &mut w,
        "agua",
        Vec3::new(-1.0, 0.05, -0.5),
        [20, 1, 10],
        0.05,
    );
    rodar(&mut w, 60);
    olhar_e_andar(&mut w, true);
    rodar(&mut w, 37);
    let s = w.snapshot("meio").expect("snapshot");
    rodar(&mut w, 40);
    let (a, pa) = (pos(&w, "heroi"), w.sim.particles.pos.clone());
    w.restore(&s).expect("restaurar");
    rodar(&mut w, 40);
    assert_eq!(a, pos(&w, "heroi"));
    assert_eq!(pa, w.sim.particles.pos);
}

/// Quem sai da lama deixa uma pegada por pisada, no lugar dela, sempre do mesmo tamanho.
#[test]
fn a_pegada_sai_da_pisada() {
    let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::new(-2.0, 0.0, 0.0))]);
    encher(
        &mut w,
        "lama",
        Vec3::new(-1.5, 0.05, -0.5),
        [16, 1, 10],
        0.05,
    );
    rodar(&mut w, 60);
    olhar_e_andar(&mut w, true);
    let mut lados = Vec::new();
    for _ in 0..150 {
        let ev = w.step().to_vec();
        for r in ev.iter().filter(|e| e.tipo == "superficie.rastro") {
            assert_eq!(r.dados["tipo"].as_str(), Some("pegada"));
            let onde = r.dados["pos"].as_vec3().expect("pos");
            assert!(
                ev.iter().any(|e| e.tipo == "personagem.pisou"
                    && e.dados["pos"].as_vec3().is_some_and(|p| p == onde)),
                "pegada sem pisada em {onde}"
            );
            assert_eq!(r.dados["raio"], Value::from(0.055f32));
            assert_eq!(r.dados["comprimento"], Value::from(0.28f32));
            lados.push(r.dados["parte"].as_str().expect("lado").to_string());
        }
    }
    assert!(lados.len() >= 3, "{lados:?}");
    assert!(lados.windows(2).all(|p| p[0] != p[1]), "{lados:?}");
}

/// Terreno plano de terra, no lugar do piso de pedra.
fn no_campo(entidades: Vec<crate::scene::SceneEntity>) -> World {
    let mut w = mundo(Dim::D3, entidades);
    let terra = w.materiais.id("terra");
    w.sim.colliders.push(sim_core::StaticCollider {
        shape: Collider::Heightfield(sim_core::Heightfield {
            origin: Vec3::new(-40.0, 0.0, -40.0),
            cell: 1.0,
            nx: 81,
            nz: 81,
            heights: vec![0.0; 81 * 81],
        }),
        material: terra,
    });
    w
}

/// Quem anda deixa o chão marcado no rumo dele, o rastro vai no save, e onde ninguém passou não há bloco.
#[test]
fn quem_anda_deixa_rastro_na_memoria() {
    use crate::ext::memoria::{DEITADO, MemoriaExtension, PISOTEIO};
    let memoria = |w: &World| {
        w.extension::<MemoriaExtension>()
            .expect("memória")
            .memoria()
            .clone()
    };
    let mut w = no_campo(vec![heroi(Vec3::ZERO)]);
    olhar_e_andar(&mut w, true);
    rodar(&mut w, 120);
    let (m, fim) = (memoria(&w), pos(&w, "heroi"));
    assert!(fim.x > 1.5, "andou até {}", fim.x);
    let perto = |camada: &str| {
        (-3..=3)
            .flat_map(|a| (-3..=3).map(move |b| glam::Vec2::new(a as f32, b as f32) * 0.12))
            .filter_map(|d| m.em(glam::Vec2::new(fim.x * 0.5, 0.0) + d, camada))
            .max_by(|a, b| a.quanto().total_cmp(&b.quanto()))
            .expect("camada")
    };
    assert!(
        perto(DEITADO).rumo().x > 0.25,
        "deitado no rumo de quem passou: {:?}",
        perto(DEITADO)
    );
    assert!(!m.vazia() && m.blocos().len() < 12);
    assert!(
        w.memoria_em(glam::Vec2::new(30.0, 30.0), PISOTEIO)
            .is_some_and(|v| v.quanto() == 0.0)
    );
    // o save guarda o rastro, e dali o mundo segue igual
    let s = w.snapshot("memoria").expect("snapshot");
    rodar(&mut w, 60);
    let depois = memoria(&w);
    w.restore(&s).expect("restaurar");
    assert_eq!(memoria(&w), m);
    rodar(&mut w, 60);
    assert_eq!(memoria(&w), depois);
}

/// O que fica deitado contra onde as solas passaram, em voltas, freadas, corrida e agachado.
#[test]
fn so_deita_a_grama_onde_a_sola_passou() {
    use crate::ext::memoria::{CELULA, DEITADO, MemoriaExtension};
    use glam::Vec2;
    let manda = |w: &mut World, yaw: f32, anda: f32, extra: Option<&str>| {
        let p = [("yaw", yaw), ("pitch", 0.0)].map(|(k, v)| (k.to_string(), Value::from(v)));
        agir(w, "olhar", 1.0, Vec2::ZERO, p.into_iter().collect());
        agir(w, "mover", anda, Vec2::Y * anda, ValueMap::new());
        for acao in ["correr", "agachar"] {
            let v = f32::from(u8::from(extra == Some(acao)));
            agir(w, acao, v, Vec2::ZERO, ValueMap::new());
        }
    };
    // (nome, patas, o que faz em cada passo: rumo, andar, botão)
    type Roteiro = fn(u32) -> (f32, f32, Option<&'static str>);
    let casos: [(&str, f32, Roteiro); 8] = [
        ("reta", 0.0, |_| (-90.0, 1.0, None)),
        ("volta no lugar", 0.0, |k| {
            (-90.0 + (k as f32 * 3.0).min(180.0), 0.0, None)
        }),
        ("ida e volta", 0.0, |k| {
            (if k < 60 { -90.0 } else { 90.0 }, 1.0, None)
        }),
        ("curva fechada", 0.0, |k| {
            (-90.0 + k as f32 * 3.0, 1.0, None)
        }),
        ("parada brusca", 0.0, |k| {
            (-90.0, if k < 60 { 1.0 } else { 0.0 }, None)
        }),
        ("corrida com volta", 0.0, |k| {
            (if k < 60 { -90.0 } else { 90.0 }, 1.0, Some("correr"))
        }),
        ("agachado com volta", 0.0, |k| {
            (if k < 60 { -90.0 } else { 90.0 }, 1.0, Some("agachar"))
        }),
        ("quatro patas", 0.45, |k| {
            (if k < 60 { -90.0 } else { 90.0 }, 1.0, None)
        }),
    ];
    let mut erros = Vec::new();
    let mut total = (0, 0);
    for (nome, patas, roteiro) in casos {
        let mut h = heroi(Vec3::ZERO);
        if let crate::scene::EntityKind::Modelo(m) = &mut h.kind
            && let Some(p) = &mut m.personagem
        {
            p.gira_ao_andar = nome != "volta no lugar";
            p.pes = Some(crate::scene::PesDef {
                patas,
                ..Default::default()
            });
        }
        let mut w = no_campo(vec![h]);
        rodar(&mut w, 30);
        // o segmento de cada sola em cada passo, com o de antes: a área varrida
        let mut solas: Vec<[Vec2; 2]> = Vec::new();
        let mut varridas: Vec<(Vec2, Vec2)> = Vec::new();
        let mut raio = 0.0f32;
        let mut mapa_no_fim = None;
        // as formas são as do começo do passo: um passo a mais mostra onde os pés terminaram
        for k in 0..151 {
            if k == 150 {
                mapa_no_fim = w
                    .extension::<MemoriaExtension>()
                    .map(|m| m.memoria().clone());
            }
            let (yaw, anda, extra) = roteiro(k);
            manda(&mut w, yaw, anda, extra);
            w.step();
            let agora: Vec<[Vec2; 2]> = formas(&w)[1..]
                .iter()
                .step_by(2)
                .filter_map(|f| match f.shape {
                    Collider::Capsule { a, b, radius } => {
                        raio = radius;
                        Some([Vec2::new(a.x, a.z), Vec2::new(b.x, b.z)])
                    }
                    _ => None,
                })
                .collect();
            for (a, b) in solas.iter().zip(&agora) {
                for u in 0..=8 {
                    let u = u as f32 / 8.0;
                    varridas.push((a[0].lerp(b[0], u), a[1].lerp(b[1], u)));
                }
            }
            solas = agora;
        }
        let longe = |p: Vec2| {
            (varridas.iter())
                .map(|(a, b)| {
                    let t = ((p - *a).dot(*b - *a) / (*b - *a).length_squared().max(1e-9))
                        .clamp(0.0, 1.0);
                    p.distance(a.lerp(*b, t)) - raio
                })
                .fold(f32::MAX, f32::min)
        };
        let memoria = mapa_no_fim.expect("memória");
        let (mut marcadas, mut perto, mut pior) = (0, 0, 0.0f32);
        let mut mapa = String::new();
        let n = (6.0 / CELULA) as i32;
        for z in -n / 2..n / 2 {
            for x in -n / 2..n {
                let p = (Vec2::new(x as f32, z as f32) + 0.5) * CELULA;
                let d = longe(p);
                let q = memoria.em(p, DEITADO).expect("camada").quanto();
                // a sola toca a célula, ou passa a meia célula dela
                perto += i32::from(d < CELULA * 0.5);
                if q > 0.1 {
                    marcadas += 1;
                    pior = pior.max(d);
                }
                mapa.push(match (d < 0.0, q > 0.1) {
                    (true, _) => '#',
                    (_, true) if d > 0.15 => 'X',
                    (_, true) => '+',
                    _ => '.',
                });
            }
            mapa.push('\n');
        }
        let vezes = marcadas as f32 / perto.max(1) as f32;
        println!(
            "{nome}: {marcadas} marcadas, {perto} varridas ({vezes:.2} vez), a mais longe a {:.1} cm\n{mapa}",
            pior * 100.0
        );
        total = (total.0 + marcadas, total.1 + perto);
        if pior > 0.15 {
            erros.push(format!("{nome}: {:.1} cm", pior * 100.0));
        }
    }
    // na soma: numa faixa só, a sola mais estreita que a célula ocupa duas ou quatro fileiras conforme cai na grade
    let vezes = total.0 as f32 / total.1 as f32;
    println!("na soma, {vezes:.2} vez a área das solas");
    assert!(vezes < 1.3, "{vezes}");
    assert!(erros.is_empty(), "{}", erros.join("\n"));
}
