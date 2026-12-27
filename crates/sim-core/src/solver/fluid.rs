//! Líquidos por *Position Based Fluids* (Macklin & Müller 2013).
//!
//! A restrição de densidade é normalizada: `C_i = ρ_i / ρ0_i - 1`, com `ρ0_i` calculada pela
//! soma do kernel numa rede cúbica (quadrada em 2D) de espaçamento `2r` — então a densidade de
//! repouso é a da rede, independente da massa. Kernels poly6 (densidade) e spiky (gradiente),
//! raio `FLUID_KERNEL_FACTOR × r_médio`. λ com relaxação (CFM), correção de pressão artificial
//! contra a instabilidade de tração, tensão superficial na escala capilar e sólidos vizinhos e
//! colisores como fronteira (entram na densidade, não são empurrados pelo PBF; o acoplamento de volta
//! é pelos contatos). Viscosidade, limite de escoamento e adesão ficam na fase de velocidades.

use super::lote::{Densidade, LARGURA, por};
use super::params::*;
use super::view::SlicePtr;
use super::{
    K_GAS, K_GRID, K_LIQUID, K_RAPIDA, K_SLEEP, Listas, PAIR_CONTACT, Sub, cada_perto, pair_kind,
};
use crate::sim::{Dim, Sim};
use glam::Vec3;

/// Somas de referência do kernel numa rede de raio unitário (espaçamento 2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FluidNorm {
    /// Σ W na rede (inclui a própria partícula): densidade de repouso por massa.
    pub s1: f32,
    /// Σ |∇W|² / s1²: escala do denominador do λ.
    pub g1: f32,
    /// Modo plano.
    pub planar: bool,
}

/// Kernel poly6 para distância ao quadrado `r2` e raio `hk`.
#[inline]
pub(crate) fn poly6(r2: f32, hk: f32, planar: bool) -> f32 {
    let h2 = hk * hk;
    if r2 >= h2 {
        return 0.0;
    }
    let d = h2 - r2;
    let d3 = d * d * d;
    if planar {
        let h4 = h2 * h2;
        4.0 / (std::f32::consts::PI * h4 * h4) * d3
    } else {
        let h3 = h2 * hk;
        315.0 / (64.0 * std::f32::consts::PI * h3 * h3 * h3) * d3
    }
}

/// Derivada radial do kernel spiky (negativa) para distância `r` e raio `hk`.
#[inline]
pub(crate) fn spiky_grad(r: f32, hk: f32, planar: bool) -> f32 {
    if r >= hk {
        return 0.0;
    }
    let d = hk - r;
    if planar {
        let h5 = hk * hk * hk * hk * hk;
        -30.0 / (std::f32::consts::PI * h5) * d * d
    } else {
        let h6 = hk * hk * hk * hk * hk * hk;
        -45.0 / (std::f32::consts::PI * h6) * d * d
    }
}

impl FluidNorm {
    /// Calcula as somas da rede para o modo dado.
    pub(crate) fn new(planar: bool) -> Self {
        let hk = FLUID_KERNEL_FACTOR;
        let range = (hk / 2.0).ceil() as i32;
        let zr = if planar { 0 } else { range };
        let mut s = 0.0f64;
        let mut g = 0.0f64;
        for z in -zr..=zr {
            for y in -range..=range {
                for x in -range..=range {
                    let v = Vec3::new(x as f32, y as f32, z as f32) * 2.0;
                    let r = v.length();
                    if r >= hk {
                        continue;
                    }
                    s += poly6(r * r, hk, planar) as f64;
                    if r > 0.0 {
                        let gr = spiky_grad(r, hk, planar) as f64;
                        g += gr * gr;
                    }
                }
            }
        }
        Self {
            s1: s as f32,
            g1: (g / (s * s)) as f32,
            planar,
        }
    }

