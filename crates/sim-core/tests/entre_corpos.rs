//! Dois corpos sólidos que se encontram: quem é posto dentro de outro sai devagar, e a batida conserva o momento.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_rigid_block};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::constraint::{DistanceConstraint, ShapeMatchGroup};
use sim_core::material::MaterialId;
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

const R: f32 = 0.1;

fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

fn media(v: &[Vec3], ids: &[usize]) -> Vec3 {
    ids.iter().map(|&i| v[i]).sum::<Vec3>() / ids.len() as f32
}

/// Erro aceito no momento, em fração: na CPU, 0,1%. Na placa, com 24 subpassos, o maior medido foi 0,19% (0,07% com os
/// corpos voando sem se tocar), igual nas batidas antes e depois de existir o limite de afastamento.
fn erro_aceito(motor: Motor) -> f32 {
    if motor == Motor::Gpu { 3e-3 } else { 1e-3 }
}

/// Cena sem ar, com um subpasso por passo, e o material dos corpos com a restituição pedida.
fn vazio(motor: Motor, subpassos: u32, restituicao: f32, peso: bool) -> (Sim, MaterialId) {
    let c = scenes::empty(Dim::D3, 7);
    let mut s = c.sim;
    let mut m = *s.materials.get(c.mats.stone);
    (m.friction, m.restitution) = (0.5, restituicao);
    let material = s.materials.push(m);
    s.definir_motor(motor);
    s.config.dt = 1.0 / 60.0 / subpassos as f32;
    (s.config.substeps, s.config.adaptive_substeps) = (1, false);
    (s.config.air_density, s.config.tempo_sono) = (0.0, 1e3);
    if !peso {
        s.config.gravity = Vec3::ZERO;
    }
    (s, material)
}

/// Cubo de `n` partículas de lado, centrado em `em`.
fn bloco(s: &mut Sim, m: MaterialId, em: Vec3, n: u32, kg: f32, v: Vec3, corpo: u32) -> Vec<usize> {
    let t = ParticleDesc {
        mass: kg / (n * n * n) as f32,
        vel: v,
        ..particle_of(s, m, BodyId(corpo))
    };
    let canto = em - Vec3::splat((n - 1) as f32 * R);
    let b = spawn_rigid_block(s, canto, [n; 3], R, t, 1.0, None);
    b.particles.iter().map(|&i| i as usize).collect()
}

fn passos(s: &Sim, segundos: f32) -> usize {
    (segundos / s.config.dt).round() as usize
}

