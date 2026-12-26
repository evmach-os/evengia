//! Motor na GPU: comparação com a CPU, dois mundos ao mesmo tempo, snapshot e replay com passo em voo,
//! edições entre passos. Sem placa compatível, os testes avisam e passam.
#![cfg(feature = "gpu")]

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::gpu::{self, GpuSolver};
use sim_core::particle::{BodyId, ParticleDesc};
use sim_core::sim::Dim;
use sim_core::{
    CampoDistancia, CampoPosto, ColisorMovel, Collider, Motor, OrigemMotor, Quat, Sim,
    StaticCollider, scenes,
};

fn ligar() -> bool {
    match gpu::enable_shared(true) {
        Ok(_) => true,
        Err(gpu::GpuError::NoAdapter(e)) => {
            eprintln!("sem GPU, teste pulado: {e}");
            false
        }
        Err(e) => panic!("a GPU existe mas o solver não abriu: {e}"),
    }
}

fn chao(s: &mut scenes::Scene) {
    let material = s.mats.ground;
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material,
    });
}

fn mundo(seed: u64, material: u32) -> Sim {
    let mut s = scenes::empty(Dim::D3, seed);
    chao(&mut s);
    let m = [s.mats.sand, s.mats.water][material as usize];
    let t = particle_of(&s.sim, m, BodyId::NONE);
    spawn_lattice(&mut s.sim, Vec3::splat(0.05), [10, 8, 10], 0.05, t, 0.1);
    s.sim
}

fn na_gpu(mut sim: Sim) -> Sim {
    sim.definir_motor(Motor::Gpu);
    sim
}

fn centro(sim: &Sim) -> Vec3 {
    let p = &sim.particles;
    p.alive().map(|i| p.pos[i as usize]).sum::<Vec3>() / p.alive_count() as f32
}

#[test]
fn gpu_e_cpu_concordam() {
    if !ligar() {
        return;
    }
    for (nome, s, tol) in [
        ("corda", scenes::rope(Dim::D3), 2e-3f32),
        ("corpo mole", scenes::soft_body(Dim::D3), 5e-3),
        ("calor", scenes::heat_diffusion(Dim::D3), 1e-3),
        ("pilha", scenes::pile(Dim::D3, 8), 0.06),
        ("líquido", scenes::liquid_box(Dim::D3, 10), 0.06),
        ("granular", scenes::granular_column(Dim::D3, true), 0.06),
        ("mista", scenes::mixed(Dim::D3), 0.06),
    ] {
        let mut cpu = s.sim.clone();
        cpu.definir_motor(Motor::Cpu);
        let mut gpu = na_gpu(s.sim);
        cpu.step_n(60);
        gpu.step_n(60);
        assert_eq!(gpu.motor.motor, Motor::Gpu, "{nome}: {:?}", gpu.avisos);
        assert_eq!(cpu.step_index, gpu.step_index, "{nome}");
        let e = (centro(&cpu) - centro(&gpu)).length();
        assert!(e < tol, "{nome}: centros a {e} m");
        let (a, b) = (cpu.metrics(), gpu.metrics());
        assert!(!b.non_finite, "{nome}: valor não finito na GPU");
        assert!(
            (a.mean_temperature - b.mean_temperature).abs() < 0.1,
            "{nome}: temperatura {} × {}",
            a.mean_temperature,
            b.mean_temperature
        );
    }
}

/// Um passo só, sem caos: posição por partícula.
#[test]
fn um_passo_bate_por_particula() {
    if !ligar() {
        return;
    }
    let mut cpu = mundo(3, 0);
    cpu.step_n(5);
    let mut gpu = na_gpu(cpu.clone());
    cpu.definir_motor(Motor::Cpu);
    cpu.step();
    gpu.step();
    for i in 0..cpu.particles.len() {
        let e = (cpu.particles.pos[i] - gpu.particles.pos[i]).length();
        assert!(e < 5e-4, "partícula {i}: {e} m");
    }
    let (a, b) = (cpu.metrics(), gpu.metrics());
    assert_eq!(a.substeps, b.substeps);
    assert_eq!(a.estouro_vizinhos, b.estouro_vizinhos);
}

