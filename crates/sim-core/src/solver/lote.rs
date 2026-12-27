//! Contas de pares em lotes de [`LARGURA`] vizinhas.
//!
//! Cada par custa várias raízes e divisões; em laços de tamanho fixo sobre vetores curtos o compilador faz
//! várias de uma vez. A soma do lote segue a ordem da lista, então o resultado não depende das threads nem
//! do conjunto de instruções da máquina (só há operações exatas do IEEE: soma, produto, divisão e raiz).

// o mesmo índice anda em uma dúzia de vetores: é o laço que o compilador transforma em lote
#![allow(clippy::needless_range_loop)]

use super::params::*;
use glam::Vec3;
use std::f32::consts::PI;

/// Pares por lote.
pub(crate) const LARGURA: usize = 8;
type F = [f32; LARGURA];

/// Pares de contato de uma partícula.
#[derive(Default)]
pub(crate) struct Contatos {
    pub n: usize,
    /// De `j` para `i`.
    pub d: [F; 3],
    /// Deslocamento relativo no subpasso (ou velocidade nova relativa).
    pub u: [F; 3],
    /// Velocidade relativa no começo do subpasso (só na fase de velocidades).
    pub v: [F; 3],
    pub rsum: F,
    pub wj: F,
    pub cj: F,
    pub mu: F,
    pub coh: F,
    pub j: [u32; LARGURA],
}

#[inline(always)]
pub(crate) fn por(v: &mut [F; 3], k: usize, x: Vec3) {
    v[0][k] = x.x;
    v[1][k] = x.y;
    v[2][k] = x.z;
}

#[inline(always)]
fn somar(o: &[F; 3], n: usize) -> Vec3 {
    let mut s = Vec3::ZERO;
    for ((x, y), z) in o[0].iter().zip(&o[1]).zip(&o[2]).take(n) {
        s += Vec3::new(*x, *y, *z);
    }
    s
}

/// Fração da penetração que `i` desfaz (a conta de `contact::pair_share`).
#[inline(always)]
fn parte(wi: f32, wj: f32, ni: f32, nj: f32) -> f32 {
    wi * (CONTACT_OMEGA / (wi * ni + wj * nj)).min(1.0 / (wi + wj))
}

impl Contatos {
    /// Correção de posição dos pares do lote, com atrito de Coulomb e coesão entre grãos.
    #[inline(never)]
    pub(crate) fn corrigir(&mut self, wi: f32, ni: u32) -> Vec3 {
        let ni = ni.max(1) as f32;
        let mut o = [[0.0f32; LARGURA]; 3];
        for k in 0..LARGURA {
            let (dx, dy, dz) = (self.d[0][k], self.d[1][k], self.d[2][k]);
            let (ux, uy, uz) = (self.u[0][k], self.u[1][k], self.u[2][k]);
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let inv = 1.0 / dist.max(1e-20);
            let (nx, ny, nz) = (dx * inv, dy * inv, dz * inv);
            let s = parte(wi, self.wj[k], ni, self.cj[k]);
            let pen = self.rsum[k] - dist;
            let un = ux * nx + uy * ny + uz * nz;
            let (tx, ty, tz) = (ux - nx * un, uy - ny * un, uz - nz * un);
            let tl = (tx * tx + ty * ty + tz * tz).sqrt();
            let mu = self.mu[k];
            let limite = (mu * pen / tl.max(1e-12)).min(1.0);
            let atrito = if tl < mu * STATIC_FRICTION_FACTOR * pen {
                1.0
            } else {
                limite
            };
            let toca = pen > 0.0;
            let a = if toca {
                pen * s
            } else {
                pen * self.coh[k] * GRANULAR_COHESION * s
            };
            let b = if toca { atrito * s } else { 0.0 };
            o[0][k] = nx * a - tx * b;
            o[1][k] = ny * a - ty * b;
            o[2][k] = nz * a - tz * b;
        }
        let r = somar(&o, self.n);
        self.n = 0;
        r
    }

    /// Fase de velocidades: devolve a correção dos pares que não estão batendo, a soma da carga
    /// (penetração × parte) e a velocidade normal anterior de cada um. Quem bate mais rápido que `thr` é
    /// tratado por quem chama. Desfazer a sobreposição deixa os dois se afastarem a até `solta`.
    #[inline(never)]
    pub(crate) fn separar(&mut self, wi: f32, ni: u32, thr: f32, solta: f32) -> (Vec3, f32, F) {
        let ni = ni.max(1) as f32;
        let mut o = [[0.0f32; LARGURA]; 3];
        let (mut carga, mut antes) = ([0.0f32; LARGURA], [0.0f32; LARGURA]);
        for k in 0..LARGURA {
            let (dx, dy, dz) = (self.d[0][k], self.d[1][k], self.d[2][k]);
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            let inv = 1.0 / dist.max(1e-20);
            let (nx, ny, nz) = (dx * inv, dy * inv, dz * inv);
            let s = parte(wi, self.wj[k], ni, self.cj[k]);
            carga[k] = (self.rsum[k] - dist).max(0.0) * s;
            let pre = self.v[0][k] * nx + self.v[1][k] * ny + self.v[2][k] * nz;
            let nova = self.u[0][k] * nx + self.u[1][k] * ny + self.u[2][k] * nz;
            let teto = pre.max(solta);
            let sobra = (nova - teto).max(0.0) * s;
            let c = if pre >= -thr { -sobra } else { 0.0 };
            o[0][k] = nx * c;
            o[1][k] = ny * c;
            o[2][k] = nz * c;
            antes[k] = pre;
        }
        let r = somar(&o, self.n);
        let c = carga[..self.n].iter().sum();
        (r, c, antes)
    }
}

