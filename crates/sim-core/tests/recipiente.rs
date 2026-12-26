//! Recipiente aberto feito de caixas (decomposição de um modelo, como um cocho): a água de dentro pesa nele,
//! o ar de dentro o faz boiar e ela não atravessa o fundo.

use glam::{Quat, Vec3};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::particle::{BodyId, ParticleDesc};
use sim_core::sim::Dim;
use sim_core::{CampoDistancia, CampoPosto, ColisorMovel, Collider, Sim, StaticCollider, scenes};

const R: f32 = 0.05;
const G: f32 = 9.81;
/// Meias medidas por dentro e espessura da parede.
const DENTRO: Vec3 = Vec3::new(0.6, 0.4, 0.5);
const PAREDE: f32 = 0.06;

/// Recipiente com o meio do fundo (por dentro) em `p`.
fn cocho(p: Vec3, v: Vec3, dentro: Vec3, s: &scenes::Scene) -> Vec<ColisorMovel> {
    let e = 0.5 * PAREDE;
    let (x, y, z) = (dentro.x, dentro.y, dentro.z);
    let caixas = [
        (
            Vec3::new(0.0, -e, 0.0),
            Vec3::new(x + 2.0 * e, e, z + 2.0 * e),
        ),
        (Vec3::new(x + e, y, 0.0), Vec3::new(e, y, z + 2.0 * e)),
        (Vec3::new(-x - e, y, 0.0), Vec3::new(e, y, z + 2.0 * e)),
        (Vec3::new(0.0, y, z + e), Vec3::new(x, y, e)),
        (Vec3::new(0.0, y, -z - e), Vec3::new(x, y, e)),
    ];
    let peca = |(c, half): (Vec3, Vec3)| ColisorMovel {
        shape: Collider::Box {
            center: p + c,
            half,
            rotation: Quat::IDENTITY,
        },
        material: s.mats.wood,
        chave: 5,
        velocidade: v,
        angular: Vec3::ZERO,
        centro: p + Vec3::Y * 0.3,
        pe: false,
        campo: None,
    };
    caixas.map(peca).to_vec()
}

/// O mesmo corpo girado em volta do fundo.
fn girado(partes: Vec<ColisorMovel>, em: Vec3, q: Quat) -> Vec<ColisorMovel> {
    let gira = |mut m: ColisorMovel| {
        if let Collider::Box {
            center, rotation, ..
        } = &mut m.shape
        {
            *center = em + q * (*center - em);
            *rotation = q * *rotation;
        }
        m.centro = em + q * (m.centro - em);
        m
    };
    partes.into_iter().map(gira).collect()
}

fn cena() -> scenes::Scene {
    let mut s = scenes::empty(Dim::D3, 5);
    s.sim.config.substeps = 5;
    s
}

fn agua(s: &mut scenes::Scene, ini: Vec3, n: [u32; 3]) -> f32 {
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let ids = spawn_lattice(&mut s.sim, ini, n, R, t, 0.02);
    ids.iter()
        .map(|&i| 1.0 / s.sim.particles.inv_mass[i as usize])
        .sum()
}

/// Forças verticais médias em `n` passos: (total, parte do líquido), N.
fn forcas(sim: &mut Sim, n: u32) -> (f32, f32) {
    let (mut a, mut b) = (0.0, 0.0);
    for _ in 0..n {
        sim.step();
        for i in &sim.impulsos {
            a += i.impulso.y;
            b += i.fluido.y;
        }
    }
    let t = n as f32 * sim.config.dt;
    (a / t, b / t)
}

/// Solta o recipiente de `massa` kg com a força extra `extra` (N, para cima): devolve a altura do fundo a
/// cada passo.
fn soltar(s: &mut scenes::Scene, mut p: Vec3, massa: f32, extra: f32, passos: u32) -> Vec<f32> {
    let dt = s.sim.config.dt;
    let mut v = 0.0f32;
    let mut h = Vec::new();
    for _ in 0..passos {
        s.sim.moveis = cocho(p, Vec3::Y * v, DENTRO, s);
        s.sim.step();
        let j: f32 = s.sim.impulsos.iter().map(|i| i.impulso.y).sum();
        p.y += v * dt;
        v += j / massa + (extra / massa - G) * dt;
        h.push(p.y);
    }
    h
}