/// Dois mundos intercalados dão o mesmo que cada um sozinho.
#[test]
fn dois_mundos_nao_se_contaminam() {
    if !ligar() {
        return;
    }
    let sozinho = |seed, m| {
        let mut s = na_gpu(mundo(seed, m));
        s.step_n(40);
        s.state_hash()
    };
    let (ha, hb) = (sozinho(1, 0), sozinho(2, 1));
    let mut a = na_gpu(mundo(1, 0));
    let mut b = na_gpu(mundo(2, 1));
    for _ in 0..40 {
        a.step();
        b.step();
    }
    assert_eq!((a.state_hash(), b.state_hash()), (ha, hb));
}

fn editar(sim: &mut Sim, k: u32) {
    match k % 7 {
        0 => sim.apply_impulse(k * 13 % 700, Vec3::new(0.0, 0.3, 0.1)),
        3 => sim.despawn_particle(k * 31 % 700),
        5 => {
            let d = ParticleDesc {
                pos: Vec3::new(0.5, 1.5, 0.5),
                ..particle_of(sim, sim.particles.material[0], BodyId::NONE)
            };
            sim.spawn_particle(d);
        }
        _ => {}
    }
}

/// O snapshot leva o passo em voo: retomar dá o mesmo que continuar, com edições entre os passos, e a
/// gravação inteira se repete.
#[test]
fn snapshot_e_replay_com_gpu() {
    if !ligar() {
        return;
    }
    let rodar = || {
        let mut s = na_gpu(mundo(5, 0));
        let mut meio = Vec::new();
        for k in 0..50 {
            editar(&mut s, k);
            if k == 24 {
                // depois da edição e antes do passo: o resultado em voo ainda não a viu
                meio = postcard::to_allocvec(&s).expect("serializa");
            }
            s.step();
        }
        (s.state_hash(), meio)
    };
    let (h1, foto) = rodar();
    let (h2, _) = rodar();
    assert_eq!(h1, h2, "replay com a GPU");
    let mut volta: Sim = postcard::from_bytes(&foto).expect("desserializa");
    assert_eq!(volta.motor.motor, Motor::Gpu, "o motor vai no snapshot");
    volta.step();
    for k in 25..50 {
        editar(&mut volta, k);
        volta.step();
    }
    assert_eq!(h1, volta.state_hash(), "retomada do snapshot");
}

/// O que se edita com o passo em voo não se perde.
#[test]
fn edicao_em_voo_e_preservada() {
    if !ligar() {
        return;
    }
    let mut s = na_gpu(mundo(6, 0));
    s.config.gravity = Vec3::ZERO;
    s.config.air_density = 0.0;
    let i = s.spawn_particle(ParticleDesc {
        pos: Vec3::new(5.0, 5.0, 5.0),
        ..particle_of(&s, s.particles.material[0], BodyId::NONE)
    });
    s.step_n(3);
    let m = 1.0 / s.particles.inv_mass[i as usize];
    s.apply_impulse(i, Vec3::X * 2.0 * m);
    s.particles.temperature[i as usize] += 5.0;
    s.despawn_particle(0);
    s.step();
    let v = s.particles.vel[i as usize];
    assert!(
        (v - Vec3::X * 2.0).length() < 1e-3,
        "impulso perdido: {v:?}"
    );
    assert!(s.particles.temperature[i as usize] > 24.0);
    assert!(!s.particles.is_alive(0), "a removida voltou");
    let x = s.particles.pos[i as usize].x;
    s.step();
    assert!(s.particles.pos[i as usize].x > x + 0.02, "não andou");
}

#[test]
fn colisor_movel_devolve_o_mesmo_nos_dois_motores() {
    if !ligar() {
        return;
    }
    let movel = |s: &Sim| ColisorMovel {
        chave: 1,
        shape: Collider::Box {
            center: Vec3::new(0.5, 1.0, 0.5),
            half: Vec3::splat(0.2),
            rotation: Quat::IDENTITY,
        },
        material: s.particles.material[0],
        centro: Vec3::new(0.5, 1.0, 0.5),
        velocidade: Vec3::Y * -8.0,
        angular: Vec3::Y,
        campo: None,
    };
    let mut cpu = mundo(9, 0);
    cpu.moveis = vec![movel(&cpu)];
    let mut gpu = na_gpu(cpu.clone());
    cpu.definir_motor(Motor::Cpu);
    cpu.step();
    gpu.step();
    let (a, b) = (cpu.impulsos[0], gpu.impulsos[0]);
    assert!(a.contatos > 0 && a.impulso.y > 0.0, "{a:?}");
    let e = (a.impulso - b.impulso).length() / a.impulso.length();
    assert!(e < 0.02, "CPU {a:?}\nGPU {b:?}");
}

