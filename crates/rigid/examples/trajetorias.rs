//! Trajetórias em texto, para conferir o que os testes não dizem: arco do pulo, rampas, escada, curva do
//! veículo e pilha de caixas. `cargo run -p rigid --example trajetorias`.

use glam::{Quat, Vec3};
use rigid::*;

const DT: f32 = 1.0 / 60.0;

fn mundo(d: Dimensao) -> MundoRigido {
    let mut m = MundoRigido::novo(d, Vec3::new(0.0, -9.81, 0.0), 0.0);
    fixo(
        &mut m,
        Vec3::new(200.0, 0.5, 200.0),
        Vec3::NEG_Y * 0.5,
        Quat::IDENTITY,
    );
    m
}

fn fixo(m: &mut MundoRigido, meia: Vec3, posicao: Vec3, rotacao: Quat) -> CorpoId {
    m.criar(&CorpoDesc {
        forma: Forma::Caixa(meia),
        posicao,
        rotacao,
        ..CorpoDesc::default()
    })
    .expect("corpo fixo")
}

fn params() -> ParamsPersonagem {
    ParamsPersonagem {
        altura: 1.8,
        raio: 0.3,
        massa: 75.0,
        velocidade: 4.0,
        corrida: 7.0,
        agachado: 2.0,
        aceleracao: 40.0,
        controle_no_ar: 0.35,
        pulo: 1.1,
        pulos_extras: 0,
        preparo_pulo: 0.0,
        tolerancia_pulo: 0.1,
        gravidade: 1.5,
        rampa_max: 48f32.to_radians(),
        degrau: 0.35,
        nada_acima: 0.6,
    }
}

/// Anda para `dir`, pulando no passo `pula`, e devolve posição, chão e velocidade de cada passo.
fn andar(
    m: &mut MundoRigido,
    de: Vec3,
    dir: Vec3,
    pula: Option<u32>,
    passos: u32,
) -> Vec<(Vec3, bool, Vec3)> {
    let p = params();
    let mut j = Personagem::criar(m, &p, de, Quat::IDENTITY, Camadas::default()).expect("criar");
    (0..passos)
        .map(|k| {
            let e = EntradaPersonagem {
                direcao: dir,
                pular: pula == Some(k),
                ..EntradaPersonagem::default()
            };
            j.atualizar(m, &p, &e, DT).expect("passo");
            m.passo(DT);
            (
                m.estado(j.corpo).expect("estado").posicao,
                j.no_chao,
                j.velocidade,
            )
        })
        .collect()
}

fn mostrar(v: &[(Vec3, bool, Vec3)], cada: usize) {
    for (k, (p, chao, vel)) in v.iter().enumerate().step_by(cada) {
        println!(
            "  t={:.2} x={:6.3} y={:6.3} chão={} v=({:.2}, {:.2})",
            k as f32 * DT,
            p.x,
            p.y,
            *chao as u8,
            vel.x,
            vel.y
        );
    }
}

