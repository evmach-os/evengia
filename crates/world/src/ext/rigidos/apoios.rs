//! Quem encosta no chão, visto de cima: pés, pneus e corpos. Só lê o mundo.

use super::{RigidosExtension, TipoCorpo, formas};
use crate::scene::{EntityKind, SceneEntity};
use glam::Vec3;
use sim_core::{Collider, Transform};

/// Meia largura do pneu em relação ao raio.
const PNEU: f32 = 0.32;

/// Parte de um corpo perto do chão: um segmento com raio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Apoio {
    /// Pontas, no ponto mais baixo da parte.
    pub pontas: [Vec3; 2],
    /// Metade da largura, m.
    pub raio: f32,
    /// Área em que o peso se apoia, m².
    pub area: f32,
    /// Velocidade da parte, e não a do corpo: a perna vai e volta, m/s.
    pub velocidade: Vec3,
    /// Velocidade do corpo inteiro: é para lá que a folha deita, mesmo com o pé parado no chão, m/s.
    pub leva: Vec3,
    /// Peso que passa por ela, kg.
    pub massa: f32,
    /// É um pneu.
    pub roda: bool,
    /// É um pé: o que avança rente ao chão carrega a perna e prensa também.
    pub pe: bool,
}

/// A parte de baixo de uma forma no mundo: pontas e meia largura. A forma como ela é, e não a caixa em volta dela, que
/// cresce quando o corpo gira.
fn embaixo(f: &Collider) -> ([Vec3; 2], f32) {
    match f {
        Collider::Capsule { a, b, radius } => {
            // deitada, o comprimento todo; em pé, só a ponta de baixo
            let (a, b) = if a.y <= b.y { (*a, *b) } else { (*b, *a) };
            let b = if b.y - a.y > *radius { a } else { b };
            ([a, b].map(|p| p - Vec3::Y * *radius), *radius)
        }
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            let eixos = [Vec3::X, Vec3::Y, Vec3::Z].map(|e| *rotation * e);
            // o eixo mais em pé dá a altura; os outros dois, a sola
            let k = (0..3)
                .max_by(|a, b| eixos[*a].y.abs().total_cmp(&eixos[*b].y.abs()))
                .unwrap_or(1);
            let (m, n) = ((k + 1) % 3, (k + 2) % 3);
            let (longo, curto) = if half[m] >= half[n] { (m, n) } else { (n, m) };
            let alto: f32 = (0..3).map(|e| half[e] * eixos[e].y.abs()).sum();
            let meio = *center - Vec3::Y * alto;
            let v = (eixos[longo] * (half[longo] - half[curto])).with_y(0.0);
            ([meio - v, meio + v], half[curto])
        }
        outra => {
            let b = outra.aabb();
            let lado = (b.max - b.min) * 0.5;
            let meio = b.center().with_y(b.min.y);
            let sobra = Vec3::new((lado.x - lado.z).max(0.0), 0.0, (lado.z - lado.x).max(0.0));
            ([meio - sobra, meio + sobra], lado.x.min(lado.z))
        }
    }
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
                let frente = (e.pose.rotation * Vec3::NEG_Z)
                    .with_y(0.0)
                    .normalize_or(Vec3::NEG_Z);
                let rodas = match def(id).map(|d| &d.kind) {
                    Some(EntityKind::Modelo(m)) => m.veiculo.as_ref().map(|v| &v.rodas),
                    _ => None,
                };
                for (r, d) in carro.rodas.iter().zip(rodas.into_iter().flatten()) {
                    if r.no_chao {
                        let meia = d.raio * e.pose.scale.y.abs() * PNEU;
                        v.push(Apoio {
                            pontas: [-0.4, 0.4].map(|u| r.contato + frente * (meia * u)),
                            raio: meia,
                            area: 4.0 * meia * meia * 1.4,
                            velocidade: e.velocidade,
                            leva: e.velocidade,
                            massa,
                            roda: true,
                            pe: false,
                        });
                    }
                }
            }
            // a pose da física, e não a do desenho: os pés de um personagem já estão na orientação do mundo, e girá-los com
            // ele marcaria a grama do lado em que ninguém pisou; as partes já trazem a escala
            let Some(corpo) = e.corpo.and_then(|c| est.mundo.estado(c)) else {
                continue;
            };
            let pose = Transform {
                translation: corpo.posicao,
                rotation: corpo.rotacao,
                scale: Vec3::ONE,
            };
            let proprias = est.passos.get(id);
            for (k, p) in e.partes.iter().enumerate() {
                // de quem tem pés, são eles que marcam: tronco, pé, canela, pé, canela...
                if proprias.is_some() && k % 2 == 0 {
                    continue;
                }
                let (pontas, raio) = embaixo(&formas::no_mundo(p, &pose));
                let propria = proprias.and_then(|x| x.velocidades.get(k));
                v.push(Apoio {
                    pontas,
                    raio,
                    area: 4.0 * raio * (raio + (pontas[1] - pontas[0]).with_y(0.0).length() * 0.5),
                    leva: e.velocidade,
                    velocidade: propria.map_or(e.velocidade, |x| {
                        x.0 + x.1.cross(pontas[0] - pose.translation)
                    }),
                    massa: e.massa,
                    roda: false,
                    pe: proprias.is_some(),
                });
            }
        }
        v
    }
}
