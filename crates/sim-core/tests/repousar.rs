//! `Sim::repousar`: um pano que o vento não deixa parar dorme na pose em que está, não custa ligação nenhuma e
//! acorda inteiro ao toque, igual na CPU e na GPU, ao reabrir um estado salvo e com qualquer número de threads.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_rigid_block, spawn_rope};
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
use sim_core::sim::Dim;
use sim_core::{Motor, Sim, scenes};

/// Motores disponíveis nesta máquina.
fn motores() -> Vec<Motor> {
    #[cfg(feature = "gpu")]
    if sim_core::gpu::enable_shared(true).is_ok() {
        return vec![Motor::Cpu, Motor::Gpu];
    }
    vec![Motor::Cpu]
}

/// Bandeira ao vento, já balançando, e as partículas móveis dela.
fn bandeira(motor: Motor) -> (Sim, Vec<u32>) {
    let mut s = scenes::flag(Dim::D3).sim;
    s.definir_motor(motor);
    s.step_n(90);
    let p = &s.particles;
    let ids = (p.alive())
        .filter(|&i| p.inv_mass[i as usize] > 0.0)
        .collect();
    (s, ids)
}

/// Quanto a bola passou para trás do pano no ponto dele mais perto dela, m (negativo = continua na frente).
fn passou(sim: &Sim, ids: &[u32], bola: u32) -> f32 {
    let p = &sim.particles;
    let x = p.pos[bola as usize];
    let lado = |i: u32| (p.pos[i as usize] - x).truncate().length();
    let perto = (ids.iter().copied()).min_by(|&a, &b| lado(a).total_cmp(&lado(b)));
    match perto {
        Some(i) if lado(i) < 0.05 => p.pos[i as usize].z - x.z,
        _ => f32::MIN,
    }
}

fn maior(sim: &Sim, ids: &[u32], de: &[Vec3]) -> f32 {
    ids.iter()
        .map(|&i| (sim.particles.pos[i as usize] - de[i as usize]).length())
        .fold(0.0, f32::max)
}

#[test]
fn dorme_em_movimento_e_fica_na_pose() {
    for motor in motores() {
        let (mut s, ids) = bandeira(motor);
        let rapida = (ids.iter())
            .map(|&i| s.particles.vel[i as usize].length())
            .fold(0.0, f32::max);
        assert!(rapida > 0.3, "{motor:?}: a bandeira parou: {rapida} m/s");
        assert_eq!(s.total_dormindo(), 0, "{motor:?}");
        let antes = s.particles.pos.clone();
        // o pano todo, com o mastro junto: as fixas ficam de fora
        let todas: Vec<u32> = s.particles.alive().collect();
        let ilha = s.repousar(&todas).expect("ilha");
        assert!(s.em_repouso(ilha));
        s.step();
        // na GPU a pose é a do passo que estava em voo
        let passo = maior(&s, &ids, &antes);
        println!("{motor:?}: {rapida:.2} m/s ao dormir, anda {passo:.4} m até parar");
        assert!(passo <= rapida * s.config.dt * 2.0 + 1e-6, "{passo}");
        let pose = s.particles.pos.clone();
        if motor == Motor::Cpu {
            assert_eq!(pose, antes, "dormir mudou a pose");
        }
        for _ in 0..180 {
            s.step();
            assert!(s.em_repouso(ilha), "{motor:?}: acordou sozinha");
        }
        assert_eq!(s.particles.pos, pose, "{motor:?}: andou dormindo");
        assert_eq!(s.total_dormindo() as usize, ids.len());
        assert!(
            ids.iter()
                .all(|&i| s.particles.vel[i as usize] == Vec3::ZERO)
        );
        assert!(ids.iter().all(|&i| s.ilha(i) == Some(ilha)));
    }
}

