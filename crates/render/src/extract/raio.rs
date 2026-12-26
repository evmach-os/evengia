//! Raio contra os modelos com corpo rígido do quadro: a câmera de terceira pessoa não atravessa
//! parede nem móvel feitos de malha.

use crate::hibridos::{globais_dos_nos, transformar_caixa};
use glam::{Mat4, Vec3};
use sim_core::Aabb;
use world::quadro::{InstanciaModelo, QuadroMundo};

/// Entrada do raio na caixa, em 0..max.
fn na_caixa(o: Vec3, inv: Vec3, max: f32, b: &Aabb) -> Option<f32> {
    let (a, c) = ((b.min - o) * inv, (b.max - o) * inv);
    let perto = a.min(c).max_element().max(0.0);
    let longe = a.max(c).min_element().min(max);
    (perto <= longe).then_some(perto)
}

/// Distância até o triângulo (dos dois lados).
fn no_triangulo(o: Vec3, d: Vec3, t: [Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 {
        return None;
    }
    let s = o - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let t = e2.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t >= 0.0).then_some(t)
}

fn solido(m: &InstanciaModelo) -> bool {
    m.visivel && m.def.personagem.is_none() && m.def.fisica.as_ref().is_some_and(|f| !f.sensor)
}

/// Acerto do raio num modelo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct AcertoNoModelo {
    /// Distância, em comprimentos de `dir`.
    pub t: f32,
    /// Normal da face, unitária, contra o raio.
    pub normal: Vec3,
    /// Entidade (índice em `EntidadesQuadro::lista`).
    pub entidade: u32,
}

/// Distância do primeiro acerto em 0..max. `seguido` = entidade que o raio atravessa.
pub(super) fn nos_modelos(
    q: &QuadroMundo,
    origem: Vec3,
    dir: Vec3,
    max: f32,
    seguido: &str,
) -> Option<f32> {
    acerto_nos_modelos(q, origem, dir, max, seguido).map(|a| a.t)
}

