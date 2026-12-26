//! Solver da versão 2 na CPU: colisão contínua, pilha em repouso, volume da água, listas cheias,
//! secagem, sono, colisores móveis, duas taxas de subpasso, valores não finitos e snapshot.

use glam::{Quat, Vec3};
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::constraint::DistanceConstraint;
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
use sim_core::sim::Dim;
use sim_core::solver::params::{MAX_NEIGHBORS, WATER_FRACTION};
use sim_core::{
    Aabb, CampoDistancia, CampoPosto, ColisorMovel, Collider, MaterialParams, Phase, Rheology,
    RheologyPoint, Sim, StaticCollider, scenes,
};

fn cena() -> scenes::Scene {
    scenes::empty(Dim::D3, 7)
}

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

fn chao(s: &mut scenes::Scene) {
    colisor(
        s,
        Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
    );
}

fn solta(s: &mut scenes::Scene, mat: sim_core::MaterialId, pos: Vec3, r: f32, vel: Vec3) -> u32 {
    let d = ParticleDesc {
        pos,
        radius: r,
        vel,
        ..particle_of(&s.sim, mat, BodyId::NONE)
    };
    s.sim.spawn_particle(d)
}

#[test]
fn nao_atravessa_parede_fina() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.adaptive_substeps = false;
    s.sim.config.substeps = 1;
    colisor(&mut s, caixa(Vec3::X, Vec3::new(0.005, 2.0, 2.0)));
    let m = s.mats.stone;
    // um metro por passo contra uma parede de um centímetro
    let i = solta(&mut s, m, Vec3::new(0.5, 0.0, 0.0), 0.02, Vec3::X * 60.0);
    for _ in 0..10 {
        s.sim.step();
        let x = s.sim.particles.pos[i as usize].x;
        assert!(x < 0.995, "atravessou a parede: x = {x}");
    }
}

#[test]
fn colisor_rapido_empurra_em_vez_de_atravessar() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.air_density = 0.0;
    s.sim.config.adaptive_substeps = false;
    s.sim.config.substeps = 2;
    let m = s.mats.stone;
    let i = solta(&mut s, m, Vec3::ZERO, 0.02, Vec3::ZERO);
    let v = 30.0f32;
    let mut x = -0.4f32;
    for _ in 0..4 {
        s.sim.moveis = vec![ColisorMovel {
            chave: 9,
            shape: caixa(Vec3::X * x, Vec3::new(0.01, 1.0, 1.0)),
            material: m,
            centro: Vec3::X * x,
            velocidade: Vec3::X * v,
            angular: Vec3::ZERO,
            pe: false,
            campo: None,
        }];
        s.sim.step();
        x += v * s.sim.config.dt;
        let p = s.sim.particles.pos[i as usize].x;
        assert!(p > x, "o colisor passou pela partícula: {p} < {x}");
    }
    let r = s.sim.impulsos[0];
    assert_eq!(r.chave, 9);
    assert!(
        r.impulso.x <= 0.0,
        "a reação empurra o corpo para trás: {r:?}"
    );
}

#[test]
fn reacao_do_colisor_conserva_quantidade_de_movimento() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.air_density = 0.0;
    let m = s.mats.stone;
    let i = solta(&mut s, m, Vec3::new(-0.2, 0.0, 0.0), 0.05, Vec3::X * 4.0) as usize;
    let massa = 1.0 / s.sim.particles.inv_mass[i];
    let antes = s.sim.particles.vel[i] * massa;
    let mut recebido = Vec3::ZERO;
    for _ in 0..20 {
        s.sim.moveis = vec![ColisorMovel {
            chave: 1,
            shape: caixa(Vec3::X * 0.5, Vec3::splat(0.3)),
            material: m,
            centro: Vec3::X * 0.5,
            velocidade: Vec3::ZERO,
            angular: Vec3::ZERO,
            pe: false,
            campo: None,
        }];
        s.sim.step();
        recebido += s.sim.impulsos[0].impulso;
    }
    let depois = s.sim.particles.vel[i] * massa;
    let erro = (antes - depois - recebido).length();
    assert!(
        erro < 0.02 * antes.length(),
        "partícula perdeu {:?} e o corpo recebeu {recebido:?}",
        antes - depois
    );
}

/// Dois blocos rígidos empilhados: não escorrem, não tremem e acabam dormindo.
#[test]
fn pilha_fica_parada_e_dorme() {
    let mut s = cena();
    chao(&mut s);
    let m = s.mats.stone;
    let r = 0.05;
    for k in 0..3u32 {
        let t = particle_of(&s.sim, m, BodyId(k + 1));
        let base = Vec3::new(0.0, r + k as f32 * 6.0 * r, 0.0);
        spawn_rigid_block(&mut s.sim, base, [4, 3, 4], r, t, 1.0, None);
    }
    s.sim.step_n(60);
    let antes = s.sim.particles.pos.clone();
    s.sim.step_n(180);
    let maior = s
        .sim
        .particles
        .pos
        .iter()
        .zip(&antes)
        .map(|(a, b)| (*a - *b).length())
        .fold(0.0f32, f32::max);
    assert!(maior < 0.2 * r, "a pilha andou {maior} m em 3 s");
    let n = s.sim.particles.alive_count() as u32;
    assert_eq!(s.sim.total_dormindo(), n, "a pilha parada não dormiu");
}

