//! Relevo bruto: continente com o mar num lado sorteado, montanhas no interior.

use super::{WorldGenParams, WorldGrid, mix_seed};
use crate::noise::{Noise, NoiseBasis, Octaves};
use glam::Vec2;
use rayon::prelude::*;
use sim_core::DetRng;

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Alturas brutas (antes da hidrologia), m.
pub(crate) fn heights(p: &WorldGenParams, g: &WorldGrid) -> Vec<f32> {
    let mut rng = DetRng::new(mix_seed(p.seed, 0x5EA));
    let ang = rng.range_f32(0.0, std::f32::consts::TAU);
    let dir = Vec2::new(ang.cos(), ang.sin());
    let nc = Noise::new(mix_seed(p.seed, 11));
    let nm = Noise::new(mix_seed(p.seed, 23));
    let nd = Noise::new(mix_seed(p.seed, 37));
    let size = g.tamanho.max(1.0);
    let o3 = Octaves {
        octaves: 3,
        lacunarity: 2.0,
        gain: 0.5,
    };
    let o5 = Octaves {
        octaves: 5,
        lacunarity: 2.0,
        gain: 0.5,
    };
    let o4 = Octaves {
        octaves: 4,
        lacunarity: 2.1,
        gain: 0.5,
    };
    // escala do ruído em "mundos": a forma geral não depende do tamanho; o detalhe em km
    let n = g.n;
    let e: Vec<f32> = (0..n)
        .into_par_iter()
        .flat_map_iter(|j| {
            let (nc, nd) = (&nc, &nd);
            (0..n).map(move |i| {
                let pos = g.pos(i, j);
                let uv = pos / size - Vec2::splat(0.5);
                let d = uv.dot(dir);
                let q = nc.warp2(NoiseBasis::Perlin, uv * 2.2, 0.35, &o3);
                let cont = nc.fbm2(NoiseBasis::Perlin, q * 1.6, &o5);
                let det = nd.fbm2(NoiseBasis::Simplex, pos / 1000.0 * 1.3, &o4);
                // borda elevada nas margens do interior: a água corre para o mar
                let edge = uv.x.abs().max(uv.y.abs());
                let rim = smoothstep(0.36, 0.5, edge) * (1.0 - smoothstep(-0.15, 0.25, d));
                -1.45 * d + 0.48 * cont + 0.12 * det + 0.35 * rim
            })
        })
        .collect();
    // limiar do mar pelo quantil
    let mut sorted = e.clone();
    let (emin, emax) = sorted
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| {
            (a.min(v), b.max(v))
        });
    let t = if p.fracao_oceano <= 0.0 {
        emin - 1e-3
    } else {
        let k = ((sorted.len() as f32 * p.fracao_oceano) as usize).min(sorted.len() - 1);
        *sorted.select_nth_unstable_by(k, f32::total_cmp).1
    };
    let sea = p.nivel_do_mar;
    let hmax = p.altura_max;
    let deep = p.profundidade_mar;
    (0..n * n)
        .into_par_iter()
        .map(|k| {
            let v = e[k];
            if v >= t {
                let a = ((v - t) / (emax - t).max(1e-6)).clamp(0.0, 1.0);
                let pos = g.pos_k(k);
                let m = nm.ridged2(NoiseBasis::Simplex, pos / 1000.0 * 0.85, &o5);
                let mask = smoothstep(0.12, 0.55, a);
                let hills = nd.fbm2(NoiseBasis::Perlin, pos / 1000.0 * 5.0, &o3);
                let raw = 0.55 * a.powf(1.5) + 0.6 * mask * m * m * a.sqrt();
                sea + 0.6 + hmax * raw / 1.15 + 12.0 * hills * smoothstep(0.02, 0.2, a)
            } else {
                let b = ((t - v) / (t - emin).max(1e-6)).clamp(0.0, 1.0);
                sea - 0.6 - deep * b.powf(0.6)
            }
        })
        .collect()
}

/// Mar: células abaixo do nível ligadas à borda do mapa (ou o maior corpo abaixo do nível,
/// se nenhum tocar a borda).
pub(crate) fn ocean_mask(h: &[f32], sea: f32, g: &WorldGrid) -> Vec<bool> {
    let below = |k: usize| h[k] < sea;
    let (label, sizes) = super::geom::components(g, below);
    let n = g.n;
    let mut on_border = vec![false; sizes.len()];
    for t in 0..n {
        for k in [t, (n - 1) * n + t, t * n, t * n + n - 1] {
            if label[k] != u32::MAX {
                on_border[label[k] as usize] = true;
            }
        }
    }
    let keep: Vec<bool> = if on_border.iter().any(|b| *b) {
        on_border
    } else {
        let biggest = sizes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0)))
            .map(|(i, _)| i);
        (0..sizes.len()).map(|i| Some(i) == biggest).collect()
    };
    label
        .iter()
        .map(|&l| l != u32::MAX && keep[l as usize])
        .collect()
}
