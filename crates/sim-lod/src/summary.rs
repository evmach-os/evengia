//! Estado agregado de uma região ([`RegionSummary`]), conjunto de partículas guardadas
//! integralmente ([`PreservedSet`]) e contabilidade de massa e energia ([`Ledger`]).

use crate::classes::MaterialClasses;
use crate::region::RegionCoord;
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{
    Aabb, AngleConstraint, BodyId, DistanceConstraint, MaterialId, MuscleConstraint, NONE_INDEX,
    ParticleDesc, ParticleFlags, Phase, PinConstraint, ShapeMatchGroup, Sim, Vec3,
    VolumeConstraint,
};
use std::collections::BTreeMap;

/// Versão do formato de [`RegionSummary`] (arquivo `.evreg`).
pub const REGION_FORMAT_VERSION: u32 = 1;

/// Fração da massa que é água numa partícula com umidade 1 (convenção do `sim-core`).
pub const WATER_MASS_FRACTION: f64 = materials::WATER_MASS_FRACTION as f64;

/// Água contida (kg) numa massa `mass` com umidade `moisture` (índice das partículas).
pub fn water_of(moisture: f64, mass: f64) -> f64 {
    (moisture.max(0.0) * WATER_MASS_FRACTION).min(1.0) * mass.max(0.0)
}

/// Umidade (índice das partículas, 0..1) de `water` kg de água em `mass` kg.
pub fn moisture_index(water: f64, mass: f64) -> f64 {
    if mass > 0.0 {
        (water / (WATER_MASS_FRACTION * mass)).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Totais de um material numa região agregada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MaterialAggregate {
    /// Massa, kg.
    pub mass: f64,
    /// Energia térmica relativa a 0 °C (Σ m·c·T), J.
    pub thermal_energy: f64,
    /// Calor específico usado na contabilidade, J/(kg·K).
    pub specific_heat: f64,
    /// Partículas agregadas (informativo).
    pub particles: u64,
    /// Massa típica de uma partícula, kg (define quantas partículas voltam na desagregação).
    pub particle_mass: f64,
    /// Raio típico de uma partícula, m.
    pub radius: f64,
    /// Água contida (Σ umidade × `WATER_MASS_FRACTION` × massa), kg.
    pub water: f64,
    /// Combustível restante, kg.
    pub fuel: f64,
    /// Massa que estava queimando, kg.
    pub burning_mass: f64,
    /// Dano médio ponderado pela massa (0..1).
    pub damage: f64,
    /// Fase dominante.
    pub phase: Phase,
}

impl Default for MaterialAggregate {
    fn default() -> Self {
        Self {
            mass: 0.0,
            thermal_energy: 0.0,
            specific_heat: 1000.0,
            particles: 0,
            particle_mass: 0.0,
            radius: 0.05,
            water: 0.0,
            fuel: 0.0,
            burning_mass: 0.0,
            damage: 0.0,
            phase: Phase::Solid,
        }
    }
}

impl MaterialAggregate {
    /// Agregado vazio com o calor específico e a fase dados.
    pub fn empty(specific_heat: f64, phase: Phase, radius: f64, particle_mass: f64) -> Self {
        Self {
            specific_heat: specific_heat.max(1.0),
            phase,
            radius,
            particle_mass,
            ..Self::default()
        }
    }

    /// Temperatura média, °C (0 sem massa).
    pub fn temperature(&self) -> f64 {
        if self.mass > 0.0 {
            self.thermal_energy / (self.mass * self.specific_heat)
        } else {
            0.0
        }
    }

    /// Umidade no índice das partículas (0..1; água contida = umidade × `WATER_MASS_FRACTION`
    /// × massa, a convenção do `sim-core`/`materials`).
    pub fn moisture(&self) -> f64 {
        moisture_index(self.water, self.mass)
    }

    /// Acrescenta massa a uma temperatura (energia = m·c·T).
    pub fn add(&mut self, mass: f64, temperature: f64) {
        if mass <= 0.0 {
            return;
        }
        self.mass += mass;
        self.thermal_energy += mass * self.specific_heat * temperature;
    }

    /// Acrescenta massa com energia já calculada (transferência entre regiões).
    pub fn add_with_energy(&mut self, mass: f64, energy: f64, water: f64) {
        if mass <= 0.0 {
            return;
        }
        self.mass += mass;
        self.thermal_energy += energy;
        self.water += water.max(0.0);
    }

    /// Tira até `mass` kg (proporcional: energia, água, combustível e queima saem junto) e
    /// devolve (massa, energia, água) retiradas.
    pub fn take(&mut self, mass: f64) -> (f64, f64, f64) {
        if self.mass <= 0.0 || mass <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let m = mass.min(self.mass);
        let f = m / self.mass;
        let e = self.thermal_energy * f;
        let w = self.water * f;
        self.fuel -= self.fuel * f;
        self.burning_mass -= self.burning_mass * f;
        self.thermal_energy -= e;
        self.water -= w;
        self.mass -= m;
        if self.mass <= 1e-12 {
            self.mass = 0.0;
            self.thermal_energy = 0.0;
            self.water = 0.0;
            self.fuel = 0.0;
            self.burning_mass = 0.0;
        }
        (m, e, w)
    }
}

/// Grupo de indivíduos de uma espécie (contagem contínua no agregado).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PopulationGroup {
    /// Indivíduos.
    pub count: f64,
    /// Massa de um indivíduo, kg.
    pub mass_per_individual: f64,
    /// Temperatura corporal, °C.
    pub temperature: f64,
    /// Calor específico médio do corpo, J/(kg·K).
    pub specific_heat: f64,
}

impl PopulationGroup {
    /// Massa total, kg.
    pub fn mass(&self) -> f64 {
        self.count * self.mass_per_individual
    }

    /// Energia térmica total, J.
    pub fn energy(&self) -> f64 {
        self.mass() * self.specific_heat * self.temperature
    }

    /// Junta outro grupo da mesma espécie (médias ponderadas).
    pub fn merge(&mut self, o: &PopulationGroup) {
        let m0 = self.mass();
        let m1 = o.mass();
        let total = self.count + o.count;
        if total <= 0.0 {
            return;
        }
        let e = self.energy() + o.energy();
        let mass = m0 + m1;
        let c = if mass > 0.0 {
            (m0 * self.specific_heat + m1 * o.specific_heat) / mass
        } else {
            o.specific_heat
        };
        self.count = total;
        self.mass_per_individual = mass / total;
        self.specific_heat = c;
        self.temperature = if mass > 0.0 && c > 0.0 {
            e / (mass * c)
        } else {
            o.temperature
        };
    }
}

/// Entrada da paleta de materiais das partículas guardadas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaletteEntry {
    /// Nome do material.
    pub name: String,
    /// Calor específico no momento da captura, J/(kg·K).
    pub specific_heat: f32,
}

