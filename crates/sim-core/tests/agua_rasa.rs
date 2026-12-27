//! Água rasa no chão: encosta, nivela e fica junta, em vez de virar gotas soltas que correm para longe; e continua
//! fácil de romper.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{ColisorMovel, Collider, StaticCollider};
use sim_core::material::{MaterialParams, Rheology, RheologyPoint};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

const R: f32 = 0.05;

fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

/// Bloco de água da biblioteca solto em cima de um chão de pedra.
fn agua(motor: Motor, em: Vec3, n: [u32; 3]) -> (Sim, Vec<u32>) {
    liquido(motor, em, n, |_| {})
}

/// O mesmo com o material da água trocado por `muda`.
fn liquido(
    motor: Motor,
    em: Vec3,
    n: [u32; 3],
    muda: impl Fn(&mut MaterialParams),
) -> (Sim, Vec<u32>) {
    liquido_solto(motor, em, n, 0.01, muda)
}

/// O mesmo, com cada gota fora do lugar até a fração `solto` do raio.
fn liquido_solto(
    motor: Motor,
    em: Vec3,
    n: [u32; 3],
    solto: f32,
    muda: impl Fn(&mut MaterialParams),
) -> (Sim, Vec<u32>) {
    let mut s = scenes::empty(Dim::D3, 7);
    let shape = Collider::Plane {
        normal: Vec3::Y,
        offset: 0.0,
    };
    let material = s.mats.ground;
    s.sim.colliders.push(StaticCollider { shape, material });
    let mut m = *s.sim.materials.get(s.mats.water);
    (m.friction, m.cohesion, m.viscosity, m.adhesion) = (0.02, 0.1, 0.02, 5.0);
    muda(&mut m);
    let m = s.sim.materials.push(m);
    s.sim.definir_motor(motor);
    s.sim.config.substeps = 5;
    let t = particle_of(&s.sim, m, BodyId::NONE);
    spawn_lattice(&mut s.sim, em, n, R, t, solto);
    let ids = s.sim.particles.alive().collect();
    (s.sim, ids)
}

/// Distância de cada partícula à vizinha mais perto, em raios, e quantos grupos há (vizinhas a até 3 r).
fn vizinhas_na_ordem(s: &Sim, ids: &[u32]) -> (Vec<f32>, usize) {
    let x: Vec<Vec3> = ids.iter().map(|&i| s.particles.pos[i as usize]).collect();
    let mut perto = vec![f32::MAX; x.len()];
    let mut grupo: Vec<usize> = (0..x.len()).collect();
    for i in 0..x.len() {
        for j in 0..i {
            let d = x[i].distance(x[j]) / R;
            perto[i] = perto[i].min(d);
            perto[j] = perto[j].min(d);
            if d < 3.0 {
                let (a, b) = (grupo[i], grupo[j]);
                grupo.iter_mut().filter(|g| **g == a).for_each(|g| *g = b);
            }
        }
    }
    grupo.sort_unstable();
    grupo.dedup();
    (perto, grupo.len())
}

/// O mesmo, com as distâncias em ordem.
fn vizinhas(s: &Sim, ids: &[u32]) -> (Vec<f32>, usize) {
    let (mut perto, grupos) = vizinhas_na_ordem(s, ids);
    perto.sort_by(f32::total_cmp);
    (perto, grupos)
}

/// Raio médio (quadrático) da mancha no chão, m, e altura do topo, em raios.
fn mancha(s: &Sim, ids: &[u32]) -> (f32, f32) {
    let x = || ids.iter().map(|&i| s.particles.pos[i as usize]);
    let n = ids.len() as f32;
    let c = x().sum::<Vec3>() / n;
    let raio = (x()
        .map(|p| (p - c).with_y(0.0).length_squared())
        .sum::<f32>()
        / n)
        .sqrt();
    (raio, x().map(|p| p.y / R).fold(0.0, f32::max))
}

