//! Folhas do `Sim`: poucas formas de tufo, repetidas por instância, com uma pose por partícula.

use super::{Ctx, Saida, vertices_neutros};
use crate::extract::geometria;
use crate::scene::{Finish, ObjetoCena, ParticleKind, Pose, VisualMesh, VisualMeshKind};
use glam::{Quat, Vec3};
use rayon::prelude::*;
use sim_core::Aabb;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Formas de tufo por tamanho.
const VARIACOES: u32 = 10;

/// Lado das células que agrupam as folhas para o descarte, m.
const CELULA: f32 = 6.0;

/// A partir desta distância, m, o tufo tem menos cartões.
const LONGE: f32 = 40.0;

/// Passo do raio das formas, m.
const PASSO_RAIO: f32 = 0.0025;

/// Grupo: célula, tamanho e variação.
type Grupo = ([i16; 3], u16, u16);

#[derive(Default)]
pub(super) struct Folhas {
    formas: BTreeMap<(u16, u16, bool), Arc<VisualMesh>>,
    /// Folhas do último quadro (assinatura dos índices) e a ordem por grupo.
    assinatura: u64,
    ordem: Vec<(Grupo, u32)>,
    lista: Vec<u32>,
}

fn forma(raio: u16, variacao: u16, longe: bool) -> VisualMesh {
    let r = f32::from(raio) * PASSO_RAIO;
    let tam = (r * 7.0).clamp(0.06, 0.2);
    let (n, tam) = if longe { (3, tam * 1.45) } else { (7, tam) };
    let g = geometria::tufo(n, tam, r * 3.0, u32::from(variacao) + 1);
    let v = vertices_neutros(&g).collect();
    VisualMesh::nova(VisualMeshKind::Folhagem, v, Vec::new(), g.t)
}

impl Folhas {
    pub(super) fn extrair(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>) {
        self.lista.clear();
        let mut h = 0x9e37_79b9_7f4a_7c15u64;
        for (r, &i) in c.indices.iter().enumerate() {
            if !s.cena.covered[r]
                && c.particulas[r].kind == ParticleKind::Solido
                && c.acabamento(i) == Finish::Folha
            {
                super::fnv(&mut h, u64::from(i));
                self.lista.push(i);
            }
        }
        if self.lista.is_empty() {
            self.ordem.clear();
            self.assinatura = 0;
            return;
        }
        if self.assinatura != h {
            self.assinatura = h;
            self.ordem.clear();
            self.ordem.extend(self.lista.iter().map(|&i| {
                let q = (c.pos(i) / CELULA).floor();
                let raio = (c.raio(i).max(0.005) / PASSO_RAIO).round() as u16;
                (
                    (
                        [q.x as i16, q.y as i16, q.z as i16],
                        raio,
                        (i % VARIACOES) as u16,
                    ),
                    i,
                )
            }));
            self.ordem.par_sort_unstable();
        }
        let ini = s.cena.poses.len();
        s.cena.poses.par_extend(
            self.ordem
                .par_iter()
                .with_min_len(256)
                .map(|&(_, i)| c.vestir(Pose::rigida(Quat::IDENTITY, c.pos(i)), i, 1.0)),
        );
        let mut k = 0;
        for grupo in self.ordem.chunk_by(|a, b| a.0 == b.0) {
            let (_, raio, variacao) = grupo[0].0;
            let poses = ini + k..ini + k + grupo.len();
            k += grupo.len();
            let mut b = Aabb::EMPTY;
            let mut destaque = false;
            for p in &s.cena.poses[poses.clone()] {
                b.grow(Vec3::new(p.linhas[0][3], p.linhas[1][3], p.linhas[2][3]));
                destaque |= p.params[3] > 0.5;
            }
            let folga = Vec3::splat(f32::from(raio) * PASSO_RAIO * 3.0 + 0.3);
            let limites = Aabb::new(b.min - folga, b.max + folga);
            let longe = c.distancia(&limites) > LONGE;
            let malha = self
                .formas
                .entry((raio, variacao, longe))
                .or_insert_with(|| Arc::new(forma(raio, variacao, longe)))
                .clone();
            s.stats.triangles += malha.indices().len() / 3 * grupo.len();
            s.cena.objetos.push(ObjetoCena {
                malha,
                poses: poses.start as u32..poses.end as u32,
                instancias: grupo.len() as u32,
                indices: 0,
                limites,
                destaque,
            });
        }
        s.stats.leaves += self.ordem.len();
        for &i in &self.lista {
            s.cobrir(c, i);
        }
    }
}
