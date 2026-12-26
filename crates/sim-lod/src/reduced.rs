//! Nível reduzido: partículas vizinhas do mesmo material fundidas em partículas maiores
//! (conservando massa, momento e energia térmica + cinética), simuladas num `Sim` próprio da
//! região que avança uma vez a cada `k` passos do mundo com `dt × k`. A volta ao ativo divide
//! cada partícula fundida de novo no número original de partículas.

use crate::aggregate::constrained_mask;
use crate::region::RegionCoord;
use crate::summary::PreservedSet;
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, Dim, MaterialId, ParticleDesc, ParticleFlags, Phase, Sim, SimConfig, Vec3};
use std::collections::BTreeMap;

/// Quantas partículas originais uma partícula reduzida representa.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MergeInfo {
    /// Partículas originais.
    pub count: u32,
    /// Raio original, m.
    pub radius: f32,
}

/// Região no nível reduzido.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReducedRegion {
    /// Coordenada.
    pub coord: RegionCoord,
    /// Simulação própria (dt = dt do mundo × `every`).
    pub sim: Sim,
    /// Avança a cada quantos passos do mundo.
    pub every: u32,
    /// Passos do mundo desde o último avanço.
    pub counter: u32,
    /// Partículas fundidas (índice no `sim` → info).
    pub merged: BTreeMap<u32, MergeInfo>,
    /// População sem corpo enquanto a região não está agregada.
    pub pending_population: BTreeMap<String, crate::summary::PopulationGroup>,
}

/// Configuração do `Sim` reduzido a partir da do mundo.
pub fn reduced_config(world: &SimConfig, every: u32, coord: RegionCoord) -> SimConfig {
    let mut c = world.clone();
    c.dt = world.dt * every.max(1) as f32;
    c.seed = world
        .seed
        .wrapping_add((coord.x as i64 as u64).wrapping_mul(0x9E37_79B9))
        .wrapping_add((coord.z as i64 as u64).wrapping_mul(0x85EB_CA6B))
        .wrapping_add((coord.y as i64 as u64).wrapping_mul(0xC2B2_AE35));
    c
}

/// `Sim` vazio com a mesma física do mundo (materiais, colisores, campos).
pub fn empty_like(world: &Sim, config: SimConfig) -> Sim {
    let mut s = Sim::new(config);
    s.materials = world.materials.clone();
    s.colliders = world.colliders.clone();
    s.force_fields = world.force_fields.clone();
    s.time = world.time;
    s
}

/// Pontos de uma rede regular dentro de uma esfera (ou disco em 2D) de raio `big`, espaçados
/// `2 × small`, os `n` mais próximos do centro, em ordem determinística.
pub fn split_offsets(n: u32, small: f32, big: f32, two_d: bool) -> Vec<Vec3> {
    if n <= 1 {
        return vec![Vec3::ZERO; n as usize];
    }
    let d = 2.0 * small.max(1e-5);
    let mut k = ((big / d).ceil() as i32).max(1);
    loop {
        let mut pts: Vec<(f32, i32, i32, i32)> = Vec::new();
        for ix in -k..=k {
            for iy in -k..=k {
                let zr = if two_d { 0..=0 } else { -k..=k };
                for iz in zr {
                    let p = Vec3::new(ix as f32, iy as f32, iz as f32) * d;
                    pts.push((p.length(), ix, iy, iz));
                }
            }
        }
        if pts.len() >= n as usize {
            pts.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(a.1.cmp(&b.1))
                    .then(a.2.cmp(&b.2))
                    .then(a.3.cmp(&b.3))
            });
            // rede centrada no centro de massa: desloca para média zero
            let chosen: Vec<Vec3> = pts[..n as usize]
                .iter()
                .map(|t| Vec3::new(t.1 as f32, t.2 as f32, t.3 as f32) * d)
                .collect();
            let mean = chosen.iter().copied().sum::<Vec3>() / n as f32;
            return chosen.into_iter().map(|p| p - mean).collect();
        }
        k += 1;
    }
}

