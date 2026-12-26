//! Ruído determinístico próprio: Perlin (melhorado, 2D e 3D), simplex (2D e 3D), fBm,
//! multifractal com cristas (ridged) e distorção de domínio (domain warp).
//!
//! A tabela de permutação sai de um [`DetRng`] semeado pelo `seed`: o mesmo seed dá o mesmo
//! campo em qualquer execução. Nenhuma função usa estado global.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Gradientes das arestas do cubo (Perlin melhorado e simplex).
const GRAD3: [[f32; 3]; 12] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

fn grad2(h: u8, x: f32, y: f32) -> f32 {
    match h & 7 {
        0 => x + y,
        1 => -x + y,
        2 => x - y,
        3 => -x - y,
        4 => x,
        5 => -x,
        6 => y,
        _ => -y,
    }
}

fn grad3(h: u8, x: f32, y: f32, z: f32) -> f32 {
    let h = h & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
}

/// Deslocamento fixo por oitava (descorrelaciona as oitavas perto da origem).
fn octave_offset(k: u32) -> Vec3 {
    let k = k as f32;
    Vec3::new(k * 19.19 + 0.37, k * 7.13 + 0.71, k * 3.97 + 0.13)
}

/// Fonte de ruído com tabela de permutação semeada.
#[derive(Clone, Debug)]
pub struct Noise {
    perm: Vec<u8>,
    seed: u64,
}

impl Noise {
    /// Nova fonte a partir de um seed.
    pub fn new(seed: u64) -> Self {
        let mut p: Vec<u8> = (0..=255u8).collect();
        let mut rng = DetRng::new(seed ^ 0x9E37_79B9_7F4A_7C15_u64);
        for i in (1..256usize).rev() {
            let j = rng.below(i as u32 + 1) as usize;
            p.swap(i, j);
        }
        let mut perm = Vec::with_capacity(512);
        perm.extend_from_slice(&p);
        perm.extend_from_slice(&p);
        Self { perm, seed }
    }

