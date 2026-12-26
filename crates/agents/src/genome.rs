//! Genoma das eras: genes do corpo (que viram [`BodyParams`]), pesos iniciais da política e os
//! próprios parâmetros de mutação (autoadaptativos).
//!
//! O que um indivíduo aprende durante a vida NÃO volta para o genoma: fica em
//! [`crate::culture::CulturalMemory`], como dado separado que outros podem imitar.

use crate::neuro::mutate_params;
use crate::policy::{Mlp, MlpError, MlpShape};
use bodies::def::{BodyParams, Species};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::collections::BTreeMap;

/// Faixa permitida de um gene.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeneRange {
    /// Mínimo.
    pub min: f32,
    /// Máximo.
    pub max: f32,
}

impl GeneRange {
    /// Nova faixa.
    pub const fn new(min: f32, max: f32) -> Self {
        Self { min, max }
    }

    /// Prende à faixa (NaN vira o mínimo).
    pub fn clamp(&self, v: f32) -> f32 {
        if v.is_nan() {
            self.min
        } else {
            v.clamp(self.min, self.max)
        }
    }
}

/// Limites e intensidades da mutação do genoma.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneLimits {
    /// Altura relativa à altura base da espécie.
    pub height: GeneRange,
    /// Força muscular relativa.
    pub muscle_strength: GeneRange,
    /// Gordura relativa.
    pub fat: GeneRange,
    /// Metabolismo relativo.
    pub metabolism: GeneRange,
    /// Cada proporção livre (ex.: `leg_length`).
    pub proportion: GeneRange,
    /// Probabilidade de cada gene mutar.
    pub mutation_rate: GeneRange,
    /// Desvio da mutação dos pesos da política.
    pub mutation_sigma: GeneRange,
    /// Desvio relativo (log-normal) da mutação dos genes do corpo.
    pub body_sigma: f32,
    /// Intensidade da autoadaptação de taxa e desvio.
    pub tau: f32,
}

impl Default for GeneLimits {
    fn default() -> Self {
        Self {
            height: GeneRange::new(0.6, 1.4),
            muscle_strength: GeneRange::new(0.3, 3.0),
            fat: GeneRange::new(0.2, 3.0),
            metabolism: GeneRange::new(0.3, 3.0),
            proportion: GeneRange::new(0.5, 2.0),
            mutation_rate: GeneRange::new(0.005, 0.5),
            mutation_sigma: GeneRange::new(0.001, 0.5),
            body_sigma: 0.05,
            tau: 0.2,
        }
    }
}

/// Altura (m), massa (kg) e idade adulta (anos) de referência de uma espécie.
pub fn species_base(species: Species) -> (f32, f32, f32) {
    match species {
        Species::Humanoid => (1.75, 70.0, 25.0),
        Species::Quadruped => (0.8, 30.0, 3.0),
        Species::Critter => (0.25, 1.5, 1.0),
        Species::Worm => (0.05, 0.02, 0.5),
    }
}

/// Genes do corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BodyGenes {
    /// Espécie (fixa numa linhagem).
    pub species: Species,
    /// Altura relativa à base da espécie (1 = média).
    pub height: f32,
    /// Força muscular relativa (1 = média).
    pub muscle_strength: f32,
    /// Gordura relativa (1 = média).
    pub fat: f32,
    /// Metabolismo relativo (1 = médio).
    pub metabolism: f32,
    /// Proporções livres (nome → fator; 1 = média).
    pub proportions: BTreeMap<String, f32>,
}

impl Default for BodyGenes {
    fn default() -> Self {
        Self {
            species: Species::Critter,
            height: 1.0,
            muscle_strength: 1.0,
            fat: 1.0,
            metabolism: 1.0,
            proportions: BTreeMap::new(),
        }
    }
}

impl BodyGenes {
    /// Genes médios da espécie com as proporções dadas em 1.
    pub fn average(species: Species, proportions: &[&str]) -> Self {
        Self {
            species,
            proportions: proportions.iter().map(|p| (p.to_string(), 1.0)).collect(),
            ..Self::default()
        }
    }

    /// Prende todos os genes às faixas.
    pub fn clamp(&mut self, limits: &GeneLimits) {
        self.height = limits.height.clamp(self.height);
        self.muscle_strength = limits.muscle_strength.clamp(self.muscle_strength);
        self.fat = limits.fat.clamp(self.fat);
        self.metabolism = limits.metabolism.clamp(self.metabolism);
        for v in self.proportions.values_mut() {
            *v = limits.proportion.clamp(*v);
        }
    }
}

/// Genoma de um indivíduo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Genome {
    /// Genes do corpo.
    pub body: BodyGenes,
    /// Forma da política.
    pub policy_shape: MlpShape,
    /// Pesos iniciais da política (o ponto de partida do aprendizado da vida).
    pub policy: Vec<f32>,
    /// Probabilidade de cada gene mutar (autoadaptativa).
    pub mutation_rate: f32,
    /// Desvio da mutação dos pesos (autoadaptativo).
    pub mutation_sigma: f32,
}

impl Genome {
    /// Genoma com os genes e a política inicial dados.
    pub fn new(body: BodyGenes, initial_policy: &Mlp) -> Self {
        Self {
            body,
            policy_shape: initial_policy.shape().clone(),
            policy: initial_policy.params().to_vec(),
            mutation_rate: 0.1,
            mutation_sigma: 0.05,
        }
    }