#[test]
fn agua_nao_perde_volume_nem_vaza_de_caixa_fina() {
    let mut s = cena();
    let (r, lado) = (0.05f32, 0.5f32);
    let e = 0.01;
    let m = lado + e;
    colisor(&mut s, caixa(Vec3::Y * -e, Vec3::new(m, e, m)));
    for (c, h) in [
        (Vec3::new(m, 1.0, 0.0), Vec3::new(e, 1.0, m)),
        (Vec3::new(-m, 1.0, 0.0), Vec3::new(e, 1.0, m)),
        (Vec3::new(0.0, 1.0, m), Vec3::new(m, 1.0, e)),
        (Vec3::new(0.0, 1.0, -m), Vec3::new(m, 1.0, e)),
    ] {
        colisor(&mut s, caixa(c, h));
    }
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let ini = Vec3::new(-lado + r, r, -lado + r);
    let ids = spawn_lattice(&mut s.sim, ini, [10, 8, 10], r, t, 0.0);
    s.sim.step_n(180);
    let mut topo = 0.0f32;
    for &i in &ids {
        let p = s.sim.particles.pos[i as usize];
        assert!(
            p.x.abs() < lado && p.z.abs() < lado && p.y > 0.0,
            "vazou pela parede: {p:?}"
        );
        topo = topo.max(p.y + r);
    }
    // 8 camadas de 10 cm; a compressão do PBF fica bem abaixo de 15%
    assert!((0.68..0.95).contains(&topo), "nível da água: {topo} m");
    assert!(s.sim.metrics().liquid_compression < 0.1);
}

/// Uma partícula grande com mais vizinhas do que cabem na lista base: o par vale para as duas sempre que
/// uma o lista, então a quantidade de movimento continua se conservando.
#[test]
fn lista_cheia_mantem_pares_simetricos() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.air_density = 0.0;
    let m = s.mats.stone;
    let grande = 0.3;
    solta(&mut s, m, Vec3::ZERO, grande, Vec3::ZERO);
    let n = 200;
    for k in 0..n {
        // espiral de Fibonacci na superfície, só de um lado (a força resultante não se cancela)
        let y = 1.0 - k as f32 / n as f32;
        let a = k as f32 * 2.399_963;
        let q = (1.0 - y * y).sqrt();
        let d = Vec3::new(q * a.cos(), y, q * a.sin());
        solta(&mut s, m, d * (grande + 0.018), 0.02, d * -0.5);
    }
    let antes = s.sim.metrics().momentum;
    s.sim.step_n(5);
    let m = s.sim.metrics();
    assert!(m.estouro_vizinhos > 0, "a lista devia ter enchido");
    let escala = m.total_mass as f32 * 0.5;
    assert!(
        (m.momentum - antes).length() < 0.01 * escala,
        "momento mudou de {antes:?} para {:?}",
        m.momentum
    );
    // todos os grãos foram desviados, não só os 64 mais próximos
    let p = &s.sim.particles;
    for i in 1..=n {
        let d = (p.pos[i] - p.pos[0]).length();
        assert!(d > grande + 0.02 - 0.004, "grão {i} entrou na pedra: {d}");
    }
    const { assert!(MAX_NEIGHBORS == 64) };
}

/// Pedra de meia tonelada solta sobre um leito com centenas de grãos encostados nela: nenhum a
/// atravessa, ela fica apoiada e o leito não a deixa afundar.
#[test]
fn pedra_apoiada_em_centenas_de_graos() {
    let mut s = cena();
    s.sim.config.sono = false;
    chao(&mut s);
    let (rp, rg) = (0.4f32, 0.02f32);
    // cuba: o leito não escorre para os lados
    for n in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        colisor(
            &mut s,
            Collider::Plane {
                normal: n,
                offset: -0.6,
            },
        );
    }
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let ini = Vec3::new(-0.58, rg, -0.58);
    let graos = spawn_lattice(&mut s.sim, ini, [30, 4, 30], rg, t, 0.0);
    let m = s.mats.stone;
    let topo = 8.0 * rg;
    let pedra = solta(&mut s, m, Vec3::Y * (topo + rp), rp, Vec3::ZERO) as usize;
    // deixa a pedra se acomodar no leito
    s.sim.step_n(180);
    let y = s.sim.particles.pos[pedra].y;
    s.sim.step_n(120);
    let p = &s.sim.particles;
    let c = p.pos[pedra];
    let mut encostados = 0;
    for &i in &graos {
        let d = (p.pos[i as usize] - c).length();
        assert!(d > rp + 0.6 * rg, "grão dentro da pedra: {d}");
        encostados += (d < rp + rg * 1.1) as u32;
    }
    assert!(encostados > 64, "só {encostados} grãos encostados");
    assert!(s.sim.metrics().estouro_vizinhos > 0);
    assert!(c.y - rp > 0.0, "a pedra chegou ao chão");
    assert!(
        (c.y - y).abs() < 0.25 * rg,
        "continua afundando: {y} → {}",
        c.y
    );
}