    /// Seed usado.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    fn p(&self, i: usize) -> usize {
        self.perm[i & 511] as usize
    }

    /// Perlin 2D, aproximadamente em [-1, 1].
    pub fn perlin2(&self, x: f32, y: f32) -> f32 {
        let xf0 = x.floor();
        let yf0 = y.floor();
        let xi = (xf0 as i64 & 255) as usize;
        let yi = (yf0 as i64 & 255) as usize;
        let xf = x - xf0;
        let yf = y - yf0;
        let u = fade(xf);
        let v = fade(yf);
        let aa = self.perm[self.p(xi) + yi];
        let ab = self.perm[self.p(xi) + yi + 1];
        let ba = self.perm[self.p(xi + 1) + yi];
        let bb = self.perm[self.p(xi + 1) + yi + 1];
        lerp(
            v,
            lerp(u, grad2(aa, xf, yf), grad2(ba, xf - 1.0, yf)),
            lerp(u, grad2(ab, xf, yf - 1.0), grad2(bb, xf - 1.0, yf - 1.0)),
        )
    }

    /// Perlin melhorado 3D (Perlin 2002), aproximadamente em [-1, 1].
    pub fn perlin3(&self, x: f32, y: f32, z: f32) -> f32 {
        let (x0, y0, z0) = (x.floor(), y.floor(), z.floor());
        let xi = (x0 as i64 & 255) as usize;
        let yi = (y0 as i64 & 255) as usize;
        let zi = (z0 as i64 & 255) as usize;
        let (x, y, z) = (x - x0, y - y0, z - z0);
        let (u, v, w) = (fade(x), fade(y), fade(z));
        let a = self.p(xi) + yi;
        let aa = self.p(a) + zi;
        let ab = self.p(a + 1) + zi;
        let b = self.p(xi + 1) + yi;
        let ba = self.p(b) + zi;
        let bb = self.p(b + 1) + zi;
        let g = |i: usize, x: f32, y: f32, z: f32| grad3(self.perm[i & 511], x, y, z);
        lerp(
            w,
            lerp(
                v,
                lerp(u, g(aa, x, y, z), g(ba, x - 1.0, y, z)),
                lerp(u, g(ab, x, y - 1.0, z), g(bb, x - 1.0, y - 1.0, z)),
            ),
            lerp(
                v,
                lerp(u, g(aa + 1, x, y, z - 1.0), g(ba + 1, x - 1.0, y, z - 1.0)),
                lerp(
                    u,
                    g(ab + 1, x, y - 1.0, z - 1.0),
                    g(bb + 1, x - 1.0, y - 1.0, z - 1.0),
                ),
            ),
        )
    }

    /// Simplex 2D (Gustavson), aproximadamente em [-1, 1].
    pub fn simplex2(&self, x: f32, y: f32) -> f32 {
        const F2: f32 = 0.366_025_42;
        const G2: f32 = 0.211_324_87;
        let s = (x + y) * F2;
        let i = (x + s).floor();
        let j = (y + s).floor();
        let t = (i + j) * G2;
        let x0 = x - (i - t);
        let y0 = y - (j - t);
        let (i1, j1) = if x0 > y0 { (1usize, 0usize) } else { (0, 1) };
        let x1 = x0 - i1 as f32 + G2;
        let y1 = y0 - j1 as f32 + G2;
        let x2 = x0 - 1.0 + 2.0 * G2;
        let y2 = y0 - 1.0 + 2.0 * G2;
        let ii = (i as i64 & 255) as usize;
        let jj = (j as i64 & 255) as usize;
        let gi0 = self.p(ii + self.p(jj)) % 12;
        let gi1 = self.p(ii + i1 + self.p(jj + j1)) % 12;
        let gi2 = self.p(ii + 1 + self.p(jj + 1)) % 12;
        let corner = |gi: usize, x: f32, y: f32| {
            let t = 0.5 - x * x - y * y;
            if t < 0.0 {
                0.0
            } else {
                let t2 = t * t;
                t2 * t2 * (GRAD3[gi][0] * x + GRAD3[gi][1] * y)
            }
        };
        70.0 * (corner(gi0, x0, y0) + corner(gi1, x1, y1) + corner(gi2, x2, y2))
    }

    /// Simplex 3D (Gustavson), aproximadamente em [-1, 1].
    pub fn simplex3(&self, x: f32, y: f32, z: f32) -> f32 {
        const F3: f32 = 1.0 / 3.0;
        const G3: f32 = 1.0 / 6.0;
        let s = (x + y + z) * F3;
        let i = (x + s).floor();
        let j = (y + s).floor();
        let k = (z + s).floor();
        let t = (i + j + k) * G3;
        let x0 = x - (i - t);
        let y0 = y - (j - t);
        let z0 = z - (k - t);
        let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
            if y0 >= z0 {
                (1, 0, 0, 1, 1, 0)
            } else if x0 >= z0 {
                (1, 0, 0, 1, 0, 1)
            } else {
                (0, 0, 1, 1, 0, 1)
            }
        } else if y0 < z0 {
            (0, 0, 1, 0, 1, 1)
        } else if x0 < z0 {
            (0, 1, 0, 0, 1, 1)
        } else {
            (0, 1, 0, 1, 1, 0)
        };
        let x1 = x0 - i1 as f32 + G3;
        let y1 = y0 - j1 as f32 + G3;
        let z1 = z0 - k1 as f32 + G3;
        let x2 = x0 - i2 as f32 + 2.0 * G3;
        let y2 = y0 - j2 as f32 + 2.0 * G3;
        let z2 = z0 - k2 as f32 + 2.0 * G3;
        let x3 = x0 - 1.0 + 3.0 * G3;
        let y3 = y0 - 1.0 + 3.0 * G3;
        let z3 = z0 - 1.0 + 3.0 * G3;
        let ii = (i as i64 & 255) as usize;
        let jj = (j as i64 & 255) as usize;
        let kk = (k as i64 & 255) as usize;
        let gi0 = self.p(ii + self.p(jj + self.p(kk))) % 12;
        let gi1 = self.p(ii + i1 + self.p(jj + j1 + self.p(kk + k1))) % 12;
        let gi2 = self.p(ii + i2 + self.p(jj + j2 + self.p(kk + k2))) % 12;
        let gi3 = self.p(ii + 1 + self.p(jj + 1 + self.p(kk + 1))) % 12;
        let corner = |gi: usize, x: f32, y: f32, z: f32| {
            let t = 0.6 - x * x - y * y - z * z;
            if t < 0.0 {
                0.0
            } else {
                let t2 = t * t;
                t2 * t2 * (GRAD3[gi][0] * x + GRAD3[gi][1] * y + GRAD3[gi][2] * z)
            }
        };
        32.0 * (corner(gi0, x0, y0, z0)
            + corner(gi1, x1, y1, z1)
            + corner(gi2, x2, y2, z2)
            + corner(gi3, x3, y3, z3))
    }

    /// Ruído base 2D escolhido.
    pub fn basis2(&self, basis: NoiseBasis, p: Vec2) -> f32 {
        match basis {
            NoiseBasis::Perlin => self.perlin2(p.x, p.y),
            NoiseBasis::Simplex => self.simplex2(p.x, p.y),
        }
    }

    /// Ruído base 3D escolhido.
    pub fn basis3(&self, basis: NoiseBasis, p: Vec3) -> f32 {
        match basis {
            NoiseBasis::Perlin => self.perlin3(p.x, p.y, p.z),
            NoiseBasis::Simplex => self.simplex3(p.x, p.y, p.z),
        }
    }

    /// fBm 2D normalizado (soma das amplitudes = 1), em [-1, 1].
    pub fn fbm2(&self, basis: NoiseBasis, p: Vec2, o: &Octaves) -> f32 {
        let mut sum = 0.0;
        let mut norm = 0.0;
        let mut amp = 1.0;
        let mut freq = 1.0;
        for k in 0..o.octaves.max(1) {
            let off = octave_offset(k);
            sum += amp * self.basis2(basis, p * freq + Vec2::new(off.x, off.y));
            norm += amp;
            amp *= o.gain;
            freq *= o.lacunarity;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }

    /// fBm 3D normalizado, em [-1, 1].
    pub fn fbm3(&self, basis: NoiseBasis, p: Vec3, o: &Octaves) -> f32 {
        let mut sum = 0.0;
        let mut norm = 0.0;
        let mut amp = 1.0;
        let mut freq = 1.0;
        for k in 0..o.octaves.max(1) {
            sum += amp * self.basis3(basis, p * freq + octave_offset(k));
            norm += amp;
            amp *= o.gain;
            freq *= o.lacunarity;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }

    /// Multifractal com cristas 2D (Musgrave simplificado), em [0, 1]: cristas finas e vales
    /// largos, bom para montanhas.
    pub fn ridged2(&self, basis: NoiseBasis, p: Vec2, o: &Octaves) -> f32 {
        let mut sum = 0.0;
        let mut norm = 0.0;
        let mut amp = 1.0;
        let mut freq = 1.0;
        let mut weight = 1.0f32;
        for k in 0..o.octaves.max(1) {
            let off = octave_offset(k);
            let mut n = 1.0 - self.basis2(basis, p * freq + Vec2::new(off.x, off.y)).abs();
            n *= n;
            n *= weight;
            weight = (n * 2.0).clamp(0.0, 1.0);
            sum += n * amp;
            norm += amp;
            amp *= o.gain;
            freq *= o.lacunarity;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }

    /// Multifractal com cristas 3D, em [0, 1].
    pub fn ridged3(&self, basis: NoiseBasis, p: Vec3, o: &Octaves) -> f32 {
        let mut sum = 0.0;
        let mut norm = 0.0;
        let mut amp = 1.0;
        let mut freq = 1.0;
        let mut weight = 1.0f32;
        for k in 0..o.octaves.max(1) {
            let mut n = 1.0 - self.basis3(basis, p * freq + octave_offset(k)).abs();
            n *= n;
            n *= weight;
            weight = (n * 2.0).clamp(0.0, 1.0);
            sum += n * amp;
            norm += amp;
            amp *= o.gain;
            freq *= o.lacunarity;
        }
        if norm > 0.0 { sum / norm } else { 0.0 }
    }

    /// Distorção de domínio 2D: devolve `p + força * (fbm(p + a), fbm(p + b))`.
    pub fn warp2(&self, basis: NoiseBasis, p: Vec2, strength: f32, o: &Octaves) -> Vec2 {
        let qx = self.fbm2(basis, p + Vec2::new(5.2, 1.3), o);
        let qy = self.fbm2(basis, p + Vec2::new(1.7, 9.2), o);
        p + Vec2::new(qx, qy) * strength
    }

    /// Distorção de domínio 3D.
    pub fn warp3(&self, basis: NoiseBasis, p: Vec3, strength: f32, o: &Octaves) -> Vec3 {
        let qx = self.fbm3(basis, p + Vec3::new(5.2, 1.3, 2.8), o);
        let qy = self.fbm3(basis, p + Vec3::new(1.7, 9.2, 4.1), o);
        let qz = self.fbm3(basis, p + Vec3::new(8.3, 2.8, 7.4), o);
        p + Vec3::new(qx, qy, qz) * strength
    }
}

/// Parâmetros de oitavas para fBm e cristas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Octaves {
    /// Quantidade de oitavas.
    pub octaves: u32,
    /// Multiplicador de frequência por oitava.
    pub lacunarity: f32,
    /// Multiplicador de amplitude por oitava.
    pub gain: f32,
}

impl Default for Octaves {
    fn default() -> Self {
        Self {
            octaves: 4,
            lacunarity: 2.0,
            gain: 0.5,
        }
    }
}

/// Ruído base.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoiseBasis {
    /// Perlin melhorado.
    #[default]
    Perlin,
    /// Simplex.
    Simplex,
}

