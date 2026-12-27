//! Ilha rápida automática: só quem anda depressa, e o que toca, roda com mais subpassos; o resultado é o de rodar
//! tudo com mais subpassos, e o resto do mundo nem percebe.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::collider::{Collider, StaticCollider};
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

fn plano(sim: &mut Sim, material: sim_core::MaterialId, normal: Vec3, offset: f32) {
    let shape = Collider::Plane { normal, offset };
    sim.colliders.push(StaticCollider { shape, material });
}

/// Um muro de pedra parado no chão e um bloco de madeira que vai bater nele a `v` m/s. `uniforme`: o mundo todo
/// com 32 subpassos, a referência.
fn batida(motor: Motor, v: f32, uniforme: bool) -> (Sim, Vec<u32>, Vec<u32>) {
    let mut s = scenes::empty(Dim::D3, 9);
    plano(&mut s.sim, s.mats.ground, Vec3::Y, 0.0);
    s.sim.definir_motor(motor);
    s.sim.config.substeps = if uniforme { 32 } else { 4 };
    s.sim.config.max_substeps = 32;
    let t = particle_of(&s.sim, s.mats.stone, BodyId(1));
    let muro = spawn_rigid_block(&mut s.sim, Vec3::splat(R), [4, 8, 8], R, t, 1.0, None);
    let t = particle_of(&s.sim, s.mats.wood, BodyId(2));
    let em = Vec3::new(-1.5, 0.3, 0.25);
    let bloco = spawn_rigid_block(&mut s.sim, em, [3, 3, 3], R, t, 1.0, None);
    for &i in &bloco.particles {
        s.sim.particles.vel[i as usize] = Vec3::X * v;
    }
    (s.sim, muro.particles, bloco.particles)
}

fn centro(sim: &Sim, ids: &[u32]) -> Vec3 {
    ids.iter()
        .map(|&i| sim.particles.pos[i as usize])
        .sum::<Vec3>()
        / ids.len() as f32
}

/// (energia cinética, quantidade de movimento em X).
fn movimento(sim: &Sim) -> (f32, f32) {
    let p = &sim.particles;
    p.alive()
        .map(|i| i as usize)
        .filter(|&i| p.inv_mass[i] > 0.0)
        .fold((0.0, 0.0), |(e, q), i| {
            let m = 1.0 / p.inv_mass[i];
            (e + 0.5 * m * p.vel[i].length_squared(), q + m * p.vel[i].x)
        })
}

#[test]
fn so_o_que_anda_depressa_sobe() {
    for motor in motores() {
        let (mut s, muro, bloco) = batida(motor, 20.0, false);
        s.step_n(2);
        let m = s.metrics();
        println!(
            "{motor:?}: mundo {} subpassos, ilha {}",
            m.substeps, m.subpassos_ilhas
        );
        assert_eq!(m.substeps, 4, "{motor:?}: o mundo subiu junto");
        assert!(m.subpassos_ilhas >= 16, "{motor:?}: {}", m.subpassos_ilhas);
        // parado e longe, o muro não sente nada
        let mut so = batida(motor, 0.0, false).0;
        bloco.iter().for_each(|&i| so.despawn_particle(i));
        so.step_n(2);
        let d = muro
            .iter()
            .map(|&i| s.particles.pos[i as usize] - so.particles.pos[i as usize]);
        let d = d.map(Vec3::length).fold(0.0, f32::max);
        assert!(d < 1e-4, "{motor:?}: o muro andou {d}");
    }
}

/// Um muro parado afunda uns milímetros no chão, e o chão o devolve. Mudar o número de subpassos muda quanto ele
/// afunda, mas desfazer isso não o lança: nem mudando o mundo todo (o que um objeto rápido e longe provoca sem as
/// ilhas), nem só a ilha dele.
#[test]
fn mudar_de_subpassos_nao_empurra() {
    for motor in motores() {
        for (caso, ilha) in [("mundo", false), ("ilha", true)] {
            let (mut s, muro, bloco) = batida(motor, 0.0, false);
            bloco.iter().for_each(|&i| s.despawn_particle(i));
            // dormindo, nada o moveria
            s.config.tempo_sono = 1e3;
            s.step_n(30);
            let y0 = centro(&s, &muro).y;
            let (mut v, mut sobe) = (0.0f32, 0.0f32);
            for k in 0..60 {
                // vai e volta: 4, 24, 4
                let n = if (10..40).contains(&k) { 24 } else { 4 };
                if ilha {
                    s.definir_subpassos(BodyId(1), n);
                } else {
                    s.config.substeps = n;
                }
                s.step();
                let u = muro.iter().map(|&i| s.particles.vel[i as usize].y);
                v = v.max(u.fold(0.0, f32::max));
                sobe = sobe.max(centro(&s, &muro).y - y0);
            }
            println!(
                "{motor:?} {caso}: o muro sobe a {v:.3} m/s no máximo, {:.2} mm",
                sobe * 1e3
            );
            // o que ele tinha afundado, e a velocidade que a gravidade dá num passo
            assert!(v < 9.81 / 60.0, "{motor:?} {caso}: {v} m/s");
            assert!(sobe < 0.05 * R, "{motor:?} {caso}: {sobe} m");
        }
    }
}

