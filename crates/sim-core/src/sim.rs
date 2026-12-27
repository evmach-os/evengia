//! A simulação: configuração, estado e passo de tempo fixo.
//!
//! O passo (`Sim::step`) roda o solver XPBD de referência na CPU (módulo [`crate::solver`]),
//! na ordem fixa de docs/CONTRACTS.md §3. O porte GPU (`crate::gpu`, feature `gpu`) roda o
//! mesmo algoritmo. APIs de edição ficam em [`crate::edit`] e consultas (vizinhos, raios) em
//! [`crate::query`].

use crate::collider::{ColisorMovel, ImpulsoColisor, StaticCollider};
use crate::constraint::{Constraints, DistanceConstraint};
use crate::event::SimEvent;
use crate::grid::SpatialGrid;
use crate::hash::StateHasher;
use crate::material::{MaterialId, MaterialTable};
use crate::math::Aabb;
use crate::motor::{AvisoMotor, EstadoMotor, Motor};
use crate::particle::{BodyId, ParticleDesc, ParticleFlags, Particles};
use crate::rng::DetRng;
use crate::solver::{self, SolverCache, voo::Voo};
use crate::sono::EstadoSono;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Em que ponto de cada iteração do solver entram os contatos (com o atrito de Coulomb).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContactOrder {
    /// [`ContactOrder::Last`] quando há músculos (corpos articulados), senão
    /// [`ContactOrder::First`] (cenas sem corpos ficam exatamente como antes).
    #[default]
    Auto,
    /// Contatos logo depois das distâncias, nas primeiras `collision_iterations` iterações.
    First,
    /// Contatos depois do shape matching e dos músculos, nas últimas `collision_iterations`
    /// iterações: a última projeção do subpasso é o contato com atrito. Com os contatos antes, as
    /// juntas, o shape matching e os músculos resolvidos depois arrastam de volta a partícula leve
    /// que o atrito segurou (um pé carregando o corpo pelas juntas escorrega com 1/30 do atrito do
    /// material); por último, o deslocamento tangencial do subpasso e a penetração causada pela
    /// carga são vistos juntos e o cone de atrito vale o do material.
    Last,
}

/// Dimensão da simulação.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dim {
    /// Plano travado em `z = SimConfig::plane_z` (x horizontal, y vertical).
    D2,
    /// Espaço completo (y para cima).
    #[default]
    D3,
}

/// Campo de força (vento local, redemoinho, explosão).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ForceField {
    /// Vento uniforme dentro de uma caixa (somado ao vento global): gases são arrastados para a
    /// velocidade do vento; as demais partículas sofrem arrasto do ar e faces aerodinâmicas.
    Wind {
        /// Região.
        region: Aabb,
        /// Velocidade do vento, m/s.
        velocity: Vec3,
    },
    /// Impulso radial (explosão) aplicado uma vez no próximo passo.
    Blast {
        /// Centro.
        center: Vec3,
        /// Raio.
        radius: f32,
        /// Velocidade máxima comunicada, m/s.
        strength: f32,
    },
}