impl ReducedRegion {
    /// Monta a região reduzida a partir de partículas capturadas do mundo. Partículas soltas
    /// do mesmo material e fase dentro da mesma célula (`2 × raio × merge_factor`) viram uma
    /// só; corpos, partículas fixas, importantes e com restrições vão iguais.
    pub fn from_captured(
        coord: RegionCoord,
        world: &Sim,
        captured: &PreservedSet,
        registry: &MaterialRegistry,
        every: u32,
        merge_factor: f32,
    ) -> Self {
        let cfg = reduced_config(&world.config, every, coord);
        let mut sim = empty_like(world, cfg);
        let two_d = sim.config.dim == Dim::D2;
        // separa o que funde do que vai igual
        let mut keep = PreservedSet {
            palette: captured.palette.clone(),
            ..PreservedSet::default()
        };
        let mut constrained = vec![false; captured.particles.len()];
        {
            let c = &captured.constraints;
            let mut mark = |i: u32| {
                if (i as usize) < constrained.len() {
                    constrained[i as usize] = true;
                }
            };
            for d in &c.distance {
                mark(d.a);
                mark(d.b);
            }
            for v in &c.volume {
                v.p.iter().for_each(|&i| mark(i));
            }
            for g in &c.shape {
                g.particles.iter().for_each(|&i| mark(i));
            }
            for m in &c.muscle {
                mark(m.a);
                mark(m.b);
            }
            for a in &c.angle {
                mark(a.a);
                mark(a.b);
                mark(a.c);
            }
            for p in &c.pins {
                mark(p.particle);
            }
        }
        let mut keep_map = vec![u32::MAX; captured.particles.len()];
        let mut groups: BTreeMap<(u16, u8, bool, i32, i32, i32), Vec<usize>> = BTreeMap::new();
        for (k, sp) in captured.particles.iter().enumerate() {
            let mergeable = sp.inv_mass > 0.0
                && !sp.body.is_some()
                && !constrained[k]
                && !sp.flags.contains(ParticleFlags::IMPORTANT)
                && !sp.flags.contains(ParticleFlags::FIXED)
                && !sp.flags.contains(ParticleFlags::KINEMATIC);
            if mergeable {
                let cell = (2.0 * sp.radius * merge_factor.max(1.0)).max(1e-4);
                let c = |v: f32| (v / cell).floor() as i32;
                let key = (
                    sp.material,
                    sp.phase as u8,
                    sp.flags.contains(ParticleFlags::BURNING),
                    c(sp.pos.x),
                    c(sp.pos.y),
                    if two_d { 0 } else { c(sp.pos.z) },
                );
                groups.entry(key).or_default().push(k);
            } else {
                keep_map[k] = keep.particles.len() as u32;
                keep.particles.push(sp.clone());
            }
        }
        // restrições das que vão iguais (todas as participantes estão em `keep`)
        let m = |i: u32| -> u32 {
            if i == sim_core::NONE_INDEX {
                i
            } else {
                keep_map.get(i as usize).copied().unwrap_or(u32::MAX)
            }
        };
        let c = &captured.constraints;
        keep.constraints.distance = c
            .distance
            .iter()
            .map(|d| sim_core::DistanceConstraint {
                a: m(d.a),
                b: m(d.b),
                ..*d
            })
            .collect();
        keep.constraints.volume = c
            .volume
            .iter()
            .map(|v| sim_core::VolumeConstraint {
                p: [m(v.p[0]), m(v.p[1]), m(v.p[2]), m(v.p[3])],
                ..*v
            })
            .collect();
        keep.constraints.shape = c
            .shape
            .iter()
            .map(|g| {
                let mut ng = g.clone();
                ng.particles = g.particles.iter().map(|&i| m(i)).collect();
                ng
            })
            .collect();
        keep.constraints.muscle = c
            .muscle
            .iter()
            .map(|x| sim_core::MuscleConstraint {
                a: m(x.a),
                b: m(x.b),
                ..*x
            })
            .collect();
        keep.constraints.angle = c
            .angle
            .iter()
            .map(|x| sim_core::AngleConstraint {
                a: m(x.a),
                b: m(x.b),
                c: m(x.c),
                ..*x
            })
            .collect();
        keep.constraints.pins = c
            .pins
            .iter()
            .map(|x| sim_core::PinConstraint {
                particle: m(x.particle),
                ..*x
            })
            .collect();
        keep.restore(&mut sim, registry);
        // fusões
        let ids: Vec<MaterialId> = captured
            .palette
            .iter()
            .map(|e| registry.id(&e.name))
            .collect();
        let mut merged = BTreeMap::new();
        for ((pal, _, burning, ..), members) in groups {
            let mid = ids
                .get(pal as usize)
                .copied()
                .unwrap_or(MaterialId::UNKNOWN);
            let c = captured
                .palette
                .get(pal as usize)
                .map(|e| e.specific_heat as f64)
                .unwrap_or(1000.0)
                .max(1.0);
            let mut mass = 0.0f64;
            let mut mx = [0.0f64; 3];
            let mut mv = [0.0f64; 3];
            let mut e_th = 0.0f64;
            let mut ke = 0.0f64;
            let mut water = 0.0f64;
            let mut fuel = 0.0f64;
            let mut dmg = 0.0f64;
            let mut r3 = 0.0f64;
            let mut rsum = 0.0f64;
            for &k in &members {
                let sp = &captured.particles[k];
                let mm = 1.0 / sp.inv_mass as f64;
                mass += mm;
                for a in 0..3 {
                    mx[a] += mm * sp.pos[a] as f64;
                    mv[a] += mm * sp.vel[a] as f64;
                }
                e_th += mm * c * sp.temperature as f64;
                ke += 0.5 * mm * sp.vel.length_squared() as f64;
                water += mm * sp.moisture as f64;
                fuel += sp.fuel as f64;
                dmg += mm * sp.damage as f64;
                r3 += (sp.radius as f64).powi(3);
                rsum += sp.radius as f64;
            }
            let pos = Vec3::new(
                (mx[0] / mass) as f32,
                (mx[1] / mass) as f32,
                (mx[2] / mass) as f32,
            );
            let vel = Vec3::new(
                (mv[0] / mass) as f32,
                (mv[1] / mass) as f32,
                (mv[2] / mass) as f32,
            );
            let ke_bulk = 0.5 * mass * (vel.length_squared() as f64);
            // energia cinética interna (movimento relativo) vira calor
            let t = ((e_th + (ke - ke_bulk).max(0.0)) / (mass * c)) as f32;
            let first = &captured.particles[members[0]];
            let mut flags = ParticleFlags::NONE;
            if burning {
                flags.insert(ParticleFlags::BURNING);
            }
            let idx = sim.spawn_particle(ParticleDesc {
                pos,
                vel,
                mass: mass as f32,
                radius: r3.cbrt() as f32,
                material: mid,
                temperature: t,
                moisture: (water / mass) as f32,
                fuel: fuel as f32,
                phase: first.phase,
                body: BodyId::NONE,
                flags,
            });
            sim.particles.damage[idx as usize] = (dmg / mass) as f32;
            if members.len() > 1 {
                merged.insert(
                    idx,
                    MergeInfo {
                        count: members.len() as u32,
                        radius: (rsum / members.len() as f64) as f32,
                    },
                );
            }
        }
        Self {
            coord,
            sim,
            every: every.max(1),
            counter: 0,
            merged,
            pending_population: BTreeMap::new(),
        }
    }