/// A mesma quantidade de movimento antes e depois de a pedra varrer centenas de grãos soltos.
#[test]
fn pedra_que_atropela_graos_conserva_momento() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.air_density = 0.0;
    s.sim.config.sono = false;
    let m = s.mats.stone;
    let rp = 0.3;
    let pedra = solta(&mut s, m, Vec3::ZERO, rp, Vec3::X * 2.0) as usize;
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let ini = Vec3::new(rp + 0.05, -0.285, -0.285);
    let graos = spawn_lattice(&mut s.sim, ini, [3, 20, 20], 0.015, t, 0.0);
    let antes = s.sim.metrics().momentum;
    for _ in 0..30 {
        s.sim.step();
        let p = &s.sim.particles;
        for &i in &graos {
            let d = (p.pos[i as usize] - p.pos[pedra]).length();
            assert!(d > rp + 0.007, "a pedra passou por um grão: {d}");
        }
    }
    let m = s.sim.metrics();
    assert!(m.estouro_vizinhos > 0);
    let erro = (m.momentum - antes).length() / antes.length();
    assert!(erro < 1e-3, "momento {antes:?} → {:?}", m.momentum);
}

#[test]
fn sobreposicao_nao_vira_velocidade() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    let m = s.mats.stone;
    let a = solta(&mut s, m, Vec3::ZERO, 0.05, Vec3::ZERO) as usize;
    let b = solta(&mut s, m, Vec3::X * 0.02, 0.05, Vec3::ZERO) as usize;
    let mut maior = 0.0f32;
    for _ in 0..30 {
        s.sim.step();
        let v = &s.sim.particles.vel;
        maior = maior.max((v[a] - v[b]).length());
    }
    assert!(maior < 1.3, "expulsas a {maior} m/s");
    let d = (s.sim.particles.pos[a] - s.sim.particles.pos[b]).length();
    assert!(d > 0.095, "continuam sobrepostas: {d}");
}

fn lama() -> MaterialParams {
    MaterialParams {
        density: 1500.0,
        friction: 0.6,
        water_absorption: 0.4,
        granular: true,
        rheology: Rheology::new(&[
            RheologyPoint {
                cohesion: 0.2,
                ..Default::default()
            },
            RheologyPoint {
                saturation: 1.0,
                fluidity: 0.9,
                viscosity: 0.3,
                ..Default::default()
            },
        ]),
        ..Default::default()
    }
}

#[test]
fn solo_encharcado_seca_e_volta_a_ser_solo() {
    let mut s = cena();
    chao(&mut s);
    let m = s.sim.materials.push(lama());
    s.sim.config.ambient_temperature = 60.0;
    s.sim.config.ambient_humidity = 0.0;
    let t = ParticleDesc {
        moisture: 0.4,
        temperature: 60.0,
        ..particle_of(&s.sim, m, BodyId::NONE)
    };
    let ids = spawn_lattice(&mut s.sim, Vec3::splat(0.05), [3, 2, 3], 0.05, t, 0.0);
    s.sim.step();
    assert!(s.sim.particles.escoa(ids[0]), "encharcado devia escoar");
    let antes = s.sim.metrics().mean_moisture;
    s.sim.step_n(600);
    let depois = s.sim.metrics().mean_moisture;
    assert!(depois < 0.97 * antes, "não secou: {antes} → {depois}");
}

#[test]
fn agua_que_molha_o_solo_perde_a_massa_que_ele_ganha() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.ambient_exchange = 0.0;
    let m = s.sim.materials.push(lama());
    let r = 0.05;
    let t = ParticleDesc {
        moisture: 0.0,
        ..particle_of(&s.sim, m, BodyId::NONE)
    };
    spawn_lattice(&mut s.sim, Vec3::ZERO, [3, 1, 3], r, t, 0.0);
    let t = ParticleDesc {
        moisture: 1.0,
        ..particle_of(&s.sim, s.mats.water, BodyId::NONE)
    };
    let a = spawn_lattice(&mut s.sim, Vec3::Y * 2.0 * r, [3, 1, 3], r, t, 0.0);
    let agua = |s: &Sim| -> f64 {
        s.particles
            .alive()
            .map(|i| {
                let k = i as usize;
                let massa = 1.0 / s.particles.inv_mass[k] as f64;
                if a.contains(&i) {
                    massa
                } else {
                    massa * (WATER_FRACTION * s.particles.moisture[k]) as f64
                }
            })
            .sum()
    };
    let antes = agua(&s.sim);
    s.sim.step_n(60);
    let depois = agua(&s.sim);
    assert!(s.sim.particles.moisture[0] > 0.0, "o solo não molhou");
    assert!(
        (antes - depois).abs() < 1e-4 * antes,
        "água: {antes} → {depois} kg"
    );
}

#[test]
fn fluidez_tem_histerese() {
    let mut s = cena();
    s.sim.config.thermal = false;
    s.sim.config.gravity = Vec3::ZERO;
    let m = s.sim.materials.push(lama());
    let i = solta(&mut s, m, Vec3::ZERO, 0.05, Vec3::ZERO);
    // fluidez = 0,9 × saturação; saturação = umidade / 0,4
    let mut com = |fluidez: f32| {
        s.sim.particles.moisture[i as usize] = fluidez / 0.9 * 0.4;
        s.sim.step();
        s.sim.particles.escoa(i)
    };
    assert!(!com(0.45), "ainda não passou do limiar de entrada");
    assert!(com(0.55));
    assert!(com(0.45), "na faixa do meio continua como estava");
    assert!(!com(0.35));
    assert!(!com(0.45));
}

