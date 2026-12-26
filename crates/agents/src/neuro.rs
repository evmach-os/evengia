//! Neuroevolução nativa: uma população de redes pequenas evolui por seleção, cruzamento e
//! mutação gaussiana, sem Python.
//!
//! Cada geração ([`Population::evolve`]):
//! 1. avalia todos os indivíduos em paralelo (rayon) com a função de aptidão `fitness(rede, seed)`;
//!    os resultados são recolhidos na ordem dos indivíduos, então a mesma semente da população
//!    dá sempre o mesmo resultado, com qualquer quantidade de fios;
//! 2. registra as estatísticas da geração no histórico e guarda o melhor de todos;
//! 3. (opcional) separa em espécies por distância dos parâmetros e divide a nota de cada um pelo
//!    tamanho da espécie (compartilhamento de aptidão sobre as posições do ranking);
//! 4. copia os `elitism` melhores sem mudança e completa a população com filhos: pai por torneio
//!    ou truncamento, cruzamento uniforme opcional e mutação gaussiana.
//!
//! Mutação autoadaptativa (opcional, `MutationConfig::adaptive`): cada indivíduo carrega o seu
//! `sigma` (tamanho da mutação) e a sua `taxa` (fração dos pesos mutados), que mudam de forma
//! log-normal a cada nascimento; valores que geram filhos melhores se espalham junto com eles.
//! Com aptidão muito ruidosa (episódios com início sorteado), a autoadaptação tende a encolher o
//! `sigma` cedo demais; por isso o padrão é mutação fixa em todos os pesos com seleção por
//! truncamento, que resolve o pêndulo de forma confiável.

use crate::policy::{Mlp, MlpError, param_distance};
use crate::selection::{Selection, rank_scores, ranking, select_one};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::path::Path;

/// Erros da neuroevolução.
#[derive(Debug, thiserror::Error)]
pub enum NeuroError {
    /// Configuração inválida.
    #[error("configuração inválida: {0}")]
    Config(String),
    /// Erro de forma das redes.
    #[error(transparent)]
    Mlp(#[from] MlpError),
    /// Falha ao ler ou gravar um checkpoint.
    #[error("checkpoint: {0}")]
    Io(#[from] std::io::Error),
    /// Checkpoint com conteúdo inválido.
    #[error("checkpoint inválido: {0}")]
    Json(#[from] serde_json::Error),
}

/// Mutação gaussiana.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MutationConfig {
    /// Desvio inicial da perturbação de cada peso.
    pub sigma: f32,
    /// Fração inicial dos pesos perturbados em cada filho, em (0, 1].
    pub rate: f32,
    /// Liga a autoadaptação de `sigma` e `taxa`.
    pub adaptive: bool,
    /// Intensidade da autoadaptação log-normal.
    pub tau: f32,
    /// Limites de `sigma`.
    pub sigma_min: f32,
    /// Limites de `sigma`.
    pub sigma_max: f32,
    /// Limites da taxa.
    pub rate_min: f32,
    /// Limites da taxa.
    pub rate_max: f32,
}

impl Default for MutationConfig {
    fn default() -> Self {
        Self {
            sigma: 0.1,
            rate: 1.0,
            adaptive: false,
            tau: 0.2,
            sigma_min: 1e-3,
            sigma_max: 1.0,
            rate_min: 0.01,
            rate_max: 1.0,
        }
    }
}

/// Especiação simples por distância dos parâmetros.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeciationConfig {
    /// Distância RMS inicial abaixo da qual dois indivíduos são da mesma espécie.
    pub threshold: f32,
    /// Quantidade de espécies desejada (o limiar se ajusta para chegar perto dela).
    pub target_species: usize,
    /// Fator de ajuste do limiar por geração (> 1).
    pub adjust: f32,
}

impl Default for SpeciationConfig {
    fn default() -> Self {
        Self {
            threshold: 0.3,
            target_species: 6,
            adjust: 1.1,
        }
    }
}

/// Configuração da população.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PopulationConfig {
    /// Indivíduos por geração.
    pub size: usize,
    /// Melhores copiados sem mudança para a geração seguinte.
    pub elitism: usize,
    /// Seleção dos pais.
    pub selection: Selection,
    /// Mutação.
    pub mutation: MutationConfig,
    /// Probabilidade de um filho vir de cruzamento uniforme de dois pais (0 = nunca).
    pub crossover_rate: f32,
    /// Especiação (desligada se `None`).
    pub speciation: Option<SpeciationConfig>,
    /// Todos os indivíduos de uma geração são avaliados com o mesmo seed (comparação justa);
    /// senão, cada um recebe o seu.
    pub shared_seed: bool,
}

