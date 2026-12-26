//! Interpolação visual entre os dois últimos estados da simulação.
//!
//! A simulação avança em passos de 2 a 100 ms (ver `world::ritmo`) e os quadros saem no ritmo
//! da tela. Quem lê os quadros publicados interpola pelo [`QuadroPar`] (`alpha`, `particula`,
//! `pose`). Ferramentas que ainda leem o [`World`] usam as funções daqui: o [`ExtractCache`]
//! publica os quadros por conta própria e guarda o par.

use super::ExtractCache;
use glam::Vec3;
use world::quadro::RitmoQuadro;
use world::{SceneGame, World};

impl ExtractCache {
    /// Publica o estado atual do mundo no par do cache. Chame antes de montar a câmera do quadro
    /// para ela seguir as posições interpoladas.
    pub fn sync_interpolation<G: SceneGame>(&mut self, world: &World<G>) {
        self.publicador
            .publicar(world, RitmoQuadro::default(), None);
        self.par = self.publicador.vitrine().par();
    }

    /// Há um par de passos consecutivos para interpolar no estado atual do mundo.
    pub fn interpolation_ready<G: SceneGame>(&self, world: &World<G>) -> bool {
        self.par.interpolavel() && self.par.atual.passo == world.sim.step_index
    }

    /// Posição interpolada da partícula `i` (a atual quando não há como interpolar).
    pub fn interpolated_position<G: SceneGame>(
        &self,
        world: &World<G>,
        i: u32,
        alpha: f32,
    ) -> Vec3 {
        if self.interpolation_ready(world) && (i as usize) < self.par.atual.particulas.len() {
            self.par.particula(i, alpha)
        } else {
            world.sim.particles.pos[i as usize]
        }
    }

    /// Deslocamento médio (interpolado − atual) das partículas dadas: soma-se à posição atual
    /// de uma entidade para segui-la no quadro interpolado.
    pub fn interpolation_offset<G: SceneGame>(
        &self,
        world: &World<G>,
        particulas: &[u32],
        alpha: f32,
    ) -> Vec3 {
        if !self.interpolation_ready(world) || alpha == 1.0 {
            return Vec3::ZERO;
        }
        let q = &self.par.atual.particulas;
        let mut soma = Vec3::ZERO;
        let mut n = 0u32;
        for &i in particulas {
            if q.viva(i) {
                soma += self.par.particula(i, alpha) - q.pos[i as usize];
                n += 1;
            }
        }
        if n == 0 { Vec3::ZERO } else { soma / n as f32 }
    }
}
