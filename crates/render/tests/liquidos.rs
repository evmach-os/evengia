//! Cor dos líquidos na imagem final. Precisa de placa de vídeo, por isso é pedido à parte:
//!
//! `cargo test --release -p render --test liquidos -- --ignored --nocapture`

use glam::Vec3;
use render::scene::Solidos;
use render::{
    CameraPose, ParticleKind, Projection, QualityPreset, RenderParticle, RenderScene, Renderer,
    RgbaImage, TerrainColoring, TerrainLayer, TerrainMesh,
};
use sim_core::{Collider, Heightfield, MaterialId, StaticCollider};
use std::sync::Arc;

const L: u32 = 320;
const A: u32 = 240;

/// Azul do material `agua` da engine, linear.
const AZUL: [f32; 4] = [0.010, 0.084, 0.571, 1.0];

fn cena(particulas: Vec<RenderParticle>) -> RenderScene {
    cena_no(particulas, |_| 0.0)
}

/// `chao` dá a altura do terreno em cada `x`.
fn cena_no(particulas: Vec<RenderParticle>, chao: impl Fn(f32) -> f32) -> RenderScene {
    let h = Heightfield {
        origin: Vec3::new(-20.0, 0.0, -20.0),
        cell: 1.0,
        nx: 41,
        nz: 41,
        heights: (0..41 * 41).map(|i| chao((i % 41) as f32 - 20.0)).collect(),
    };
    let chao = TerrainLayer {
        color: [0.30, 0.24, 0.16, 1.0],
        roughness: 0.9,
    };
    RenderScene {
        terrain: Some(Arc::new(TerrainMesh::from_heightfield(
            &h,
            &TerrainColoring::Uniforme(chao),
        ))),
        solidos: Solidos {
            lista: Arc::new(vec![StaticCollider {
                shape: Collider::Heightfield(h),
                material: MaterialId::default(),
            }]),
            revisao: 1,
        },
        particles: particulas,
        ..RenderScene::default()
    }
}

fn agua(p: Vec3, r: f32, v: Vec3) -> RenderParticle {
    let mut x = RenderParticle::new(p, r, AZUL, ParticleKind::Liquido);
    x.material.opacity = 0.55;
    x.velocidade = v;
    x
}

fn luz(p: [u8; 4]) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// Cor média de onde a imagem mudou: (com, sem, quantos pixels).
fn onde_mudou(com: &RgbaImage, sem: &RgbaImage) -> ([f32; 3], [f32; 3], usize) {
    let (mut a, mut b, mut n) = ([0.0; 3], [0.0; 3], 0);
    for (p, q) in com.pixels().zip(sem.pixels()) {
        if (0..3).any(|i| p.0[i].abs_diff(q.0[i]) > 3) {
            n += 1;
            for i in 0..3 {
                a[i] += f32::from(p.0[i]);
                b[i] += f32::from(q.0[i]);
            }
        }
    }
    let m = n.max(1) as f32;
    (a.map(|x| x / m), b.map(|x| x / m), n)
}

#[test]
#[ignore = "precisa de placa de vídeo"]
fn gota_que_cai_e_clara_e_translucida() {
    let mut r = Renderer::new_headless().expect("placa de vídeo");
    let gota = Vec3::new(0.0, 2.0, 0.0);
    for (fundo, olho) in [
        ("céu", Vec3::new(0.0, 1.7, 1.2)),
        ("chão", Vec3::new(0.0, 3.0, 0.7)),
    ] {
        let cam = CameraPose::look_at(olho, gota, Vec3::Y, Projection::default());
        let com = cena(vec![agua(gota, 0.03, Vec3::NEG_Y * 7.0)]);
        let com = r.render_to_rgba(&com, &cam, L, A).expect("print");
        let sem = r
            .render_to_rgba(&cena(Vec::new()), &cam, L, A)
            .expect("print");
        let (a, b, n) = onde_mudou(&com, &sem);
        println!("{fundo}: gota {a:?} fundo {b:?} em {n} pixels");
        assert!(n > 20, "{fundo}: a gota não aparece");
        let cor = |c: [f32; 3]| luz([c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        assert!(cor(a) > 0.95 * cor(b), "{fundo}: gota escura");
        // translúcida: não cobre o fundo com cor própria
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() < 70.0, "{fundo}: gota opaca");
        }
    }
}

