//! Motor de áudio: fila de comandos, backends de saída e API da thread principal.
//!
//! Três backends com a mesma mixagem ([`crate::mixer`]):
//!
//! - [`TipoBackend::Cpal`]: dispositivo de saída padrão do sistema, numa thread dedicada (o
//!   `Stream` do cpal nunca sai dela, então o motor é `Send`). Sem dispositivo, ou se ele
//!   falhar ao abrir, o motor registra o motivo e cai para o backend nulo — nunca entra em
//!   pânico.
//! - [`TipoBackend::Offline`]: nada toca; [`AudioEngine::renderizar`] produz N segundos de
//!   amostras (ou um WAV) de forma determinística. É o modo de treino, testes e headless.
//! - [`TipoBackend::Nulo`]: uma thread consome o áudio em tempo real e o descarta (o tempo
//!   anda, falas terminam), para rodar com janela mas sem placa de som.

use crate::buffer::{
    BufferCache, CacheCompartilhado, FormatoWav, SampleBuffer, salvar_wav, travar,
};
use crate::compartilhado::{Canal, Compartilhado, Niveis, Volumes};
use crate::dsp::db_para_ganho;
use crate::erro::AudioError;
use crate::espacial::{ConfigEspacial, Listener};
use crate::evento::{AudioEvent, FonteId};
use crate::master::ConfigMaster;
use crate::mixer::{Comando, ConfigNucleo, Enviador, MixerCore, SomNucleo};
use crate::musica::MusicDirector;
use crate::sintese::TipoBip;
use crate::som::PedidoSom;
use crate::voz::{DUCK_PADRAO_DB, VoicePlayer};
use crossbeam_channel::{Receiver, Sender, bounded};
use glam::Vec3;
use sim_core::DetRng;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Backend de saída pedido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TipoBackend {
    /// Dispositivo padrão do sistema (com queda para o nulo se não houver).
    #[default]
    Cpal,
    /// Renderização offline determinística, sob demanda.
    Offline,
    /// Consome e descarta o áudio em tempo real.
    Nulo,
}

/// Backend efetivamente em uso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendAtivo {
    /// Tocando num dispositivo real.
    Cpal {
        /// Nome do dispositivo.
        dispositivo: String,
        /// Taxa de amostragem, Hz.
        taxa: u32,
        /// Canais do dispositivo.
        canais: u16,
        /// Formato de amostra do dispositivo.
        formato: String,
    },
    /// Renderização offline.
    Offline {
        /// Taxa de amostragem, Hz.
        taxa: u32,
    },
    /// Saída descartada.
    Nulo {
        /// Por que não há dispositivo (ou "pedido explicitamente").
        motivo: String,
    },
}

/// Escuta da mistura final: recebe os lados esquerdo e direito de cada bloco tocado. Roda dentro do
/// retorno de chamada do dispositivo: não pode alocar, travar, escrever no log nem esperar.
pub type Escuta = Box<dyn FnMut(&[f32], &[f32]) + Send>;

/// Cria a [`Escuta`] a cada abertura do dispositivo, com a taxa de verdade dele, Hz. Dispositivo ou
/// taxa novos = escuta nova. Sem dispositivo (backend nulo) ou no offline, não é chamada.
#[derive(Clone)]
pub struct FabricaEscuta(Arc<dyn Fn(u32) -> Escuta + Send + Sync>);

impl FabricaEscuta {
    /// Fábrica a partir de uma função.
    pub fn nova(f: impl Fn(u32) -> Escuta + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
}

impl std::fmt::Debug for FabricaEscuta {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FabricaEscuta")
    }
}

/// Iguais só se forem a mesma fábrica.
impl PartialEq for FabricaEscuta {
    fn eq(&self, outra: &Self) -> bool {
        Arc::ptr_eq(&self.0, &outra.0)
    }
}

/// Configuração do motor de áudio.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigAudio {
    /// Backend desejado.
    pub backend: TipoBackend,
    /// Taxa de amostragem do offline e do nulo, Hz (o Cpal usa a do dispositivo).
    pub taxa: u32,
    /// Vozes simultâneas de efeitos (o resto entra por prioridade, roubando as mais fracas).
    pub max_vozes: usize,
    /// Semente das sínteses procedurais.
    pub semente: u64,
    /// Espacialização.
    pub espacial: ConfigEspacial,
    /// Dinâmica do master.
    pub master: ConfigMaster,
    /// Volumes iniciais.
    pub volumes: Volumes,
    /// Capacidade da fila de comandos (eventos pendentes antes de `FilaCheia`).
    pub capacidade_fila: usize,
    /// Quem escuta a mistura final tocada no dispositivo (`None` = ninguém).
    pub escuta: Option<FabricaEscuta>,
}

