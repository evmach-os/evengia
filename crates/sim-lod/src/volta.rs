//! A volta do material solto ao `Sim` do mundo, calculada fora do passo: quem chama tira as regiões do nível
//! reduzido, guarda aqui uma cópia do que há em volta e põe o resultado no mundo num passo marcado.

use crate::reduced::{ReducedRegion, empty_like};
use crate::separar::separar_soltas;
use crate::summary::PreservedSet;
use materials::MaterialRegistry;
use sim_core::{BodyId, ParticleDesc, ParticleFlags, Phase, Sim, Vec3};

/// O que a conta precisa, copiado do mundo: o resultado só depende disto.
pub struct Volta {
    palco: Sim,
    registro: MaterialRegistry,
    regioes: Vec<ReducedRegion>,
}

impl Volta {
    /// Copia de `sim` os colisores e as partículas em volta de `regioes`, estas onde devem estar daqui a
    /// `adiante` segundos.
    pub fn nova(
        sim: &Sim,
        registro: &MaterialRegistry,
        regioes: Vec<ReducedRegion>,
        adiante: f32,
    ) -> Self {
        let mut config = sim.config.clone();
        config.auto_compact = false;
        let mut palco = empty_like(sim, config);
        palco.moveis = sim.moveis.clone();
        let caixas: Vec<(Vec3, Vec3)> = (regioes.iter())
            .map(|r| {
                let p = &r.sim.particles;
                let (mut min, mut max, mut maior) = (Vec3::INFINITY, Vec3::NEG_INFINITY, 0.0f32);
                for i in p.alive().map(|i| i as usize) {
                    min = min.min(p.pos[i]);
                    max = max.max(p.pos[i]);
                    maior = maior.max(p.radius[i]);
                }
                let folga = Vec3::splat(8.0 * maior);
                (min - folga, max + folga)
            })
            .collect();
        let p = &sim.particles;
        for k in p.alive().map(|i| i as usize) {
            let x = p.pos[k] + p.vel[k] * adiante;
            let perto = (caixas.iter()).any(|(a, b)| x.cmpge(*a).all() && x.cmple(*b).all());
            if !perto || p.phase[k] == Phase::Gas {
                continue;
            }
            palco.spawn_particle(ParticleDesc {
                pos: x,
                vel: Vec3::ZERO,
                mass: 1.0 / p.inv_mass[k].max(1e-9),
                radius: p.radius[k],
                material: p.material[k],
                temperature: p.temperature[k],
                moisture: p.moisture[k],
                fuel: 0.0,
                phase: p.phase[k],
                body: BodyId::NONE,
                flags: ParticleFlags::NONE,
            });
        }
        Self {
            palco,
            registro: registro.clone(),
            regioes,
        }
    }

    /// Separa de novo `volta`, já calculada, do que andou para o lugar dela. `antes` como em [`Self::calcular`].
    pub fn acertar<'a>(
        mut self,
        antes: impl Iterator<Item = &'a PreservedSet>,
        volta: &PreservedSet,
    ) -> PreservedSet {
        for s in antes {
            s.restore(&mut self.palco, &self.registro);
        }
        let ids = volta.restore(&mut self.palco, &self.registro);
        let no_lugar: Vec<(u32, bool)> = ids.iter().map(|&i| (i, false)).collect();
        separar_soltas(&mut self.palco, &no_lugar);
        PreservedSet::capture(&self.palco, &self.registro, &ids)
    }

    /// Redivide, separa e assenta. `antes` = o que voltou de outras regiões e ainda não está no mundo.
    pub fn calcular<'a>(mut self, antes: impl Iterator<Item = &'a PreservedSet>) -> PreservedSet {
        for s in antes {
            s.restore(&mut self.palco, &self.registro);
        }
        let mut voltaram = Vec::new();
        for r in self.regioes {
            let (set, _, andaram) = r.into_captured(&self.registro);
            let ids = set.restore(&mut self.palco, &self.registro);
            voltaram.extend(ids.into_iter().zip(andaram));
        }
        separar_soltas(&mut self.palco, &voltaram);
        let ids: Vec<u32> = voltaram.iter().map(|v| v.0).collect();
        PreservedSet::capture(&self.palco, &self.registro, &ids)
    }
}
