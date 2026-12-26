//! Custo do mundo rígido por passo, para comparar versões.
use glam::{Quat, Vec3};
use rigid::*;

const DT: f32 = 1.0 / 60.0;
const G: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Pista de chapas de 2 m como malha, com o topo dado por `y(z)`; em cada emenda a chapa seguinte começa
/// `degrau` acima ou abaixo, com 2 mm de fresta.
fn pista(m: &mut MundoRigido, y: impl Fn(f32) -> f32, degrau: f32) {
    let l = 150.0;
    let (mut p, mut t) = (Vec::new(), Vec::new());
    for k in 0..300 {
        let (a, b) = (300.0 - 2.0 * k as f32, 298.002 - 2.0 * k as f32);
        let d = if k % 2 == 0 { 0.0 } else { degrau };
        let i = p.len() as u32;
        for (x, z) in [(-l, a), (l, a), (l, b), (-l, b)] {
            p.push(Vec3::new(x, y(z) + d, z));
        }
        t.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
    }
    m.criar(&CorpoDesc {
        forma: Forma::Malha {
            pontos: p,
            triangulos: t,
        },
        ..CorpoDesc::default()
    })
    .expect("pista");
}

/// `cargo test --release -p rigid --test custo -- --ignored --nocapture`
#[test]
#[ignore = "medição"]
fn custo_por_passo() {
    let peca = |x: f32| (Vec3::X * x, Quat::IDENTITY, Forma::Caixa(Vec3::splat(0.25)));
    for composto in [false, true] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        pista(&mut m, |_| 0.0, 0.0);
        let mut v = Vec::new();
        for k in 0..200 {
            let forma = if composto {
                Forma::Composta(vec![peca(-0.25), peca(0.25)])
            } else {
                Forma::Caixa(Vec3::new(0.5, 0.25, 0.25))
            };
            let p = Vec3::new(
                (k % 10) as f32 * 1.4 - 7.0,
                0.3 + (k / 50) as f32 * 0.6,
                (k / 10 % 5) as f32,
            );
            v.push(
                m.criar(&CorpoDesc {
                    movimento: Movimento::Dinamico,
                    forma,
                    posicao: p,
                    previsao: 1.0,
                    ..CorpoDesc::default()
                })
                .expect("corpo"),
            );
        }
        let medir = |m: &mut MundoRigido, n: u32| {
            let t = std::time::Instant::now();
            for _ in 0..n {
                m.passo(DT);
            }
            t.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
        };
        let caindo = medir(&mut m, 120);
        for (k, c) in v.iter().enumerate() {
            let d = Vec3::new((k % 3) as f32 - 1.0, 0.0, (k % 5) as f32 - 2.0);
            m.definir_velocidade(*c, d * 2.0, Vec3::ZERO).expect("v");
        }
        let andando = medir(&mut m, 60);
        let parando = medir(&mut m, 600);
        let parado = medir(&mut m, 120);
        println!(
            "custo composto={composto}: caindo {caindo:.3}, andando {andando:.3}, parando {parando:.3}, \
             parado {parado:.3} ms"
        );
    }
}