    /// Densidade de repouso (por massa própria) de uma partícula de raio `r`.
    #[inline]
    pub(crate) fn rest(&self, r: f32) -> f32 {
        if self.planar {
            self.s1 / (r * r)
        } else {
            self.s1 / (r * r * r)
        }
    }

    /// Escala do denominador do λ para raio `r`.
    #[inline]
    pub(crate) fn grad_scale(&self, r: f32) -> f32 {
        self.g1 / (r * r)
    }
}

/// O que um colisor a `d` do centro de uma partícula de raio `r` acrescenta à densidade relativa dela, e
/// a derivada em `d`: a camada de líquido que faltaria do lado de dentro, a um raio da superfície, somada
/// no plano (forma fechada dos dois kernels). Com o centro a um raio da parede é o mesmo que ter a rede
/// completa, então o líquido encosta com a pressão certa em vez de se afastar ou se comprimir.
#[inline]
pub(crate) fn camada_fantasma(d: f32, r: f32, norm: &FluidNorm) -> (f32, f32) {
    let hk = FLUID_KERNEL_FACTOR * r;
    let z = d.max(0.0) + r;
    if z >= hk {
        return (0.0, 0.0);
    }
    let q = z / hk;
    let a2 = 1.0 - q * q;
    let s_i = norm.rest(r);
    if norm.planar {
        let k = 1.0 / (2.0 * r * s_i);
        let a = a2.sqrt();
        let l = ((a + 1.0) / q).ln();
        let g = l - 2.0 * a + 0.5 * (a + q * q * l);
        (
            k * 1.164_102_6 / hk * a2 * a2 * a2 * a,
            -k * 60.0 * q / (std::f32::consts::PI * hk * hk) * g,
        )
    } else {
        let k = 1.0 / (4.0 * r * r * s_i);
        let b = 1.0 - q;
        (
            k * 1.230_468_8 / hk * a2 * a2 * a2 * a2,
            -k * 30.0 * q * b * b * b / (hk * hk),
        )
    }
}

/// Densidade e gradiente que os colisores em volta dão a uma partícula de líquido. Dois colisores com a
/// mesma face (pisos encostados) contam uma vez: cada um só acrescenta o que aponta para outro lado.
#[inline]
pub(crate) fn contorno(
    x: Vec3,
    r: f32,
    norm: &FluidNorm,
    cada: impl Fn(&mut dyn FnMut(f32, Vec3)),
) -> (f32, Vec3) {
    let (mut rho, mut grad) = (0.0f32, Vec3::ZERO);
    let mut normais = [Vec3::ZERO; 3];
    let mut n = 0;
    debug_assert!(x.is_finite());
    cada(&mut |d, normal| {
        let (w, g) = camada_fantasma(d, r, norm);
        if w <= 0.0 {
            return;
        }
        let mut novo = 1.0f32;
        for m in &normais[..n] {
            novo = novo.min(1.0 - m.dot(normal).clamp(0.0, 1.0));
        }
        rho += w * novo;
        grad += normal * (g * novo);
        if n < normais.len() {
            normais[n] = normal;
            n += 1;
        }
    });
    (rho, grad)
}

/// Peso de um sólido de raio `rj` na densidade de um líquido de raio `ri`: a razão dos volumes.
#[inline]
pub(crate) fn peso_solido(ri: f32, rj: f32, planar: bool) -> f32 {
    let q = rj / ri;
    let v = if planar { q * q } else { q * q * q };
    PBF_SOLID_WEIGHT * v.min(PBF_SOLID_MAX)
}

/// Fração da tensão superficial que sobra numa partícula de raio `r`.
#[inline]
pub(crate) fn capilar(r: f32) -> f32 {
    let q = CAPILLARY_LENGTH / r;
    (q * q).min(1.0)
}

/// Raio do kernel de um par.
#[inline]
pub(crate) fn pair_kernel(ri: f32, rj: f32) -> f32 {
    FLUID_KERNEL_FACTOR * 0.5 * (ri + rj)
}