/// Estado exato de uma partícula guardada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedParticle {
    /// Posição.
    pub pos: Vec3,
    /// Posição anterior (XPBD).
    pub prev: Vec3,
    /// Velocidade.
    pub vel: Vec3,
    /// Inverso da massa (0 = fixa).
    pub inv_mass: f32,
    /// Raio.
    pub radius: f32,
    /// Índice na paleta.
    pub material: u16,
    /// Temperatura.
    pub temperature: f32,
    /// Umidade.
    pub moisture: f32,
    /// Combustível.
    pub fuel: f32,
    /// Fase.
    pub phase: Phase,
    /// Dano.
    pub damage: f32,
    /// Corpo.
    pub body: BodyId,
    /// Marcadores.
    pub flags: ParticleFlags,
}

impl SavedParticle {
    fn material_em(&self, ids: &[MaterialId]) -> MaterialId {
        ids.get(self.material as usize)
            .copied()
            .unwrap_or(MaterialId::UNKNOWN)
    }

    fn desc(&self, material: MaterialId) -> ParticleDesc {
        ParticleDesc {
            pos: self.pos,
            vel: self.vel,
            mass: if self.inv_mass > 0.0 {
                1.0 / self.inv_mass
            } else {
                0.0
            },
            radius: self.radius,
            material,
            temperature: self.temperature,
            moisture: self.moisture,
            fuel: self.fuel,
            phase: self.phase,
            body: self.body,
            flags: self.flags,
        }
    }

    /// Escreve o estado guardado na partícula `i`.
    fn escrever(&self, sim: &mut Sim, i: u32, material: MaterialId) {
        let k = i as usize;
        let p = &mut sim.particles;
        p.pos[k] = self.pos;
        p.prev[k] = self.prev;
        p.vel[k] = self.vel;
        p.inv_mass[k] = self.inv_mass;
        p.radius[k] = self.radius;
        p.material[k] = material;
        p.temperature[k] = self.temperature;
        p.moisture[k] = self.moisture;
        p.fuel[k] = self.fuel;
        p.phase[k] = self.phase;
        p.damage[k] = self.damage;
        p.body[k] = self.body;
        p.flags[k] = self.flags;
    }
}

/// Restrições entre partículas guardadas (índices locais na lista de [`PreservedSet`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedConstraints {
    /// Distância.
    pub distance: Vec<DistanceConstraint>,
    /// Volume.
    pub volume: Vec<VolumeConstraint>,
    /// Shape matching.
    pub shape: Vec<ShapeMatchGroup>,
    /// Músculos.
    pub muscle: Vec<MuscleConstraint>,
    /// Ângulos.
    pub angle: Vec<AngleConstraint>,
    /// Pinos.
    pub pins: Vec<PinConstraint>,
}

impl SavedConstraints {
    /// Total de restrições.
    pub fn count(&self) -> usize {
        self.distance.len()
            + self.volume.len()
            + self.shape.len()
            + self.muscle.len()
            + self.angle.len()
            + self.pins.len()
    }
}

/// Partículas guardadas integralmente (corpos importantes, fixas, cinemáticas) com as
/// restrições internas, para voltarem idênticas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PreservedSet {
    /// Paleta de materiais (nomes, para sobreviver a mudanças de id).
    pub palette: Vec<PaletteEntry>,
    /// Partículas, na ordem crescente do índice original.
    pub particles: Vec<SavedParticle>,
    /// Restrições internas.
    pub constraints: SavedConstraints,
    /// Corpos presentes, ordenados.
    pub bodies: Vec<BodyId>,
    /// Restrições que ligavam uma partícula guardada a outra de fora (perdidas na captura).
    pub dropped_constraints: u32,
}