/// Configuração da simulação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimConfig {
    /// 2D (plano travado) ou 3D.
    pub dim: Dim,
    /// Passo fixo, s.
    pub dt: f32,
    /// Subpassos por passo (mínimo; os adaptativos podem aumentar).
    pub substeps: u32,
    /// Iterações do solver por subpasso (restrições por cor, shape matching e músculos).
    pub iterations: u32,
    /// Em quantas das `iterations` também rodam contatos, colisores e PBF (as demais só
    /// resolvem as restrições dos corpos — juntas, ossos, carne, músculos —, que é o que precisa
    /// de mais iterações). Padrão 1: com subpassos pequenos os contatos convergem numa passada.
    pub collision_iterations: u32,
    /// Também refina as restrições moles (compliance acima de `solver::STIFF_COMPLIANCE`) nas
    /// iterações extras. Desligado por padrão: as extras só refinam o que é rígido (juntas,
    /// ossos, cabos, limites), que é o que converge devagar; a carne mole já está dentro da
    /// própria tolerância numa passada.
    pub soft_extra_iterations: bool,
    /// Ordem dos contatos dentro de cada iteração (ver [`ContactOrder`]).
    pub contact_order: ContactOrder,
    /// Gravidade, m/s².
    pub gravity: Vec3,
    /// Limite de velocidade (estabilidade), m/s.
    pub max_velocity: f32,
    /// Seed da cena.
    pub seed: u64,
    /// Liga difusão de calor e umidade.
    pub thermal: bool,
    /// Temperatura ambiente, °C.
    pub ambient_temperature: f32,
    /// Vento global, m/s.
    pub wind: Vec3,
    /// Limites do mundo: partículas que saem são removidas.
    pub bounds: Option<Aabb>,
    /// Profundidade fixa do modo 2D.
    pub plane_z: f32,
    /// Impulso mínimo para emitir `SimEvent::Impact`, N·s.
    pub impact_threshold: f32,
    /// Subpassos adaptativos: aumenta os subpassos do passo quando a partícula mais rápida
    /// andaria mais que uma fração do menor raio por subpasso (CFL).
    pub adaptive_substeps: bool,
    /// Teto dos subpassos adaptativos.
    pub max_substeps: u32,
    /// Densidade do ar, kg/m³ (arrasto, faces aerodinâmicas e empuxo de gás; 0 = vácuo).
    pub air_density: f32,
    /// Multiplicador da troca de calor com o ambiente e da evaporação (0 = sistema isolado).
    pub ambient_exchange: f32,
    /// Umidade relativa do ar ambiente, 0..1 (secagem mais lenta com ar úmido).
    pub ambient_humidity: f32,
    /// Velocidade de aproximação que acorda uma partícula dormindo num contato, m/s.
    pub wake_speed: f32,
    /// Compacta restrições quebradas automaticamente a cada `COMPACT_INTERVAL` passos.
    pub auto_compact: bool,
    /// Ilhas paradas dormem sozinhas (ver [`crate::sono`]).
    pub sono: bool,
    /// Velocidade abaixo da qual uma partícula conta como parada, m/s.
    pub limiar_sono: f32,
    /// Tempo parado até a ilha dormir, s.
    pub tempo_sono: f32,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            dim: Dim::D3,
            dt: 1.0 / 60.0,
            substeps: 8,
            iterations: 1,
            collision_iterations: 1,
            soft_extra_iterations: false,
            contact_order: ContactOrder::default(),
            gravity: Vec3::new(0.0, -9.81, 0.0),
            max_velocity: 60.0,
            seed: 1,
            thermal: true,
            ambient_temperature: crate::DEFAULT_AMBIENT_C,
            wind: Vec3::ZERO,
            bounds: None,
            plane_z: 0.0,
            impact_threshold: 0.05,
            adaptive_substeps: true,
            max_substeps: 32,
            air_density: 1.2,
            ambient_exchange: 1.0,
            ambient_humidity: 0.5,
            wake_speed: 0.5,
            auto_compact: true,
            sono: true,
            limiar_sono: 0.03,
            tempo_sono: 0.5,
        }
    }
}