fn bloco_dormindo() -> (scenes::Scene, u32) {
    let mut s = cena();
    chao(&mut s);
    let t = particle_of(&s.sim, s.mats.wood, BodyId(1));
    let base = Vec3::splat(0.05);
    spawn_rigid_block(&mut s.sim, base, [4, 4, 4], 0.05, t, 1.0, None);
    s.sim.step_n(180);
    let n = s.sim.particles.alive_count() as u32;
    assert_eq!(s.sim.total_dormindo(), n, "o bloco não dormiu");
    assert!(s.sim.corpo_dormindo(BodyId(1)) && s.sim.ilha(0).is_some());
    (s, n)
}

#[test]
fn ilha_acorda_inteira_por_contato_impulso_e_regiao() {
    let (mut s, n) = bloco_dormindo();
    let mut c = s.sim.clone();
    c.apply_impulse(0, Vec3::X * 0.01);
    c.step();
    assert_eq!(c.total_dormindo(), 0, "impulso");

    let mut c = s.sim.clone();
    c.acordar_regiao(Aabb::new(Vec3::ZERO, Vec3::splat(0.08)));
    c.step();
    assert_eq!(c.total_dormindo(), 0, "região");

    let mut c = s.sim.clone();
    c.acordar_regiao(Aabb::new(Vec3::splat(5.0), Vec3::splat(6.0)));
    c.step();
    assert_eq!(c.total_dormindo(), n, "região longe não acorda");

    let m = s.mats.stone;
    solta(&mut s, m, Vec3::new(0.2, 0.7, 0.2), 0.05, Vec3::Y * -5.0);
    s.sim.step_n(20);
    assert_eq!(s.sim.total_dormindo(), 0, "contato");
}

#[test]
fn ilha_acorda_quando_perde_o_apoio() {
    let (mut s, _) = bloco_dormindo();
    let y = s.sim.particles.pos[0].y;
    s.sim.colliders.clear();
    s.sim.step_n(10);
    assert_eq!(s.sim.total_dormindo(), 0, "o chão sumiu e ninguém acordou");
    assert!(s.sim.particles.pos[0].y < y - 0.05, "devia estar caindo");
}

#[test]
fn quem_dorme_nao_se_mexe() {
    let (mut s, n) = bloco_dormindo();
    let antes = s.sim.particles.pos.clone();
    s.sim.step_n(60);
    assert_eq!(s.sim.particles.pos, antes);
    assert_eq!(s.sim.total_dormindo(), n);
}

#[test]
fn valor_nao_finito_e_corrigido_e_contado() {
    let mut s = scenes::pile(Dim::D3, 3);
    s.sim.step_n(3);
    s.sim.particles.pos[1] = Vec3::new(f32::NAN, 0.0, 0.0);
    s.sim.particles.vel[2] = Vec3::splat(f32::INFINITY);
    s.sim.step();
    let m = s.sim.metrics();
    assert!(!m.non_finite, "sobrou valor não finito");
    assert!(m.nan_corrigidos >= 2, "corrigidas: {}", m.nan_corrigidos);
}

/// Caixa submersa e parada em água em repouso: o empuxo é o peso do líquido deslocado.
#[test]
fn empuxo_e_o_peso_da_agua_deslocada() {
    let mut s = cena();
    s.sim.config.sono = false;
    let g = s.sim.config.gravity.length();
    s.sim.config.gravity = Vec3::Y * -g;
    let r = 0.05;
    let meia = 0.15;
    let centro = Vec3::new(0.6, 0.6, 0.6);
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    for z in 0..12 {
        for y in 0..12 {
            for x in 0..12 {
                let p = Vec3::new(x as f32, y as f32, z as f32) * 2.0 * r + Vec3::splat(r);
                if (p - centro).abs().max_element() > meia + r * 0.9 {
                    s.sim.spawn_particle(ParticleDesc {
                        pos: p,
                        radius: r,
                        flags: ParticleFlags::FIXED,
                        ..t
                    });
                }
            }
        }
    }
    s.sim.moveis = vec![ColisorMovel {
        chave: 3,
        shape: caixa(centro, Vec3::splat(meia)),
        material: s.mats.wood,
        centro,
        velocidade: Vec3::ZERO,
        angular: Vec3::ZERO,
        pe: false,
        campo: None,
    }];
    s.sim.step();
    let f = s.sim.impulsos[0].fluido / s.sim.config.dt;
    let esperado = 1000.0 * g * (2.0 * meia).powi(3);
    assert!(
        (f.y - esperado).abs() < 0.05 * esperado && f.x.abs() + f.z.abs() < 0.05 * esperado,
        "empuxo {f:?} N, esperado {esperado} N"
    );
    assert!(s.sim.impulsos[0].submerso > 0.99);
}

/// Só a ilha que pediu roda com mais subpassos, e o resultado não depende das threads.
#[test]
fn subpassos_por_ilha() {
    let montar = || {
        let mut s = cena();
        chao(&mut s);
        s.sim.config.substeps = 4;
        s.sim.config.adaptive_substeps = false;
        let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
        spawn_lattice(&mut s.sim, Vec3::splat(0.05), [12, 3, 12], 0.05, t, 0.05);
        let t = particle_of(&s.sim, s.mats.stone, BodyId(5));
        let base = Vec3::new(0.4, 0.5, 0.4);
        spawn_rigid_block(&mut s.sim, base, [3, 3, 3], 0.05, t, 1.0, None);
        s.sim.definir_subpassos(BodyId(5), 16);
        s
    };
    let rodar = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool do rayon")
            .install(|| {
                let mut s = montar();
                // ainda caindo ou assentando: a ilha não dormiu
                s.sim.step_n(30);
                s.sim
            })
    };
    let a = rodar(4);
    let m = a.metrics();
    assert_eq!((m.substeps, m.subpassos_ilhas), (4, 16));
    assert!(!m.non_finite && m.max_speed < 3.0, "{m:?}");
    assert!(
        a.particles
            .alive()
            .all(|i| a.particles.pos[i as usize].y > 0.0),
        "atravessou o chão"
    );
    assert_eq!(a.state_hash(), rodar(1).state_hash());
}