impl Default for PopulationConfig {
    fn default() -> Self {
        Self {
            size: 64,
            elitism: 2,
            selection: Selection::Truncation { fraction: 0.2 },
            mutation: MutationConfig::default(),
            crossover_rate: 0.0,
            speciation: None,
            shared_seed: true,
        }
    }
}

impl PopulationConfig {
    fn validate(&self) -> Result<(), NeuroError> {
        if self.size < 2 {
            return Err(NeuroError::Config(
                "a população precisa de ao menos 2 indivíduos".into(),
            ));
        }
        if self.elitism >= self.size {
            return Err(NeuroError::Config(format!(
                "elitismo {} precisa ser menor que a população {}",
                self.elitism, self.size
            )));
        }
        let m = &self.mutation;
        let ok = m.sigma.is_finite()
            && m.sigma > 0.0
            && m.rate > 0.0
            && m.rate <= 1.0
            && m.sigma_min > 0.0
            && m.sigma_min <= m.sigma_max
            && m.rate_min > 0.0
            && m.rate_min <= m.rate_max
            && m.rate_max <= 1.0
            && m.tau >= 0.0;
        if !ok {
            return Err(NeuroError::Config(format!("mutação inválida: {m:?}")));
        }
        if !(0.0..=1.0).contains(&self.crossover_rate) {
            return Err(NeuroError::Config(
                "taxa de cruzamento fora de [0, 1]".into(),
            ));
        }
        Ok(())
    }
}

/// Um indivíduo da população.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Individual {
    /// Identificador único na população.
    pub id: u64,
    /// A rede.
    pub mlp: Mlp,
    /// Desvio da mutação herdado (autoadaptativo).
    pub sigma: f32,
    /// Taxa de mutação herdada (autoadaptativa).
    pub rate: f32,
    /// Aptidão da última avaliação.
    pub fitness: Option<f32>,
    /// Espécie (0 sem especiação).
    pub species: u32,
}

/// Estatísticas de uma geração.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GenerationStats {
    /// Número da geração (a partir de 0).
    pub generation: u32,
    /// Melhor aptidão.
    pub best: f32,
    /// Média.
    pub mean: f32,
    /// Mediana.
    pub median: f32,
    /// Pior.
    pub worst: f32,
    /// Desvio padrão.
    pub std: f32,
    /// Média dos `sigma` da população.
    pub mean_sigma: f32,
    /// Média das taxas de mutação.
    pub mean_rate: f32,
    /// Espécies (1 sem especiação).
    pub species: u32,
    /// Seed de avaliação da geração.
    pub eval_seed: u64,
}

/// Melhor indivíduo já visto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Champion {
    /// A rede.
    pub mlp: Mlp,
    /// Aptidão.
    pub fitness: f32,
    /// Geração em que apareceu.
    pub generation: u32,
}

/// Espécie: representante e identificador.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Species {
    id: u32,
    representative: Vec<f32>,
}

/// Formato do checkpoint.
const CHECKPOINT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    version: u32,
    population: Population,
}

/// População da neuroevolução (serializável: o checkpoint guarda tudo, inclusive o gerador).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Population {
    config: PopulationConfig,
    seed: u64,
    rng: DetRng,
    generation: u32,
    individuals: Vec<Individual>,
    history: Vec<GenerationStats>,
    champion: Option<Champion>,
    species: Vec<Species>,
    threshold: f32,
    next_species: u32,
    next_id: u64,
}

impl Population {
    /// População inicial aleatória com a forma de `template` (inicialização de Xavier/He).
    pub fn new(config: PopulationConfig, template: &Mlp, seed: u64) -> Result<Self, NeuroError> {
        config.validate()?;
        let rng = DetRng::new(seed);
        let mut init = rng.fork(0x1417);
        let mlps = (0..config.size)
            .map(|_| Mlp::random(template.shape().clone(), &mut init))
            .collect();
        Self::build(config, mlps, seed, rng)
    }