#[test]
#[ignore = "precisa de placa de vídeo"]
fn agua_e_azul_esverdeada_lisa_e_deixa_ver_o_raso() {
    let mut r = Renderer::new_headless().expect("placa de vídeo");
    let poca = |camadas: i32| {
        let mut v = Vec::new();
        for z in -14..14 {
            for y in 0..camadas {
                for x in -14..14 {
                    let k = v.len() as f32;
                    let t = |m: f32| ((k * m).sin() * 43_758.547).fract() * 0.015;
                    v.push(agua(
                        Vec3::new(x as f32, y as f32, z as f32) * 0.1
                            + Vec3::splat(0.05)
                            + Vec3::new(t(12.9898), t(78.233), t(37.719)),
                        0.05,
                        Vec3::ZERO,
                    ));
                }
            }
        }
        cena(v)
    };
    let cam = CameraPose::look_at(
        Vec3::new(0.0, 3.0, 2.2),
        Vec3::ZERO,
        Vec3::Y,
        Projection::default(),
    );
    let mut meio = |c: &RenderScene| -> ([f32; 3], f32) {
        let i = r.render_to_rgba(c, &cam, L, A).expect("print");
        let (mut s, mut l, mut n) = ([0.0; 3], Vec::new(), 0.0);
        for y in A / 2 - 20..A / 2 + 20 {
            for x in L / 2 - 30..L / 2 + 30 {
                let p = i.get_pixel(x, y).0;
                (0..3).for_each(|k| s[k] += f32::from(p[k]));
                l.push(luz(p));
                n += 1.0;
            }
        }
        // o granulado é a diferença entre pixels vizinhos
        let g = l.windows(2).map(|w| (w[0] - w[1]).abs()).sum::<f32>() / l.len() as f32;
        (s.map(|x| x / n), g)
    };
    let (chao, _) = meio(&cena(Vec::new()));
    let (raso, _) = meio(&poca(1));
    let (fundo, grao) = meio(&poca(8));
    println!("chão {chao:?} raso {raso:?} fundo {fundo:?} granulado {grao}");
    // azul-esverdeado: verde perto do azul, vermelho bem abaixo
    let [r8, g, b] = fundo;
    assert!(b > r8 && g > r8, "sem azul: {fundo:?}");
    assert!(b < 1.7 * g, "azul demais: {fundo:?}");
    let longe = |a: [f32; 3]| (0..3).map(|i| (a[i] - chao[i]).abs()).sum::<f32>();
    assert!(longe(raso) < 0.75 * longe(fundo), "o raso esconde o chão");
    assert!(grao < 3.0, "superfície granulada: {grao}");
}

/// O vento do quadro não pode mover o desenho das ondas: quem o move é a soma dele no tempo.
#[test]
#[ignore = "precisa de placa de vídeo"]
fn vento_que_vira_nao_faz_a_agua_saltar() {
    let mut r = Renderer::new_headless().expect("placa de vídeo");
    let mut v = Vec::new();
    for z in -20..20 {
        for y in 0..3 {
            for x in -20..20 {
                let p = Vec3::new(x as f32, y as f32 + 0.5, z as f32) * 0.2;
                v.push(agua(p, 0.1, Vec3::ZERO));
            }
        }
    }
    let mut c = cena(v);
    c.environment.time_s = 600.0;
    c.environment.wind = Vec3::X * 3.0;
    let cam = CameraPose::look_at(
        Vec3::new(0.0, 2.2, 5.0),
        Vec3::ZERO,
        Vec3::Y,
        Projection::default(),
    );
    let base = r.render_to_rgba(&c, &cam, L, A).expect("print");
    let mudou = |a: &RgbaImage| onde_mudou(a, &base).2;
    for (nome, vento) in [
        (
            "10 graus",
            Vec3::new(10f32.to_radians().cos(), 0.0, 10f32.to_radians().sin()) * 3.0,
        ),
        ("zero", Vec3::ZERO),
        ("ao contrário", Vec3::X * -3.0),
    ] {
        c.environment.wind = vento;
        let n = mudou(&r.render_to_rgba(&c, &cam, L, A).expect("print"));
        println!("vento {nome}: {n} pixels mudaram");
        assert!(n < 40, "vento {nome}: {n} pixels");
    }
    // e a soma move: sem isto o teste passaria com a água parada
    c.environment.wind = Vec3::X * 3.0;
    c.environment.deriva.ondas.x += 5.0;
    let n = mudou(&r.render_to_rgba(&c, &cam, L, A).expect("print"));
    println!("ondas 5 s adiante: {n} pixels mudaram");
    assert!(n > 1000, "{n} pixels");
}

