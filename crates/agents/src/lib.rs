//! `agents`: núcleo de IA da Evengia — interface de agente em lote, neuroevolução e estratégia de
//! evolução nativas, genoma e cultura das eras, ONNX, inferência em lote (CPU e GPU) e o cliente
//! do motor-llm.
//!
//! Módulos:
//! - [`policy`]: [`Mlp`] (camadas densas, parâmetros num vetor plano, passo único e em lote);
//! - [`env`] e [`vec_env`]: [`AgentEnv`] no estilo Gym e [`VecEnv`] com N instâncias em paralelo;
//!   [`shm`]: os buffers do lote num arquivo mapeado (layout `EVAG` v1);
//! - [`envs`]: ambientes nativos de brinquedo ([`envs::Pendulo`] sobre o `sim-core`,
//!   [`envs::Carrinho`]) e o registro de ambientes por nome;
//! - [`neuro`]: [`Population`] (neuroevolução); [`es`]: [`EvolutionStrategy`] (OpenAI-ES) e
//!   [`es::refine`] (aprendizado durante a vida); [`selection`]: seleção por aptidão;
//! - [`genome`], [`culture`] e [`eras`]: genoma (corpo + política inicial), memória cultural e a
//!   seleção/reprodução nas eras sobre a trait [`eras::PopulationHost`];
//! - [`onnx`]: exportar e importar políticas em `.onnx`;
//! - [`gpu`] (feature `gpu`): [`gpu::BatchInference`] e [`gpu::BatchPolicy`] (GPU com recuo para a CPU);
//! - [`llm`] (feature `llm`): reexportação de `motor::llm`, o cliente do motor-llm;
//! - [`corpo`]: o agente de um corpo do `world` (observação dos sensores, ação por músculo ou
//!   CPG), comum ao treino e ao jogo; [`envs::Criatura`] e [`envs::Humano`] sobre ele;
//! - [`pool`]: [`pool::WorldPool`] e [`pool::EnvPool`], mundos e ambientes em paralelo para treino
//!   headless;
//! - [`politicas`]: [`politicas::PolicyExtension`], extensão do mundo que roda políticas ONNX em
//!   lote nos corpos de IA;
//! - [`eras_mundo`]: [`eras_mundo::PopulacaoGenetica`], genomas de uma espécie do mundo agregado
//!   (seleção pela sobrevivência no agregado, aprendizado individual e cultural);
//! - feature `construcao` (usa a `api`, o `game` e o `nav`): [`playtest`] (teste automático de
//!   fases: agentes por objetivos jogando em paralelo, relatório, mapas de calor, replays,
//!   análise estática com navegação), [`builder`] (construção assistida por IA: pedido em texto
//!   → rascunho de operações do compositor, pelo motor-llm ou por regras) e
//!   [`partida`] e [`sessao`] (partidas gravadas em `testes/*.partida.ron`, jogadas sem janela) e
//!   [`experimentos`] (execuções longas em segundo plano com progresso, cancelamento e
//!   resultados persistidos).
//!
//! Determinismo: todo sorteio sai de `sim_core::DetRng`; as avaliações paralelas (rayon) são
//! recolhidas em ordem fixa; nada usa o relógio do sistema no treino (só para medir e relatar).
//!
//! O `api` (HeadlessPool) ainda não é usado: o pool daqui faz o papel dele no treino.

#![warn(missing_docs)]

#[cfg(feature = "construcao")]
pub mod builder;
pub mod corpo;
pub mod culture;
pub mod env;
pub mod envs;
pub mod eras;
pub mod eras_mundo;
pub mod es;
#[cfg(feature = "construcao")]
pub mod experimentos;
pub mod genome;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(feature = "llm")]
pub mod llm;
pub mod neuro;
pub mod onnx;
#[cfg(feature = "construcao")]
pub mod partida;
#[cfg(feature = "construcao")]
pub mod playtest;
pub mod policy;
pub mod politicas;
pub mod pool;
pub mod selection;
#[cfg(feature = "construcao")]
pub mod sessao;
pub mod shm;
pub mod vec_env;

pub use culture::{CulturalMemory, CulturalTrait, CultureConfig, PolicyDelta};
pub use env::{
    ActionKind, ActionSpec, AgentEnv, EnvError, EpisodeBuffers, EpisodeSummary, Info, Obs,
    ObservationSpec, StepOutcome, StepResult, mean_return, run_episode,
};
pub use eras::{Birth, EraConfig, EraReport, IndividualId, PopulationHost, era_step, reproduce};
pub use es::{EsConfig, EsStats, EvolutionStrategy, Optimizer, Refinement, refine};
pub use genome::{BodyGenes, GeneLimits, GeneRange, Genome};
pub use neuro::{
    Champion, GenerationStats, Individual, MutationConfig, NeuroError, Population,
    PopulationConfig, SpeciationConfig,
};
pub use onnx::OnnxError;
pub use policy::{Activation, BatchScratch, Layer, Mlp, MlpError, MlpShape, Scratch};
pub use selection::{Selection, select};
pub use shm::{SharedBuffers, SharedLayout};
pub use vec_env::VecEnv;