    /// População a partir de redes dadas (ex.: políticas herdadas). Se vierem menos que
    /// `config.size`, o resto são mutações das dadas; se vierem mais, sobram as primeiras.
    pub fn from_mlps(
        config: PopulationConfig,
        mlps: Vec<Mlp>,
        seed: u64,
    ) -> Result<Self, NeuroError> {
        config.validate()?;
        if mlps.is_empty() {
            return Err(NeuroError::Config("nenhuma rede inicial".into()));
        }
        let shape = mlps[0].shape().clone();
        if let Some(m) = mlps.iter().find(|m| m.shape() != &shape) {
            return Err(MlpError::Incompatible(format!(
                "{:?} contra {:?}",
                shape.sizes(),
                m.shape().sizes()
            ))
            .into());
        }
        let rng = DetRng::new(seed);
        let mut fill = rng.fork(0x1418);
        let base = mlps.len();
        let mut all = mlps;
        all.truncate(config.size);
        let sigma = config.mutation.sigma;
        let rate = config.mutation.rate;
        while all.len() < config.size {
            let mut m = all[all.len() % base].clone();
            mutate_params(m.params_mut(), sigma, rate, &mut fill);
            all.push(m);
        }
        Self::build(config, all, seed, rng)
    }

    fn build(
        config: PopulationConfig,
        mlps: Vec<Mlp>,
        seed: u64,
        rng: DetRng,
    ) -> Result<Self, NeuroError> {
        let threshold = config
            .speciation
            .as_ref()
            .map(|s| s.threshold)
            .unwrap_or(0.0);
        let individuals = mlps
            .into_iter()
            .enumerate()
            .map(|(i, mlp)| Individual {
                id: i as u64,
                mlp,
                sigma: config.mutation.sigma,
                rate: config.mutation.rate,
                fitness: None,
                species: 0,
            })
            .collect::<Vec<_>>();
        let next_id = individuals.len() as u64;
        Ok(Self {
            config,
            seed,
            rng,
            generation: 0,
            individuals,
            history: Vec::new(),
            champion: None,
            species: Vec::new(),
            threshold,
            next_species: 1,
            next_id,
        })
    }

    /// Configuração.
    pub fn config(&self) -> &PopulationConfig {
        &self.config
    }

    /// Geração atual (quantas já evoluíram).
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Indivíduos da geração atual.
    pub fn individuals(&self) -> &[Individual] {
        &self.individuals
    }

    /// Histórico, uma entrada por geração avaliada.
    pub fn history(&self) -> &[GenerationStats] {
        &self.history
    }

    /// Melhor indivíduo já visto.
    pub fn champion(&self) -> Option<&Champion> {
        self.champion.as_ref()
    }

    /// Seed de avaliação da geração `g` (o indivíduo `i` usa o mesmo, ou um derivado se
    /// `shared_seed` estiver desligado).
    pub fn eval_seed(&self, generation: u32) -> u64 {
        DetRng::new(self.seed)
            .fork(0xE7A1 ^ ((generation as u64) << 16))
            .next_u64()
    }

    fn individual_seed(&self, generation: u32, index: usize) -> u64 {
        let s = self.eval_seed(generation);
        if self.config.shared_seed {
            s
        } else {
            DetRng::new(s).fork(index as u64).next_u64()
        }
    }

    /// Avalia em paralelo os indivíduos ainda sem aptidão. Resultados na ordem dos indivíduos.
    pub fn evaluate<F>(&mut self, fitness: &F)
    where
        F: Fn(&Mlp, u64) -> f32 + Sync,
    {
        let g = self.generation;
        let seeds: Vec<u64> = (0..self.individuals.len())
            .map(|i| self.individual_seed(g, i))
            .collect();
        let results: Vec<Option<f32>> = self
            .individuals
            .par_iter()
            .zip(seeds.par_iter())
            .map(|(ind, &seed)| match ind.fitness {
                Some(_) => None,
                None => Some(fitness(&ind.mlp, seed)),
            })
            .collect();
        for (ind, r) in self.individuals.iter_mut().zip(results) {
            if let Some(f) = r {
                ind.fitness = Some(if f.is_nan() { f32::NEG_INFINITY } else { f });
            }
        }
    }

