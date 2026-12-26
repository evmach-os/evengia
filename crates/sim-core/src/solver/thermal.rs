//! Calor e umidade entre partículas (uma vez por passo, se `SimConfig::thermal`).
//!
//! Condução por pares vizinhos: `Q = (T_j - T_i) · C_eq · min(1 - e^(-G·dt/C_eq), fração máx.)`,
//! com condutância `G = k_harm · π·min(r)² / d` e capacidade equivalente
//! `C_eq = C_i·C_j / (C_i + C_j)`. A conta é antissimétrica bit a bit (`Q_ij = -Q_ji`), então
//! juntar por partícula (gather em ordem fixa) conserva a energia.
//!
//! A umidade é trocada em **massa de água** (`WATER_FRACTION × massa × umidade`), também
//! antissimétrica: a difusão entre absorventes tira de um o que põe no outro, e o líquido que molha
//! perde a massa que o vizinho absorve (a gota encolhe com a mesma densidade). A massa de um sólido
//! não muda com a umidade (a água dele é contada pela umidade). Solo encharcado que escoa (lama)
//! continua difundindo e secando como solo.
//!
//! Depois: troca lenta com o ambiente (Newton) e evaporação com resfriamento. Quem dorme troca só com
//! o ambiente, a cada [`INTERVALO_DORMENTES`] passos. A grade grossa de clima fica no `world`;
//! transições de material ficam no `materials`.

use super::params::*;
use super::view::SlicePtr;
use super::{K_GAS, K_GRANULAR, K_GRID, K_LIQUID, K_SLEEP, PAR_MIN, thermal_mass};
use crate::material::{MaterialParams, Phase};
use crate::particle::ParticleFlags;
use crate::sim::{Sim, SimConfig};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// A cada quantos passos quem dorme troca calor e umidade com o ambiente.
pub(crate) const INTERVALO_DORMENTES: u64 = 16;

/// Líquido de verdade (não um granular que escoa).
#[inline]
fn puro(k: u8) -> bool {
    k & (K_LIQUID | K_GRANULAR) == K_LIQUID
}

/// Água que o absorvente `s` tira do líquido `l` num passo, kg. Só depende do par: os dois lados fazem
/// a mesma conta.
#[inline]
fn molhar(sim: &Sim, s: usize, l: usize, massa_s: f32, a: f32, dt: f32) -> f32 {
    let p = &sim.particles;
    if p.inv_mass[l] <= 0.0 || p.radius[l] <= WETTING_MIN_RADIUS * p.radius[s] {
        return 0.0;
    }
    let f = (WETTING_RATE * dt).min(1.0)
        * p.moisture[l].clamp(0.0, 1.0)
        * (a - p.moisture[s]).max(0.0)
        * WATER_FRACTION
        * massa_s;
    f.min(WETTING_MAX_FRACTION / p.inv_mass[l])
}

