//! Seleção e reprodução nas eras, como funções puras sobre uma trait de hospedeiro.
//!
//! Quem é dono dos indivíduos (o mundo agregado, na próxima etapa) implementa
//! [`PopulationHost`]: lista os vivos, diz a aptidão de cada um (sobrevivência, prole, energia) e
//! cria ou remove indivíduos. [`era_step`] aplica uma era: os piores morrem, os pais são escolhidos
//! por aptidão, os filhos nascem de cruzamento e mutação do genoma e, com alguma chance, imitam um
//! traço da [`CulturalMemory`] (aprendizado cultural, separado do genoma).

use crate::culture::CulturalMemory;
use crate::genome::{GeneLimits, Genome};
use crate::policy::Mlp;
use crate::selection::{Selection, ranking, select_one};
use bodies::def::BodyParams;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Identificador de um indivíduo no hospedeiro.
pub type IndividualId = u64;

/// Um nascimento pronto para o hospedeiro criar o indivíduo.
#[derive(Clone, Debug, PartialEq)]
pub struct Birth {
    /// Genoma do filho.
    pub genome: Genome,
    /// Corpo expresso do genoma.
    pub body: BodyParams,
    /// Política inicial: a do genoma, mais o traço cultural imitado (se houver).
    pub policy: Mlp,
    /// Pais (no hospedeiro).
    pub parents: (IndividualId, Option<IndividualId>),
    /// Traço cultural imitado.
    pub cultural_trait: Option<u64>,
}

/// Dono da população nas eras (o mundo agregado).
pub trait PopulationHost {
    /// Indivíduos vivos, em ordem estável (ex.: por id).
    fn living(&self) -> Vec<IndividualId>;
    /// Genoma de um indivíduo vivo.
    fn genome(&self, id: IndividualId) -> Option<&Genome>;
    /// Aptidão acumulada na era (sobrevivência, reprodução, energia...).
    fn fitness(&self, id: IndividualId) -> f32;
    /// Capacidade de suporte: quantos indivíduos o ambiente sustenta.
    fn capacity(&self) -> usize;
    /// Cria um indivíduo e devolve o seu id.
    fn spawn(&mut self, birth: Birth) -> IndividualId;
    /// Remove um indivíduo (morte).
    fn remove(&mut self, id: IndividualId);
}

/// Configuração de uma era.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EraConfig {
    /// Fração dos vivos que morre no fim da era (os de pior aptidão).
    pub mortality: f32,
    /// Seleção dos pais.
    pub selection: Selection,
    /// Probabilidade de reprodução sexuada (cruzamento de dois pais).
    pub crossover_rate: f32,
    /// Limites da mutação do genoma.
    pub limits: GeneLimits,
    /// Probabilidade de um recém-nascido imitar um traço cultural.
    pub imitation_rate: f32,
    /// Tarefa usada para escolher traços culturais.
    pub task: String,
}

impl Default for EraConfig {
    fn default() -> Self {
        Self {
            mortality: 0.5,
            selection: Selection::Tournament { size: 3 },
            crossover_rate: 0.5,
            limits: GeneLimits::default(),
            imitation_rate: 0.5,
            task: "geral".into(),
        }
    }
}

/// Resumo de uma era.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EraReport {
    /// Vivos no começo.
    pub population_before: usize,
    /// Mortes.
    pub deaths: usize,
    /// Nascimentos.
    pub births: usize,
    /// Nascimentos que imitaram cultura.
    pub imitations: usize,
    /// Aptidão média dos vivos no começo.
    pub mean_fitness: f32,
    /// Melhor aptidão no começo.
    pub best_fitness: f32,
    /// Ids dos nascidos.
    pub newborns: Vec<IndividualId>,
}

/// Reprodução: cruzamento (se houver segundo pai) e mutação.
pub fn reproduce(a: &Genome, b: Option<&Genome>, limits: &GeneLimits, rng: &mut DetRng) -> Genome {
    let mut child = match b {
        Some(b) => Genome::crossover(a, b, rng),
        None => a.clone(),
    };
    child.mutate(rng, limits);
    child
}

/// Prepara um nascimento: expressa o genoma e aplica a imitação cultural (com probabilidade
/// `imitation_rate`). Devolve `None` se o genoma não se expressar (forma inválida).
pub fn birth(
    genome: Genome,
    parents: (IndividualId, Option<IndividualId>),
    culture: Option<&mut CulturalMemory>,
    config: &EraConfig,
    rng: &mut DetRng,
) -> Option<Birth> {
    let (body, mut policy) = genome.express().ok()?;
    let mut cultural_trait = None;
    if let Some(c) = culture
        && rng.next_f32() < config.imitation_rate
    {
        cultural_trait = c.imitate(&mut policy, &config.task, rng);
    }
    Some(Birth {
        genome,
        body,
        policy,
        parents,
        cultural_trait,
    })
}

/// Uma era: morte dos piores, escolha dos pais e nascimentos até a capacidade de suporte.
pub fn era_step<H: PopulationHost>(
    host: &mut H,
    config: &EraConfig,
    mut culture: Option<&mut CulturalMemory>,
    rng: &mut DetRng,
) -> EraReport {
    let living = host.living();
    let fitness: Vec<f32> = living.iter().map(|&id| host.fitness(id)).collect();
    let mut report = EraReport {
        population_before: living.len(),
        ..EraReport::default()
    };
    if !living.is_empty() {
        let finite: Vec<f32> = fitness.iter().copied().filter(|f| f.is_finite()).collect();
        report.mean_fitness = finite.iter().sum::<f32>() / finite.len().max(1) as f32;
        report.best_fitness = fitness.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    }
    // Mortes: os piores (mantém ao menos um vivo para reproduzir).
    let order = ranking(&fitness);
    let mortality = if config.mortality.is_finite() {
        config.mortality.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let deaths =
        ((living.len() as f32 * mortality).round() as usize).min(living.len().saturating_sub(1));
    let survivors: Vec<usize> = order[..living.len() - deaths].to_vec();
    for &i in &order[living.len() - deaths..] {
        host.remove(living[i]);
    }
    report.deaths = deaths;
    if survivors.is_empty() {
        return report;
    }
    // Nascimentos até a capacidade, pais escolhidos entre os sobreviventes.
    let free = host.capacity().saturating_sub(survivors.len());
    let parents: Vec<(IndividualId, Genome)> = survivors
        .iter()
        .filter_map(|&i| host.genome(living[i]).map(|g| (living[i], g.clone())))
        .collect();
    let parent_fit: Vec<f32> = survivors.iter().map(|&i| fitness[i]).collect();
    let all: Vec<usize> = (0..parents.len()).collect();
    for _ in 0..free {
        let Some(a) = select_one(&parent_fit, &all, config.selection, rng) else {
            break;
        };
        let second = if parents.len() > 1 && rng.next_f32() < config.crossover_rate {
            let others: Vec<usize> = all.iter().copied().filter(|&j| j != a).collect();
            select_one(&parent_fit, &others, config.selection, rng)
        } else {
            None
        };
        let child = reproduce(
            &parents[a].1,
            second.map(|b| &parents[b].1),
            &config.limits,
            rng,
        );
        let ids = (parents[a].0, second.map(|b| parents[b].0));
        if let Some(b) = birth(child, ids, culture.as_deref_mut(), config, rng) {
            if b.cultural_trait.is_some() {
                report.imitations += 1;
            }
            report.newborns.push(host.spawn(b));
            report.births += 1;
        }
    }
    if let Some(c) = culture {
        c.end_era();
    }
    report
}
