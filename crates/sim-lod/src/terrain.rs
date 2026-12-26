//! Altura do terreno, fornecida pelo `world` para posicionar partículas na desagregação e
//! medir elevação e rugosidade na agregação.

use sim_core::Heightfield;

/// Fonte de altura do terreno (Y do chão no ponto x, z; em 2D `z` é ignorado).
pub trait TerrainHeight {
    /// Altura do chão, m.
    fn height_at(&self, x: f32, z: f32) -> f32;
}

/// Chão plano na altura dada.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlatTerrain(pub f32);

impl TerrainHeight for FlatTerrain {
    fn height_at(&self, _x: f32, _z: f32) -> f32 {
        self.0
    }
}

impl TerrainHeight for Heightfield {
    fn height_at(&self, x: f32, z: f32) -> f32 {
        Heightfield::height_at(self, x, z)
    }
}

/// Terreno dado por uma função `(x, z) -> y`.
#[derive(Clone, Copy, Debug)]
pub struct TerrainFn<F>(pub F);

impl<F: Fn(f32, f32) -> f32> TerrainHeight for TerrainFn<F> {
    fn height_at(&self, x: f32, z: f32) -> f32 {
        (self.0)(x, z)
    }
}

/// Média e desvio-padrão da altura em `n × n` amostras dentro do retângulo (x0..x1, z0..z1)
/// (2D: `n` amostras em X com `z = z0`).
pub fn sample_stats(
    t: &dyn TerrainHeight,
    x0: f32,
    x1: f32,
    z0: f32,
    z1: f32,
    n: u32,
    two_d: bool,
) -> (f64, f64) {
    let n = n.max(1);
    let mut s = 0.0f64;
    let mut s2 = 0.0f64;
    let mut k = 0.0f64;
    let nz = if two_d { 1 } else { n };
    for i in 0..n {
        for j in 0..nz {
            let x = x0 + (x1 - x0) * (i as f32 + 0.5) / n as f32;
            let z = if two_d {
                z0
            } else {
                z0 + (z1 - z0) * (j as f32 + 0.5) / n as f32
            };
            let h = t.height_at(x, z) as f64;
            s += h;
            s2 += h * h;
            k += 1.0;
        }
    }
    let mean = s / k;
    let var = (s2 / k - mean * mean).max(0.0);
    (mean, var.sqrt())
}
