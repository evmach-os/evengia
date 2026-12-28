//! Armazenamento das partículas (estrutura de arrays).

use crate::material::{MaterialId, Phase};
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Id do corpo ao qual a partícula pertence. `BodyId::NONE` (0) = nenhum.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct BodyId(pub u32);

impl BodyId {
    /// Nenhum corpo.
    pub const NONE: Self = Self(0);

    /// É um corpo de verdade.
    pub fn is_some(self) -> bool {
        self.0 != 0
    }
}

/// Marcadores de partícula (bits).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParticleFlags(pub u32);

impl ParticleFlags {
    /// Sem marcadores.
    pub const NONE: Self = Self(0);
    /// Slot livre (partícula removida).
    pub const DEAD: Self = Self(1 << 0);
    /// Presa no lugar (massa infinita).
    pub const FIXED: Self = Self(1 << 1);
    /// Movida por fora (animação, editor); o solver não integra, só usa como obstáculo.
    pub const KINEMATIC: Self = Self(1 << 2);
    /// Em combustão.
    pub const BURNING: Self = Self(1 << 3);
    /// Não colide com partículas do mesmo corpo.
    pub const NO_SELF_COLLIDE: Self = Self(1 << 4);
    /// Dormindo (parada; acorda com contato).
    pub const SLEEPING: Self = Self(1 << 5);
    /// Identidade preservada na troca de nível de detalhe.
    pub const IMPORTANT: Self = Self(1 << 6);
    /// Não colide com nada (ex.: marcador).
    pub const NO_COLLIDE: Self = Self(1 << 7);
    /// Granular que escoa como líquido (lama, lodo). Mantido pelo solver com histerese: entra em
    /// [`crate::FLUIDITY_LIQUID`] e só sai abaixo de [`crate::material::FLUIDITY_SOLID`].
    pub const FLUIDA: Self = Self(1 << 8);
    /// Fica no `Sim` em que está: os níveis de detalhe não a recolhem (a água de um rio em volta do jogador e o que
    /// ela leva). Quem a pôs é que a tira.
    pub const MANTIDA: Self = Self(1 << 9);
    /// É de um corpo rígido em que algo rápido bateu há pouco: por quantos passos ele ainda acompanha os subpassos da
    /// batida (4 bits) e quantos são, de 4 em 4 (4 bits). Quem põe, gasta e tira é o solver.
    pub const BATIDA: Self = Self(0xFF << Self::BATIDA_EM);
    /// Primeiro bit de [`Self::BATIDA`].
    pub const BATIDA_EM: u32 = 10;
    /// Foi posta onde está (criada, editada, região despertada), e não chegou lá andando: se estiver dentro de um
    /// colisor parado, sair dele não lhe dá velocidade. Daqui para cima, os subpassos que ainda faltam para a marca
    /// acabar (1 s); com todos os bits ligados, o solver ainda não conferiu se ela está dentro de algum.
    ///
    /// Limite conhecido: um colisor criado em cima de um corpo que já existia não marca o corpo, e ele sai como de um
    /// contato qualquer.
    pub const POSTA: Self = Self(0xFFF << Self::SAINDO);
    /// Primeiro bit de [`Self::POSTA`].
    pub const SAINDO: u32 = 20;

    /// Foi posta dentro de outro corpo sólido e ainda não saiu: os dois se afastam devagar, em vez de a sobreposição
    /// virar velocidade. Só existe junto com [`Self::POSTA`] e acaba com ela. A peça que se parte de um corpo rígido
    /// nasce com as duas marcas inteiras, e o prazo só começa quando ela sai de dentro das outras dele.
    pub const ENTRE: Self = Self(1 << 18);
    /// Folha ou galho de arbusto: cede a quem passa por dentro. Os corpos rígidos a empurram, mas não se apoiam
    /// nela nem esbarram nela. A que está presa ao chão continua firme.
    pub const RAMAGEM: Self = Self(1 << 19);

    /// Tem todos os bits de `other`.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Liga os bits.
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Desliga os bits.
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// União.
    pub fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Descrição de uma partícula nova.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleDesc {
    /// Posição, m.
    pub pos: Vec3,
    /// Velocidade, m/s.
    pub vel: Vec3,
    /// Massa, kg (0 = calculada pela densidade do material e o raio).
    pub mass: f32,
    /// Raio, m.
    pub radius: f32,
    /// Material.
    pub material: MaterialId,
    /// Temperatura, °C.
    pub temperature: f32,
    /// Umidade, 0..1.
    pub moisture: f32,
    /// Combustível restante, kg.
    pub fuel: f32,
    /// Fase.
    pub phase: Phase,
    /// Corpo dono.
    pub body: BodyId,
    /// Marcadores.
    pub flags: ParticleFlags,
}

impl Default for ParticleDesc {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            vel: Vec3::ZERO,
            mass: 0.0,
            radius: 0.05,
            material: MaterialId::UNKNOWN,
            temperature: crate::DEFAULT_AMBIENT_C,
            moisture: 0.0,
            fuel: 0.0,
            phase: Phase::Solid,
            body: BodyId::NONE,
            flags: ParticleFlags::NONE,
        }
    }
}

