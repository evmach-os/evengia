//! Água e areia que dormem atrás de uma comporta acordam e correm quando ela abre, com o mesmo resultado de
//! quem abre cedo. Na CPU e na GPU.

use glam::{Quat, Vec3};
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::BodyId;
use sim_core::sim::Dim;
use sim_core::{
    ColisorMovel, MaterialId, MaterialParams, Motor, Phase, Rheology, RheologyPoint, Sim, scenes,
};

const R: f32 = 0.1;
const DT: f32 = 1.0 / 60.0;
/// Meia largura da caixa por dentro.
const L: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Abertura {
    /// Desliza para cima em 0,8 s.
    Desliza,
    /// Some de um passo para o outro.
    Some,
}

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

fn parede(s: &mut scenes::Scene, center: Vec3, half: Vec3) {
    let material = s.mats.stone;
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center,
            half,
            rotation: Quat::IDENTITY,
        },
        material,
    });
}

/// Caixa alta de 216 partículas com uma parede (`fundo == false`) ou o fundo que se abre.
fn caixa(motor: Motor, fundo: bool, areia: bool) -> (Sim, MaterialId) {
    let mut s = scenes::empty(Dim::D3, 4);
    s.sim.config.dt = DT;
    s.sim.config.substeps = 5;
    s.sim.definir_motor(motor);
    let e = 0.1;
    let (y, h) = (1.0, 1.2);
    if !fundo {
        parede(
            &mut s,
            Vec3::new(0.0, -e, 0.0),
            Vec3::new(L + 2.0 * e, e, L + 2.0 * e),
        );
        // a boca: 0,8 m de altura, uma fileira de coluna de cada lado
        parede(
            &mut s,
            Vec3::new(L + e, y + 0.8, 0.0),
            Vec3::new(e, h - 0.2, L + 2.0 * e),
        );
        for z in [-L, L] {
            parede(&mut s, Vec3::new(L + e, 0.4, z), Vec3::new(e, 0.6, 0.15));
        }
    } else {
        parede(
            &mut s,
            Vec3::new(L + e, y, 0.0),
            Vec3::new(e, h, L + 2.0 * e),
        );
    }
    parede(
        &mut s,
        Vec3::new(-L - e, y, 0.0),
        Vec3::new(e, h, L + 2.0 * e),
    );
    parede(
        &mut s,
        Vec3::new(0.0, y, L + e),
        Vec3::new(L + 2.0 * e, h, e),
    );
    parede(
        &mut s,
        Vec3::new(0.0, y, -L - e),
        Vec3::new(L + 2.0 * e, h, e),
    );
    let m = if areia { s.mats.sand } else { s.mats.water };
    let t = particle_of(&s.sim, m, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::splat(R) - Vec3::new(L, 0.0, L),
        [6, 6, 6],
        R,
        t,
        0.02,
    );
    (s.sim, s.mats.wood)
}

fn comporta(fundo: bool, material: MaterialId, abriu: f32, a: Abertura) -> Vec<ColisorMovel> {
    let v = if abriu > 0.0 && abriu < 0.8 {
        1.25
    } else {
        0.0
    };
    if a == Abertura::Some && abriu > 0.0 {
        return Vec::new();
    }
    let anda = 1.25 * abriu.clamp(0.0, 0.8);
    let (centro, half, dir) = if fundo {
        // alçapão: corre para o lado, até sair de baixo
        (
            Vec3::new(0.0, -0.06, 0.0),
            Vec3::new(L + 0.2, 0.06, L + 0.2),
            Vec3::X * 1.7,
        )
    } else {
        (
            Vec3::new(L + 0.26, 0.5, 0.0),
            Vec3::new(0.06, 0.55, 0.55),
            Vec3::Y,
        )
    };
    let centro = centro + dir * anda;
    vec![ColisorMovel {
        shape: Collider::Box {
            center: centro,
            half,
            rotation: Quat::IDENTITY,
        },
        material,
        chave: 9,
        velocidade: dir * v,
        angular: Vec3::ZERO,
        centro,
        pe: false,
        campo: None,
    }]
}

fn dentro(sim: &Sim) -> usize {
    let p = &sim.particles;
    p.alive()
        .filter(|&i| {
            let x = p.pos[i as usize];
            x.x < L + 0.05 && x.y > -0.05
        })
        .count()
}

/// Abre aos `quando` s e devolve (dormindo ao abrir, dentro 6 s depois).
fn abrir(motor: Motor, fundo: bool, areia: bool, quando: f32, a: Abertura) -> (u32, usize) {
    let (mut s, m) = caixa(motor, fundo, areia);
    let (mut t, mut dormiam) = (0.0f32, 0);
    while t < quando + 6.0 {
        s.moveis = comporta(fundo, m, t - quando, a);
        if t <= quando {
            dormiam = s.total_dormindo();
        }
        s.step();
        t += DT;
    }
    (dormiam, dentro(&s))
}

fn conferir(fundo: bool, areia: bool) {
    nos_motores(|motor| {
        for a in [Abertura::Desliza, Abertura::Some] {
            let (_, cedo) = abrir(motor, fundo, areia, 0.5, a);
            for quando in [6.0, 15.0] {
                let (dormiam, tarde) = abrir(motor, fundo, areia, quando, a);
                println!(
                    "{motor:?} {a:?} fundo {fundo} areia {areia}, aos {quando} s: {dormiam} dormiam, ficaram {tarde} (abrindo cedo, {cedo})"
                );
                assert!(
                    quando < 15.0 || dormiam > 150,
                    "{motor:?}: só {dormiam} dormiam"
                );
                assert!(
                    tarde <= cedo + 20,
                    "{motor:?} {a:?}: ficaram {tarde}, cedo {cedo}"
                );
            }
        }
    });
}

