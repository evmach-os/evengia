//! O líquido só empurra o corpo a que está ligado: gotas na borda de um poço seco não seguram uma jangada, e
//! quem flutua de verdade (no meio, no canto, num canal, em dupla) fica na mesma linha, sem o empuxo piscar.

use glam::{Quat, Vec3};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::particle::{BodyId, ParticleDesc};
use sim_core::sim::Dim;
use sim_core::{ColisorMovel, Collider, ImpulsoColisor, StaticCollider, scenes};

const G: f32 = 9.81;
/// Raio da água nos tanques.
const R: f32 = 0.1;

fn colisor(s: &mut scenes::Scene, shape: Collider) {
    let material = s.mats.ground;
    s.sim.colliders.push(StaticCollider { shape, material });
}

fn caixa(center: Vec3, half: Vec3) -> Collider {
    Collider::Box {
        center,
        half,
        rotation: Quat::IDENTITY,
    }
}

fn cena() -> scenes::Scene {
    let mut s = scenes::empty(Dim::D3, 13);
    s.sim.config.gravity = Vec3::Y * -G;
    s
}

/// Tanque de `lx` por `lz`, centrado, com `camadas` de água.
fn tanque(lx: f32, lz: f32, camadas: u32) -> scenes::Scene {
    let mut s = cena();
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, -0.5 * lx),
        (Vec3::NEG_X, -0.5 * lx),
        (Vec3::Z, -0.5 * lz),
        (Vec3::NEG_Z, -0.5 * lz),
    ] {
        colisor(&mut s, Collider::Plane { normal, offset });
    }
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let n = |l: f32| (l / (2.0 * R)).round() as u32;
    let ini = Vec3::new(R - 0.5 * lx, R, R - 0.5 * lz);
    spawn_lattice(&mut s.sim, ini, [n(lx), camadas, n(lz)], R, t, 0.02);
    s
}

/// Caixa que só sobe e desce, com a massa dada.
#[derive(Clone, Copy)]
struct Corpo {
    chave: u64,
    pos: Vec3,
    half: Vec3,
    massa: f32,
    v: f32,
}

impl Corpo {
    fn novo(chave: u64, pos: Vec3, densidade: f32) -> Self {
        let half = Vec3::new(0.4, 0.15, 0.4);
        Self {
            chave,
            pos,
            half,
            massa: densidade * 8.0 * half.element_product(),
            v: 0.0,
        }
    }

    fn colisor(&self, s: &scenes::Scene) -> ColisorMovel {
        ColisorMovel {
            chave: self.chave,
            shape: caixa(self.pos, self.half),
            material: s.mats.wood,
            centro: self.pos,
            velocidade: Vec3::Y * self.v,
            angular: Vec3::ZERO,
            pe: false,
            campo: None,
        }
    }

    /// Calado que o peso pede, m.
    fn calado(&self) -> f32 {
        self.massa / (1000.0 * 4.0 * self.half.x * self.half.z)
    }
}

/// Anda `segundos` e devolve, por passo, o que o corpo de chave 1 recebeu.
fn andar(s: &mut scenes::Scene, corpos: &mut [Corpo], segundos: f32) -> Vec<ImpulsoColisor> {
    let h = s.sim.config.dt;
    let mut r = Vec::new();
    for _ in 0..(segundos / h).round() as u32 {
        s.sim.moveis = corpos.iter().map(|c| c.colisor(s)).collect();
        s.sim.step();
        for c in corpos.iter_mut() {
            let i = (s.sim.impulsos.iter())
                .find(|i| i.chave == c.chave)
                .copied()
                .unwrap_or_default();
            // implícito, como o mundo faz
            let m = c.massa + h * i.amortecimento.y_axis.y + h * h * i.rigidez.max(0.0);
            c.v += (i.impulso.y - c.massa * G * h) / m;
            c.pos.y += c.v * h;
            // o fundo do tanque
            if c.pos.y < c.half.y {
                (c.pos.y, c.v) = (c.half.y, c.v.max(0.0));
            }
            if c.chave == 1 {
                r.push(i);
            }
        }
    }
    r
}