#[test]
fn ao_toque_acorda_inteira_sem_salto() {
    for motor in motores() {
        let (mut s, ids) = bandeira(motor);
        // a mesma bandeira sem a bola e sem nunca ter dormido (na CPU, que não tem passo em voo com a velocidade de antes)
        let (mut livre, _) = bandeira(Motor::Cpu);
        let ilha = s.repousar(&ids).expect("ilha");
        s.step_n(30);
        assert!(s.em_repouso(ilha));
        let pose = s.particles.pos.clone();
        // largada parada na mesma pose: o que o vento e as ligações a fazem andar
        livre.particles.pos.clone_from(&pose);
        livre.particles.prev.clone_from(&pose);
        livre.particles.vel.fill(Vec3::ZERO);
        // uma bola que vem de lado, na altura do meio do pano
        let meio = ids.iter().map(|&i| pose[i as usize]).sum::<Vec3>() / ids.len() as f32;
        let m = s.particles.material[ids[0] as usize];
        let bola = s.spawn_particle(ParticleDesc {
            pos: meio + Vec3::Z * 0.8,
            vel: Vec3::Z * -4.0,
            radius: 0.06,
            ..particle_of(&s, m, BodyId(9))
        });
        let mut acordou = None;
        for k in 0..60 {
            let antes = s.particles.pos.clone();
            s.step();
            let n = ids.iter().filter(|&&i| s.dormindo(i)).count();
            assert!(
                n == 0 || n == ids.len(),
                "{motor:?}: dormem {n} no passo {k}"
            );
            if n == 0 {
                assert!(!s.em_repouso(ilha));
                acordou = Some((k, maior(&s, &ids, &antes)));
                break;
            }
            assert_eq!(maior(&s, &ids, &pose), 0.0, "{motor:?}: andou dormindo");
        }
        let (k, salto) = acordou.expect("a bola passou sem acordar");
        // passos em que o pano andou: o do toque, se já andou nele, e os dois de depois
        let andou = 2 + (salto > 0.0) as u32;
        livre.step();
        let solta = maior(&livre, &ids, &pose);
        livre.step_n(andou - 1);
        let solta_depois = maior(&livre, &ids, &pose);
        s.step_n(2);
        // quem está junto da bola é empurrado por ela, que na GPU ainda anda um passo antes de o pano responder; o
        // resto só pode andar o que o vento e as ligações puxam
        let x = s.particles.pos[bola as usize];
        let (perto, longe): (Vec<u32>, Vec<u32>) =
            (ids.iter().copied()).partition(|&i| (pose[i as usize] - x).truncate().length() < 0.2);
        let (perto, longe) = (maior(&s, &perto, &pose), maior(&s, &longe, &pose));
        println!("{motor:?}: acorda no passo {k}, salta {salto:.4} m");
        println!("  2 passos depois: {perto:.4} junto da bola, {longe:.4} longe dela");
        println!("  sem a bola: {solta:.4} m no primeiro passo, {solta_depois:.4} em {andou}");
        // 5% para o que a bola puxa pelas ligações: medido, 0,2% nos dois motores (0,0573 m contra 0,0572 na CPU, 0,0618
        // contra 0,0617 na placa). A pose de cada motor já entra na referência; entre os dois ela muda isso em 8%.
        // Acordar com 2 m/s, de propósito, dá 0,0942 contra 0,0572: 65% acima
        assert!(
            salto < 1.05 * solta,
            "{motor:?}: salto {salto}, sem bola {solta}"
        );
        assert!(
            longe < 1.05 * solta_depois,
            "{motor:?}: {longe}, sem bola {solta_depois}"
        );
        // junto da bola, o que ela anda em 3 passos a 4 m/s
        assert!(perto < 4.0 * 3.0 * s.config.dt, "{motor:?}: {perto}");
        let mut atras = f32::MIN;
        for _ in 0..60 {
            s.step();
            atras = atras.max(passou(&s, &ids, bola));
        }
        println!("  a bola passa no máximo {atras:.4} m para trás do pano");
        assert!(
            atras < 0.0,
            "{motor:?}: a bola atravessou o pano: {atras} m"
        );
        assert!((s.particles.pos.iter()).all(|x| x.is_finite()), "{motor:?}");
        // e volta a dormir quando pedirem
        let outra = s.repousar(&ids).expect("de novo");
        assert_ne!(outra, ilha);
        s.step_n(3);
        assert!(s.em_repouso(outra) && !s.em_repouso(ilha));
    }
}

/// Fogo, enchente e vento forte são vistos por quem pediu o repouso; corte e colisor, pela simulação.
#[test]
fn acorda_a_pedido_e_por_corte() {
    for motor in motores() {
        for modo in ["pedido", "corte", "fogo"] {
            let (mut s, ids) = bandeira(motor);
            let ilha = s.repousar(&ids).expect("ilha");
            s.step_n(4);
            assert!(s.em_repouso(ilha));
            let i = ids[ids.len() / 2];
            match modo {
                "pedido" => s.acordar_particulas(&[i]),
                "corte" => s.despawn_particle(i),
                _ => s.particles.flags[i as usize].insert(ParticleFlags::BURNING),
            }
            // na GPU o que se edita vale no passo que sai agora e chega no seguinte
            s.step_n(2);
            assert!(!s.em_repouso(ilha), "{motor:?}: {modo}");
            let n = ids.iter().filter(|&&i| s.dormindo(i)).count();
            assert_eq!(n, 0, "{motor:?}: {modo}");
        }
    }
}