impl Default for ConfigAudio {
    fn default() -> Self {
        Self {
            backend: TipoBackend::Cpal,
            taxa: 48_000,
            max_vozes: 48,
            semente: 0x00E7_E461_A0D1_0000,
            espacial: ConfigEspacial::default(),
            master: ConfigMaster::default(),
            volumes: Volumes::default(),
            capacidade_fila: 8192,
            escuta: None,
        }
    }
}

impl ConfigAudio {
    /// Configuração offline com a taxa dada.
    pub fn offline(taxa: u32) -> Self {
        Self {
            backend: TipoBackend::Offline,
            taxa,
            ..Self::default()
        }
    }
}

/// Função de oclusão: (posição do ouvinte, posição da fonte) → 0 (livre) .. 1 (bloqueada).
pub type FuncaoOclusao = Box<dyn Fn(Vec3, Vec3) -> f32 + Send>;

/// Thread de saída (cpal ou nula).
struct ThreadSaida {
    parar: Sender<()>,
    handle: Option<JoinHandle<()>>,
}

impl ThreadSaida {
    fn encerrar(&mut self) {
        let _ = self.parar.try_send(());
        if let Some(h) = self.handle.take()
            && h.join().is_err()
        {
            tracing::error!("a thread de áudio terminou com pânico");
        }
    }
}

/// Motor de áudio: recebe eventos, controla música, falas e volumes, e produz a saída.
pub struct AudioEngine {
    backend: BackendAtivo,
    taxa: u32,
    env: Enviador,
    retorno: Receiver<Arc<SampleBuffer>>,
    comp: Arc<Compartilhado>,
    offline: Option<Box<MixerCore>>,
    saida: Option<ThreadSaida>,
    cache: CacheCompartilhado,
    musica: MusicDirector,
    vozes: VoicePlayer,
    rng: DetRng,
    ouvinte: Listener,
    oclusao: Option<FuncaoOclusao>,
    fontes: BTreeMap<FonteId, (Vec3, f32)>,
    /// Posição e oclusão dos sons em laço, pela chave.
    lacos: BTreeMap<u64, (Vec3, f32)>,
    sons_interface: BTreeMap<String, Arc<SampleBuffer>>,
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine")
            .field("backend", &self.backend)
            .field("taxa", &self.taxa)
            .finish()
    }
}

struct Partes {
    tx: Sender<Comando>,
    rx: Receiver<Comando>,
    ret_tx: Sender<Arc<SampleBuffer>>,
    ret_rx: Receiver<Arc<SampleBuffer>>,
    comp: Arc<Compartilhado>,
    nucleo: ConfigNucleo,
}

fn partes(cfg: &ConfigAudio) -> Partes {
    let (tx, rx) = bounded(cfg.capacidade_fila.max(64));
    let (ret_tx, ret_rx) = bounded(1024);
    Partes {
        tx,
        rx,
        ret_tx,
        ret_rx,
        comp: Arc::new(Compartilhado::novo(cfg.volumes)),
        nucleo: ConfigNucleo {
            max_vozes: cfg.max_vozes,
            espacial: cfg.espacial,
            master: cfg.master,
            duck_ganho: db_para_ganho(DUCK_PADRAO_DB),
        },
    }
}

/// Com esta variável de ambiente em `1`, nenhum programa da engine abre o dispositivo de som. Vale para os
/// processos filhos: um teste liga uma vez e nada soa na máquina de quem está trabalhando nela.
pub const ENV_SEM_SOM: &str = "EVENGIA_SEM_SOM";

fn sem_som() -> bool {
    std::env::var(ENV_SEM_SOM).is_ok_and(|v| !matches!(v.trim(), "" | "0"))
}

