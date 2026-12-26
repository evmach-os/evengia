//! Nível reduzido: partículas vizinhas do mesmo material fundidas em partículas maiores
//! (conservando massa, momento e energia térmica + cinética), simuladas num `Sim` próprio da
//! região que avança uma vez a cada `k` passos do mundo com `dt × k`. A volta ao ativo divide
//! cada partícula fundida de novo no número original de partículas.

use crate::aggregate::constrained_mask;
use crate::region::RegionCoord;
use crate::separar::assentar;
use crate::summary::PreservedSet;
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{
    Aabb, BodyId, Dim, MaterialId, ParticleDesc, ParticleFlags, Phase, Sim, SimConfig, Vec3,
};
use std::collections::{BTreeMap, BTreeSet};

/// Quantas partículas originais uma partícula reduzida representa.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MergeInfo {
    /// Partículas originais.
    pub count: u32,
    /// Raio original, m.
    pub radius: f32,
}

/// Onde estavam as partículas de uma fundida: ela volta com o arranjo delas, e não com uma rede qualquer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Originais {
    /// De onde a fundida partiu: o centro de massa delas ou, se não cabia ali, onde se encaixou.
    pub centro: Vec3,
    /// Todas paradas.
    pub paradas: bool,
    /// Raio de uma esfera com o volume de todas.
    pub raio: f32,
    /// Cada uma.
    pub cada: Vec<Original>,
}

/// Uma partícula antes da fusão.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Original {
    /// Posição.
    pub pos: Vec3,
    /// Raio, m.
    pub raio: f32,
    /// Fração da massa do conjunto.
    pub parte: f32,
    /// Dormia.
    pub dormia: bool,
}

/// Classe de tamanho de uma partícula: só se fundem as de raio parecido (menos de 20% de diferença).
fn classe_de_raio(r: f32) -> i32 {
    (r.max(1e-6).log2() * 4.0).round() as i32
}

/// Abaixo desta velocidade (m/s) uma partícula solta conta como parada.
const PARADA_MS: f32 = 0.5;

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
    /// As originais de cada fundida (as que vieram de um resumo não têm). Quem salva a região as grava à parte.
    #[serde(skip)]
    pub originais: BTreeMap<u32, Originais>,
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

/// `Sim` vazio com a mesma física do mundo (materiais, colisores, campos), sempre na CPU: sem motor imposto, o
/// primeiro passo mediria os dois pelo relógio, e o resultado não seria sempre o mesmo.
pub fn empty_like(world: &Sim, config: SimConfig) -> Sim {
    let mut s = Sim::new(config);
    s.definir_motor(sim_core::Motor::Cpu);
    s.materials = world.materials.clone();
    s.colliders = world.colliders.clone();
    s.force_fields = world.force_fields.clone();
    s.time = world.time;
    s
}