/// Pares do PBF de uma partícula de líquido.
#[derive(Default)]
pub(crate) struct Densidade {
    pub n: usize,
    pub d: [F; 3],
    /// Raio do kernel do par.
    pub hk: F,
    /// Peso na densidade.
    pub peso: F,
    /// Inverso de massa de quem o gradiente move (0 nos sólidos).
    pub w: F,
    // --- correção de posição
    /// `(m_j / m_i) / s_i` nos líquidos.
    pub de_i: F,
    /// `λ_j (m_i / m_j) / s_j` nos líquidos; `λ_i · peso / s_i` nos sólidos.
    pub de_j: F,
    pub rs: F,
    /// Fração da folga fechada: até o alcance da tensão superficial, e além dele.
    pub perto: F,
    pub longe: F,
    /// Fração da folga além de [`super::params::FILM_REST`] (ou da sobreposição) que o filme desfaz.
    pub filme: F,
}

/// Kernels do par em lote: (poly6, derivada do spiky sobre `r`, `1 − (r/h)²`).
#[inline(always)]
fn kernels(r2: f32, hk: f32, planar: bool) -> (f32, f32, f32, f32) {
    let ih = 1.0 / hk;
    let a = (1.0 - r2 * ih * ih).max(0.0);
    let r = r2.sqrt();
    let b = (1.0 - r * ih).max(0.0);
    let ir = if r > 1e-9 * hk { 1.0 / r } else { 0.0 };
    let (c, g) = if planar {
        (4.0 / PI * ih * ih, -30.0 / PI * ih * ih * ih)
    } else {
        (
            315.0 / (64.0 * PI) * ih * ih * ih,
            -45.0 / PI * ih * ih * ih * ih,
        )
    };
    (c * a * a * a, g * b * b * ir, a, r)
}

impl Densidade {
    /// Soma do lote: densidade, gradiente e `Σ w |∇|²` (tudo sobre `s_i`).
    #[inline(never)]
    pub(crate) fn densidade(&mut self, s_i: f32, planar: bool) -> (f32, Vec3, f32) {
        let mut o = [[0.0f32; LARGURA]; 3];
        let (mut rho, mut g2) = ([0.0f32; LARGURA], [0.0f32; LARGURA]);
        let is = 1.0 / s_i;
        for k in 0..LARGURA {
            let (dx, dy, dz) = (self.d[0][k], self.d[1][k], self.d[2][k]);
            let (p, g, _, _) = kernels(dx * dx + dy * dy + dz * dz, self.hk[k], planar);
            let q = self.peso[k] * is;
            rho[k] = q * p;
            let g = q * g;
            let (gx, gy, gz) = (dx * g, dy * g, dz * g);
            g2[k] = self.w[k] * (gx * gx + gy * gy + gz * gz);
            o[0][k] = gx;
            o[1][k] = gy;
            o[2][k] = gz;
        }
        let n = self.n;
        self.n = 0;
        (rho[..n].iter().sum(), somar(&o, n), g2[..n].iter().sum())
    }

    /// Soma do lote da correção: pressão (falta multiplicar por `w_i`) e coesão. `anti`: escala da
    /// pressão artificial.
    #[inline(never)]
    pub(crate) fn corrigir(&mut self, li: f32, wi: f32, anti: f32, planar: bool) -> (Vec3, Vec3) {
        let mut o = [[0.0f32; LARGURA]; 3];
        let mut q = [[0.0f32; LARGURA]; 3];
        let ref_dq = 1.0 / (1.0 - PBF_SCORR_DQ * PBF_SCORR_DQ);
        for k in 0..LARGURA {
            let (dx, dy, dz) = (self.d[0][k], self.d[1][k], self.d[2][k]);
            let (_, g, a, r) = kernels(dx * dx + dy * dy + dz * dz, self.hk[k], planar);
            let e = a * ref_dq;
            let e3 = e * e * e;
            let e6 = e3 * e3;
            let coef = g * ((li + anti * e6 * e6) * self.de_i[k] + self.de_j[k]);
            o[0][k] = dx * coef;
            o[1][k] = dy * coef;
            o[2][k] = dz * coef;
            let rs = self.rs[k];
            let f = if r < rs * INTERACTION_FACTOR {
                self.perto[k]
            } else {
                self.longe[k]
            };
            let share = wi / (wi + self.w[k]).max(1e-12);
            let filme = (r - rs * FILM_REST).max(0.0) + (r - rs).min(0.0);
            let c = ((r - rs).max(0.0) * f + filme * self.filme[k]) / r.max(1e-20) * share;
            q[0][k] = -dx * c;
            q[1][k] = -dy * c;
            q[2][k] = -dz * c;
        }
        let n = self.n;
        self.n = 0;
        (somar(&o, n), somar(&q, n))
    }
}