fn main() {
    for d in [Dimensao::D3, Dimensao::D2] {
        println!("== {d:?}: pulo correndo");
        mostrar(&andar(&mut mundo(d), Vec3::ZERO, Vec3::X, Some(30), 75), 4);

        println!(
            "== {d:?}: rampas (altura e avanço depois de 2 s; os dois lados devem ser iguais)"
        );
        for g in [10.0f32, 30.0, 45.0, 47.0, 50.0, 65.0, 80.0] {
            let mut linha = format!("  {g:4.0} graus:");
            for lado in [1.0f32, -1.0] {
                let mut m = mundo(d);
                let q = Quat::from_rotation_z(g.to_radians() * lado);
                fixo(&mut m, Vec3::new(20.0, 0.5, 5.0), q * Vec3::NEG_Y * 0.5, q);
                let v = andar(&mut m, Vec3::X * -2.0 * lado, Vec3::X * lado, None, 120);
                let (p, chao, _) = v[119];
                let sem_chao = v[10..].iter().filter(|x| !x.1).count();
                linha += &format!(
                    "  y={:6.3} x={:6.3} chão={} passos no ar={sem_chao}",
                    p.y,
                    p.x * lado,
                    chao as u8
                );
            }
            println!("{linha}");
        }

        println!("== {d:?}: escada de 10 degraus de 0,2 x 0,3, subindo e descendo");
        for lado in [1.0f32, -1.0] {
            let mut m = mundo(d);
            for k in 0..10 {
                let h = 0.2 * (k + 1) as f32;
                fixo(
                    &mut m,
                    Vec3::new(0.15, h * 0.5, 2.0),
                    Vec3::new((1.0 + 0.3 * k as f32) * lado, h * 0.5, 0.0),
                    Quat::IDENTITY,
                );
            }
            fixo(
                &mut m,
                Vec3::new(3.0, 1.0, 2.0),
                Vec3::new(6.85 * lado, 1.0, 0.0),
                Quat::IDENTITY,
            );
            let v = andar(&mut m, Vec3::ZERO, Vec3::X * lado, None, 120);
            let subiu = v.iter().position(|x| x.0.y > 1.98);
            let menor = v[20..60]
                .iter()
                .map(|x| x.2.x * lado)
                .fold(f32::MAX, f32::min);
            println!(
                "  lado {lado}: topo no passo {subiu:?}, menor velocidade {menor:.2}, no ar {}",
                v.iter().filter(|x| !x.1).count()
            );
            let v = andar(
                &mut m,
                Vec3::new(5.0 * lado, 2.0, 0.0),
                Vec3::X * -lado,
                None,
                120,
            );
            println!(
                "  descendo: fim y={:.3}, passos no ar {}",
                v[119].0.y,
                v[5..].iter().filter(|x| !x.1).count()
            );
        }

        println!("== {d:?}: pilha de 10 caixas de 0,5 m, 10 s");
        let mut m = mundo(d);
        let ids: Vec<CorpoId> = (0..10)
            .map(|k| {
                m.criar(&CorpoDesc {
                    movimento: Movimento::Dinamico,
                    forma: Forma::Caixa(Vec3::splat(0.25)),
                    posicao: Vec3::Y * (0.25 + 0.5 * k as f32),
                    densidade: 600.0,
                    ..CorpoDesc::default()
                })
                .expect("caixa")
            })
            .collect();
        for _ in 0..600 {
            m.passo(DT);
        }
        for (k, id) in ids.iter().enumerate().step_by(3) {
            let e = m.estado(*id).expect("caixa");
            println!(
                "  caixa {k}: y={:.4} (ideal {:.2}) desvio={:.4} dormindo={}",
                e.posicao.y,
                0.25 + 0.5 * k as f32,
                e.posicao.x.hypot(e.posicao.z),
                e.dormindo
            );
        }
    }

    println!("== veículo: acelera 3 s, vira à direita 6 s, freia");
    let mut m = mundo(Dimensao::D3);
    let p = ParamsVeiculo {
        rodas: [(-0.8, -1.3), (0.8, -1.3), (-0.8, 1.3), (0.8, 1.3)]
            .map(|(x, z)| ParamsRoda {
                posicao: Vec3::new(x, -0.1, z),
                raio: 0.35,
                direcao: z < 0.0,
                tracao: z > 0.0,
                aderencia: 1.0,
            })
            .to_vec(),
        forca_motor: 6000.0,
        forca_freio: 9000.0,
        angulo_max: 32f32.to_radians(),
        velocidade_max: 45.0,
        suspensao: 0.25,
        rigidez: 30.0,
        amortecimento: 0.6,
        aderencia: 1.6,
    };
    let c = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Caixa(Vec3::new(0.9, 0.35, 2.0)),
            posicao: Vec3::Y,
            massa: Some(1200.0),
            ..CorpoDesc::default()
        })
        .expect("chassi");
    let mut v = Veiculo::novo(c, &p);
    for k in 0..900u32 {
        let t = k as f32 * DT;
        let e = EntradaVeiculo {
            acelerar: if t < 1.0 {
                0.0
            } else if t < 4.0 {
                1.0
            } else if t < 10.0 {
                0.3
            } else {
                0.0
            },
            virar: if (4.0..10.0).contains(&t) { 1.0 } else { 0.0 },
            frear: if t > 10.0 { 1.0 } else { 0.0 },
        };
        v.atualizar(&mut m, &p, &e, DT).expect("veículo");
        m.passo(DT);
        if k % 45 == 0 {
            let e = m.estado(c).expect("carro");
            let (cima, f) = (e.rotacao * Vec3::Y, e.rotacao * Vec3::NEG_Z);
            println!(
                "  t={t:5.2} x={:7.2} y={:.3} z={:7.2} v={:6.2} rumo={:6.1} tombo={:4.1} derrapa={}",
                e.posicao.x,
                e.posicao.y,
                e.posicao.z,
                v.velocidade,
                f.x.atan2(-f.z).to_degrees(),
                cima.y.clamp(-1.0, 1.0).acos().to_degrees(),
                v.rodas.iter().filter(|r| r.derrapando).count()
            );
        }
    }
}