/// Lago com gotas caindo nele: com as alturas na placa a imagem é a da malha da CPU, sem fresta na emenda, e a
/// superfície anda antes de a malha seguinte ficar pronta.
#[test]
#[ignore = "precisa de placa de vídeo"]
fn alturas_na_placa_dao_a_mesma_agua_e_nao_esperam_a_malha() {
    let mut r = Renderer::new_headless().expect("placa de vídeo");
    let lago = |onda: f32| {
        let mut v = Vec::new();
        for z in -30..30 {
            for y in 0..8 {
                for x in -30..30 {
                    let sobe = onda * (x as f32 * 0.2).sin() * y as f32 / 7.0;
                    let p = Vec3::new(x as f32, y as f32, z as f32) * 0.1 + Vec3::splat(0.05);
                    v.push(agua(p + Vec3::Y * sobe, 0.05, Vec3::ZERO));
                }
            }
        }
        for k in 0..20 {
            let p = Vec3::new(0.1 * (k % 5) as f32, 1.0 + 0.08 * k as f32, 0.4);
            v.push(agua(p, 0.05, Vec3::NEG_Y * 2.0));
        }
        cena(v)
    };
    let cam = CameraPose::look_at(
        Vec3::new(0.0, 2.4, 3.4),
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::Y,
        Projection::default(),
    );
    for onda in [0.0, 0.08] {
        let c = lago(onda);
        r.set_agua_na_placa(false);
        let cpu = r.render_to_rgba(&c, &cam, L, A).expect("print");
        assert_eq!(r.last_stats().surface_heights, 0);
        r.set_agua_na_placa(true);
        let placa = r.render_to_rgba(&c, &cam, L, A).expect("print");
        assert_eq!(r.last_stats().surface_heights, 1);
        let longe = (cpu.pixels().zip(placa.pixels()))
            .filter(|(p, q)| (0..3).any(|i| p.0[i].abs_diff(q.0[i]) > 8))
            .count() as f32
            / (L * A) as f32;
        println!("onda {onda}: {:.2}% dos pixels diferentes", longe * 100.0);
        assert!(longe < 0.03, "onda {onda}: {:.2}%", longe * 100.0);
    }
    // a malha seguinte leva um tempo; a altura, não
    let vista = alvo(&r).create_view(&wgpu::TextureViewDescriptor::default());
    std::thread::sleep(std::time::Duration::from_millis(40));
    r.render(&lago(0.03), &cam, &vista, L, A).expect("quadro");
    let s = r.last_stats();
    assert!(s.surface_cached, "a malha não podia estar pronta");
    assert_eq!(s.surface_heights, 2);
}

/// Água parada contra um barranco: a margem que a placa refaz é a da malha da CPU, no mesmo lugar.
#[test]
#[ignore = "compara a malha da placa com a da CPU, e a integração contínua não tem placa de vídeo. Roda em: \
            cargo test --release -p render --test liquidos -- --ignored --nocapture margem_na_placa"]
