//! Início do passo e predição: alvos cinemáticos, explosões, subpassos adaptativos, forças
//! aerodinâmicas, gravidade, empuxo de gás, vento e arrasto do ar.

use super::params::*;
use super::view::SlicePtr;
use super::{K_GAS, K_GRANULAR, K_KINEMATIC, K_LIQUID, K_RAPIDA, PAR_LIGHT, Sub, par_fill};
use crate::constraint::AeroFace;
use crate::particle::{ParticleFlags, Particles};
use crate::sim::{Dim, ForceField, Sim};
use glam::Vec3;

/// Hash inteiro (lowbias32); o mesmo no WGSL.
#[inline]
pub(crate) fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Ruído determinístico em [-1, 1]³ para a partícula `i` com a semente do passo.
#[inline]
pub(crate) fn noise3(i: u32, seed: u32) -> Vec3 {
    let u = |k: u32| -> f32 {
        let h = hash_u32(i.wrapping_mul(3).wrapping_add(k) ^ seed);
        (h >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
    };
    Vec3::new(u(0), u(1), u(2))
}

/// Semente de ruído de um passo.
#[inline]
pub(crate) fn step_seed(step_index: u64) -> u32 {
    hash_u32((step_index as u32).wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995)
}

/// Vento num ponto: vento global + campos `ForceField::Wind` que contêm o ponto (em ordem).
#[inline]
pub(crate) fn wind_at(global: Vec3, fields: &[ForceField], p: Vec3) -> Vec3 {
    let mut w = global;
    for f in fields {
        if let ForceField::Wind { region, velocity } = f
            && region.contains(p)
        {
            w += *velocity;
        }
    }
    w
}

/// Troca valores não finitos escritos por fora (script, importação) pelo último valor bom. Devolve
/// quantas partículas foram corrigidas.
fn sanear(sim: &mut Sim) -> u32 {
    let p = &mut sim.particles;
    let amb = sim.config.ambient_temperature;
    let mut n = 0;
    for i in 0..p.len() {
        if p.pos[i].is_finite()
            && p.vel[i].is_finite()
            && p.temperature[i].is_finite()
            && p.moisture[i].is_finite()
            || p.flags[i].contains(ParticleFlags::DEAD)
        {
            continue;
        }
        n += 1;
        if !p.pos[i].is_finite() {
            p.pos[i] = if p.prev[i].is_finite() {
                p.prev[i]
            } else {
                Vec3::ZERO
            };
        }
        if !p.vel[i].is_finite() {
            p.vel[i] = Vec3::ZERO;
        }
        if !p.temperature[i].is_finite() {
            p.temperature[i] = amb;
        }
        if !p.moisture[i].is_finite() {
            p.moisture[i] = 0.0;
        }
    }
    n
}

/// Início do passo: alvos cinemáticos viram velocidade e explosões somam velocidade radial
/// (acordando quem estiver dormindo no alcance).
pub(crate) fn begin_step(sim: &mut Sim) {
    let dt = sim.config.dt.max(1e-9);
    sim.cache.nan = sanear(sim);
    let p = &mut sim.particles;
    for (&i, &t) in &sim.kinematic_targets {
        let k = i as usize;
        if p.is_alive(i) {
            p.vel[k] = (t - p.pos[k]) / dt;
        }
    }
    for f in &sim.force_fields {
        if let ForceField::Blast {
            center,
            radius,
            strength,
        } = *f
        {
            if radius <= 0.0 {
                continue;
            }
            for k in 0..p.len() {
                let fl = p.flags[k];
                let d = p.pos[k] - center;
                if fl.contains(ParticleFlags::DEAD)
                    || fl.contains(ParticleFlags::FIXED)
                    || fl.contains(ParticleFlags::KINEMATIC)
                    || p.inv_mass[k] <= 0.0
                {
                    continue;
                }
                let dist = d.length();
                if dist >= radius {
                    continue;
                }
                let dir = if dist > 1e-6 { d / dist } else { Vec3::Y };
                let dv = dir * (strength * (1.0 - dist / radius));
                p.vel[k] += dv;
                if fl.contains(ParticleFlags::SLEEPING) && dv.length() > sim.config.wake_speed {
                    p.flags[k].remove(ParticleFlags::SLEEPING);
                }
            }
        }
    }
    if sim.config.dim == Dim::D2 {
        for v in &mut p.vel {
            v.z = 0.0;
        }
    }
}

/// Subpassos de que a partícula `i` precisa para não andar mais que [`CFL_FACTOR`] do raio em cada um.
#[inline]
pub(crate) fn subpassos_pedidos(p: &Particles, i: usize, vmax: f32, dt: f32) -> u32 {
    let v = p.vel[i].length().min(vmax);
    let r = if p.flags[i].contains(ParticleFlags::NO_SELF_COLLIDE) {
        p.radius[i].max(CFL_BODY_MIN_RADIUS)
    } else {
        p.radius[i]
    };
    let q = v / r.max(1e-6);
    ((if q.is_finite() { q } else { 0.0 }) * dt / CFL_FACTOR).ceil() as u32
}

/// Subpassos deste passo: (das partículas lentas, multiplicador das rápidas).
///
/// As lentas usam `config.substeps`, aumentados até `config.max_substeps` quando alguma andaria mais
/// que `CFL_FACTOR` do próprio raio num subpasso (as cinemáticas contam: um obstáculo rápido
/// atravessaria o que toca). As rápidas usam o maior pedido (`cache.pedido`).
pub(crate) fn choose_substeps(sim: &Sim) -> (u32, u32) {
    let base = sim.config.substeps.max(1);
    let cap = sim.config.max_substeps.max(base);
    let p = &sim.particles;
    let (w, kind) = (&sim.cache.w_cheio, &sim.cache.kind);
    let ha_rapidas = kind.iter().any(|k| k & K_RAPIDA != 0);
    let pedido = sim.cache.pedido;
    // subpassos que cada partícula pede: o maior das que não podem ser puladas e a contagem das soltas de
    // líquido e de grão, para deixar de fora só os respingos ([`CFL_OUTLIERS`]). Por partícula: a maior
    // velocidade de todas sobre o menor raio de todos levava toda cena com chuva ao teto
    let teto = cap as usize + 1;
    let (mut maior, mut soltas) = ([0u32; 2], [vec![0u32; teto + 1], vec![0u32; teto + 1]]);
    if sim.config.adaptive_substeps {
        for i in 0..p.len() {
            if w[i] <= 0.0 && kind[i] & K_KINEMATIC == 0 {
                continue;
            }
            let q = subpassos_pedidos(p, i, sim.config.max_velocity, sim.config.dt);
            // com ilhas rápidas, as cinemáticas acompanham as rápidas
            let rapida = kind[i] & K_RAPIDA != 0 || (ha_rapidas && kind[i] & K_KINEMATIC != 0);
            let c = rapida as usize;
            if sim.cache.presa[i] == 0 && kind[i] & (K_LIQUID | K_GRANULAR) != 0 {
                soltas[c][(q as usize).min(teto)] += 1;
            } else {
                maior[c] = maior[c].max(q);
            }
        }
    }
    let pede = |c: usize| {
        let total: u32 = soltas[c].iter().sum();
        let mut fora = (total as f32 * CFL_OUTLIERS) as u32;
        let mut n = 0;
        for (q, &k) in soltas[c].iter().enumerate().rev() {
            if k > fora {
                n = q as u32;
                break;
            }
            fora -= k;
        }
        n.max(maior[c])
    };
    let n = pede(0).clamp(base, cap);
    if !ha_rapidas {
        return (n, 1);
    }
    let nr = pede(1).min(cap).max(pedido).max(n);
    (n, nr.div_ceil(n))
}

/// Força aerodinâmica de uma face (arrasto normal + sustentação tangencial), N.
#[inline]
pub(crate) fn face_force(
    f: &AeroFace,
    pos: &[Vec3],
    vel: &[Vec3],
    alive: impl Fn(u32) -> bool,
    wind: impl Fn(Vec3) -> Vec3,
    air_density: f32,
) -> Vec3 {
    if !(alive(f.p[0]) && alive(f.p[1]) && alive(f.p[2])) || air_density <= 0.0 {
        return Vec3::ZERO;
    }
    let (a, b, c) = (f.p[0] as usize, f.p[1] as usize, f.p[2] as usize);
    let n = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
    let l = n.length();
    if l < 1e-12 {
        return Vec3::ZERO;
    }
    let nh = n / l;
    let area = 0.5 * l;
    let centroid = (pos[a] + pos[b] + pos[c]) * (1.0 / 3.0);
    let vf = (vel[a] + vel[b] + vel[c]) * (1.0 / 3.0);
    let rel = wind(centroid) - vf;
    let vn = rel.dot(nh);
    let normal = nh * (vn * vn.abs());
    let tang = (rel - nh * vn) * vn.abs();
    (normal * f.drag + tang * f.lift) * (0.5 * air_density * area)
}

/// Calcula as forças das faces e junta por partícula (ordem crescente de face).
pub(crate) fn aero_forces(sim: &mut Sim) {
    if sim.constraints.aero.is_empty() {
        return;
    }
    let p = &sim.particles;
    let gw = sim.config.wind;
    let fields = &sim.force_fields;
    let rho = sim.config.air_density;
    let faces = &sim.constraints.aero;
    let salas = &sim.cache.salas;
    par_fill(&mut sim.cache.face_force, PAR_LIGHT, |fi| {
        face_force(
            &faces[fi],
            &p.pos,
            &p.vel,
            |k| p.is_alive(k),
            |x| wind_at(gw, fields, x + salas.centro(faces[fi].p[0] as usize)),
            rho,
        )
    });
    let ff = &sim.cache.face_force;
    let off = &sim.cache.aero_offsets;
    let list = &sim.cache.aero_list;
    par_fill(&mut sim.cache.aero_force, PAR_LIGHT, |i| {
        let mut f = Vec3::ZERO;
        for &fi in &list[off[i] as usize..off[i + 1] as usize] {
            f += ff[fi as usize] * (1.0 / 3.0);
        }
        f
    });
}

/// Predição: integra forças externas e move as partículas dinâmicas (`prev` = posição antiga).
pub(crate) fn predict(sim: &mut Sim, sub: Sub) {
    let cfg = &sim.config;
    let is2d = cfg.dim == Dim::D2;
    let pz = cfg.plane_z;
    let seed = step_seed(sim.step_index);
    let has_aero = !sim.constraints.aero.is_empty();
    let mats = &sim.materials;
    let fields = &sim.force_fields;
    let cache = &sim.cache;
    let p = &mut sim.particles;
    let (pos, prev, vel) = (&mut p.pos, &mut p.prev, &mut p.vel);
    let (flags, inv_mass, radius) = (&p.flags, &p.inv_mass, &p.radius);
    let (temperature, material) = (&p.temperature, &p.material);
    let n = pos.len();
    let body = |(i, ((x, xp), v)): (usize, ((&mut Vec3, &mut Vec3), &mut Vec3))| {
        let fl = flags[i];
        if fl.contains(ParticleFlags::DEAD) {
            return;
        }
        *xp = *x;
        if fl.contains(ParticleFlags::KINEMATIC) {
            *x += *v * sub.h;
            if is2d {
                x.z = pz;
            }
            return;
        }
        let w = inv_mass[i];
        if w <= 0.0 || fl.contains(ParticleFlags::FIXED) || fl.contains(ParticleFlags::SLEEPING) {
            *v = Vec3::ZERO;
            return;
        }
        // fora deste subpasso: obstáculo parado (`prev` = posição)
        if !sub.ativa(cache.kind[i]) {
            return;
        }
        let h = sub.de(cache.kind[i]);
        let mut nv = *v;
        let aero = if has_aero {
            cache.aero_force[i] * w
        } else {
            Vec3::ZERO
        };
        let wind = wind_at(cfg.wind, fields, *x + cache.salas.centro(i));
        if cache.kind[i] & K_GAS != 0 {
            let t_k = (temperature[i] + 273.15).max(1.0);
            let ta_k = (cfg.ambient_temperature + 273.15).max(1.0);
            let rho_g = mats.get(material[i]).density.max(1e-3) * ta_k / t_k;
            let ratio = if cfg.air_density > 0.0 {
                (cfg.air_density / rho_g).clamp(0.0, GAS_BUOYANCY_MAX)
            } else {
                0.0
            };
            let mut turb = noise3(i as u32, seed) * GAS_TURBULENCE;
            if is2d {
                turb.z = 0.0;
            }
            let a = cfg.gravity * (1.0 - ratio) + turb + aero;
            nv += a * h;
            nv = wind + (nv - wind) / (1.0 + GAS_DRAG * h);
        } else {
            nv += (cfg.gravity + aero) * h;
            // arrasto de esfera (partículas com faces aerodinâmicas usam só as faces)
            let has_faces = has_aero && cache.aero_offsets[i + 1] > cache.aero_offsets[i];
            if cfg.air_density > 0.0 && !has_faces {
                let r = radius[i];
                let k = 0.5 * cfg.air_density * AIR_DRAG_CD * std::f32::consts::PI * r * r * w;
                let rel = wind - nv;
                nv = wind - rel / (1.0 + k * rel.length() * h);
            }
        }
        let s = nv.length();
        if s > cfg.max_velocity {
            nv *= cfg.max_velocity / s;
        }
        if is2d {
            nv.z = 0.0;
        }
        *v = nv;
        *x += nv * h;
        if is2d {
            x.z = pz;
        }
    };
    let (x, xp, v) = (SlicePtr::new(pos), SlicePtr::new(prev), SlicePtr::new(vel));
    // o primeiro subpasso põe `prev` e a velocidade de quem está parado no lugar
    let ids = cache.acordadas.as_deref().filter(|_| sub.t > 0.0);
    super::por_lista(ids, n, PAR_LIGHT, |i| {
        // SAFETY: cada índice uma vez.
        unsafe { body((i, ((x.get(i), xp.get(i)), v.get(i)))) }
    });
}
