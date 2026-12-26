//! Estratégia de evolução no estilo OpenAI-ES (Salimans et al., 2017), com amostragem antitética,
//! notas por posição centradas e otimizador Adam ou SGD com momento.
//!
//! A cada iteração ([`EvolutionStrategy::step`]) sorteiam-se `pares` direções `ε` (normais), e a
//! aptidão é medida em `θ + σε` e `θ − σε` (em paralelo, recolhida em ordem fixa). A estimativa do
//! gradiente é `g = Σ (u⁺ − u⁻) ε / (2·pares·σ)`, com `u` as notas por posição, e `θ` sobe na
//! direção de `g`. Determinística: mesmo seed, mesma trajetória.
//!
//! Também é o "aprendizado individual" das eras: [`refine`] ajusta, durante a vida, a política
//! herdada do genoma; a diferença aprendida pode virar cultura ([`crate::culture`]).

use crate::policy::{Mlp, MlpShape};
use crate::selection::ranking;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Otimizador da subida de gradiente.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Optimizer {
    /// Descida com momento.
    Sgd {
        /// Momento (0 = sem).
        momentum: f32,
    },
    /// Adam.
    Adam {
        /// Decaimento da média do gradiente.
        beta1: f32,
        /// Decaimento da média do quadrado.
        beta2: f32,
        /// Estabilizador.
        epsilon: f32,
    },
}

impl Default for Optimizer {
    fn default() -> Self {
        Optimizer::Adam {
            beta1: 0.9,
            beta2: 0.999,
            epsilon: 1e-8,
        }
    }
}

/// Configuração da estratégia de evolução.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EsConfig {
    /// Pares antitéticos por iteração (avaliações = 2 × pares).
    pub pairs: usize,
    /// Desvio da perturbação.
    pub sigma: f32,
    /// Passo do otimizador.
    pub learning_rate: f32,
    /// Decaimento L2 dos parâmetros por iteração (0 = sem).
    pub weight_decay: f32,
    /// Otimizador.
    pub optimizer: Optimizer,
    /// Usa notas por posição centradas em vez da aptidão bruta.
    pub rank_shaping: bool,
    /// Avalia também o centro `θ` a cada iteração (uma avaliação a mais; entra no histórico).
    pub eval_center: bool,
    /// Todas as avaliações de uma iteração usam o mesmo seed.
    pub shared_seed: bool,
}

impl Default for EsConfig {
    fn default() -> Self {
        Self {
            pairs: 32,
            sigma: 0.05,
            learning_rate: 0.02,
            weight_decay: 0.0,
            optimizer: Optimizer::default(),
            rank_shaping: true,
            eval_center: true,
            shared_seed: true,
        }
    }
}

/// Estatísticas de uma iteração.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EsStats {
    /// Iteração (a partir de 0).
    pub iteration: u32,
    /// Aptidão média das perturbações.
    pub mean: f32,
    /// Melhor perturbação.
    pub best: f32,
    /// Pior perturbação.
    pub worst: f32,
    /// Aptidão do centro antes do passo (se `eval_center`).
    pub center: Option<f32>,
    /// Norma do gradiente estimado.
    pub grad_norm: f32,
    /// Norma do passo aplicado.
    pub step_norm: f32,
    /// Seed de avaliação.
    pub eval_seed: u64,
}

/// Estado da estratégia de evolução (serializável).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EvolutionStrategy {
    config: EsConfig,
    shape: MlpShape,
    theta: Vec<f32>,
    m: Vec<f32>,
    v: Vec<f32>,
    t: u32,
    seed: u64,
    rng: DetRng,
    iteration: u32,
    history: Vec<EsStats>,
    best: Option<(Vec<f32>, f32)>,
}

impl EvolutionStrategy {
    /// Começa em `start` (o centro inicial `θ`).
    pub fn new(config: EsConfig, start: &Mlp, seed: u64) -> Self {
        let n = start.num_params();
        Self {
            config,
            shape: start.shape().clone(),
            theta: start.params().to_vec(),
            m: vec![0.0; n],
            v: vec![0.0; n],
            t: 0,
            seed,
            rng: DetRng::new(seed).fork(0xE5),
            iteration: 0,
            history: Vec::new(),
            best: None,
        }
    }

    /// Configuração.
    pub fn config(&self) -> &EsConfig {
        &self.config
    }

    /// Iterações feitas.
    pub fn iteration(&self) -> u32 {
        self.iteration
    }

    /// Histórico.
    pub fn history(&self) -> &[EsStats] {
        &self.history
    }

