//! Aprendizado cultural: o que um indivíduo aprende durante a vida (a diferença entre a política
//! refinada e a herdada) fica guardado como dado separado do genoma e pode ser passado adiante
//! por imitação.
//!
//! Cada traço cultural é um [`PolicyDelta`] com o ganho que trouxe ao autor. Traços com mais
//! prestígio (ganho, cópias, recência) são imitados com mais frequência; a imitação copia uma
//! fração do delta (fidelidade) com um pouco de ruído. O prestígio decai a cada era.

use crate::policy::{Mlp, MlpError};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Diferença de parâmetros entre duas políticas da mesma forma.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolicyDelta {
    /// Impressão digital da forma da política (ver [`crate::policy::MlpShape::fingerprint`]).
    pub shape_fingerprint: u64,
    /// `aprendida − herdada`, parâmetro a parâmetro.
    pub delta: Vec<f32>,
}

impl PolicyDelta {
    /// `learned − inherited`.
    pub fn between(inherited: &Mlp, learned: &Mlp) -> Result<Self, MlpError> {
        if inherited.shape() != learned.shape() {
            return Err(MlpError::Incompatible(format!(
                "{:?} contra {:?}",
                inherited.shape().sizes(),
                learned.shape().sizes()
            )));
        }
        Ok(Self {
            shape_fingerprint: inherited.shape().fingerprint(),
            delta: learned
                .params()
                .iter()
                .zip(inherited.params())
                .map(|(l, i)| l - i)
                .collect(),
        })
    }

    /// Soma `força × delta` aos parâmetros de `mlp`.
    pub fn apply(&self, mlp: &mut Mlp, strength: f32) -> Result<(), MlpError> {
        if mlp.shape().fingerprint() != self.shape_fingerprint
            || mlp.num_params() != self.delta.len()
        {
            return Err(MlpError::Incompatible(
                "o delta cultural é de outra forma de política".into(),
            ));
        }
        for (p, d) in mlp.params_mut().iter_mut().zip(&self.delta) {
            *p += strength * d;
        }
        Ok(())
    }

    /// Norma euclidiana do delta.
    pub fn norm(&self) -> f32 {
        self.delta.iter().map(|d| d * d).sum::<f32>().sqrt()
    }
}

/// Um traço cultural.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CulturalTrait {
    /// Identificador.
    pub id: u64,
    /// Indivíduo que aprendeu.
    pub author: u64,
    /// Era (ou geração) em que foi aprendido.
    pub era: u32,
    /// Tarefa a que se refere (ex.: `andar`, `pendulo`).
    pub task: String,
    /// O que foi aprendido.
    pub delta: PolicyDelta,
    /// Ganho de aptidão que trouxe ao autor.
    pub gain: f32,
    /// Prestígio atual (decai por era, sobe com cópias).
    pub prestige: f32,
    /// Quantas vezes foi imitado.
    pub copies: u32,
}

/// Configuração da memória cultural.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CultureConfig {
    /// Traços guardados no máximo (os de menor prestígio saem).
    pub capacity: usize,
    /// Fração do delta copiada na imitação, em (0, 1].
    pub fidelity: f32,
    /// Ruído da cópia, relativo à magnitude média do delta.
    pub noise: f32,
    /// Fator de prestígio por era (< 1 = esquecimento).
    pub decay: f32,
    /// Ganho mínimo para um aprendizado virar cultura.
    pub min_gain: f32,
    /// Prestígio somado a cada cópia, relativo ao ganho.
    pub copy_bonus: f32,
}

impl Default for CultureConfig {
    fn default() -> Self {
        Self {
            capacity: 64,
            fidelity: 0.8,
            noise: 0.1,
            decay: 0.9,
            min_gain: 0.0,
            copy_bonus: 0.05,
        }
    }
}

/// Memória cultural de uma população (serializável; vai no estado do mundo agregado).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CulturalMemory {
    config: CultureConfig,
    traits: Vec<CulturalTrait>,
    next_id: u64,
}

