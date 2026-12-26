//! Sair de uma sobreposição não dá velocidade a ninguém: nem a quem está dentro do chão, nem a quem é empurrado.

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::collider::{ColisorMovel, Collider, StaticCollider};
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

/// Chão plano e um corpo rígido de `kg` com o fundo a `y` dele.
fn cena(motor: Motor, dim: Dim, n: [u32; 3], kg: f32, y: f32) -> (Sim, Vec<usize>) {
    let mut s = scenes::empty(dim, 7);
    let material = s.mats.ground;
    let sim = &mut s.sim;
    let shape = Collider::Plane {
        normal: Vec3::Y,
        offset: 0.0,
    };
    sim.colliders.push(StaticCollider { shape, material });
    sim.definir_motor(motor);
    let n = if dim == Dim::D2 { [n[0], n[1], 1] } else { n };
    let t = ParticleDesc {
        mass: kg / (n[0] * n[1] * n[2]) as f32,
        ..particle_of(sim, material, BodyId(1))
    };
    let em = Vec3::new(
        0.0,
        y + R,
        if dim == Dim::D2 {
            0.0
        } else {
            -R * (n[2] - 1) as f32
        },
    );
    let b = spawn_rigid_block(sim, em, n, R, t, 1.0, None);
    let ids = b.particles.iter().map(|&i| i as usize).collect();
    (s.sim, ids)
}

fn media(v: &[Vec3], ids: &[usize]) -> Vec3 {
    ids.iter().map(|&i| v[i]).sum::<Vec3>() / ids.len() as f32
}