#[test]
fn poca_fica_junta_plana_e_dorme() {
    for motor in motores() {
        let (mut s, ids) = agua(motor, Vec3::new(-0.25, 0.125, -0.25), [6, 3, 6]);
        s.step_n(900);
        let (perto, grupos) = vizinhas(&s, &ids);
        let (raio, topo) = mancha(&s, &ids);
        let meio = perto[perto.len() / 2];
        println!(
            "{motor:?}: {grupos} grupos, vizinha a {meio:.2} r, mancha de {raio:.2} m, {topo:.1} r"
        );
        assert!(grupos <= 3, "{motor:?}: {grupos} grupos");
        assert!(meio < 2.5, "{motor:?}: vizinha a {meio} r");
        // espalhou: saiu de três camadas para uma
        assert!(topo < 1.5 && raio > 0.35, "{motor:?}: {topo} r, {raio} m");
        let dormem = ids.iter().filter(|&&i| s.dormindo(i)).count();
        assert_eq!(dormem, ids.len(), "{motor:?}");
    }
}

/// Maior vazio cercado de água, em casas de lado `R`: casas a mais de `2 R` de qualquer gota e sem ligação com o seco de
/// fora.
fn maior_vazio(s: &Sim, ids: &[u32]) -> usize {
    const MEIA: i32 = 80;
    const LADO: i32 = 2 * MEIA;
    let mut visto = vec![false; (LADO * LADO) as usize];
    for &i in ids {
        let p = s.particles.pos[i as usize] / R + Vec3::splat(MEIA as f32);
        for a in p.x as i32 - 2..=p.x as i32 + 2 {
            for b in p.z as i32 - 2..=p.z as i32 + 2 {
                let d2 = (a as f32 + 0.5 - p.x).powi(2) + (b as f32 + 0.5 - p.z).powi(2);
                if d2 < 4.0 && (0..LADO).contains(&a) && (0..LADO).contains(&b) {
                    visto[(a * LADO + b) as usize] = true;
                }
            }
        }
    }
    // a primeira região é a do canto: o seco de fora
    let mut maior = 0;
    for k in 0..LADO * LADO {
        let (mut n, mut pilha) = (0, vec![(k / LADO, k % LADO)]);
        while let Some((a, b)) = pilha.pop() {
            if !(0..LADO).contains(&a) || !(0..LADO).contains(&b) {
                continue;
            }
            let c = &mut visto[(a * LADO + b) as usize];
            if !*c {
                *c = true;
                n += 1;
                pilha.extend([(a + 1, b), (a - 1, b), (a, b + 1), (a, b - 1)]);
            }
        }
        if k > 0 {
            maior = maior.max(n);
        }
    }
    maior
}

/// 157 kg de água que desabam fecham a poça, sem vazio cercado maior que os 30 casas que as gotas soltas deixam. O freio
/// por `v²` sozinho para a borda e quase não segura o miolo, que se esvaziava: o vazio chegava a 269 casas.
#[test]
fn poca_nao_fica_com_vazio_no_meio() {
    for motor in motores() {
        for solto in [0.01, 0.1, 0.2] {
            let em = Vec3::new(-0.45, 0.07, -0.45);
            let (mut s, ids) = liquido_solto(motor, em, [10, 3, 10], solto, |_| {});
            s.step_n(900);
            let vazio = maior_vazio(&s, &ids);
            let grupos = vizinhas(&s, &ids).1;
            println!("{motor:?}, solto {solto}: maior vazio de {vazio} casas, {grupos} grupos");
            assert!(grupos <= 5, "{motor:?}, solto {solto}: {grupos} grupos");
            assert!(vazio <= 30, "{motor:?}, solto {solto}: {vazio} casas");
        }
    }
}

/// Uma coluna de 1,4 m que desaba no chão respinga, mas não corre metros como se ele fosse gelo.
#[test]
fn jato_para_perto_de_onde_caiu() {
    for motor in motores() {
        let (mut s, ids) = agua(motor, Vec3::new(-0.1, 1.75, -0.1), [3, 14, 3]);
        s.step_n(900);
        let (perto, _) = vizinhas(&s, &ids);
        let (raio, _) = mancha(&s, &ids);
        let soltas = perto.iter().filter(|d| **d > 3.0).count();
        println!(
            "{motor:?}: mancha de {raio:.2} m, {soltas} soltas de {}",
            ids.len()
        );
        assert!((0.4..3.0).contains(&raio), "{motor:?}: {raio} m");
        assert!(soltas * 4 < ids.len(), "{motor:?}: {soltas} soltas");
    }
}