    /// Região reduzida vazia (para desagregar um resumo direto no reduzido).
    pub fn empty(coord: RegionCoord, world: &Sim, every: u32) -> Self {
        let cfg = reduced_config(&world.config, every, coord);
        Self {
            coord,
            sim: empty_like(world, cfg),
            every: every.max(1),
            counter: 0,
            merged: BTreeMap::new(),
            pending_population: BTreeMap::new(),
        }
    }

    /// Conta um passo do mundo; avança o `Sim` reduzido quando completa `every` passos.
    /// Devolve se avançou.
    pub fn tick(&mut self) -> bool {
        self.counter += 1;
        if self.counter >= self.every {
            self.counter = 0;
            self.sim.step();
            // partículas fundidas que morreram (limites do mundo) saem do mapa
            let p = &self.sim.particles;
            self.merged.retain(|&i, _| p.is_alive(i));
            true
        } else {
            false
        }
    }

    /// Partículas representadas (fundidas contam pelo número original).
    pub fn represented_count(&self) -> u64 {
        self.sim
            .particles
            .alive()
            .map(|i| self.merged.get(&i).map(|m| m.count as u64).unwrap_or(1))
            .sum()
    }

    /// Divide as partículas fundidas no próprio `Sim` reduzido (cada uma volta a `count`
    /// partículas do raio original, com a mesma velocidade, temperatura e umidade, massa e
    /// combustível divididos igualmente).
    pub fn split_in_place(&mut self) {
        let merged = std::mem::take(&mut self.merged);
        let two_d = self.sim.config.dim == Dim::D2;
        let mut spawns: Vec<ParticleDesc> = Vec::new();
        let mut damages: Vec<f32> = Vec::new();
        let mut kill: Vec<u32> = Vec::new();
        for (&i, info) in &merged {
            if !self.sim.particles.is_alive(i) || info.count <= 1 {
                continue;
            }
            let k = i as usize;
            let p = &self.sim.particles;
            let mass = 1.0 / p.inv_mass[k].max(1e-12);
            let n = info.count;
            let offs = split_offsets(n, info.radius, p.radius[k], two_d);
            for o in offs {
                spawns.push(ParticleDesc {
                    pos: p.pos[k] + o,
                    vel: p.vel[k],
                    mass: mass / n as f32,
                    radius: info.radius,
                    material: p.material[k],
                    temperature: p.temperature[k],
                    moisture: p.moisture[k],
                    fuel: p.fuel[k] / n as f32,
                    phase: p.phase[k],
                    body: BodyId::NONE,
                    flags: p.flags[k],
                });
                damages.push(p.damage[k]);
            }
            kill.push(i);
        }
        self.sim.despawn_particles(&kill);
        for (d, dmg) in spawns.into_iter().zip(damages) {
            let idx = self.sim.spawn_particle(d);
            self.sim.particles.damage[idx as usize] = dmg;
        }
    }

