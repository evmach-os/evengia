//! Mapa do mundo em RGB (inspeção): biomas com sombreamento de relevo, mar e lagos, rios,
//! estradas, pontes, vilas, cidades, acampamentos e encontros.

use super::{Biome, SettlementKind, WorldPlan};
use glam::{Vec2, Vec3};

/// Imagem RGB de 8 bits, linha a linha (x = coluna, z = linha).
#[derive(Clone, Debug, PartialEq)]
pub struct MapImage {
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// Pixels RGB.
    pub rgb: Vec<u8>,
}

impl MapImage {
    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.largura as i64 || y >= self.altura as i64 {
            return;
        }
        let k = (y as usize * self.largura as usize + x as usize) * 3;
        self.rgb[k..k + 3].copy_from_slice(&c);
    }

    fn disc(&mut self, x: f32, y: f32, r: f32, c: [u8; 3]) {
        let r = r.max(0.5);
        let (x0, x1) = ((x - r).floor() as i64, (x + r).ceil() as i64);
        let (y0, y1) = ((y - r).floor() as i64, (y + r).ceil() as i64);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                if dx * dx + dy * dy <= r * r {
                    self.put(px, py, c);
                }
            }
        }
    }

    fn line(&mut self, a: Vec2, b: Vec2, r: f32, c: [u8; 3]) {
        let steps = (a.distance(b) / 0.5).ceil().max(1.0) as usize;
        for t in 0..=steps {
            let q = a.lerp(b, t as f32 / steps as f32);
            self.disc(q.x, q.y, r, c);
        }
    }

    fn square(&mut self, x: f32, y: f32, half: f32, fill: [u8; 3], border: [u8; 3]) {
        let (x0, x1) = ((x - half).round() as i64, (x + half).round() as i64);
        let (y0, y1) = ((y - half).round() as i64, (y + half).round() as i64);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let edge = px == x0 || px == x1 || py == y0 || py == y1;
                self.put(px, py, if edge { border } else { fill });
            }
        }
    }
}

/// Cor base do bioma.
pub fn biome_color(b: Biome) -> [u8; 3] {
    match b {
        Biome::Mar => [28, 68, 140],
        Biome::Lago => [52, 112, 196],
        Biome::Praia => [232, 216, 160],
        Biome::NeveRocha => [238, 240, 246],
        Biome::Tundra => [168, 166, 136],
        Biome::Taiga => [44, 96, 64],
        Biome::FlorestaTemperada => [62, 134, 58],
        Biome::Campo => [146, 184, 92],
        Biome::Deserto => [222, 196, 120],
        Biome::Savana => [192, 180, 92],
        Biome::FlorestaTropical => [22, 112, 44],
        Biome::Pantano => [84, 104, 72],
    }
}

fn scale(c: [u8; 3], f: f32) -> [u8; 3] {
    [
        (c[0] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[1] as f32 * f).clamp(0.0, 255.0) as u8,
        (c[2] as f32 * f).clamp(0.0, 255.0) as u8,
    ]
}

pub(crate) fn render(plan: &WorldPlan, escala: u32) -> MapImage {
    let g = &plan.grade;
    let s = escala as usize;
    let size = (g.n * s) as u32;
    let mut img = MapImage {
        largura: size,
        altura: size,
        rgb: vec![0; (size * size * 3) as usize],
    };
    let light = Vec3::new(-0.6, 0.7, -0.4).normalize();
    for j in 0..g.n {
        for i in 0..g.n {
            let k = g.idx(i, j);
            let b = plan.biomas[k];
            let base = biome_color(b);
            let c = if b == Biome::Mar {
                let depth = (plan.params.nivel_do_mar - plan.alturas[k]).max(0.0);
                scale(
                    base,
                    1.15 - 0.5 * (depth / plan.params.profundidade_mar).min(1.0),
                )
            } else if b == Biome::Lago {
                base
            } else {
                let at = |a: usize, b: usize| plan.alturas[g.idx(a.min(g.n - 1), b.min(g.n - 1))];
                let dx = at(i + 1, j) - at(i.saturating_sub(1), j);
                let dz = at(i, j + 1) - at(i, j.saturating_sub(1));
                let nrm = Vec3::new(-dx, 4.0 * g.celula, -dz).normalize();
                scale(base, 0.65 + 0.5 * nrm.dot(light).max(0.0))
            };
            for py in 0..s {
                for px in 0..s {
                    img.put((i * s + px) as i64, (j * s + py) as i64, c);
                }
            }
        }
    }
    let to_px =
        |p: Vec3| Vec2::new(p.x, p.z) / g.celula * escala as f32 + Vec2::splat(escala as f32 * 0.5);
    let px_per_m = escala as f32 / g.celula;
    for r in &plan.rios {
        for (w, lw) in r.pontos.windows(2).zip(r.larguras.windows(2)) {
            let rad = (0.5 * px_per_m * lw[0].max(lw[1])).max(0.6);
            img.line(to_px(w[0]), to_px(w[1]), rad, [40, 96, 228]);
        }
    }
    for r in &plan.estradas {
        for w in r.pontos.windows(2) {
            img.line(
                to_px(w[0]),
                to_px(w[1]),
                (0.5 * px_per_m * r.largura).max(0.8),
                [96, 62, 30],
            );
        }
    }
    for b in &plan.pontes {
        img.line(
            to_px(b.inicio),
            to_px(b.fim),
            (escala as f32).max(1.5),
            [255, 214, 0],
        );
    }
    for l in &plan.lotes {
        let q = to_px(l.pos);
        match l.prefab.as_str() {
            "acampamento" => img.disc(q.x, q.y, 2.5 * escala as f32, [255, 140, 0]),
            "encontro_inimigos" => img.disc(q.x, q.y, 2.5 * escala as f32, [220, 0, 220]),
            "casa" => img.disc(q.x, q.y, 0.6 * escala as f32, [150, 20, 20]),
            _ => {}
        }
    }
    for s in &plan.assentamentos {
        let q = to_px(s.centro);
        let half = (2.0 + (s.casas as f32).sqrt() * 0.6) * escala as f32;
        match s.tipo {
            SettlementKind::Cidade => img.square(q.x, q.y, half, [200, 20, 20], [20, 20, 20]),
            SettlementKind::Vila => img.square(q.x, q.y, half * 0.8, [235, 60, 50], [60, 0, 0]),
        }
    }
    img
}
