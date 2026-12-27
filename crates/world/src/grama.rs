//! Onde nasce a grama do chão e em que altura ele está: contas sem estado, as mesmas do desenho.
//!
//! O que acontece com ela (deitar, virar trilha) fica na [memória do mundo](crate::ext::memoria), e quem desenha lê.

use glam::{Vec2, Vec3};
use sim_core::Heightfield;

/// Embaralha 32 bits (PCG). Igual a `common.wgsl`.
pub fn pcg(v: u32) -> u32 {
    let e = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((e >> ((e >> 28) + 4)) ^ e).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

fn unidade(h: u32) -> f32 {
    h as f32 * (1.0 / 4_294_967_295.0)
}

/// Sorteio fixo de 0 a 1.
pub fn acaso(v: u32) -> f32 {
    unidade(pcg(v))
}

fn no_canto(x: i32, y: i32) -> f32 {
    unidade(pcg(x as u32 ^ pcg((y as u32).wrapping_add(0x9e37_79b9))))
}

fn ruido(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (x, y) = (i.x as i32, i.y as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(no_canto(x, y), no_canto(x + 1, y), u.x),
        l(no_canto(x, y + 1), no_canto(x + 1, y + 1), u.x),
        u.y,
    )
}

/// Ruído em oitavas, 0..1. Igual a `fbm2` de `common.wgsl`.
pub fn fbm(p: Vec2, oitavas: u32) -> f32 {
    let (mut soma, mut amp, mut norma, mut q) = (0.0, 0.5, 0.0, p);
    for _ in 0..oitavas {
        soma += ruido(q) * amp;
        norma += amp;
        q = q * 2.03 + Vec2::new(17.1, 9.7);
        amp *= 0.5;
    }
    soma / norma
}

/// Passagem suave de 0 a 1 entre `a` e `b`.
pub fn degrau(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quanto do chão é grama no ponto, 0..1. A mesma conta de `grama_no_chao` em `mesh.wgsl`.
pub fn grama_no_chao(p: Vec2, inclinacao: f32, cobertura: f32) -> f32 {
    let mancha = fbm(p * 0.035 + Vec2::splat(7.3), 3) * 0.6 + fbm(p * 0.31, 3) * 0.4;
    let limiar = 0.68 - 0.3 * cobertura;
    degrau(limiar - 0.07, limiar + 0.07, mancha)
        * (1.0 - degrau(0.12, 0.3, inclinacao))
        * degrau(0.02, 0.2, cobertura)
}

/// Cobertura natural de grama do material: terra solta cria grama; areia, pedra e piso, não.
pub fn cobertura_do_material(nome: &str) -> f32 {
    let n = nome.to_lowercase();
    let cria = ["terra", "solo", "humus", "grama", "campo"];
    f32::from(u8::from(cria.iter().any(|x| n.contains(x))))
}

/// Célula do terreno e o peso de cada canto dela.
pub type NoTriangulo = ((i64, i64), [f32; 4]);

/// O ponto no triângulo do chão desenhado: a célula e o peso de cada canto (00, 10, 01, 11). A altura da colisão
/// é outra conta: em células grandes, as duas diferem por muitos centímetros.
pub fn no_triangulo(h: &Heightfield, p: Vec2) -> NoTriangulo {
    let f = (p - Vec2::new(h.origin.x, h.origin.z)) / h.cell;
    let teto = Vec2::new(h.nx as f32 - 2.0, h.nz as f32 - 2.0).max(Vec2::ZERO);
    let i = f.floor().clamp(Vec2::ZERO, teto);
    let t = f - i;
    let w = if t.x + t.y <= 1.0 {
        [1.0 - t.x - t.y, t.x, t.y, 0.0]
    } else {
        [0.0, 1.0 - t.y, 1.0 - t.x, t.x + t.y - 1.0]
    };
    ((i.x as i64, i.y as i64), w)
}

/// Cantos de uma célula do terreno, na ordem dos pesos de [`NoTriangulo`].
pub const CANTOS: [(i64, i64); 4] = [(0, 0), (1, 0), (0, 1), (1, 1)];

/// Altura e normal do chão desenhado.
pub fn chao_desenhado(h: &Heightfield, (c, w): &NoTriangulo) -> (f32, Vec3) {
    let (mut y, mut n) = (0.0, Vec3::ZERO);
    for ((dx, dz), w) in CANTOS.iter().zip(w) {
        let (x, z) = (c.0 + dx, c.1 + dz);
        y += h.sample(x, z) * w;
        let ao_longo = h.sample(x + 1, z) - h.sample(x - 1, z);
        let atraves = h.sample(x, z + 1) - h.sample(x, z - 1);
        n += Vec3::new(-ao_longo, 2.0 * h.cell, -atraves).normalize_or(Vec3::Y) * *w;
    }
    (y, n.normalize_or(Vec3::Y))
}