/// Retomar de um snapshot dá o mesmo resultado que continuar, inclusive com ilhas dormindo.
#[test]
fn snapshot_continua_igual() {
    let mut s = scenes::mixed(Dim::D3);
    s.sim.step_n(50);
    let bytes = postcard::to_allocvec(&s.sim).expect("serializa");
    let mut volta: Sim = postcard::from_bytes(&bytes).expect("desserializa");
    // edição feita logo depois do snapshot, igual nos dois
    for sim in [&mut s.sim, &mut volta] {
        sim.apply_impulse(3, Vec3::Y);
        sim.step_n(40);
    }
    assert_eq!(s.sim.state_hash(), volta.state_hash());
}

/// Ilhas de restrições resolvidas em paralelo dão o mesmo que em sequência.
#[test]
fn lotes_de_ilhas_sao_deterministicos() {
    let rodar = |threads: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool do rayon")
            .install(|| {
                let mut s = cena();
                chao(&mut s);
                let t = particle_of(&s.sim, s.mats.rope, BodyId::NONE);
                for c in 0..60 {
                    let base = Vec3::new(c as f32 * 0.3, 1.0, 0.0);
                    let ids = spawn_lattice(&mut s.sim, base, [2, 20, 2], 0.03, t, 0.0);
                    for w in ids.windows(2) {
                        let p = &s.sim.particles.pos;
                        let l = (p[w[0] as usize] - p[w[1] as usize]).length();
                        s.sim
                            .add_distance(DistanceConstraint::new(w[0], w[1], l, 1e-7));
                    }
                }
                s.sim.step_n(30);
                s.sim.state_hash()
            })
    };
    assert_eq!(rodar(1), rodar(6));
}

/// Contra um obstáculo grande, a lista cheia dele não faz ninguém atravessar.
#[test]
fn lista_cheia_do_obstaculo_nao_deixa_atravessar() {
    let mut s = cena();
    let m = s.mats.stone;
    let grande = solta(&mut s, m, Vec3::Y * -1.0, 1.0, Vec3::ZERO);
    s.sim.particles.flags[grande as usize].insert(ParticleFlags::KINEMATIC);
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let ini = Vec3::new(-0.27, 0.05, -0.27);
    let ids = spawn_lattice(&mut s.sim, ini, [10, 1, 10], 0.03, t, 0.0);
    s.sim.step_n(20);
    assert!(s.sim.metrics().estouro_vizinhos > 0);
    let c = s.sim.particles.pos[grande as usize];
    for &i in &ids {
        let d = (s.sim.particles.pos[i as usize] - c).length();
        assert!(d > 1.0, "entrou no obstáculo: {d}");
    }
}

/// Caneca: cilindro de raio 0,3 m e altura 0,6 m com parede de 4 cm, aberto em cima, na origem do corpo.
fn caneca() -> std::sync::Arc<CampoDistancia> {
    let (cel, n) = (0.02f32, 40u32);
    let origem = Vec3::new(-0.39, -0.39, -0.39);
    let cilindro = |p: Vec3, r: f32, y0: f32, y1: f32| {
        let d = Vec3::new(
            (p.x * p.x + p.z * p.z).sqrt() - r,
            (p.y - 0.5 * (y0 + y1)).abs() - 0.5 * (y1 - y0),
            0.0,
        );
        d.max(Vec3::ZERO).length() + d.x.max(d.y).min(0.0)
    };
    let mut dist = Vec::new();
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let p = origem + Vec3::new(x as f32, y as f32, z as f32) * cel;
                let fora = cilindro(p, 0.3, -0.3, 0.3);
                let vao = cilindro(p, 0.26, -0.26, 1.0);
                dist.push(fora.max(-vao));
            }
        }
    }
    CampoDistancia::novo(origem, cel, [n; 3], dist).expect("campo válido")
}

fn com_caneca(mat: sim_core::MaterialId, pos: Vec3, rot: Quat, vel: Vec3) -> ColisorMovel {
    ColisorMovel {
        chave: 4,
        shape: caixa(pos, Vec3::splat(0.3)),
        material: mat,
        centro: pos,
        velocidade: vel,
        angular: Vec3::ZERO,
        pe: false,
        campo: Some(CampoPosto {
            campo: caneca(),
            posicao: pos,
            rotacao: rot,
        }),
    }
}