/// Um campo de distância dá o mesmo contato e a mesma reação nos dois motores.
#[test]
fn campo_de_distancia_igual_nos_dois_motores() {
    if !ligar() {
        return;
    }
    // tigela: casca de esfera de raio 0,3 m, 6 cm de parede, aberta em cima
    let (cel, n) = (0.03f32, 25u32);
    let origem = Vec3::splat(-0.36);
    let mut dist = Vec::new();
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let p = origem + Vec3::new(x as f32, y as f32, z as f32) * cel;
                dist.push(((p.length() - 0.27).abs() - 0.03).max(p.y - 0.1));
            }
        }
    }
    let campo = CampoDistancia::novo(origem, cel, [n; 3], dist).expect("campo válido");
    let posicao = Vec3::new(0.5, 1.1, 0.5);
    let mut cpu = mundo(21, 0);
    cpu.moveis = vec![ColisorMovel {
        chave: 1,
        shape: Collider::Sphere {
            center: posicao,
            radius: 0.3,
        },
        material: cpu.particles.material[0],
        centro: posicao,
        velocidade: Vec3::Y * -8.0,
        angular: Vec3::X,
        campo: Some(CampoPosto {
            campo,
            posicao,
            rotacao: Quat::from_rotation_x(0.4),
        }),
    }];
    let mut gpu = na_gpu(cpu.clone());
    cpu.definir_motor(Motor::Cpu);
    cpu.step();
    gpu.step();
    let (a, b) = (cpu.impulsos[0], gpu.impulsos[0]);
    assert!(a.contatos > 0, "{a:?}");
    let e = (a.impulso - b.impulso).length() / a.impulso.length();
    assert!(e < 0.02, "CPU {a:?}\nGPU {b:?}");
    for i in 0..cpu.particles.len() {
        let e = (cpu.particles.pos[i] - gpu.particles.pos[i]).length();
        assert!(e < 1e-3, "partícula {i}: {e} m");
    }
}

#[test]
fn sono_vale_na_gpu() {
    if !ligar() {
        return;
    }
    let mut s = na_gpu(mundo(11, 0));
    s.step_n(400);
    let n = s.particles.alive_count() as u32;
    assert!(
        s.total_dormindo() > n * 9 / 10,
        "{}/{n}",
        s.total_dormindo()
    );
    s.acordar_tudo();
    s.step_n(2);
    assert!(s.total_dormindo() < n / 10);
}

/// O que tem o pé preso no chão dorme como qualquer outro, e um toque acorda o grupo inteiro.
#[test]
fn grupo_com_o_pe_preso_dorme() {
    let mut motores = vec![Motor::Cpu];
    if ligar() {
        motores.push(Motor::Gpu);
    }
    for motor in motores {
        let mut s = scenes::empty(Dim::D3, 5);
        let t = particle_of(&s.sim, s.mats.stone, BodyId(1));
        let ids: Vec<u32> = (0..8)
            .map(|k| {
                let mut d = t;
                d.pos = Vec3::new((k % 2) as f32 * 0.1, (k / 2) as f32 * 0.1, 0.0);
                if k < 2 {
                    d.flags.insert(sim_core::ParticleFlags::FIXED);
                }
                s.sim.spawn_particle(d)
            })
            .collect();
        s.sim.add_shape_group(&ids, 0.9, false);
        s.sim.definir_motor(motor);
        for &i in &ids[2..] {
            s.sim.sleep(i);
        }
        let dormem = |sim: &Sim| {
            let f = &sim.particles.flags;
            ids.iter()
                .filter(|&&i| f[i as usize].contains(sim_core::ParticleFlags::SLEEPING))
                .count()
        };
        s.sim.step_n(10);
        assert_eq!(dormem(&s.sim), 6, "{motor:?}");
        s.sim.wake(ids[7]);
        s.sim.step_n(2);
        assert_eq!(dormem(&s.sim), 0, "{motor:?}");
    }
}