/// Primeiro acerto em 0..max. Usa a malha de colisão do modelo quando ela existe; senão, a visível no
/// nível mais grosso.
pub(crate) fn acerto_nos_modelos(
    q: &QuadroMundo,
    origem: Vec3,
    dir: Vec3,
    max: f32,
    seguido: &str,
) -> Option<AcertoNoModelo> {
    let mut melhor = None;
    let mut ate = max;
    for m in q.modelos.iter().filter(|m| solido(m)) {
        let Some(modelo) = &m.modelo else {
            continue;
        };
        let mesmo = q
            .entidades
            .lista
            .get(m.entidade as usize)
            .is_some_and(|e| e.id == seguido);
        if mesmo || modelo.limites.min.x > modelo.limites.max.x {
            continue;
        }
        let p = &m.pose;
        let mundo = Mat4::from_scale_rotation_translation(p.scale, p.rotation, p.translation);
        let caixa = transformar_caixa(&modelo.limites, &mundo);
        if na_caixa(origem, dir.recip(), ate, &caixa).is_none() {
            continue;
        }
        let do_quadro = m.nos.de(&q.matrizes);
        let repouso;
        let nos = if do_quadro.len() == modelo.nos.len() {
            do_quadro
        } else {
            repouso = globais_dos_nos(modelo, None);
            &repouso[..]
        };
        let tem_colisor = modelo
            .nos
            .iter()
            .any(|n| n.e_colisor() && n.malha.is_some());
        for (no, global) in modelo.nos.iter().zip(nos) {
            if tem_colisor != no.e_colisor() {
                continue;
            }
            let Some(malha) = no.malha.and_then(|k| modelo.malhas.get(k as usize)) else {
                continue;
            };
            // no espaço da malha o parâmetro do raio é o mesmo: a direção leva a escala
            let inv = (mundo * *global).inverse();
            if !inv.is_finite() {
                continue;
            }
            let (o, d) = (inv.transform_point3(origem), inv.transform_vector3(dir));
            if na_caixa(o, d.recip(), ate, &malha.limites).is_none() {
                continue;
            }
            for parte in malha.niveis.last().map_or(&[][..], |n| &n.partes) {
                for t in parte.indices.as_chunks::<3>().0 {
                    let [Some(a), Some(b), Some(c)] =
                        t.map(|i| parte.posicoes.get(i as usize).copied())
                    else {
                        continue;
                    };
                    if let Some(x) = no_triangulo(o, d, [a, b, c]).filter(|x| *x < ate) {
                        ate = x;
                        // a normal vai para o mundo pela inversa transposta
                        let n = inv.transpose().transform_vector3((b - a).cross(c - a));
                        let n = n.normalize_or(-dir.normalize_or_zero());
                        melhor = Some(AcertoNoModelo {
                            t: x,
                            normal: if n.dot(dir) > 0.0 { -n } else { n },
                            entidade: m.entidade,
                        });
                    }
                }
            }
        }
    }
    melhor
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use visual::{Malha, Modelo, NivelMalha, No, Parte};
    use world::scene::{FisicaDef, ModeloDef};

    /// Parede de 2 × 2 m no plano x = 0 do modelo, posta em x = 3 com escala 2.
    fn quadro(fisica: Option<FisicaDef>) -> QuadroMundo {
        let v = [[0., -1., -1.], [0., 1., -1.], [0., 1., 1.], [0., -1., 1.]].map(Vec3::from_array);
        let limites = Aabb::new(v[0], v[2]);
        let modelo = Modelo {
            malhas: vec![Malha {
                niveis: vec![NivelMalha {
                    tela_min: 0.0,
                    partes: vec![Parte {
                        posicoes: v.to_vec(),
                        indices: vec![0, 1, 2, 0, 2, 3],
                        ..Default::default()
                    }],
                }],
                limites,
                ..Default::default()
            }],
            nos: vec![No {
                nome: "parede".into(),
                pai: None,
                local: Default::default(),
                malha: Some(0),
                esqueleto: None,
                luz: None,
                pesos: Vec::new(),
            }],
            limites,
            ..Default::default()
        };
        let mut q = QuadroMundo::default();
        q.modelos.push(InstanciaModelo {
            entidade: 0,
            def: Arc::new(ModeloDef {
                fisica,
                ..Default::default()
            }),
            modelo: Some(Arc::new(modelo)),
            pose: sim_core::Transform {
                translation: Vec3::X * 3.0,
                scale: Vec3::splat(2.0),
                ..Default::default()
            },
            cor: [1.0; 4],
            pele: Default::default(),
            nos: Default::default(),
            pesos: Default::default(),
            superficie: None,
            visivel: true,
            na_mao: None,
        });
        q
    }

    #[test]
    fn parede_de_malha_para_o_raio() {
        let q = quadro(Some(FisicaDef::default()));
        let r = |o, d, max| nos_modelos(&q, o, d, max, "jogador");
        let t = r(Vec3::ZERO, Vec3::X, 10.0).expect("acerta");
        assert!((t - 3.0).abs() < 1e-5);
        let a = acerto_nos_modelos(&q, Vec3::ZERO, Vec3::X, 10.0, "").expect("acerta");
        assert!((a.normal - Vec3::NEG_X).length() < 1e-5, "{}", a.normal);
        assert!(r(Vec3::ZERO, Vec3::X, 2.5).is_none());
        assert!(r(Vec3::ZERO, Vec3::NEG_X, 10.0).is_none());
        // com a escala 2, a parede vai até 2 m de altura
        assert!(r(Vec3::Y * 1.9, Vec3::X, 10.0).is_some());
        assert!(r(Vec3::Y * 2.1, Vec3::X, 10.0).is_none());
    }

    #[test]
    fn enfeite_e_sensor_nao_param() {
        let sensor = FisicaDef {
            sensor: true,
            ..Default::default()
        };
        for f in [None, Some(sensor)] {
            assert!(nos_modelos(&quadro(f), Vec3::ZERO, Vec3::X, 10.0, "").is_none());
        }
    }
}