#[test]
fn campo_mede_distancia_volume_e_recusa_grade_ruim() {
    let c = caneca();
    // no vão, encostado na parede de dentro, a normal aponta para o eixo
    let (d, n) = c.distancia(Vec3::new(0.2, 0.0, 0.0));
    assert!((d - 0.06).abs() < 0.005 && n.x < -0.95, "{d} {n:?}");
    let (d, n) = c.distancia(Vec3::new(0.28, 0.0, 0.0));
    assert!(d < -0.01, "dentro da parede: {d} {n:?}");
    let (d, n) = c.distancia(Vec3::new(2.0, 0.0, 0.0));
    assert!((1.55..=1.71).contains(&d) && n.x > 0.95, "longe: {d} {n:?}");
    use std::f32::consts::PI;
    let v = PI * (0.3f32.powi(2) * 0.6 - 0.26f32.powi(2) * 0.56);
    assert!((c.volume() - v).abs() < 0.08 * v, "{} × {v}", c.volume());
    assert!(CampoDistancia::novo(Vec3::ZERO, 0.1, [2; 3], vec![-1.0; 8]).is_err());
    assert!(CampoDistancia::novo(Vec3::ZERO, 0.1, [2; 3], vec![1.0; 7]).is_err());
    assert!(CampoDistancia::novo(Vec3::ZERO, 0.1, [2; 3], vec![f32::NAN; 8]).is_err());
}

/// O recipiente segura o líquido no vão enquanto anda e o derrama virado.
#[test]
fn caneca_carrega_agua_e_derrama_virada() {
    let mut s = cena();
    let m = s.mats.wood;
    let r = 0.035;
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let ini = Vec3::new(-0.105, 0.8, -0.105);
    let ids = spawn_lattice(&mut s.sim, ini, [4, 5, 4], r, t, 0.0);
    let mut pos = Vec3::Y;
    let dentro = |s: &scenes::Scene, pos: Vec3| {
        ids.iter()
            .filter(|&&i| {
                let q = s.sim.particles.pos[i as usize] - pos;
                q.x.hypot(q.z) < 0.27 && q.y > -0.27 && q.y < 0.35
            })
            .count()
    };
    let v = Vec3::new(0.5, 0.0, 0.0);
    for _ in 0..90 {
        s.sim.moveis = vec![com_caneca(m, pos, Quat::IDENTITY, v)];
        s.sim.step();
        pos += v * s.sim.config.dt;
    }
    assert_eq!(dentro(&s, pos), ids.len(), "vazou pela parede");
    let virada = Quat::from_rotation_z(std::f32::consts::PI);
    for _ in 0..60 {
        s.sim.moveis = vec![com_caneca(m, pos, virada, Vec3::ZERO)];
        s.sim.step();
    }
    assert!(dentro(&s, pos) < ids.len() / 4, "não derramou");
}

/// Rápido demais para a parede de 4 cm: a colisão contínua segura.
#[test]
fn nao_atravessa_parede_do_campo() {
    let mut s = cena();
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.adaptive_substeps = false;
    s.sim.config.substeps = 2;
    let m = s.mats.stone;
    let i = solta(&mut s, m, Vec3::ZERO, 0.02, Vec3::X * 40.0);
    let mut recebido = Vec3::ZERO;
    for _ in 0..5 {
        s.sim.moveis = vec![com_caneca(m, Vec3::ZERO, Quat::IDENTITY, Vec3::ZERO)];
        s.sim.step();
        recebido += s.sim.impulsos[0].impulso;
        let p = s.sim.particles.pos[i as usize];
        assert!(p.x.hypot(p.z) < 0.27, "atravessou a parede: {p:?}");
    }
    assert!(recebido.x > 0.0, "sem reação: {recebido:?}");
}

/// O que dorme num recipiente parado acorda quando ele some.
#[test]
fn recipiente_que_some_acorda_o_conteudo() {
    let mut s = cena();
    let m = s.mats.wood;
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let ini = Vec3::new(-0.05, 0.8, -0.05);
    let ids = spawn_lattice(&mut s.sim, ini, [2, 1, 2], 0.05, t, 0.0);
    for _ in 0..240 {
        s.sim.moveis = vec![com_caneca(m, Vec3::Y, Quat::IDENTITY, Vec3::ZERO)];
        s.sim.step();
    }
    assert_eq!(s.sim.total_dormindo() as usize, ids.len(), "não dormiram");
    s.sim.moveis.clear();
    s.sim.step_n(10);
    assert_eq!(s.sim.total_dormindo(), 0, "ninguém acordou");
}

/// Monte de areia: um grão que rola não segura os outros acordados, e tirar o apoio acorda quem está em
/// cima, em cadeia.
#[test]
fn monte_de_areia_dorme_grao_a_grao() {
    let mut s = cena();
    chao(&mut s);
    let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let ids = spawn_lattice(&mut s.sim, Vec3::splat(0.05), [6, 4, 6], 0.05, t, 0.1);
    let n = ids.len() as u32;
    // com 5 s as beiradas ainda escorrem; o miolo já dorme. Depois de assentar, ninguém fica tremendo
    s.sim.step_n(300);
    let d = s.sim.total_dormindo();
    assert!(d > n * 2 / 3, "aos 5 s: {d} de {n}");
    s.sim.step_n(600);
    let d = s.sim.total_dormindo();
    assert!(d > n * 95 / 100, "aos 15 s: {d} de {n}");
    // tira os de baixo: os de cima não ficam no ar
    let baixos: Vec<u32> = ids
        .iter()
        .copied()
        .filter(|&i| s.sim.particles.pos[i as usize].y < 0.08)
        .collect();
    s.sim.despawn_particles(&baixos);
    s.sim.step_n(240);
    for i in s.sim.particles.alive() {
        let x = s.sim.particles.pos[i as usize];
        let apoiado = x.y < 0.06
            || s.sim.particles.alive().any(|j| {
                let y = s.sim.particles.pos[j as usize];
                j != i && y.y < x.y && (x - y).length() < 0.11
            });
        assert!(apoiado, "grão {i} no ar em {x:?}");
    }
}

