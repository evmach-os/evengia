//! Formas de expressão (morph targets): visemas, piscadas e outras deformações somadas à malha.

use crate::Parte;
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Máximo de formas guardadas por malha. Arquivo com mais é recusado.
pub const FORMAS_MAX: usize = 256;
/// Máximo de formas somadas ao mesmo tempo por malha: as de maior peso ([`formas_ativas`]).
pub const FORMAS_ATIVAS_MAX: usize = 8;
/// Peso abaixo do qual a forma não conta.
const PESO_MIN: f32 = 1e-3;

/// Visemas que o Blender da engine gera, para a fala.
pub const VISEMAS: [&str; 9] = [
    "visema_a", "visema_e", "visema_i", "visema_o", "visema_u", "visema_m", "visema_f", "visema_l",
    "visema_s",
];
/// Expressões que o Blender da engine gera.
pub const EXPRESSOES: [&str; 7] = [
    "piscar.L",
    "piscar.R",
    "sorrir",
    "triste",
    "bravo",
    "surpreso",
    "abrir_boca",
];

/// Uma forma da malha.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FormaExpressao {
    /// Nome.
    pub nome: String,
    /// Peso inicial, em geral 0.
    pub peso: f32,
    /// Maior deslocamento de um vértice com peso 1, m: folga para o descarte por visão.
    pub alcance: f32,
}

/// Deslocamentos de uma forma numa parte. Só entram os vértices que se mexem; quem não aparece tem
/// deslocamento zero.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeltaForma {
    /// Vértices, crescentes e sem repetição.
    pub vertices: Vec<u32>,
    /// Deslocamento da posição, um por vértice da lista.
    pub posicoes: Vec<Vec3>,
    /// Mudança da normal, um por vértice da lista, ou vazio.
    pub normais: Vec<Vec3>,
    /// Mudança da tangente (o sinal da bitangente não muda), um por vértice da lista, ou vazio.
    pub tangentes: Vec<Vec3>,
}

/// Formas a somar neste quadro: até [`FORMAS_ATIVAS_MAX`], as de maior peso em módulo, devolvidas em
/// ordem de índice. O empate fica com o menor índice, para o resultado ser sempre o mesmo.
pub fn formas_ativas(pesos: &[f32]) -> Vec<(u32, f32)> {
    let mut v: Vec<(u32, f32)> = pesos
        .iter()
        .enumerate()
        .filter(|(_, p)| p.is_finite() && p.abs() > PESO_MIN)
        .map(|(i, p)| (i as u32, *p))
        .collect();
    if v.len() > FORMAS_ATIVAS_MAX {
        v.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()).then(a.0.cmp(&b.0)));
        v.truncate(FORMAS_ATIVAS_MAX);
        v.sort_by_key(|x| x.0);
    }
    v
}

/// Posições e normais da parte com as formas somadas, na CPU (antes da pele). Serve a ferramentas e de
/// referência para o render.
pub fn aplicar_formas(parte: &Parte, pesos: &[f32]) -> (Vec<Vec3>, Vec<Vec3>) {
    let (mut posicoes, mut normais) = (parte.posicoes.clone(), parte.normais.clone());
    let ativas = formas_ativas(pesos);
    for (i, peso) in &ativas {
        let Some(f) = parte.formas.get(*i as usize) else {
            continue;
        };
        for (k, v) in f.vertices.iter().enumerate() {
            let v = *v as usize;
            if let (Some(p), Some(d)) = (posicoes.get_mut(v), f.posicoes.get(k)) {
                *p += *d * *peso;
            }
            if let (Some(n), Some(d)) = (normais.get_mut(v), f.normais.get(k)) {
                *n += *d * *peso;
            }
        }
    }
    if !ativas.is_empty() {
        for (n, original) in normais.iter_mut().zip(&parte.normais) {
            *n = n.normalize_or(*original);
        }
    }
    (posicoes, normais)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_as_mais_fortes_em_ordem() {
        let mut p = vec![0.1; 12];
        p[3] = -0.9;
        p[11] = 0.8;
        p[5] = 0.0;
        let a = formas_ativas(&p);
        assert_eq!(a.len(), FORMAS_ATIVAS_MAX);
        let i: Vec<u32> = a.iter().map(|x| x.0).collect();
        assert_eq!(i, [0, 1, 2, 3, 4, 6, 7, 11]);
        assert!(formas_ativas(&[0.0, f32::NAN]).is_empty());
    }

    #[test]
    fn soma_com_peso() {
        let p = Parte {
            posicoes: vec![Vec3::ZERO, Vec3::X],
            normais: vec![Vec3::Y; 2],
            formas: vec![DeltaForma {
                vertices: vec![1],
                posicoes: vec![Vec3::Y * 2.0],
                normais: vec![Vec3::new(1.0, -1.0, 0.0)],
                tangentes: Vec::new(),
            }],
            ..Parte::default()
        };
        let (pos, nor) = aplicar_formas(&p, &[1.0]);
        assert_eq!(pos, [Vec3::ZERO, Vec3::new(1.0, 2.0, 0.0)]);
        assert_eq!(nor, [Vec3::Y, Vec3::X]);
        assert_eq!(aplicar_formas(&p, &[0.5]).0[1], Vec3::new(1.0, 1.0, 0.0));
    }
}