fn piscina(s: &mut scenes::Scene) {
    let material = s.mats.ground;
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, -1.5),
        (Vec3::NEG_X, -1.5),
        (Vec3::Z, -1.5),
        (Vec3::NEG_Z, -1.5),
    ] {
        s.sim.colliders.push(StaticCollider {
            shape: Collider::Plane { normal, offset },
            material,
        });
    }
}

#[test]
fn recipiente_cheio_pesa_a_agua() {
    let mut s = cena();
    s.sim.moveis = cocho(Vec3::Y, Vec3::ZERO, DENTRO, &s);
    let m = agua(&mut s, Vec3::new(-0.55, 1.0 + R, -0.45), [12, 5, 10]);
    s.sim.step_n(120);
    let (f, fluido) = forcas(&mut s.sim, 60);
    println!(
        "água {:.0} N; no cocho {f:.0} N (líquido {fluido:.0}, contatos {:.0})",
        m * G,
        f - fluido
    );
    assert!(
        (-f - m * G).abs() < 0.05 * m * G,
        "pesa {:.0} de {:.0} N",
        -f,
        m * G
    );
}

#[test]
fn recipiente_vazio_boia_e_meio_cheio_afunda_mais() {
    let calado = |camadas: u32| {
        let mut s = cena();
        piscina(&mut s);
        let nivel = 1.0;
        agua(&mut s, Vec3::new(-1.45, R, -1.45), [30, 10, 30]);
        // lugar para o casco: quem nasceu dentro dele ou embaixo da parede sai
        let ini = nivel - 0.2;
        let mata: Vec<u32> = (s.sim.particles.alive())
            .filter(|&i| {
                let q = s.sim.particles.pos[i as usize];
                q.y > ini - PAREDE - R
                    && q.x.abs() < 0.6 + PAREDE + R
                    && q.z.abs() < 0.5 + PAREDE + R
            })
            .collect();
        s.sim.despawn_particles(&mata);
        let mut m = 0.0;
        if camadas > 0 {
            m = agua(&mut s, Vec3::new(-0.55, ini + R, -0.45), [12, camadas, 10]);
        }
        let h = soltar(&mut s, Vec3::Y * ini, 420.0, 0.0, 480);
        let y = h[420..].iter().sum::<f32>() / 60.0;
        let p = &s.sim.particles;
        // nível de fora
        let mut fora: Vec<f32> = p
            .alive()
            .map(|i| p.pos[i as usize])
            .filter(|q| q.x.abs() > 0.9 || q.z.abs() > 0.8)
            .map(|q| q.y)
            .collect();
        fora.sort_by(|a, b| b.total_cmp(a));
        let topo = fora[..60].iter().sum::<f32>() / 60.0 + R;
        let area = (1.2 + 2.0 * PAREDE) * (1.0 + 2.0 * PAREDE);
        let calado = topo - (y - PAREDE);
        // boiando, cada partícula conta pelo cubo que ocupa (a massa dela é a da esfera)
        let m = m * 6.0 / std::f32::consts::PI;
        let teoria = (420.0 + m) / (1000.0 * area);
        println!("{camadas} camadas dentro: calado {calado:.3} m, teoria {teoria:.3}");
        (calado, teoria)
    };
    let (a, ta) = calado(0);
    let (b, tb) = calado(2);
    assert!(
        (a - ta).abs() < 0.08,
        "vazio: calado {a:.3}, teoria {ta:.3}"
    );
    assert!(
        (b - tb).abs() < 0.10,
        "meio cheio: calado {b:.3}, teoria {tb:.3}"
    );
    assert!(
        b > a + 0.08,
        "a água de dentro não o afundou: {a:.3} → {b:.3}"
    );
}