/// Um corpo posto dentro de outro sai a no máximo 1 m/s (mais 5%), parado ou em movimento, sem mudar o momento dos dois.
#[test]
fn nascer_dentro_de_outro_nao_lanca() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            for (ka, kb) in [(200.0f32, 200.0f32), (20.0, 2000.0)] {
                for fundo in [0.03f32, 0.09, 0.15] {
                    for juntos in [0.0f32, 5.0] {
                        let (mut s, m) = vazio(motor, subpassos, 0.0, false);
                        let v = Vec3::X * juntos;
                        let a = bloco(&mut s, m, Vec3::ZERO, 4, ka, v, 1);
                        let b = bloco(&mut s, m, Vec3::Y * (0.8 - fundo), 4, kb, v, 2);
                        let mut rapido = 0.0f32;
                        for _ in 0..passos(&s, 0.5) {
                            s.step();
                            let vel = &s.particles.vel;
                            rapido = rapido.max((media(vel, &b) - media(vel, &a)).length());
                        }
                        let (vel, pos) = (&s.particles.vel, &s.particles.pos);
                        let dist = media(pos, &b).y - media(pos, &a).y;
                        let p = (media(vel, &a) * ka + media(vel, &b) * kb) / (ka + kb);
                        let erro = (p - v).length();
                        let caso = format!(
                            "{motor:?} {subpassos} subpassos, {ka}/{kb} kg, {fundo} m, juntos a {juntos}: afastam a \
                             {rapido:.3} m/s, distância {dist:.3} m, momento erra {erro:.5} m/s"
                        );
                        println!("{caso}");
                        if rapido > 1.05
                            || dist < 0.79
                            || erro > erro_aceito(motor) * juntos.max(1.0)
                        {
                            ruins.push(caso);
                        }
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Posto 9 cm dentro do corpo que está no chão, o de cima sobe até ele sem ser lançado e fica em cima.
#[test]
fn posto_dentro_do_de_baixo_nao_pula() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            let (mut s, m) = vazio(motor, subpassos, 0.0, true);
            let shape = Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            };
            s.colliders.push(StaticCollider { shape, material: m });
            bloco(&mut s, m, Vec3::Y * 0.4, 4, 200.0, Vec3::ZERO, 1);
            let b = bloco(&mut s, m, Vec3::Y * 1.11, 4, 200.0, Vec3::ZERO, 2);
            let (mut vy, mut topo) = (0.0f32, 0.0f32);
            for _ in 0..passos(&s, 1.5) {
                s.step();
                vy = vy.max(media(&s.particles.vel, &b).y);
                topo = topo.max(media(&s.particles.pos, &b).y - 1.2);
            }
            let fim = media(&s.particles.pos, &b).y - 1.2;
            let caso = format!(
                "{motor:?} {subpassos} subpassos: sobe a {vy:.3} m/s, passa {topo:.4} m, fim {fim:.4} m"
            );
            println!("{caso}");
            // 1,05 m/s para cima dão 5,6 cm
            if vy > 1.05 || topo > 0.056 || fim.abs() > 0.1 * R {
                ruins.push(caso);
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Bate `ka` a `v` m/s em `kb` parado: velocidades 0,3 s depois e o maior erro do momento, em fração do inicial.
fn batida(motor: Motor, subpassos: u32, ka: f32, kb: f32, v: f32, e: f32) -> (f32, f32, f32) {
    let (mut s, m) = vazio(motor, subpassos, e, false);
    let a = bloco(&mut s, m, Vec3::X * -0.65, 2, ka, Vec3::X * v, 1);
    let b = bloco(&mut s, m, Vec3::ZERO, 4, kb, Vec3::ZERO, 2);
    let mut erro = 0.0f32;
    for _ in 0..passos(&s, 0.3) {
        s.step();
        let marcada = |f: &ParticleFlags| f.contains(ParticleFlags::ENTRE);
        assert!(
            !s.particles.flags.iter().any(marcada),
            "batida não é sobreposição"
        );
        let vel = &s.particles.vel;
        let p = media(vel, &a) * ka + media(vel, &b) * kb;
        erro = erro.max((p - Vec3::X * ka * v).length() / (ka * v));
    }
    let vel = &s.particles.vel;
    (media(vel, &a).x, media(vel, &b).x, erro)
}

/// Sem ar, a batida conserva o momento entre massas iguais e diferentes, e quem chega andando nunca conta como posto
/// dentro do outro.
#[test]
fn batida_conserva_o_momento() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            for (ka, kb) in [
                (50.0f32, 50.0f32),
                (50.0, 500.0),
                (500.0, 50.0),
                (5.0, 500.0),
            ] {
                for v in [3.0f32, 15.0, 40.0] {
                    let (va, vb, erro) = batida(motor, subpassos, ka, kb, v, 0.5);
                    let caso = format!(
                        "{motor:?} {subpassos} subpassos, {ka} em {kb} kg a {v} m/s: {va:.2} e {vb:.2}, momento erra \
                         {erro:.5}"
                    );
                    println!("{caso}");
                    if erro > erro_aceito(motor) {
                        ruins.push(caso);
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O que a batida deveria dar: afastar na velocidade de aproximação vezes a restituição.
///
/// Medido em 26/12/2026, 50 kg a 15 m/s: com restituição 0,5 (certo: 7,5 m/s), 5,7 a 7,9 m/s contra 50 kg e 1,0 a 3,5
/// contra 500 kg; com restituição 0 (certo: 0), 7,6 a 8,5 e 1,6 a 6,2.
#[test]
#[ignore = "defeito conhecido: o quique fica na camada que toca e não segue o material no corpo rígido"]
fn quique_segue_o_material() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            for (kb, e) in [(50.0f32, 0.0f32), (50.0, 0.5), (500.0, 0.0), (500.0, 0.5)] {
                let (va, vb, _) = batida(motor, subpassos, 50.0, kb, 15.0, e);
                let caso = format!(
                    "{motor:?} {subpassos} subpassos, 50 em {kb} kg a 15 m/s, restituição {e}: afastam a {:.2} m/s de {}",
                    vb - va,
                    15.0 * e
                );
                println!("{caso}");
                if (vb - va - 15.0 * e).abs() > 1.0 {
                    ruins.push(caso);
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Um corpo pesado e rápido empurra o leve à frente dele, em vez de passar por dentro.
///
/// Medido em 26/12/2026 com 4 subpassos: o pesado segue a 37,5 m/s (CPU) e 38,4 (GPU), e o leve fica a 25,1 e 15,6. Com
/// 24 subpassos o leve sai na frente.
#[test]
#[ignore = "defeito conhecido: com 4 subpassos, 500 kg a 40 m/s atravessam um corpo de 50 kg"]
fn pesado_e_rapido_nao_atravessa() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            let (va, vb, _) = batida(motor, subpassos, 500.0, 50.0, 40.0, 0.0);
            let caso = format!("{motor:?} {subpassos} subpassos: {va:.2} e {vb:.2} m/s");
            println!("{caso}");
            if vb < va - 0.5 {
                ruins.push(caso);
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Cerca de um corpo só, com as camadas umas dentro das outras: a escala a esticou para os lados. No chão, com 4
/// partículas de lado por `camadas` de altura.
fn esticada(s: &mut Sim, m: MaterialId, camadas: usize) -> Vec<Vec<usize>> {
    let passo = Vec3::new(2.4 * R, 1.2 * R, 2.0 * R);
    let mut ids: Vec<Vec<usize>> = Vec::new();
    for y in 0..camadas {
        let camada = (0..16).map(|k| {
            let em = Vec3::new((k % 4) as f32, y as f32, (k / 4) as f32) * passo + Vec3::Y * R;
            let t = ParticleDesc {
                pos: em,
                mass: 1.0,
                radius: R,
                ..particle_of(s, m, BodyId(1))
            };
            s.spawn_particle(t) as usize
        });
        ids.push(camada.collect());
    }
    let todas: Vec<u32> = ids.iter().flatten().map(|&i| i as u32).collect();
    let pos = &s.particles.pos;
    let meio = todas.iter().map(|&i| pos[i as usize]).sum::<Vec3>() / todas.len() as f32;
    let rest_offsets = todas.iter().map(|&i| pos[i as usize] - meio).collect();
    for (k, &a) in todas.iter().enumerate() {
        for &b in &todas[k + 1..] {
            let d = s.particles.pos[a as usize].distance(s.particles.pos[b as usize]);
            if d < 2.5 * R {
                s.add_distance(DistanceConstraint::new(a, b, d, 1e-8).with_break_strain(0.1));
            }
        }
    }
    s.constraints.shape.push(ShapeMatchGroup {
        particles: todas,
        rest_offsets,
        stiffness: 1.0,
        body: BodyId(1),
        allow_fracture: true,
    });
    ids
}

/// Parada no chão, a cerca esticada não se estraga sozinha. Rompidas as ligações de uma camada, a de cima sai de dentro
/// da outra devagar e fica apoiada nela.
#[test]
fn pecas_de_um_corpo_so_nao_se_lancam() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4u32, 24] {
            let (mut s, m) = vazio(motor, subpassos, 0.0, true);
            let shape = Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            };
            s.colliders.push(StaticCollider { shape, material: m });
            let camadas = esticada(&mut s, m, 6);
            for _ in 0..passos(&s, 8.0) {
                s.step();
            }
            let rompeu = s.constraints.distance.iter().filter(|d| d.broken).count();
            let dano = s.particles.damage.iter().copied().fold(0.0, f32::max);
            let (cima, baixo) = (camadas[3..].concat(), camadas[..3].concat());
            let entre: Vec<usize> = (s.constraints.distance.iter().enumerate())
                .filter(|(_, d)| {
                    let de_cima = |i: u32| cima.contains(&(i as usize));
                    !d.broken && de_cima(d.a) != de_cima(d.b)
                })
                .map(|(k, _)| k)
                .collect();
            s.break_distances(&entre);
            let altura = |s: &Sim, ids: &[usize]| media(&s.particles.pos, ids).y;
            let antes = [altura(&s, &cima), altura(&s, &baixo)];
            let (mut vy, mut topo) = (0.0f32, 0.0f32);
            for _ in 0..passos(&s, 2.0) {
                s.step();
                for (ids, antes) in [&cima, &baixo].into_iter().zip(antes) {
                    vy = vy.max(media(&s.particles.vel, ids).y);
                    topo = topo.max(altura(&s, ids) - antes);
                }
            }
            let vao = altura(&s, &camadas[3]) - altura(&s, &camadas[2]);
            let caso = format!(
                "{motor:?} {subpassos} subpassos: {rompeu} rompidas sozinhas, dano {dano:.4}; solta, sobe a {vy:.3} \
                 m/s até {topo:.3} m, vão {vao:.3} m"
            );
            println!("{caso}");
            // para sair faltam 0,8 R; 1,05 m/s para cima dão mais 5,6 cm
            if rompeu > 0 || dano > 0.0 || vy > 1.05 || topo > 0.8 * R + 0.056 || vao < 1.8 * R {
                ruins.push(caso);
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}