/// Solta, espera assentar e confere a linha d'água e o empuxo de cada passo do último segundo.
fn flutua(nome: &str, mut s: scenes::Scene, mut corpos: Vec<Corpo>) {
    andar(&mut s, &mut corpos, 6.0);
    let r = andar(&mut s, &mut corpos, 2.0);
    let c = corpos[0];
    let h = s.sim.config.dt;
    let empuxo: Vec<f32> = r.iter().map(|i| i.empuxo.y / h).collect();
    let peso = c.massa * G;
    let media = empuxo.iter().sum::<f32>() / empuxo.len() as f32;
    let salto = empuxo
        .windows(2)
        .map(|x| (x[1] - x[0]).abs())
        .fold(0.0, f32::max);
    if salto >= 0.1 * peso {
        let k = (1..empuxo.len()).find(|&k| (empuxo[k] - empuxo[k - 1]).abs() == salto);
        let k = k.unwrap_or(1);
        let perto = &empuxo[k.saturating_sub(4)..(k + 5).min(empuxo.len())];
        println!("{nome}: passo {k}, empuxo em volta {perto:.0?}");
    }
    // nível: as partículas mais altas longe do corpo
    let p = &s.sim.particles;
    let mut alturas: Vec<f32> = p.alive().map(|i| p.pos[i as usize].y + R).collect();
    alturas.sort_by(f32::total_cmp);
    let nivel = alturas[alturas.len() * 9 / 10];
    let calado = nivel - (c.pos.y - c.half.y);
    println!(
        "{nome}: calado {calado:.3} m (peso pede {:.3}), empuxo médio {:.2} do peso, maior salto entre passos {:.3}",
        c.calado(),
        media / peso,
        salto / peso
    );
    assert!(
        (media / peso - 1.0).abs() < 0.1,
        "{nome}: {media} de {peso} N"
    );
    assert!(salto < 0.1 * peso, "{nome}: saltou {salto} N de {peso}");
    assert!((calado - c.calado()).abs() < 0.08, "{nome}: {calado}");
}

/// A jangada da ilha 2: poço seco, gotas paradas na borda, mais altas que ela.
#[test]
fn gotas_na_borda_do_poco_nao_seguram() {
    let mut s = cena();
    // borda em y = 0 em volta de um poço de 2,0 por 3,6 m
    for (c, h) in [
        (Vec3::new(2.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 3.0)),
        (Vec3::new(-2.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 3.0)),
        (Vec3::new(0.0, -1.0, 2.8), Vec3::new(1.0, 1.0, 1.0)),
        (Vec3::new(0.0, -1.0, -2.8), Vec3::new(1.0, 1.0, 1.0)),
    ] {
        colisor(&mut s, caixa(c, h));
    }
    let r = 0.16;
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let mut gotas = 0;
    for i in -7..=7 {
        for k in -9..=9 {
            let x = Vec3::new(i as f32 * 0.33, r, k as f32 * 0.33);
            let fora = (x.x.abs() - 1.0).max(x.z.abs() - 1.8);
            if (0.05..0.7).contains(&fora) {
                s.sim.spawn_particle(ParticleDesc {
                    pos: x,
                    radius: r,
                    ..t
                });
                gotas += 1;
            }
        }
    }
    let mut jangada = Corpo::novo(1, Vec3::Y * -0.128, 600.0);
    jangada.half = Vec3::new(0.55, 0.15, 1.5);
    for y in [-0.6, -0.3, -0.128, 0.0, 0.1] {
        jangada.pos.y = y;
        s.sim.moveis = vec![jangada.colisor(&s)];
        s.sim.step();
        let i = s.sim.impulsos[0];
        println!(
            "poço seco, {gotas} gotas na borda, jangada em {y}: empuxo {:.0} N",
            i.empuxo.y / s.sim.config.dt
        );
        assert_eq!(i.empuxo, Vec3::ZERO, "em {y}");
    }
}