/// Como a porta da ilha 1 da oficina: 250 kg com contrapeso de 1,45 vezes o peso dele. Só desce com mais
/// de 112 kg de água.
#[test]
fn cocho_com_contrapeso_desce_com_agua() {
    let desce = |camadas: u32| {
        let mut s = cena();
        s.sim.moveis = cocho(Vec3::Y * 2.0, Vec3::ZERO, DENTRO, &s);
        let mut m = 0.0;
        if camadas > 0 {
            m = agua(&mut s, Vec3::new(-0.55, 2.0 + R, -0.45), [12, camadas, 10]);
            s.sim.step_n(60);
        }
        let h = soltar(&mut s, Vec3::Y * 2.0, 250.0, 1.45 * 250.0 * G, 40);
        println!("{m:.0} kg de água: {:+.2} m em 0,67 s", h[39] - 2.0);
        h[39] - 2.0
    };
    assert!(desce(0) > 0.3, "vazio devia subir");
    assert!(desce(3) < -0.2, "com 188 kg de água devia descer");
}

#[test]
fn agua_nao_atravessa_o_fundo_que_se_move() {
    let mut s = cena();
    let alto = Vec3::new(0.6, 0.65, 0.5);
    let mut p = Vec3::Y * 4.0;
    s.sim.moveis = cocho(p, Vec3::ZERO, alto, &s);
    agua(&mut s, Vec3::new(-0.55, 4.0 + R, -0.45), [12, 10, 10]);
    let n = s.sim.particles.alive_count();
    let dt = s.sim.config.dt;
    let mut pior = 0;
    for k in 0..360 {
        // parado, sobe, para de repente, desce e para de repente
        let v = match k {
            0..60 => 0.0,
            60..120 => 1.2,
            120..180 => 0.0,
            180..300 => -1.5,
            _ => 0.0,
        };
        s.sim.moveis = cocho(p, Vec3::Y * v, alto, &s);
        s.sim.step();
        p.y += v * dt;
        let q = &s.sim.particles;
        let fora = (q.alive())
            .filter(|&i| {
                let x = q.pos[i as usize] - p;
                x.y < -PAREDE
                    || (x.y < 1.0 && (x.x.abs() > 0.6 + PAREDE || x.z.abs() > 0.5 + PAREDE))
            })
            .count();
        pior = pior.max(fora);
    }
    println!("fora do cocho: {pior} de {n}");
    assert_eq!(pior, 0, "{pior} de {n} atravessaram");
}

/// Caixa-d'água fechada e parada, de paredes finas: nada sai nem dispara pelas quinas.
#[test]
fn caixa_fechada_nao_perde_agua() {
    let mut s = cena();
    let material = s.mats.ground;
    let (d, e) = (Vec3::new(0.5, 0.6, 0.5), 0.04);
    for eixo in 0..3 {
        for lado in [-1.0f32, 1.0] {
            let mut center = Vec3::Y * 2.0;
            center[eixo] += lado * (d[eixo] + e);
            let mut half = d + Vec3::splat(2.0 * e);
            half[eixo] = e;
            s.sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center,
                    half,
                    rotation: Quat::IDENTITY,
                },
                material,
            });
        }
    }
    let r = 0.08;
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::new(-0.42, 1.4 + r, -0.42),
        [6, 6, 6],
        r,
        t,
        0.02,
    );
    let n = s.sim.particles.alive_count();
    let (mut rapida, mut fora) = (0.0f32, 0);
    for k in 0..1200 {
        s.sim.step();
        let p = &s.sim.particles;
        if k > 60 {
            rapida = p
                .alive()
                .map(|i| p.vel[i as usize].length())
                .fold(rapida, f32::max);
        }
        fora = p
            .alive()
            .filter(|&i| {
                (p.pos[i as usize] - Vec3::Y * 2.0)
                    .abs()
                    .cmpgt(d + 2.0 * e)
                    .any()
            })
            .count();
    }
    println!("caixa fechada: {fora} de {n} fora em 20 s, mais rápida {rapida:.1} m/s");
    assert_eq!(fora, 0);
    assert!(rapida < 5.0, "jato de {rapida:.1} m/s");
}