#[test]
fn escolha_do_motor_e_medida_uma_vez() {
    if !ligar() {
        return;
    }
    let mut grande = scenes::bench(6000, 0.3).sim;
    let e = grande.escolher_motor();
    assert_eq!(e.origem, OrigemMotor::Medida);
    assert!(e.custo_cpu_ms > 0.0 && e.custo_gpu_ms > 0.0);
    grande.step_n(3);
    assert_eq!(grande.motor, e, "a escolha não muda em jogo");
    let mut pequeno = scenes::pile(Dim::D3, 4).sim;
    assert_eq!(pequeno.escolher_motor().motor, Motor::Cpu);
}

#[test]
fn uso_direto_continua_depois_da_volta() {
    if !ligar() {
        return;
    }
    let mut g = GpuSolver::new().expect("solver");
    let mut s = mundo(13, 1);
    g.step_sim(&mut s, 10).expect("dez passos");
    g.step(10).expect("mais dez");
    g.download(&mut s).expect("volta");
    assert_eq!(s.step_index, 20);
    assert!(!s.metrics().non_finite);
}

/// O render acha na GPU as posições do passo visível e do anterior.
#[test]
fn posicoes_publicadas_para_o_render() {
    if !ligar() {
        return;
    }
    let mut s = na_gpu(mundo(17, 0));
    s.step_n(9);
    for passo in [8, 9, 10] {
        let p = s.posicoes_gpu(passo).expect("passo no rodízio");
        assert_eq!(p.quantidade as usize, s.particles.len());
        assert!(p.buffer.usage().contains(wgpu::BufferUsages::STORAGE));
    }
    assert!(s.posicoes_gpu(1).is_none());
    s.definir_motor(Motor::Cpu);
    s.step_n(8);
    assert!(s.posicoes_gpu(s.step_index).is_none(), "passo da CPU");
}

/// Pedra com centenas de grãos encostados: os excedentes da lista valem também na GPU, e a ordem deles
/// não aparece no resultado.
#[test]
fn pedra_sobre_graos_na_gpu() {
    if !ligar() {
        return;
    }
    let montar = || {
        let mut s = scenes::empty(Dim::D3, 23);
        s.sim.config.gravity = Vec3::ZERO;
        s.sim.config.air_density = 0.0;
        let t = ParticleDesc {
            pos: Vec3::ZERO,
            radius: 0.3,
            vel: Vec3::X * 2.0,
            ..particle_of(&s.sim, s.mats.stone, BodyId::NONE)
        };
        s.sim.spawn_particle(t);
        let t = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
        let ini = Vec3::new(0.32, -0.285, -0.285);
        spawn_lattice(&mut s.sim, ini, [3, 20, 20], 0.015, t, 0.0);
        s.sim
    };
    let mut cpu = montar();
    cpu.definir_motor(Motor::Cpu);
    let mut a = na_gpu(montar());
    let mut b = na_gpu(montar());
    let antes = a.metrics().momentum;
    cpu.step_n(20);
    a.step_n(20);
    b.step_n(20);
    assert_eq!(a.state_hash(), b.state_hash());
    let m = a.metrics();
    assert!(m.estouro_vizinhos > 0);
    assert!((m.momentum - antes).length() < 1e-3 * antes.length());
    for i in 1..a.particles.len() {
        let d = (a.particles.pos[i] - a.particles.pos[0]).length();
        assert!(d > 0.307, "a pedra passou pelo grão {i}: {d}");
    }
    let e = (cpu.particles.vel[0] - a.particles.vel[0]).length();
    assert!(e < 0.02, "pedra: CPU × GPU diferem em {e} m/s");
}

