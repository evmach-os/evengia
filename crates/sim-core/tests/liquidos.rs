//! Líquidos em contato com o ambiente: encostam nas paredes e no fundo, nivelam, espalham até uma
//! lâmina fina e se rompem; a lama segura pelo limite de escoamento e gruda. Na CPU e na GPU.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{MaterialId, MaterialParams, Motor, Phase, Rheology, RheologyPoint, Sim, scenes};

const R: f32 = 0.05;

/// Roda o mesmo cenário nos motores disponíveis.
fn nos_motores(f: impl Fn(Motor)) {
    f(Motor::Cpu);
    #[cfg(feature = "gpu")]
    {
        match sim_core::gpu::enable_shared(true) {
            Ok(_) => f(Motor::Gpu),
            Err(sim_core::gpu::GpuError::NoAdapter(e)) => eprintln!("sem GPU, só na CPU: {e}"),
            Err(e) => panic!("a GPU existe mas o solver não abriu: {e}"),
        }
    }
}

fn cena(motor: Motor) -> scenes::Scene {
    let mut s = scenes::empty(Dim::D3, 9);
    s.sim.config.substeps = 8;
    s.sim.config.iterations = 1;
    s.sim.config.sono = false;
    s.sim.definir_motor(motor);
    s
}

fn plano(s: &mut scenes::Scene, normal: Vec3, offset: f32) {
    let material = s.mats.ground;
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Plane { normal, offset },
        material,
    });
}

/// Caixa aberta em cima, de 0 a `l` em X e Z.
fn caixa(s: &mut scenes::Scene, l: f32) {
    plano(s, Vec3::Y, 0.0);
    plano(s, Vec3::X, 0.0);
    plano(s, Vec3::Z, 0.0);
    plano(s, Vec3::NEG_X, -l);
    plano(s, Vec3::NEG_Z, -l);
}

/// Lama com o limite de escoamento dado, Pa.
fn lama(s: &mut scenes::Scene, limite: f32) -> MaterialId {
    s.sim.materials.push(MaterialParams {
        density: 1700.0,
        friction: 0.4,
        adhesion: 500.0,
        default_phase: Phase::Liquid,
        rheology: Rheology::new(&[RheologyPoint {
            viscosity: 0.65,
            fluidity: 1.0,
            yield_stress: limite,
            ..Default::default()
        }]),
        ..Default::default()
    })
}

fn bloco(s: &mut scenes::Scene, m: MaterialId, ini: Vec3, n: [u32; 3]) -> Vec<u32> {
    let t = particle_of(&s.sim, m, BodyId::NONE);
    spawn_lattice(&mut s.sim, ini, n, R, t, 0.02)
}

fn topo(sim: &Sim) -> f32 {
    let p = &sim.particles;
    p.alive()
        .map(|i| p.pos[i as usize].y + R)
        .fold(0.0, f32::max)
}

/// Altura do líquido em torno de `(x, z)`: o volume das partículas da vizinhança sobre a área dela.
fn altura(sim: &Sim, x: [f32; 2], z: [f32; 2]) -> f32 {
    let p = &sim.particles;
    let n = p
        .alive()
        .filter(|&i| {
            let q = p.pos[i as usize];
            (x[0]..x[1]).contains(&q.x) && (z[0]..z[1]).contains(&q.z)
        })
        .count();
    n as f32 * (2.0 * R).powi(3) / ((x[1] - x[0]) * (z[1] - z[0]))
}