impl PreservedSet {
    /// Quantidade de partículas.
    pub fn len(&self) -> usize {
        self.particles.len()
    }

    /// Vazio.
    pub fn is_empty(&self) -> bool {
        self.particles.is_empty()
    }

    /// Captura as partículas `ids` (ordem crescente, vivas) e as restrições entre elas.
    /// Não remove nada do `Sim`.
    pub fn capture(sim: &Sim, registry: &MaterialRegistry, ids: &[u32]) -> Self {
        let p = &sim.particles;
        let mut local = vec![u32::MAX; p.len()];
        let mut set = PreservedSet::default();
        let mut pal: BTreeMap<MaterialId, u16> = BTreeMap::new();
        for (k, &i) in ids.iter().enumerate() {
            let g = i as usize;
            local[g] = k as u32;
            let mid = p.material[g];
            let slot = *pal.entry(mid).or_insert_with(|| {
                set.palette.push(PaletteEntry {
                    name: registry.name(mid).to_string(),
                    specific_heat: sim.materials.get(mid).specific_heat,
                });
                (set.palette.len() - 1) as u16
            });
            set.particles.push(SavedParticle {
                pos: p.pos[g],
                prev: p.prev[g],
                vel: p.vel[g],
                inv_mass: p.inv_mass[g],
                radius: p.radius[g],
                material: slot,
                temperature: p.temperature[g],
                moisture: p.moisture[g],
                fuel: p.fuel[g],
                phase: p.phase[g],
                damage: p.damage[g],
                body: p.body[g],
                flags: p.flags[g],
            });
            if p.body[g].is_some() {
                set.bodies.push(p.body[g]);
            }
        }
        set.bodies.sort_unstable();
        set.bodies.dedup();
        let map = |i: u32| -> Option<u32> {
            if i == NONE_INDEX {
                return Some(NONE_INDEX);
            }
            local.get(i as usize).copied().filter(|&l| l != u32::MAX)
        };
        let touches = |i: u32| i != NONE_INDEX && map(i).is_some();
        let c = &sim.constraints;
        let mut dropped = 0u32;
        for d in &c.distance {
            match (map(d.a), map(d.b)) {
                (Some(a), Some(b)) => {
                    set.constraints
                        .distance
                        .push(DistanceConstraint { a, b, ..*d })
                }
                _ if touches(d.a) || touches(d.b) => dropped += 1,
                _ => {}
            }
        }
        for v in &c.volume {
            let m: Vec<Option<u32>> = v.p.iter().map(|&i| map(i)).collect();
            if m.iter().all(Option::is_some) {
                let mut q = [0u32; 4];
                for (k, x) in m.iter().enumerate() {
                    q[k] = x.unwrap_or(NONE_INDEX);
                }
                set.constraints.volume.push(VolumeConstraint { p: q, ..*v });
            } else if v.p.iter().any(|&i| touches(i)) {
                dropped += 1;
            }
        }
        for g in &c.shape {
            let m: Vec<Option<u32>> = g.particles.iter().map(|&i| map(i)).collect();
            if m.iter().all(Option::is_some) {
                let mut ng = g.clone();
                ng.particles = m.into_iter().map(|x| x.unwrap_or(0)).collect();
                set.constraints.shape.push(ng);
            } else if g.particles.iter().any(|&i| touches(i)) {
                dropped += 1;
            }
        }
        for mu in &c.muscle {
            match (map(mu.a), map(mu.b)) {
                (Some(a), Some(b)) => set
                    .constraints
                    .muscle
                    .push(MuscleConstraint { a, b, ..*mu }),
                _ if touches(mu.a) || touches(mu.b) => dropped += 1,
                _ => {}
            }
        }
        for an in &c.angle {
            match (map(an.a), map(an.b), map(an.c)) {
                (Some(a), Some(b), Some(cc)) => {
                    set.constraints
                        .angle
                        .push(AngleConstraint { a, b, c: cc, ..*an })
                }
                _ if touches(an.a) || touches(an.b) || touches(an.c) => dropped += 1,
                _ => {}
            }
        }
        for pin in &c.pins {
            if let Some(particle) = map(pin.particle) {
                set.constraints
                    .pins
                    .push(PinConstraint { particle, ..*pin });
            }
        }
        set.dropped_constraints = dropped;
        set
    }

    /// Recria as partículas e restrições no `Sim` e devolve o índice novo de cada partícula
    /// (na ordem de [`Self::particles`]). O estado volta bit a bit (inclusive `inv_mass`,
    /// `prev`, dano e marcadores); o material é resolvido pelo nome (sem tabela → desconhecido).
    pub fn restore(&self, sim: &mut Sim, registry: &MaterialRegistry) -> Vec<u32> {
        let ids = self.materiais(registry);
        let mut out = Vec::with_capacity(self.particles.len());
        for sp in &self.particles {
            let idx = sim.spawn_particle(sp.desc(sp.material_em(&ids)));
            sp.escrever(sim, idx, sp.material_em(&ids));
            out.push(idx);
        }
        self.ligar(sim, &out);
        if self
            .particles
            .iter()
            .any(|p| p.flags.contains(ParticleFlags::SLEEPING))
        {
            let soltas = crate::reduced::loose_mask(sim);
            let ids: Vec<u32> = out
                .iter()
                .copied()
                .filter(|&i| soltas[i as usize])
                .collect();
            sim.continuar_dormindo(&ids);
        }
        out
    }