    /// Uma geração completa: avalia, registra, seleciona e reproduz. Devolve as estatísticas
    /// da geração avaliada.
    pub fn evolve<F>(&mut self, fitness: F) -> GenerationStats
    where
        F: Fn(&Mlp, u64) -> f32 + Sync,
    {
        self.evaluate(&fitness);
        let fit: Vec<f32> = self
            .individuals
            .iter()
            .map(|i| i.fitness.unwrap_or(f32::NEG_INFINITY))
            .collect();
        let n_species = self.speciate();
        let stats = self.stats(&fit, n_species);
        self.history.push(stats.clone());
        let order = ranking(&fit);
        let best = order[0];
        if self.champion.as_ref().is_none_or(|c| fit[best] > c.fitness) {
            self.champion = Some(Champion {
                mlp: self.individuals[best].mlp.clone(),
                fitness: fit[best],
                generation: self.generation,
            });
        }
        self.reproduce(&fit, &order);
        self.generation += 1;
        stats
    }

    /// Várias gerações seguidas; devolve o histórico completo.
    pub fn run<F>(&mut self, generations: u32, fitness: F) -> &[GenerationStats]
    where
        F: Fn(&Mlp, u64) -> f32 + Sync,
    {
        for _ in 0..generations {
            self.evolve(&fitness);
        }
        &self.history
    }

    fn stats(&self, fit: &[f32], species: u32) -> GenerationStats {
        let n = fit.len() as f64;
        let finite: Vec<f32> = fit.iter().copied().filter(|f| f.is_finite()).collect();
        let mean = if finite.is_empty() {
            f64::NEG_INFINITY
        } else {
            finite.iter().map(|&f| f as f64).sum::<f64>() / finite.len() as f64
        };
        let var = if finite.is_empty() {
            0.0
        } else {
            finite
                .iter()
                .map(|&f| (f as f64 - mean).powi(2))
                .sum::<f64>()
                / finite.len() as f64
        };
        let mut sorted = fit.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        GenerationStats {
            generation: self.generation,
            best: sorted[sorted.len() - 1],
            mean: mean as f32,
            median: sorted[sorted.len() / 2],
            worst: sorted[0],
            std: var.sqrt() as f32,
            mean_sigma: (self.individuals.iter().map(|i| i.sigma as f64).sum::<f64>() / n) as f32,
            mean_rate: (self.individuals.iter().map(|i| i.rate as f64).sum::<f64>() / n) as f32,
            species,
            eval_seed: self.eval_seed(self.generation),
        }
    }

    /// Separa em espécies (em ordem de índice, comparando com os representantes da geração
    /// anterior) e ajusta o limiar. Devolve a quantidade de espécies.
    fn speciate(&mut self) -> u32 {
        let Some(sp) = self.config.speciation.clone() else {
            for i in &mut self.individuals {
                i.species = 0;
            }
            return 1;
        };
        let mut reps = std::mem::take(&mut self.species);
        let mut members: Vec<usize> = vec![0; reps.len()];
        for ind in &mut self.individuals {
            let p = ind.mlp.params();
            let found = reps
                .iter()
                .position(|r| param_distance(&r.representative, p) < self.threshold);
            let k = match found {
                Some(k) => k,
                None => {
                    reps.push(Species {
                        id: self.next_species,
                        representative: p.to_vec(),
                    });
                    members.push(0);
                    self.next_species += 1;
                    reps.len() - 1
                }
            };
            members[k] += 1;
            ind.species = reps[k].id;
        }
        // Espécies vazias somem; o representante passa a ser o primeiro membro (menor índice).
        let mut kept = Vec::new();
        for (r, &m) in reps.into_iter().zip(&members) {
            if m == 0 {
                continue;
            }
            let first = self
                .individuals
                .iter()
                .find(|i| i.species == r.id)
                .map(|i| i.mlp.params().to_vec())
                .unwrap_or(r.representative);
            kept.push(Species {
                id: r.id,
                representative: first,
            });
        }
        let count = kept.len();
        self.species = kept;
        let adjust = sp.adjust.max(1.0 + 1e-3);
        if count > sp.target_species {
            self.threshold *= adjust;
        } else if count < sp.target_species {
            self.threshold /= adjust;
        }
        self.threshold = self.threshold.max(1e-6);
        count as u32
    }