/// Tanque de lado 2 m com água até cerca de 0,8 m.
fn tanque() -> scenes::Scene {
    let mut s = cena();
    s.sim.config.sono = false;
    chao(&mut s);
    for n in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        colisor(
            &mut s,
            Collider::Plane {
                normal: n,
                offset: -1.0,
            },
        );
    }
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let ini = Vec3::new(-0.95, 0.05, -0.95);
    spawn_lattice(&mut s.sim, ini, [20, 8, 20], 0.05, t, 0.0);
    s.sim.step_n(60);
    s
}

/// Corpo que só sobe e desce, com a massa e a altura dadas: integra a resposta do solver.
fn boiar(
    s: &mut scenes::Scene,
    massa: f32,
    y: &mut f32,
    v: &mut f32,
    passos: u32,
    fundo: f32,
    forma: impl Fn(f32) -> ColisorMovel,
) {
    let dt = s.sim.config.dt;
    for _ in 0..passos {
        let mut m = forma(*y);
        m.velocidade = Vec3::Y * *v;
        s.sim.moveis = vec![m];
        s.sim.step();
        *v += s.sim.impulsos[0].fluido.y / massa - 9.81 * dt;
        *y += *v * dt;
        if *y < fundo {
            (*y, *v) = (fundo, v.max(0.0));
        }
    }
}

/// Apoiada no fundo, sem partícula embaixo, a caixa de madeira sobe e boia; a de pedra fica.
#[test]
fn caixa_no_fundo_sobe_se_for_leve() {
    for (rho, boia) in [(600.0f32, true), (2500.0, false)] {
        let mut s = tanque();
        let meia = 0.25;
        let m = s.mats.wood;
        let (mut y, mut v) = (meia, 0.0);
        boiar(&mut s, rho * 0.125, &mut y, &mut v, 300, meia, |y| {
            ColisorMovel {
                chave: 1,
                shape: caixa(Vec3::Y * y, Vec3::splat(meia)),
                material: m,
                centro: Vec3::Y * y,
                velocidade: Vec3::ZERO,
                angular: Vec3::ZERO,
                pe: false,
                campo: None,
            }
        });
        if boia {
            // 60% do volume submerso: o fundo da caixa fica 0,3 m abaixo da superfície
            assert!(y > meia + 0.15, "a madeira não subiu: {y}");
            assert!(v.abs() < 0.3, "não estabilizou: {v} m/s");
            assert!((s.sim.impulsos[0].submerso - 0.6).abs() < 0.15);
        } else {
            assert!(y < meia + 0.02, "a pedra subiu: {y}");
        }
    }
}

/// Barco oco (caneca de 0,17 m³ por fora) mais pesado que a água que o material desloca: boia pelo ar
/// de dentro e afunda quando se enche.
#[test]
fn barco_oco_boia_e_afunda_ao_encher() {
    let mut s = tanque();
    let m = s.mats.wood;
    let massa = 70.0;
    assert!(massa > 1000.0 * caneca().volume(), "sem o ar, afundaria");
    let (mut y, mut v) = (1.0f32, 0.0f32);
    let forma = |y: f32| com_caneca(m, Vec3::Y * y, Quat::IDENTITY, Vec3::ZERO);
    boiar(&mut s, massa, &mut y, &mut v, 360, 0.3, forma);
    // calado = massa / (ρ π r²) ≈ 0,25 m
    let boiando = y;
    assert!(
        boiando > 0.4 && v.abs() < 0.3,
        "não boiou: {boiando}, {v} m/s"
    );
    // despeja água até a borda
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    for _ in 0..12 {
        let ini = Vec3::new(-0.1, y + 0.4, -0.1);
        spawn_lattice(&mut s.sim, ini, [3, 2, 3], 0.05, t, 0.0);
        boiar(&mut s, massa, &mut y, &mut v, 20, 0.3, forma);
    }
    boiar(&mut s, massa, &mut y, &mut v, 240, 0.3, forma);
    assert!(y < boiando - 0.1, "cheio e ainda boiando: {boiando} → {y}");
}

/// Um corpo rígido que só treme não acorda o que dorme em volta; um que anda devagar, sim.
#[test]
fn tremor_de_colisor_movel_nao_acorda() {
    let (s, n) = bloco_dormindo();
    let rodar = |mover: &dyn Fn(u32) -> (Vec3, Vec3)| {
        let mut sim = s.sim.clone();
        let mut menor = u32::MAX;
        for k in 0..120 {
            let (centro, velocidade) = mover(k);
            sim.moveis = vec![ColisorMovel {
                shape: Collider::Sphere {
                    center: centro,
                    radius: 0.2,
                },
                material: s.mats.wood,
                chave: 7,
                velocidade,
                angular: Vec3::ZERO,
                centro,
                pe: false,
                campo: None,
            }];
            sim.step();
            if k > 0 {
                menor = menor.min(sim.total_dormindo());
            }
        }
        menor
    };
    let c = Vec3::new(0.65, 0.2, 0.2);
    // (o aparecimento dele acorda uma vez; por isso começa longe do bloco)
    let longe = c + Vec3::X * 0.2;
    let tremor = rodar(&|k| {
        let d = if k % 2 == 0 { 1e-4 } else { -1e-4 };
        (longe + Vec3::X * d, Vec3::X * d * 60.0)
    });
    assert_eq!(tremor, n, "o tremor acordou");
    let anda = rodar(&|k| (longe - Vec3::X * 0.005 * k as f32, Vec3::X * -0.3));
    assert_eq!(anda, 0, "o corpo que chega não acordou");
}