#[test]
fn recipiente_encosta_e_nivela_ate_o_canto() {
    nos_motores(|motor| {
        let mut s = cena(motor);
        let l = 1.2;
        caixa(&mut s, l);
        let m = s.mats.water;
        let n = bloco(&mut s, m, Vec3::splat(R), [6, 14, 12]).len();
        s.sim.step_n(900);
        let p = &s.sim.particles;
        // folga da camada encostada em cada face: distância do centro além de um raio
        let folga = |d: &dyn Fn(Vec3) -> f32| {
            let v: Vec<f32> = p
                .alive()
                .map(|i| p.pos[i as usize])
                .filter(|q| q.y < 0.5)
                .map(d)
                .filter(|&d| d < 2.0 * R)
                .map(|d| (d - R) / R)
                .collect();
            assert!(v.len() > 40, "ninguém encostado: {}", v.len());
            v.iter().sum::<f32>() / v.len() as f32
        };
        let faces = [
            folga(&|q| q.y),
            folga(&|q| q.x),
            folga(&|q| l - q.x),
            folga(&|q| q.z),
            folga(&|q| l - q.z),
        ];
        // superfície: as partículas de cima em nove regiões, dos cantos ao meio
        let mut cima = Vec::new();
        for a in 0..3 {
            for b in 0..3 {
                let t = l / 3.0;
                let mut y: Vec<f32> = p
                    .alive()
                    .map(|i| p.pos[i as usize])
                    .filter(|q| (q.x / t) as i32 == a && (q.z / t) as i32 == b)
                    .map(|q| q.y)
                    .collect();
                y.sort_by(|a, b| b.total_cmp(a));
                let k = 12.min(y.len());
                cima.push(y[..k].iter().sum::<f32>() / k as f32);
            }
        }
        let media = cima.iter().sum::<f32>() / 9.0;
        let desvio = cima.iter().map(|y| (y - media).abs()).fold(0.0, f32::max) / R;
        let cheio = n as f32 * (2.0 * R).powi(3) / (l * l);
        println!(
            "{motor:?} folgas {faces:.2?} raios; desvio {desvio:.2} raio; superfície {:.3} m, volume {cheio:.3} m; topo {:.3}",
            media + R,
            topo(&s.sim)
        );
        for f in faces {
            assert!(f.abs() < 0.25, "folga {f:.2} raio ({motor:?})");
        }
        assert!(
            desvio < 0.3,
            "superfície torta: {desvio:.2} raio ({motor:?})"
        );
        assert!(
            (media + R - cheio).abs() < 0.1 * cheio,
            "volume: superfície a {:.3} m, esperado {cheio:.3} ({motor:?})",
            media + R
        );
        assert!(
            topo(&s.sim) < cheio + 3.0 * R,
            "subiu na parede ({motor:?})"
        );
    });
}

#[test]
fn poca_de_agua_abre_ate_a_lamina() {
    nos_motores(|motor| {
        let mut s = cena(motor);
        plano(&mut s, Vec3::Y, 0.0);
        let m = s.mats.water;
        bloco(&mut s, m, Vec3::splat(R), [8, 8, 8]);
        s.sim.step_n(480);
        let t = topo(&s.sim) / (2.0 * R);
        println!("{motor:?} poça: {t:.2} camadas");
        assert!(t <= 1.5, "a poça não abriu: {t:.2} camadas ({motor:?})");
    });
}

#[test]
fn agua_preenche_os_baixos() {
    nos_motores(|motor| {
        let mut s = cena(motor);
        // vale em V de 20 graus com duas pontas fechadas
        let (sn, cs) = 20f32.to_radians().sin_cos();
        plano(&mut s, Vec3::new(sn, cs, 0.0), 0.0);
        plano(&mut s, Vec3::new(-sn, cs, 0.0), 0.0);
        plano(&mut s, Vec3::Z, 0.0);
        plano(&mut s, Vec3::NEG_Z, -0.6);
        let m = s.mats.water;
        // solta no alto da encosta
        bloco(&mut s, m, Vec3::new(1.0, 0.6, R), [8, 6, 6]);
        s.sim.step_n(900);
        let p = &s.sim.particles;
        // 0,288 m³ em 0,6 m de comprimento: superfície a √(0,48 · tan 20°) = 0,42 m
        let fora = p
            .alive()
            .filter(|&i| p.pos[i as usize].y > 0.42 + R)
            .count();
        let n = p.alive_count();
        let x = p.alive().map(|i| p.pos[i as usize].x).sum::<f32>() / n as f32;
        println!("{motor:?} vale: {fora} de {n} no alto, centro em {x:.3} m");
        assert!(
            fora * 50 < n,
            "{fora} de {n} ficaram na encosta ({motor:?})"
        );
        assert!(x.abs() < 0.1, "não assentou no fundo: {x:.3} m ({motor:?})");
    });
}