    /// Id de cada material da paleta no registro.
    fn materiais(&self, registry: &MaterialRegistry) -> Vec<MaterialId> {
        self.palette.iter().map(|e| registry.id(&e.name)).collect()
    }

    /// Marcadores de uma partícula à espera do resto do conjunto: ocupa o lugar dela, sem colidir,
    /// sem se mover e sem dono.
    pub const INERTE: ParticleFlags = ParticleFlags(
        ParticleFlags::NO_COLLIDE.0 | ParticleFlags::FIXED.0 | ParticleFlags::SLEEPING.0,
    );

    /// Põe no `Sim`, inertes, até `max` partículas a partir das que `ids` já tem. O conjunto só passa
    /// a valer em [`Self::ativar`].
    pub fn inserir_inertes(
        &self,
        sim: &mut Sim,
        registry: &MaterialRegistry,
        ids: &mut Vec<u32>,
        max: usize,
    ) -> usize {
        let materiais = self.materiais(registry);
        let feitas = ids.len();
        for sp in self.particles.iter().skip(feitas).take(max) {
            ids.push(sim.spawn_particle(ParticleDesc {
                vel: Vec3::ZERO,
                body: BodyId::NONE,
                flags: Self::INERTE,
                ..sp.desc(sp.material_em(&materiais))
            }));
        }
        ids.len() - feitas
    }

    /// A partícula inerte `k` do conjunto ainda é a do índice `i` (não morreu nem teve o lugar
    /// reaproveitado). O sono não conta: mexer por perto acorda a região inteira.
    fn continua_inerte(&self, sim: &Sim, k: usize, i: u32) -> bool {
        let p = &sim.particles;
        p.is_alive(i)
            && p.flags[i as usize].contains(ParticleFlags(
                ParticleFlags::NO_COLLIDE.0 | ParticleFlags::FIXED.0,
            ))
            && !p.body[i as usize].is_some()
            && p.radius[i as usize] == self.particles[k].radius
    }

    /// Dá às partículas inertes o estado guardado, bit a bit, e cria todas as restrições. Partícula
    /// que se perdeu no caminho é criada de novo.
    pub fn ativar(&self, sim: &mut Sim, registry: &MaterialRegistry, ids: &mut [u32]) {
        let materiais = self.materiais(registry);
        for (k, sp) in self.particles.iter().enumerate() {
            let m = sp.material_em(&materiais);
            if !self.continua_inerte(sim, k, ids[k]) {
                ids[k] = sim.spawn_particle(sp.desc(m));
            }
            sp.escrever(sim, ids[k], m);
        }
        self.ligar(sim, ids);
        sim.invalidate_topology();
    }

    /// Tira do `Sim` as partículas inertes de [`Self::inserir_inertes`].
    pub fn retirar_inertes(&self, sim: &mut Sim, ids: &[u32]) {
        let vivas: Vec<u32> = ids
            .iter()
            .enumerate()
            .filter(|(k, i)| self.continua_inerte(sim, *k, **i))
            .map(|(_, i)| *i)
            .collect();
        sim.despawn_particles(&vivas);
    }

    /// Troca o corpo `de` por `para` nas partículas e nos grupos.
    pub fn trocar_corpo(&mut self, de: BodyId, para: BodyId) {
        let troca = |b: &mut BodyId| {
            if *b == de {
                *b = para;
            }
        };
        self.particles.iter_mut().for_each(|p| troca(&mut p.body));
        self.constraints
            .shape
            .iter_mut()
            .for_each(|g| troca(&mut g.body));
        self.constraints
            .muscle
            .iter_mut()
            .for_each(|m| troca(&mut m.body));
        self.bodies.iter_mut().for_each(troca);
        self.bodies.sort_unstable();
    }

    /// Centro (média das posições).
    pub fn centro(&self) -> Vec3 {
        self.particles.iter().map(|p| p.pos).sum::<Vec3>() / self.particles.len().max(1) as f32
    }

