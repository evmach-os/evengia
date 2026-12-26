//! Seleção por aptidão: funções puras e determinísticas (sorteios só com [`DetRng`]), usadas pela
//! neuroevolução e pela reprodução nas eras.
//!
//! Aptidão `NaN` conta como a pior possível. Empates são resolvidos pelo menor índice.

use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::cmp::Ordering;

/// Método de seleção de pais.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Selection {
    /// Torneio: sorteia `size` indivíduos e fica com o melhor.
    Tournament {
        /// Participantes por torneio (mínimo 1).
        size: usize,
    },
    /// Truncamento: sorteia uniformemente entre a fração `fraction` dos melhores.
    Truncation {
        /// Fração dos melhores que pode reproduzir, em (0, 1].
        fraction: f32,
    },
}

impl Default for Selection {
    fn default() -> Self {
        Selection::Tournament { size: 4 }
    }
}

fn key(f: f32) -> f32 {
    if f.is_nan() { f32::NEG_INFINITY } else { f }
}

/// Compara aptidões para ordenar da melhor para a pior (NaN por último, empate pelo índice).
pub fn compare_desc(fitness: &[f32], a: usize, b: usize) -> Ordering {
    key(fitness[b]).total_cmp(&key(fitness[a])).then(a.cmp(&b))
}

/// Índices ordenados da melhor para a pior aptidão.
pub fn ranking(fitness: &[f32]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..fitness.len()).collect();
    idx.sort_by(|&a, &b| compare_desc(fitness, a, b));
    idx
}

/// Nota por posição em `[0, 1]` (1 = melhor), robusta a escala e a aptidões negativas.
pub fn rank_scores(fitness: &[f32]) -> Vec<f32> {
    let n = fitness.len();
    let mut s = vec![0.0; n];
    if n == 1 {
        s[0] = 1.0;
        return s;
    }
    for (pos, &i) in ranking(fitness).iter().enumerate() {
        s[i] = 1.0 - pos as f32 / (n - 1) as f32;
    }
    s
}

/// Escolhe um pai entre `candidates` (índices em `fitness`).
pub fn select_one(
    fitness: &[f32],
    candidates: &[usize],
    method: Selection,
    rng: &mut DetRng,
) -> Option<usize> {
    if candidates.is_empty() {
        return None;
    }
    match method {
        Selection::Tournament { size } => {
            let mut best = candidates[rng.below(candidates.len() as u32) as usize];
            for _ in 1..size.max(1) {
                let c = candidates[rng.below(candidates.len() as u32) as usize];
                if compare_desc(fitness, c, best) == Ordering::Less {
                    best = c;
                }
            }
            Some(best)
        }
        Selection::Truncation { fraction } => {
            let mut sorted = candidates.to_vec();
            sorted.sort_by(|&a, &b| compare_desc(fitness, a, b));
            let f = if fraction.is_finite() {
                fraction.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let k = ((sorted.len() as f32 * f).ceil() as usize).clamp(1, sorted.len());
            Some(sorted[rng.below(k as u32) as usize])
        }
    }
}

/// Escolhe `count` pais (com reposição) entre todos os indivíduos.
pub fn select(fitness: &[f32], count: usize, method: Selection, rng: &mut DetRng) -> Vec<usize> {
    let all: Vec<usize> = (0..fitness.len()).collect();
    (0..count)
        .filter_map(|_| select_one(fitness, &all, method, rng))
        .collect()
}