/// Um corpo que não escoa, enterrado no chão, volta à superfície sem pular; quem já está nela não afunda, por mais
/// alta que seja a pilha que carrega.
#[test]
fn enterrado_no_chao_sai_sem_pular() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            // camadas, quanto está enterrado, e quanto pode ficar abaixo da superfície no fim
            for (alto, fundo, resta) in [
                (4, 0.0, 0.05 * R),
                (4, 0.03, 0.05 * R),
                (4, 0.09, 0.05 * R),
                (40, 0.0, 0.1 * R),
                (40, 0.03, 0.03),
            ] {
                let (mut s, ids) = cena(
                    motor,
                    Dim::D3,
                    [4, alto, 4],
                    3.0 * alto as f32 * 16.0,
                    -fundo,
                );
                s.config.substeps = subpassos;
                s.config.tempo_sono = 1e3;
                let y0 = media(&s.particles.pos, &ids).y + fundo;
                let mut pula = f32::MIN;
                for _ in 0..180 {
                    s.step();
                    pula = pula.max(media(&s.particles.pos, &ids).y - y0);
                }
                let fim = media(&s.particles.pos, &ids).y - y0;
                println!(
                    "{motor:?} {subpassos} subpassos, {alto} camadas, {:.0} mm enterrado: passa {:.2} mm da superfície, \
                     termina a {:.2}",
                    fundo * 1e3,
                    pula * 1e3,
                    fim * 1e3
                );
                // um décimo do raio: 1 cm
                if pula > 0.1 * R || fim < -resta {
                    ruins.push(format!(
                        "{motor:?} {subpassos} {alto} {fundo}: {pula} {fim}"
                    ));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Corpos que dormem ao lado não mudam nada: quem sai é o enterrado, e quem dorme fica onde está.
#[test]
fn enterrado_ao_lado_de_quem_dorme() {
    for motor in motores() {
        let (mut s, _) = cena(motor, Dim::D3, [4, 4, 4], 200.0, 0.0);
        let t = particle_of(&s, s.colliders[0].material, BodyId(2));
        let ao_lado = |s: &mut Sim, x: f32, y: f32| -> Vec<usize> {
            let em = Vec3::new(x, y + R, 0.0);
            let b = spawn_rigid_block(s, em, [4, 4, 4], R, t, 1.0, None);
            b.particles.iter().map(|&i| i as usize).collect()
        };
        ao_lado(&mut s, 2.0, 0.0);
        let dormem = s.particles.pos.len() as u32;
        for _ in 0..900 {
            s.step();
            if s.total_dormindo() == dormem {
                break;
            }
        }
        assert_eq!(s.total_dormindo(), dormem, "{motor:?}: não dormiram");
        let parados = s.particles.pos.clone();
        // o terceiro grupo, com os dois primeiros fora da lista
        let ids = ao_lado(&mut s, 5.0, -0.03);
        let y0 = media(&s.particles.pos, &ids).y + 0.03;
        let mut pula = f32::MIN;
        for _ in 0..60 {
            s.step();
            pula = pula.max(media(&s.particles.pos, &ids).y - y0);
        }
        let fim = media(&s.particles.pos, &ids).y - y0;
        println!("{motor:?}: ao lado de quem dorme, passa {pula:.4} m e termina a {fim:.4}");
        assert!(pula < 0.1 * R && fim > -0.05 * R, "{motor:?}: {pula} {fim}");
        assert_eq!(s.particles.pos[..parados.len()], parados[..], "{motor:?}");
    }
}

/// Altura do meio de cada corpo de `ids` ao longo de `n` passos: a maior e a do fim, sobre a do começo.
fn alturas(s: &mut Sim, ids: &[Vec<usize>], n: usize) -> Vec<(f32, f32)> {
    let y = |s: &Sim, c: &[usize]| media(&s.particles.pos, c).y;
    let y0: Vec<f32> = ids.iter().map(|c| y(s, c)).collect();
    let mut v = vec![(f32::MIN, 0.0); ids.len()];
    for _ in 0..n {
        s.step();
        for ((c, y0), (maior, fim)) in ids.iter().zip(&y0).zip(&mut v) {
            *fim = y(s, c) - y0;
            *maior = maior.max(*fim);
        }
    }
    v
}

/// Só uma ponta enterrada: ela sai, e o corpo tomba no lugar em vez de pular.
#[test]
fn uma_ponta_enterrada_nao_faz_pular() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for fundo in [0.03f32, 0.09] {
                for graus in [10.0f32, 30.0] {
                    let (mut s, ids) = cena(motor, Dim::D3, [8, 2, 4], 200.0, 0.0);
                    s.config.substeps = subpassos;
                    let q = glam::Quat::from_rotation_z(graus.to_radians());
                    let c = media(&s.particles.pos, &ids);
                    for &i in &ids {
                        s.particles.pos[i] = c + q * (s.particles.pos[i] - c);
                    }
                    let baixo = ids
                        .iter()
                        .map(|&i| s.particles.pos[i].y)
                        .fold(f32::MAX, f32::min);
                    for &i in &ids {
                        s.particles.pos[i].y += R - fundo - baixo;
                    }
                    let (pula, _) = alturas(&mut s, std::slice::from_ref(&ids), 180)[0];
                    let fim = media(&s.particles.pos, &ids).y - 2.0 * R;
                    println!(
                        "{motor:?} {subpassos} subpassos, ponta a {graus} graus {fundo} m enterrada: o meio sobe \
                         {pula:.4} m, termina a {fim:.4}"
                    );
                    // o meio sobe no máximo o que a ponta tinha a sair
                    if pula > fundo + 0.1 * R || fim.abs() > 0.1 * R {
                        ruins.push(format!(
                            "{motor:?} {subpassos} {fundo} {graus}: {pula} {fim}"
                        ));
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O corpo de 200 kg posto `fundo` dentro de uma rampa de 20 graus com atrito 1: quanto andou em 3 s. A rampa é o chão
/// plano com a gravidade inclinada.
fn na_rampa(motor: Motor, subpassos: u32, fundo: f32) -> Vec3 {
    let (mut s, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, -fundo);
    (s.config.substeps, s.config.tempo_sono) = (subpassos, 1e3);
    let (seno, cosseno) = 20.0f32.to_radians().sin_cos();
    s.config.gravity = Vec3::new(seno, -cosseno, 0.0) * 9.81;
    let mut aspero = *s.materials.get(s.colliders[0].material);
    aspero.friction = 1.0;
    let material = s.materials.push(aspero);
    s.colliders[0].material = material;
    ids.iter().for_each(|&i| s.particles.material[i] = material);
    let c0 = media(&s.particles.pos, &ids);
    s.step_n(180);
    let fim = media(&s.particles.pos, &ids) - c0;
    println!(
        "RAMPA {motor:?} {subpassos} subpassos, {fundo} m dentro: desce {:.2} mm em 3 s, sobe {:.2}",
        fim.x * 1e3,
        fim.y * 1e3
    );
    fim
}

/// Numa rampa com atrito de sobra, o corpo posto dentro dela sai sem escorregar mais que o que já estava em cima.
#[test]
fn enterrado_na_rampa_nao_escorrega() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            let em_cima = na_rampa(motor, subpassos, 0.0);
            for fundo in [0.03, 0.09] {
                let fim = na_rampa(motor, subpassos, fundo);
                // 1 cm a mais que ele, o mesmo da pilha que não desliza
                if (fim.x - em_cima.x).hypot(fim.z) > 0.01 {
                    ruins.push(format!("{motor:?} {subpassos} {fundo}: {fim}"));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O que a rampa deveria fazer com o corpo que está em cima dela: nada. Medido em 25/12/2026, nos dois motores e igual
/// antes da regra da saída: desce 126 mm em 3 s com 4 subpassos, e 21 (CPU) e 23 (GPU) com 24.
#[test]
#[ignore = "defeito conhecido: o corpo apoiado escorrega devagar em rampa que o atrito segura"]
fn parado_na_rampa_fica_parado() {
    for motor in motores() {
        for subpassos in [4, 24] {
            let fim = na_rampa(motor, subpassos, 0.0);
            assert!(fim.x.hypot(fim.z) <= 0.01, "{motor:?} {subpassos}: {fim}");
        }
    }
}

/// O corpo alto assenta uns 3 mm abaixo da superfície e a marca dele só acaba pelo prazo, contado enquanto está acordado:
/// quando ela acaba nada salta, e ele dorme; se dorme antes, com a marca, e o acordam, também não salta.
#[test]
fn o_fim_da_marca_nao_salta_e_o_corpo_dorme() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for (alto, dorme_antes) in [4, 20, 25].map(|a| [(a, false), (a, true)]).concat() {
            let (mut s, ids) = cena(motor, Dim::D3, [8, alto, 8], 192.0 * alto as f32, -0.09);
            (s.config.dt, s.config.substeps) = (1.0 / 240.0, 1);
            s.config.adaptive_substeps = false;
            let sono = s.config.tempo_sono;
            let todas = ids.len() as u32;
            let dormir = |s: &mut Sim| {
                s.config.tempo_sono = sono;
                (0..2400).find(|_| {
                    s.step();
                    s.total_dormindo() == todas
                })
            };
            let y = |s: &Sim| media(&s.particles.pos, &ids).y;
            let v = |s: &Sim| media(&s.particles.vel, &ids).length();
            let mut dormiu = Some(0);
            if dorme_antes {
                dormiu = dormir(&mut s);
                s.acordar_tudo();
            }
            s.config.tempo_sono = 1e3;
            let com_marca = marcadas(&s);
            let (mut antes, mut k) = ((y(&s), v(&s)), 0);
            // acordado de novo, o que conta é desde que acordou
            let (y0, v0) = antes;
            let (mut sobe, mut corpo) = (0.0f32, 0.0f32);
            while marcadas(&s) > 0 && k < 300 {
                antes = (y(&s), v(&s));
                s.step();
                k += 1;
                if dorme_antes {
                    (sobe, corpo) = (sobe.max(y(&s) - y0), corpo.max(v(&s) - v0));
                }
            }
            for _ in 0..60 {
                (sobe, corpo) = (sobe.max(y(&s) - antes.0), corpo.max(v(&s) - antes.1));
                s.step();
            }
            let depois = dormir(&mut s);
            println!(
                "FIM {motor:?} {alto} camadas, dorme antes {dorme_antes} ({dormiu:?}, {com_marca} marcadas): a marca acaba \
                 {k} passos depois; antes {:.4} m/s, ganha {corpo:.4}, sobe {:.3} mm; volta a dormir em {depois:?}",
                antes.1,
                sobe * 1e3,
            );
            // o limiar do sono, sobre o que já havia; e 1 mm, o que ainda conta como ter saído
            let salta = corpo > s.config.limiar_sono || sobe > 1e-3;
            if marcadas(&s) > 0 || salta || dormiu.is_none() || depois.is_none() {
                ruins.push(format!(
                    "{motor:?} {alto} {dorme_antes}: {k} {corpo} {sobe}"
                ));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O corpo que dorme ainda marcado e é acordado por um tiro, por outro corpo que encosta ou depois de reabrir o save: a
/// marca acaba nos três, e ele responde como o que dormiu igual sem ela.
#[test]
fn quem_dorme_com_a_marca_acorda_sem_salto() {
    let mut ruins = Vec::new();
    for motor in motores() {
        let (mut s, ids) = cena(motor, Dim::D3, [8, 20, 8], 3840.0, -0.09);
        (s.config.dt, s.config.substeps) = (1.0 / 240.0, 1);
        s.config.adaptive_substeps = false;
        let todas = ids.len() as u32;
        (0..2400).find(|_| {
            s.step();
            s.total_dormindo() == todas
        });
        assert_eq!(s.total_dormindo(), todas, "{motor:?}: não dormiu");
        assert!(
            marcadas(&s) > 0,
            "{motor:?}: dormiu já sem a marca, o teste não vale"
        );
        s.config.tempo_sono = 1e3;
        let c0 = media(&s.particles.pos, &ids);
        for caso in ["tiro", "encosta", "save"] {
            let mut saiu = Vec::new();
            for marca in [true, false] {
                let mut e = s.clone();
                if !marca {
                    let tirar = |f: &mut ParticleFlags| f.remove(ParticleFlags::POSTA);
                    e.particles.flags.iter_mut().for_each(tirar);
                }
                if caso == "save" {
                    let foto = postcard::to_allocvec(&e).expect("salvar");
                    e = postcard::from_bytes(&foto).expect("abrir");
                    e.definir_motor(motor);
                    assert_eq!(
                        marcadas(&e) > 0,
                        marca,
                        "{motor:?}: a marca não veio do save"
                    );
                    e.acordar_tudo();
                } else {
                    let (n, kg, v) = if caso == "tiro" {
                        (2, 50.0, 15.0)
                    } else {
                        (4, 200.0, 1.0)
                    };
                    let t = ParticleDesc {
                        mass: kg / (n * n * n) as f32,
                        vel: Vec3::X * v,
                        ..particle_of(&e, e.colliders[0].material, BodyId(2))
                    };
                    let y = if caso == "tiro" { c0.y } else { R };
                    let em = Vec3::new(
                        c0.x - (8.2 + 2.0 * n as f32 - 1.0) * R,
                        y,
                        c0.z - (n - 1) as f32 * R,
                    );
                    spawn_rigid_block(&mut e, em, [n; 3], R, t, 1.0, None);
                }
                let (mut sobe, mut rapido, mut acordou, mut acaba) = (0.0f32, 0.0f32, None, None);
                for k in 1..=480 {
                    e.step();
                    sobe = sobe.max(media(&e.particles.pos, &ids).y - c0.y);
                    rapido = rapido.max(media(&e.particles.vel, &ids).length());
                    if acordou.is_none() && !ids.iter().any(|&i| e.dormindo(i as u32)) {
                        acordou = Some(k);
                    }
                    if acaba.is_none()
                        && !ids
                            .iter()
                            .any(|&i| e.particles.flags[i].0 >> ParticleFlags::SAINDO != 0)
                    {
                        acaba = Some(k);
                    }
                }
                println!(
                    "ACORDA {motor:?} {caso}, marca {marca}: acorda no passo {acordou:?}, a marca acaba no {acaba:?}; \
                     sobe {:.3} mm, chega a {rapido:.4} m/s",
                    sobe * 1e3
                );
                if acordou.is_none() || acaba.is_none() {
                    ruins.push(format!("{motor:?} {caso} {marca}: {acordou:?} {acaba:?}"));
                }
                saiu.push((sobe, rapido));
            }
            // como quem não tem a marca: 1 cm, e o limiar do sono
            let (com, sem) = (saiu[0], saiu[1]);
            if com.0 > sem.0 + 0.1 * R || com.1 > sem.1 + s.config.limiar_sono {
                ruins.push(format!("{motor:?} {caso}: {com:?} contra {sem:?}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Apoiado em dois pontos, o corpo sai dos dois sem ganhar giro: enterrado igual nos dois, sobe reto; enterrado mais num
/// do que no outro, só endireita.
#[test]
fn apoiado_em_dois_pontos_nao_gira() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for (a, b) in [(0.0f32, 0.0f32), (0.03, 0.03), (0.09, 0.09), (0.09, 0.0)] {
                let (mut s, ids) = cena(motor, Dim::D3, [16, 2, 4], 200.0, 1.0);
                s.config.substeps = subpassos;
                s.config.tempo_sono = 1e3;
                let material = s.colliders[0].material;
                let meio = media(&s.particles.pos, &ids).x;
                for (lado, topo) in [(-1.0, 1.0 + a), (1.0, 1.0 + b)] {
                    let shape = Collider::Box {
                        center: Vec3::new(meio + lado * 1.4, topo - 0.5, 0.0),
                        half: Vec3::new(0.15, 0.5, 1.0),
                        rotation: glam::Quat::IDENTITY,
                    };
                    s.colliders.push(StaticCollider { shape, material });
                }
                let y0 = media(&s.particles.pos, &ids).y;
                let (mut giro, mut sobe) = (0.0f32, 0.0f32);
                // inclinação: a altura de uma ponta sobre a da outra
                let inclina = |s: &Sim| {
                    let (mut d, mut q) = (0.0, 0.0);
                    for &i in &ids {
                        let p = s.particles.pos[i];
                        d += (p.x - meio) * (p.y - 1.0);
                        q += (p.x - meio).powi(2);
                    }
                    d / q
                };
                for _ in 0..180 {
                    s.step();
                    giro = giro.max(inclina(&s).abs());
                    sobe = sobe.max(media(&s.particles.pos, &ids).y - y0);
                }
                let (fim, certo) = (inclina(&s), (b - a) / 2.8);
                println!(
                    "{motor:?} {subpassos} subpassos, apoios {a} e {b} m dentro: sobe {sobe:.4} m, inclina até \
                     {giro:.4}, termina a {fim:.4} de {certo:.4}"
                );
                if sobe > a.max(b) + 0.1 * R
                    || giro > certo.abs() + 0.01
                    || (fim - certo).abs() > 0.01
                {
                    ruins.push(format!(
                        "{motor:?} {subpassos} {a} {b}: {sobe} {giro} {fim}"
                    ));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Pilha de quatro corpos sem nada enterrado, um `desvio` para o lado nos de número ímpar, por 10 s: de cada um sobre o
/// de baixo, quanto desceu, quanto andou de lado e a menor distância entre partículas dos dois.
fn pilha_limpa(motor: Motor, subpassos: u32, desvio: f32) -> Vec<(f32, f32, f32)> {
    let (mut s, ids) = cena(motor, Dim::D3, [4, 2, 4], 100.0, 0.0);
    s.config.substeps = subpassos;
    s.config.tempo_sono = 1e3;
    let mut corpos = vec![ids];
    for k in 1..4u32 {
        let t = ParticleDesc {
            mass: 100.0 / 32.0,
            ..particle_of(&s, s.colliders[0].material, BodyId(1 + k))
        };
        let d = if k % 2 == 1 { desvio } else { 0.0 };
        let em = Vec3::new(d, k as f32 * 4.0 * R + R, d - 3.0 * R);
        let b = spawn_rigid_block(&mut s, em, [4, 2, 4], R, t, 1.0, None);
        corpos.push(b.particles.iter().map(|&i| i as usize).collect());
    }
    let meios =
        |s: &Sim| -> Vec<Vec3> { corpos.iter().map(|c| media(&s.particles.pos, c)).collect() };
    let antes = meios(&s);
    s.step_n(600);
    let agora = meios(&s);
    (1..4)
        .map(|k| {
            let d = (agora[k] - antes[k]) - (agora[k - 1] - antes[k - 1]);
            let p = &s.particles.pos;
            let pares = corpos[k]
                .iter()
                .flat_map(|&a| corpos[k - 1].iter().map(move |&b| (a, b)));
            let perto = pares
                .map(|(a, b)| p[a].distance(p[b]))
                .fold(f32::MAX, f32::min);
            (-d.y, d.with_y(0.0).length(), perto)
        })
        .collect()
}

/// Corpos empilhados não se atravessam. A face é feita de esferas, e o de cima ainda desliza até cada esfera cair no vão
/// entre quatro do de baixo, 5,9 cm: é defeito conhecido, guardado em [`pilha_limpa_nao_desliza`].
#[test]
fn pilha_limpa_nao_se_atravessa() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for (k, (desce, lado, perto)) in
                pilha_limpa(motor, subpassos, 0.0).into_iter().enumerate()
            {
                println!(
                    "{motor:?} {subpassos} subpassos, corpo {} sobre o de baixo: desce {desce:.4} m, anda {lado:.4} m \
                     de lado, distância {perto:.4}",
                    k + 1
                );
                if perto < 0.95 * 2.0 * R || desce > 0.6 * R + 0.1 * R {
                    ruins.push(format!("{motor:?} {subpassos} {k}: {desce} {perto}"));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O que a pilha deveria fazer: ficar onde está.
#[test]
#[ignore = "defeito conhecido: sem contato por face, a esfera de cima rola para o vão entre as de baixo"]
fn pilha_limpa_nao_desliza() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for (subpassos, desvio) in [(4, 0.0f32), (4, 0.003), (24, 0.003)] {
            for (k, (_, lado, _)) in pilha_limpa(motor, subpassos, desvio)
                .into_iter()
                .enumerate()
            {
                if lado > 0.01 {
                    ruins.push(format!("{motor:?} {subpassos} {desvio} {k}: {lado}"));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

fn marcadas(s: &Sim) -> usize {
    let posta = |f: &ParticleFlags| f.0 >> ParticleFlags::SAINDO != 0;
    s.particles.flags.iter().filter(|f| posta(f)).count()
}

/// Só quem foi posto dentro do chão está saindo dele: a marca vai no save, e quem abre no meio da saída segue igual.
#[test]
fn salvo_no_meio_da_saida_segue_igual() {
    for motor in motores() {
        let (mut s, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, -0.09);
        (s.config.dt, s.config.substeps) = (1.0 / 240.0, 24);
        let y0 = media(&s.particles.pos, &ids).y;
        s.step();
        s.step();
        let saindo = marcadas(&s);
        assert_eq!(
            saindo,
            ids.len(),
            "{motor:?}: o corpo inteiro ainda está saindo"
        );
        let foto = postcard::to_allocvec(&s).expect("salvar");
        let mut volta: Sim = postcard::from_bytes(&foto).expect("abrir");
        volta.definir_motor(motor);
        let mut maior = 0.0f32;
        for _ in 0..240 {
            s.step();
            volta.step();
            maior = maior.max(media(&volta.particles.pos, &ids).y - y0);
        }
        assert_eq!(s.state_hash(), volta.state_hash(), "{motor:?}");
        assert_eq!(marcadas(&volta), 0, "{motor:?}: a marca acaba");
        assert!(maior < 0.09 + 0.1 * R, "{motor:?}: subiu {maior} m");
    }
}

/// O corpo de 200 kg, posto `fundo` dentro do chão, leva uma pancada enquanto sai: a velocidade dele e a de quem bate,
/// dez subpassos depois do contato (1,7 ms). `None`: ninguém bateu. Sem atrito, para só a pancada contar.
fn pancada(motor: Motor, caso: &str, fundo: f32) -> Option<(Vec3, Vec3)> {
    let (mut s, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, -fundo);
    (s.config.dt, s.config.substeps) = (1.0 / 5760.0, 1);
    (s.config.adaptive_substeps, s.config.tempo_sono) = (false, 1e3);
    let mut liso = *s.materials.get(s.colliders[0].material);
    (liso.friction, liso.restitution) = (0.0, 0.5);
    let material = s.materials.push(liso);
    s.colliders[0].material = material;
    ids.iter().for_each(|&i| s.particles.material[i] = material);
    let c = media(&s.particles.pos, &ids);
    let (em, chega) = match caso {
        "tiro" => (Vec3::new(c.x - 7.05 * R, c.y - R, c.z - R), Vec3::X * 15.0),
        "queda" => (Vec3::new(c.x - R, c.y + 5.05 * R, c.z - R), Vec3::Y * -8.0),
        _ => (Vec3::ZERO, Vec3::X * 5.0),
    };
    let outro: Vec<usize> = if caso == "parede" {
        ids.iter().for_each(|&i| s.particles.vel[i] = chega);
        let shape = Collider::Plane {
            normal: Vec3::NEG_X,
            offset: -(c.x + 4.05 * R),
        };
        s.colliders.push(StaticCollider { shape, material });
        ids.clone()
    } else {
        let t = ParticleDesc {
            mass: 50.0 / 8.0,
            vel: chega,
            ..particle_of(&s, material, BodyId(2))
        };
        let b = spawn_rigid_block(&mut s, em, [2, 2, 2], R, t, 1.0, None);
        b.particles.iter().map(|&i| i as usize).collect()
    };
    let rumo = chega.normalize();
    for _ in 0..60 {
        s.step();
        if media(&s.particles.vel, &outro).dot(rumo) < 0.95 * chega.length() {
            s.step_n(10);
            return Some((
                media(&s.particles.vel, &ids),
                media(&s.particles.vel, &outro),
            ));
        }
    }
    None
}

/// Quem ainda está saindo do chão e leva uma pancada, ou bate em algo novo, reage como quem já está em cima dele.
#[test]
fn atingido_durante_a_saida_reage_igual() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for (caso, chega) in [("tiro", 15.0f32), ("parede", 5.0)] {
            let (Some((a, b)), Some((a0, b0))) =
                (pancada(motor, caso, 0.09), pancada(motor, caso, 0.0))
            else {
                ruins.push(format!("{motor:?} {caso}: não houve batida"));
                continue;
            };
            println!("{motor:?} {caso}: saindo {a:.3} e {b:.3}; no chão {a0:.3} e {b0:.3}");
            // a batida existiu: quem bate perdeu ao menos metade da velocidade
            if b0.x > 0.5 * chega {
                ruins.push(format!("{motor:?} {caso}: quase não bateu, {b0}"));
            }
            let dif = (a.x - a0.x).abs().max((b.x - b0.x).abs());
            if dif > 0.05 * chega {
                ruins.push(format!("{motor:?} {caso}: {dif} m/s de {chega}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Medido em 25/12/2026, na CPU, com um bloco de 50 kg que cai a 8 m/s: em cima de quem está saindo do chão ele volta a
/// 4,3 a 9,5 m/s; sem a marca da saída, a 14 a 20 m/s; em cima de quem já está no chão, a 0,3 a 1,5 m/s.
#[test]
#[ignore = "defeito conhecido: o corpo que sobe entra no de cima, e separar os dois vira velocidade"]
fn quem_cai_em_quem_sai_nao_e_lancado() {
    for motor in motores() {
        let (_, saindo) = pancada(motor, "queda", 0.09).expect("bateu");
        let (_, no_chao) = pancada(motor, "queda", 0.0).expect("bateu");
        println!("{motor:?}: saindo {saindo:.3}, no chão {no_chao:.3}");
        let dif = (saindo.y - no_chao.y).abs();
        assert!(dif <= 0.05 * 8.0, "{motor:?}: {dif} m/s de 8");
    }
}

/// Contato que se forma jogando não é saída: quem cai, por mais que entre no chão, nunca ganha a marca.
#[test]
fn quem_cai_nao_ganha_a_marca() {
    for motor in motores() {
        let (mut s, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, 0.5);
        (s.config.substeps, s.config.tempo_sono) = (4, 1e3);
        ids.iter()
            .for_each(|&i| s.particles.vel[i] = Vec3::Y * -8.0);
        s.step_n(2);
        for k in 0..120 {
            assert_eq!(marcadas(&s), 0, "{motor:?}, passo {k}");
            s.step();
        }
        // posto de novo no lugar, e fora de qualquer colisor: a marca só dura até ele conferir
        ids.iter()
            .for_each(|&i| s.particles.flags[i].insert(ParticleFlags::POSTA));
        s.step_n(2);
        assert_eq!(marcadas(&s), 0, "{motor:?}");
    }
}

/// Pilha com o de baixo enterrado: ele ergue os outros até a superfície e nenhum pula.
///
/// Desligado: com o fundo 9 cm dentro do chão e 24 subpassos, o de cima ainda pula 5,9 m. E a regra da saída não se cala
/// na pilha limpa: o de baixo, apertado pelos outros, conta como quem sai do chão, e perde até 9 cm/s com 4 subpassos
/// (menos de 1 cm/s com 24). Num corpo só, na coluna de 40 e no fardo queimado ela se cala.
#[test]
#[ignore = "defeito conhecido: a saída entre dois corpos ainda vira velocidade"]
fn pilha_com_o_de_baixo_enterrado() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for fundo in [0.0f32, 0.03, 0.09] {
                let (mut s, ids) = cena(motor, Dim::D3, [4, 2, 4], 100.0, -fundo);
                s.config.substeps = subpassos;
                s.config.tempo_sono = 1e3;
                let mut corpos = vec![ids];
                for k in 1..4u32 {
                    let t = particle_of(&s, s.colliders[0].material, BodyId(1 + k));
                    let t = ParticleDesc {
                        mass: 100.0 / 32.0,
                        ..t
                    };
                    let em = Vec3::new(0.0, k as f32 * 4.0 * R + R - fundo, -3.0 * R);
                    let b = spawn_rigid_block(&mut s, em, [4, 2, 4], R, t, 1.0, None);
                    corpos.push(b.particles.iter().map(|&i| i as usize).collect());
                }
                for (k, (pula, fim)) in alturas(&mut s, &corpos, 240).into_iter().enumerate() {
                    println!(
                        "{motor:?} {subpassos} subpassos, pilha {fundo} m enterrada, corpo {k}: sobe {pula:.4} m, \
                         termina a {fim:.4}"
                    );
                    // cada apoio cede um pouco com o peso de cima
                    if pula > fundo + 0.1 * R || (fim - fundo).abs() > 0.1 * R {
                        ruins.push(format!(
                            "{motor:?} {subpassos} {fundo} corpo {k}: {pula} {fim}"
                        ));
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Quem sobe por outro motivo não é freado por ainda estar saindo do chão: o que já vinha subindo chega à altura da
/// velocidade dele, e o que um elevador leva sobe com ele.
#[test]
fn quem_sobe_por_outro_motivo_nao_e_freado() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for subpassos in [4, 24] {
            for fundo in [0.0f32, 0.03, 0.09] {
                let (mut s, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, -fundo);
                s.config.substeps = subpassos;
                ids.iter().for_each(|&i| s.particles.vel[i] = Vec3::Y * 3.0);
                let (sobe, _) = alturas(&mut s, std::slice::from_ref(&ids), 60)[0];
                let livre = 3.0f32.powi(2) / (2.0 * 9.81);

                let (mut e, ids) = cena(motor, Dim::D3, [4, 4, 4], 200.0, 0.5 - fundo);
                e.config.substeps = subpassos;
                let (material, mut topo, mut vy) = (e.colliders[0].material, 0.5, 0.0);
                for _ in 0..60 {
                    let p = Vec3::new(0.0, topo - 0.1, 0.0);
                    e.moveis = vec![ColisorMovel {
                        chave: 1,
                        shape: Collider::Box {
                            center: p,
                            half: Vec3::new(1.0, 0.1, 1.0),
                            rotation: glam::Quat::IDENTITY,
                        },
                        material,
                        centro: p,
                        velocidade: Vec3::Y * 2.0,
                        angular: Vec3::ZERO,
                        pe: false,
                        campo: None,
                    }];
                    e.step();
                    topo += 2.0 * e.config.dt;
                    vy = media(&e.particles.vel, &ids).y;
                }
                // na placa, o que se lê aqui é o passo anterior
                let lido = if motor == Motor::Gpu {
                    topo - 2.0 * e.config.dt
                } else {
                    topo
                };
                let solto = media(&e.particles.pos, &ids).y - 4.0 * R - lido;
                println!(
                    "{motor:?} {subpassos} subpassos, {fundo} m enterrado: lançado a 3 m/s sobe {sobe:.3} m de \
                     {livre:.3}; no elevador vai a {vy:.2} m/s, a {solto:.4} m dele"
                );
                if sobe < 0.9 * livre || (vy - 2.0).abs() > 0.1 || solto.abs() > 0.1 * R {
                    ruins.push(format!(
                        "{motor:?} {subpassos} {fundo}: {sobe} {vy} {solto}"
                    ));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O sólido devolve só o que a saída lhe deu: a bola que entra na poça rente ao chão ainda é erguida pela água, em vez
/// de parar na borda como numa parede.
#[test]
fn bola_entra_na_poca() {
    bola_na_poca(&[3.0, 4.0]);
}

/// Uma gota que dormia valia como parede no passo da batida e parava a bola inteira, sem receber nada.
#[test]
fn bola_rapida_entra_na_poca() {
    bola_na_poca(&[6.0]);
}

fn bola_na_poca(velocidades: &[f32]) {
    let mut ruins = Vec::new();
    for motor in motores() {
        let anda = |com_agua: bool, z: f32, v: f32| {
            let mut s = scenes::empty(Dim::D3, 7);
            let shape = Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            };
            let material = s.mats.ground;
            s.sim.colliders.push(StaticCollider { shape, material });
            let mut m = *s.sim.materials.get(s.mats.water);
            (m.friction, m.cohesion, m.viscosity, m.adhesion) = (0.02, 0.1, 0.02, 5.0);
            let m = s.sim.materials.push(m);
            s.sim.definir_motor(motor);
            s.sim.config.substeps = 5;
            let t = particle_of(&s.sim, m, BodyId::NONE);
            spawn_lattice(
                &mut s.sim,
                Vec3::new(-0.25, 0.125, -0.25),
                [6, 3, 6],
                0.05,
                t,
                0.01,
            );
            let ids: Vec<u32> = s.sim.particles.alive().collect();
            s.sim.step_n(300);
            let poca = s.sim.particles.pos.clone();
            if !com_agua {
                ids.iter().for_each(|&i| s.sim.despawn_particle(i));
            }
            // logo antes da primeira gota no caminho: nascida dentro d'água, ela seria lançada pela sobreposição
            let x0 = (ids.iter().map(|&i| poca[i as usize]))
                .filter(|p| (p.z - z).abs() < 0.2)
                .fold(0.0, |x: f32, p| x.min(p.x))
                - 0.2;
            let t = particle_of(&s.sim, material, BodyId(1));
            let b = s.sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(x0, 0.1, z),
                vel: Vec3::X * v,
                radius: 0.1,
                ..t
            });
            s.sim.step_n(60);
            s.sim.particles.pos[b as usize].x - x0
        };
        for &v in velocidades {
            let z = [-0.3, -0.2, -0.1, 0.0, 0.1, 0.2, 0.3];
            let com: Vec<f32> = z.iter().map(|&z| anda(true, z, v)).collect();
            let media = com.iter().sum::<f32>() / z.len() as f32;
            let sem = anda(false, 0.0, v);
            println!("{motor:?}: a {v} m/s a bola anda {media:.2} m {com:.2?}; sem água, {sem:.2}");
            if media < 0.5 * sem {
                ruins.push(format!("{motor:?} a {v} m/s: {media} de {sem}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// Alguém anda contra um corpo no chão: ele sai, no máximo, com o que uma batida elástica com quem é muito mais
/// pesado daria (o dobro da velocidade), seja leve ou pesado.
#[test]
fn quem_empurra_nao_lanca() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for dim in [Dim::D2, Dim::D3] {
            for kg in [2.0f32, 20.0, 200.0] {
                for v in [0.3f32, 1.5, 4.0] {
                    let (mut s, ids) = cena(motor, dim, [16, 1, 5], kg, 0.0);
                    s.step_n(60);
                    let material = s.colliders[0].material;
                    let mut x = -R - 0.35;
                    let mut rapida = 0.0f32;
                    for _ in 0..120 {
                        let p = Vec3::new(x, 0.3, 0.0);
                        s.moveis = vec![ColisorMovel {
                            chave: 1,
                            shape: Collider::Capsule {
                                a: p,
                                b: p + Vec3::Y * 1.15,
                                radius: 0.3,
                            },
                            material,
                            centro: p,
                            velocidade: Vec3::X * v,
                            angular: Vec3::ZERO,
                            pe: false,
                            campo: None,
                        }];
                        s.step();
                        x += v * s.config.dt;
                        rapida = rapida.max(media(&s.particles.vel, &ids).length());
                    }
                    println!(
                        "{motor:?} {dim:?} {kg} kg a {v} m/s: sai a {rapida:.2} m/s ({:.2} vezes)",
                        rapida / v
                    );
                    if rapida > 2.0 * v {
                        ruins.push(format!("{motor:?} {dim:?} {kg} kg a {v}: {rapida}"));
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:?}");
}

/// Quem anda contra a ponta de uma ponte solta sobre um vão: leve ou pesada, ela sai no máximo com o dobro da velocidade
/// dele, como em [`quem_empurra_nao_lanca`], e desliza no máximo o que o atrito deixa.
#[test]
fn ponte_empurrada_nao_e_lancada() {
    let mut ruins = Vec::new();
    for motor in motores() {
        for (dim, n) in [(Dim::D2, [16, 1, 1]), (Dim::D3, [16, 1, 5])] {
            for kg in [2.0f32, 20.0, 200.0] {
                for v in [0.5f32, 1.5, 4.0] {
                    let mut s = scenes::empty(dim, 7);
                    let material = s.mats.ground;
                    let s = &mut s.sim;
                    for x in [-5.0, 5.0] {
                        let shape = Collider::Box {
                            center: Vec3::new(x, -1.0, 0.0),
                            half: Vec3::new(4.0, 1.0, 2.0),
                            rotation: glam::Quat::IDENTITY,
                        };
                        s.colliders.push(StaticCollider { shape, material });
                    }
                    s.definir_motor(motor);
                    let t = ParticleDesc {
                        mass: kg / (n[0] * n[2]) as f32,
                        ..particle_of(s, material, BodyId(1))
                    };
                    let em = Vec3::new(-1.5, R, -R * (n[2] - 1) as f32);
                    let b = spawn_rigid_block(s, em, n, R, t, 1.0, None);
                    let ids: Vec<usize> = b.particles.iter().map(|&i| i as usize).collect();
                    s.step_n(120);
                    let x0 = media(&s.particles.pos, &ids);
                    let m = *s.materials.get(material);
                    let (mut x, mut rapida) = (-3.5f32, 0.0f32);
                    for k in 0..420 {
                        // para depois de empurrá-la por uns 1,7 m
                        let anda = x < -0.2;
                        let p = Vec3::new(x, 0.3, 0.0);
                        s.moveis = vec![ColisorMovel {
                            chave: 1,
                            shape: Collider::Capsule {
                                a: p,
                                b: p + Vec3::Y * 1.15,
                                radius: 0.3,
                            },
                            material,
                            centro: p,
                            velocidade: Vec3::X * if anda { v } else { 0.0 },
                            angular: Vec3::ZERO,
                            pe: false,
                            campo: None,
                        }];
                        if k >= 300 {
                            s.moveis.clear();
                        }
                        s.step();
                        x += if anda { v * s.config.dt } else { 0.0 };
                        // depois de tombar no vão, a velocidade é da queda
                        if media(&s.particles.pos, &ids).y > x0.y - 0.02 {
                            let u = media(&s.particles.vel, &ids);
                            rapida = rapida.max(u.with_y(u.y.max(0.0)).length());
                        }
                    }
                    let d = media(&s.particles.pos, &ids) - x0;
                    let teto = 2.0 * v;
                    let longe = 1.75 + rapida * rapida / (2.0 * m.friction * 9.81);
                    println!(
                        "{motor:?} {dim:?} {kg} kg a {v} m/s: ponte a {rapida:.2} m/s de {teto:.2}, anda {:.2} m de {longe:.2}",
                        d.x
                    );
                    if rapida > teto || d.x > longe {
                        ruins.push(format!(
                            "{motor:?} {dim:?} {kg} kg a {v}: {rapida} m/s, {d}"
                        ));
                    }
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}