#[test]
fn monte_de_lama_para_no_limite_de_escoamento_e_a_borda_afina() {
    nos_motores(|motor| {
        let raio_e_perfil = |limite: f32| {
            let mut s = cena(motor);
            plano(&mut s, Vec3::Y, 0.0);
            let m = lama(&mut s, limite);
            bloco(&mut s, m, Vec3::new(-0.45, R, -0.45), [10, 10, 10]);
            s.sim.step_n(600);
            let p = &s.sim.particles;
            let ds = |s: &Sim| -> Vec<f32> {
                let p = &s.particles;
                p.alive()
                    .map(|i| p.pos[i as usize].with_y(0.0).length())
                    .collect()
            };
            let mut d = ds(&s.sim);
            d.sort_by(f32::total_cmp);
            let raio = d[d.len() * 98 / 100];
            // altura por anel: volume sobre área
            let anel = |a: f32, b: f32| {
                let n = d.iter().filter(|&&q| q >= a && q < b).count() as f32;
                n * (2.0 * R).powi(3) / (std::f32::consts::PI * (b * b - a * a))
            };
            let perfil = [0.0, 0.25, 0.5, 0.75].map(|k| anel(k * raio, (k + 0.25) * raio));
            let v =
                p.alive().map(|i| p.vel[i as usize].length()).sum::<f32>() / p.alive_count() as f32;
            println!("{motor:?} lama {limite} Pa: raio {raio:.2} m, perfil {perfil:.3?}, v {v:.4}");
            (raio, perfil, v)
        };
        let (rm, mole, _) = raio_e_perfil(100.0);
        let (rd, dura, v) = raio_e_perfil(1500.0);
        assert!(
            rm > 1.2 * rd,
            "o limite não muda o espalhamento ({motor:?})"
        );
        assert!(mole[0] < dura[0]);
        assert!(v < 0.02, "a lama grossa não parou: {v:.3} m/s ({motor:?})");
        // Bingham: perfil de repouso h(x) = √(2 τ (L − x) / (ρ g))
        let teoria = (2.0 * 1500.0 * rd / (1700.0 * 9.81)).sqrt();
        assert!(
            (0.5..=1.8).contains(&(dura[0] / teoria)),
            "altura no meio {:.3} m, teoria {teoria:.3} ({motor:?})",
            dura[0]
        );
        assert!(
            dura[3] < 0.6 * dura[0],
            "a borda não afina: {dura:.3?} ({motor:?})"
        );
    });
}

#[test]
fn camada_de_lama_no_declive_segue_o_limite_de_escoamento() {
    nos_motores(|motor| {
        let descida = |graus: f32| {
            let mut s = cena(motor);
            plano(&mut s, Vec3::Y, 0.0);
            plano(&mut s, Vec3::Z, 0.0);
            plano(&mut s, Vec3::NEG_Z, -0.6);
            // o declive é a gravidade inclinada
            let (sn, cs) = graus.to_radians().sin_cos();
            s.sim.config.gravity = Vec3::new(9.81 * sn, -9.81 * cs, 0.0);
            let m = lama(&mut s, 1000.0);
            let ids = bloco(&mut s, m, Vec3::new(0.0, R, R), [20, 3, 6]);
            let x = |s: &Sim| {
                ids.iter()
                    .map(|&i| s.particles.pos[i as usize].x)
                    .sum::<f32>()
                    / ids.len() as f32
            };
            s.sim.step_n(60);
            let a = x(&s.sim);
            s.sim.step_n(120);
            x(&s.sim) - a
        };
        // camada de 0,3 m: ρ g H sen θ = 1000 Pa em 11,5 graus
        let (manso, forte) = (descida(5.0), descida(30.0));
        println!("{motor:?} declive: 5 graus {manso:.3} m, 30 graus {forte:.3} m em 2 s");
        assert!(
            manso < 0.05,
            "escorreu abaixo do limite: {manso:.3} m ({motor:?})"
        );
        assert!(
            forte > 0.3,
            "não escorreu acima do limite: {forte:.3} m ({motor:?})"
        );
    });
}