#[test]
fn pedido_invalido_nao_muda_nada() {
    let (mut s, ids) = bandeira(Motor::Cpu);
    let antes = s.state_hash();
    let mastro: Vec<u32> = (s.particles.alive())
        .filter(|&i| s.particles.inv_mass[i as usize] <= 0.0)
        .collect();
    assert_eq!(s.repousar(&[]), None);
    assert_eq!(s.repousar(&mastro), None);
    assert!(!s.em_repouso(0) && !s.em_repouso(77));
    s.config.sono = false;
    assert_eq!(s.repousar(&ids), None);
    s.config.sono = true;
    assert_eq!(s.state_hash(), antes);
    s.particles.flags[ids[3] as usize].insert(ParticleFlags::BURNING);
    assert_eq!(s.repousar(&ids), None);
    assert_eq!(s.total_dormindo(), 0);
}

/// Salvar logo depois do pedido, ainda com o passo em voo, ou já dormindo: a continuação é a mesma, bit a bit.
#[test]
fn salvo_no_meio_continua_igual() {
    for motor in motores() {
        for quando in [0u32, 5] {
            let rodar = |salvar: bool| {
                let (mut s, ids) = bandeira(motor);
                let ilha = s.repousar(&ids).expect("ilha");
                s.step_n(quando);
                if salvar {
                    let foto = postcard::to_allocvec(&s).expect("serializa");
                    s = postcard::from_bytes(&foto).expect("desserializa");
                }
                assert!(s.em_repouso(ilha));
                s.step_n(20);
                assert!(
                    s.em_repouso(ilha),
                    "{motor:?}, {quando}: o repouso se perdeu"
                );
                s.apply_impulse(ids[40], Vec3::Z * 0.01);
                s.step_n(20);
                s.state_hash()
            };
            assert_eq!(rodar(false), rodar(true), "{motor:?}, {quando}");
        }
    }
}

#[test]
fn mesmo_resultado_com_uma_ou_sete_threads() {
    let rodar = |n: usize| {
        let t = rayon::ThreadPoolBuilder::new().num_threads(n).build();
        t.expect("threads").install(|| {
            let (mut s, ids) = bandeira(Motor::Cpu);
            s.repousar(&ids).expect("ilha");
            s.step_n(30);
            s.apply_impulse(ids[40], Vec3::Z * 0.01);
            s.step_n(30);
            s.state_hash()
        })
    };
    assert_eq!(rodar(1), rodar(7));
}

/// O que está acordado não percebe que o vizinho dorme: uma corda longe do pano anda igual com ele dormindo ou
/// ausente, nos dois motores.
#[test]
fn quem_dorme_nao_muda_o_resto() {
    for motor in motores() {
        let rodar = |pano: bool| {
            let mut s = scenes::flag(Dim::D3).sim;
            s.definir_motor(motor);
            let ids: Vec<u32> = s.particles.alive().collect();
            let mat = s.particles.material[0];
            let t = particle_of(&s, mat, BodyId(5));
            let (a, b) = (Vec3::new(20.0, 3.0, 0.0), Vec3::new(21.0, 3.0, 0.0));
            let corda = spawn_rope(&mut s, a, b, 20, 0.02, t, 1e-7, 1e-3, false).particles;
            s.particles.flags[corda[0] as usize].insert(ParticleFlags::FIXED);
            s.particles.inv_mass[corda[0] as usize] = 0.0;
            s.config.substeps = 8;
            s.config.max_substeps = 8;
            s.invalidate_topology();
            s.step();
            if pano {
                s.repousar(&ids).expect("ilha");
            } else {
                ids.iter().for_each(|&i| s.despawn_particle(i));
            }
            s.step_n(90);
            (corda.iter())
                .map(|&i| s.particles.pos[i as usize])
                .collect::<Vec<_>>()
        };
        let (com, sem) = (rodar(true), rodar(false));
        let d = (com.iter().zip(&sem))
            .map(|(a, b)| (*a - *b).length())
            .fold(0.0, f32::max);
        println!("{motor:?}: a corda difere {d:.6} m com o pano dormindo");
        assert!(d < 1e-3, "{motor:?}: {d}");
    }
}