    /// A política do centro atual.
    pub fn policy(&self) -> Mlp {
        Mlp::from_params(self.shape.clone(), self.theta.clone())
            .unwrap_or_else(|_| Mlp::zeros(self.shape.clone()))
    }

    /// A melhor perturbação ou centro já avaliado.
    pub fn best(&self) -> Option<(Mlp, f32)> {
        self.best.as_ref().and_then(|(p, f)| {
            Mlp::from_params(self.shape.clone(), p.clone())
                .ok()
                .map(|m| (m, *f))
        })
    }

    /// Seed de avaliação da iteração `i`.
    pub fn eval_seed(&self, iteration: u32) -> u64 {
        DetRng::new(self.seed)
            .fork(0xE5E5 ^ ((iteration as u64) << 20))
            .next_u64()
    }

    fn make(&self, params: Vec<f32>) -> Mlp {
        Mlp::from_params(self.shape.clone(), params)
            .unwrap_or_else(|_| Mlp::zeros(self.shape.clone()))
    }

    /// Uma iteração: perturba, avalia em paralelo, estima o gradiente e atualiza o centro.
    pub fn step<F>(&mut self, fitness: F) -> EsStats
    where
        F: Fn(&Mlp, u64) -> f32 + Sync,
    {
        let n = self.theta.len();
        let pairs = self.config.pairs.max(1);
        let sigma = self.config.sigma;
        let eval_seed = self.eval_seed(self.iteration);
        // Direções sorteadas em sequência (ordem fixa).
        let eps: Vec<Vec<f32>> = (0..pairs)
            .map(|_| (0..n).map(|_| self.rng.normal()).collect())
            .collect();
        let seed_of = |k: usize| {
            if self.config.shared_seed {
                eval_seed
            } else {
                DetRng::new(eval_seed).fork(k as u64).next_u64()
            }
        };
        // Avaliações: 2k = θ + σε_k, 2k+1 = θ − σε_k; (opcional) a última é o centro.
        let total = 2 * pairs + self.config.eval_center as usize;
        let results: Vec<f32> = (0..total)
            .into_par_iter()
            .map(|j| {
                let params: Vec<f32> = if j == 2 * pairs {
                    self.theta.clone()
                } else {
                    let e = &eps[j / 2];
                    let s = if j % 2 == 0 { sigma } else { -sigma };
                    self.theta.iter().zip(e).map(|(t, e)| t + s * e).collect()
                };
                let f = fitness(&self.make(params), seed_of(j / 2));
                if f.is_nan() { f32::NEG_INFINITY } else { f }
            })
            .collect();
        let fits = &results[..2 * pairs];
        let center = self.config.eval_center.then(|| results[2 * pairs]);
        // Notas: posição centrada em [-0,5, 0,5] ou aptidão bruta normalizada.
        let util: Vec<f32> = if self.config.rank_shaping {
            let mut u = vec![0.0f32; fits.len()];
            let m = (fits.len() - 1).max(1) as f32;
            for (pos, &i) in ranking(fits).iter().enumerate() {
                u[i] = 0.5 - pos as f32 / m;
            }
            u
        } else {
            let finite: Vec<f32> = fits.iter().copied().filter(|f| f.is_finite()).collect();
            let mean = finite.iter().sum::<f32>() / finite.len().max(1) as f32;
            let std = (finite.iter().map(|f| (f - mean).powi(2)).sum::<f32>()
                / finite.len().max(1) as f32)
                .sqrt()
                .max(1e-8);
            fits.iter()
                .map(|f| {
                    if f.is_finite() {
                        (f - mean) / std
                    } else {
                        -3.0
                    }
                })
                .collect()
        };
        // Melhor já visto (com o centro de antes do passo).
        let (bi, bf) = fits
            .iter()
            .enumerate()
            .fold((0usize, f32::NEG_INFINITY), |acc, (i, &f)| {
                if f > acc.1 { (i, f) } else { acc }
            });
        if let Some(c) = center {
            self.consider_best(self.theta.clone(), c);
        }
        let s = if bi % 2 == 0 { sigma } else { -sigma };
        let best_params: Vec<f32> = self
            .theta
            .iter()
            .zip(&eps[bi / 2])
            .map(|(t, e)| t + s * e)
            .collect();
        self.consider_best(best_params, bf);
        // Gradiente estimado, somado em ordem fixa.
        let mut grad = vec![0.0f32; n];
        for (k, e) in eps.iter().enumerate() {
            let w = util[2 * k] - util[2 * k + 1];
            if w != 0.0 {
                for (g, ei) in grad.iter_mut().zip(e) {
                    *g += w * ei;
                }
            }
        }
        let scale = 1.0 / (2.0 * pairs as f32 * sigma);
        for g in &mut grad {
            *g *= scale;
        }
        let grad_norm = grad.iter().map(|g| g * g).sum::<f32>().sqrt();
        let step_norm = self.apply(&grad);
        let mean = fits.iter().filter(|f| f.is_finite()).sum::<f32>()
            / fits.iter().filter(|f| f.is_finite()).count().max(1) as f32;
        let worst = fits.iter().copied().fold(f32::INFINITY, f32::min);
        let stats = EsStats {
            iteration: self.iteration,
            mean,
            best: bf,
            worst,
            center,
            grad_norm,
            step_norm,
            eval_seed,
        };
        self.history.push(stats.clone());
        self.iteration += 1;
        stats
    }