    fn reproduce(&mut self, fit: &[f32], order: &[usize]) {
        let n = self.config.size;
        // Notas por posição; com especiação, divididas pelo tamanho da espécie.
        let mut score = rank_scores(fit);
        if self.config.speciation.is_some() {
            let sizes: Vec<usize> = self
                .individuals
                .iter()
                .map(|i| {
                    self.individuals
                        .iter()
                        .filter(|j| j.species == i.species)
                        .count()
                })
                .collect();
            for (s, n) in score.iter_mut().zip(sizes) {
                *s /= n.max(1) as f32;
            }
        }
        let all: Vec<usize> = (0..self.individuals.len()).collect();
        let mut next = Vec::with_capacity(n);
        for &i in order.iter().take(self.config.elitism) {
            let mut e = self.individuals[i].clone();
            e.fitness = None;
            next.push(e);
        }
        let m = self.config.mutation.clone();
        while next.len() < n {
            let a = select_one(&score, &all, self.config.selection, &mut self.rng).unwrap_or(0);
            let pa = &self.individuals[a];
            let mut params = pa.mlp.params().to_vec();
            let mut sigma = pa.sigma;
            let mut rate = pa.rate;
            if self.config.crossover_rate > 0.0 && self.rng.next_f32() < self.config.crossover_rate
            {
                // Segundo pai da mesma espécie, se houver outro; senão, de qualquer uma.
                let same: Vec<usize> = all
                    .iter()
                    .copied()
                    .filter(|&j| j != a && self.individuals[j].species == pa.species)
                    .collect();
                let pool = if same.is_empty() { &all } else { &same };
                if let Some(b) = select_one(&score, pool, self.config.selection, &mut self.rng) {
                    let pb = &self.individuals[b];
                    for (x, y) in params.iter_mut().zip(pb.mlp.params()) {
                        if self.rng.next_u32() & 1 == 1 {
                            *x = *y;
                        }
                    }
                    sigma = (sigma * pb.sigma).sqrt();
                    rate = (rate * pb.rate).sqrt();
                }
            }
            if m.adaptive {
                sigma = (sigma * (m.tau * self.rng.normal()).exp()).clamp(m.sigma_min, m.sigma_max);
                rate = (rate * (m.tau * self.rng.normal()).exp()).clamp(m.rate_min, m.rate_max);
            }
            mutate_params(&mut params, sigma, rate, &mut self.rng);
            let mlp =
                Mlp::from_params(pa.mlp.shape().clone(), params).unwrap_or_else(|_| pa.mlp.clone());
            next.push(Individual {
                id: self.next_id,
                mlp,
                sigma,
                rate,
                fitness: None,
                species: 0,
            });
            self.next_id += 1;
        }
        self.individuals = next;
    }

    /// Hash estável dos parâmetros e aptidões (para conferir determinismo entre execuções).
    pub fn state_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u32| {
            for b in v.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        };
        mix(self.generation);
        for i in &self.individuals {
            for p in i.mlp.params() {
                mix(p.to_bits());
            }
            mix(i.sigma.to_bits());
            mix(i.rate.to_bits());
        }
        for s in &self.history {
            mix(s.best.to_bits());
            mix(s.mean.to_bits());
        }
        h
    }

    /// Serializa em JSON (checkpoint com versão).
    pub fn to_json(&self) -> Result<String, NeuroError> {
        let c = CheckpointRef {
            version: CHECKPOINT_VERSION,
            population: self,
        };
        Ok(serde_json::to_string(&c)?)
    }

    /// Lê um checkpoint em JSON.
    pub fn from_json(text: &str) -> Result<Self, NeuroError> {
        let c: Checkpoint = serde_json::from_str(text)?;
        if c.version != CHECKPOINT_VERSION {
            return Err(NeuroError::Config(format!(
                "checkpoint na versão {}, esta engine lê a {CHECKPOINT_VERSION}",
                c.version
            )));
        }
        c.population.config.validate()?;
        Ok(c.population)
    }

    /// Grava um checkpoint (JSON) no disco.
    pub fn save_checkpoint(&self, path: &Path) -> Result<(), NeuroError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }

    /// Lê um checkpoint do disco.
    pub fn load_checkpoint(path: &Path) -> Result<Self, NeuroError> {
        Self::from_json(&std::fs::read_to_string(path)?)
    }
}

#[derive(Serialize)]
struct CheckpointRef<'a> {
    version: u32,
    population: &'a Population,
}

/// Mutação gaussiana: cada parâmetro, com probabilidade `rate`, recebe `sigma · N(0, 1)`.
pub fn mutate_params(params: &mut [f32], sigma: f32, rate: f32, rng: &mut DetRng) {
    for p in params {
        if rng.next_f32() < rate {
            *p += sigma * rng.normal();
        }
    }
}
