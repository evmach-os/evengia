//! Peças paradas com faces no mesmo plano (piso sobre piso, faixa sobre o asfalto) disputariam a
//! profundidade e piscariam. Cada uma ganha uma ordem estável; o shader afasta as de ordem maior um
//! fio na direção da câmera, sem mudar o desenho na tela.

use crate::hibridos::transformar_caixa;
use glam::Mat4;
use sim_core::{Aabb, Transform};
use std::collections::BTreeMap;
use std::sync::Arc;
use visual::Modelo;
use world::quadro::QuadroMundo;

/// Distância entre duas faces para contarem como o mesmo plano, m.
const MESMO_PLANO: f32 = 0.003;

/// Sobreposição mínima das duas faces em cada eixo, m.
const SOBREPOE: f32 = 0.01;

/// Maior ordem dada.
const ORDEM_MAX: u8 = 12;

/// Face de `a` e de `b` viradas para o mesmo lado, no mesmo plano e uma sobre a outra.
fn disputam(a: &Aabb, b: &Aabb) -> bool {
    let junto = a.max.min(b.max) - a.min.max(b.min);
    (0..3).any(|e| {
        let (u, v) = ((e + 1) % 3, (e + 2) % 3);
        junto[u] > SOBREPOE
            && junto[v] > SOBREPOE
            && ((a.max[e] - b.max[e]).abs() < MESMO_PLANO
                || (a.min[e] - b.min[e]).abs() < MESMO_PLANO)
    })
}

/// Ordem de cada caixa: 0 quem não disputa com ninguém; quem é menor fica por cima de quem é maior
/// (a faixa sobre a pista) e, no empate, quem vem depois na lista.
pub(super) fn ordens(caixas: &[Aabb]) -> Vec<u8> {
    let area = |b: &Aabb| {
        let s = b.size();
        s.x * s.y + s.y * s.z + s.z * s.x
    };
    let mut fila: Vec<usize> = (0..caixas.len()).collect();
    fila.sort_by(|&a, &b| {
        area(&caixas[b])
            .total_cmp(&area(&caixas[a]))
            .then(a.cmp(&b))
    });
    // só quem se cruza em x pode disputar: uma passada pelos começos acha os pares
    let mut por_x: Vec<usize> = (0..caixas.len()).collect();
    por_x.sort_by(|&a, &b| caixas[a].min.x.total_cmp(&caixas[b].min.x).then(a.cmp(&b)));
    let mut pares: Vec<Vec<usize>> = vec![Vec::new(); caixas.len()];
    for (k, &i) in por_x.iter().enumerate() {
        for &j in &por_x[k + 1..] {
            if caixas[j].min.x > caixas[i].max.x + MESMO_PLANO {
                break;
            }
            if disputam(&caixas[i], &caixas[j]) {
                pares[i].push(j);
                pares[j].push(i);
            }
        }
    }
    let mut ordem = vec![0u8; caixas.len()];
    let mut vista = vec![false; caixas.len()];
    for i in fila {
        ordem[i] = pares[i]
            .iter()
            .filter(|&&j| vista[j])
            .map(|&j| ordem[j] + 1)
            .max()
            .unwrap_or(0)
            .min(ORDEM_MAX);
        vista[i] = true;
    }
    ordem
}

/// Caixa do que se vê do modelo ou, se ele só tem nós de colisor, a deles.
fn caixa_do_modelo(m: &Modelo) -> Option<Aabb> {
    if m.limites.min.cmple(m.limites.max).all() {
        return Some(m.limites);
    }
    let mut b = Aabb::EMPTY;
    let mut globais: Vec<Mat4> = Vec::with_capacity(m.nos.len());
    for no in &m.nos {
        let g = no
            .pai
            .and_then(|p| globais.get(p as usize))
            .map_or(no.local.matrix(), |p| *p * no.local.matrix());
        globais.push(g);
        let malha = no.malha.and_then(|i| m.malhas.get(i as usize));
        for p in malha
            .and_then(|x| x.niveis.first())
            .iter()
            .flat_map(|n| &n.partes)
        {
            p.posicoes
                .iter()
                .for_each(|x| b.grow(g.transform_point3(*x)));
        }
    }
    b.min.cmple(b.max).all().then_some(b)
}