/// Métricas do estado (cenas de referência, testes de conservação).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SimMetrics {
    /// Partículas vivas.
    pub particles: u32,
    /// Restrições.
    pub constraints: u32,
    /// Massa total, kg (só partículas móveis).
    pub total_mass: f64,
    /// Energia cinética, J.
    pub kinetic_energy: f64,
    /// Energia potencial gravitacional relativa a y = 0, J.
    pub potential_energy: f64,
    /// Energia térmica relativa a 0 °C, J (só partículas móveis).
    pub thermal_energy: f64,
    /// Duração do último passo, ms (preenchido por quem mede).
    pub step_ms: f64,
    /// Quantidade de movimento total, kg·m/s.
    pub momentum: Vec3,
    /// Maior velocidade entre as partículas móveis, m/s.
    pub max_speed: f32,
    /// Partículas dormindo.
    pub sleeping: u32,
    /// Partículas de líquido.
    pub liquid: u32,
    /// Partículas de gás.
    pub gas: u32,
    /// Restrições de distância quebradas ainda não compactadas.
    pub broken: u32,
    /// Restrições que quebraram no último passo.
    pub breaks_last_step: u32,
    /// Grupos de shape matching.
    pub shape_groups: u32,
    /// Subpassos usados no último passo.
    pub substeps: u32,
    /// Cores da coloração das restrições.
    pub colors: u32,
    /// Contatos partícula-partícula no último subpasso.
    pub contacts: u32,
    /// Reconstruções da grade e das listas de vizinhos no último passo.
    pub grid_builds: u32,
    /// Compressão média dos líquidos (ρ/ρ0 - 1, só positivos) no último subpasso.
    pub liquid_compression: f32,
    /// Densidade relativa máxima dos líquidos no último subpasso.
    pub liquid_density_max: f32,
    /// Temperatura média, °C.
    pub mean_temperature: f32,
    /// Temperatura máxima, °C.
    pub max_temperature: f32,
    /// Umidade média.
    pub mean_moisture: f32,
    /// Dano médio.
    pub mean_damage: f32,
    /// Eventos emitidos no último passo.
    pub events: u32,
    /// Alguma posição ou velocidade não finita (explosão numérica).
    pub non_finite: bool,
    /// Motor do último passo.
    pub motor: Motor,
    /// Partículas cuja lista de vizinhos encheu no último passo (ficaram as mais próximas).
    pub estouro_vizinhos: u32,
    /// Partículas com posição, velocidade ou temperatura não finita corrigidas no último passo.
    pub nan_corrigidos: u32,
    /// Subpassos das ilhas que pediram mais (igual a `substeps` se nenhuma pediu).
    pub subpassos_ilhas: u32,
}

/// A simulação.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sim {
    /// Configuração.
    pub config: SimConfig,
    /// Partículas.
    pub particles: Particles,
    /// Restrições.
    pub constraints: Constraints,
    /// Materiais (parâmetros físicos).
    pub materials: MaterialTable,
    /// Colisores estáticos.
    pub colliders: Vec<StaticCollider>,
    /// Campos de força.
    pub force_fields: Vec<ForceField>,
    /// Eventos do último passo.
    pub events: Vec<SimEvent>,
    /// Tempo simulado, s.
    pub time: f64,
    /// Passos dados.
    pub step_index: u64,
    /// Gerador determinístico.
    pub rng: DetRng,
    /// Grade de vizinhança das consultas (`neighbors_within`, raios), montada no fim de cada
    /// passo nas posições finais (cache, não serializado). O solver usa a grade em níveis
    /// própria (`solver::levels`).
    #[serde(skip)]
    pub grid: SpatialGrid,
    /// Alvos de partículas cinemáticas para o próximo passo (ver
    /// [`Sim::set_kinematic_target`]).
    #[serde(default)]
    pub kinematic_targets: BTreeMap<u32, Vec3>,
    /// Rotação atual de cada grupo de shape matching (partida a quente da extração de rotação;
    /// alinhada com `constraints.shape`).
    #[serde(default)]
    pub shape_rotations: Vec<Quat>,
    /// Colisores móveis deste passo (corpos rígidos): quem os cria os repõe antes de cada passo.
    #[serde(default)]
    pub moveis: Vec<ColisorMovel>,
    /// O que cada corpo de [`Sim::moveis`] recebeu das partículas no último passo aplicado, em ordem
    /// de chave.
    #[serde(default)]
    pub impulsos: Vec<ImpulsoColisor>,
    /// Motor do passo (CPU ou GPU) e como foi escolhido.
    #[serde(default)]
    pub motor: EstadoMotor,
    /// Avisos do último passo (troca de motor por erro).
    #[serde(default)]
    pub avisos: Vec<AvisoMotor>,
    /// Estado do sono.
    #[serde(default)]
    pub sono: EstadoSono,
    /// Subpassos pedidos por corpo (ver [`Sim::definir_subpassos`]).
    #[serde(default)]
    pub subpassos: BTreeMap<BodyId, u32>,
    /// Passo lançado na GPU e ainda não aplicado (ver [`crate::solver::voo`]).
    #[serde(default)]
    pub voo: Voo,
    /// Centros das posições locais do último passo (vazio perto da origem; ver [`crate::salas`]).
    #[serde(default, deserialize_with = "crate::formato::novo_na_4")]
    pub(crate) centros: Vec<Vec3>,
    /// Cache do solver (coloração, buffers; não serializado).
    #[serde(skip)]
    pub cache: SolverCache,
}