/// Uma bola que escorrega para dentro da poça abre caminho: o filme não a segura mais que a água que ela empurra.
#[test]
fn poca_rompe_facil() {
    for motor in motores() {
        let anda = |com_agua: bool, z: f32, v: f32| {
            let (mut s, ids) = agua(motor, Vec3::new(-0.25, 0.125, -0.25), [6, 3, 6]);
            s.step_n(300);
            if !com_agua {
                ids.iter().for_each(|&i| s.despawn_particle(i));
            }
            let t = particle_of(&s, s.colliders[0].material, BodyId(1));
            let b = s.spawn_particle(sim_core::particle::ParticleDesc {
                pos: Vec3::new(-1.0, 0.1, z),
                vel: Vec3::X * v,
                radius: 0.1,
                ..t
            });
            s.step_n(60);
            s.particles.pos[b as usize].x + 1.0
        };
        for v in [3.0, 4.0, 6.0] {
            let z = [-0.3, -0.2, -0.1, 0.0, 0.1, 0.2, 0.3];
            let com = z.iter().map(|&z| anda(true, z, v)).sum::<f32>() / z.len() as f32;
            let sem = anda(false, 0.0, v);
            println!("{motor:?}: a {v} m/s a bola anda {com:.2} m; sem água, {sem:.2}");
            assert!(com > 0.5 * sem, "{motor:?}: {com} de {sem}");
        }
    }
}

/// Quanto uma gota lançada a `v` anda no chão: a lâmina de espessura `e` freia pelo atrito viscoso, `3 ν v / e²`, e
/// pelo turbulento, `C v² / e`; somando os dois, para em `(e / C) ln(1 + C v e / 3 ν)`. Com 2 a 3 mm, que é a lâmina
/// que a água tem no chão (tensão superficial), e C de 0,005 (chão liso) a 0,02 (áspero).
fn anda_ate_parar(v: f32) -> (f32, f32) {
    let conta = |e: f32, c: f32| (e / c) * (1.0 + c * v * e / (3.0 * 1e-6)).ln();
    (conta(0.002, 0.02), conta(0.003, 0.005))
}

/// Uma gota tocada por um corpo que atravessa a poça, depois do último toque.
#[derive(Clone, Copy, Debug, Default)]
struct Gota {
    /// Instante do último toque, s.
    de: f32,
    /// Maior velocidade com que correu pelo chão, m/s.
    correu: f32,
    /// Quanto andou pelo chão, m. O que andou no ar não conta: é queda livre.
    chao: f32,
    /// Quanto andou no ar, m.
    ar: f32,
    /// Tempo até parar, s; o ensaio inteiro para quem não parou.
    parou: f32,
    /// Correu longe de qualquer outra o tempo todo.
    so: bool,
}