/// O passo com listas que vêm do passo anterior é igual, bit a bit, ao de uma simulação restaurada, que
/// refaz tudo.
#[test]
fn listas_reaproveitadas_dao_o_mesmo_passo() {
    let mut s = scenes::bench(1500, 0.3);
    s.sim.config.sono = false;
    s.sim.step_n(200);
    for _ in 0..20 {
        let bytes = postcard::to_allocvec(&s.sim).expect("grava");
        let mut outra: Sim = postcard::from_bytes(&bytes).expect("lê");
        s.sim.step_n(3);
        outra.step_n(3);
        assert_eq!(s.sim.state_hash(), outra.state_hash());
    }
}

/// Centenas de colisores longe não custam nem mudam nada: cada partícula só confere os da célula dela.
#[test]
fn colisores_longe_nao_mudam_o_passo() {
    let rodar = |caixas: i32| {
        let mut s = cena();
        chao(&mut s);
        let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
        spawn_lattice(&mut s.sim, Vec3::splat(0.05), [6, 6, 6], 0.05, t, 0.1);
        let material = s.mats.ground;
        for k in 0..caixas {
            s.sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center: Vec3::new(20.0 + (k % 20) as f32, 0.5, (k / 20) as f32),
                    half: Vec3::splat(0.4),
                    rotation: Quat::IDENTITY,
                },
                material,
            });
        }
        s.sim.step_n(90);
        (s.sim.state_hash(), s.sim.step_stats().colisores_vistos)
    };
    let (a, poucos) = rodar(0);
    let (b, muitos) = rodar(400);
    assert_eq!(a, b);
    assert!(
        muitos <= poucos,
        "testou colisores que não alcança: {poucos} → {muitos}"
    );
}

/// Força do líquido, N, contra uma caixa que anda deitada a `v` m/s dentro de um tanque cheio dele.
fn arrasto_na_caixa(pasta: bool, limite: f32, v: f32) -> f32 {
    let mut s = cena();
    s.sim.config.dt = 1.0 / 240.0;
    s.sim.config.adaptive_substeps = false;
    s.sim.config.substeps = 2;
    chao(&mut s);
    for n in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
        colisor(
            &mut s,
            Collider::Plane {
                normal: n,
                offset: -0.6,
            },
        );
    }
    let id = s.sim.materials.push(MaterialParams {
        density: 1700.0,
        friction: 0.4,
        viscosity: 0.5,
        granular: pasta,
        default_phase: Phase::Liquid,
        rheology: Rheology::new(&[RheologyPoint {
            saturation: 0.0,
            cohesion: 0.0,
            viscosity: 0.5,
            fluidity: 1.0,
            elasticity: 0.0,
            yield_stress: limite,
        }]),
        ..Default::default()
    });
    let centro = Vec3::new(0.0, 0.35, 0.0);
    let half = Vec3::new(0.2, 0.1, 0.2);
    for k in 0..12 * 7 * 12 {
        let c = Vec3::new((k % 12) as f32, (k / 144) as f32, (k / 12 % 12) as f32);
        let x = Vec3::new(-0.55, 0.05, -0.55) + c * 0.1;
        if (x - centro).abs().cmpgt(half + 0.045).any() {
            solta(&mut s, id, x, 0.05, Vec3::ZERO);
        }
    }
    let caixa_a = |v: f32| ColisorMovel {
        chave: 1,
        shape: caixa(centro, half),
        material: id,
        centro,
        velocidade: Vec3::X * v,
        angular: Vec3::ZERO,
        pe: false,
        campo: None,
    };
    for _ in 0..60 {
        s.sim.moveis = vec![caixa_a(0.0)];
        s.sim.step();
    }
    let parada = s.sim.impulsos[0].fluido.x;
    s.sim.moveis = vec![caixa_a(v)];
    s.sim.step();
    (parada - s.sim.impulsos[0].fluido.x) / s.sim.config.dt
}

/// Lama afina quando cede: dez vezes mais rápido não segura dez vezes mais. Um líquido, sim.
#[test]
fn lama_cisalhada_afina_e_nao_prende() {
    let razao = |pasta: bool, limite: f32| {
        let (a, b) = (
            arrasto_na_caixa(pasta, limite, 0.2),
            arrasto_na_caixa(pasta, limite, 2.0),
        );
        println!("pasta {pasta} limite {limite} Pa: {a:.0} N a 0,2 m/s, {b:.0} N a 2 m/s");
        assert!(a > 0.0, "sem arrasto: {a}");
        (b / a, b)
    };
    let (liquido, forca_liquido) = razao(false, 0.0);
    assert!(liquido > 8.0, "{liquido}");
    for limite in [0.0, 200.0] {
        let (r, f) = razao(true, limite);
        assert!(r < 7.0, "limite {limite}: {r}");
        assert!(f < 0.6 * forca_liquido, "limite {limite}: {f} N");
    }
}