    /// Separa os corpos que passam no filtro, cada um num conjunto (corpos ligados entre si ficam
    /// juntos, e só saem se todos passarem). Devolve o resto e os separados.
    pub fn partir(self, sai: &dyn Fn(BodyId) -> bool) -> (PreservedSet, Vec<PreservedSet>) {
        // grupo 0 = resto (soltas e fixas sem corpo); os outros, um por corpo
        let mut grupo_de: BTreeMap<BodyId, usize> = BTreeMap::new();
        for b in &self.bodies {
            let n = grupo_de.len() + 1;
            grupo_de.insert(*b, n);
        }
        let mut pai: Vec<usize> = (0..=grupo_de.len()).collect();
        fn raiz(pai: &mut [usize], mut i: usize) -> usize {
            while pai[i] != i {
                pai[i] = pai[pai[i]];
                i = pai[i];
            }
            i
        }
        for (b, g) in &grupo_de {
            if !sai(*b) {
                pai[*g] = 0;
            }
        }
        let de = |k: u32| {
            self.particles
                .get(k as usize)
                .and_then(|p| grupo_de.get(&p.body))
                .copied()
                .unwrap_or(0)
        };
        let mut unir = |ks: &[u32]| {
            let mut it = ks.iter().filter(|k| **k != NONE_INDEX).map(|k| de(*k));
            let Some(a) = it.next() else { return };
            for b in it {
                let (x, y) = (raiz(&mut pai, a), raiz(&mut pai, b));
                // a raiz é sempre o menor: tudo que toca o resto fica no resto
                pai[x.max(y)] = x.min(y);
            }
        };
        let c = &self.constraints;
        c.distance.iter().for_each(|d| unir(&[d.a, d.b]));
        c.volume.iter().for_each(|v| unir(&v.p));
        c.shape.iter().for_each(|g| unir(&g.particles));
        c.muscle.iter().for_each(|m| unir(&[m.a, m.b]));
        c.angle.iter().for_each(|a| unir(&[a.a, a.b, a.c]));
        let grupos: Vec<usize> = self
            .particles
            .iter()
            .map(|p| raiz(&mut pai, grupo_de.get(&p.body).copied().unwrap_or(0)))
            .collect();
        let mut partes = vec![PreservedSet::default(); grupo_de.len() + 1];
        let mut local = vec![0u32; self.particles.len()];
        for (k, p) in self.particles.iter().enumerate() {
            let s = &mut partes[grupos[k]];
            local[k] = s.particles.len() as u32;
            s.particles.push(p.clone());
            if p.body.is_some() {
                s.bodies.push(p.body);
            }
        }
        let l = |i: u32| {
            if i == NONE_INDEX {
                NONE_INDEX
            } else {
                local[i as usize]
            }
        };
        let g = |i: u32| grupos[i as usize];
        for s in partes.iter_mut().filter(|s| !s.particles.is_empty()) {
            s.palette.clone_from(&self.palette);
            s.bodies.sort_unstable();
            s.bodies.dedup();
        }
        for d in &c.distance {
            partes[g(d.a)]
                .constraints
                .distance
                .push(DistanceConstraint {
                    a: l(d.a),
                    b: l(d.b),
                    ..*d
                });
        }
        for v in &c.volume {
            partes[g(v.p[0])].constraints.volume.push(VolumeConstraint {
                p: v.p.map(l),
                ..*v
            });
        }
        for x in c.shape.iter().filter(|x| !x.particles.is_empty()) {
            let mut n = x.clone();
            n.particles.iter_mut().for_each(|i| *i = l(*i));
            partes[g(x.particles[0])].constraints.shape.push(n);
        }
        for m in &c.muscle {
            partes[g(m.a)].constraints.muscle.push(MuscleConstraint {
                a: l(m.a),
                b: l(m.b),
                ..*m
            });
        }
        for a in &c.angle {
            partes[g(a.a)].constraints.angle.push(AngleConstraint {
                a: l(a.a),
                b: l(a.b),
                c: l(a.c),
                ..*a
            });
        }
        for p in &c.pins {
            partes[g(p.particle)].constraints.pins.push(PinConstraint {
                particle: l(p.particle),
                ..*p
            });
        }
        let mut resto = partes.remove(0);
        resto.dropped_constraints = self.dropped_constraints;
        partes.retain(|s| !s.particles.is_empty());
        (resto, partes)
    }

    /// Cria as restrições do conjunto entre as partículas `out` (na ordem de [`Self::particles`]).
    fn ligar(&self, sim: &mut Sim, out: &[u32]) {
        let g = |i: u32| -> u32 {
            if i == NONE_INDEX {
                NONE_INDEX
            } else {
                out.get(i as usize).copied().unwrap_or(NONE_INDEX)
            }
        };
        let c = &self.constraints;
        let dst = &mut sim.constraints;
        for d in &c.distance {
            dst.distance.push(DistanceConstraint {
                a: g(d.a),
                b: g(d.b),
                ..*d
            });
        }
        for v in &c.volume {
            dst.volume.push(VolumeConstraint {
                p: [g(v.p[0]), g(v.p[1]), g(v.p[2]), g(v.p[3])],
                ..*v
            });
        }
        for s in &c.shape {
            let mut ns = s.clone();
            ns.particles = s.particles.iter().map(|&i| g(i)).collect();
            dst.shape.push(ns);
        }
        for m in &c.muscle {
            dst.muscle.push(MuscleConstraint {
                a: g(m.a),
                b: g(m.b),
                ..*m
            });
        }
        for a in &c.angle {
            dst.angle.push(AngleConstraint {
                a: g(a.a),
                b: g(a.b),
                c: g(a.c),
                ..*a
            });
        }
        for p in &c.pins {
            dst.pins.push(PinConstraint {
                particle: g(p.particle),
                ..*p
            });
        }
    }