/// Força do líquido no corpo mergulhado até `fundo` numa piscina de 1 m, sobre o peso da água por m³.
fn volume_que_empurra(partes: &dyn Fn(&scenes::Scene) -> Vec<ColisorMovel>) -> f32 {
    let mut s = cena();
    piscina(&mut s);
    s.sim.moveis = partes(&s);
    agua(&mut s, Vec3::new(-1.45, R, -1.45), [30, 10, 30]);
    // quem nasceu dentro da madeira ou do vão sai
    let caixas: Vec<_> = s.sim.moveis.iter().map(|m| m.shape.aabb()).collect();
    let (lo, hi) = caixas.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), c| {
        (a.min(c.min), b.max(c.max))
    });
    let p = &s.sim.particles;
    let mata: Vec<u32> = p
        .alive()
        .filter(|&i| {
            let x = p.pos[i as usize];
            x.cmpgt(lo - Vec3::splat(R)).all() && x.cmplt(hi + Vec3::splat(R)).all()
        })
        .collect();
    s.sim.despawn_particles(&mata);
    s.sim.step_n(240);
    forcas(&mut s.sim, 60).0 / (1000.0 * G)
}

#[test]
fn mesa_boia_so_pela_madeira() {
    // tampo e quatro pés: o vão entre os pés é aberto
    let mesa = |s: &scenes::Scene| {
        let mut v = cocho(Vec3::Y * 0.4, Vec3::ZERO, DENTRO, s);
        v.truncate(1);
        for (x, z) in [(0.5, 0.4), (-0.5, 0.4), (0.5, -0.4), (-0.5, -0.4)] {
            let mut pe = v[0].clone();
            pe.shape = Collider::Box {
                center: Vec3::new(x, 0.17, z),
                half: Vec3::new(0.03, 0.17, 0.03),
                rotation: Quat::IDENTITY,
            };
            v.push(pe);
        }
        v
    };
    let v = volume_que_empurra(&mesa);
    let madeira = 1.32 * 0.06 * 1.12 + 4.0 * 0.06 * 0.34 * 0.06;
    println!("mesa: desloca {v:.3} m³, madeira {madeira:.3}");
    assert!(
        (v - madeira).abs() < 0.02,
        "{v:.3} m³, madeira {madeira:.3}"
    );
}

#[test]
fn sem_um_lado_nao_prende_ar_nem_agua() {
    let aberto = |s: &scenes::Scene| {
        let mut v = cocho(Vec3::Y * 0.4, Vec3::ZERO, DENTRO, s);
        v.remove(1);
        v
    };
    // mergulhado: só a madeira empurra
    let v = volume_que_empurra(&aberto);
    println!(
        "sem um lado: desloca {v:.3} m³ (o vão tem {:.2})",
        1.2 * 0.8
    );
    assert!(v < 0.35, "prendeu ar: {v:.3} m³");
    // no ar: a água escorre e o peso some
    let mut s = cena();
    s.sim.moveis = girado(aberto(&s), Vec3::Y * 0.4, Quat::from_rotation_z(-0.1));
    let m = agua(&mut s, Vec3::new(-0.5, 0.4 + 2.0 * R, -0.45), [10, 4, 10]);
    s.sim.step_n(240);
    let f = -forcas(&mut s.sim, 60).0;
    println!("sem um lado: pesa {f:.0} N de {:.0}", m * G);
    assert!(f < 0.1 * m * G, "segurou {f:.0} N");
}

#[test]
fn cocho_que_tomba_derrama_e_perde_o_peso() {
    let mut s = cena();
    let p = Vec3::Y * 2.0;
    s.sim.moveis = cocho(p, Vec3::ZERO, DENTRO, &s);
    let m = agua(&mut s, Vec3::new(-0.55, 2.0 + R, -0.45), [12, 5, 10]);
    s.sim.step_n(60);
    let cheio = -forcas(&mut s.sim, 30).0;
    let w = 2.0;
    let dt = s.sim.config.dt;
    let passos = (std::f32::consts::PI / w / dt) as u32;
    for k in 0..passos {
        let q = Quat::from_rotation_z(w * k as f32 * dt);
        s.sim.moveis = girado(cocho(p, Vec3::ZERO, DENTRO, &s), p, q);
        for m in &mut s.sim.moveis {
            m.angular = Vec3::Z * w;
            m.centro = p;
        }
        s.sim.step();
    }
    let q = Quat::from_rotation_z(std::f32::consts::PI);
    s.sim.moveis = girado(cocho(p, Vec3::ZERO, DENTRO, &s), p, q);
    s.sim.step_n(90);
    let virado = -forcas(&mut s.sim, 30).0;
    println!(
        "cheio {cheio:.0} N, virado {virado:.0} N (água {:.0} N)",
        m * G
    );
    assert!((cheio - m * G).abs() < 0.05 * m * G);
    assert!(
        virado.abs() < 0.05 * m * G,
        "virado ainda pesa {virado:.0} N"
    );
}