/// O mesmo ensaio com um monte de areia. Defeito conhecido, anterior às ilhas: ao mudar de subpassos um grão salta, com
/// energia que ninguém deu (3,6 m/s e 543 mm na CPU, 1,9 m/s e 212 mm na placa; sem mudar, 2 e 0,1 mm).
#[test]
#[ignore = "defeito conhecido: o monte de grãos salta ao mudar de subpassos"]
fn mudar_de_subpassos_nao_lanca_grao_do_monte() {
    for motor in motores() {
        let mede = |muda: bool| {
            let mut s = scenes::empty(Dim::D3, 9);
            plano(&mut s.sim, s.mats.ground, Vec3::Y, 0.0);
            let mut s = (s.sim, s.mats.sand);
            s.0.definir_motor(motor);
            s.0.config.substeps = 4;
            s.0.config.tempo_sono = 1e3;
            let t = particle_of(&s.0, s.1, BodyId::NONE);
            spawn_lattice(&mut s.0, Vec3::splat(R), [8, 5, 8], R, t, 0.01);
            let s = &mut s.0;
            s.step_n(300);
            let y0 = s.particles.pos.clone();
            let (mut v, mut sobe) = (0.0f32, 0.0f32);
            for k in 0..60 {
                s.config.substeps = if muda && (10..40).contains(&k) { 24 } else { 4 };
                s.step();
                for (i, y0) in y0.iter().enumerate() {
                    v = v.max(s.particles.vel[i].y);
                    sobe = sobe.max(s.particles.pos[i].y - y0.y);
                }
            }
            (v, sobe)
        };
        let ((v, sobe), (v0, sobe0)) = (mede(true), mede(false));
        println!(
            "{motor:?} monte: um grão sobe a {v:.3} m/s no máximo, {:.2} mm (sem mudar: {v0:.3} m/s, {:.2} mm)",
            sobe * 1e3,
            sobe0 * 1e3
        );
        assert!(sobe < R, "{motor:?}: um grão sobe {sobe} m");
    }
}

/// Inclinação do muro, em graus: quanto a aresta que nasceu de pé saiu da vertical.
fn inclina(sim: &Sim, muro: &[u32], de_pe: (usize, usize)) -> f32 {
    let em = |k: usize| sim.particles.pos[muro[k] as usize];
    let v = (em(de_pe.1) - em(de_pe.0)).normalize_or_zero();
    v.y.clamp(-1.0, 1.0).acos().to_degrees()
}

/// Bater num corpo da taxa lenta: não atravessa, não ganha energia e, depois de assentar, o muro para onde pararia com
/// tudo a 32 subpassos. No meio da batida ele balança sobre a quina, e o centro diria a fase do balanço, não o empurrão.
#[test]
fn batida_entre_taxas_diferentes() {
    for motor in motores() {
        for v in [10.0, 25.0, 40.0] {
            let rodar = |uniforme: bool| {
                let (mut s, muro, bloco) = batida(motor, v, uniforme);
                let e0 = movimento(&s).0;
                let (mut e_max, mut frente) = (0.0f32, f32::MIN);
                for k in 0..300 {
                    s.step();
                    if k < 40 {
                        e_max = e_max.max(movimento(&s).0);
                        frente = frente.max(centro(&s, &bloco).x - centro(&s, &muro).x);
                    }
                }
                assert!(s.particles.pos.iter().all(|x| x.is_finite()));
                (e_max / e0, frente, centro(&s, &muro))
            };
            let (a, b) = (rodar(false), rodar(true));
            println!(
                "{motor:?} {v} m/s: energia máxima {:.3} (tudo a 32: {:.3}), muro em {:.3} ({:.3})",
                a.0, b.0, a.2, b.2
            );
            assert!(a.1 < 0.0, "{motor:?} {v}: atravessou o muro");
            assert!(
                a.0 < 1.02_f32.max(b.0 + 0.02),
                "{motor:?} {v}: ganhou energia {}",
                a.0
            );
            assert!(
                (a.2 - b.2).length() < 0.03,
                "{motor:?} {v}: muro {} {}",
                a.2,
                b.2
            );
        }
    }
}

