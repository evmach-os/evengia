//! De que lado uma malha aberta segura.
use glam::{Quat, Vec3};
use rigid::*;

#[test]
fn malha_aberta_pelos_dois_lados() {
    for v in [2.0f32, 20.0] {
        for vira in [false, true] {
            let mut m = MundoRigido::novo(Dimensao::D3, Vec3::ZERO, 0.0);
            let p = |y: f32, z: f32| Vec3::new(0.0, y * 30.0, z * 30.0);
            let t = if vira {
                vec![[0, 1, 2], [0, 2, 3]]
            } else {
                vec![[0, 2, 1], [0, 3, 2]]
            };
            m.criar(&CorpoDesc {
                forma: Forma::Malha {
                    pontos: vec![p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)],
                    triangulos: t,
                },
                ..CorpoDesc::default()
            })
            .expect("malha");
            let c = m
                .criar(&CorpoDesc {
                    movimento: Movimento::Dinamico,
                    forma: Forma::Caixa(Vec3::splat(0.5)),
                    posicao: Vec3::X * -2.0,
                    rotacao: Quat::IDENTITY,
                    velocidade: Vec3::X * v,
                    ..CorpoDesc::default()
                })
                .expect("caixa");
            for _ in 0..180 {
                m.passo(1.0 / 60.0);
            }
            let x = m.estado(c).expect("c").posicao.x;
            println!("lados: {v} m/s, por tras={vira}: parou em {x:.2}");
        }
    }
}