#[test]
fn lama_gruda_na_parede_e_agua_escorre() {
    nos_motores(|motor| {
        let queda = |lama_: bool| {
            let mut s = cena(motor);
            plano(&mut s, Vec3::X, 0.0);
            let r = 0.02;
            let m = if lama_ {
                let m = lama(&mut s, 1500.0);
                s.sim.materials.params[m.index()].adhesion = 1200.0;
                m
            } else {
                s.mats.water
            };
            let t = particle_of(&s.sim, m, BodyId::NONE);
            let ids = spawn_lattice(&mut s.sim, Vec3::new(r, 5.0, 0.0), [1, 5, 5], r, t, 0.0);
            s.sim.step_n(30);
            let y = ids
                .iter()
                .map(|&i| s.sim.particles.pos[i as usize].y)
                .sum::<f32>();
            5.0 + 4.0 * r - y / ids.len() as f32
        };
        let (l, a) = (queda(true), queda(false));
        println!("{motor:?} parede: lama desceu {l:.3} m, água {a:.3} m em 0,5 s");
        assert!(l < 0.1, "a lama não grudou: {l:.3} m ({motor:?})");
        assert!(a > 0.8, "a água grudou: {a:.3} m ({motor:?})");
    });
}

#[test]
fn gota_que_cai_se_rompe() {
    nos_motores(|motor| {
        let mut s = cena(motor);
        plano(&mut s, Vec3::Y, 0.0);
        let m = s.mats.water;
        let ids = bloco(&mut s, m, Vec3::new(0.0, 1.5, 0.0), [4, 4, 4]);
        s.sim.step_n(90);
        let p = &s.sim.particles;
        let c = ids.iter().map(|&i| p.pos[i as usize]).sum::<Vec3>() / ids.len() as f32;
        let longe = ids
            .iter()
            .filter(|&&i| (p.pos[i as usize] - c).with_y(0.0).length() > 0.5)
            .count();
        println!("{motor:?} gota: {longe} de {} a mais de 0,5 m", ids.len());
        assert!(longe * 3 > ids.len(), "a gota ficou inteira ({motor:?})");
    });
}

#[test]
fn altura_de_um_canto_e_igual_a_do_meio() {
    let mut s = cena(Motor::Cpu);
    caixa(&mut s, 1.0);
    let m = s.mats.water;
    bloco(&mut s, m, Vec3::splat(R), [10, 5, 10]);
    s.sim.step_n(400);
    let canto = altura(&s.sim, [0.0, 0.3], [0.0, 0.3]);
    let meio = altura(&s.sim, [0.35, 0.65], [0.35, 0.65]);
    println!("volume por área: canto {canto:.3} m, meio {meio:.3} m");
    assert!((canto - meio).abs() < 0.2 * meio);
}