/// Poço de 2,0 por 3,6 m com 1,2 m de água e uma jangada; com ou sem gotas paradas na borda.
fn poco(com_gotas: bool) -> (scenes::Scene, Vec<Corpo>) {
    let mut s = tanque(2.0, 3.6, 6);
    // borda em 1,45 m, encostada no poço por fora das paredes dele
    s.sim
        .colliders
        .retain(|c| matches!(c.shape, Collider::Plane { normal, .. } if normal == Vec3::Y));
    for (c, h) in [
        (Vec3::new(2.0, 0.725, 0.0), Vec3::new(1.0, 0.725, 3.0)),
        (Vec3::new(-2.0, 0.725, 0.0), Vec3::new(1.0, 0.725, 3.0)),
        (Vec3::new(0.0, 0.725, 2.8), Vec3::new(1.0, 0.725, 1.0)),
        (Vec3::new(0.0, 0.725, -2.8), Vec3::new(1.0, 0.725, 1.0)),
    ] {
        colisor(&mut s, caixa(c, h));
    }
    // meio-fio, para as gotas não escorrerem para dentro
    for x in [-1.06, 1.06] {
        let meia = Vec3::new(0.03, 0.2, 1.9);
        colisor(&mut s, caixa(Vec3::new(x, 1.6, 0.0), meia));
    }
    if com_gotas {
        let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
        for k in -8..=8 {
            for x in [-1.3, 1.3] {
                s.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x, 1.45 + R, k as f32 * 0.21),
                    ..t
                });
            }
        }
    }
    let mut c = vec![Corpo::novo(1, Vec3::Y * 1.3, 600.0)];
    c[0].half = Vec3::new(0.55, 0.15, 1.5);
    c[0].massa = 594.0;
    (s, c)
}

/// O nível é o do poço, com ou sem gotas na borda. Vale a média dos últimos 3 s de 10: um instante só pegaria a
/// jangada em qualquer ponto do balanço.
///
/// Defeito conhecido, anterior a este teste: a jangada cobre quase metade do poço, a água espremida ao lado sobe
/// o nível lido enquanto ela ainda sobe, e o balanço não morre (35 a 53 cm antes de o líquido solto deixar de
/// contar; agora 38 sem gotas e 1 com).
#[test]
#[ignore = "defeito conhecido: num poço estreito a jangada balança 38 cm"]
fn gotas_na_borda_nao_mudam_o_nivel() {
    let altura = |com_gotas: bool| {
        let (mut s, mut c) = poco(com_gotas);
        andar(&mut s, &mut c, 7.0);
        let h = s.sim.config.dt;
        let y: Vec<f32> = (0..(3.0 / h) as u32)
            .map(|_| {
                andar(&mut s, &mut c, h);
                c[0].pos.y
            })
            .collect();
        let media = y.iter().sum::<f32>() / y.len() as f32;
        let (a, b) = (y.iter()).fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        (media, b - a)
    };
    // 1,2 m de água, mais o que a jangada desloca espalhado no poço, menos o calado dela
    let c = &poco(false).1[0];
    let quer = 1.2 + c.massa / (1000.0 * 2.0 * 3.6) - c.calado() + c.half.y;
    let (sem, com) = (altura(false), altura(true));
    println!(
        "jangada no poço: (média, balanço) {sem:.3?} m sem gotas na borda, {com:.3?} com; a conta dá {quer:.3}"
    );
    for (nome, (media, balanco)) in [("sem gotas", sem), ("com gotas", com)] {
        assert!(
            (media - quer).abs() < 0.05,
            "{nome}: {media}, a conta dá {quer}"
        );
        assert!(balanco < 0.03, "{nome}: balança {balanco}");
    }
    assert!((sem.0 - com.0).abs() < 0.05, "{sem:?} {com:?}");
}

/// O poço enchendo por um canal numa das bordas: a água do canal cai colada na jangada. Devolve a cena, a jangada
/// e onde nasce a água.
fn poco_com_cascata() -> (scenes::Scene, Vec<Corpo>, Vec<Vec3>) {
    let (mut s, c) = poco(false);
    // sem o meio-fio do lado do canal
    let i = (s.sim.colliders.iter()).rposition(
        |c| matches!(c.shape, Collider::Box { center, .. } if center.x > 1.0 && center.y > 1.5),
    );
    s.sim.colliders.remove(i.expect("meio-fio"));
    // o canal, com paredes dos lados e atrás
    for (c, h) in [
        (Vec3::new(1.5, 1.85, 0.45), Vec3::new(0.5, 0.4, 0.05)),
        (Vec3::new(1.5, 1.85, -0.45), Vec3::new(0.5, 0.4, 0.05)),
        (Vec3::new(2.05, 1.85, 0.0), Vec3::new(0.05, 0.4, 0.5)),
    ] {
        colisor(&mut s, caixa(c, h));
    }
    let nasce = (0..4).map(|k| Vec3::new(1.8, 2.0, -0.3 + 0.2 * k as f32));
    let nasce = nasce.collect();
    // o canal já cheio, com água na beira
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::new(1.15, 1.45 + R, -0.3),
        [4, 2, 4],
        R,
        t,
        0.01,
    );
    (s, c, nasce)
}