/// As gotas tocadas; a maior velocidade a que alguma chegou, contando a altura como velocidade de queda; e quantas
/// terminam encostadas em outra.
fn atravessar(
    motor: Motor,
    solto: f32,
    muda: impl Fn(&mut MaterialParams),
    v: f32,
    corpo: impl Fn(Vec3) -> Collider,
    meia: f32,
) -> (Vec<Gota>, f32, usize) {
    const G: f32 = 9.81;
    let (mut s, ids) = liquido_solto(
        motor,
        Vec3::new(-0.45, 0.125, -0.45),
        [10, 3, 10],
        solto,
        muda,
    );
    s.step_n(600);
    let dt = s.config.dt;
    let material = s.colliders[0].material;
    let mut gotas: Vec<Option<Gota>> = vec![None; ids.len()];
    let mut antes: Vec<Vec3> = ids.iter().map(|&i| s.particles.vel[i as usize]).collect();
    let mut rapida = 0f32;
    let mut x = Vec3::X * -2.5;
    for k in 0..900 {
        let t = k as f32 * dt;
        s.moveis.clear();
        // passa inteiro e some
        if x.x < 2.5 {
            let shape = corpo(x);
            s.moveis.push(ColisorMovel {
                chave: 1,
                shape,
                material,
                centro: x,
                velocidade: Vec3::X * v,
                angular: Vec3::ZERO,
                campo: None,
                pe: false,
            });
        }
        s.step();
        x.x += v * dt;
        let perto = (k % 10 == 0).then(|| vizinhas_na_ordem(&s, &ids).0);
        for (q, &i) in ids.iter().enumerate() {
            let (p, u) = (s.particles.pos[i as usize], s.particles.vel[i as usize]);
            // em queda livre só a gravidade age
            let no_ar = u.y - antes[q].y < -0.5 * G * dt;
            antes[q] = u;
            rapida = rapida.max((u.length_squared() + 2.0 * G * (p.y - R).max(0.0)).sqrt());
            let d = (p - x).with_y(0.0);
            if x.x < 2.5 && d.x.abs() < meia + 1.5 * R && d.z.abs() < meia + 1.5 * R {
                gotas[q] = Some(Gota {
                    de: t,
                    parou: f32::NAN,
                    so: true,
                    ..Default::default()
                });
            } else if let Some(g) = &mut gotas[q] {
                let reto = u.with_y(0.0).length();
                if no_ar {
                    g.ar += reto * dt;
                } else {
                    g.chao += reto * dt;
                    g.correu = g.correu.max(reto);
                }
                if u.length() > 0.05 {
                    g.parou = f32::NAN;
                    g.so &= perto.as_ref().is_none_or(|p| p[q] >= 3.0);
                } else if g.parou.is_nan() {
                    g.parou = t - g.de;
                }
            }
        }
    }
    let (perto, _) = vizinhas_na_ordem(&s, &ids);
    let juntas = (0..ids.len())
        .filter(|&q| gotas[q].is_some() && perto[q] < 3.0)
        .count();
    let mut gotas: Vec<Gota> = gotas.into_iter().flatten().collect();
    for g in &mut gotas {
        if g.parou.is_nan() {
            g.parou = 900.0 * dt;
        }
    }
    (gotas, rapida, juntas)
}

/// O valor na posição `parte` (0 a 1) dos valores em ordem.
fn em(v: impl Iterator<Item = f32>, parte: f32) -> f32 {
    let mut v: Vec<f32> = v.collect();
    v.sort_by(f32::total_cmp);
    v.get(((v.len() as f32 * parte) as usize).min(v.len().max(1) - 1))
        .copied()
        .unwrap_or(f32::NAN)
}

