//! Quem encosta no chão, visto de cima: pés, pneus e corpos. Só lê o mundo.

use super::{RigidosExtension, TipoCorpo, formas};
use crate::scene::{EntityKind, SceneEntity};
use glam::{Vec2, Vec3};

/// Meia largura do pneu em relação ao raio.
const PNEU: f32 = 0.32;

/// Parte de um corpo perto do chão.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Apoio {
    /// Ponto mais baixo, no meio da parte.
    pub base: Vec3,
    /// Metade da largura e do comprimento, m.
    pub meia: Vec2,
    /// Rumo do lado comprido, no plano do chão.
    pub eixo: Vec2,
    /// Velocidade, m/s.
    pub velocidade: Vec3,
    /// Peso que passa por ela, kg.
    pub massa: f32,
    /// É um pneu.
    pub roda: bool,
}

impl RigidosExtension {
    /// Massa do personagem, do veículo ou do corpo, kg.
    pub(crate) fn massa(&self, id: &str) -> Option<f32> {
        let e = self.estado.as_ref()?.entes.get(id)?;
        (e.massa > 0.0).then_some(e.massa)
    }

    /// Pneus no chão e partes de personagens e de corpos soltos, na ordem dos ids. Quem está suspenso fica de fora.
    /// `def` = definição viva de uma entidade.
    pub(crate) fn no_chao<'a>(&self, def: impl Fn(&str) -> Option<&'a SceneEntity>) -> Vec<Apoio> {
        let mut v = Vec::new();
        let Some(est) = &self.estado else {
            return v;
        };
        for (id, e) in &est.entes {
            if e.suspenso || e.encaixe.is_some() || e.tipo == TipoCorpo::Estatico {
                continue;
            }
            if let Some(carro) = &e.veiculo {
                let massa = e.massa / carro.rodas.len().max(1) as f32;
                let frente = Vec2::new(e.velocidade.x, e.velocidade.z).normalize_or(Vec2::X);
                let rodas = match def(id).map(|d| &d.kind) {
                    Some(EntityKind::Modelo(m)) => m.veiculo.as_ref().map(|v| &v.rodas),
                    _ => None,
                };
                for (r, d) in carro.rodas.iter().zip(rodas.into_iter().flatten()) {
                    if r.no_chao {
                        let meia = d.raio * e.pose.scale.y.abs() * PNEU;
                        v.push(Apoio {
                            base: r.contato,
                            meia: Vec2::new(meia, meia * 1.4),
                            eixo: frente,
                            velocidade: e.velocidade,
                            massa,
                            roda: true,
                        });
                    }
                }
            }
            for p in &e.partes {
                let b = formas::no_mundo(p, &e.pose).aabb();
                let (meio, lado) = (b.center(), (b.max - b.min) * 0.5);
                let comprido_em_x = lado.x > lado.z;
                v.push(Apoio {
                    base: meio.with_y(b.min.y),
                    meia: Vec2::new(lado.x.min(lado.z), lado.x.max(lado.z)),
                    eixo: if comprido_em_x { Vec2::X } else { Vec2::Y },
                    velocidade: e.velocidade,
                    massa: e.massa,
                    roda: false,
                });
            }
        }
        v
    }
}