/// A água do canal não conta como nível em volta: a jangada só sobe o que a água do poço sobe.
#[test]
fn cascata_ao_lado_nao_levanta_a_jangada() {
    let (mut s, mut c, nasce) = poco_com_cascata();
    let h = s.sim.config.dt;
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let agua = |s: &scenes::Scene| {
        let p = &s.sim.particles;
        let no_poco = |i: &u32| {
            let x = p.pos[*i as usize];
            x.x.abs() < 1.0 && x.z.abs() < 1.8 && x.y < 1.6
        };
        p.alive().filter(no_poco).count() as f32 * 8.0
    };
    let (mut acima, mut empuxo) = (f32::MIN, 0.0f32);
    for k in 0..(6.0 / h) as u32 {
        if k % 20 == 0 {
            for &pos in &nasce {
                s.sim.spawn_particle(ParticleDesc { pos, ..t });
            }
        }
        let i = andar(&mut s, &mut c, h)[0];
        // onde o peso pede: o nível da água do poço, com o que a jangada desloca, menos o calado
        let quer = (agua(&s) + c[0].massa) / 7200.0 - c[0].calado() + c[0].half.y;
        if k as f32 * h > 2.0 {
            acima = acima.max(c[0].pos.y - quer);
            empuxo = empuxo.max(i.empuxo.y / h / (c[0].massa * G));
        }
    }
    println!("cascata: passa {acima:.3} m acima da linha, empuxo até {empuxo:.2} do peso");
    assert!(acima < 0.25, "{acima}");
}

/// Água em queda livre encostada na superfície não é nível: o empuxo não muda no passo em que ela chega.
#[test]
fn agua_em_queda_nao_conta_como_nivel() {
    let empuxo = |cortina: bool| {
        let mut s = tanque(2.0, 2.0, 4);
        let mut c = vec![Corpo::novo(1, Vec3::new(0.0, 0.9, 0.0), 600.0)];
        andar(&mut s, &mut c, 4.0);
        if cortina {
            let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
            for k in 0..60 {
                let (x, y, z) = (k % 2, (k / 2) % 5, k / 10);
                let pos = Vec3::new(0.6, 1.0, -0.5) + 0.2 * Vec3::new(x as f32, y as f32, z as f32);
                let vel = Vec3::Y * -4.0;
                s.sim.spawn_particle(ParticleDesc { pos, vel, ..t });
            }
        }
        let h = s.sim.config.dt;
        andar(&mut s, &mut c, h)[0].empuxo.y / h / (c[0].massa * G)
    };
    let (sem, com) = (empuxo(false), empuxo(true));
    println!("empuxo sobre o peso: {sem:.3} sem a cortina, {com:.3} com ela");
    assert!((sem - 1.0).abs() < 0.2, "{sem}");
    assert!((com - sem).abs() < 0.1, "{sem} {com}");
}

/// A jangada da ilha 2 em saves tirados no meio da subida (`EVENGIA_SIMS`: pasta de simulações soltas): o empuxo na
/// pose do save e para onde ela vai em 1,5 s, só subindo e descendo. Compara regras de nível na mesma água.
#[test]
#[ignore = "precisa de EVENGIA_SIMS"]
fn jangada_da_ilha_2() {
    let pasta = std::env::var("EVENGIA_SIMS").expect("EVENGIA_SIMS");
    let mut arquivos: Vec<_> = (std::fs::read_dir(pasta).expect("pasta"))
        .map(|a| a.expect("arquivo").path())
        .collect();
    arquivos.sort();
    for a in arquivos {
        let bytes = std::fs::read(&a).expect("ler");
        let (mut sim, _) = postcard::take_from_bytes::<sim_core::Sim>(&bytes).expect("simulação");
        let h = sim.config.dt;
        let jangada = |m: &ColisorMovel| m.centro.x.abs() < 0.3 && m.centro.z.abs() < 0.3;
        let moveis = sim.moveis.clone();
        let Some(j) = moveis.iter().find(|m| jangada(m)).cloned() else {
            println!("ilha 2, {a:?}: sem jangada em {} corpos", moveis.len());
            continue;
        };
        let (massa, y0) = (594.0f32, j.centro.y);
        let (mut dy, mut v) = (0.0f32, j.velocidade.y);
        let (mut primeiro, mut alturas) = (0.0, Vec::new());
        for k in 0..90 {
            sim.moveis = moveis.clone();
            for m in sim.moveis.iter_mut().filter(|m| m.chave == j.chave) {
                let sobe = Vec3::Y * dy;
                m.centro += sobe;
                m.velocidade = Vec3::Y * v;
                m.angular = Vec3::ZERO;
                if let Collider::Box { center, .. } = &mut m.shape {
                    *center += sobe;
                }
                if let Some(c) = &mut m.campo {
                    c.posicao += sobe;
                }
            }
            sim.step();
            let i = (sim.impulsos.iter()).find(|i| i.chave == j.chave).copied();
            let i = i.unwrap_or_default();
            if k == 0 {
                primeiro = i.empuxo.y / h / (massa * G);
            }
            let m = massa + h * i.amortecimento.y_axis.y + h * h * i.rigidez.max(0.0);
            v += (i.impulso.y - massa * G * h) / m;
            dy += v * h;
            alturas.push(y0 + dy);
        }
        let fim = alturas[45..].iter().sum::<f32>() / 45.0;
        let pico = alturas.iter().copied().fold(f32::MIN, f32::max);
        println!(
            "ilha 2, {:?} t {:.2}: em {y0:.3}, empuxo {primeiro:.2} do peso; em 1,5 s: média {fim:.3}, pico {pico:.3}",
            a.file_stem().unwrap_or_default(),
            sim.time - 90.0 * h as f64
        );
    }
}