impl Sim {
    /// Nova simulação vazia.
    pub fn new(config: SimConfig) -> Self {
        let rng = DetRng::new(config.seed);
        Self {
            config,
            particles: Particles::default(),
            constraints: Constraints::default(),
            materials: MaterialTable::default(),
            colliders: Vec::new(),
            force_fields: Vec::new(),
            events: Vec::new(),
            time: 0.0,
            step_index: 0,
            rng,
            grid: SpatialGrid::new(0.1),
            kinematic_targets: BTreeMap::new(),
            shape_rotations: Vec::new(),
            moveis: Vec::new(),
            impulsos: Vec::new(),
            motor: EstadoMotor::default(),
            avisos: Vec::new(),
            sono: EstadoSono::default(),
            subpassos: BTreeMap::new(),
            voo: Voo::default(),
            centros: Vec::new(),
            cache: SolverCache::default(),
        }
    }

    /// Cria uma partícula. Se `desc.mass == 0`, a massa vem da densidade do material e do raio
    /// (volume de esfera, nos dois modos).
    pub fn spawn_particle(&mut self, mut desc: ParticleDesc) -> u32 {
        if desc.mass <= 0.0 && !desc.flags.contains(ParticleFlags::FIXED) {
            let rho = self.materials.get(desc.material).density;
            let r = desc.radius;
            let vol = 4.0 / 3.0 * std::f32::consts::PI * r * r * r;
            desc.mass = (rho * vol).max(1e-6);
        }
        if self.config.dim == Dim::D2 {
            desc.pos.z = self.config.plane_z;
            desc.vel.z = 0.0;
        }
        // partícula solta que nasce enterrada num colisor estático (água na encosta de um
        // barranco, solo na borda de uma região ativa, gota de chuva no telhado) sai dele já
        // aqui, só de posição: o solver resolveria a sobreposição num subpasso e ela partiria a
        // metros por segundo (1 cm em 1,7 ms ≈ 6 m/s). Partículas de corpo ficam onde estão
        // (mexer uma a uma deformaria a forma de repouso).
        if desc.body == crate::BodyId::NONE
            && !desc.flags.contains(ParticleFlags::FIXED)
            && !desc.flags.contains(ParticleFlags::NO_COLLIDE)
        {
            desc.pos = self.depenetrate_static(desc.pos, desc.radius);
        } else if desc.body != crate::BodyId::NONE {
            desc.flags.insert(ParticleFlags::POSTA);
        }
        self.particles.push(&desc)
    }

    /// Posição mais próxima de `p` em que uma esfera de raio `r` não entra em nenhum colisor
    /// estático (até 4 passadas; colisores em cantos podem pedir mais de uma).
    pub fn depenetrate_static(&self, mut p: Vec3, r: f32) -> Vec3 {
        if self.colliders.is_empty() {
            return p;
        }
        for _ in 0..4 {
            let mut mexeu = false;
            for c in &self.colliders {
                if c.shape.out_of_reach(p) {
                    continue;
                }
                let (d, n) = c.shape.signed_distance(p);
                if d < r {
                    p += n * (r - d);
                    mexeu = true;
                }
            }
            if self.config.dim == Dim::D2 {
                p.z = self.config.plane_z;
            }
            if !mexeu {
                break;
            }
        }
        p
    }

    /// Remove a partícula e as restrições que a usam.
    pub fn despawn_particle(&mut self, i: u32) {
        self.despawn_particles(&[i]);
    }

    /// Acrescenta uma restrição de distância e devolve o índice.
    pub fn add_distance(&mut self, c: DistanceConstraint) -> usize {
        self.constraints.distance.push(c);
        self.constraints.distance.len() - 1
    }

    /// Avança `n` passos.
    pub fn step_n(&mut self, n: u32) {
        for _ in 0..n {
            self.step();
        }
    }