/// Custo do passo com muitos panos: acordados, dormindo e sem nenhum. Só mede: rode com a máquina livre.
#[test]
#[ignore = "medida de custo"]
fn custo_de_quem_dorme() {
    for motor in motores() {
        let medir = |modo: &str| {
            let mut s = scenes::flag(Dim::D3).sim;
            s.definir_motor(motor);
            s.config.substeps = 16;
            s.config.max_substeps = 16;
            let mat = s.particles.material[0];
            let t = particle_of(&s, mat, BodyId(5));
            let mut ids: Vec<u32> = s.particles.alive().collect();
            for k in 0..300 {
                let x = Vec3::new(3.0 + (k % 20) as f32 * 0.5, 3.0, 1.0 + (k / 20) as f32);
                let fim = x - Vec3::Y * 2.0;
                let c = spawn_rope(&mut s, x, fim, 40, 0.02, t, 1e-7, 1e-3, false).particles;
                s.particles.flags[c[0] as usize].insert(ParticleFlags::FIXED);
                s.particles.inv_mass[c[0] as usize] = 0.0;
                ids.extend(c);
            }
            s.invalidate_topology();
            s.step_n(30);
            match modo {
                "dormindo" => drop(s.repousar(&ids).expect("ilha")),
                "nenhum" => ids[1..].iter().for_each(|&i| s.despawn_particle(i)),
                _ => {}
            }
            s.step_n(10);
            let mut ms: Vec<f64> = (0..120)
                .map(|_| {
                    let t = std::time::Instant::now();
                    s.step();
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!(
                "{motor:?}, {modo}: {:.2} ms por passo de 16 subpassos",
                ms[60]
            );
        };
        ["acordados", "dormindo", "nenhum"]
            .iter()
            .for_each(|m| medir(m));
    }
}

/// A água sobe da fundação molhada para a parede que dorme tanto quanto para a que nunca dormiu, sem a acordar e sem se
/// perder no caminho. A fundação é fixa e
/// não dorme: quando ela passava de 10% mais molhada que a parede, a construção inteira acordava sem nada se mexer.
#[test]
fn parede_que_dorme_se_molha_pela_fundacao() {
    const R: f32 = 0.05;
    let rodar = |motor: Motor, dorme: bool| {
        let mut s = scenes::empty(Dim::D3, 3);
        s.sim.definir_motor(motor);
        s.sim.config.thermal = true;
        // sem ar, nada evapora
        s.sim.config.ambient_exchange = 0.0;
        let mut t = particle_of(&s.sim, s.mats.wood, BodyId(1));
        t.temperature = s.sim.config.ambient_temperature;
        let b = spawn_rigid_block(&mut s.sim, Vec3::splat(R), [6, 10, 2], R, t, 1.0, None);
        let (pe, parede): (Vec<u32>, Vec<u32>) =
            (b.particles.iter()).partition(|&&i| s.sim.particles.pos[i as usize].y < 2.0 * R);
        for &i in &pe {
            let p = &mut s.sim.particles;
            p.flags[i as usize].insert(ParticleFlags::FIXED);
            p.moisture[i as usize] = 0.3;
        }
        let agua = |s: &Sim, ids: &[u32]| {
            (ids.iter().map(|&i| s.particles.moisture[i as usize])).sum::<f32>()
        };
        s.sim.step();
        s.sim.config.sono = dorme;
        if dorme {
            s.sim.repousar(&parede).expect("parede presa ao pé");
        }
        let total = agua(&s.sim, &b.particles);
        for passo in 0..600 {
            s.sim.step();
            assert!(
                parede.iter().all(|&i| s.sim.dormindo(i)) == dorme,
                "{motor:?}: acordou no passo {passo}"
            );
        }
        let (fim, subiu) = (agua(&s.sim, &b.particles), agua(&s.sim, &parede));
        println!("{motor:?}, dorme {dorme}: {subiu:.3} de {total:.3} subiram, sobra {fim:.3}");
        assert!(
            (fim - total).abs() < 0.01 * total,
            "{motor:?}: {total} -> {fim}"
        );
        subiu
    };
    for motor in motores() {
        let (a, b) = (rodar(motor, true), rodar(motor, false));
        assert!(
            (a - b).abs() < 0.1 * b,
            "{motor:?}: {a} dormindo, {b} acordada"
        );
    }
}