/// Altura, velocidade e empuxo ao longo do tempo nas cenas mais apertadas. Só mostra.
#[test]
#[ignore = "traço para diagnóstico"]
fn traco() {
    let canal = vec![Corpo::novo(1, Vec3::new(1.59, 1.0, 0.0), 600.0)];
    for (nome, (mut s, mut c)) in [
        ("canal", (tanque(4.0, 1.0, 4), canal)),
        ("poço sem", poco(false)),
        ("poço com", poco(true)),
    ] {
        let h = s.sim.config.dt;
        for k in 0..(12.0 / h) as u32 {
            let i = andar(&mut s, &mut c, h)[0];
            if k % 3 == 0 {
                println!(
                    "traço {nome}: {:.2} s y {:.3} v {:.3} empuxo {:.2} fluido {:.2} submerso {:.2}",
                    k as f32 * h,
                    c[0].pos.y,
                    c[0].v,
                    i.empuxo.y / h / (c[0].massa * G),
                    i.fluido.y / h / (c[0].massa * G),
                    i.submerso
                );
            }
        }
    }
}

#[test]
fn flutua_no_meio_na_parede_e_no_canto() {
    for (nome, x, z) in [
        ("meio", 0.0, 0.0),
        ("parede", 1.09, 0.0),
        ("canto", 1.09, 1.09),
    ] {
        let c = Corpo::novo(1, Vec3::new(x, 1.0, z), 600.0);
        flutua(nome, tanque(3.0, 3.0, 4), vec![c]);
    }
}

/// Canal pouco mais largo que o corpo: a água só passa pelas pontas.
#[test]
fn flutua_num_canal_estreito() {
    let c = Corpo::novo(1, Vec3::Y, 600.0);
    flutua("canal", tanque(4.0, 1.0, 4), vec![c]);
    // e com a água só por uma ponta: a outra encosta no fim do canal
    let c = Corpo::novo(1, Vec3::new(1.59, 1.0, 0.0), 600.0);
    flutua("fim do canal", tanque(4.0, 1.0, 4), vec![c]);
}

#[test]
fn dois_corpos_encostados_flutuam() {
    let a = Corpo::novo(1, Vec3::new(-0.405, 1.0, 0.0), 600.0);
    let b = Corpo::novo(2, Vec3::new(0.405, 1.0, 0.0), 300.0);
    flutua("dupla", tanque(3.0, 3.0, 4), vec![a, b]);
}

/// Solto no fundo, leve, sobe; caindo depressa, mergulha e volta. Os dois terminam na linha d'água.
#[test]
fn sobe_do_fundo_e_volta_de_um_mergulho() {
    let fundo = Corpo::novo(1, Vec3::Y * 0.3, 400.0);
    flutua("solto no fundo", tanque(3.0, 3.0, 5), vec![fundo]);
    let mut cai = Corpo::novo(1, Vec3::Y * 2.0, 600.0);
    cai.v = -8.0;
    flutua("queda a 8 m/s", tanque(3.0, 3.0, 5), vec![cai]);
}