    /// Avança um passo fixo (`config.dt`) com `config.substeps` subpassos (ou mais, se os
    /// subpassos adaptativos pedirem), na ordem de docs/CONTRACTS.md §3.
    ///
    /// Com o motor na GPU ([`crate::motor`]), o passo aplicado aqui foi lançado na chamada anterior e o
    /// próximo já sai lançado: o que se edita entre duas chamadas vale um passo depois (ver
    /// [`crate::solver::voo`]).
    pub fn step(&mut self) {
        self.step_observed(&mut |_| {});
    }

    /// Como [`Sim::step`], avisando `obs` no início de cada fase do passo (para medir o custo
    /// por fase de fora: o relógio fica com quem observa e o resultado é o mesmo de `step`). Na GPU
    /// só há começo e fim.
    pub fn step_observed(&mut self, obs: &mut dyn FnMut(solver::StepPhase)) {
        self.avisos.clear();
        self.escolher_motor();
        obs(solver::StepPhase::Begin);
        #[cfg(feature = "gpu")]
        let aplicado = crate::gpu::passo(self);
        // um snapshot tirado com a GPU traz o próximo passo pronto
        #[cfg(not(feature = "gpu"))]
        let aplicado = self.aplicar_voo();
        if aplicado {
            solver::build_public_grid(self);
            obs(solver::StepPhase::Done);
            return;
        }
        solver::step_observed(self, obs);
    }

    /// Aplica o passo lançado, se houver. `false`: não havia, ou a GPU falhou e a simulação passou
    /// para a CPU (o passo perdido é refeito por ela, na mesma chamada).
    pub(crate) fn aplicar_voo(&mut self) -> bool {
        match self.voo.tomar() {
            None => false,
            Some(Ok(r)) => {
                let gasto = solver::voo::aplicar(self, *r);
                #[cfg(feature = "gpu")]
                crate::gpu::reaproveitar(self, gasto);
                #[cfg(not(feature = "gpu"))]
                drop(gasto);
                true
            }
            Some(Err(causa)) => {
                self.motor_falhou(causa);
                false
            }
        }
    }

    /// Hash do estado dinâmico (posições, velocidades, temperatura, umidade, combustível,
    /// material, fase, dano, marcadores, massa, raio, restrições quebradas, músculos, rotações
    /// dos grupos, alvos cinemáticos, tempo e gerador), bit a bit.
    pub fn state_hash(&self) -> u64 {
        let mut hs = StateHasher::default();
        hs.write_u64(self.step_index);
        hs.write_u64(self.time.to_bits());
        for s in self.rng.state() {
            hs.write_u64(s);
        }
        let p = &self.particles;
        hs.write_u64(p.len() as u64);
        for i in 0..p.len() {
            hs.write_u32(p.flags[i].0);
            if p.flags[i].contains(ParticleFlags::DEAD) {
                continue;
            }
            for v in [p.pos[i], p.vel[i], p.prev[i]].iter().chain(p.resto.get(i)) {
                hs.write_f32(v.x);
                hs.write_f32(v.y);
                hs.write_f32(v.z);
            }
            hs.write_f32(p.inv_mass[i]);
            hs.write_f32(p.radius[i]);
            hs.write_f32(p.temperature[i]);
            hs.write_f32(p.moisture[i]);
            hs.write_f32(p.fuel[i]);
            hs.write_f32(p.damage[i]);
            hs.write_u32(p.material[i].0 as u32);
            hs.write_u32(p.phase[i] as u32);
            hs.write_u32(p.body[i].0);
        }
        let c = &self.constraints;
        hs.write_u64(c.distance.len() as u64);
        for d in &c.distance {
            hs.write_u32(d.broken as u32);
        }
        hs.write_u64(c.shape.len() as u64);
        for g in &c.shape {
            hs.write_u32(g.particles.len() as u32);
        }
        for q in &self.shape_rotations {
            for v in q.to_array() {
                hs.write_f32(v);
            }
        }
        for m in &c.muscle {
            hs.write_f32(m.activation);
            hs.write_f32(m.tension);
            hs.write_f32(m.length);
        }
        for c in &self.centros {
            for v in c.to_array() {
                hs.write_f32(v);
            }
        }
        for (i, t) in &self.kinematic_targets {
            hs.write_u32(*i);
            hs.write_f32(t.x);
            hs.write_f32(t.y);
            hs.write_f32(t.z);
        }
        hs.finish()
    }

