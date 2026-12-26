//! Genoma das eras: mutação, cruzamento e expressão (corpo + política inicial), e algumas eras
//! num mundo de brinquedo que implementa `PopulationHost`: o corpo muda a física do pêndulo
//! (altura = comprimento, força × metabolismo = torque disponível), a energia gasta pesa contra,
//! os melhores aprendem durante a vida (ES) e o que aprendem vira cultura imitada pelos filhos.
//!
//! `cargo run -p agents --release --example genoma [eras]`

use agents::envs::{Pendulo, PenduloConfig};
use agents::{
    Activation, Birth, BodyGenes, CulturalMemory, CultureConfig, EraConfig, EsConfig, GeneLimits,
    Genome, IndividualId, Mlp, MlpShape, PopulationHost, era_step, mean_return, refine,
};
use bodies::def::{BodyParams, Species};
use rayon::prelude::*;
use sim_core::DetRng;
use std::collections::BTreeMap;

struct Individuo {
    genome: Genome,
    body: BodyParams,
    policy: Mlp,
    fitness: f32,
}

/// Mundo agregado de brinquedo: guarda os indivíduos e mede a aptidão de cada um.
struct MundoBrinquedo {
    vivos: BTreeMap<IndividualId, Individuo>,
    proximo: IndividualId,
    capacidade: usize,
}

impl PopulationHost for MundoBrinquedo {
    fn living(&self) -> Vec<IndividualId> {
        self.vivos.keys().copied().collect()
    }
    fn genome(&self, id: IndividualId) -> Option<&Genome> {
        self.vivos.get(&id).map(|i| &i.genome)
    }
    fn fitness(&self, id: IndividualId) -> f32 {
        self.vivos
            .get(&id)
            .map(|i| i.fitness)
            .unwrap_or(f32::NEG_INFINITY)
    }
    fn capacity(&self) -> usize {
        self.capacidade
    }
    fn spawn(&mut self, b: Birth) -> IndividualId {
        let id = self.proximo;
        self.proximo += 1;
        self.vivos.insert(
            id,
            Individuo {
                genome: b.genome,
                body: b.body,
                policy: b.policy,
                fitness: f32::NAN,
            },
        );
        id
    }
    fn remove(&mut self, id: IndividualId) {
        self.vivos.remove(&id);
    }
}

/// O corpo define a física: comprimento ∝ altura, torque ∝ força × √metabolismo.
fn ambiente(genes: &BodyGenes) -> Pendulo {
    Pendulo::new(PenduloConfig {
        length: genes.height,
        max_torque: 4.0 * genes.muscle_strength * genes.metabolism.sqrt(),
        max_steps: 150,
        ..PenduloConfig::default()
    })
}

/// Custo de energia de um episódio: força × metabolismo.
fn custo(genes: &BodyGenes) -> f32 {
    40.0 * genes.muscle_strength * genes.metabolism
}

fn aptidao(genes: &BodyGenes, policy: &Mlp, seed: u64) -> f32 {
    let mut env = ambiente(genes);
    mean_return(&mut env, policy, seed, 2) - custo(genes)
}

/// Uma vida: mede a aptidão de todos (em paralelo, recolhida em ordem de id); os 3 melhores
/// refinam a política (ES) e gravam o que aprenderam na cultura.
fn viver(mundo: &mut MundoBrinquedo, cultura: &mut CulturalMemory, era: u32, seed: u64) {
    let ids = mundo.living();
    let fits: Vec<f32> = ids
        .par_iter()
        .map(|id| {
            let i = &mundo.vivos[id];
            aptidao(&i.genome.body, &i.policy, seed)
        })
        .collect();
    for (id, f) in ids.iter().zip(&fits) {
        if let Some(i) = mundo.vivos.get_mut(id) {
            i.fitness = *f;
        }
    }
    let mut ordem: Vec<usize> = (0..ids.len()).collect();
    ordem.sort_by(|&a, &b| fits[b].total_cmp(&fits[a]).then(a.cmp(&b)));
    let es = EsConfig {
        pairs: 6,
        sigma: 0.1,
        learning_rate: 0.05,
        eval_center: false,
        ..EsConfig::default()
    };
    for &k in ordem.iter().take(3) {
        let id = ids[k];
        let (genes, herdada) = {
            let i = &mundo.vivos[&id];
            (i.genome.body.clone(), i.policy.clone())
        };
        let r = refine(&herdada, &es, 4, seed ^ id, |m: &Mlp, s| {
            aptidao(&genes, m, s)
        });
        cultura.record(id, era, "pendulo", &herdada, &r.policy, r.gain());
        let ganho = r.gain().max(0.0);
        if let Some(i) = mundo.vivos.get_mut(&id) {
            i.policy = r.policy;
            i.fitness += ganho;
        }
    }
}

fn media<F: Fn(&Individuo) -> f32>(m: &MundoBrinquedo, f: F) -> f32 {
    m.vivos.values().map(f).sum::<f32>() / m.vivos.len().max(1) as f32
}