    /// Contribuição para a contabilidade (só partículas móveis têm massa).
    pub fn ledger(&self) -> Ledger {
        let mut l = Ledger::default();
        for sp in &self.particles {
            if sp.inv_mass <= 0.0 {
                continue;
            }
            let m = 1.0 / sp.inv_mass as f64;
            let e = self.palette.get(sp.material as usize);
            let name = e.map(|e| e.name.clone()).unwrap_or_default();
            let c = e.map(|e| e.specific_heat as f64).unwrap_or(1000.0);
            *l.mass_by_material.entry(name).or_insert(0.0) += m;
            l.total_mass += m;
            l.thermal_energy += m * c * sp.temperature as f64;
            l.kinetic_energy += 0.5 * m * sp.vel.length_squared() as f64;
        }
        l
    }
}

/// Estado agregado de uma região.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RegionSummary {
    /// Versão do formato.
    pub version: u32,
    /// Coordenada.
    pub coord: RegionCoord,
    /// Caixa no mundo.
    pub bounds: Aabb,
    /// Área horizontal, m².
    pub area_m2: f64,
    /// Tempo simulado em que este estado vale, s.
    pub time_s: f64,
    /// Totais por material (nome → agregado).
    pub materials: BTreeMap<String, MaterialAggregate>,
    /// Energia cinética das partículas agregadas, J (vira calor na desagregação).
    pub kinetic_energy: f64,
    /// População por espécie.
    pub population: BTreeMap<String, PopulationGroup>,
    /// Corpos importantes e partículas fixas, guardados integralmente.
    pub preserved: PreservedSet,
    /// Massa de água (líquida, congelada e contida em outros materiais), kg.
    pub water_mass: f64,
    /// Biomassa, kg.
    pub biomass: f64,
    /// Temperatura média (ponderada pela capacidade térmica), °C.
    pub mean_temperature: f64,
    /// Umidade média no índice das partículas (água contida / (`WATER_MASS_FRACTION` × massa)).
    pub mean_moisture: f64,
    /// Combustível, kg.
    pub fuel: f64,
    /// Área em chamas, m².
    pub burning_area_m2: f64,
    /// Fração da área em chamas (0..1), evoluída pelo agregado.
    pub burning_fraction: f64,
    /// Exposição acumulada ao fogo das vizinhas (acende em 1).
    pub fire_exposure: f64,
    /// Biomassa queimada desde o começo, kg.
    pub burned_total_kg: f64,
    /// Elevação média do terreno, m.
    pub elevation_mean: f64,
    /// Elevação média quando a região foi criada, m (diferença = erosão/deposição).
    pub elevation_initial: f64,
    /// Rugosidade (desvio-padrão da elevação), m.
    pub roughness: f64,
    /// Profundidade média da água acima do terreno, m.
    pub water_depth_m: f64,
}

impl Default for RegionSummary {
    fn default() -> Self {
        Self {
            version: REGION_FORMAT_VERSION,
            coord: RegionCoord::default(),
            bounds: Aabb::new(Vec3::ZERO, Vec3::ZERO),
            area_m2: 1.0,
            time_s: 0.0,
            materials: BTreeMap::new(),
            kinetic_energy: 0.0,
            population: BTreeMap::new(),
            preserved: PreservedSet::default(),
            water_mass: 0.0,
            biomass: 0.0,
            mean_temperature: 0.0,
            mean_moisture: 0.0,
            fuel: 0.0,
            burning_area_m2: 0.0,
            burning_fraction: 0.0,
            fire_exposure: 0.0,
            burned_total_kg: 0.0,
            elevation_mean: 0.0,
            elevation_initial: 0.0,
            roughness: 0.0,
            water_depth_m: 0.0,
        }
    }
}

impl RegionSummary {
    /// Região vazia.
    pub fn new(coord: RegionCoord, bounds: Aabb, area_m2: f64) -> Self {
        Self {
            coord,
            bounds,
            area_m2: area_m2.max(1e-6),
            ..Self::default()
        }
    }

    /// Massa de um material, kg.
    pub fn material_mass(&self, name: &str) -> f64 {
        self.materials.get(name).map(|m| m.mass).unwrap_or(0.0)
    }

    /// Massa total (materiais + população + guardadas móveis), kg.
    pub fn total_mass(&self) -> f64 {
        Ledger::of_summary(self).total_mass
    }

    /// Agregado do material, criado vazio se não existir.
    pub fn material_entry(
        &mut self,
        name: &str,
        specific_heat: f64,
        phase: Phase,
        radius: f64,
        particle_mass: f64,
    ) -> &mut MaterialAggregate {
        self.materials.entry(name.to_string()).or_insert_with(|| {
            MaterialAggregate::empty(specific_heat, phase, radius, particle_mass)
        })
    }

    /// Junta outro resumo da mesma região (partículas que entraram depois da agregação).
    pub fn merge(&mut self, o: RegionSummary, classes: &MaterialClasses) {
        for (name, a) in o.materials {
            match self.materials.get_mut(&name) {
                Some(m) => {
                    let total = m.mass + a.mass;
                    if total > 0.0 {
                        m.radius = (m.radius * m.mass + a.radius * a.mass) / total;
                        m.particle_mass =
                            (m.particle_mass * m.mass + a.particle_mass * a.mass) / total;
                        m.damage = (m.damage * m.mass + a.damage * a.mass) / total;
                    }
                    m.mass = total;
                    m.thermal_energy += a.thermal_energy;
                    m.particles += a.particles;
                    m.water += a.water;
                    m.fuel += a.fuel;
                    m.burning_mass += a.burning_mass;
                }
                None => {
                    self.materials.insert(name, a);
                }
            }
        }
        self.kinetic_energy += o.kinetic_energy;
        for (sp, g) in o.population {
            self.population.entry(sp).or_default().merge(&g);
        }
        if !o.preserved.is_empty() {
            merge_preserved(&mut self.preserved, o.preserved);
        }
        self.refresh_stats(classes);
    }

