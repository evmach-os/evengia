//! Formas prontas (`forma:<nome>`), todas com 1 m e centradas na origem.

use super::malha;
use glam::{Vec2, Vec3};
use sim_core::Transform;
use std::f32::consts::{FRAC_PI_2, TAU};
use visual::{MaterialVisual, Modelo, No, Parte};

/// Nomes aceitos.
pub const FORMAS: [&str; 6] = ["caixa", "esfera", "cilindro", "capsula", "plano", "cone"];

const FATIAS: u32 = 32;

/// Ponto do perfil de revolução: raio, altura, normal (radial, vertical) e `v` da textura.
type Ponto = (f32, f32, f32, f32, f32);

fn revolver(p: &mut Parte, perfil: &[Ponto]) {
    let base = p.posicoes.len() as u32;
    let coluna = FATIAS + 1;
    for (r, y, nr, ny, v) in perfil {
        for j in 0..=FATIAS {
            // última coluna igual à primeira, bit a bit: a malha fecha
            let (s, c) = (TAU * (j % FATIAS) as f32 / FATIAS as f32).sin_cos();
            p.posicoes.push(Vec3::new(c * r, *y, s * r));
            p.normais
                .push(Vec3::new(c * nr, *ny, s * nr).normalize_or(Vec3::Y));
            p.uvs.push(Vec2::new(1.0 - j as f32 / FATIAS as f32, *v));
        }
    }
    for i in 0..perfil.len().saturating_sub(1) as u32 {
        let (polo_cima, polo_baixo) =
            (perfil[i as usize].0 == 0.0, perfil[i as usize + 1].0 == 0.0);
        for j in 0..FATIAS {
            let a = base + i * coluna + j;
            let (b, c, d) = (a + 1, a + coluna, a + coluna + 1);
            if !polo_cima {
                p.indices.extend([a, b, c]);
            }
            if !polo_baixo {
                p.indices.extend([b, d, c]);
            }
        }
    }
}

fn tampa(p: &mut Parte, y: f32, cima: bool) {
    let base = p.posicoes.len() as u32;
    let n = if cima { Vec3::Y } else { Vec3::NEG_Y };
    p.posicoes.push(Vec3::Y * y);
    p.normais.push(n);
    p.uvs.push(Vec2::splat(0.5));
    for j in 0..FATIAS {
        let (s, c) = (TAU * j as f32 / FATIAS as f32).sin_cos();
        p.posicoes.push(Vec3::new(c * 0.5, y, s * 0.5));
        p.normais.push(n);
        p.uvs.push(Vec2::new(
            0.5 + c * 0.5,
            0.5 + if cima { s } else { -s } * 0.5,
        ));
    }
    for j in 0..FATIAS {
        let (a, b) = (base + 1 + j, base + 1 + (j + 1) % FATIAS);
        p.indices
            .extend(if cima { [base, b, a] } else { [base, a, b] });
    }
}

fn face(p: &mut Parte, centro: Vec3, u: Vec3, v: Vec3) {
    let base = p.posicoes.len() as u32;
    let n = u.cross(v).normalize_or(Vec3::Y);
    for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
        p.posicoes.push(centro + u * x + v * y);
        p.normais.push(n);
        p.uvs.push(Vec2::new(x + 0.5, 0.5 - y));
    }
    p.indices
        .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Arco de `de` a `ate` (ângulo a partir do topo) com centro em `y`.
fn arco(perfil: &mut Vec<Ponto>, raio: f32, y: f32, de: f32, ate: f32, passos: u32, altura: f32) {
    for i in 0..=passos {
        let a = de + (ate - de) * i as f32 / passos as f32;
        let (s, c) = a.sin_cos();
        // o polo exato evita um anel de triângulos mínimos
        let polo = a < 1e-4 || a > std::f32::consts::PI - 1e-4;
        let s = if polo { 0.0 } else { s };
        let py = y + c * raio;
        perfil.push((s * raio, py, s, c, 0.5 - py / altura));
    }
}

/// Gera uma forma. `None` = nome desconhecido.
pub fn forma(nome: &str) -> Option<Modelo> {
    let mut p = Parte {
        material: Some(0),
        ..Parte::default()
    };
    match nome {
        "caixa" => {
            for (n, u, v) in [
                (Vec3::X, Vec3::NEG_Z, Vec3::Y),
                (Vec3::NEG_X, Vec3::Z, Vec3::Y),
                (Vec3::Y, Vec3::X, Vec3::NEG_Z),
                (Vec3::NEG_Y, Vec3::X, Vec3::Z),
                (Vec3::Z, Vec3::X, Vec3::Y),
                (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
            ] {
                face(&mut p, n * 0.5, u, v);
            }
        }
        "plano" => face(&mut p, Vec3::ZERO, Vec3::X, Vec3::NEG_Z),
        "esfera" => {
            let mut perfil = Vec::new();
            arco(&mut perfil, 0.5, 0.0, 0.0, std::f32::consts::PI, 16, 1.0);
            revolver(&mut p, &perfil);
        }
        "capsula" => {
            // 1 m de altura e 0,5 m de largura
            let mut perfil = Vec::new();
            arco(&mut perfil, 0.25, 0.25, 0.0, FRAC_PI_2, 8, 1.0);
            arco(
                &mut perfil,
                0.25,
                -0.25,
                FRAC_PI_2,
                std::f32::consts::PI,
                8,
                1.0,
            );
            revolver(&mut p, &perfil);
        }
        "cilindro" => {
            revolver(
                &mut p,
                &[(0.5, 0.5, 1.0, 0.0, 0.0), (0.5, -0.5, 1.0, 0.0, 1.0)],
            );
            tampa(&mut p, 0.5, true);
            tampa(&mut p, -0.5, false);
        }
        "cone" => {
            // a normal do lado tem inclinação raio/altura
            revolver(
                &mut p,
                &[(0.0, 0.5, 1.0, 0.5, 0.0), (0.5, -0.5, 1.0, 0.5, 1.0)],
            );
            tampa(&mut p, -0.5, false);
        }
        _ => return None,
    }
    malha::gerar_tangentes(&mut p, 0);
    let (malha, _) = malha::montar(nome.to_string(), vec![p], Vec::new(), None);
    let mut m = Modelo {
        nome: nome.to_string(),
        malhas: vec![malha],
        materiais: vec![MaterialVisual {
            nome: nome.to_string(),
            ..MaterialVisual::default()
        }],
        nos: vec![No {
            nome: nome.to_string(),
            pai: None,
            local: Transform::IDENTITY,
            malha: Some(0),
            esqueleto: None,
            luz: None,
            pesos: Vec::new(),
        }],
        ..Modelo::default()
    };
    m.limites = malha::limites_do_modelo(&m);
    Some(m)
}