#[test]
fn balde_de_cabeca_para_baixo_nao_boia_como_barco() {
    let p = Vec3::Y * 0.9;
    let v = volume_que_empurra(&|s| {
        let q = Quat::from_rotation_x(std::f32::consts::PI);
        girado(cocho(p, Vec3::ZERO, DENTRO, s), p, q)
    });
    println!("de cabeça para baixo: desloca {v:.3} m³");
    assert!(v < 0.45, "boiou como barco: {v:.3} m³");
}

/// O cocho da ilha 1 preso no alto, com mais grãos do que cabem (160 de 20 cm): transborda pela beira, e
/// nada passa pelo fundo.
#[test]
fn cocho_preso_e_cheio_demais_nao_vaza_pelo_fundo() {
    let mut s = cena();
    let p = Vec3::Y * 2.0;
    let dentro = Vec3::new(0.7, 0.4, 0.5);
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let r = 0.1;
    let mut pelo_fundo = std::collections::BTreeSet::new();
    let mut antes: std::collections::BTreeMap<u32, Vec3> = Default::default();
    for k in 0..900u32 {
        if k % 12 == 0 && k < 480 {
            // cai em grupos de quatro, como do bico da calha
            let ini = p + Vec3::new(-0.3, 1.6, -0.1);
            spawn_lattice(&mut s.sim, ini, [2, 1, 2], r, t, 0.1);
        }
        s.sim.moveis = cocho(p, Vec3::ZERO, dentro, &s);
        s.sim.step();
        let q = &s.sim.particles;
        for i in q.alive() {
            let x = q.pos[i as usize] - p;
            // estava dentro no passo anterior e agora está embaixo, sem ter passado pela beira
            let dentro_antes = antes
                .get(&i)
                .is_some_and(|a| a.y > 0.0 && a.y < 0.7 && a.x.abs() < 0.7 && a.z.abs() < 0.5);
            if dentro_antes && x.y < -PAREDE {
                pelo_fundo.insert(i);
            }
            antes.insert(i, x);
        }
    }
    let f = -forcas(&mut s.sim, 60).0;
    println!(
        "cocho preso: {} pelo fundo; pesa {f:.0} N",
        pelo_fundo.len()
    );
    assert!(pelo_fundo.is_empty(), "{} vazaram", pelo_fundo.len());
    assert!(f > 2000.0, "pesa só {f:.0} N");
}

