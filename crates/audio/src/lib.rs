//! Áudio: sons de eventos físicos, música dinâmica, vozes e mixagem por canais.
//!
//! O áudio só lê estado: [`SomDoQuadro`] (ou quem o alimenta) traduz o que acontece no mundo em
//! [`AudioEvent`] (há conversão pronta a partir de [`sim_core::SimEvent`] em [`de_sim_event`] e
//! [`ConversorEventos`]) e informa o [`Listener`]. Nenhuma lógica de jogo ou simulação mora
//! aqui.
//!
//! Peças:
//!
//! - **Sons físicos** sintetizados na hora, de forma determinística pela semente: impactos por
//!   síntese modal (por categoria de material, intensidade pelo impulso), quebras, fogo,
//!   água (respingos e correnteza), vento e passos.
//! - **Mixer** com canais [`Canal`] (música, efeitos, vozes, interface) + master, volumes em
//!   tempo real, espacialização (distância, pan, oclusão), limite de vozes com prioridade e
//!   roubo, compressor suave e limitador que nunca deixam a saída passar de 0 dBFS.
//! - **Música** dinâmica por regras em RON ([`MusicRules`], [`MusicDirector`]): estados
//!   (exploração, perigo, combate, vitória, derrota) com crossfade de potência constante e
//!   entrada opcional no próximo compasso.
//! - **Falas** ([`VoicePlayer`]) com posição de reprodução consultável para a linha do tempo e
//!   a sincronia labial, e duck automático da música.
//! - **Amostras** WAV e OGG Vorbis, reconhecidas pelo conteúdo, tocadas com posição, volume, tom,
//!   canal, laço e parada por chave ([`PedidoSom`]); sons e trilhas prontos sem arquivo em
//!   [`receitas`].
//! - **Eventos do mundo** ([`SomDoQuadro`]): traduz os `WorldEvent` já copiados de cada passo, sem
//!   abrir nem travar o mundo.
//! - **Saídas** ([`AudioEngine`]): dispositivo real (cpal), offline determinístico (treino,
//!   testes, headless) e nulo; a mesma mixagem nos três.
//!
//! ```ignore
//! use audio::{AudioEngine, AudioEvent, CategoriaMaterial, ConfigAudio, Listener};
//! use glam::Vec3;
//!
//! let mut motor = AudioEngine::novo(ConfigAudio::offline(48_000));
//! motor.definir_ouvinte(Listener::default())?;
//! motor.emitir(AudioEvent::Impacto {
//!     pos: Vec3::new(2.0, 0.0, -3.0),
//!     impulso: 1.5,
//!     categoria: CategoriaMaterial::Metal,
//! })?;
//! let amostras = motor.renderizar(2.0)?;
//! assert!(amostras.iter().all(|s| s.abs() <= 1.0));
//! # Ok::<(), audio::AudioError>(())
//! ```

#![warn(missing_docs)]

pub mod analise;
mod buffer;
mod compartilhado;
mod decodificar;
pub mod dsp;
mod engine;
mod erro;
mod espacial;
mod evento;
mod master;
mod mixer;
mod musica;
pub mod partitura;
mod quadro;
pub mod receitas;
mod sintese;
mod som;
mod voz;

pub use buffer::{BufferCache, FormatoWav, SampleBuffer, reamostrar, salvar_wav};
pub use compartilhado::{Canal, MAX_FALAS, Niveis, Nivel, Volumes};
pub use engine::{
    AudioEngine, BackendAtivo, ConfigAudio, ENV_SEM_SOM, Escuta, FabricaEscuta, FuncaoOclusao,
    TipoBackend,
};
pub use erro::AudioError;
pub use espacial::{ConfigEspacial, Espacializacao, Listener};
pub use evento::{
    AudioEvent, CategoriaMaterial, ConversorEventos, FonteId, OrigemVento, de_sim_event,
};
pub use master::ConfigMaster;
pub use musica::{
    CamadaDef, EstadoDef, EstadoMusica, FaixaDef, MusicDirector, MusicRules, Transicao,
    VERSAO_REGRAS_MUSICA,
};
pub use quadro::{
    ConfigSomDoQuadro, ContagemSom, EntradaSom, MaterialSonoro, SomDePasso, SomDoQuadro,
};
pub use som::{FADE_PARADA_S, PedidoSom};
pub use voz::{DUCK_PADRAO_DB, EstadoFala, FonteFala, VoicePlayer};