/// Pontos de uma rede regular dentro de uma esfera (ou disco em 2D) de raio `big`, espaçados
/// `2 × small`, os `n` mais próximos do centro, em ordem determinística. O centro é um ponto da rede ou o
/// meio de um cubo dela, o que juntar mais: oito formam um cubo, e não uma cruz que invade as vizinhas.
pub fn split_offsets(n: u32, small: f32, big: f32, two_d: bool) -> Vec<Vec3> {
    if n <= 1 {
        return vec![Vec3::ZERO; n as usize];
    }
    let d = 2.0 * small.max(1e-5);
    let k = ((big / d).ceil() as i32)
        .max(1)
        .max((n as f32).cbrt().ceil() as i32);
    let k = if two_d {
        k.max((n as f32).sqrt().ceil() as i32)
    } else {
        k
    };
    let rede = |meio: f32| -> (f32, Vec<Vec3>) {
        let mut pts: Vec<(f32, Vec3)> = Vec::new();
        for ix in -k..=k {
            for iy in -k..=k {
                let zr = if two_d { 0..=0 } else { -k..=k };
                for iz in zr {
                    let z = if two_d { 0.0 } else { iz as f32 + meio };
                    let p = Vec3::new(ix as f32 + meio, iy as f32 + meio, z) * d;
                    pts.push((p.length(), p));
                }
            }
        }
        // ordenação estável: no empate, a ordem da varredura
        pts.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mean = pts[..n as usize].iter().map(|t| t.1).sum::<Vec3>() / n as f32;
        // rede centrada no centro de massa
        let v: Vec<Vec3> = pts[..n as usize].iter().map(|t| t.1 - mean).collect();
        (v.iter().map(|p| p.length_squared()).sum(), v)
    };
    let (ponto, cubo) = (rede(0.0), rede(0.5));
    if cubo.0 < ponto.0 * 0.999 {
        cubo.1
    } else {
        ponto.1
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
        type Chave = (u16, u8, bool, i32, [i32; 3]);
        let mut groups: BTreeMap<Chave, Vec<usize>> = BTreeMap::new();
        // o lado da célula é o mesmo para a classe inteira: com um por raio, o mesmo índice seriam lugares
        // diferentes
        let mut maior: BTreeMap<i32, f32> = BTreeMap::new();
        for sp in &captured.particles {
            let r = maior.entry(classe_de_raio(sp.radius)).or_default();
            *r = r.max(sp.radius);
        }
        for (k, sp) in captured.particles.iter().enumerate() {
            let mergeable = sp.inv_mass > 0.0
                && !sp.body.is_some()
                && !constrained[k]
                && !sp.flags.contains(ParticleFlags::IMPORTANT)
                && !sp.flags.contains(ParticleFlags::FIXED)
                && !sp.flags.contains(ParticleFlags::KINEMATIC);
            if mergeable {
                let classe = classe_de_raio(sp.radius);
                let cell = (2.0 * maior[&classe] * merge_factor.max(1.0)).max(1e-4);
                let c = |v: f32| (v / cell).floor() as i32;
                let key = (
                    sp.material,
                    sp.phase as u8,
                    sp.flags.contains(ParticleFlags::BURNING),
                    classe,
                    [
                        c(sp.pos.x),
                        c(sp.pos.y),
                        if two_d { 0 } else { c(sp.pos.z) },
                    ],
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
        // velocidade média num trecho de 4 células de lado: a água presa num recipiente se mexe sem ir a lugar
        // nenhum, e a que escoa devagar vai
        let trecho = |c: &Chave| (c.0, c.3, c.4.map(|v| v.div_euclid(4)));
        let mut correntes: BTreeMap<_, (Vec3, f32)> = BTreeMap::new();
        for (chave, members) in &groups {
            let e = correntes.entry(trecho(chave)).or_default();
            for &k in members {
                let sp = &captured.particles[k];
                e.0 += sp.vel / sp.inv_mass;
                e.1 += 1.0 / sp.inv_mass;
            }
        }
        let mut merged = BTreeMap::new();
        let mut originais = BTreeMap::new();
        let mut dormindo = Vec::new();
        for (chave, members) in groups {
            let (pal, _, burning, ..) = chave;
            let (soma, m) = correntes[&trecho(&chave)];
            let escoa = (soma / m).length() > sim.config.limiar_sono;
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
            // o que está parado dorme: fundidas ao mesmo tempo, as grandes não cabem umas nas outras tão bem
            // quanto as pequenas e se ajeitariam com jatos. Uma gota sem apoio acorda no primeiro passo
            let calma = sim_core::sono::CORRE * sim.config.limiar_sono;
            let dormem = sim.config.sono
                && !burning
                && members.iter().all(|&k| {
                    let sp = &captured.particles[k];
                    sp.flags.contains(ParticleFlags::SLEEPING)
                        || (!escoa && sp.vel.length() < calma)
                });
            if dormem {
                flags.insert(ParticleFlags::SLEEPING);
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
            if dormem {
                dormindo.push(idx);
            }
            // a que só dorme por estar longe também precisa lembrar que estava acordada
            let dorme = |k: &usize| {
                let f = captured.particles[*k].flags;
                f.contains(ParticleFlags::SLEEPING)
            };
            if members.len() > 1 || (dormem && !dorme(&members[0])) {
                let delas = members.iter().map(|&k| &captured.particles[k]);
                originais.insert(
                    idx,
                    Originais {
                        centro: pos,
                        paradas: delas.clone().all(|sp| sp.vel.length() < PARADA_MS),
                        raio: r3.cbrt() as f32,
                        cada: (delas.zip(&members))
                            .map(|(sp, k)| Original {
                                pos: sp.pos,
                                raio: sp.radius,
                                parte: (1.0 / f64::from(sp.inv_mass) / mass) as f32,
                                dormia: dorme(k),
                            })
                            .collect(),
                    },
                );
                merged.insert(
                    idx,
                    MergeInfo {
                        count: members.len() as u32,
                        radius: (rsum / members.len() as f64) as f32,
                    },
                );
            }
        }
        sim.continuar_dormindo(&dormindo);
        // as fundidas acordadas nascem umas dentro das outras; o lugar em que se encaixam é o de partida delas
        let acordadas: Vec<u32> = (originais.keys().copied())
            .filter(|&i| !sim.dormindo(i) && sim.particles.phase[i as usize] == Phase::Liquid)
            .collect();
        let todas: Vec<u32> = sim.particles.alive().collect();
        let maior =
            (acordadas.iter()).fold(0.0f32, |m, &i| m.max(sim.particles.radius[i as usize]));
        assentar(&mut sim, &acordadas, &todas, maior);
        for i in acordadas {
            let x = sim.particles.pos[i as usize];
            sim.particles.prev[i as usize] = x;
            if let Some(o) = originais.get_mut(&i) {
                o.centro = x;
            }
        }
        Self {
            coord,
            sim,
            every: every.max(1),
            counter: 0,
            merged,
            originais,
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
            originais: BTreeMap::new(),
            pending_population: BTreeMap::new(),
        }
    }

    /// Conta um passo do mundo; avança o `Sim` reduzido quando completa `every` passos.
    /// Devolve se avançou.
    pub fn tick(&mut self) -> bool {
        self.counter += 1;
        if self.counter >= self.every {
            self.avancar(&[]);
            true
        } else {
            false
        }
    }

    /// Avança o `Sim` reduzido um passo dele. `vizinhas` ([`Self::perto_de`]) correm junto, para a água da divisa
    /// ter o apoio e o empurrão da região ao lado, e saem no fim: quem vale é a de lá. Têm de ser livres: paradas
    /// ou de velocidade imposta, freiam o rio que corre ao longo da divisa.
    pub fn avancar(&mut self, vizinhas: &[ParticleDesc]) {
        self.counter = 0;
        let postas: Vec<u32> = (vizinhas.iter())
            .map(|v| self.sim.spawn_particle(*v))
            .collect();
        self.sim.step();
        self.sim.despawn_particles(&postas);
        // partículas fundidas que morreram (limites do mundo) saem do mapa
        let p = &self.sim.particles;
        self.merged.retain(|&i, _| p.is_alive(i));
        self.originais.retain(|i, _| self.merged.contains_key(i));
    }

    /// Cópias do líquido desta região que está junto de `caixa`.
    pub fn perto_de(&self, caixa: &Aabb) -> Vec<ParticleDesc> {
        let p = &self.sim.particles;
        (p.alive())
            .filter(|&i| {
                let k = i as usize;
                p.phase[k] == Phase::Liquid && ao_alcance(caixa, p.pos[k], p.radius[k])
            })
            .map(|i| copia(&self.sim, i))
            .collect()
    }

    /// Passa as partículas soltas `ids` para `para`, com o que cada fundida guarda.
    pub fn passar(&mut self, ids: &[u32], para: &mut Self, registry: &MaterialRegistry) {
        let novas =
            PreservedSet::capture(&self.sim, registry, ids).restore(&mut para.sim, registry);
        for (velha, nova) in ids.iter().zip(novas) {
            para.merged.remove(&nova);
            para.originais.remove(&nova);
            if let Some(m) = self.merged.remove(velha) {
                para.merged.insert(nova, m);
            }
            if let Some(o) = self.originais.remove(velha) {
                para.originais.insert(nova, o);
            }
        }
        self.sim.despawn_particles(ids);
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
    /// combustível divididos igualmente). Devolve as que voltaram exatamente a onde estavam.
    pub fn split_in_place(&mut self) -> BTreeSet<u32> {
        let merged = std::mem::take(&mut self.merged);
        self.dividir(&merged).1
    }

    /// A fundida `i` está onde nasceu, e as originais dela voltam a onde estavam.
    fn no_lugar(&self, i: u32) -> bool {
        let (p, k) = (&self.sim.particles, i as usize);
        // a grande assenta um pouco diferente das pequenas: isso não é ter andado
        self.originais.get(&i).is_some_and(|o| {
            o.paradas && p.vel[k].length() < PARADA_MS && p.pos[k].distance(o.centro) < p.radius[k]
        })
    }

    /// Tira da região o que entra no mundo já, sem conta nenhuma: corpos, gases e os grãos que não saíram do
    /// lugar. Fica o que precisa de [`crate::Volta`].
    pub fn tirar_prontas(&mut self, registry: &MaterialRegistry) -> PreservedSet {
        let fase = |r: &Self, i: u32| r.sim.particles.phase[i as usize];
        let vao: BTreeMap<u32, MergeInfo> = (self.merged.iter())
            .filter(|&(&i, _)| match fase(self, i) {
                Phase::Gas => true,
                Phase::Solid => self.no_lugar(i),
                Phase::Liquid => false,
            })
            .map(|(i, m)| (*i, *m))
            .collect();
        self.merged.retain(|i, _| !vao.contains_key(i));
        let no_lugar = self.dividir(&vao).1;
        let soltas = loose_mask(&self.sim);
        let ids: Vec<u32> = (self.sim.particles.alive())
            .filter(|&i| {
                !soltas[i as usize]
                    || (fase(self, i) == Phase::Solid
                        && (no_lugar.contains(&i)
                            || (self.sim.dormindo(i) && !self.merged.contains_key(&i))))
            })
            .collect();
        let set = PreservedSet::capture(&self.sim, registry, &ids);
        self.sim.despawn_particles(&ids);
        set
    }

    /// Tira da região as partículas soltas `ids`, as fundidas já redivididas, para entrarem no `Sim` do mundo.
    pub fn soltar(&mut self, ids: &[u32], registry: &MaterialRegistry) -> PreservedSet {
        let fundidas: BTreeMap<u32, MergeInfo> = (ids.iter())
            .filter_map(|i| Some((*i, self.merged.remove(i)?)))
            .collect();
        let mut vao: Vec<u32> = (ids.iter().copied())
            .filter(|i| fundidas.get(i).is_none_or(|m| m.count <= 1))
            .collect();
        vao.extend(self.dividir(&fundidas).0);
        vao.sort_unstable();
        let set = PreservedSet::capture(&self.sim, registry, &vao);
        self.sim.despawn_particles(&vao);
        set
    }

    /// Redivide as fundidas `merged`: todas as que saíram delas e, dessas, as que voltaram a onde estavam.
    fn dividir(&mut self, merged: &BTreeMap<u32, MergeInfo>) -> (Vec<u32>, BTreeSet<u32>) {
        let mut no_lugar = Vec::new();
        let two_d = self.sim.config.dim == Dim::D2;
        let mut spawns: Vec<ParticleDesc> = Vec::new();
        let mut damages: Vec<f32> = Vec::new();
        let mut kill: Vec<u32> = Vec::new();
        for (&i, info) in merged {
            if !self.sim.particles.is_alive(i) || info.count <= 1 {
                continue;
            }
            let k = i as usize;
            let p = &self.sim.particles;
            let mass = 1.0 / p.inv_mass[k].max(1e-12);
            let n = info.count;
            let x = p.pos[k];
            let (volta, cada) = match self.originais.get(&i) {
                Some(o) => {
                    let volta = self.no_lugar(i);
                    let desvio = if volta { Vec3::ZERO } else { x - o.centro };
                    // a gota que evaporou longe volta menor
                    let encolheu = p.radius[k] / o.raio.max(1e-6);
                    let mut cada = o.cada.clone();
                    for q in &mut cada {
                        q.pos += desvio;
                        q.raio *= encolheu;
                    }
                    (volta, cada)
                }
                None => {
                    let rede = split_offsets(n, info.radius, p.radius[k], two_d);
                    let cada = rede.into_iter().map(|d| Original {
                        pos: x + d,
                        raio: info.radius,
                        parte: 1.0 / n as f32,
                        dormia: false,
                    });
                    (false, cada.collect())
                }
            };
            for q in cada {
                no_lugar.push(volta);
                let mut flags = p.flags[k];
                if !(volta && q.dormia) {
                    flags.remove(ParticleFlags::SLEEPING);
                }
                spawns.push(ParticleDesc {
                    pos: q.pos,
                    vel: p.vel[k],
                    mass: mass * q.parte,
                    radius: q.raio,
                    material: p.material[k],
                    temperature: p.temperature[k],
                    moisture: p.moisture[k],
                    fuel: p.fuel[k] * q.parte,
                    phase: p.phase[k],
                    body: BodyId::NONE,
                    flags,
                });
                damages.push(p.damage[k]);
            }
            kill.push(i);
        }
        self.sim.despawn_particles(&kill);
        self.originais.retain(|i, _| !merged.contains_key(i));
        let (mut novas, mut voltaram) = (Vec::new(), BTreeSet::new());
        for ((d, dmg), volta) in spawns.into_iter().zip(damages).zip(no_lugar) {
            let idx = self.sim.spawn_particle(d);
            self.sim.particles.damage[idx as usize] = dmg;
            novas.push(idx);
            if volta {
                voltaram.insert(idx);
            }
        }
        (novas, voltaram)
    }

    /// Divide as fundidas e captura todas as partículas (com restrições) para levar ao mundo. O último item
    /// diz, na ordem do conjunto, quais não voltaram a onde estavam e precisam de [`crate::separar_soltas`].
    pub fn into_captured(mut self, registry: &MaterialRegistry) -> (PreservedSet, Self, Vec<bool>) {
        let no_lugar = self.split_in_place();
        let ids: Vec<u32> = self.sim.particles.alive().collect();
        // sozinha na célula, não foi fundida: dormindo, também não saiu do lugar
        let andaram = (ids.iter())
            .map(|&i| !no_lugar.contains(&i) && !self.sim.dormindo(i))
            .collect();
        let set = PreservedSet::capture(&self.sim, registry, &ids);
        (set, self, andaram)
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

/// Junto de `caixa` o bastante para empurrar a água de lá durante um passo.
pub fn ao_alcance(caixa: &Aabb, x: Vec3, raio: f32) -> bool {
    let folga = Vec3::splat(6.0 * raio);
    x.cmpge(caixa.min - folga).all() && x.cmple(caixa.max + folga).all()
}

/// A partícula `i` como vizinha de [`ReducedRegion::avancar`].
pub fn copia(sim: &Sim, i: u32) -> ParticleDesc {
    let (p, k) = (&sim.particles, i as usize);
    ParticleDesc {
        pos: p.pos[k],
        vel: p.vel[k],
        mass: 1.0 / p.inv_mass[k].max(1e-9),
        radius: p.radius[k],
        material: p.material[k],
        temperature: p.temperature[k],
        moisture: p.moisture[k],
        fuel: 0.0,
        phase: p.phase[k],
        body: BodyId::NONE,
        flags: ParticleFlags(p.flags[k].0 & ParticleFlags::SLEEPING.0),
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

#[cfg(test)]
mod testes {
    use super::*;
    use crate::separar::separar_soltas;
    use sim_core::{Collider, Motor, StaticCollider};

    const R: f32 = 0.05;
    /// Largura do tanque, m.
    const L: f32 = 1.2;

    fn nos_motores(f: impl Fn(Motor)) {
        f(Motor::Cpu);
        match sim_core::gpu::enable_shared(true) {
            Ok(placa) => {
                println!("placa: {placa}");
                f(Motor::Gpu);
            }
            Err(e) => println!("sem placa, só na CPU: {e}"),
        }
    }

    /// Tanque de `comprimento` × 1,2 m cheio até 1,1 m, deixado assentar por cinco segundos.
    fn tanque(reg: &MaterialRegistry, material: &str, motor: Motor, comprimento: f32) -> Sim {
        let mut sim = Sim::new(SimConfig::default());
        sim.definir_motor(motor);
        sim.materials = reg.table();
        for (normal, offset) in [
            (Vec3::Y, 0.0),
            (Vec3::X, 0.0),
            (Vec3::NEG_X, -comprimento),
            (Vec3::Z, 0.0),
            (Vec3::NEG_Z, -L),
        ] {
            sim.colliders.push(StaticCollider {
                shape: Collider::Plane { normal, offset },
                material: MaterialId::UNKNOWN,
            });
        }
        let id = reg.id(material);
        let m = sim.materials.get(id);
        let (fase, densidade) = (m.default_phase, m.density);
        for k in 0..12 * 12 * 11 {
            let p = Vec3::new((k % 12) as f32, (k / 144) as f32, (k / 12 % 12) as f32);
            sim.spawn_particle(ParticleDesc {
                pos: (p + 0.5) * (2.0 * R),
                radius: R,
                mass: densidade * (2.0 * R).powi(3),
                material: id,
                phase: fase,
                ..Default::default()
            });
        }
        sim.step_n(300);
        sim
    }

    fn voltaram(ids: &[u32], andaram: &[bool]) -> Vec<(u32, bool)> {
        ids.iter().copied().zip(andaram.iter().copied()).collect()
    }

    fn massa(sim: &Sim) -> f64 {
        let p = &sim.particles;
        p.alive()
            .map(|i| 1.0 / f64::from(p.inv_mass[i as usize]))
            .sum()
    }

    fn velocidade_media(sim: &Sim) -> Vec3 {
        let p = &sim.particles;
        p.alive().map(|i| p.vel[i as usize]).sum::<Vec3>() / p.alive_count() as f32
    }

    /// Altura média das mais altas de cada coluna de 20 cm: o nível.
    fn nivel(sim: &Sim) -> f32 {
        let mut topo: BTreeMap<(i32, i32), f32> = BTreeMap::new();
        for i in sim.particles.alive() {
            let x = sim.particles.pos[i as usize];
            let y = topo
                .entry(((x.x * 5.0) as i32, (x.z * 5.0) as i32))
                .or_default();
            *y = y.max(x.y);
        }
        topo.values().sum::<f32>() / topo.len() as f32
    }

    /// (maior velocidade, ponto mais alto) em `n` passos.
    fn agito(sim: &mut Sim, n: u32) -> (f32, f32) {
        let (mut v, mut y) = (0.0f32, 0.0f32);
        for _ in 0..n {
            sim.step();
            for i in sim.particles.alive() {
                v = v.max(sim.particles.vel[i as usize].length());
                y = y.max(sim.particles.pos[i as usize].y);
            }
        }
        (v, y)
    }

    /// Menor distância entre duas partículas, em somas de raios, e quantos pares passam de 10% de sobreposição.
    fn aperto(sim: &Sim) -> (f32, usize) {
        let p = &sim.particles;
        let ids: Vec<usize> = p.alive().map(|i| i as usize).collect();
        let (mut menor, mut n) = (f32::MAX, 0);
        for (a, &i) in ids.iter().enumerate() {
            for &j in &ids[a + 1..] {
                let d = p.pos[i].distance(p.pos[j]) / (p.radius[i] + p.radius[j]);
                menor = menor.min(d);
                n += usize::from(d < 0.9);
            }
        }
        (menor, n)
    }

    /// Passa tudo pelo nível reduzido, `passos` passos do mundo, e volta.
    fn vai_e_volta(sim: &mut Sim, reg: &MaterialRegistry, passos: u32) {
        let ids: Vec<u32> = sim.particles.alive().collect();
        let cap = PreservedSet::capture(sim, reg, &ids);
        sim.despawn_particles(&ids);
        let mut red = ReducedRegion::from_captured(RegionCoord::default(), sim, &cap, reg, 4, 2.0);
        for _ in 0..passos {
            red.tick();
        }
        let (set, _, andaram) = red.into_captured(reg);
        let ids = set.restore(sim, reg);
        let t = std::time::Instant::now();
        separar_soltas(sim, &voltaram(&ids, &andaram));
        println!(
            "separar {} de {} partículas: {:.1} ms",
            andaram.iter().filter(|a| **a).count(),
            ids.len(),
            t.elapsed().as_secs_f64() * 1e3
        );
        // nenhuma dentro de parede ou chão
        for &i in &ids {
            let (x, r) = (
                sim.particles.pos[i as usize],
                sim.particles.radius[i as usize],
            );
            for c in &sim.colliders {
                let d = c.shape.signed_distance(x).0;
                assert!(d >= 0.9 * r, "{i} em {x}, a {d} m do sólido");
            }
        }
    }

    /// O que está parado passa pelo nível reduzido e volta parado, no mesmo nível: água, lama e areia.
    #[test]
    fn parado_volta_parado() {
        let reg = MaterialRegistry::builtin();
        let ruins = std::cell::RefCell::new(Vec::new());
        nos_motores(|motor| {
            // a água também acordada, ainda se ajeitando ao sair
            for (material, dorme) in [
                ("agua", true),
                ("agua", false),
                ("lama", true),
                ("areia", true),
            ] {
                let mut base = tanque(&reg, material, motor, L);
                if !dorme {
                    base.acordar_tudo();
                    base.step_n(5);
                    assert_eq!(base.total_dormindo(), 0);
                }
                let (m, n) = (massa(&base), nivel(&base));
                let hoje = agito(&mut base.clone(), 60);
                // na areia a régua é o mesmo monte só acordado, sem ir a lugar nenhum: ao adormecer de novo, algum
                // grão sempre rola
                let limite = if material == "areia" {
                    let mut acordada = base.clone();
                    acordada.acordar_tudo();
                    1.5 * agito(&mut acordada, 60).0
                } else {
                    hoje.0
                }
                .max(0.5);
                for passos in [0u32, 4, 40, 400] {
                    let mut sim = base.clone();
                    vai_e_volta(&mut sim, &reg, passos);
                    let (menor, pares) = aperto(&sim);
                    // já no nível antes do primeiro passo
                    let logo = nivel(&sim) - n;
                    let (v, y) = agito(&mut sim, 60);
                    let (dm, dn) = ((massa(&sim) - m).abs() / m, nivel(&sim) - n);
                    println!(
                        "{material} dormindo {dorme} {motor:?} {passos:3} passos: aperto {menor:.2} ({pares} pares), {v:.2} m/s (sem ir: {:.2}, limite {limite:.2}), topo {y:.2} ({:.2}), nível ao voltar {logo:+.3}, depois {dn:+.3}, massa {dm:.1e}",
                        hoje.0, hoje.1
                    );
                    if v > limite
                        || y > hoje.1 + 2.0 * R
                        || dn.abs().max(logo.abs()) > R
                        || dm > 1e-4
                    {
                        ruins.borrow_mut().push((material, dorme, motor, passos));
                    }
                }
            }
        });
        assert!(ruins.borrow().is_empty(), "{ruins:?}");
    }

    /// Dez idas e voltas não somam agito, nível nem massa.
    #[test]
    fn dez_idas_e_voltas() {
        let reg = MaterialRegistry::builtin();
        nos_motores(|motor| {
            let mut sim = tanque(&reg, "agua", motor, L);
            let (m, n) = (massa(&sim), nivel(&sim));
            for k in 0..10 {
                vai_e_volta(&mut sim, &reg, 40);
                let (v, y) = agito(&mut sim, 60);
                println!(
                    "{motor:?} volta {k}: {v:.2} m/s, topo {y:.2}, nível {:+.3}",
                    nivel(&sim) - n
                );
                assert!(v < 0.5, "volta {k}: {v} m/s");
            }
            assert!((nivel(&sim) - n).abs() < R);
            assert!((massa(&sim) - m).abs() < m * 1e-4);
        });
    }

    /// Água que corre continua correndo para o mesmo lado, sem jato.
    #[test]
    fn correnteza_guarda_a_velocidade() {
        let reg = MaterialRegistry::builtin();
        nos_motores(|motor| {
            let mut sim = tanque(&reg, "agua", motor, 30.0);
            for v in &mut sim.particles.vel {
                *v += Vec3::X * 1.5;
            }
            sim.step_n(10);
            let mut sem_ir = sim.clone();
            let antes = velocidade_media(&sim);
            vai_e_volta(&mut sim, &reg, 0);
            let depois = velocidade_media(&sim);
            let (a, b) = (agito(&mut sem_ir, 30), agito(&mut sim, 30));
            println!(
                "{motor:?} média {antes:.2} -> {depois:.2}; maior sem ir {a:.2?}, tendo ido {b:.2?}"
            );
            assert!(antes.distance(depois) < 0.05 * antes.length());
            assert!(b.0 < a.0 + 0.5 && b.1 < a.1 + 2.0 * R);
        });
    }

    /// Gotas de tamanhos diferentes (rio com nascente e chuva), ainda agitadas ao sair: nenhuma muda de lugar por
    /// se fundir com outra de longe, e a volta não vira jato.
    #[test]
    fn gotas_de_tamanhos_misturados_voltam_sem_jato() {
        let reg = MaterialRegistry::builtin();
        nos_motores(|motor| {
            let mut sim = tanque(&reg, "agua", motor, L);
            for i in 0..sim.particles.len() {
                if i % 3 == 0 {
                    sim.particles.radius[i] *= 0.5;
                    sim.particles.inv_mass[i] *= 8.0;
                }
            }
            sim.acordar_tudo();
            sim.step_n(120);
            for (i, v) in sim.particles.vel.iter_mut().enumerate() {
                *v += Vec3::X * if i % 2 == 0 { 0.6 } else { 0.8 };
            }
            let (m, mut sem_ir) = (massa(&sim), sim.clone());
            let ids: Vec<u32> = sim.particles.alive().collect();
            let cap = PreservedSet::capture(&sim, &reg, &ids);
            let red =
                ReducedRegion::from_captured(RegionCoord::default(), &sim, &cap, &reg, 4, 2.0);
            for o in red.originais.values() {
                for q in &o.cada {
                    let d = q.pos.distance(o.centro);
                    assert!(d < 8.0 * q.raio, "raio {}, a {d} m do centro", q.raio);
                }
            }
            vai_e_volta(&mut sim, &reg, 40);
            let (a, b) = (agito(&mut sem_ir, 60), agito(&mut sim, 60));
            println!("{motor:?} tamanhos misturados: sem ir {a:.2?}, tendo ido {b:.2?}");
            // defeito conhecido (docs/CONTRACTS.md): ainda respinga. Sem guardar as posições eram de 10 a 14 m/s e
            // 2,5 a 5,7 m de altura
            assert!(b.0 < 8.0 && b.1 < 2.4);
            assert!((massa(&sim) - m).abs() < m * 1e-4);
        });
    }

    /// Com placa de vídeo, o assentamento não escolhe o motor pelo relógio: a mesma volta dá sempre o mesmo.
    #[test]
    fn volta_igual_em_toda_execucao() {
        let reg = MaterialRegistry::builtin();
        nos_motores(|_| {
            let mut sim = tanque(&reg, "agua", Motor::Cpu, L);
            sim.acordar_tudo();
            for v in &mut sim.particles.vel {
                *v += Vec3::X * 0.7;
            }
            let voltar = || {
                let mut s = sim.clone();
                vai_e_volta(&mut s, &reg, 40);
                s.particles.pos
            };
            let uma = voltar();
            for _ in 0..4 {
                assert!(uma == voltar());
            }
        });
    }

    /// Água que escoa bem devagar não para enquanto está longe.
    #[test]
    fn trecho_lento_continua_escoando() {
        let reg = MaterialRegistry::builtin();
        let mut sim = tanque(&reg, "agua", Motor::Cpu, 4.0);
        sim.step_n(1200);
        sim.acordar_tudo();
        for v in &mut sim.particles.vel {
            *v = Vec3::X * 0.08;
        }
        // com inclinação, para não frear sozinha nas paredes do tanque
        sim.config.gravity.x = 0.5;
        let v = velocidade_media(&sim).x;
        let onde = |s: &Sim| {
            let p = &s.particles;
            p.alive().map(|i| p.pos[i as usize].x).sum::<f32>() / p.alive_count() as f32
        };
        let (x, mut fica) = (onde(&sim), sim.clone());
        fica.step_n(32);
        vai_e_volta(&mut sim, &reg, 32);
        let (a, b) = (onde(&fica) - x, onde(&sim) - x);
        println!("canal a {v:.3} m/s: em 0,5 s andou {a:.3} m perto e {b:.3} m longe");
        assert!(b > 0.5 * a && b < 2.0 * a);
    }

    /// Água mexida enquanto está longe volta de onde ficou, e não de onde estava antes de ir.
    #[test]
    fn mexida_longe_nao_volta_ao_lugar_antigo() {
        let reg = MaterialRegistry::builtin();
        nos_motores(|motor| {
            let sim = tanque(&reg, "agua", motor, L);
            let ids: Vec<u32> = sim.particles.alive().collect();
            let cap = PreservedSet::capture(&sim, &reg, &ids);
            let mut red =
                ReducedRegion::from_captured(RegionCoord::default(), &sim, &cap, &reg, 4, 2.0);
            for v in &mut red.sim.particles.vel {
                *v += Vec3::new(3.0, 4.0, 0.0);
            }
            for _ in 0..1200 {
                red.tick();
            }
            let p = &red.sim.particles;
            let andaram: Vec<Originais> = (red.originais.iter())
                .filter(|(i, o)| p.pos[**i as usize].distance(o.centro) >= p.radius[**i as usize])
                .map(|(_, o)| o.clone())
                .collect();
            assert!(andaram.len() > red.originais.len() / 4, "{}", andaram.len());
            red.split_in_place();
            let p = &red.sim.particles;
            let onde: BTreeSet<[u32; 3]> = (p.alive())
                .map(|i| p.pos[i as usize].to_array().map(f32::to_bits))
                .collect();
            for q in andaram.iter().flat_map(|o| &o.cada).map(|o| o.pos) {
                assert!(!onde.contains(&q.to_array().map(f32::to_bits)), "{q}");
            }
        });
    }

    /// As que já estavam acordadas não saem do lugar para as que voltam caberem.
    #[test]
    fn as_acordadas_nao_se_mexem() {
        let reg = MaterialRegistry::builtin();
        let mut sim = tanque(&reg, "agua", Motor::Cpu, L);
        let fica: Vec<u32> = sim
            .particles
            .alive()
            .filter(|&i| sim.particles.pos[i as usize].x < 0.6)
            .collect();
        let antes: Vec<Vec3> = fica
            .iter()
            .map(|&i| sim.particles.pos[i as usize])
            .collect();
        let vai: Vec<u32> = sim
            .particles
            .alive()
            .filter(|&i| sim.particles.pos[i as usize].x >= 0.6)
            .collect();
        let cap = PreservedSet::capture(&sim, &reg, &vai);
        sim.despawn_particles(&vai);
        let red = ReducedRegion::from_captured(RegionCoord::default(), &sim, &cap, &reg, 4, 2.0);
        let (set, _, andaram) = red.into_captured(&reg);
        let ids = set.restore(&mut sim, &reg);
        separar_soltas(&mut sim, &voltaram(&ids, &andaram));
        for (i, a) in fica.iter().zip(antes) {
            assert_eq!(sim.particles.pos[*i as usize], a);
        }
        let (v, _) = agito(&mut sim, 60);
        assert!(v < 0.5, "{v} m/s");
    }
}
