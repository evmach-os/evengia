//! Fim do passo: alvos cinemáticos, acordar partículas, fratura dos grupos, eventos agregados
//! (impacto e respingo), limites do mundo e compactação periódica.

use super::ImpactRec;
use super::params::*;
use crate::event::SimEvent;
use crate::material::MaterialId;
use crate::particle::ParticleFlags;
use crate::sim::{ForceField, Sim};
use glam::Vec3;
use std::collections::BTreeMap;

/// Acorda as partículas pedidas pelos contatos e restrições do passo.
pub(crate) fn apply_wake(sim: &mut Sim) {
    let flags = &mut sim.particles.flags;
    for (f, _) in flags.iter_mut().zip(&sim.cache.wake).filter(|(_, w)| **w) {
        f.remove(ParticleFlags::SLEEPING);
    }
}

/// Grupo de shape matching meio acordado acorda inteiro. Partícula presa não dorme nem conta: senão o
/// que tem o pé no chão nunca dormiria.
pub(crate) fn acordar_grupos(sim: &mut Sim) {
    let p = &mut sim.particles;
    if !p.flags.iter().any(|f| f.contains(ParticleFlags::SLEEPING)) {
        return;
    }
    for g in &sim.constraints.shape {
        let mut any_awake = false;
        let mut any_sleep = false;
        for &k in &g.particles {
            let f = p.flags[k as usize];
            let presa = f.contains(ParticleFlags::FIXED)
                || (p.inv_mass[k as usize] <= 0.0 && !f.contains(ParticleFlags::KINEMATIC));
            if !p.is_alive(k) || presa {
                continue;
            }
            if p.flags[k as usize].contains(ParticleFlags::SLEEPING) {
                any_sleep = true;
            } else {
                any_awake = true;
            }
        }
        if any_awake && any_sleep {
            for &k in &g.particles {
                p.flags[k as usize].remove(ParticleFlags::SLEEPING);
            }
        }
    }
}

/// Agrega os registros de impacto e respingo do passo em eventos (um por célula de
/// `EVENT_CELL` e par de materiais, o mais forte), no máximo `MAX_EVENTS_PER_STEP` de cada.
pub(crate) fn aggregate_events(
    pos: &[Vec3],
    material: &[MaterialId],
    alive: impl Fn(usize) -> bool,
    recs: &[ImpactRec],
    threshold: f32,
    out: &mut Vec<SimEvent>,
) {
    type Key = (i32, i32, i32, u16, u16);
    let cell = |x: Vec3| {
        let c = (x / EVENT_CELL).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    };
    let mut impacts: BTreeMap<Key, (f32, Vec3)> = BTreeMap::new();
    let mut splashes: BTreeMap<Key, (f32, Vec3)> = BTreeMap::new();
    for (i, r) in recs.iter().enumerate() {
        if !alive(i) {
            continue;
        }
        let x = pos[i];
        let (cx, cy, cz) = cell(x);
        if r.impulse > threshold && r.other > 0 {
            let key = (cx, cy, cz, material[i].0, (r.other - 1) as u16);
            let e = impacts.entry(key).or_insert((0.0, x));
            if r.impulse > e.0 {
                *e = (r.impulse, x);
            }
        }
        if r.splash > SPLASH_SPEED && r.splash_material > 0 {
            let key = (cx, cy, cz, (r.splash_material - 1) as u16, 0);
            let e = splashes.entry(key).or_insert((0.0, x));
            if r.splash > e.0 {
                *e = (r.splash, x);
            }
        }
    }
    let mut imp: Vec<(Key, (f32, Vec3))> = impacts.into_iter().collect();
    if imp.len() > MAX_EVENTS_PER_STEP {
        imp.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(&b.0)));
        imp.truncate(MAX_EVENTS_PER_STEP);
        imp.sort_by_key(|a| a.0);
    }
    for (k, (impulse, x)) in imp {
        out.push(SimEvent::Impact {
            pos: x,
            impulse,
            material: MaterialId(k.3),
            other: MaterialId(k.4),
        });
    }
    let mut spl: Vec<(Key, (f32, Vec3))> = splashes.into_iter().collect();
    if spl.len() > MAX_EVENTS_PER_STEP {
        spl.sort_by(|a, b| b.1.0.total_cmp(&a.1.0).then(a.0.cmp(&b.0)));
        spl.truncate(MAX_EVENTS_PER_STEP);
        spl.sort_by_key(|a| a.0);
    }
    for (k, (speed, x)) in spl {
        out.push(SimEvent::Splash {
            pos: x,
            speed,
            material: MaterialId(k.3),
        });
    }
}

/// Remove partículas fora de `config.bounds` e as de `sairam` (crescente). Devolve quantas saíram.
pub(crate) fn enforce_bounds(sim: &mut Sim, sairam: &[u32]) -> usize {
    let fora = |i: u32| {
        let b = sim.config.bounds;
        b.is_some_and(|b| !b.contains(sim.particles.pos[i as usize]))
            || sairam.binary_search(&i).is_ok()
    };
    let out: Vec<u32> = sim.particles.alive().filter(|&i| fora(i)).collect();
    if !out.is_empty() {
        sim.despawn_particles(&out);
    }
    out.len()
}

/// Encerra o passo na CPU.
pub(crate) fn finish_step(sim: &mut Sim) {
    // alvos cinemáticos: chegam exatamente e param
    for (i, t) in std::mem::take(&mut sim.kinematic_targets) {
        if sim.particles.is_alive(i) {
            let k = i as usize;
            sim.particles.pos[k] = t;
            sim.particles.prev[k] = t;
            sim.particles.vel[k] = Vec3::ZERO;
            if let Some(r) = sim.particles.resto.get_mut(k) {
                *r = Vec3::ZERO;
            }
        }
    }
    apply_wake(sim);
    sim.force_fields
        .retain(|f| !matches!(f, ForceField::Blast { .. }));
    let (err, mx) = super::fluid::density_stats(&sim.cache.density, &sim.cache.kind);
    sim.cache.stats.density_error = err;
    sim.cache.stats.density_max = mx;
    super::voo::encerrar(sim, sim.config.dt, 1, &[]);
}