/// Defeito conhecido: com poucos subpassos a base segura demais, e o muro balança o dobro do que devia; perto de 42 m/s
/// ele tomba, e com tudo a 32 subpassos fica de pé.
#[test]
#[ignore = "defeito conhecido: batida rápida entre taxas faz o muro balançar demais e tombar"]
fn batida_rapida_nao_tomba_o_muro() {
    for motor in motores() {
        for v in [40.0, 42.0] {
            let pico = |uniforme: bool| {
                let (mut s, muro, _) = batida(motor, v, uniforme);
                let x = |k: usize| s.particles.pos[muro[k] as usize];
                let alto = (0..muro.len())
                    .find(|&k| (x(k) - x(0)).with_y(0.0).length() < 1e-4 && x(k).y - x(0).y > 0.6)
                    .expect("aresta de pé");
                let mut pico = 0.0f32;
                for _ in 0..300 {
                    s.step();
                    pico = pico.max(inclina(&s, &muro, (0, alto)));
                }
                pico
            };
            let (a, b) = (pico(false), pico(true));
            println!("{motor:?} {v} m/s: inclina {a:.1} graus (tudo a 32: {b:.1})");
            assert!(a < b + 4.0, "{motor:?} {v}: {a} contra {b} graus");
        }
    }
}

/// Cai depressa na água, com a ilha rápida entre águas lentas, e assenta na mesma linha do mundo inteiro com os mesmos
/// subpassos da ilha, passo a passo. A linha em si muda com o número de subpassos, com ou sem ilhas, e por isso uma
/// referência toda a 32 mediria outra coisa.
#[test]
fn bloco_que_mergulha_boia_na_mesma_linha() {
    for motor in motores() {
        // `iguais`: os subpassos de cada passo, para o mundo todo
        let rodar = |iguais: Option<&[u32]>| {
            let mut s = scenes::empty(Dim::D3, 5);
            for (n, o) in [
                (Vec3::Y, 0.0),
                (Vec3::X, -0.8),
                (Vec3::NEG_X, -0.8),
                (Vec3::Z, -0.8),
                (Vec3::NEG_Z, -0.8),
            ] {
                plano(&mut s.sim, s.mats.ground, n, o);
            }
            s.sim.definir_motor(motor);
            s.sim.config.substeps = 4;
            s.sim.config.max_substeps = 32;
            s.sim.config.adaptive_substeps = iguais.is_none();
            let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
            let ini = Vec3::new(R - 0.8, R, R - 0.8);
            spawn_lattice(&mut s.sim, ini, [16, 8, 16], R, t, 0.01);
            let t = particle_of(&s.sim, s.mats.wood, BodyId(2));
            let em = Vec3::new(-0.2, 1.4, -0.2);
            let b = spawn_rigid_block(&mut s.sim, em, [5, 4, 5], R, t, 1.0, None).particles;
            for &i in &b {
                s.sim.particles.vel[i as usize] = Vec3::Y * -10.0;
            }
            let (mut y, mut subs) = (0.0, Vec::new());
            for k in 0..480 {
                if let Some(v) = iguais {
                    s.sim.config.substeps = v[k];
                }
                s.sim.step();
                subs.push(s.sim.metrics().subpassos_ilhas);
                if k >= 420 {
                    y += centro(&s.sim, &b).y / 60.0;
                }
            }
            (y, subs)
        };
        let (a, subs) = rodar(None);
        assert!(subs.iter().any(|&n| n > 4), "{motor:?}: nenhuma ilha subiu");
        let b = rodar(Some(&subs)).0;
        println!("{motor:?}: assenta a {a:.3} m; o mundo todo com os mesmos subpassos, {b:.3}");
        assert!((a - b).abs() < 0.04, "{motor:?}: {a} {b}");
    }
}

#[test]
fn deterministica_e_igual_depois_de_salvar() {
    let rodar = |threads: usize, salvar: bool| {
        let t = rayon::ThreadPoolBuilder::new().num_threads(threads).build();
        t.expect("threads").install(|| {
            let (mut s, ..) = batida(Motor::Cpu, 25.0, false);
            // no meio da batida
            s.step_n(4);
            if salvar {
                let foto = postcard::to_allocvec(&s).expect("serializa");
                s = postcard::from_bytes(&foto).expect("desserializa");
            }
            s.step_n(30);
            s.state_hash()
        })
    };
    let um = rodar(1, false);
    assert_eq!(um, rodar(7, false), "threads");
    assert_eq!(um, rodar(4, true), "salvo no meio");
}
