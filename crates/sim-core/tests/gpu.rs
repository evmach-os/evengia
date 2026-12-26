//! Motor na GPU: comparação com a CPU, dois mundos ao mesmo tempo, snapshot e replay com passo em voo,
//! edições entre passos. Sem placa compatível, os testes avisam e passam.
#![cfg(feature = "gpu")]

use glam::{DMat3, DVec3, Vec3};
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::gpu::{self, GpuSolver};
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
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

/// O que as velocidades `v` fazem do corpo, tudo em m/s: a média, o giro (momento angular em torno do centro, por quilo,
/// dividido pelo raio de giração), a energia (a velocidade que a daria) e o que sobra sem a média e o giro: a vibração.
fn movimento(pos: &[Vec3], v: &[Vec3]) -> (Vec3, Vec3, f32, f32) {
    let n = v.len() as f64;
    let (c, m) = (
        pos.iter().map(|p| p.as_dvec3()).sum::<DVec3>() / n,
        v.iter().map(|v| v.as_dvec3()).sum::<DVec3>() / n,
    );
    let (mut l, mut inercia, mut r2, mut e) = (DVec3::ZERO, DMat3::ZERO, 0.0, 0.0);
    for (p, v) in pos.iter().zip(v) {
        let (r, v) = (p.as_dvec3() - c, v.as_dvec3());
        l += r.cross(v - m) / n;
        let rr = DMat3::from_cols(r * r.x, r * r.y, r * r.z);
        inercia += (DMat3::from_diagonal(DVec3::splat(r.length_squared())) - rr) * (1.0 / n);
        r2 += r.length_squared() / n;
        e += v.length_squared() / n;
    }
    let w = inercia.inverse() * l;
    let sobra = |(p, v): (&Vec3, &Vec3)| {
        (v.as_dvec3() - m - w.cross(p.as_dvec3() - c)).length_squared() / n
    };
    let vibra = pos.iter().zip(v).map(sobra).sum::<f64>().sqrt();
    let giro = l / r2.sqrt();
    (m.as_vec3(), giro.as_vec3(), e.sqrt() as f32, vibra as f32)
}

/// Bloco de 8 × `camadas` × 8 com o fundo `fundo` dentro do chão, um subpasso por passo, `assentando` deles já dados
/// na CPU.
fn apoiado(camadas: u32, fundo: f32, assentando: u32) -> Sim {
    let mut s = scenes::empty(Dim::D3, 5);
    let t = particle_of(&s.sim, s.mats.stone, BodyId(1));
    let em = Vec3::Y * (0.1 - fundo);
    spawn_rigid_block(&mut s.sim, em, [8, camadas, 8], 0.1, t, 0.9, None);
    chao(&mut s);
    let mut cpu = s.sim;
    cpu.config.dt /= cpu.config.substeps as f32;
    (cpu.config.substeps, cpu.config.adaptive_substeps) = (1, false);
    cpu.config.tempo_sono = 1e3;
    cpu.definir_motor(Motor::Cpu);
    cpu.step_n(assentando);
    cpu
}

/// Camadas, quanto está enterrado, subpassos já dados, e o maior desvio de giro e de energia (m/s) da CPU contra ela
/// mesma em 96 repetições com cada coordenada da posição um algarismo para cima, para baixo ou igual (25/12/2026).
/// Entre os motores, no mesmo dia, o giro diferia até 0,00081 e a energia até 0,0014.
const REGUA: [(u32, f32, u32, f32, f32); 7] = [
    (20, 0.09, 7, 5.9e-3, 2.5e-2),
    (25, 0.09, 8, 6.1e-3, 3.1e-2),
    (25, 0.09, 9, 5.6e-3, 2.3e-2),
    (25, 0.09, 3, 7.8e-3, 6.1e-2),
    (25, 0.03, 8, 1.9e-3, 7.1e-3),
    (40, 0.03, 8, 9.9e-4, 1.0e-2),
    (40, 0.09, 100, 6.6e-4, 9.0e-3),
];