    /// Genoma aleatório: corpo médio com variação e política inicializada ao acaso.
    pub fn random(
        species: Species,
        proportions: &[&str],
        shape: &MlpShape,
        limits: &GeneLimits,
        rng: &mut DetRng,
    ) -> Self {
        let mut body = BodyGenes::average(species, proportions);
        let s = limits.body_sigma * 2.0;
        body.height *= (s * rng.normal()).exp();
        body.muscle_strength *= (s * rng.normal()).exp();
        body.fat *= (s * rng.normal()).exp();
        body.metabolism *= (s * rng.normal()).exp();
        for v in body.proportions.values_mut() {
            *v *= (s * rng.normal()).exp();
        }
        body.clamp(limits);
        let mlp = Mlp::random(shape.clone(), rng);
        Self::new(body, &mlp)
    }

    /// Mutação: autoadapta taxa e desvio, depois muta os genes do corpo (log-normal) e os pesos
    /// (gaussiana), cada gene com probabilidade `mutation_rate`.
    pub fn mutate(&mut self, rng: &mut DetRng, limits: &GeneLimits) {
        self.mutation_rate = limits
            .mutation_rate
            .clamp(self.mutation_rate * (limits.tau * rng.normal()).exp());
        self.mutation_sigma = limits
            .mutation_sigma
            .clamp(self.mutation_sigma * (limits.tau * rng.normal()).exp());
        let rate = self.mutation_rate;
        let bs = limits.body_sigma;
        let gene = |v: &mut f32, rng: &mut DetRng| {
            if rng.next_f32() < rate {
                *v *= (bs * rng.normal()).exp();
            }
        };
        gene(&mut self.body.height, rng);
        gene(&mut self.body.muscle_strength, rng);
        gene(&mut self.body.fat, rng);
        gene(&mut self.body.metabolism, rng);
        for v in self.body.proportions.values_mut() {
            gene(v, rng);
        }
        self.body.clamp(limits);
        mutate_params(&mut self.policy, self.mutation_sigma, rate, rng);
    }

    /// Cruzamento uniforme: cada gene do corpo e cada peso vem de um dos pais. Pais de espécies
    /// ou formas de política diferentes: o filho segue o pai `a` nesses genes.
    pub fn crossover(a: &Genome, b: &Genome, rng: &mut DetRng) -> Genome {
        let mut pick = |x: f32, y: f32| if rng.next_u32() & 1 == 0 { x } else { y };
        let mut body = a.body.clone();
        body.height = pick(a.body.height, b.body.height);
        body.muscle_strength = pick(a.body.muscle_strength, b.body.muscle_strength);
        body.fat = pick(a.body.fat, b.body.fat);
        body.metabolism = pick(a.body.metabolism, b.body.metabolism);
        let mut props = BTreeMap::new();
        for (k, &va) in &a.body.proportions {
            let v = match b.body.proportions.get(k) {
                Some(&vb) => pick(va, vb),
                None => va,
            };
            props.insert(k.clone(), v);
        }
        for (k, &vb) in &b.body.proportions {
            props.entry(k.clone()).or_insert(vb);
        }
        body.proportions = props;
        let policy = if a.policy_shape == b.policy_shape {
            a.policy
                .iter()
                .zip(&b.policy)
                .map(|(&x, &y)| pick(x, y))
                .collect()
        } else {
            a.policy.clone()
        };
        Genome {
            body,
            policy_shape: a.policy_shape.clone(),
            policy,
            mutation_rate: (a.mutation_rate * b.mutation_rate).sqrt(),
            mutation_sigma: (a.mutation_sigma * b.mutation_sigma).sqrt(),
        }
    }

    /// Expressão: o corpo (parâmetros do gerador de corpos) e a política inicial.
    ///
    /// Massa = massa base da espécie × altura relativa³ × composição, com composição
    /// `0,75 + 0,15·força + 0,10·gordura` (1 na média). Idade = idade adulta da espécie.
    pub fn express(&self) -> Result<(BodyParams, Mlp), MlpError> {
        let (h0, m0, age) = species_base(self.body.species);
        let b = &self.body;
        let composition = 0.75 + 0.15 * b.muscle_strength + 0.10 * b.fat;
        let params = BodyParams {
            species: b.species,
            height: h0 * b.height,
            age,
            mass: m0 * b.height.powi(3) * composition,
            muscle_strength: b.muscle_strength,
            fat: b.fat,
            proportions: b.proportions.clone(),
            metabolism: b.metabolism,
        };
        let mlp = Mlp::from_params(self.policy_shape.clone(), self.policy.clone())?;
        Ok((params, mlp))
    }

    /// Distância entre genomas: média das diferenças relativas do corpo mais a distância RMS
    /// dos pesos (formas diferentes contam como 1 a mais).
    pub fn distance(&self, other: &Genome) -> f32 {
        let a = &self.body;
        let b = &other.body;
        let rel = |x: f32, y: f32| (x - y).abs() / (0.5 * (x.abs() + y.abs())).max(1e-6);
        let mut d = rel(a.height, b.height)
            + rel(a.muscle_strength, b.muscle_strength)
            + rel(a.fat, b.fat)
            + rel(a.metabolism, b.metabolism);
        let mut count = 4.0;
        for (k, &va) in &a.proportions {
            if let Some(&vb) = b.proportions.get(k) {
                d += rel(va, vb);
                count += 1.0;
            }
        }
        let body = d / count;
        let policy = if self.policy_shape == other.policy_shape {
            crate::policy::param_distance(&self.policy, &other.policy)
        } else {
            1.0
        };
        let species = if a.species == b.species { 0.0 } else { 1.0 };
        body + policy + species
    }
}