    /// Recalcula as estatísticas derivadas (água, biomassa, médias, profundidade).
    pub fn refresh_stats(&mut self, classes: &MaterialClasses) {
        let mut water = 0.0;
        let mut bio = 0.0;
        let mut cap = 0.0;
        let mut energy = 0.0;
        let mut mass = 0.0;
        let mut contained = 0.0;
        let mut fuel = 0.0;
        let mut liquid_water = 0.0;
        for (name, m) in &self.materials {
            if classes.is_water(name) {
                water += m.mass;
            } else {
                water += m.water;
            }
            if name == &classes.water {
                liquid_water += m.mass;
            }
            if classes.is_biomass(name) {
                bio += m.mass;
            }
            cap += m.mass * m.specific_heat;
            energy += m.thermal_energy;
            mass += m.mass;
            contained += m.water;
            fuel += m.fuel;
        }
        self.water_mass = water;
        self.biomass = bio;
        self.mean_temperature = if cap > 0.0 { energy / cap } else { 0.0 };
        self.mean_moisture = moisture_index(contained, mass);
        self.fuel = fuel;
        self.burning_fraction = self.burning_fraction.clamp(0.0, 1.0);
        self.burning_area_m2 = self.burning_fraction * self.area_m2;
        self.water_depth_m = liquid_water / 1000.0 / self.area_m2.max(1e-9);
    }
}

fn merge_preserved(dst: &mut PreservedSet, src: PreservedSet) {
    let base = dst.particles.len() as u32;
    let mut remap_pal = Vec::with_capacity(src.palette.len());
    for e in &src.palette {
        let k = match dst.palette.iter().position(|d| d.name == e.name) {
            Some(k) => k,
            None => {
                dst.palette.push(e.clone());
                dst.palette.len() - 1
            }
        };
        remap_pal.push(k as u16);
    }
    for mut sp in src.particles {
        sp.material = remap_pal.get(sp.material as usize).copied().unwrap_or(0);
        dst.particles.push(sp);
    }
    let s = |i: u32| {
        if i == NONE_INDEX {
            NONE_INDEX
        } else {
            i + base
        }
    };
    let c = src.constraints;
    dst.constraints
        .distance
        .extend(c.distance.into_iter().map(|d| DistanceConstraint {
            a: s(d.a),
            b: s(d.b),
            ..d
        }));
    dst.constraints
        .volume
        .extend(c.volume.into_iter().map(|v| VolumeConstraint {
            p: [s(v.p[0]), s(v.p[1]), s(v.p[2]), s(v.p[3])],
            ..v
        }));
    dst.constraints
        .shape
        .extend(c.shape.into_iter().map(|mut g| {
            g.particles = g.particles.iter().map(|&i| s(i)).collect();
            g
        }));
    dst.constraints
        .muscle
        .extend(c.muscle.into_iter().map(|m| MuscleConstraint {
            a: s(m.a),
            b: s(m.b),
            ..m
        }));
    dst.constraints
        .angle
        .extend(c.angle.into_iter().map(|a| AngleConstraint {
            a: s(a.a),
            b: s(a.b),
            c: s(a.c),
            ..a
        }));
    dst.constraints
        .pins
        .extend(c.pins.into_iter().map(|p| PinConstraint {
            particle: s(p.particle),
            ..p
        }));
    dst.bodies.extend(src.bodies);
    dst.bodies.sort_unstable();
    dst.bodies.dedup();
    dst.dropped_constraints += src.dropped_constraints;
}

/// Contabilidade de massa e energia (para conferir conservação nas trocas de nível).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ledger {
    /// Massa por material, kg.
    pub mass_by_material: BTreeMap<String, f64>,
    /// Massa total (materiais + população), kg.
    pub total_mass: f64,
    /// Energia térmica relativa a 0 °C, J.
    pub thermal_energy: f64,
    /// Energia cinética, J.
    pub kinetic_energy: f64,
    /// Massa da população agregada (já incluída em `total_mass`), kg.
    pub population_mass: f64,
    /// Energia térmica da população (já incluída em `thermal_energy`), J.
    pub population_energy: f64,
}

impl Ledger {
    /// Energia total (térmica + cinética), J.
    pub fn total_energy(&self) -> f64 {
        self.thermal_energy + self.kinetic_energy
    }

    /// Soma outra contabilidade.
    pub fn add(&mut self, o: &Ledger) {
        for (k, v) in &o.mass_by_material {
            *self.mass_by_material.entry(k.clone()).or_insert(0.0) += v;
        }
        self.total_mass += o.total_mass;
        self.thermal_energy += o.thermal_energy;
        self.kinetic_energy += o.kinetic_energy;
        self.population_mass += o.population_mass;
        self.population_energy += o.population_energy;
    }