    /// Métricas de massa, energia, estado e do último passo.
    pub fn metrics(&self) -> SimMetrics {
        let p = &self.particles;
        let st = self.cache.stats();
        let mut m = SimMetrics {
            particles: p.alive_count() as u32,
            constraints: self.constraints.count() as u32,
            broken: self.constraints.broken_count() as u32,
            breaks_last_step: st.breaks,
            shape_groups: self.constraints.shape.len() as u32,
            substeps: st.substeps,
            colors: st.colors,
            contacts: st.contacts,
            grid_builds: st.grid_builds,
            liquid_compression: st.density_error,
            liquid_density_max: st.density_max,
            events: self.events.len() as u32,
            motor: st.motor,
            estouro_vizinhos: st.estouro_vizinhos,
            nan_corrigidos: st.nan_corrigidos,
            subpassos_ilhas: st.subpassos_ilhas,
            ..Default::default()
        };
        let gy = -self.config.gravity.y as f64;
        let mut momentum = glam::DVec3::ZERO;
        let mut t_sum = 0.0f64;
        let mut m_sum = 0.0f64;
        let mut d_sum = 0.0f64;
        let mut n_alive = 0u32;
        m.max_temperature = f32::NEG_INFINITY;
        for i in p.alive() {
            let k = i as usize;
            n_alive += 1;
            t_sum += p.temperature[k] as f64;
            m_sum += p.moisture[k] as f64;
            d_sum += p.damage[k] as f64;
            m.max_temperature = m.max_temperature.max(p.temperature[k]);
            if !(p.pos[k].is_finite() && p.vel[k].is_finite()) {
                m.non_finite = true;
            }
            if p.flags[k].contains(ParticleFlags::SLEEPING) {
                m.sleeping += 1;
            }
            match p.phase[k] {
                crate::material::Phase::Liquid => m.liquid += 1,
                crate::material::Phase::Gas => m.gas += 1,
                crate::material::Phase::Solid => {}
            }
            if p.inv_mass[k] <= 0.0 {
                continue;
            }
            let mass = 1.0 / p.inv_mass[k] as f64;
            m.total_mass += mass;
            m.kinetic_energy += 0.5 * mass * p.vel[k].length_squared() as f64;
            m.potential_energy += mass * gy * p.pos[k].y as f64;
            let c = self.materials.get(p.material[k]).specific_heat as f64;
            m.thermal_energy += mass * c * p.temperature[k] as f64;
            momentum += p.vel[k].as_dvec3() * mass;
            m.max_speed = m.max_speed.max(p.vel[k].length());
        }
        if n_alive > 0 {
            m.mean_temperature = (t_sum / n_alive as f64) as f32;
            m.mean_moisture = (m_sum / n_alive as f64) as f32;
            m.mean_damage = (d_sum / n_alive as f64) as f32;
        } else {
            m.max_temperature = 0.0;
        }
        m.momentum = momentum.as_vec3();
        m
    }

    /// Partículas vivas dentro da caixa, em ordem crescente.
    pub fn particles_in(&self, region: &Aabb) -> Vec<u32> {
        self.particles
            .alive()
            .filter(|&i| region.contains(self.particles.pos[i as usize]))
            .collect()
    }

    /// Massa total de um material dentro da caixa, kg.
    pub fn material_mass_in(&self, region: &Aabb, material: MaterialId) -> f32 {
        self.particles_in(region)
            .into_iter()
            .filter(|&i| self.particles.material[i as usize] == material)
            .map(|i| {
                let w = self.particles.inv_mass[i as usize];
                if w > 0.0 { 1.0 / w } else { 0.0 }
            })
            .sum()
    }

    /// Energia térmica total (relativa a 0 °C), incluindo partículas fixas (cuja capacidade
    /// térmica vem da densidade do material e do raio), J.
    pub fn total_thermal_energy(&self) -> f64 {
        solver::thermal::total_thermal_energy(self)
    }

    /// Estatísticas do último passo do solver.
    pub fn step_stats(&self) -> solver::StepStats {
        self.cache.stats()
    }
}