#[test]
fn agua_que_dorme_corre_quando_a_comporta_abre() {
    conferir(false, false);
}

#[test]
fn agua_que_dorme_cai_quando_o_fundo_abre() {
    conferir(true, false);
}

#[test]
fn areia_que_dorme_cai_quando_o_fundo_abre() {
    conferir(true, true);
}

/// Lama com o limite de escoamento dado, Pa.
fn lama_de(limite: f32) -> MaterialParams {
    MaterialParams {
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
    }
}

/// Partículas que dormem sem ninguém nem colisor embaixo (medido sem usar nada do sono).
fn suspensas(sim: &Sim) -> Vec<u32> {
    let p = &sim.particles;
    let vivas: Vec<u32> = p.alive().collect();
    vivas
        .iter()
        .copied()
        .filter(|&i| {
            let (x, r) = (p.pos[i as usize], p.radius[i as usize]);
            let vizinha = vivas.iter().any(|&j| {
                let d = p.pos[j as usize] - x;
                let l = d.length();
                j != i && l < 1.6 * (r + p.radius[j as usize]) && d.y < -0.05 * l
            });
            let parado = sim.colliders.iter().any(|c| {
                let (d, n) = c.shape.signed_distance(x);
                d < 2.0 * r && n.y > 0.05
            });
            let movel = sim.moveis.iter().any(|m| {
                let c = m.shape.aabb();
                let d = x - x.clamp(c.min, c.max);
                d.length() < 2.0 * r && d.y >= 0.0
            });
            sim.dormindo(i) && !vizinha && !parado && !movel
        })
        .collect()
}

/// Dorme 15 s, abre, e segue por 60 s: ninguém fica suspenso por duas conferências seguidas (2 s).
fn varrer(fundo: bool, camadas: u32, lama: bool) {
    nos_motores(|motor| {
        let (mut s, m) = caixa(motor, fundo, false);
        if lama || camadas < 6 {
            for i in 0..s.particles.len() as u32 {
                if s.particles.pos[i as usize].y > 2.0 * R * camadas as f32 {
                    s.particles.kill(i);
                }
            }
        }
        if lama {
            let id = s.materials.push(lama_de(300.0));
            s.particles.material.iter_mut().for_each(|x| *x = id);
        }
        let (mut t, mut antes) = (0.0f32, Vec::new());
        let mut passo = 0u32;
        while t < 75.0 {
            s.moveis = comporta(fundo, m, t - 15.0, Abertura::Desliza);
            s.step();
            t += DT;
            passo += 1;
            if t > 15.0 && passo.is_multiple_of(120) {
                let agora = suspensas(&s);
                let presas: Vec<_> = agora.iter().filter(|i| antes.contains(*i)).collect();
                assert!(
                    presas.is_empty(),
                    "{motor:?} fundo {fundo} camadas {camadas} lama {lama}, {t:.0} s: {presas:?}"
                );
                antes = agora;
            }
        }
        println!(
            "{motor:?} fundo {fundo} camadas {camadas} lama {lama}: {} dormindo no fim, {} dentro",
            s.total_dormindo(),
            dentro(&s)
        );
    });
}

#[test]
fn ninguem_dorme_suspenso_na_poca_funda() {
    varrer(false, 6, false);
    varrer(true, 6, false);
}

#[test]
fn ninguem_dorme_suspenso_na_lamina_fina() {
    varrer(false, 1, false);
    varrer(true, 1, false);
}

#[test]
fn ninguem_dorme_suspenso_na_lama() {
    varrer(false, 6, true);
    varrer(true, 6, true);
}

/// Raio em que ficam 95% de um monte de lama, 12 s depois de solto.
fn monte(motor: Motor, sono: bool) -> (f32, u32) {
    let mut s = scenes::empty(Dim::D3, 6);
    s.sim.config.dt = DT;
    s.sim.config.substeps = 5;
    s.sim.config.sono = sono;
    s.sim.definir_motor(motor);
    parede(&mut s, Vec3::new(0.0, -0.1, 0.0), Vec3::new(6.0, 0.1, 6.0));
    let id = s.sim.materials.push(lama_de(300.0));
    let t = particle_of(&s.sim, id, BodyId::NONE);
    spawn_lattice(&mut s.sim, Vec3::new(-0.5, R, -0.5), [6, 6, 6], R, t, 0.02);
    while s.sim.time < 12.0 {
        s.sim.step();
    }
    let p = &s.sim.particles;
    let mut r: Vec<f32> = p
        .alive()
        .map(|i| p.pos[i as usize])
        .map(|x| x.x.hypot(x.z))
        .collect();
    r.sort_by(f32::total_cmp);
    (r[r.len() * 95 / 100], s.sim.total_dormindo())
}

/// A lama que dorme continua segurando a vizinha acordada: o monte para no mesmo lugar com e sem sono.
#[test]
fn lama_que_dorme_segura_a_vizinha() {
    nos_motores(|motor| {
        let ((com, dormem), (sem, _)) = (monte(motor, true), monte(motor, false));
        println!(
            "{motor:?} monte de lama: raio {com:.3} m com sono ({dormem} dormindo), {sem:.3} m sem"
        );
        assert!(dormem > 100, "{motor:?}: só {dormem} dormem");
        assert!(
            (com - sem).abs() < 2.0 * R,
            "{motor:?}: {com} com sono, {sem} sem"
        );
    });
}