/// Fresta no meio do fundo de um tanque com 0,9 m de água: segura enquanto é mais estreita que a gota e
/// vaza quando é mais larga.
#[test]
fn fresta_menor_que_a_gota_segura() {
    nos_motores(|motor| {
        for (largura, vaza) in [(0.0, false), (1.9 * R, false), (2.5 * R, true)] {
            let mut s = cena(motor);
            let (l, e) = (0.4, 0.1);
            let material = s.mats.stone;
            let meia = 0.5 * (l + 2.0 * e);
            let lado = 0.5 * largura + meia;
            let p = l + e;
            for (center, half) in [
                (Vec3::new(-lado, -e, 0.0), Vec3::new(meia, e, 2.0 * meia)),
                (Vec3::new(lado, -e, 0.0), Vec3::new(meia, e, 2.0 * meia)),
                (Vec3::new(p, 0.5, 0.0), Vec3::new(e, 0.7, 2.0 * meia)),
                (Vec3::new(-p, 0.5, 0.0), Vec3::new(e, 0.7, 2.0 * meia)),
                (Vec3::new(0.0, 0.5, p), Vec3::new(2.0 * meia, 0.7, e)),
                (Vec3::new(0.0, 0.5, -p), Vec3::new(2.0 * meia, 0.7, e)),
            ] {
                s.sim.colliders.push(StaticCollider {
                    shape: Collider::Box {
                        center,
                        half,
                        rotation: glam::Quat::IDENTITY,
                    },
                    material,
                });
            }
            let agua = s.mats.water;
            bloco(&mut s, agua, Vec3::new(-l + R, R, -l + R), [8, 9, 8]);
            while s.sim.time < 6.0 {
                s.sim.step();
            }
            let p = &s.sim.particles;
            let fora = p.alive().filter(|&i| p.pos[i as usize].y < -R).count();
            println!("{motor:?} fresta {:.1} r: {fora} fora", largura / R);
            assert_eq!(fora > 0, vaza, "{motor:?} {largura}: {fora} fora");
        }
    });
}

/// Tempo, s, para a água de um tanque de 0,8 m cair para um quarto por um ralo de 0,3 m no fundo.
fn tempo_do_ralo(motor: Motor, adesao: f32) -> f32 {
    let mut s = cena(motor);
    for (n, d) in [
        (Vec3::X, -0.4),
        (Vec3::NEG_X, -0.4),
        (Vec3::Z, -0.4),
        (Vec3::NEG_Z, -0.4),
    ] {
        plano(&mut s, n, d);
    }
    let material = s.mats.ground;
    for (center, half) in [
        (Vec3::new(-0.4, -0.05, 0.0), Vec3::new(0.25, 0.05, 0.6)),
        (Vec3::new(0.4, -0.05, 0.0), Vec3::new(0.25, 0.05, 0.6)),
        (Vec3::new(0.0, -0.05, -0.4), Vec3::new(0.16, 0.05, 0.25)),
        (Vec3::new(0.0, -0.05, 0.4), Vec3::new(0.16, 0.05, 0.25)),
    ] {
        s.sim.colliders.push(StaticCollider {
            shape: Collider::Box {
                center,
                half,
                rotation: glam::Quat::IDENTITY,
            },
            material,
        });
    }
    let mut agua = *s.sim.materials.get(s.mats.water);
    agua.adhesion = adesao;
    let m = s.sim.materials.push(agua);
    let todas = bloco(&mut s, m, Vec3::new(-0.35, 0.05, -0.35), [8, 8, 8]);
    for passo in 1..=600 {
        s.sim.step();
        let p = &mut s.sim.particles;
        let mut dentro = 0;
        for &i in &todas {
            if p.is_alive(i) {
                let y = p.pos[i as usize].y;
                dentro += usize::from(y > 0.0);
                if y < -0.6 {
                    p.kill(i);
                }
            }
        }
        if dentro * 4 <= todas.len() {
            return passo as f32 * s.sim.config.dt;
        }
    }
    f32::INFINITY
}

/// A água gruda com poucos pascals; contra o peso da coluna isso não atrasa um ralo.
#[test]
fn aderencia_da_agua_nao_segura_o_ralo() {
    nos_motores(|motor| {
        let t = [0.0, 0.001, 5.0].map(|a| tempo_do_ralo(motor, a));
        println!("{motor:?} ralo, aderência 0, 0,001 e 5 Pa: {t:.3?} s");
        for x in &t[1..] {
            assert!((x / t[0] - 1.0).abs() < 0.1, "{motor:?}: {t:?} s");
        }
    });
}