    /// Divide as fundidas e captura todas as partículas (com restrições) para levar ao mundo.
    pub fn into_captured(mut self, registry: &MaterialRegistry) -> (PreservedSet, Self) {
        self.split_in_place();
        let ids: Vec<u32> = self.sim.particles.alive().collect();
        let set = PreservedSet::capture(&self.sim, registry, &ids);
        (set, self)
    }

    /// Marca partículas recém-criadas por desagregação com raio escalado como fundidas
    /// (`count = escala³`, arredondado: a massa de uma partícula é a de uma esfera também em
    /// 2D, então cada uma reduzida carrega a massa de `escala³` originais).
    pub fn mark_scaled(&mut self, loose: &[(MaterialId, u32, f32)], scale: f32) {
        let n = (scale * scale * scale).round() as u32;
        if n <= 1 {
            return;
        }
        for &(_, idx, base) in loose {
            self.merged.insert(
                idx,
                MergeInfo {
                    count: n,
                    radius: base,
                },
            );
        }
    }
}

/// Partículas do `Sim` que podem ser absorvidas por outra região sem quebrar nada: soltas,
/// móveis, sem corpo, sem restrições e sem marcadores de identidade.
pub fn loose_mask(sim: &Sim) -> Vec<bool> {
    let constrained = constrained_mask(sim);
    let p = &sim.particles;
    (0..p.len())
        .map(|k| {
            let f = p.flags[k];
            !f.contains(ParticleFlags::DEAD)
                && p.inv_mass[k] > 0.0
                && !p.body[k].is_some()
                && !constrained[k]
                && !f.contains(ParticleFlags::IMPORTANT)
                && !f.contains(ParticleFlags::FIXED)
                && !f.contains(ParticleFlags::KINEMATIC)
                && p.phase[k] != Phase::Gas
        })
        .collect()
}