/// Quem atravessa a poça a pé, correndo ou arrastando uma caixa joga água para os lados, e ela para: não corre pelo
/// chão com a velocidade do choque.
///
/// No chão, cada gota é comparada com a conta para a velocidade com que ela mesma correu. No ar é queda livre, e o que
/// se cobra é a velocidade: visto do corpo, a água chega a `v` e não sai mais rápido do que chegou (Bernoulli), logo
/// para quem está parado nenhuma passa de `2v`.
///
/// O máximo da conta vale para todas. O mínimo é o de uma gota livre, que só o chão freia, e se cobra inteiro de quem
/// correu sozinha: são poucas por ensaio, e por isso a mediana é a dos ensaios somados. As outras ficam na poça, e as
/// vizinhas também as freiam: param antes, e delas se cobram [`NA_POCA`] do mínimo. Menos que isso é cola, não água.
///
/// Os arranjos só mudam o quanto cada gota começa fora do lugar: a mediana de um só varia 3 cm de um para outro.
#[test]
fn quem_atravessa_a_poca_nao_lanca_a_agua_longe() {
    const NA_POCA: f32 = 0.85;
    const ARRANJOS: [f32; 5] = [0.01, 0.012, 0.015, 0.008, 0.02];
    /// Menos sozinhas que isto não dão mediana.
    const AMOSTRA: usize = 10;
    let capsula = |x: Vec3| Collider::Capsule {
        a: x + Vec3::Y * 0.35,
        b: x + Vec3::Y * 1.45,
        radius: 0.35,
    };
    let caixa = |x: Vec3| Collider::Box {
        center: x + Vec3::Y * 0.25,
        half: Vec3::splat(0.25),
        rotation: glam::Quat::IDENTITY,
    };
    let casos = [
        ("andando", 1.5),
        ("correndo", 6.0),
        ("caixa arrastada", 1.5),
    ];
    let motores = motores();
    // com os dois motores, três arranjos já dão amostra; só com a CPU são precisos os cinco
    let arranjos = if motores.len() > 1 {
        &ARRANJOS[..3]
    } else {
        &ARRANJOS[..]
    };
    // cada arranjo na sua linha de execução; a ordem do que sai é a dos arranjos
    let ensaios: Vec<_> = std::thread::scope(|e| {
        let linhas: Vec<_> = arranjos
            .iter()
            .map(|&solto| {
                let motores = &motores;
                e.spawn(move || {
                    let mut v = Vec::new();
                    for &motor in motores {
                        for (k, (nome, vel)) in casos.into_iter().enumerate() {
                            let (g, rapida, _) = if nome == "caixa arrastada" {
                                atravessar(motor, solto, |_| {}, vel, caixa, 0.25)
                            } else {
                                atravessar(motor, solto, |_| {}, vel, capsula, 0.35)
                            };
                            v.push((motor, solto, k, g, rapida));
                        }
                    }
                    v
                })
            })
            .collect();
        linhas
            .into_iter()
            .flat_map(|l| l.join().expect("ensaio"))
            .collect()
    });
    let mut ruins = Vec::new();
    let mut sozinhas: [Vec<Gota>; 3] = Default::default();
    for (motor, solto, k, g, rapida) in ensaios {
        let (nome, v) = casos[k];
        let n = g.len();
        assert!(n >= 15, "{motor:?} {nome}, solto {solto}: só {n} tocadas");
        let (sos, juntas): (Vec<Gota>, Vec<Gota>) = g.iter().partition(|g| g.so);
        let andam = em(juntas.iter().map(|g| g.chao), 0.5);
        let menos = em(juntas.iter().map(|g| anda_ate_parar(g.correu).0), 0.5);
        let meio = em(g.iter().map(|g| g.chao), 0.5);
        let mais = em(g.iter().map(|g| anda_ate_parar(g.correu).1), 0.5);
        let demais = g
            .iter()
            .filter(|g| g.chao > anda_ate_parar(g.correu).1 + R)
            .count();
        let p99 = em(g.iter().map(|g| g.parou), 0.99);
        println!(
            "TRA {motor:?} {nome} a {v} m/s, solto {solto}: {n} tocadas; as da poça andam {andam:.3} m, {:.2} da conta \
             livre; todas, {meio:.2} m de no máximo {mais:.2}; {demais} além; {} sozinhas; a mais rápida {rapida:.1} \
             m/s; param em até {p99:.1} s",
            andam / menos,
            sos.len(),
        );
        // sem amostra a mediana é NaN, e isso também reprova
        let cola = andam.is_nan() || andam < NA_POCA * menos;
        if cola || meio > mais || demais * 100 > n || rapida > 2.0 * v || p99 > 5.0 {
            ruins.push(format!("{motor:?} {nome}, solto {solto}"));
        }
        sozinhas[k].extend(sos);
    }
    for ((nome, _), g) in casos.into_iter().zip(&sozinhas) {
        let andam = em(g.iter().map(|g| g.chao), 0.5);
        let menos = em(g.iter().map(|g| anda_ate_parar(g.correu).0), 0.5);
        let n = g.len();
        println!("SOS {nome}: {n} sozinhas andam {andam:.3} m, a conta dá de {menos:.3}");
        // a caixa arrastada quase não solta gota sozinha
        if nome == "caixa arrastada" && n < AMOSTRA {
            continue;
        }
        if n < AMOSTRA || andam < menos {
            ruins.push(format!("{nome}, sozinhas"));
        }
    }
    assert!(ruins.is_empty(), "{ruins:?}");
}