    /// Diferença componente a componente (`self − o`): o que saiu de um `Sim` entre duas
    /// medições.
    pub fn sub(&self, o: &Ledger) -> Ledger {
        let mut l = self.clone();
        for (k, v) in &o.mass_by_material {
            *l.mass_by_material.entry(k.clone()).or_insert(0.0) -= v;
        }
        l.mass_by_material.retain(|_, v| v.abs() > 1e-12);
        l.total_mass -= o.total_mass;
        l.thermal_energy -= o.thermal_energy;
        l.kinetic_energy -= o.kinetic_energy;
        l.population_mass -= o.population_mass;
        l.population_energy -= o.population_energy;
        l
    }

    /// Contabilidade de uma população agregada.
    pub fn of_population(pop: &BTreeMap<String, PopulationGroup>) -> Self {
        let mut l = Ledger::default();
        for g in pop.values() {
            l.population_mass += g.mass();
            l.population_energy += g.energy();
        }
        l.total_mass = l.population_mass;
        l.thermal_energy = l.population_energy;
        l
    }

    /// Contabilidade das partículas dadas (só móveis têm massa).
    pub fn of_particles(
        sim: &Sim,
        registry: &MaterialRegistry,
        ids: impl IntoIterator<Item = u32>,
    ) -> Self {
        let p = &sim.particles;
        let mut l = Ledger::default();
        for i in ids {
            let k = i as usize;
            if !p.is_alive(i) || p.inv_mass[k] <= 0.0 {
                continue;
            }
            let m = 1.0 / p.inv_mass[k] as f64;
            let c = sim.materials.get(p.material[k]).specific_heat as f64;
            *l.mass_by_material
                .entry(registry.name(p.material[k]).to_string())
                .or_insert(0.0) += m;
            l.total_mass += m;
            l.thermal_energy += m * c * p.temperature[k] as f64;
            l.kinetic_energy += 0.5 * m * p.vel[k].length_squared() as f64;
        }
        l
    }

    /// Contabilidade de todas as partículas vivas do `Sim`.
    pub fn of_sim(sim: &Sim, registry: &MaterialRegistry) -> Self {
        Self::of_particles(sim, registry, sim.particles.alive())
    }

    /// Contabilidade de um resumo agregado (materiais + população + guardadas).
    pub fn of_summary(s: &RegionSummary) -> Self {
        let mut l = Ledger::default();
        for (name, m) in &s.materials {
            *l.mass_by_material.entry(name.clone()).or_insert(0.0) += m.mass;
            l.total_mass += m.mass;
            l.thermal_energy += m.thermal_energy;
        }
        l.kinetic_energy += s.kinetic_energy;
        for g in s.population.values() {
            l.population_mass += g.mass();
            l.population_energy += g.energy();
        }
        l.total_mass += l.population_mass;
        l.thermal_energy += l.population_energy;
        l.add(&s.preserved.ledger());
        l
    }

    /// Compara com o estado depois de uma troca.
    pub fn diff(&self, after: &Ledger) -> LedgerDiff {
        let rel = |a: f64, b: f64| {
            let d = (b - a).abs();
            if a.abs() > 1e-12 { d / a.abs() } else { d }
        };
        let mut worst = (String::new(), 0.0f64);
        let mut names: Vec<&String> = self.mass_by_material.keys().collect();
        names.extend(after.mass_by_material.keys());
        names.sort();
        names.dedup();
        for n in names {
            let a = self.mass_by_material.get(n).copied().unwrap_or(0.0);
            let b = after.mass_by_material.get(n).copied().unwrap_or(0.0);
            let e = rel(a, b);
            if e > worst.1 {
                worst = (n.clone(), e);
            }
        }
        LedgerDiff {
            mass_before: self.total_mass,
            mass_after: after.total_mass,
            mass_rel_error: rel(self.total_mass, after.total_mass),
            energy_before: self.total_energy(),
            energy_after: after.total_energy(),
            energy_rel_error: rel(self.total_energy(), after.total_energy()),
            worst_material: worst.0,
            worst_material_rel_error: worst.1,
        }
    }
}

/// Resultado da comparação de duas contabilidades.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LedgerDiff {
    /// Massa antes, kg.
    pub mass_before: f64,
    /// Massa depois, kg.
    pub mass_after: f64,
    /// Erro relativo de massa.
    pub mass_rel_error: f64,
    /// Energia antes, J.
    pub energy_before: f64,
    /// Energia depois, J.
    pub energy_after: f64,
    /// Erro relativo de energia.
    pub energy_rel_error: f64,
    /// Material com o maior erro relativo de massa.
    pub worst_material: String,
    /// Erro relativo desse material.
    pub worst_material_rel_error: f64,
}

impl LedgerDiff {
    /// Massa (total e por material) e energia conservadas dentro da tolerância relativa.
    pub fn is_conserved(&self, tolerance: f64) -> bool {
        self.mass_rel_error <= tolerance
            && self.energy_rel_error <= tolerance
            && self.worst_material_rel_error <= tolerance
    }
}