/// Pousado no chão com a água pela metade: não cabe partícula embaixo dele, mas a água chega lá.
#[test]
fn pousado_em_agua_rasa_perde_peso() {
    let mut s = tanque(3.0, 3.0, 1);
    let c = Corpo::novo(1, Vec3::Y * 0.15, 900.0);
    let mut soma = 0.0;
    for k in 0..240 {
        s.sim.moveis = vec![c.colisor(&s)];
        s.sim.step();
        if k >= 180 {
            soma += s.sim.impulsos[0].empuxo.y / s.sim.config.dt / 60.0;
        }
    }
    let quer = 1000.0 * G * 0.2 * 4.0 * c.half.x * c.half.z;
    println!("pousado em 20 cm: empuxo {soma:.0} N, a conta dá {quer:.0}");
    assert!((0.6..1.3).contains(&(soma / quer)), "{soma} {quer}");
}

/// Duas execuções, com 1 ou 7 threads, e a que continua de um estado salvo no meio dão os mesmos bits.
#[test]
fn corpo_flutuando_repete_bit_a_bit() {
    let inicio = || {
        let corpos = vec![
            Corpo::novo(1, Vec3::new(-0.405, 1.1, 0.0), 600.0),
            Corpo::novo(2, Vec3::new(0.405, 1.3, 0.1), 300.0),
        ];
        (tanque(3.0, 3.0, 4), corpos)
    };
    let bits = |s: &scenes::Scene, corpos: &[Corpo], r: &[ImpulsoColisor]| {
        let mut b: Vec<u32> = (s.sim.particles.pos.iter())
            .flat_map(|x| x.to_array())
            .chain(corpos.iter().flat_map(|c| [c.pos.y, c.v]))
            .chain(r.iter().flat_map(|i| i.impulso.to_array()))
            .map(f32::to_bits)
            .collect();
        b.push(r.len() as u32);
        b
    };
    let rodar = |threads: usize| {
        let t = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        t.expect("threads").install(|| {
            let (mut s, mut c) = inicio();
            andar(&mut s, &mut c, 1.5);
            let r = andar(&mut s, &mut c, 1.5);
            bits(&s, &c, &r)
        })
    };
    let um = rodar(1);
    assert!(
        um == rodar(1),
        "duas execuções iguais deram resultados diferentes"
    );
    assert!(um == rodar(7), "o número de threads mudou o resultado");
    // salvo no meio e aberto de novo
    let (mut s, mut c) = inicio();
    andar(&mut s, &mut c, 1.5);
    let salvo = postcard::to_allocvec(&s.sim).expect("salvar");
    s.sim = postcard::from_bytes(&salvo).expect("abrir");
    let r = andar(&mut s, &mut c, 1.5);
    assert!(
        um == bits(&s, &c, &r),
        "continuar de um save mudou o resultado"
    );
}

/// Quanto cada corpo na água acrescenta ao passo, com um só fio. Só mede: rode com a máquina livre.
#[test]
#[ignore = "medida de custo"]
fn custo_por_corpo() {
    let t = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    t.expect("threads").install(|| {
        for half in [Vec3::new(0.4, 0.15, 0.4), Vec3::new(1.0, 0.3, 0.45)] {
            let mut tempos = [0.0f64; 2];
            for (k, n) in [(0, 1), (1, 9)] {
                let mut s = tanque(8.0, 8.0, 4);
                let mut c: Vec<Corpo> = (0..n)
                    .map(|i| {
                        let x = Vec3::new((i % 3) as f32 - 1.0, 0.0, (i / 3) as f32 - 1.0);
                        let mut c = Corpo::novo(i + 1, x * 2.5 + Vec3::Y * 0.9, 600.0);
                        c.half = half;
                        c.massa = 600.0 * 8.0 * half.element_product();
                        c
                    })
                    .collect();
                andar(&mut s, &mut c, 2.0);
                let um = s.sim.config.dt;
                let mut ms: Vec<f64> = (0..200)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        andar(&mut s, &mut c, um);
                        t.elapsed().as_secs_f64() * 1e3
                    })
                    .collect();
                ms.sort_by(f64::total_cmp);
                tempos[k] = ms[50];
            }
            println!(
                "custo: corpo {half}: {:.3} ms por corpo num passo de {:.2} ms",
                (tempos[1] - tempos[0]) / 8.0,
                tempos[0]
            );
        }
    });
}
