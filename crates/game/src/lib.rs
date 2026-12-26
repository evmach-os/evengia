//! `game`: camada de jogo da Evengia. Lê e altera o estado da simulação por regras declaradas na
//! cena e por scripts C#, sempre pela mesma API que a IA e o ModBridge usam (variáveis, operações
//! de cena, ações nomeadas, mover/criar/remover entidades) — nunca mexe direto nas partículas.
//! Os mesmos blocos servem para os modos 2D e 3D.
//!
//! - [`cond`]: linguagem de condições em texto (docs/CONTRACTS.md §9) — léxico, sintaxe,
//!   checagem de nomes/aridade/tipos com coluna, avaliação sobre o mundo.
//! - [`rules`]: a seção de jogo da cena ([`GameRules`], implementa `world::SceneGame`):
//!   gatilhos, spawns, checkpoints, objetivos, vitória/derrota, roteiros, máquinas de estados,
//!   interações, diálogos, inventários, música, regras simples e ações extras de controle;
//!   operações tipadas com inversa ([`GameOp`]) e validação.
//! - [`runtime`]: [`GameRuntime`], a extensão `jogo` do mundo, que roda tudo isso a cada passo,
//!   emite os eventos de jogo e guarda o estado no snapshot; [`JogoNoMundo`] é a API para a
//!   `api`, o editor e os scripts.
//! - [`analysis`]: análise estática da fase (objetivos bloqueados, ciclos, vitória/derrota
//!   inalcançáveis, referências quebradas).
//! - [`input`]: mapeamento de controles (ações nomeadas, ligações, remapeamento com aviso de
//!   conflito, extras por fase, escolhas do jogador salvas, entrada bruta → ações).
//!
//! Uso típico:
//!
//! ```no_run
//! use game::{GameRuntime, GameRules, JogoNoMundo};
//! use world::{Scene, World, WorldOptions};
//!
//! let cena: Scene<GameRules> = Scene::load(std::path::Path::new("cenas/fase1.scene.ron")).unwrap();
//! let mut opts = WorldOptions::default();
//! opts.extensoes.push(GameRuntime::boxed());
//! let mut mundo = World::from_scene(cena, opts).unwrap();
//! mundo.step();
//! println!("{:?}", mundo.objectives());
//! println!("{:?}", mundo.evaluate("time() > 0"));
//! ```

#![warn(missing_docs)]

pub mod analysis;
pub mod cond;
pub mod error;
pub mod input;
pub mod regiao;
pub mod rules;
pub mod runtime;

pub use analysis::{
    AnaliseFase, ContextoAnalise, Gravidade, Problema, analyze, analyze_scene, analyze_scene_in,
    analyze_with, analyze_world, eh_simulacao,
};
pub use cond::{CondError, Condition, EvalCtx, compile, evaluate};
pub use error::GameError;
pub use input::{
    ActionDef, ActionMap, Binding, ConflitoDeTecla, ErroControles, InputState, RawInput, TipoAcao,
    ValorAcao,
};
pub use rules::{
    AcaoRoteiro, Chave, Checkpoint, Dialogo, Effect, Elemento, Estado, Faixa, Filtro, Final,
    GameOp, GameRules, Gatilho, Interacao, ItemDef, Maquina, Modelo, MovimentoSimples, Musica,
    NoDialogo, Objetivo, Ondas, Opcao, Permanencia, Pilha, Regra, RegraMusica, RegrasRespawn,
    Roteiro, Saida, Spawn, TipoElemento, TipoInteracao, TipoSpawn, Transicao, Volume,
};
pub use rules::{
    Adversario, ArmaDef, CanalSom, CicloDia, Combatente, ConstrucaoDef, Corrida, ExplosaoDef,
    FaseChefe, InimigoDef, Loja, Medida, ModoArma, MunicaoDef, Necessidade, Oferta, ProjetilDef,
    Receita, RegrasPasso, SensorParticulas, SomDef, UsoItem,
};
pub use rules::{Coletavel, DefesaDef, EsquivaDef, EstadoDef, FolegoDef, TrocaCalor};
pub use rules::{CorpoDef, FicaCorpo, ModoSangue, SangueDef, VisaoArma};
pub use runtime::{
    CheckpointInfo, DialogView, FimDeFase, GameRuntime, InteractionOutcome, InteractionView,
    JogoNoMundo, NOME_EXTENSAO, ObjectiveStatus, OpcaoView, Outcome, StatusObjetivo, comando,
    comandos,
};
pub use runtime::{
    CombateView, CorredorView, CorridaView, LojaView, NecessidadeView, OfertaView, ReceitaView,
};

/// Pilha de itens de um inventário (nome do contrato).
pub type ItemStack = Pilha;
