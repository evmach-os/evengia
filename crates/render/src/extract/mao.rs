//! Mãos e arma em primeira pessoa: um modelo preso à câmera, com a pose tirada dos clipes dele. Como o
//! lugar é dado no referencial da câmera, ele acompanha a câmera do próprio quadro, sem atraso.

use super::hibridas::{Acervo, chave_do_id};
use super::{ExtractCache, ExtractOptions};
use crate::hibridos::{ModeloCena, Superficie, globais_dos_nos};
use crate::scene::{Highlight, RenderScene};
use glam::Mat4;
use std::collections::BTreeMap;
use visual::{Modelo, PoseLocal, amostrar_clipe, matrizes_de_pele};

/// Clipe tocando num modelo preso à câmera.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipeNaMao {
    /// Nome do clipe no modelo.
    pub nome: String,
    /// Instante, s.
    pub t: f32,
    /// Volta ao começo no fim.
    pub repetir: bool,
    /// Peso sobre os anteriores da lista, 0..1 (transição).
    pub peso: f32,
}

/// Modelo preso à câmera.
#[derive(Clone, Debug, PartialEq)]
pub struct NaMao {
    /// Arquivo do modelo.
    pub modelo: String,
    /// Lugar no referencial da câmera: x direita, y cima, −z frente.
    pub local: Mat4,
    /// Campo de visão vertical próprio, rad.
    pub campo: f32,
    /// Clipes, cada um por cima dos anteriores.
    pub clipes: Vec<ClipeNaMao>,
}

impl ExtractCache {
    /// Clipes de um modelo do projeto: nome e duração, s. Vazio enquanto o arquivo não foi lido.
    pub fn clipes_do_modelo(&mut self, caminho: &str) -> Vec<(String, f32)> {
        self.acervo
            .modelo(caminho, false)
            .map_or_else(Vec::new, |m| {
                m.clipes
                    .iter()
                    .map(|c| (c.nome.clone(), c.duracao))
                    .collect()
            })
    }
}

fn pose(m: &Modelo, clipes: &[ClipeNaMao]) -> PoseLocal {
    let mut p = PoseLocal::repouso(m);
    for c in clipes {
        let Some(clipe) = m
            .clipes
            .iter()
            .find(|x| x.nome.eq_ignore_ascii_case(&c.nome))
        else {
            continue;
        };
        let peso = c.peso.clamp(0.0, 1.0);
        if peso >= 1.0 {
            p = PoseLocal::repouso(m);
            amostrar_clipe(clipe, c.t, c.repetir, &mut p);
            continue;
        }
        let mut nova = PoseLocal::repouso(m);
        amostrar_clipe(clipe, c.t, c.repetir, &mut nova);
        for (a, b) in p.nos.iter_mut().zip(&nova.nos) {
            a.translation = a.translation.lerp(b.translation, peso);
            a.rotation = a.rotation.normalize().slerp(b.rotation.normalize(), peso);
            a.scale = a.scale.lerp(b.scale, peso);
        }
    }
    p
}

pub(super) fn extrair(cena: &mut RenderScene, opts: &ExtractOptions<'_>, acervo: &mut Acervo) {
    acervo.nos_da_mao.clear();
    for (k, x) in opts.na_mao.iter().enumerate() {
        let Some(modelo) = acervo.modelo(&x.modelo, opts.esperar) else {
            continue;
        };
        let p = pose(&modelo, &x.clipes);
        let globais = globais_dos_nos(&modelo, Some(&p));
        acervo.nos_da_mao.extend(
            modelo
                .nos
                .iter()
                .zip(&globais)
                .map(|(n, g)| (n.nome.clone(), x.local * *g)),
        );
        let ini = cena.matrizes.len() as u32;
        cena.matrizes.extend_from_slice(&globais);
        let meio = cena.matrizes.len() as u32;
        for e in 0..modelo.esqueletos.len() {
            cena.matrizes.extend(matrizes_de_pele(&modelo, e, &p));
        }
        let fim = cena.matrizes.len() as u32;
        cena.modelos.push(ModeloCena {
            modelo,
            transform: x.local,
            nos: ini..meio,
            pele: meio..fim,
            pesos: 0..0,
            chave: chave_do_id("@na_mao").wrapping_add(k as u64),
            cor: [1.0; 4],
            superficie: Superficie::Lisa,
            trocas: BTreeMap::new(),
            sem_sombra: true,
            ordem: 0,
            na_camera: Some(x.campo),
            so_sombra: false,
            some_perto: false,
            marcas: None,
            destaque: Highlight::Nenhum,
        });
    }
}