impl AudioEngine {
    /// Cria o motor com o backend pedido. Com `Cpal`, se não houver dispositivo ou ele falhar,
    /// registra o motivo (veja [`AudioEngine::backend`]) e usa o backend nulo. O mesmo com
    /// [`ENV_SEM_SOM`].
    pub fn novo(cfg: ConfigAudio) -> Self {
        match cfg.backend {
            TipoBackend::Offline => Self::offline(cfg),
            TipoBackend::Nulo => Self::com_nulo(cfg, "backend nulo pedido explicitamente".into()),
            TipoBackend::Cpal if sem_som() => {
                Self::com_nulo(cfg, format!("{ENV_SEM_SOM} está ligada"))
            }
            TipoBackend::Cpal => match Self::cpal(cfg.clone()) {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!("sem saída de áudio ({e}); usando o backend nulo");
                    Self::com_nulo(cfg, e.to_string())
                }
            },
        }
    }

    /// Motor offline (renderização determinística sob demanda).
    pub fn offline(cfg: ConfigAudio) -> Self {
        let taxa = cfg.taxa.clamp(8_000, 384_000);
        let p = partes(&cfg);
        let core = MixerCore::novo(taxa, p.nucleo, p.rx, p.ret_tx, p.comp.clone());
        Self::montar(
            &cfg,
            BackendAtivo::Offline { taxa },
            taxa,
            p.tx,
            p.ret_rx,
            p.comp,
            Some(core),
            None,
        )
    }

    /// Motor no dispositivo padrão, sem queda para o nulo (erro se não houver saída).
    pub fn cpal(cfg: ConfigAudio) -> Result<Self, AudioError> {
        let p = partes(&cfg);
        let (pronto_tx, pronto_rx) = bounded::<Result<(BackendAtivo, u32), AudioError>>(1);
        let (parar_tx, parar_rx) = bounded::<()>(1);
        let rx = p.rx.clone();
        let ret_tx = p.ret_tx.clone();
        let comp = p.comp.clone();
        let nucleo = p.nucleo;
        let escuta = cfg.escuta.clone();
        let handle = std::thread::Builder::new()
            .name("evengia-audio".into())
            .spawn(move || thread_cpal(nucleo, rx, ret_tx, comp, escuta, pronto_tx, parar_rx))
            .map_err(|e| {
                AudioError::Dispositivo(format!("não foi possível criar a thread: {e}"))
            })?;
        let mut saida = ThreadSaida {
            parar: parar_tx,
            handle: Some(handle),
        };
        match pronto_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok((backend, taxa))) => Ok(Self::montar(
                &cfg,
                backend,
                taxa,
                p.tx,
                p.ret_rx,
                p.comp,
                None,
                Some(saida),
            )),
            Ok(Err(e)) => {
                saida.encerrar();
                Err(e)
            }
            Err(_) => {
                // Não espera a thread presa: só pede para parar.
                let _ = saida.parar.try_send(());
                Err(AudioError::Dispositivo(
                    "o dispositivo não respondeu em 10 s".into(),
                ))
            }
        }
    }

    fn com_nulo(cfg: ConfigAudio, motivo: String) -> Self {
        let taxa = cfg.taxa.clamp(8_000, 384_000);
        let p = partes(&cfg);
        let core = MixerCore::novo(taxa, p.nucleo, p.rx, p.ret_tx, p.comp.clone());
        let (parar_tx, parar_rx) = bounded::<()>(1);
        let handle = std::thread::Builder::new()
            .name("evengia-audio-nulo".into())
            .spawn(move || thread_nula(core, taxa, parar_rx));
        let saida = match handle {
            Ok(h) => Some(ThreadSaida {
                parar: parar_tx,
                handle: Some(h),
            }),
            Err(e) => {
                tracing::error!("não foi possível criar a thread do backend nulo: {e}");
                None
            }
        };
        Self::montar(
            &cfg,
            BackendAtivo::Nulo { motivo },
            taxa,
            p.tx,
            p.ret_rx,
            p.comp,
            None,
            saida,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn montar(
        cfg: &ConfigAudio,
        backend: BackendAtivo,
        taxa: u32,
        tx: Sender<Comando>,
        retorno: Receiver<Arc<SampleBuffer>>,
        comp: Arc<Compartilhado>,
        offline: Option<Box<MixerCore>>,
        saida: Option<ThreadSaida>,
    ) -> Self {
        let env = Enviador::novo(tx);
        let cache: CacheCompartilhado = Arc::new(Mutex::new(BufferCache::new(taxa)));
        Self {
            backend,
            taxa,
            musica: MusicDirector::novo(env.clone(), cache.clone(), taxa),
            vozes: VoicePlayer::novo(env.clone(), comp.clone(), cache.clone(), taxa),
            env,
            retorno,
            comp,
            offline,
            saida,
            cache,
            rng: DetRng::new(cfg.semente),
            ouvinte: Listener::default(),
            oclusao: None,
            fontes: BTreeMap::new(),
            lacos: BTreeMap::new(),
            sons_interface: BTreeMap::new(),
        }
    }

    /// Backend em uso (com o motivo, se caiu para o nulo).
    pub fn backend(&self) -> &BackendAtivo {
        &self.backend
    }

    /// Taxa de amostragem de saída, Hz.
    pub fn taxa(&self) -> u32 {
        self.taxa
    }

    /// Se o dispositivo reportou erro depois de aberto (desconectado, por exemplo).
    pub fn dispositivo_falhou(&self) -> bool {
        self.comp.falhou.load(Ordering::Relaxed)
    }

    /// Tempo de áudio já produzido, s (relógio da linha do tempo do áudio).
    pub fn tempo_s(&self) -> f64 {
        self.comp.quadros_total.load(Ordering::Relaxed) as f64 / self.taxa as f64
    }

    /// Libera buffers devolvidos pela thread de áudio e esquece falas terminadas. Chamado
    /// automaticamente pelas outras operações; chame uma vez por quadro se ficar ocioso.
    pub fn manutencao(&mut self) {
        while self.retorno.try_recv().is_ok() {}
        self.vozes.manutencao();
    }

    /// Emite um evento sonoro.
    pub fn emitir(&mut self, evento: AudioEvent) -> Result<(), AudioError> {
        self.manutencao();
        match evento {
            AudioEvent::Interface { nome } => {
                let amostra = self.sons_interface.get(&nome).cloned();
                self.env.enviar(Comando::Interface {
                    amostra,
                    tipo: TipoBip::de_nome(&nome),
                    hash: hash_nome(&nome),
                    ganho: 1.0,
                })
            }
            evento => {
                let oclusao = match (&self.oclusao, evento.posicao()) {
                    (Some(f), Some(p)) => f(self.ouvinte.posicao, p).clamp(0.0, 1.0),
                    _ => 0.0,
                };
                self.acompanhar_fonte(&evento, oclusao);
                let semente = self.rng.next_u64();
                self.env.enviar(Comando::Fisico {
                    evento,
                    semente,
                    oclusao,
                })
            }
        }
    }

    /// Emite vários eventos; para no primeiro erro.
    pub fn emitir_varios(
        &mut self,
        eventos: impl IntoIterator<Item = AudioEvent>,
    ) -> Result<(), AudioError> {
        for e in eventos {
            self.emitir(e)?;
        }
        Ok(())
    }

    fn acompanhar_fonte(&mut self, evento: &AudioEvent, oclusao: f32) {
        let Some(id) = evento.fonte() else {
            return;
        };
        let termina = match evento {
            AudioEvent::FogoFim { .. } => true,
            AudioEvent::FogoIntensidade { intensidade, .. } => *intensidade <= 0.0,
            AudioEvent::AguaCorrente { vazao, .. } => *vazao <= 0.0,
            AudioEvent::Raspagem { intensidade, .. } => *intensidade <= 0.0,
            AudioEvent::Vento { velocidade, .. } => *velocidade <= 0.0,
            _ => false,
        };
        if termina {
            self.fontes.remove(&id);
        } else if let Some(p) = evento.posicao() {
            self.fontes.insert(id, (p, oclusao));
        }
    }

    /// Atualiza o ouvinte (posição e orientação). Com função de oclusão, recalcula a oclusão
    /// das fontes contínuas.
    pub fn definir_ouvinte(&mut self, ouvinte: Listener) -> Result<(), AudioError> {
        self.manutencao();
        self.ouvinte = ouvinte;
        self.env.enviar(Comando::Ouvinte(ouvinte))?;
        if let Some(f) = &self.oclusao {
            for (id, (p, atual)) in self.fontes.iter_mut() {
                let novo = f(ouvinte.posicao, *p).clamp(0.0, 1.0);
                if (novo - *atual).abs() > 0.02 {
                    *atual = novo;
                    self.env.enviar(Comando::Oclusao {
                        fonte: *id,
                        fator: novo,
                    })?;
                }
            }
            for (chave, (p, atual)) in self.lacos.iter_mut() {
                let novo = f(ouvinte.posicao, *p).clamp(0.0, 1.0);
                if (novo - *atual).abs() > 0.02 {
                    *atual = novo;
                    self.env.enviar(Comando::SomAtualizar {
                        chave: *chave,
                        pos: None,
                        oclusao: Some(novo),
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Ouvinte atual.
    pub fn ouvinte(&self) -> Listener {
        self.ouvinte
    }

    /// Define (ou remove) a função de oclusão, avaliada na thread principal ao emitir eventos
    /// e ao mover o ouvinte. Quem a fornece é a ligação com o mundo (raio contra a cena).
    pub fn definir_oclusao(&mut self, f: Option<FuncaoOclusao>) {
        self.oclusao = f;
    }

    /// Volume de um canal (0..1).
    pub fn volume(&self, canal: Canal) -> f32 {
        self.comp.volume(canal.indice())
    }

    /// Ajusta o volume de um canal (0..1), em tempo real (rampa de ~30 ms, sem estalo).
    pub fn definir_volume(&self, canal: Canal, volume: f32) {
        self.comp.definir_volume(canal.indice(), volume);
    }

    /// Volume geral (0..1).
    pub fn volume_master(&self) -> f32 {
        self.comp.volume(4)
    }

    /// Ajusta o volume geral (0..1).
    pub fn definir_volume_master(&self, volume: f32) {
        self.comp.definir_volume(4, volume);
    }

    /// Todos os volumes (para o menu de opções).
    pub fn volumes(&self) -> Volumes {
        self.comp.volumes()
    }

    /// Aplica todos os volumes de uma vez.
    pub fn aplicar_volumes(&self, v: &Volumes) {
        for c in Canal::TODOS {
            self.definir_volume(c, v.canal(c));
        }
        self.definir_volume_master(v.master);
    }

    /// Diretor de música.
    pub fn musica(&mut self) -> &mut MusicDirector {
        self.manutencao();
        &mut self.musica
    }

    /// Tocador de falas.
    pub fn vozes(&mut self) -> &mut VoicePlayer {
        self.manutencao();
        &mut self.vozes
    }

    /// Tocador de falas (só leitura: posição, estado, amplitude).
    pub fn vozes_ref(&self) -> &VoicePlayer {
        &self.vozes
    }

    fn oclusao_em(&self, pos: Option<Vec3>) -> f32 {
        match (&self.oclusao, pos) {
            (Some(f), Some(p)) => f(self.ouvinte.posicao, p).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// Toca um som por amostra. Sons de [`Canal::Interface`] tocados uma vez usam vozes próprias;
    /// os demais disputam as vozes de efeitos (a mais fraca é roubada). Um laço roubado ou longe
    /// demais volta a soar sozinho quando puder.
    ///
    /// Buffers fora da taxa de saída são reamostrados aqui a cada chamada: prefira os de
    /// [`AudioEngine::carregar`] ou gerados na taxa [`AudioEngine::taxa`].
    pub fn tocar_som(&mut self, p: PedidoSom) -> Result<(), AudioError> {
        self.manutencao();
        let valido = |v: f32| v.is_finite() && v >= 0.0;
        if !(valido(p.volume)
            && valido(p.entrada_s)
            && valido(p.saida_s)
            && valido(p.prioridade)
            && p.tom.is_finite()
            && p.tom > 0.0
            && p.posicao.is_none_or(|v| v.is_finite()))
        {
            return Err(AudioError::Parametro(format!(
                "som com número inválido (volume {}, tom {}, posição {:?})",
                p.volume, p.tom, p.posicao
            )));
        }
        let chave = p.chave.as_deref().map_or(0, chave_som);
        if p.repetir && chave == 0 {
            return Err(AudioError::Parametro(
                "som em laço sem chave não poderia ser parado".into(),
            ));
        }
        let oclusao = self.oclusao_em(p.posicao);
        let buffer = if p.buffer.taxa() == self.taxa {
            p.buffer
        } else {
            Arc::new(p.buffer.reamostrar(self.taxa, p.repetir))
        };
        let taxa = self.taxa as f32;
        self.env.enviar(Comando::SomTocar(SomNucleo {
            buffer,
            chave,
            pos: p.posicao,
            oclusao,
            ganho: p.volume.min(4.0),
            tom: p.tom,
            canal: p.canal,
            repetir: p.repetir,
            entrada: p.entrada_s * taxa,
            saida: p.saida_s * taxa,
            prioridade: p.prioridade,
        }))?;
        if p.repetir {
            match p.posicao {
                Some(pos) => self.lacos.insert(chave, (pos, oclusao)),
                None => self.lacos.remove(&chave),
            };
        }
        Ok(())
    }

    /// Para os sons da chave com fade de `fade_s` segundos (veja [`crate::FADE_PARADA_S`]).
    pub fn parar_som(&mut self, chave: &str, fade_s: f32) -> Result<(), AudioError> {
        let chave = chave_som(chave);
        self.lacos.remove(&chave);
        self.env.enviar(Comando::SomParar {
            chave,
            fade: (fade_s.max(0.003) * self.taxa as f32).min(60.0 * self.taxa as f32),
        })
    }

    /// Move os sons da chave que têm posição (motor de um veículo, por exemplo).
    pub fn mover_som(&mut self, chave: &str, pos: Vec3) -> Result<(), AudioError> {
        if !pos.is_finite() {
            return Err(AudioError::Parametro(format!("posição inválida: {pos}")));
        }
        let chave = chave_som(chave);
        let oclusao = self.oclusao_em(Some(pos));
        if let Some(l) = self.lacos.get_mut(&chave) {
            *l = (pos, oclusao);
        }
        self.env.enviar(Comando::SomAtualizar {
            chave,
            pos: Some(pos),
            oclusao: Some(oclusao),
        })
    }

    /// Carrega um arquivo WAV ou OGG Vorbis (pelo conteúdo) pelo cache, já na taxa de saída.
    pub fn carregar(&self, caminho: impl AsRef<Path>) -> Result<Arc<SampleBuffer>, AudioError> {
        travar(&self.cache).carregar(caminho)
    }

    /// Como [`AudioEngine::carregar`], para áudio que vai tocar em laço (a emenda entra na
    /// reamostragem).
    pub fn carregar_ciclico(
        &self,
        caminho: impl AsRef<Path>,
    ) -> Result<Arc<SampleBuffer>, AudioError> {
        travar(&self.cache).carregar_ciclico(caminho)
    }

    /// Nome antigo de [`AudioEngine::carregar`]; aceita os mesmos formatos (WAV e OGG Vorbis).
    pub fn carregar_wav(&self, caminho: impl AsRef<Path>) -> Result<Arc<SampleBuffer>, AudioError> {
        self.carregar(caminho)
    }

    /// Esquece os arquivos já decodificados (a próxima carga relê do disco).
    pub fn limpar_cache(&self) {
        travar(&self.cache).limpar();
    }

    /// Registra o som de interface `nome` a partir de um arquivo WAV ou OGG Vorbis.
    pub fn registrar_som_interface_arquivo(
        &mut self,
        nome: &str,
        caminho: impl AsRef<Path>,
    ) -> Result<(), AudioError> {
        let b = self.carregar_wav(caminho)?;
        self.sons_interface.insert(nome.to_owned(), b);
        Ok(())
    }

    /// Registra o som de interface `nome` a partir de um buffer.
    pub fn registrar_som_interface(&mut self, nome: &str, buffer: Arc<SampleBuffer>) {
        let b = travar(&self.cache).adaptar(buffer);
        self.sons_interface.insert(nome.to_owned(), b);
    }

    /// Para todos os efeitos (fade curto), fontes contínuas e o vento. Música e falas seguem.
    pub fn parar_efeitos(&mut self) -> Result<(), AudioError> {
        self.fontes.clear();
        self.lacos.clear();
        self.env.enviar(Comando::PararEfeitos)
    }

    /// Níveis medidos desde o último [`AudioEngine::zerar_niveis`].
    pub fn niveis(&self) -> Niveis {
        self.comp.niveis()
    }

    /// Recomeça a medição de níveis (vale a partir do próximo bloco processado).
    pub fn zerar_niveis(&self) {
        self.comp.zerar_niveis();
    }

    /// Renderiza `segundos` de áudio estéreo intercalado (só no backend offline).
    pub fn renderizar(&mut self, segundos: f32) -> Result<Vec<f32>, AudioError> {
        if !(segundos.is_finite() && segundos >= 0.0) {
            return Err(AudioError::Parametro(format!(
                "duração inválida: {segundos} s"
            )));
        }
        let quadros = (segundos as f64 * self.taxa as f64).round() as usize;
        let mut v = vec![0.0f32; quadros * 2];
        self.renderizar_em(&mut v)?;
        Ok(v)
    }

    /// Renderiza no buffer estéreo intercalado dado (tamanho par).
    pub fn renderizar_em(&mut self, saida: &mut [f32]) -> Result<(), AudioError> {
        let core = self.offline.as_mut().ok_or(AudioError::SoOffline)?;
        core.render_intercalado(saida);
        self.manutencao();
        Ok(())
    }

    /// Renderiza `segundos` e grava em WAV (float 32 bits); devolve as amostras.
    pub fn renderizar_wav(
        &mut self,
        caminho: impl AsRef<Path>,
        segundos: f32,
    ) -> Result<Vec<f32>, AudioError> {
        let v = self.renderizar(segundos)?;
        salvar_wav(caminho, self.taxa, 2, &v, FormatoWav::Float32)?;
        Ok(v)
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        if let Some(s) = &mut self.saida {
            s.encerrar();
        }
    }
}

/// Hash estável (FNV-1a) de um nome.
pub(crate) fn hash_nome(nome: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in nome.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Chave numérica de um som (nunca 0, que quer dizer "sem chave").
fn chave_som(chave: &str) -> u64 {
    hash_nome(chave).max(1)
}

/// Thread do backend nulo: consome em tempo real e descarta.
fn thread_nula(mut core: Box<MixerCore>, taxa: u32, parar: Receiver<()>) {
    let inicio = Instant::now();
    let mut produzidos: u64 = 0;
    loop {
        match parar.recv_timeout(Duration::from_millis(5)) {
            Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
        }
        let alvo = (inicio.elapsed().as_secs_f64() * taxa as f64) as u64;
        // Se ficou muito para trás (máquina suspensa), não tenta recuperar tudo.
        if alvo > produzidos + taxa as u64 {
            produzidos = alvo - taxa as u64 / 10;
        }
        while produzidos < alvo {
            let n = ((alvo - produzidos) as usize).min(crate::dsp::BLOCO);
            let _ = core.render_bloco(n);
            produzidos += n as u64;
        }
    }
}

/// Thread do backend cpal: abre o dispositivo, toca até receber o pedido de parada.
fn thread_cpal(
    nucleo: ConfigNucleo,
    rx: Receiver<Comando>,
    ret_tx: Sender<Arc<SampleBuffer>>,
    comp: Arc<Compartilhado>,
    escuta: Option<FabricaEscuta>,
    pronto: Sender<Result<(BackendAtivo, u32), AudioError>>,
    parar: Receiver<()>,
) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let abrir = || -> Result<(cpal::Stream, BackendAtivo, u32), AudioError> {
        let host = cpal::default_host();
        let dispositivo = host
            .default_output_device()
            .ok_or(AudioError::SemDispositivo)?;
        let nome = dispositivo.to_string();
        let suportada = dispositivo.default_output_config().map_err(|e| {
            AudioError::Dispositivo(format!("configuração padrão de \"{nome}\": {e}"))
        })?;
        let formato = suportada.sample_format();
        let config = suportada.config();
        let taxa = config.sample_rate;
        let canais = config.channels;
        let core = MixerCore::novo(taxa, nucleo, rx.clone(), ret_tx.clone(), comp.clone());
        let escuta = escuta.as_ref().map(|f| (f.0)(taxa));
        let comp_erro = comp.clone();
        let ao_erro = move |e: cpal::Error| {
            comp_erro.falhou.store(true, Ordering::Relaxed);
            tracing::error!("erro no fluxo de áudio: {e}");
        };
        use cpal::SampleFormat as F;
        let stream = match formato {
            F::F32 => construir::<f32>(&dispositivo, config, core, escuta, ao_erro),
            F::F64 => construir::<f64>(&dispositivo, config, core, escuta, ao_erro),
            F::I16 => construir::<i16>(&dispositivo, config, core, escuta, ao_erro),
            F::U16 => construir::<u16>(&dispositivo, config, core, escuta, ao_erro),
            F::I32 => construir::<i32>(&dispositivo, config, core, escuta, ao_erro),
            F::U32 => construir::<u32>(&dispositivo, config, core, escuta, ao_erro),
            F::I24 => construir::<cpal::I24>(&dispositivo, config, core, escuta, ao_erro),
            F::U24 => construir::<cpal::U24>(&dispositivo, config, core, escuta, ao_erro),
            F::I8 => construir::<i8>(&dispositivo, config, core, escuta, ao_erro),
            F::U8 => construir::<u8>(&dispositivo, config, core, escuta, ao_erro),
            outro => {
                return Err(AudioError::Dispositivo(format!(
                    "formato de amostra {outro:?} do dispositivo \"{nome}\" não suportado"
                )));
            }
        }
        .map_err(|e| AudioError::Dispositivo(format!("abrir fluxo em \"{nome}\": {e}")))?;
        stream
            .play()
            .map_err(|e| AudioError::Dispositivo(format!("iniciar fluxo em \"{nome}\": {e}")))?;
        Ok((
            stream,
            BackendAtivo::Cpal {
                dispositivo: nome,
                taxa,
                canais,
                formato: format!("{formato:?}"),
            },
            taxa,
        ))
    };

    match abrir() {
        Ok((stream, backend, taxa)) => {
            if pronto.send(Ok((backend, taxa))).is_err() {
                return;
            }
            // Fica com o fluxo vivo até o motor pedir para parar (ou ser descartado).
            let _ = parar.recv();
            drop(stream);
        }
        Err(e) => {
            let _ = pronto.send(Err(e));
        }
    }
}

/// Monta o fluxo de saída para o tipo de amostra `T` do dispositivo.
fn construir<T>(
    dispositivo: &cpal::Device,
    config: cpal::StreamConfig,
    mut core: Box<MixerCore>,
    mut escuta: Option<Escuta>,
    ao_erro: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    use cpal::traits::DeviceTrait;
    let canais = config.channels.max(1) as usize;
    dispositivo.build_output_stream::<T, _, _>(
        config,
        move |dados: &mut [T], _info: &cpal::OutputCallbackInfo| {
            preencher(dados, canais, &mut core, escuta.as_mut());
        },
        ao_erro,
        None,
    )
}

/// Enche o buffer do dispositivo com a mistura e mostra cada bloco à escuta.
fn preencher<T>(
    dados: &mut [T],
    canais: usize,
    core: &mut MixerCore,
    mut escuta: Option<&mut Escuta>,
) where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let quadros = dados.len() / canais;
    let mut feito = 0;
    while feito < quadros {
        let n = (quadros - feito).min(crate::dsp::BLOCO);
        let (l, r) = core.render_bloco(n);
        if let Some(e) = &mut escuta {
            e(l, r);
        }
        for i in 0..n {
            let base = (feito + i) * canais;
            if canais == 1 {
                dados[base] = T::from_sample(0.5 * (l[i] + r[i]));
            } else {
                dados[base] = T::from_sample(l[i]);
                dados[base + 1] = T::from_sample(r[i]);
                for c in 2..canais {
                    dados[base + c] = T::from_sample(0.0f32);
                }
            }
        }
        feito += n;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn motor() -> AudioEngine {
        AudioEngine::novo(ConfigAudio::offline(48_000))
    }

    fn buffer(taxa: u32) -> Arc<SampleBuffer> {
        let d = (0..taxa / 10).map(|i| (i as f32 * 0.1).sin() * 0.3);
        Arc::new(SampleBuffer::mono(taxa, d.collect()).expect("buffer"))
    }

    /// Toca um som conhecido e devolve o que iria para o dispositivo, com 2 canais.
    fn tocar(escuta: Option<&mut Escuta>) -> Vec<f32> {
        let mut m = motor();
        m.tocar_som(PedidoSom::novo(buffer(48_000))).expect("som");
        let mut core = m.offline.take().expect("offline");
        // não é múltiplo do bloco, como acontece com o dispositivo
        let mut dados = vec![0.0f32; 2 * (3 * crate::dsp::BLOCO + 17)];
        preencher(&mut dados, 2, &mut core, escuta);
        dados
    }

    #[test]
    fn escuta_recebe_a_mesma_mistura_que_toca() {
        let ouvido = Arc::new(Mutex::new(Vec::new()));
        let copia = ouvido.clone();
        let mut escuta: Escuta = Box::new(move |l, r| {
            let mut v = copia.lock().expect("trava");
            for (l, r) in l.iter().zip(r) {
                v.extend([*l, *r]);
            }
        });
        let tocado = tocar(Some(&mut escuta));
        assert!(tocado.iter().any(|a| *a != 0.0), "o som precisa aparecer");
        assert_eq!(*ouvido.lock().expect("trava"), tocado);
        // e escutar não muda o que toca
        assert_eq!(tocar(None), tocado);
    }

    #[test]
    fn sem_dispositivo_a_escuta_nao_e_criada() {
        let criadas = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let c = criadas.clone();
        let cfg = ConfigAudio {
            backend: TipoBackend::Nulo,
            escuta: Some(FabricaEscuta::nova(move |_| {
                c.fetch_add(1, Ordering::Relaxed);
                Box::new(|_, _| {})
            })),
            ..ConfigAudio::default()
        };
        drop(AudioEngine::novo(cfg));
        assert_eq!(criadas.load(Ordering::Relaxed), 0);
        assert_eq!(ConfigAudio::default().escuta, None);
    }

    #[test]
    fn laco_sem_chave_e_numero_invalido_sao_recusados() {
        let mut m = motor();
        let mut p = PedidoSom::novo(buffer(48_000));
        p.repetir = true;
        assert!(matches!(m.tocar_som(p), Err(AudioError::Parametro(_))));
        let mut p = PedidoSom::novo(buffer(48_000));
        p.tom = f32::NAN;
        assert!(matches!(m.tocar_som(p), Err(AudioError::Parametro(_))));
    }

    #[test]
    fn canal_do_pedido_e_respeitado() {
        for canal in [Canal::Efeitos, Canal::Interface, Canal::Vozes] {
            let mut m = motor();
            let mut p = PedidoSom::novo(buffer(22_050));
            p.canal = canal;
            m.tocar_som(p).expect("tocar");
            m.renderizar(0.1).expect("offline");
            let n = m.niveis();
            for c in Canal::TODOS {
                assert_eq!(n.canal(c).pico > 0.05, c == canal, "{canal:?} em {c:?}");
            }
        }
    }

    #[test]
    fn oclusao_acompanha_o_laco() {
        let mut m = motor();
        m.definir_oclusao(Some(Box::new(|_, p| if p.x > 5.0 { 1.0 } else { 0.0 })));
        let mut p = PedidoSom::novo(buffer(48_000));
        p.repetir = true;
        p.chave = Some("motor".into());
        p.posicao = Some(Vec3::X);
        m.tocar_som(p).expect("tocar");
        let chave = chave_som("motor");
        assert_eq!(m.lacos[&chave].1, 0.0);
        m.mover_som("motor", Vec3::X * 6.0).expect("mover");
        assert_eq!(m.lacos[&chave].1, 1.0);
        m.parar_som("motor", 0.05).expect("parar");
        assert!(m.lacos.is_empty());
        m.renderizar(0.2).expect("offline");
        assert_eq!(m.niveis().vozes_ativas, 0);
    }
}