/// Calor (J) e água (kg) recebidos por uma partícula num passo.
#[inline]
fn thermal_gather(sim: &Sim, acorda: &[AtomicBool], i: usize, dt: f32) -> (f32, f32) {
    let p = &sim.particles;
    let cache = &sim.cache;
    let ki = cache.kind[i];
    if ki & (K_GRID | K_SLEEP) != K_GRID {
        return (0.0, 0.0);
    }
    let mats = &sim.materials;
    let mi = mats.get(p.material[i]);
    let ri = p.radius[i];
    let massa_i = thermal_mass(p.inv_mass[i], ri, mi.density);
    let ci = massa_i * mi.specific_heat.max(1.0);
    let ti = p.temperature[i];
    let ai = mi.water_absorption.clamp(0.0, 1.0);
    let wi = p.moisture[i];
    let si = if ai > 0.0 { wi / ai } else { 0.0 };
    let puro_i = puro(ki);
    let xi = p.pos[i];
    let mut de = 0.0f32;
    let mut dw = 0.0f32;
    for &j in cache.listas().de(i) {
        let j = j as usize;
        let rj = p.radius[j];
        let range = (ri + rj) * INTERACTION_FACTOR;
        let d2 = (xi - p.pos[j]).length_squared();
        if d2 >= range * range {
            continue;
        }
        let mj = mats.get(p.material[j]);
        let kj = cache.kind[j];
        let aj = mj.water_absorption.clamp(0.0, 1.0);
        let puro_j = puro(kj);
        if kj & K_SLEEP != 0 {
            // não há troca com quem dorme; diferença grande a acorda
            let sj = if aj > 0.0 { p.moisture[j] / aj } else { si };
            let molha = !puro_j && aj > 0.0 && {
                if puro_i {
                    p.moisture[i] > 0.0 && 1.0 - sj > WAKE_MOISTURE
                } else {
                    ai > 0.0 && (sj - si).abs() > WAKE_MOISTURE
                }
            };
            if molha || (p.temperature[j] - ti).abs() > WAKE_HEAT {
                acorda[j].store(true, Ordering::Relaxed);
            }
            continue;
        }
        let dist = d2.sqrt().max(0.5 * (ri + rj));
        let massa_j = thermal_mass(p.inv_mass[j], rj, mj.density);
        // calor
        let (ki_c, kj_c) = (
            mi.thermal_conductivity.max(0.0),
            mj.thermal_conductivity.max(0.0),
        );
        if ki_c + kj_c > 0.0 {
            let k = 2.0 * ki_c * kj_c / (ki_c + kj_c);
            let rmin = ri.min(rj);
            let g = k * std::f32::consts::PI * rmin * rmin / dist;
            let cj = massa_j * mj.specific_heat.max(1.0);
            let ceq = ci * cj / (ci + cj);
            let frac = (1.0 - (-g * dt / ceq).exp()).min(THERMAL_MAX_FRACTION);
            de += (p.temperature[j] - ti) * ceq * frac;
        }
        // água
        if !puro_i && !puro_j {
            if ai > 0.0 && aj > 0.0 {
                let sj = p.moisture[j] / aj;
                let cap = (ai * massa_i).min(aj * massa_j) * WATER_FRACTION;
                dw += (sj - si) * cap * (MOISTURE_DIFFUSION * dt).min(0.25);
            }
        } else if !puro_i && ai > 0.0 {
            dw += molhar(sim, i, j, massa_i, ai, dt);
        } else if puro_i && !puro_j && aj > 0.0 {
            dw -= molhar(sim, j, i, massa_j, aj, dt);
        }
    }
    (de, dw)
}

/// Troca com o ambiente (lei de Newton, exata para `dt`) e evaporação. Devolve temperatura e umidade.
#[inline]
fn ambiente(
    m: &MaterialParams,
    cfg: &SimConfig,
    kind: u8,
    massa: f32,
    r: f32,
    (mut t, mut w): (f32, f32),
    dt: f32,
) -> (f32, f32) {
    let exch = cfg.ambient_exchange.max(0.0);
    let calor = m.specific_heat.max(1.0);
    if exch > 0.0 {
        let hc = if kind & K_GAS != 0 {
            H_CONV_GAS
        } else {
            H_CONV
        } * exch;
        let area = 4.0 * std::f32::consts::PI * r * r;
        let k = hc * area / (massa * calor);
        t = cfg.ambient_temperature + (t - cfg.ambient_temperature) * (-k * dt).exp();
    }
    if !puro(kind) {
        let a = m.water_absorption.clamp(0.0, 1.0);
        w = w.clamp(0.0, a);
        if w > 0.0 && exch > 0.0 {
            let hum = cfg.ambient_humidity.clamp(0.0, 1.0);
            let rate = EVAP_BASE * (1.0 - hum) + EVAP_HEAT * ((t - 20.0).max(0.0) / 80.0);
            let ev = (rate * dt).min(1.0) * w;
            w -= ev;
            t -= LATENT_HEAT * ev * WATER_FRACTION / calor;
        }
    }
    (t, w)
}