/// Tipo de soma fractal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FractalKind {
    /// Uma oitava só.
    Simples,
    /// Movimento browniano fracionário.
    #[default]
    Fbm,
    /// Multifractal com cristas.
    Cristas,
}

/// Parâmetros de um campo de ruído (RON).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseParams {
    /// Ruído base.
    pub base: NoiseBasis,
    /// Soma fractal.
    pub fractal: FractalKind,
    /// Oitavas.
    pub oitavas: u32,
    /// Frequência da oitava base, ciclos por metro.
    pub frequencia: f32,
    /// Multiplicador de frequência por oitava.
    pub lacunaridade: f32,
    /// Multiplicador de amplitude por oitava.
    pub ganho: f32,
    /// Distorção de domínio, m (0 = sem distorção).
    pub distorcao: f32,
}

impl Default for NoiseParams {
    fn default() -> Self {
        Self {
            base: NoiseBasis::Perlin,
            fractal: FractalKind::Fbm,
            oitavas: 4,
            frequencia: 1.0,
            lacunaridade: 2.0,
            ganho: 0.5,
            distorcao: 0.0,
        }
    }
}

impl NoiseParams {
    /// Oitavas como [`Octaves`].
    pub fn octaves(&self) -> Octaves {
        Octaves {
            octaves: self.oitavas.max(1),
            lacunarity: self.lacunaridade,
            gain: self.ganho,
        }
    }
}