fn simula(eras: u32, seed: u64, imprime: bool) -> Result<(f32, u64), Box<dyn std::error::Error>> {
    let mut rng = DetRng::new(seed);
    let limites = GeneLimits {
        height: agents::GeneRange::new(0.6, 1.4),
        muscle_strength: agents::GeneRange::new(0.3, 3.0),
        metabolism: agents::GeneRange::new(0.3, 3.0),
        body_sigma: 0.08,
        ..GeneLimits::default()
    };
    let forma = MlpShape::new(&[3, 12, 1], &[Activation::Tanh, Activation::Tanh])?;
    let mut mundo = MundoBrinquedo {
        vivos: BTreeMap::new(),
        proximo: 1,
        capacidade: 32,
    };
    let config = EraConfig {
        limits: limites.clone(),
        task: "pendulo".into(),
        ..EraConfig::default()
    };
    for _ in 0..mundo.capacidade {
        let g = Genome::random(Species::Critter, &["perna"], &forma, &limites, &mut rng);
        let b =
            agents::eras::birth(g, (0, None), None, &config, &mut rng).ok_or("genoma inválido")?;
        mundo.spawn(b);
    }
    let mut cultura = CulturalMemory::new(CultureConfig {
        fidelity: 0.8,
        noise: 0.05,
        ..CultureConfig::default()
    });
    if imprime {
        println!(
            "era | vivos | aptidão média | melhor  | força | metab. | altura | traços | imitações"
        );
    }
    let mut ultima = 0.0;
    for era in 0..eras {
        let seed_era = DetRng::new(seed).fork(era as u64).next_u64();
        viver(&mut mundo, &mut cultura, era, seed_era);
        let forca = media(&mundo, |i| i.genome.body.muscle_strength);
        let metab = media(&mundo, |i| i.genome.body.metabolism);
        let altura = media(&mundo, |i| i.body.height);
        let r = era_step(&mut mundo, &config, Some(&mut cultura), &mut rng);
        ultima = r.mean_fitness;
        if imprime {
            println!(
                "{era:3} | {:5} | {:13.1} | {:7.1} | {forca:5.2} | {metab:6.2} | {altura:5.3} m | {:6} | {:3} de {}",
                r.population_before,
                r.mean_fitness,
                r.best_fitness,
                cultura.traits().len(),
                r.imitations,
                r.births
            );
        }
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for i in mundo.vivos.values() {
        for p in &i.genome.policy {
            h = (h ^ p.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
        }
        h = (h ^ i.genome.body.muscle_strength.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
    }
    Ok((ultima, h))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let eras: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(15);
    let mut rng = DetRng::new(2);
    let limites = GeneLimits::default();
    let forma = MlpShape::new(&[3, 12, 1], &[Activation::Tanh, Activation::Tanh])?;

    // Mutação, cruzamento e expressão.
    let a = Genome::random(
        Species::Humanoid,
        &["braco", "perna"],
        &forma,
        &limites,
        &mut rng,
    );
    let b = Genome::random(
        Species::Humanoid,
        &["braco", "perna", "ombro"],
        &forma,
        &limites,
        &mut rng,
    );
    let mut filho = Genome::crossover(&a, &b, &mut rng);
    let antes = filho.clone();
    filho.mutate(&mut rng, &limites);
    let mostra = |nome: &str, g: &Genome| -> Result<(), Box<dyn std::error::Error>> {
        let (corpo, politica) = g.express()?;
        println!(
            "{nome:16} altura {:.3} m, massa {:5.1} kg, força {:.3}, gordura {:.3}, metab. {:.3}, proporções {:?}, taxa {:.4}, sigma {:.4}, política {} pesos",
            corpo.height,
            corpo.mass,
            corpo.muscle_strength,
            corpo.fat,
            corpo.metabolism,
            corpo.proportions,
            g.mutation_rate,
            g.mutation_sigma,
            politica.num_params()
        );
        Ok(())
    };
    mostra("pai A", &a)?;
    mostra("pai B", &b)?;
    mostra("filho (cruzado)", &antes)?;
    mostra("filho (mutado)", &filho)?;
    println!(
        "distâncias: A–B {:.3}, filho–A {:.3}, filho–B {:.3}, mutação {:.4}",
        a.distance(&b),
        filho.distance(&a),
        filho.distance(&b),
        filho.distance(&antes)
    );

    println!("\nEras no mundo de brinquedo (capacidade 32, metade morre por era):");
    let (fim, hash1) = simula(eras, 2026, true)?;
    let (fim2, hash2) = simula(eras, 2026, false)?;
    println!(
        "mesmo seed duas vezes: aptidão final {fim:.2} e {fim2:.2}, hash {hash1:016x} e {hash2:016x}: {}",
        if hash1 == hash2 && fim == fim2 {
            "idênticos"
        } else {
            "DIFERENTES"
        }
    );
    Ok(())
}