fn margem_na_placa_e_a_da_malha() {
    let mut r = Renderer::new_headless().expect("placa de vídeo");
    let cam = CameraPose::look_at(
        Vec3::new(1.2, 1.3, 2.6),
        Vec3::new(-0.6, 0.0, 0.0),
        Vec3::Y,
        Projection::default(),
    );
    for graus in [15.0f32, 30.0] {
        let sobe = graus.to_radians().tan();
        let mut v = Vec::new();
        for (x, z) in (-30..5).flat_map(|x| (-25..25).map(move |z| (x, z))) {
            for y in 0..12 {
                let p = Vec3::new(x as f32, -(y as f32), z as f32) * 0.1 - Vec3::Y * 0.05;
                if (p.y - p.x * sobe) * graus.to_radians().cos() > 0.048 {
                    v.push(agua(p, 0.05, Vec3::ZERO));
                }
            }
        }
        let c = cena_no(v, |x| x * sobe);
        r.set_agua_na_placa(false);
        let cpu = r.render_to_rgba(&c, &cam, L, A).expect("print");
        r.set_agua_na_placa(true);
        let antes = r.last_stats().surface_heights;
        let placa = r.render_to_rgba(&c, &cam, L, A).expect("print");
        assert_eq!(r.last_stats().surface_heights, antes + 1);
        let n = diferentes(&cpu, &placa);
        println!("{graus} graus: {n} pixels diferentes");
        // o mesmo limite do lago de fundo plano
        assert!(n < (L * A) as usize * 3 / 100, "{graus} graus: {n} pixels");
    }
}