/// Campo de ruído pronto para amostrar: fonte semeada + parâmetros.
#[derive(Clone, Debug)]
pub struct NoiseField {
    noise: Noise,
    params: NoiseParams,
}

impl NoiseField {
    /// Novo campo.
    pub fn new(seed: u64, params: NoiseParams) -> Self {
        Self {
            noise: Noise::new(seed),
            params,
        }
    }

    /// Parâmetros.
    pub fn params(&self) -> &NoiseParams {
        &self.params
    }

    /// Fonte de ruído.
    pub fn noise(&self) -> &Noise {
        &self.noise
    }

    /// Amostra 2D em [-1, 1] (cristas são remapeadas de [0, 1] para [-1, 1]).
    pub fn sample2(&self, p: Vec2) -> f32 {
        let pr = &self.params;
        let o = pr.octaves();
        let mut q = p * pr.frequencia;
        if pr.distorcao != 0.0 {
            q = self
                .noise
                .warp2(pr.base, q, pr.distorcao * pr.frequencia, &o);
        }
        match pr.fractal {
            FractalKind::Simples => self.noise.basis2(pr.base, q),
            FractalKind::Fbm => self.noise.fbm2(pr.base, q, &o),
            FractalKind::Cristas => self.noise.ridged2(pr.base, q, &o) * 2.0 - 1.0,
        }
    }

    /// Amostra 3D em [-1, 1].
    pub fn sample3(&self, p: Vec3) -> f32 {
        let pr = &self.params;
        let o = pr.octaves();
        let mut q = p * pr.frequencia;
        if pr.distorcao != 0.0 {
            q = self
                .noise
                .warp3(pr.base, q, pr.distorcao * pr.frequencia, &o);
        }
        match pr.fractal {
            FractalKind::Simples => self.noise.basis3(pr.base, q),
            FractalKind::Fbm => self.noise.fbm3(pr.base, q, &o),
            FractalKind::Cristas => self.noise.ridged3(pr.base, q, &o) * 2.0 - 1.0,
        }
    }
}