/// Massa de uma partícula para o PBF (1 se estática).
#[inline]
fn pmass(inv_mass: f32) -> f32 {
    if inv_mass > 0.0 { 1.0 / inv_mass } else { 1.0 }
}

/// Passo do PBF: λ por partícula (gather) e depois correção de posição (gather).
pub(crate) fn solve_pbf(sim: &mut Sim, sub: Sub) {
    let planar = sim.config.dim == Dim::D2;
    let p = &sim.particles;
    let cache = &mut sim.cache;
    let norm = cache.fluid;
    let (kind, w) = (&cache.kind, &cache.w);
    let listas = Listas {
        nbr: &cache.nbr,
        count: &cache.nbr_count,
        contato: &cache.nbr_contato,
        cheia: &cache.cheia,
        ext_faixa: &cache.ext_faixa,
        ext: &cache.ext,
    };
    // 1) densidade e λ
    {
        let (lam, dens) = (&mut cache.pbf_lambda, &mut cache.density);
        // o gradiente do contorno fica em `delta` até a correção de posição
        let borda = &mut cache.delta;
        let salas = &cache.salas;
        let (parados, marcas, moveis) = (&sim.colliders, &sim.sono.marcas, &cache.cols);
        let body = |(i, (l, d), b): (usize, (&mut f32, &mut f32), &mut Vec3)| {
            *l = 0.0;
            *b = Vec3::ZERO;
            let ki = kind[i];
            // quem não se move neste subpasso não precisa de λ (a correção dela não é aplicada)
            if ki & (K_LIQUID | K_GRID | K_SLEEP) != K_LIQUID | K_GRID || w[i] <= 0.0 {
                return;
            }
            let xi = p.pos[i];
            let ri = p.radius[i];
            let mi = pmass(p.inv_mass[i]);
            let s_i = norm.rest(ri);
            let hk_self = FLUID_KERNEL_FACTOR * ri;
            let mut rho = poly6(0.0, hk_self, planar) / s_i;
            let alcance = (FLUID_KERNEL_FACTOR - 1.0) * ri;
            let (extra, mut grad_i) = contorno(xi, ri, &norm, |f| {
                super::contact::perto(
                    parados,
                    marcas,
                    &moveis[(ki & K_RAPIDA != 0) as usize],
                    salas,
                    i,
                    xi,
                    alcance,
                    f,
                )
            });
            rho += extra;
            *b = grad_i;
            let mut sum_g2 = 0.0f32;
            let nucleo = |j: usize| {
                let hk = pair_kernel(ri, p.radius[j]);
                (xi - p.pos[j]).length_squared() < hk * hk
            };
            let mut lote = Densidade::default();
            let mut fechar = |lote: &mut Densidade| {
                let (r, g, g2) = lote.densidade(s_i, planar);
                rho += r;
                grad_i += g;
                sum_g2 += g2;
            };
            cada_perto(listas.de(i), nucleo, |j| {
                let kj = kind[j];
                let (peso, wj) = if kj & K_LIQUID != 0 {
                    (pmass(p.inv_mass[j]) / mi, w[j])
                } else if kj & K_GAS == 0 && pair_kind(ki, kj, p.body[i], p.body[j]) == PAIR_CONTACT
                {
                    (peso_solido(ri, p.radius[j], planar), 0.0)
                } else {
                    return;
                };
                let k = lote.n;
                por(&mut lote.d, k, xi - p.pos[j]);
                lote.hk[k] = pair_kernel(ri, p.radius[j]);
                lote.peso[k] = peso;
                lote.w[k] = wj;
                lote.n += 1;
                if lote.n == LARGURA {
                    fechar(&mut lote);
                }
            });
            if lote.n > 0 {
                fechar(&mut lote);
            }
            *d = rho;
            let cval = rho - 1.0;
            let wi = w[i];
            if cval <= 0.0 || wi <= 0.0 {
                return;
            }
            let denom =
                wi * grad_i.length_squared() + sum_g2 + PBF_RELAXATION * wi * norm.grad_scale(ri);
            if denom > 0.0 {
                *l = -cval / denom;
            }
        };
        let n = lam.len();
        let (l, d, b) = (
            SlicePtr::new(lam),
            SlicePtr::new(dens),
            SlicePtr::new(borda),
        );
        // SAFETY: cada índice uma vez.
        super::por_lista(
            cache.acordadas.as_deref(),
            n,
            super::PAR_HEAVY,
            |i| unsafe { body((i, (l.get(i), d.get(i)), b.get(i))) },
        );
    }
    // 2) correção de posição
    {
        let lam = &cache.pbf_lambda;
        let dens = &cache.density;
        let rheo = &cache.rheo;
        let delta = &mut cache.delta;
        let n = delta.len();
        let gravidade = sim.config.gravity;
        let correcao = |i: usize, borda: Vec3| {
            let ki = kind[i];
            let wi = w[i];
            if ki & K_LIQUID == 0 || ki & K_GRID == 0 || wi <= 0.0 {
                return Vec3::ZERO;
            }
            let xi = p.pos[i];
            let ri = p.radius[i];
            let mi = pmass(p.inv_mass[i]);
            let s_i = norm.rest(ri);
            let g_i = norm.grad_scale(ri);
            let li = lam[i];
            // tensão superficial só na superfície (ver `LIQUID_COHESION`)
            let sup_i = ((1.0 - dens[i]) / LIQUID_SURFACE_DENSITY).clamp(0.0, 1.0);
            let rh_i = rheo[i];
            let coh_i = rh_i.cohesion * sup_i * capilar(ri);
            let el_i = rh_i.elasticity;
            let mut acc = borda * li;
            let mut coh = Vec3::ZERO;
            let nucleo = |j: usize| {
                let hk = pair_kernel(ri, p.radius[j]);
                (xi - p.pos[j]).length_squared() < hk * hk
            };
            let anti = -PBF_SCORR_K / (wi * g_i);
            // tensão superficial (superfície, alcance curto) + elasticidade (volume, kernel inteiro:
            // gelatina, lama); frações por `SHAPE_REF_DT` convertidas para o subpasso. As vizinhas quase
            // sempre são do mesmo material: a potência só é refeita quando muda
            let h = sub.de(ki);
            // filme: raso (superfície) e com algo sólido embaixo (o gradiente aponta para ele), não na parede de
            // um recipiente cheio; a pasta tem a própria coesão
            let filme = if borda != Vec3::ZERO && rh_i.yield_stress <= 0.0 && el_i <= 0.0 {
                let raso = ((FILM_DENSITY - dens[i]) / LIQUID_SURFACE_DENSITY).clamp(0.0, 1.0);
                raso * FILM_PULL * gravidade.dot(borda.normalize()).max(0.0) * h * h / ri
            } else {
                0.0
            };
            let mut ultima = (f32::NAN, f32::NAN, 0.0, 0.0);
            let mut lote = Densidade::default();
            let mut fechar = |lote: &mut Densidade| {
                let (a, c) = lote.corrigir(li, wi, anti, planar);
                acc += a;
                coh += c;
            };
            cada_perto(listas.de(i), nucleo, |j| {
                let kj = kind[j];
                let liquid_j = kj & K_LIQUID != 0;
                if !liquid_j
                    && (kj & K_GAS != 0 || pair_kind(ki, kj, p.body[i], p.body[j]) != PAIR_CONTACT)
                {
                    return;
                }
                let rj = p.radius[j];
                let k = lote.n;
                por(&mut lote.d, k, xi - p.pos[j]);
                lote.hk[k] = pair_kernel(ri, rj);
                lote.rs[k] = ri + rj;
                lote.w[k] = w[j];
                if liquid_j {
                    let mj = pmass(p.inv_mass[j]);
                    lote.de_i[k] = (mj / mi) / s_i;
                    // a vizinha que dorme responde com a mesma pressão: sem isso, metade da força some quando
                    // ela adormece e volta com um tranco quando acorda
                    let lj = if kj & K_SLEEP != 0 { li } else { lam[j] };
                    lote.de_j[k] = lj * (mi / mj) / norm.rest(rj);
                    let (cj, ej) = (rheo[j].cohesion * capilar(rj), rheo[j].elasticity);
                    if (cj, ej) != (ultima.0, ultima.1) {
                        let e = if el_i > 0.0 {
                            0.5 * (el_i + ej) * LIQUID_ELASTICITY
                        } else {
                            0.0
                        };
                        let c = if coh_i > 0.0 {
                            0.5 * (coh_i + cj) * LIQUID_COHESION
                        } else {
                            0.0
                        };
                        let f = |c: f32| {
                            if c > 0.0 {
                                super::shape::substep_stiffness(c, h)
                            } else {
                                0.0
                            }
                        };
                        ultima = (cj, ej, f(c + e), f(e));
                    }
                    (lote.perto[k], lote.longe[k]) = (ultima.2, ultima.3);
                    lote.filme[k] = filme;
                } else {
                    lote.de_i[k] = 0.0;
                    lote.de_j[k] = li * peso_solido(ri, rj, planar) / s_i;
                    (lote.perto[k], lote.longe[k]) = (0.0, 0.0);
                    lote.filme[k] = 0.0;
                }
                lote.n += 1;
                if lote.n == LARGURA {
                    fechar(&mut lote);
                }
            });
            if lote.n > 0 {
                fechar(&mut lote);
            }
            acc * wi + coh
        };
        let d = SlicePtr::new(delta);
        // SAFETY: cada índice uma vez.
        super::por_lista(
            cache.acordadas.as_deref(),
            n,
            super::PAR_HEAVY,
            |i| unsafe {
                let d = d.get(i);
                *d = correcao(i, *d);
            },
        );
    }
    // 3) aplica e tira dos colisores o que a pressão empurrou para dentro deles
    let delta = std::mem::take(&mut sim.cache.delta);
    let mut antes = std::mem::take(&mut sim.cache.goal);
    antes.clone_from(&sim.particles.pos);
    super::contact::aplicar_e_colidir(sim, sub, &delta, true);
    sim.cache.delta = delta;
    // o que passa do que a pressão pode acelerar só muda a posição ([`PBF_MAX_ACCEL`])
    let acel = PBF_MAX_ACCEL * sim.config.gravity.length().max(1.0);
    let (p, cache) = (&mut sim.particles, &sim.cache);
    let (pos, n) = (&p.pos, p.pos.len());
    let prev = SlicePtr::new(&mut p.prev);
    super::por_ativa(cache, n, sub, super::PAR_LIGHT, |i| {
        if cache.kind[i] & K_LIQUID == 0 || cache.w[i] <= 0.0 {
            return;
        }
        // SAFETY: cada índice uma vez.
        let prev = unsafe { prev.get(i) };
        let h = sub.de(cache.kind[i]);
        let d = pos[i] - antes[i];
        let teto = (antes[i] - *prev).length() + acel * h * h;
        let l = d.length();
        if l > teto {
            *prev += d * (1.0 - teto / l);
        }
    });
    sim.cache.goal = antes;
}

/// Estatística da densidade dos líquidos: (erro médio de compressão, máximo relativo).
pub(crate) fn density_stats(density: &[f32], kind: &[u8]) -> (f32, f32) {
    let mut sum = 0.0f64;
    let mut n = 0u32;
    let mut mx = 0.0f32;
    for (i, &d) in density.iter().enumerate() {
        if kind.get(i).copied().unwrap_or(0) & K_LIQUID != 0 && d > 0.0 {
            sum += (d - 1.0).max(0.0) as f64;
            n += 1;
            mx = mx.max(d);
        }
    }
    if n == 0 {
        (0.0, 0.0)
    } else {
        ((sum / n as f64) as f32, mx)
    }
}