fn alvo(r: &Renderer) -> wgpu::Texture {
    r.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: L,
            height: A,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: r.output_format(),
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// O quadro como na tela, sem esperar a malha da água.
fn na_tela(r: &mut Renderer, c: &RenderScene, cam: &CameraPose) -> RgbaImage {
    let t = alvo(r);
    let vista = t.create_view(&wgpu::TextureViewDescriptor::default());
    r.render(c, cam, &vista, L, A).expect("quadro");
    let (d, q) = (r.device().clone(), r.queue().clone());
    let mut copia = render::CapturaQuadro::default();
    assert!(copia.pedir(&d, &q, &t).expect("cópia"));
    copia
        .pegar(&d, true)
        .expect("em andamento")
        .expect("imagem")
}

/// Lago quadrado de `lado` × `lado` gotas de 10 cm e `fundo` camadas; `muda` move cada gota.
fn lago(sessao: u64, lado: i32, fundo: i32, muda: impl Fn(Vec3) -> Vec3) -> RenderScene {
    let mut v = Vec::new();
    for z in 0..lado {
        for y in 0..fundo {
            for x in 0..lado {
                let meio = Vec3::new(lado as f32, 0.0, lado as f32) * 0.5;
                let p = (Vec3::new(x as f32, y as f32, z as f32) - meio) * 0.1 + Vec3::splat(0.05);
                v.push(agua(muda(p), 0.05, Vec3::ZERO));
            }
        }
    }
    RenderScene { sessao, ..cena(v) }
}

/// Um render com as alturas na placa e outro sem, na mesma qualidade e com a mesma malha pronta.
fn com_e_sem(c: &RenderScene, cam: &CameraPose) -> [Renderer; 2] {
    [true, false].map(|sim| {
        let mut r = Renderer::new_headless().expect("placa de vídeo");
        r.set_quality(QualityPreset::Alta);
        r.set_agua_na_placa(sim);
        r.render_to_rgba(c, cam, L, A).expect("print");
        // a conta tem um intervalo mínimo
        std::thread::sleep(std::time::Duration::from_millis(40));
        r
    })
}

fn diferentes(a: &RgbaImage, b: &RgbaImage) -> usize {
    (a.pixels().zip(b.pixels()))
        .filter(|(p, q)| (0..3).any(|i| p.0[i].abs_diff(q.0[i]) > 8))
        .count()
}

/// Pixels em que `sem` mostra água e `com` mostra o que há sem água nenhuma.
fn faltam(com: &RgbaImage, sem: &RgbaImage, vazia: &RgbaImage) -> usize {
    let igual =
        |a: &image::Rgba<u8>, b: &image::Rgba<u8>| (0..3).all(|i| a.0[i].abs_diff(b.0[i]) <= 4);
    (com.pixels().zip(sem.pixels()).zip(vazia.pixels()))
        .filter(|((c, s), v)| igual(c, v) && !igual(s, v))
        .count()
}

/// O mundo volta a um estado em que a água está em outro lugar: até a malha dela chegar, vale a malha de antes
/// inteira, como sem as alturas na placa. Nenhum pedaço de água some no meio.
#[test]
#[ignore = "precisa de placa de vídeo"]
fn salto_do_mundo_nao_abre_buraco_na_agua() {
    let cam = CameraPose::look_at(
        Vec3::new(0.0, 3.4, 4.6),
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::Y,
        Projection::default(),
    );
    // raso e largo: numa lâmina assim a coluna sem gotas seca na hora
    const LAMINA: (i32, i32) = (84, 1);
    let agora = |sessao| lago(sessao, LAMINA.0, LAMINA.1, |p| p);
    let foi = |p: Vec3| if p.x > 0.0 { p + Vec3::X * 9.0 } else { p };
    let depois = |sessao| lago(sessao, LAMINA.0, LAMINA.1, foi);
    let mut r = com_e_sem(&agora(1), &cam);
    let contas = r[0].last_stats().surface_heights;
    assert_eq!(contas, 1, "a água tem de sair por coluna");
    let [com, sem] = [0, 1].map(|i| na_tela(&mut r[i], &depois(2), &cam));
    let vazia = Renderer::new_headless()
        .expect("placa de vídeo")
        .render_to_rgba(&cena(Vec::new()), &cam, L, A)
        .expect("print");
    let n = faltam(&com, &sem, &vazia);
    println!("logo depois do salto: falta água em {n} pixels");
    assert!(n < 50, "{n} pixels");
    assert_eq!(r[0].last_stats().surface_heights, contas);
    // a malha das gotas novas chega, e as alturas voltam com ela
    let fim = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while r[0].last_stats().surface_heights == contas {
        assert!(std::time::Instant::now() < fim, "as alturas não voltaram");
        std::thread::sleep(std::time::Duration::from_millis(5));
        na_tela(&mut r[0], &depois(2), &cam);
    }
    // o teste mede alguma coisa: sem o aviso do salto, o buraco aparece
    let mut r = com_e_sem(&agora(1), &cam);
    let [com, sem] = [0, 1].map(|i| na_tela(&mut r[i], &depois(1), &cam));
    let buraco = faltam(&com, &sem, &vazia);
    println!("sem o aviso do salto: falta em {buraco}");
    assert!(buraco > 2000, "{buraco} pixels");
}

/// Água jogada para cima em bloco, ainda ligada à do lago: a superfície não estica atrás dela, nem abre um buraco até o
/// fundo quando ela sai inteira.
#[test]
#[ignore = "precisa de placa de vídeo"]
fn agua_jogada_nao_estica_nem_fura_a_superficie() {
    // na altura do horizonte, 1,6 m: o lago tem 0,8
    let cam = CameraPose::look_at(
        Vec3::new(0.0, 1.6, 5.5),
        Vec3::new(0.0, 1.6, 0.0),
        Vec3::Y,
        Projection::default(),
    );
    let mut r = com_e_sem(&lago(1, 60, 8, |p| p), &cam);
    let respingo = lago(1, 60, 8, |p| {
        let perto = (1.0 - p.with_y(0.0).length() / 1.2).max(0.0).sqrt();
        p + Vec3::Y * 2.5 * perto * p.y
    });
    let [com, sem] = [0, 1].map(|i| na_tela(&mut r[i], &respingo, &cam));
    assert_eq!(
        r[0].last_stats().surface_heights,
        2,
        "a conta tem de ter rodado"
    );
    let acima = |i: &RgbaImage| image::imageops::crop_imm(i, 0, 0, L, A / 2 - 4).to_image();
    let n = diferentes(&acima(&com), &acima(&sem));
    println!("{n} pixels acima do horizonte");
    assert_eq!(n, 0);

    let cam = CameraPose::look_at(
        Vec3::new(0.0, 3.4, 4.6),
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::Y,
        Projection::default(),
    );
    let mut r = com_e_sem(&lago(1, 60, 8, |p| p), &cam);
    let fora = lago(1, 60, 8, |p| {
        let perto = p.with_y(0.0).length() < 1.5;
        if perto { p + Vec3::Y * 30.0 } else { p }
    });
    let [com, sem] = [0, 1].map(|i| na_tela(&mut r[i], &fora, &cam));
    let vazia = r[1]
        .render_to_rgba(&cena(Vec::new()), &cam, L, A)
        .expect("print");
    let n = faltam(&com, &sem, &vazia);
    println!("falta água em {n} pixels");
    assert!(n < 50, "{n} pixels");
}