/// Uma peça sai do mundo no passo em que outras quebram: as mesmas se dividem nos dois motores, e a GPU se repete.
#[test]
fn peca_que_sai_nao_troca_a_que_quebra() {
    if !ligar() {
        return;
    }
    let rodar = |motor: Motor| {
        let mut s = scenes::empty(Dim::D3, 3);
        let sim = &mut s.sim;
        (sim.config.gravity, sim.config.air_density) = (Vec3::ZERO, 0.0);
        sim.config.bounds = Some(sim_core::Aabb::new(Vec3::splat(-20.0), Vec3::splat(20.0)));
        let t = particle_of(sim, s.mats.wood, BodyId::NONE);
        for c in 0..6u32 {
            let ids: Vec<u32> = (0..4)
                .map(|k| {
                    // no primeiro passo a primeira sai inteira pelo limite, e a segunda e a quarta, puxadas, quebram
                    let (x, vel) = match c {
                        0 => (19.7, Vec3::X * 20.0),
                        1 | 3 if k > 1 => (0.0, Vec3::X * 4.0),
                        _ => (0.0, Vec3::ZERO),
                    };
                    sim.spawn_particle(ParticleDesc {
                        pos: Vec3::new(x + k as f32 * 0.1, 1.0, c as f32),
                        vel,
                        radius: 0.05,
                        body: BodyId(c + 1),
                        ..t
                    })
                })
                .collect();
            for p in ids.windows(2) {
                let d = sim_core::DistanceConstraint::new(p[0], p[1], 0.1, 0.0);
                sim.add_distance(d.with_break_strain(0.005));
            }
            sim.add_shape_group(&ids, 0.0, true);
        }
        let mut sim = s.sim;
        sim.definir_motor(motor);
        (0..6)
            .map(|_| {
                sim.step();
                let mut g: Vec<_> = (sim.constraints.shape.iter())
                    .map(|g| g.particles.clone())
                    .collect();
                g.sort();
                (sim.particles.alive_count(), g, sim.state_hash())
            })
            .collect::<Vec<_>>()
    };
    let sem_hash = |v: &[(usize, Vec<Vec<u32>>, u64)]| -> Vec<_> {
        v.iter().map(|x| (x.0, x.1.clone())).collect()
    };
    let (c, g) = (rodar(Motor::Cpu), rodar(Motor::Gpu));
    let fim = c.last().expect("seis passos");
    assert_eq!((fim.0, fim.1.len()), (20, 7), "saiu uma, quebraram duas");
    assert_eq!(sem_hash(&c), sem_hash(&g));
    assert_eq!(g, rodar(Motor::Gpu), "replay");
    assert_eq!(c, rodar(Motor::Cpu), "replay na CPU");
}

/// Uma construção inteira num grupo só: dormindo, o passo custa menos do que com ela acordada, nos dois motores.
#[test]
fn grupo_grande_que_dorme_custa_menos_que_acordado() {
    let mut motores = vec![Motor::Cpu];
    if ligar() {
        motores.push(Motor::Gpu);
    }
    for motor in motores {
        let mut s = scenes::empty(Dim::D3, 5);
        let t = particle_of(&s.sim, s.mats.stone, BodyId(1));
        let b = sim_core::builders::spawn_rigid_block(
            &mut s.sim,
            Vec3::Y * 0.1,
            [30, 25, 26],
            0.1,
            t,
            0.9,
            None,
        );
        let (chao, mut s) = (s.mats.ground, s.sim);
        s.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: chao,
        });
        s.definir_motor(motor);
        let sono = std::mem::replace(&mut s.config.tempo_sono, 1e3);
        s.step_n(60);
        // o do meio de nove, para um tranco da máquina não contar
        let passo = |s: &mut Sim| {
            let mut v: Vec<f64> = (0..9)
                .map(|_| {
                    let t = std::time::Instant::now();
                    s.step();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            v.sort_by(f64::total_cmp);
            v[4]
        };
        let acordado = passo(&mut s);
        assert_eq!(s.total_dormindo(), 0);
        s.config.tempo_sono = sono;
        for _ in 0..600 {
            s.step();
            if s.total_dormindo() == b.particles.len() as u32 {
                break;
            }
        }
        s.step_n(3);
        let dormindo = passo(&mut s);
        assert_eq!(s.total_dormindo(), b.particles.len() as u32);
        println!("{motor:?}: acordado {acordado:.2} ms, dormindo {dormindo:.2} ms");
        assert!(
            dormindo <= acordado,
            "{motor:?}: dormindo {dormindo:.2} ms, acordado {acordado:.2} ms"
        );
    }
}