/// Difusão de calor e umidade, troca com o ambiente e evaporação.
pub(crate) fn step(sim: &mut Sim, dt: f32) {
    let n = sim.particles.len();
    super::listas_do_calor(sim);
    let mut out = std::mem::take(&mut sim.cache.therm_out);
    let mut wake = std::mem::take(&mut sim.cache.wake);
    out.resize(n, (0.0, 0.0));
    {
        let s: &Sim = sim;
        let acorda = super::contact::pedidos(&mut wake);
        super::par_fill(&mut out, super::PAR_HEAVY, |i| {
            thermal_gather(s, acorda, i, dt)
        });
    }
    sim.cache.wake = wake;
    let cfg = &sim.config;
    let mats = &sim.materials;
    let kind = &sim.cache.kind;
    let p = &mut sim.particles;
    let (flags, material) = (&p.flags, &p.material);
    let body = |(i, (((t, w), im), r)): (usize, (((&mut f32, &mut f32), &mut f32), &mut f32))| {
        if flags[i].contains(ParticleFlags::DEAD) || kind[i] & K_SLEEP != 0 {
            return;
        }
        let m = mats.get(material[i]);
        let massa = thermal_mass(*im, *r, m.density);
        let (de, dw) = out[i];
        let t0 = *t + de / (massa * m.specific_heat.max(1.0));
        let mut w0 = *w;
        if puro(kind[i]) {
            if dw < 0.0 && *im > 0.0 {
                // a gota encolhe com a mesma densidade
                let q = (1.0 + dw * *im).max(0.1);
                *im /= q;
                *r *= q.cbrt();
            }
        } else {
            w0 += dw / (WATER_FRACTION * massa);
        }
        (*t, *w) = ambiente(m, cfg, kind[i], massa, *r, (t0, w0), dt);
    };
    if n >= super::PAR_LIGHT {
        p.temperature
            .par_iter_mut()
            .zip(p.moisture.par_iter_mut())
            .zip(p.inv_mass.par_iter_mut())
            .zip(p.radius.par_iter_mut())
            .enumerate()
            .with_min_len(PAR_MIN)
            .for_each(body);
    } else {
        p.temperature
            .iter_mut()
            .zip(p.moisture.iter_mut())
            .zip(p.inv_mass.iter_mut())
            .zip(p.radius.iter_mut())
            .enumerate()
            .for_each(body);
    }
    sim.cache.therm_out = out;
}

/// Quem dorme seca e esfria devagar, a cada [`INTERVALO_DORMENTES`] passos (nos dois motores, na CPU).
/// Se secar ou encharcar a ponto de mudar de comportamento, acorda.
pub(crate) fn dormentes(sim: &mut Sim) {
    if !sim.config.thermal || !sim.step_index.is_multiple_of(INTERVALO_DORMENTES) {
        return;
    }
    let dt = sim.config.dt * INTERVALO_DORMENTES as f32;
    let (cfg, mats) = (&sim.config, &sim.materials);
    let p = &mut sim.particles;
    let (material, phase, inv_mass, radius) = (&p.material, &p.phase, &p.inv_mass, &p.radius);
    let n = p.flags.len();
    let ts = SlicePtr::new(&mut p.temperature);
    let ws = SlicePtr::new(&mut p.moisture);
    let fs = SlicePtr::new(&mut p.flags);
    super::equipe::cada(n, super::PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        let (t, w, f) = unsafe { (ts.get(i), ws.get(i), fs.get(i)) };
        if !f.contains(ParticleFlags::SLEEPING) || f.contains(ParticleFlags::DEAD) {
            return;
        }
        let m = mats.get(material[i]);
        let escoa = f.contains(ParticleFlags::FLUIDA);
        let k = super::particle_kind(*f, phase[i], m.granular, escoa);
        let massa = thermal_mass(inv_mass[i], radius[i], m.density);
        (*t, *w) = ambiente(m, cfg, k, massa, radius[i], (*t, *w), dt);
        let granular = m.granular && phase[i] == Phase::Solid;
        super::atualizar_fluidez(f, granular, m.rheology_at(*w).fluidity);
        if f.contains(ParticleFlags::FLUIDA) != escoa {
            f.remove(ParticleFlags::SLEEPING);
        }
    });
}

/// Energia térmica total (relativa a 0 °C) de todas as partículas vivas, incluindo fixas, J.
pub(crate) fn total_thermal_energy(sim: &Sim) -> f64 {
    let p = &sim.particles;
    let mut e = 0.0f64;
    for i in p.alive() {
        let k = i as usize;
        let m = sim.materials.get(p.material[k]);
        let c = thermal_mass(p.inv_mass[k], p.radius[k], m.density) as f64 * m.specific_heat as f64;
        e += c * p.temperature[k] as f64;
    }
    e
}