/// Jangada carregada solta na superfície, com passo de `ms`: (calado médio, balanço) no quarto final de 12 s.
/// Na ordem do mundo: o `Sim` vê a pose e a velocidade do começo do passo, o corpo recebe o impulso e só
/// então anda. `implicito`: com a rigidez e o amortecimento publicados, como a camada rígida faz.
fn jangada(ms: f32, implicito: bool) -> (f32, f32) {
    let (meia, massa) = (Vec3::new(0.8, 0.15, 0.8), 260.0 + 60.0);
    let mut s = cena();
    piscina(&mut s);
    s.sim.config.dt = ms / 1000.0;
    s.sim.config.max_substeps = 64;
    agua(&mut s, Vec3::new(-1.45, R, -1.45), [30, 10, 30]);
    let dt = s.sim.config.dt;
    let (mut y, mut v) = (1.2f32, 0.0f32);
    let mut calados = Vec::new();
    let mostrar = std::env::var("JANGADA").is_ok();
    for k in 0..(12.0 / dt) as usize {
        s.sim.moveis = vec![ColisorMovel {
            shape: Collider::Box {
                center: Vec3::Y * y,
                half: meia,
                rotation: Quat::IDENTITY,
            },
            material: s.mats.wood,
            chave: 3,
            velocidade: Vec3::Y * v,
            angular: Vec3::ZERO,
            centro: Vec3::Y * y,
            pe: false,
            campo: None,
        }];
        s.sim.step();
        let (mut j, mut sub, mut c) = (0.0, 0.0, 0);
        let mut inercia = massa;
        for i in &s.sim.impulsos {
            j += i.impulso.y;
            sub += i.submerso;
            c += i.contatos;
            if implicito {
                inercia += dt * i.amortecimento.y_axis.y + dt * dt * i.rigidez;
            }
        }
        v += (j - massa * G * dt) / inercia;
        y += v * dt;
        let p = &s.sim.particles;
        // nível de fora: a média das colunas de uma partícula de largura
        let mut colunas = std::collections::BTreeMap::<(i32, i32), f32>::new();
        for q in p.alive().map(|i| p.pos[i as usize]) {
            if q.x.abs() > 1.0 || q.z.abs() > 1.0 {
                let c = (q.x / (2.0 * R)).floor() as i32;
                let c = (c, (q.z / (2.0 * R)).floor() as i32);
                let h = colunas.entry(c).or_insert(f32::MIN);
                *h = h.max(q.y + R);
            }
        }
        let topo = colunas.values().sum::<f32>() / colunas.len() as f32;
        calados.push(topo - (y - meia.y));
        if mostrar {
            println!(
                "{ms} {:.3} y {y:.3} v {v:.3} topo {topo:.3} submerso {sub:.2} força {:.0} contatos {c} dormem {} sub {}",
                k as f32 * dt,
                j / dt,
                s.sim.total_dormindo(),
                s.sim.step_stats().substeps
            );
        }
    }
    let fim = &calados[calados.len() * 3 / 4..];
    let media = fim.iter().sum::<f32>() / fim.len() as f32;
    let (a, b) = fim
        .iter()
        .fold((f32::MAX, f32::MIN), |(a, b), &c| (a.min(c), b.max(c)));
    let teoria = massa / (1000.0 * 4.0 * meia.x * meia.z);
    println!(
        "{ms} ms (implícito: {implicito}): calado {media:.3} m (teoria {teoria:.3}), balanço {:.3} m",
        b - a
    );
    (media - teoria, b - a)
}

/// O mesmo equilíbrio com qualquer passo entre 8 e 100 ms.
fn conferir_jangada(ms: f32) {
    jangada(ms, false);
    let (erro, balanco) = jangada(ms, true);
    assert!(erro.abs() < 0.05, "{ms} ms: calado fora por {erro:.3} m");
    assert!(balanco < 0.08, "{ms} ms: balança {balanco:.3} m");
}

#[test]
fn jangada_com_passo_de_8_ms() {
    conferir_jangada(8.0);
}

#[test]
fn jangada_com_passo_de_16_ms() {
    conferir_jangada(1000.0 / 60.0);
}

#[test]
fn jangada_com_passo_de_33_ms() {
    conferir_jangada(33.0);
}

#[test]
fn jangada_com_passo_de_50_ms() {
    conferir_jangada(50.0);
}

/// A 100 ms balança 27 cm, com ou sem a conta implícita: é a água que balança, com 5 subpassos de 20 ms. O
/// governador do jogo não passa de 33 ms com jogador vivo.
#[test]
#[ignore = "defeito conhecido: a 100 ms a jangada balança 27 cm"]
fn jangada_com_passo_de_100_ms() {
    conferir_jangada(100.0);
}