    /// Várias iterações; devolve o histórico.
    pub fn run<F>(&mut self, iterations: u32, fitness: F) -> &[EsStats]
    where
        F: Fn(&Mlp, u64) -> f32 + Sync,
    {
        for _ in 0..iterations {
            self.step(&fitness);
        }
        &self.history
    }

    fn consider_best(&mut self, params: Vec<f32>, fitness: f32) {
        if fitness.is_finite() && self.best.as_ref().is_none_or(|b| fitness > b.1) {
            self.best = Some((params, fitness));
        }
    }

    /// Aplica o passo de subida e devolve a sua norma.
    fn apply(&mut self, grad: &[f32]) -> f32 {
        let lr = self.config.learning_rate;
        let wd = self.config.weight_decay;
        self.t += 1;
        let mut step = vec![0.0f32; grad.len()];
        match self.config.optimizer {
            Optimizer::Sgd { momentum } => {
                for ((m, g), s) in self.m.iter_mut().zip(grad).zip(step.iter_mut()) {
                    *m = momentum * *m + g;
                    *s = lr * *m;
                }
            }
            Optimizer::Adam {
                beta1,
                beta2,
                epsilon,
            } => {
                let b1t = 1.0 - beta1.powi(self.t as i32);
                let b2t = 1.0 - beta2.powi(self.t as i32);
                for (((m, v), g), s) in self
                    .m
                    .iter_mut()
                    .zip(self.v.iter_mut())
                    .zip(grad)
                    .zip(step.iter_mut())
                {
                    *m = beta1 * *m + (1.0 - beta1) * g;
                    *v = beta2 * *v + (1.0 - beta2) * g * g;
                    let mh = *m / b1t;
                    let vh = *v / b2t;
                    *s = lr * mh / (vh.sqrt() + epsilon);
                }
            }
        }
        for (s, t) in step.iter_mut().zip(&self.theta) {
            *s -= lr * wd * t;
        }
        for (t, s) in self.theta.iter_mut().zip(&step) {
            *t += s;
        }
        step.iter().map(|s| s * s).sum::<f32>().sqrt()
    }
}

/// Resultado do refino de uma política durante a vida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Refinement {
    /// Política resultante (a melhor entre a herdada e a refinada, medidas no mesmo seed).
    pub policy: Mlp,
    /// Aptidão da política herdada.
    pub initial_fitness: f32,
    /// Aptidão da política resultante.
    pub final_fitness: f32,
    /// Histórico das iterações.
    pub history: Vec<EsStats>,
}

impl Refinement {
    /// Ganho de aptidão obtido.
    pub fn gain(&self) -> f32 {
        self.final_fitness - self.initial_fitness
    }
}

/// Aprendizado individual: refina `inherited` com `iterations` iterações de ES e devolve a melhor
/// entre a herdada e a refinada (comparadas com o mesmo seed de avaliação `seed`).
pub fn refine<F>(
    inherited: &Mlp,
    config: &EsConfig,
    iterations: u32,
    seed: u64,
    fitness: F,
) -> Refinement
where
    F: Fn(&Mlp, u64) -> f32 + Sync,
{
    let mut es = EvolutionStrategy::new(config.clone(), inherited, seed);
    es.run(iterations, &fitness);
    let judge = DetRng::new(seed).fork(0x7E57).next_u64();
    let initial = fitness(inherited, judge);
    let refined = es.policy();
    let refined_fit = fitness(&refined, judge);
    let (policy, final_fitness) = if refined_fit > initial {
        (refined, refined_fit)
    } else {
        (inherited.clone(), initial)
    };
    Refinement {
        policy,
        initial_fitness: initial,
        final_fitness,
        history: es.history,
    }
}
