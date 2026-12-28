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
//! Depois: troca lenta com o ambiente (Newton) e evaporação com resfriamento. Quem dorme troca com
//! o ambiente a cada [`INTERVALO_DORMENTES`] passos; o sólido ligado a outros (casa, árvore, móvel) troca
//! também com as vizinhas, e se molha, seca e esfria sem acordar. A grade grossa de clima fica no `world`;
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
    molhar_ate(sim, s, l, massa_s, a, dt, WETTING_MAX_FRACTION)
}

/// [`molhar`] num tempo `dt` qualquer, até a fração `maximo` do líquido.
#[inline]
fn molhar_ate(sim: &Sim, s: usize, l: usize, massa_s: f32, a: f32, dt: f32, maximo: f32) -> f32 {
    let p = &sim.particles;
    if p.inv_mass[l] <= 0.0 || p.radius[l] <= WETTING_MIN_RADIUS * p.radius[s] {
        return 0.0;
    }
    let f = (WETTING_RATE * dt).min(1.0)
        * p.moisture[l].clamp(0.0, 1.0)
        * (a - p.moisture[s]).max(0.0)
        * WATER_FRACTION
        * massa_s;
    f.min(maximo / p.inv_mass[l])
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
            // não há troca aqui com quem dorme; diferença grande a acorda
            let sj = if aj > 0.0 { p.moisture[j] / aj } else { si };
            // a estrutura que dorme se molha e troca calor dormindo ([`trocar`])
            let molha = !puro_j && aj > 0.0 && !ligada(cache, j) && {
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

/// Sólido preso a outros por restrições.
#[inline]
fn ligada(cache: &super::SolverCache, j: usize) -> bool {
    cache.presa.get(j).is_some_and(|&p| p != 0)
        && cache.kind[j] & (K_LIQUID | K_GAS | K_GRANULAR) == 0
}

/// Em quantas partes [`trocar`] reparte o tempo: de uma vez, a difusão entre muitas vizinhas passaria do equilíbrio.
const PARTES_DA_TROCA: u32 = 4;

/// Pares de [`trocar`]: uma das duas é sólido ligado que dorme. Cada par uma vez, em ordem.
fn pares_da_troca(sim: &Sim, grade: &mut super::levels::LevelGrid) -> Vec<(u32, u32)> {
    let n = sim.particles.len();
    let cache = &sim.cache;
    if cache.kind.len() != n || cache.presa.len() != n {
        return Vec::new();
    }
    let p = &sim.particles;
    let fora = ParticleFlags::DEAD.0 | ParticleFlags::NO_COLLIDE.0;
    let viva = |i: usize| p.flags[i].0 & fora == 0;
    let dorme = |i: usize| p.flags[i].contains(ParticleFlags::SLEEPING);
    let quieta = |i: usize| dorme(i) && ligada(cache, i);
    let amb = sim.config.ambient_temperature;
    // quem tem o que dar ou tomar: acordada, molhada ou fora da temperatura do ar
    let ativa = |i: usize| {
        viva(i) && (!dorme(i) || p.moisture[i] > 1e-3 || (p.temperature[i] - amb).abs() > 1.0)
    };
    if !(0..n).any(|i| viva(i) && quieta(i)) {
        return Vec::new();
    }
    let classe: Vec<u8> = (0..n).map(|i| viva(i) as u8 * K_GRID).collect();
    let lv = super::levels::Levels::compute(&p.radius, &classe);
    let planar = sim.config.dim == crate::sim::Dim::D2;
    grade.build(&p.pos, &p.radius, lv, planar, |i| classe[i] != 0);
    let grade = &*grade;
    super::equipe::juntar(n, super::PAR_HEAVY, 256, |r, v| {
        for i in r.filter(|&i| ativa(i)) {
            let minha = quieta(i);
            grade.for_each_candidate(p.pos[i], p.radius[i], false, 0, |j, xj, _| {
                let k = j as usize;
                let lim = (p.radius[i] + p.radius[k]) * INTERACTION_FACTOR;
                if k != i
                    && (minha || (dorme(k) && ligada(cache, k)))
                    && (k > i || !ativa(k))
                    && (p.pos[i] - xj).length_squared() < lim * lim
                {
                    v.push((i as u32, j));
                }
            });
        }
    })
}

/// Calor e água entre o sólido ligado que dorme e as vizinhas, acordadas ou não, num tempo `dt`: as contas de
/// [`thermal_gather`], com o que sai de uma entrando na outra. Roda na CPU nos dois motores, porque quem dorme não tem
/// listas na placa.
fn trocar(sim: &mut Sim, dt: f32) {
    let mut grade = std::mem::take(&mut sim.cache.grade_sono);
    let pares = pares_da_troca(sim, &mut grade);
    sim.cache.grade_sono = grade;
    if pares.is_empty() {
        return;
    }
    let (kind, h) = (&sim.cache.kind, dt / PARTES_DA_TROCA as f32);
    let maximo = WETTING_MAX_FRACTION * (h / sim.config.dt.max(1e-6)).max(1.0);
    let absorve = |m: &MaterialParams| m.water_absorption.clamp(0.0, 1.0);
    for _ in 0..PARTES_DA_TROCA {
        let mut muda = std::collections::BTreeMap::<u32, (f32, f32)>::new();
        let p = &sim.particles;
        for &(i, j) in &pares {
            let (a, b) = (i as usize, j as usize);
            let (ma, mb) = (mats_de(&sim.materials, p, a), mats_de(&sim.materials, p, b));
            let massa =
                |k: usize, m: &MaterialParams| thermal_mass(p.inv_mass[k], p.radius[k], m.density);
            let (qa, qb) = (massa(a, ma), massa(b, mb));
            let (ra, rb) = (p.radius[a], p.radius[b]);
            let dist = p.pos[a].distance(p.pos[b]).max(0.5 * (ra + rb));
            let (ka, kb) = (
                ma.thermal_conductivity.max(0.0),
                mb.thermal_conductivity.max(0.0),
            );
            let (mut de, mut dw) = (0.0, 0.0);
            if ka + kb > 0.0 {
                let r = ra.min(rb);
                let g = 2.0 * ka * kb / (ka + kb) * std::f32::consts::PI * r * r / dist;
                let (ca, cb) = (
                    qa * ma.specific_heat.max(1.0),
                    qb * mb.specific_heat.max(1.0),
                );
                let ceq = ca * cb / (ca + cb);
                let frac = (1.0 - (-g * h / ceq).exp()).min(THERMAL_MAX_FRACTION);
                de = (p.temperature[b] - p.temperature[a]) * ceq * frac;
            }
            let (aa, ab) = (absorve(ma), absorve(mb));
            match (puro(kind[a]), puro(kind[b])) {
                (false, false) if aa > 0.0 && ab > 0.0 => {
                    let cap = (aa * qa).min(ab * qb) * WATER_FRACTION;
                    dw = (p.moisture[b] / ab - p.moisture[a] / aa)
                        * cap
                        * (MOISTURE_DIFFUSION * h).min(0.25);
                }
                (false, true) if aa > 0.0 => dw = molhar_ate(sim, a, b, qa, aa, h, maximo),
                (true, false) if ab > 0.0 => dw = -molhar_ate(sim, b, a, qb, ab, h, maximo),
                _ => {}
            }
            for (k, s) in [(i, 1.0), (j, -1.0)] {
                let m = muda.entry(k).or_default();
                *m = (m.0 + s * de, m.1 + s * dw);
            }
        }
        let p = &mut sim.particles;
        for (i, (de, dw)) in muda {
            let i = i as usize;
            let m = sim.materials.get(p.material[i]);
            let massa = thermal_mass(p.inv_mass[i], p.radius[i], m.density);
            p.temperature[i] += de / (massa * m.specific_heat.max(1.0));
            if !puro(sim.cache.kind[i]) {
                p.moisture[i] =
                    (p.moisture[i] + dw / (WATER_FRACTION * massa)).clamp(0.0, absorve(m));
            } else if dw < 0.0 && p.inv_mass[i] > 0.0 {
                // a gota encolhe com a mesma densidade
                let q = (1.0 + dw * p.inv_mass[i]).max(0.1);
                p.inv_mass[i] /= q;
                p.radius[i] *= q.cbrt();
            }
        }
    }
}

#[inline]
fn mats_de<'a>(
    mats: &'a crate::material::MaterialTable,
    p: &crate::particle::Particles,
    i: usize,
) -> &'a MaterialParams {
    mats.get(p.material[i])
}

/// Quem dorme seca e esfria devagar, a cada [`INTERVALO_DORMENTES`] passos (nos dois motores, na CPU).
/// Se secar ou encharcar a ponto de mudar de comportamento, acorda.
pub(crate) fn dormentes(sim: &mut Sim) {
    if !sim.config.thermal || !sim.step_index.is_multiple_of(INTERVALO_DORMENTES) {
        return;
    }
    let dt = sim.config.dt * INTERVALO_DORMENTES as f32;
    trocar(sim, dt);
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