impl Default for CulturalMemory {
    fn default() -> Self {
        Self::new(CultureConfig::default())
    }
}

impl CulturalMemory {
    /// Memória vazia.
    pub fn new(config: CultureConfig) -> Self {
        Self {
            config,
            traits: Vec::new(),
            next_id: 1,
        }
    }

    /// Configuração.
    pub fn config(&self) -> &CultureConfig {
        &self.config
    }

    /// Traços guardados, em ordem de criação.
    pub fn traits(&self) -> &[CulturalTrait] {
        &self.traits
    }

    /// Guarda o que `author` aprendeu (de `inherited` para `learned`, com ganho `gain`).
    /// Devolve o id do traço, ou `None` se o ganho não bastou ou as formas não batem.
    pub fn record(
        &mut self,
        author: u64,
        era: u32,
        task: &str,
        inherited: &Mlp,
        learned: &Mlp,
        gain: f32,
    ) -> Option<u64> {
        if !gain.is_finite() || gain <= self.config.min_gain {
            return None;
        }
        let delta = PolicyDelta::between(inherited, learned).ok()?;
        if delta.norm() == 0.0 {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.traits.push(CulturalTrait {
            id,
            author,
            era,
            task: task.to_string(),
            delta,
            gain,
            prestige: gain,
            copies: 0,
        });
        if self.traits.len() > self.config.capacity.max(1) {
            // Sai o de menor prestígio (empate: o mais antigo).
            let worst = self
                .traits
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.prestige.total_cmp(&b.1.prestige).then(a.0.cmp(&b.0)))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let removed = self.traits.remove(worst);
            if removed.id == id {
                return None;
            }
        }
        Some(id)
    }

    /// Escolhe um professor para a tarefa e a forma de `mlp`, com chance proporcional ao
    /// prestígio (roleta). Devolve o índice do traço.
    fn choose(&self, mlp: &Mlp, task: &str, rng: &mut DetRng) -> Option<usize> {
        let fp = mlp.shape().fingerprint();
        let candidates: Vec<usize> = self
            .traits
            .iter()
            .enumerate()
            .filter(|(_, t)| t.task == task && t.delta.shape_fingerprint == fp && t.prestige > 0.0)
            .map(|(i, _)| i)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let total: f64 = candidates
            .iter()
            .map(|&i| self.traits[i].prestige as f64)
            .sum();
        let mut x = rng.next_f64() * total;
        for &i in &candidates {
            x -= self.traits[i].prestige as f64;
            if x < 0.0 {
                return Some(i);
            }
        }
        candidates.last().copied()
    }

    /// Imitação: aplica a `mlp` um traço escolhido por prestígio (fração `fidelidade` do delta,
    /// mais ruído). Devolve o id do traço imitado.
    pub fn imitate(&mut self, mlp: &mut Mlp, task: &str, rng: &mut DetRng) -> Option<u64> {
        let i = self.choose(mlp, task, rng)?;
        let t = &self.traits[i];
        let n = t.delta.delta.len().max(1) as f32;
        let mean_abs = t.delta.delta.iter().map(|d| d.abs()).sum::<f32>() / n;
        let noise = self.config.noise * mean_abs;
        let fidelity = self.config.fidelity.clamp(0.0, 1.0);
        for (p, d) in mlp.params_mut().iter_mut().zip(&t.delta.delta) {
            *p += fidelity * d + noise * rng.normal();
        }
        let id = t.id;
        let bonus = self.config.copy_bonus * t.gain.abs();
        let t = &mut self.traits[i];
        t.copies += 1;
        t.prestige += bonus;
        Some(id)
    }

    /// Fim de era: o prestígio decai; traços sem prestígio somem.
    pub fn end_era(&mut self) {
        let d = self.config.decay;
        for t in &mut self.traits {
            t.prestige *= d;
        }
        self.traits.retain(|t| t.prestige > 1e-6);
    }
}