/// A conta de um corpo rígido apoiado é a mesma nos dois motores, num subpasso só a partir do mesmo estado.
///
/// Quem está saindo do chão é comparado pelo corpo inteiro (velocidade, giro e energia): partículas vizinhas encostadas
/// contam ou não como contato conforme o último algarismo, e uma a uma elas se separam até na CPU contra ela mesma
/// (3 m/s, medido em 25/12/2026 mexendo só no último algarismo das posições). Os limites, em m/s:
///
/// - velocidade média, 0,0001 em todos: ela difere até 0,00006, e com a camada parada entrando na conta com velocidade,
///   erro que a GPU já teve, até 0,00035. É esta medida que pega aquele erro: no giro e na energia ele se perde no
///   que o arredondamento já faz;
/// - giro e energia, 0,0001 também, menos em [`REGUA`], onde o limite é o maior desvio da CPU contra ela mesma.
#[test]
fn corpo_apoiado_bate_nos_dois_motores() {
    if !ligar() {
        return;
    }
    let mut casos = Vec::new();
    for camadas in [12, 25, 40] {
        casos.extend([8, 80, 480].map(|n| (camadas, 0.0, n)));
        casos.extend([0, 8, 40, 100, 240].map(|n| (camadas, 0.03, n)));
        casos.extend([8, 100].map(|n| (camadas, 0.09, n)));
    }
    casos.extend([(20, 0.09, 7), (25, 0.09, 3), (25, 0.09, 9)]);
    let mut ruins = Vec::new();
    for (camadas, fundo, assentando) in casos {
        let mut cpu = apoiado(camadas, fundo, assentando);
        let mut gpu = na_gpu(cpu.clone());
        cpu.step();
        gpu.step();
        let (a, b) = (&cpu.particles, &gpu.particles);
        let (va, ga, ea, ia) = movimento(&a.pos, &a.vel);
        let (vb, gb, eb, ib) = movimento(&b.pos, &b.vel);
        let (corpo, giro, energia) = (va.distance(vb), ga.distance(gb), (ea - eb).abs());
        let dif: Vec<Vec3> = a.vel.iter().zip(&b.vel).map(|(a, b)| *a - *b).collect();
        let uma = dif.iter().map(|d| d.length()).fold(0.0f32, f32::max);
        let (_, _, dif_toda, dif_vibra) = movimento(&a.pos, &dif);
        println!(
            "{camadas} camadas, {fundo} m dentro, {assentando} subpassos: corpo a {corpo:.6} m/s, giro a {giro:.6}, \
             energia a {energia:.6} ({ea:.5} e {eb:.5}), uma a {uma:.5}; a diferença toda {dif_toda:.5}, dela em \
             vibração {dif_vibra:.5}; vibração {ia:.5} e {ib:.5}"
        );
        let regua = REGUA
            .iter()
            .find(|r| (r.0, r.1, r.2) == (camadas, fundo, assentando));
        let (pode_giro, pode_energia) = regua.map_or((1e-4, 1e-4), |r| (r.3, r.4));
        let fora = corpo > 1e-4 || giro > pode_giro || energia > pode_energia;
        // sobre o chão, uma a uma, o que já havia entre os dois motores: 0,013 m/s
        if fora || (fundo == 0.0 && uma > 1.5e-2) {
            ruins.push(format!(
                "{camadas} camadas, {fundo} m, {assentando} subpassos: {corpo} {giro} {energia} e {uma}"
            ));
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Onde as partículas mais se separam entre os motores num subpasso, a saída inteira continua a mesma: desde o
/// nascimento em cada motor, e a partir do estado em que elas se separam.
#[test]
fn a_saida_inteira_bate_nos_dois_motores() {
    if !ligar() {
        return;
    }
    let mut ruins = Vec::new();
    for (camadas, separa) in [(20, 7), (25, 8)] {
        let c0 = centro(&apoiado(camadas, 0.0, 0));
        for ja in [0, separa] {
            let inicio = apoiado(camadas, 0.09, ja);
            let mut fins = Vec::new();
            for motor in [Motor::Cpu, Motor::Gpu] {
                let mut s = inicio.clone();
                s.definir_motor(motor);
                let (mut pula, mut lado, mut ao_sair) = (f32::MIN, 0.0f32, None);
                let marcada = |f: &ParticleFlags| f.0 >> ParticleFlags::SAINDO != 0;
                for k in 1..=(3.0 / s.config.dt) as usize {
                    s.step();
                    let d = centro(&s) - c0;
                    (pula, lado) = (pula.max(d.y), lado.max(d.x.hypot(d.z)));
                    // saiu: a marca do corpo acabou
                    if ao_sair.is_none() && !s.particles.flags.iter().any(marcada) {
                        let m = movimento(&s.particles.pos, &s.particles.vel);
                        ao_sair = Some((k as f32 * s.config.dt, centro(&s).y - c0.y, m));
                    }
                }
                assert_eq!(s.motor.motor, motor);
                let fim = centro(&s) - c0;
                let (t, y, (v, giro, _, vibra)) = ao_sair.expect("a marca acaba");
                println!(
                    "{camadas} camadas, junto até {ja}, {motor:?}: passa {:.2} mm, vai {:.2} de lado, sai aos {t:.3} s, a {:.2} mm, com \
                     {:.4} m/s (para cima {:.4}, giro {:.4}, vibração {vibra:.4}), termina a {:.2} mm",
                    pula * 1e3,
                    lado * 1e3,
                    y * 1e3,
                    v.length(),
                    v.y,
                    giro.length(),
                    fim * 1e3
                );
                // os limites de `enterrado_no_chao_sai_sem_pular`: 1 cm acima, 3 cm abaixo para o corpo alto; 1 cm de
                // lado durante a saída inteira; e 1 cm acima é também o que a velocidade ao sair pode dar
                let pode = (2.0f32 * 9.81 * 0.01).sqrt();
                if pula > 0.01 || fim.y < -0.03 || lado > 0.01 || v.length() > pode {
                    ruins.push(format!("{camadas} {ja} {motor:?}: {pula} {lado} {v} {fim}"));
                }
                fins.push(fim);
            }
            if fins[0].distance(fins[1]) > 0.01 {
                ruins.push(format!("{camadas} {ja}: terminam em {fins:?}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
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
        pe: false,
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

/// Gota soterrada por um pé sai com a velocidade dele, e não com a da sobreposição desfeita.
#[test]
fn pe_nao_atira_o_liquido() {
    if !ligar() {
        return;
    }
    let mut c = scenes::empty(Dim::D3, 3);
    let t = particle_of(&c.sim, c.mats.water, BodyId::NONE);
    // uma gota de cada lado, sem se tocarem, 2 cm para dentro da esfera
    for x in [-1.0f32, 1.0] {
        c.sim.spawn_particle(ParticleDesc {
            pos: Vec3::new(x * (0.28 + t.radius), 2.0, 0.0),
            ..t
        });
    }
    let v = 1.0;
    let mut cpu = c.sim;
    cpu.moveis = vec![ColisorMovel {
        chave: 1,
        shape: Collider::Sphere {
            center: Vec3::Y * 2.0,
            radius: 0.3,
        },
        material: cpu.particles.material[0],
        centro: Vec3::Y * 2.0,
        velocidade: Vec3::X * v,
        angular: Vec3::ZERO,
        pe: true,
        campo: None,
    }];
    let mut gpu = na_gpu(cpu.clone());
    cpu.definir_motor(Motor::Cpu);
    cpu.step();
    gpu.step();
    let teto = v + cpu.config.gravity.length() * cpu.config.dt + 1e-3;
    for i in 0..2 {
        let (a, b) = (cpu.particles.vel[i], gpu.particles.vel[i]);
        assert!(a.length() <= teto && b.length() <= teto, "{a} e {b}");
        assert!((a - b).length() < 0.02, "CPU {a}, GPU {b}");
    }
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
        pe: false,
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