/// Partículas em estrutura de arrays. O índice é o id da partícula; slots mortos
/// (`ParticleFlags::DEAD`) são reaproveitados de forma determinística (pilha `free`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Particles {
    /// Posição atual, m.
    pub pos: Vec<Vec3>,
    /// Posição no início do subpasso (XPBD).
    pub prev: Vec<Vec3>,
    /// Velocidade, m/s.
    pub vel: Vec<Vec3>,
    /// Inverso da massa (0 = fixa).
    pub inv_mass: Vec<f32>,
    /// Raio, m.
    pub radius: Vec<f32>,
    /// Material.
    pub material: Vec<MaterialId>,
    /// Temperatura, °C.
    pub temperature: Vec<f32>,
    /// Umidade, 0..1.
    pub moisture: Vec<f32>,
    /// Combustível restante, kg.
    pub fuel: Vec<f32>,
    /// Fase.
    pub phase: Vec<Phase>,
    /// Dano acumulado, 0..1.
    pub damage: Vec<f32>,
    /// Corpo dono.
    pub body: Vec<BodyId>,
    /// Marcadores.
    pub flags: Vec<ParticleFlags>,
    /// Slots livres (pilha).
    pub free: Vec<u32>,
    /// Slots ocupados por partículas novas desde o último passo.
    #[serde(default)]
    pub(crate) nascidas: Vec<u32>,
    /// Longe da origem, o que falta em `pos` para a posição exata do solver, m (vazio perto dela; ver
    /// [`crate::salas`]). Quem muda `pos` não precisa mexer aqui.
    #[serde(default, deserialize_with = "crate::formato::novo_na_4")]
    pub(crate) resto: Vec<Vec3>,
    /// Muda a cada partícula criada ou removida (a grade de consultas sabe se está em dia).
    #[serde(skip)]
    pub(crate) versao: u64,
}

impl Particles {
    /// Quantidade de slots (vivos + mortos).
    pub fn len(&self) -> usize {
        self.pos.len()
    }

    /// Sem slots.
    pub fn is_empty(&self) -> bool {
        self.pos.is_empty()
    }

    /// Quantidade de partículas vivas.
    pub fn alive_count(&self) -> usize {
        self.pos.len() - self.free.len()
    }

    /// O slot `i` tem partícula viva.
    pub fn is_alive(&self, i: u32) -> bool {
        (i as usize) < self.flags.len() && !self.flags[i as usize].contains(ParticleFlags::DEAD)
    }

    /// A partícula escoa: líquido, ou granular encharcado (lama, lodo).
    #[inline]
    pub fn escoa(&self, i: u32) -> bool {
        let k = i as usize;
        self.is_alive(i)
            && (self.phase[k] == Phase::Liquid || self.flags[k].contains(ParticleFlags::FLUIDA))
    }

    /// Massa da partícula `i` (infinito se fixa).
    pub fn mass(&self, i: u32) -> f32 {
        let w = self.inv_mass[i as usize];
        if w > 0.0 { 1.0 / w } else { f32::INFINITY }
    }

    /// Índices vivos em ordem crescente.
    pub fn alive(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.pos.len() as u32).filter(move |&i| self.is_alive(i))
    }

    /// Insere uma partícula (massa já resolvida em `desc.mass` > 0, ou 0 para fixa) e devolve o índice.
    pub fn push(&mut self, desc: &ParticleDesc) -> u32 {
        self.versao += 1;
        let inv_mass = if desc.flags.contains(ParticleFlags::FIXED) || desc.mass <= 0.0 {
            0.0
        } else {
            1.0 / desc.mass
        };
        if let Some(i) = self.free.pop() {
            let k = i as usize;
            self.pos[k] = desc.pos;
            self.prev[k] = desc.pos;
            self.vel[k] = desc.vel;
            self.inv_mass[k] = inv_mass;
            self.radius[k] = desc.radius;
            self.material[k] = desc.material;
            self.temperature[k] = desc.temperature;
            self.moisture[k] = desc.moisture;
            self.fuel[k] = desc.fuel;
            self.phase[k] = desc.phase;
            self.damage[k] = 0.0;
            self.body[k] = desc.body;
            self.flags[k] = desc.flags;
            if let Some(r) = self.resto.get_mut(k) {
                *r = Vec3::ZERO;
            }
            self.nascidas.push(i);
            i
        } else {
            self.pos.push(desc.pos);
            self.prev.push(desc.pos);
            self.vel.push(desc.vel);
            self.inv_mass.push(inv_mass);
            self.radius.push(desc.radius);
            self.material.push(desc.material);
            self.temperature.push(desc.temperature);
            self.moisture.push(desc.moisture);
            self.fuel.push(desc.fuel);
            self.phase.push(desc.phase);
            self.damage.push(0.0);
            self.body.push(desc.body);
            self.flags.push(desc.flags);
            let i = (self.pos.len() - 1) as u32;
            self.nascidas.push(i);
            i
        }
    }

    /// Remove a partícula `i` (o slot vira livre). Restrições que a usam devem ser removidas
    /// por quem chamou (ver `Sim::despawn_particle`).
    pub fn kill(&mut self, i: u32) {
        let k = i as usize;
        if k < self.flags.len() && !self.flags[k].contains(ParticleFlags::DEAD) {
            self.versao += 1;
            self.flags[k] = ParticleFlags::DEAD;
            self.inv_mass[k] = 0.0;
            self.vel[k] = Vec3::ZERO;
            self.body[k] = BodyId::NONE;
            self.free.push(i);
        }
    }
}