/// Quadros quieto até um objeto que se mexeu voltar a contar como parado.
const QUIETO: u16 = 90;

/// Caixas e ordens dos modelos parados, refeitas só quando algum muda.
#[derive(Default)]
pub(super) struct Coplanares {
    /// Muda junto com as caixas.
    pub chave: u64,
    /// Caixas no mundo.
    pub caixas: Vec<Aabb>,
    ordem: BTreeMap<u32, u8>,
    /// Resumo da pose de cada modelo sem corpo móvel e quantos quadros faltam para ele contar. Um item
    /// que gira ou uma porta que desliza não pode refazer tudo (e o horizonte) a cada quadro.
    poses: BTreeMap<u32, (u64, u16)>,
}

fn resumo(p: &Transform) -> u64 {
    p.translation
        .to_array()
        .into_iter()
        .chain(p.rotation.to_array())
        .chain(p.scale.to_array())
        .fold(0xcbf2_9ce4_8422_2325, |h, v| {
            (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
        })
}

impl Coplanares {
    /// `modelos` = os já lidos, de cada instância.
    pub(super) fn atualizar(&mut self, q: &QuadroMundo, modelos: &[Option<Arc<Modelo>>]) {
        let candidatos = || {
            q.modelos
                .iter()
                .zip(modelos)
                .filter(|(m, _)| super::estatico::parado(m) || m.def.fisica.is_none())
        };
        let mut poses = BTreeMap::new();
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u64| h = (h ^ v).wrapping_mul(0x0100_0000_01b3);
        for (m, lido) in candidatos() {
            let agora = resumo(&m.pose);
            let falta = match self.poses.get(&m.entidade) {
                Some((antes, falta)) if *antes == agora => falta.saturating_sub(1),
                Some(_) => QUIETO,
                None => 0,
            };
            poses.insert(m.entidade, (agora, falta));
            if falta == 0 {
                mix(agora);
                mix(u64::from(m.entidade) << 1 | u64::from(lido.is_some()));
            }
        }
        self.poses = poses;
        let quietos = &self.poses;
        let parados =
            || candidatos().filter(|(m, _)| quietos.get(&m.entidade).is_some_and(|x| x.1 == 0));
        if self.chave == h {
            return;
        }
        self.chave = h;
        let lista: Vec<(u32, Aabb)> = parados()
            .filter_map(|(m, lido)| {
                let b = transformar_caixa(&caixa_do_modelo(lido.as_ref()?)?, &m.pose.matrix());
                Some((m.entidade, b))
            })
            .collect();
        self.caixas = lista.iter().map(|x| x.1).collect();
        self.ordem = lista
            .iter()
            .zip(ordens(&self.caixas))
            .filter(|(_, o)| *o > 0)
            .map(|((e, _), o)| (*e, o))
            .collect();
    }

    /// Ordem do modelo de uma entidade.
    pub(super) fn de(&self, entidade: u32) -> u8 {
        self.ordem.get(&entidade).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn b(a: [f32; 3], c: [f32; 3]) -> Aabb {
        Aabb::new(Vec3::from_array(a), Vec3::from_array(c))
    }

    #[test]
    fn faixa_fica_sobre_a_pista_em_qualquer_ordem() {
        let pista = b([0.0, 0.0, 0.0], [100.0, 0.1, 10.0]);
        let faixa = b([0.0, 0.0, 4.9], [100.0, 0.1, 5.1]);
        let longe = b([0.0, 0.0, 20.0], [100.0, 0.1, 30.0]);
        assert_eq!(ordens(&[pista, faixa, longe]), vec![0, 1, 0]);
        assert_eq!(ordens(&[faixa, longe, pista]), vec![1, 0, 0]);
    }

    #[test]
    fn quem_se_mexe_nao_refaz_os_parados() {
        use world::quadro::InstanciaModelo;
        use world::scene::ModeloDef;
        let modelo = Arc::new(Modelo {
            limites: b([-1.0; 3], [1.0; 3]),
            ..Modelo::default()
        });
        let quadro = |x: f32| {
            let modelos = (0..2)
                .map(|e| InstanciaModelo {
                    entidade: e,
                    def: Arc::new(ModeloDef::default()),
                    modelo: Some(modelo.clone()),
                    pose: Transform::from_translation(Vec3::new(
                        if e == 1 { x } else { 0.0 },
                        5.0 * e as f32,
                        0.0,
                    )),
                    cor: [1.0; 4],
                    pele: Default::default(),
                    nos: Default::default(),
                    pesos: Default::default(),
                    visivel: true,
                    na_mao: None,
                    superficie: None,
                })
                .collect();
            QuadroMundo {
                modelos,
                ..QuadroMundo::default()
            }
        };
        let lidos = [Some(modelo.clone()), Some(modelo.clone())];
        let mut c = Coplanares::default();
        c.atualizar(&quadro(0.0), &lidos);
        assert_eq!(c.caixas.len(), 2);
        // o segundo começa a andar: sai uma vez, e a chave não muda mais
        c.atualizar(&quadro(0.1), &lidos);
        let andando = c.chave;
        assert_eq!(c.caixas.len(), 1);
        for k in 2..20 {
            c.atualizar(&quadro(k as f32 * 0.1), &lidos);
            assert_eq!(c.chave, andando);
        }
        // parou: volta depois de um tempo
        for _ in 0..QUIETO + 2 {
            c.atualizar(&quadro(1.9), &lidos);
        }
        assert_eq!(c.caixas.len(), 2);
    }

    #[test]
    fn pares_por_x_dao_a_mesma_ordem_que_todos_contra_todos() {
        let mut s = 7u32;
        let mut r = |n: u32| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((s >> 16) % n) as f32
        };
        let caixas: Vec<Aabb> = (0..200)
            .map(|_| {
                let a = [r(12), r(3), r(12)];
                b(a, [a[0] + 1.0 + r(4), a[1] + 1.0 + r(2), a[2] + 1.0 + r(4)])
            })
            .collect();
        let area = |b: &Aabb| {
            let s = b.size();
            s.x * s.y + s.y * s.z + s.z * s.x
        };
        let mut fila: Vec<usize> = (0..caixas.len()).collect();
        fila.sort_by(|&x, &y| {
            area(&caixas[y])
                .total_cmp(&area(&caixas[x]))
                .then(x.cmp(&y))
        });
        let mut certa = vec![0u8; caixas.len()];
        for (k, &i) in fila.iter().enumerate() {
            certa[i] = fila[..k]
                .iter()
                .filter(|&&j| disputam(&caixas[i], &caixas[j]))
                .map(|&j| certa[j] + 1)
                .max()
                .unwrap_or(0)
                .min(ORDEM_MAX);
        }
        assert!(certa.iter().any(|o| *o > 1));
        assert_eq!(ordens(&caixas), certa);
    }

    #[test]
    fn empate_segue_a_lista_e_encostar_nao_e_disputar() {
        let a = b([0.0; 3], [2.0; 3]);
        assert_eq!(ordens(&[a, a, a]), vec![0, 1, 2]);
        // uma em cima da outra: as faces que se tocam olham para lados opostos
        let cima = b([0.5, 2.0, 0.5], [1.5, 3.0, 1.5]);
        assert_eq!(ordens(&[a, cima]), vec![0, 0]);
    }
}