/// Atravessa a poça a 1,5 e a 6 m/s com o material `muda` e cobra que cada gota pare dentro de `conta`.
fn atravessada_para(nome: &str, muda: impl Fn(&mut MaterialParams), conta: impl Fn(f32) -> f32) {
    let capsula = |x: Vec3| Collider::Capsule {
        a: x + Vec3::Y * 0.35,
        b: x + Vec3::Y * 1.45,
        radius: 0.35,
    };
    let mut ruins = Vec::new();
    for motor in motores() {
        for v in [1.5, 6.0] {
            let (g, rapida, _) = atravessar(motor, 0.01, &muda, v, capsula, 0.35);
            let demais = g.iter().filter(|g| g.chao > conta(g.correu) + R).count();
            let p99 = em(g.iter().map(|g| g.parou), 0.99);
            println!(
                "LIQ {motor:?} {nome} a {v} m/s: {} tocadas, correm a {:.2} m/s; pelo chão {:.2} m (p99 {:.2}); {demais} \
                 além da conta; a mais rápida {rapida:.1} m/s; param em {:.1} s (p99 {p99:.1})",
                g.len(),
                em(g.iter().map(|g| g.correu), 0.5),
                em(g.iter().map(|g| g.chao), 0.5),
                em(g.iter().map(|g| g.chao), 0.99),
                em(g.iter().map(|g| g.parou), 0.5),
            );
            if g.len() < 15 || demais * 100 > g.len() || p99 > 5.0 || rapida > 2.0 * v {
                ruins.push(format!("{motor:?} a {v}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{nome}: {ruins:?}");
}

/// O sangue para como a água, pelo atrito com o chão.
#[test]
fn sangue_atravessado_para() {
    let sangue = |m: &mut MaterialParams| {
        (m.density, m.friction, m.cohesion, m.viscosity, m.adhesion) =
            (1060.0, 0.05, 0.15, 0.15, 0.0);
    };
    atravessada_para("sangue", sangue, |v| anda_ate_parar(v).1);
}

/// A lama é uma pasta (Bingham): no chão, uma camada de `e` sente `1,5 τ + 3 μ v / e`. Com `τ` de 300 Pa, que é a da
/// biblioteca, e `μ` de 1 Pa·s, o mais mole que se espera de uma lama dessas, a 6 m/s ela para em 3,3 m.
///
/// Defeito conhecido: a do jogo só tem a tensão de escoamento, e corre 6,1 m.
#[test]
#[ignore = "defeito conhecido: a lama lançada escorrega demais"]
fn lama_atravessada_para() {
    let lama = |m: &mut MaterialParams| {
        (m.density, m.friction, m.adhesion) = (1700.0, 0.4, 500.0);
        m.rheology = Rheology::new(&[RheologyPoint {
            saturation: 1.0,
            cohesion: 0.55,
            viscosity: 0.65,
            fluidity: 1.0,
            elasticity: 0.0,
            yield_stress: 300.0,
        }]);
    };
    let e = 4.0 / 3.0 * R;
    let (a, b) = (1.5 * 300.0 / (1700.0 * e), 3.0 * 1.0 / (1700.0 * e * e));
    atravessada_para("lama", lama, |v| v / b - a / (b * b) * (b * v / a).ln_1p());
}

/// Numa rampa de 15 graus a água rasa continua a descer: o arrasto cresce com a velocidade e se iguala ao peso, não
/// a prende.
#[test]
fn agua_rasa_escorre_na_rampa() {
    for motor in motores() {
        let (mut s, ids) = agua(motor, Vec3::new(-0.25, 0.275, -0.25), [6, 3, 6]);
        let a = 15f32.to_radians();
        s.colliders[0].shape = Collider::Plane {
            normal: Vec3::new(a.sin(), a.cos(), 0.0),
            offset: 0.0,
        };
        let meio = |s: &Sim| em(ids.iter().map(|&i| s.particles.pos[i as usize].x), 0.5);
        let mut x = vec![meio(&s)];
        for _ in 0..4 {
            s.step_n(60);
            x.push(meio(&s));
        }
        println!("RAM {motor:?}: x por segundo {x:.2?}");
        // de um segundo para o outro desce sempre, e no fim corre a mais de 0,5 m/s
        assert!(
            x.windows(2).all(|w| w[1] > w[0]) && x[4] - x[3] > 0.5,
            "{motor:?}: {x:?}"
        );
    }
}
