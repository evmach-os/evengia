//! API da engine: o ponto único por onde editor, runtime, scripts C#, IA, MCP e ModBridge
//! falam com a simulação (docs/CONTRACTS.md §1 e §8).
//!
//! - [`Engine`]: núcleo em processo, sem rede. Abre projeto e cena, monta o `World<GameRules>`
//!   com o runtime de jogo e as extensões padrão, e expõe simulação (tocar, pausar, avançar,
//!   velocidade, voltar no tempo, eras), cena (operações com autor, desfazer/refazer refletidos
//!   no mundo vivo, histórico), entidades, câmeras, jogo, snapshots, replays, métricas, logs,
//!   eventos, memória compartilhada, captura de tela (por [`FrameCapture`] injetado) e o estado
//!   dos scripts. É a API que o editor e o MCP chamam em processo.
//! - [`EngineHandle`]: dono da engine com a thread de simulação em tempo real; `with`/`with_mut`
//!   síncronos e `call`/`call_mut` assíncronos.
//! - [`grpc`]: servidor tonic de todos os serviços de `proto/evengia/v1/engine.proto` em
//!   `127.0.0.1:47960` (só loopback), com `Events.Subscribe` em fluxo.
//! - [`shm`]: memória compartilhada das partículas (`<projeto>/.evengia/shm/particles.bin`).
//! - [`scripts`]: scripts do jogo no processo (tabela de funções, ponto fixo do passo), o estado deles e o
//!   host C# separado, para depuração.
//! - [`hibrido`]: raio, varredura, sobreposição, velocidade, impulso, teleporte, animação e encaixe
//!   de entidades com corpo rígido.
//! - [`headless`]: [`HeadlessPool`], N mundos em paralelo para treino.
//! - [`modbridge`]: adaptador nativo do ModBridge (Control API em `127.0.0.1:47910`).
//! - [`navegacao`]: extensão `nav` (caminhos, andar até/seguir, movimento, olhar) e a ação
//!   nomeada `andar_ate`.
//!
//! Determinismo: tudo que muda o mundo passa por `world::InputEvent` (inclusive as operações de
//! cena e os comandos `api.*` da extensão [`ext::ApiExtension`]) e é gravado no replay e no anel
//! de voltar no tempo; o passo é fixo; a rede nunca mexe no mundo fora do lock da engine.
//!
//! Uso típico (editor ou runtime):
//!
//! ```ignore
//! use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ServerConfig};
//! use world::{Author, SceneOp};
//!
//! let handle = EngineHandle::open(EngineConfig::new("meu_projeto", EngineMode::Editor))?;
//! let servidor = GrpcServer::start(handle.clone(), ServerConfig::from_env()?)?; // + host C#
//! handle.with_mut(|e| e.play());
//! handle.with_mut(|e| {
//!     e.apply_ops(vec![SceneOp::RemoverEntidade { id: "pedra".into() }], Author::Claude, true)
//! })?;
//! handle.with_mut(|e| e.undo())?;
//! let estado = handle.with(|e| e.state());
//! ```

#![warn(missing_docs)]

pub mod acoes;
pub mod chave;
pub mod condicoes;
pub mod config;
pub mod convert;
pub mod engine;
pub mod error;
pub mod events;
pub mod ext;
pub mod grpc;
mod grpc_jogo;
pub mod handle;
pub mod headless;
pub mod hibrido;
pub mod logs;
pub mod medidas;
pub mod modbridge;
pub mod navegacao;
pub mod ponte_jogo;
pub mod quadro;
pub mod saida;
pub mod scripts;
pub mod shm;
pub mod vigia;

/// Código gerado do `proto/evengia/v1/engine.proto` (mensagens, servidores e clientes tonic).
#[allow(missing_docs, clippy::all, clippy::pedantic)]
pub mod proto {
    tonic::include_proto!("evengia.v1");

    /// Descritor dos contratos (`FileDescriptorSet`), de onde saem os tipos de Lua e TypeScript.
    pub const DESCRITOR: &[u8] = tonic::include_file_descriptor_set!("evengia");
}

pub use chave::{Acesso, ChaveApi};
pub use condicoes::{AvaliadorQuadro, Resposta};
pub use config::{
    AudioTap, CaptureRequest, EngineConfig, EngineMode, ExtensionFactory, FrameCapture, Png,
    ScriptHostMode,
};
pub use engine::{
    API_VERSION, ActionInput, Andamento, ApplyResult, CameraView, Engine, EngineInfo, EntityView,
    FastForwardResult, FollowOptions, LookTarget, ModeloDeJogo, MoveOptions, ParticleBatch,
    PassoDesfeito, ProjetoCriado, ReplayInfo, ReplayOutcome, SimMetrics, SimState,
    SnapshotCapturado, SnapshotInfo, criar_projeto, modelos_de_jogo,
};
pub use error::{ApiError, ApiResult};
pub use events::{EngineEvent, EventHub, EventSubscription, SubscribeOptions};
pub use grpc::{GrpcServer, ServerConfig};
pub use handle::EngineHandle;
pub use headless::{HeadlessConfig, HeadlessPool};
pub use hibrido::{AcertoRaio, EstadoFisico, Olhar};
pub use logs::{LogBuffer, LogLayer, LogLevel, LogLine, init_tracing};
pub use modbridge::{ModBridgeConfig, ModBridgeServer};
pub use navegacao::{NavExtension, NavMetrics, NavSettings, PathPreview};
pub use ponte_jogo::PonteJogo;
pub use quadro::{Painel, QuadroJogo, RegiaoJogo, SituacaoJogo, VitrineEngine};
pub use scripts::{ScriptDiagnostic, ScriptStatus};
pub use shm::SharedMemoryInfo;
pub use world::exibicao::RelogioExibicao;
pub use world::quadro::{QuadroMundo, QuadroPar};