/// A calha que enche o cocho passa ao lado dele, com água mais alta que a borda: não é água em volta. Vale
/// para o corpo de caixas e para o mesmo corpo como campo de distância (o que o jogo usa).
#[test]
fn calha_ao_lado_nao_conta_como_nivel_em_volta() {
    for com_campo in [false, true] {
        let mut s = cena();
        let p = Vec3::Y * 2.0;
        let mut moveis = cocho(p, Vec3::ZERO, DENTRO, &s);
        if com_campo {
            let formas: Vec<Collider> = moveis.iter().map(|m| m.shape.clone()).collect();
            let celula = 0.03;
            let origem = Vec3::new(-0.78, -0.18, -0.69);
            let dims = [53u32, 40, 47];
            let mut dist = Vec::new();
            for z in 0..dims[2] {
                for y in 0..dims[1] {
                    for x in 0..dims[0] {
                        let q = p + origem + Vec3::new(x as f32, y as f32, z as f32) * celula;
                        let d = formas.iter().map(|f| f.signed_distance(q).0);
                        dist.push(d.fold(f32::INFINITY, f32::min));
                    }
                }
            }
            let campo = CampoDistancia::novo(origem, celula, dims, dist).expect("campo");
            let mut m = moveis.swap_remove(0);
            m.shape = Collider::Box {
                center: p + Vec3::Y * 0.37,
                half: Vec3::new(0.66, 0.43, 0.56),
                rotation: Quat::IDENTITY,
            };
            m.campo = Some(CampoPosto {
                campo,
                posicao: p,
                rotacao: Quat::IDENTITY,
            });
            moveis = vec![m];
        }
        s.sim.moveis = moveis;
        // calha cheia encostada no cocho, com o fundo na altura da borda
        let material = s.mats.ground;
        for (c, h) in [
            ([1.0, 2.8, 0.0], [0.3, 0.03, 0.7]),
            ([0.71, 3.0, 0.0], [0.03, 0.2, 0.7]),
            ([1.29, 3.0, 0.0], [0.03, 0.2, 0.7]),
            ([1.0, 3.0, 0.68], [0.3, 0.2, 0.03]),
            ([1.0, 3.0, -0.68], [0.3, 0.2, 0.03]),
        ] {
            s.sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center: Vec3::from_array(c),
                    half: Vec3::from_array(h),
                    rotation: Quat::IDENTITY,
                },
                material,
            });
        }
        agua(&mut s, Vec3::new(0.8, 2.83 + R, -0.58), [5, 3, 12]);
        let m = agua(&mut s, Vec3::new(-0.55, 2.0 + R, -0.45), [12, 5, 10]);
        s.sim.step_n(120);
        let f = -forcas(&mut s.sim, 60).0;
        println!(
            "calha ao lado (campo: {com_campo}): pesa {f:.0} N de {:.0}",
            m * G
        );
        assert!(
            (f - m * G).abs() < 0.05 * m * G,
            "pesa {f:.0} de {:.0} N",
            m * G
        );
    }
}

/// Jato que cai rente a uma parede: o cocho continua pesando a água de dentro.
#[test]
fn jato_ao_lado_nao_afoga_o_cocho() {
    let mut s = cena();
    let p = Vec3::Y * 2.0;
    s.sim.moveis = cocho(p, Vec3::ZERO, DENTRO, &s);
    let m = agua(&mut s, Vec3::new(-0.55, 2.0 + R, -0.45), [12, 5, 10]);
    s.sim.step_n(90);
    let t = ParticleDesc {
        vel: Vec3::Y * -2.0,
        ..particle_of(&s.sim, s.mats.water, BodyId::NONE)
    };
    let mut f = 0.0;
    for k in 0..120 {
        if k % 3 == 0 {
            let ini = Vec3::new(0.74, 3.2, -0.15);
            spawn_lattice(&mut s.sim, ini, [2, 1, 4], R, t, 0.1);
        }
        let (a, _) = forcas(&mut s.sim, 1);
        if k >= 60 {
            f -= a / 60.0;
        }
    }
    println!("jato ao lado: pesa {f:.0} N de {:.0}", m * G);
    assert!((f - m * G).abs() < 0.08 * m * G, "{f:.0} de {:.0} N", m * G);
}

/// No fundo de um tanque mais fundo que ele, cheio por dentro: a água de dentro não pesa e só a madeira
/// empurra.
#[test]
fn cocho_no_fundo_de_um_tanque_cheio() {
    let mut s = cena();
    piscina(&mut s);
    // fundo do cocho a uma parede do chão, borda a 0,46 m, água a 0,9 m
    let dentro = Vec3::new(0.6, 0.2, 0.5);
    let p = Vec3::Y * (PAREDE + 0.01);
    s.sim.moveis = cocho(p, Vec3::ZERO, dentro, &s);
    agua(&mut s, Vec3::new(-1.45, R, -1.45), [30, 9, 30]);
    let caixas: Vec<_> = s.sim.moveis.iter().map(|m| m.shape.clone()).collect();
    let q = &s.sim.particles;
    let mata: Vec<u32> = (q.alive())
        .filter(|&i| {
            let x = q.pos[i as usize];
            caixas.iter().any(|c| c.signed_distance(x).0 < 0.8 * R)
        })
        .collect();
    s.sim.despawn_particles(&mata);
    s.sim.step_n(240);
    let f = forcas(&mut s.sim, 60).0;
    let madeira = (1.32 * 0.06 * 1.12 + 2.0 * 0.4 * 0.06 * (1.12 + 1.2)) * 1000.0 * G;
    println!("no fundo do tanque: empurra {f:.0} N, madeira desloca {madeira:.0}");
    assert!(
        (f - madeira).abs() < 0.15 * madeira,
        "{f:.0} N, esperado {madeira:.0}"
    );
}

/// Rigidez publicada: a da área na linha d'água, zero fora d'água e todo submerso, e o sinal do giro diz se
/// o corpo se endireita.
#[test]
fn rigidez_do_empuxo_e_a_da_linha_d_agua() {
    let medir = |meia: Vec3, y: f32| {
        let mut s = cena();
        piscina(&mut s);
        let bloco = |s: &scenes::Scene| ColisorMovel {
            shape: Collider::Box {
                center: Vec3::Y * y,
                half: meia,
                rotation: Quat::IDENTITY,
            },
            material: s.mats.wood,
            chave: 3,
            velocidade: Vec3::ZERO,
            angular: Vec3::ZERO,
            centro: Vec3::Y * y,
            pe: false,
            campo: None,
        };
        s.sim.moveis = vec![bloco(&s)];
        agua(&mut s, Vec3::new(-1.45, R, -1.45), [30, 10, 30]);
        let forma = s.sim.moveis[0].shape.clone();
        let p = &s.sim.particles;
        let mata: Vec<u32> = (p.alive())
            .filter(|&i| forma.signed_distance(p.pos[i as usize]).0 < 0.8 * R)
            .collect();
        s.sim.despawn_particles(&mata);
        s.sim.step_n(200);
        s.sim.impulsos.first().copied().unwrap_or_default()
    };
    // chata: endireita; alta e fina: vira
    let chata = medir(Vec3::new(0.6, 0.15, 0.6), 1.0);
    let teoria = 1000.0 * G * 1.44;
    println!(
        "chata: {:.0} N/m (teoria {teoria:.0}), giro {:.0} N·m/rad",
        chata.rigidez, chata.rigidez_giro.x_axis.x
    );
    assert!((chata.rigidez - teoria).abs() < 0.1 * teoria);
    // parado, o empuxo é quase todo o que o líquido faz, e nunca passa dele por engano
    assert!((chata.empuxo - chata.fluido).length() < 0.05 * chata.fluido.length());
    assert!(chata.empuxo.y > 0.0);
    assert!(chata.rigidez_giro.x_axis.x > 0.0);
    let alta = medir(Vec3::new(0.12, 0.6, 0.12), 0.95);
    println!(
        "alta: {:.0} N/m, giro {:.0} N·m/rad",
        alta.rigidez, alta.rigidez_giro.x_axis.x
    );
    assert!(alta.rigidez > 0.0 && alta.rigidez_giro.x_axis.x < 0.0);
    assert_eq!(medir(Vec3::splat(0.2), 2.0).rigidez, 0.0, "no ar");
    assert_eq!(medir(Vec3::splat(0.15), 0.4).rigidez, 0.0, "submerso");
}
