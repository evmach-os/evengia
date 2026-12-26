//! Áudio do jogo: liga o [`audio::SomDoQuadro`] (sons do mundo, falas, passos e música a partir
//! dos eventos de cada passo) ao quadro publicado, com ouvinte na câmera, volumes por canal e, com
//! `--audio-offline`, a mixagem quadro a quadro gravada em WAV.

use crate::dados::Fixos;
use crate::observador::Lote;
use audio::{
    AudioEngine, BackendAtivo, ConfigAudio, ConfigSomDoQuadro, EntradaSom, FabricaEscuta,
    FormatoWav, Listener, MaterialSonoro, SomDoQuadro, Volumes,
};
use crossbeam_channel::Receiver;
use glam::Vec3;
use runtime::escuta::{CANAIS, Escuta, Gravador, Leitor};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use world::{QuadroMundo, WorldEvent};

/// Eventos guardados à espera do quadro do passo deles.
const PENDENTES_MAX: usize = 4096;

/// Mistura final para a `api`.
struct Ouvinte(Leitor);

impl api::AudioTap for Ouvinte {
    fn read(&mut self, out: &mut Vec<f32>) -> (u32, u16) {
        // só é entregue depois de um dispositivo abrir
        self.0.ler(out).unwrap_or((0, CANAIS))
    }
}

/// Renderização offline em andamento.
#[derive(Debug)]
struct Offline {
    caminho: PathBuf,
    amostras: Vec<f32>,
    resto: f64,
    grava: Gravador,
}

/// Resumo do áudio ao terminar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RelatorioAudio {
    /// WAV gravado (offline).
    pub arquivo: Option<PathBuf>,
    /// Duração, s.
    pub duracao_s: f64,
    /// Pico absoluto (1,0 = 0 dBFS).
    pub pico: f32,
    /// RMS.
    pub rms: f32,
    /// Picos por canal (música, efeitos, vozes, interface) medidos pelo mixer.
    pub picos_canais: [f32; 4],
    /// Eventos sonoros emitidos.
    pub eventos: u64,
    /// Falas tocadas.
    pub falas: u64,
    /// Trocas de música.
    pub trocas_musica: u64,
}

/// Áudio do runtime.
#[derive(Debug)]
pub struct Som {
    jogo: SomDoQuadro,
    offline: Option<Offline>,
    escuta: Escuta,
    revisao_materiais: Option<u64>,
    rx: Receiver<Lote>,
    pendentes: VecDeque<WorldEvent>,
    ultimo_passo: u64,
    pico_canais: [f32; 4],
}

impl Som {
    /// Abre o áudio do projeto em `raiz`: offline (WAV em `offline`) ou o dispositivo padrão (com
    /// queda para o nulo).
    pub fn novo(
        offline: Option<PathBuf>,
        volumes: Volumes,
        rx: Receiver<Lote>,
        raiz: &Path,
    ) -> Self {
        let escuta = Escuta::nova();
        let porta = escuta.porta();
        let cfg = ConfigAudio {
            volumes,
            escuta: Some(FabricaEscuta::nova(move |taxa| {
                let mut g = porta.abrir(taxa);
                Box::new(move |esquerdo, direito| g.gravar(esquerdo, direito))
            })),
            ..match &offline {
                Some(_) => ConfigAudio::offline(48_000),
                None => ConfigAudio::default(),
            }
        };
        let motor = AudioEngine::novo(cfg);
        tracing::info!("áudio: {:?}", motor.backend());
        // no offline não há dispositivo para abrir a escuta
        let grava = offline
            .is_some()
            .then(|| escuta.porta().abrir(motor.taxa()));
        Self {
            escuta,
            jogo: SomDoQuadro::novo(motor, raiz, ConfigSomDoQuadro::default()),
            offline: grava.zip(offline).map(|(grava, caminho)| Offline {
                caminho,
                amostras: Vec::new(),
                resto: 0.0,
                grava,
            }),
            revisao_materiais: None,
            rx,
            pendentes: VecDeque::new(),
            ultimo_passo: 0,
            pico_canais: [0.0; 4],
        }
    }

    /// Sons de passo da cena, e carrega os arquivos que ela cita.
    pub fn usar_regras(&mut self, f: &Fixos) {
        self.jogo.definir_passos(f.passos.iter().cloned());
        let n = self.jogo.preparar(f.sons.iter().map(String::as_str));
        if n < f.sons.len() {
            tracing::warn!("{} som(ns) da cena não carregaram", f.sons.len() - n);
        }
    }

    /// Mudança na escuta da mistura final: passou a haver som para ouvir (`Some(Some(..))`) ou
    /// deixou de haver (`Some(None)`).
    pub fn escuta_mudou(&mut self) -> Option<Option<Box<dyn api::AudioTap>>> {
        let motor = self.jogo.motor();
        let tocando =
            !matches!(motor.backend(), BackendAtivo::Nulo { .. }) && !motor.dispositivo_falhou();
        self.escuta
            .mudou(tocando)
            .map(|l| l.map(|l| Box::new(Ouvinte(l)) as _))
    }

    /// Volumes atuais.
    pub fn volumes(&self) -> Volumes {
        self.jogo.motor().volumes()
    }

    /// Ajusta o volume de um canal.
    pub fn definir_volume(&mut self, canal: audio::Canal, v: f32) {
        self.jogo.motor().definir_volume(canal, v.clamp(0.0, 1.0));
    }

    /// Troca a música para o estado (nome do jogo); `transicao_s` > 0 força o crossfade.
    pub fn musica(&mut self, estado: &str, transicao_s: Option<f32>) {
        self.jogo.musica(estado, transicao_s);
    }

    /// Para todas as falas.
    pub fn parar_falas(&mut self) {
        self.jogo.parar_falas();
    }

    /// Amplitude atual da fala da entidade (0..1), para a boca do retrato.
    pub fn amplitude_fala(&self, quem: &str) -> f32 {
        self.jogo.amplitude_fala(quem)
    }

    /// A fala da entidade está tocando.
    pub fn falando(&self, quem: &str) -> bool {
        self.jogo.falando(quem)
    }

    /// Pausa os sons do mundo e as falas.
    pub fn pausar(&mut self) {
        self.jogo.pausar();
    }

    /// Retoma no tempo de jogo dado.
    pub fn retomar(&mut self, agora_sim: f64) {
        self.jogo.retomar(agora_sim);
    }

    /// Recomeça os sons do mundo (troca de cena, save carregado).
    pub fn reiniciar_mundo(&mut self) {
        while self.rx.try_recv().is_ok() {}
        self.pendentes.clear();
        self.ultimo_passo = 0;
        self.revisao_materiais = None;
        self.jogo.reiniciar();
    }

    /// Som de interface pelo nome (`clique`, `confirmar`, `cancelar`, `erro`...).
    pub fn interface(&mut self, nome: &str) {
        self.jogo.interface(nome);
    }

    /// Os sons do mundo até o passo do quadro.
    pub fn ouvir(&mut self, q: &QuadroMundo, ouvinte: Listener, vento: f32) {
        if self.revisao_materiais.replace(q.materiais.revisao) != Some(q.materiais.revisao) {
            self.jogo
                .definir_materiais(q.materiais.defs().iter().map(MaterialSonoro::from));
        }
        if q.passo < self.ultimo_passo {
            // voltou no tempo: o que estava guardado é do futuro
            self.pendentes.clear();
        }
        self.ultimo_passo = q.passo;
        while let Ok(lote) = self.rx.try_recv() {
            self.pendentes.extend(lote);
        }
        while self.pendentes.len() > PENDENTES_MAX {
            self.pendentes.pop_front();
        }
        let ate = self
            .pendentes
            .iter()
            .take_while(|e| e.passo <= q.passo)
            .count();
        let eventos: Vec<WorldEvent> = self.pendentes.drain(..ate).collect();
        let posicao = |id: &str| -> Option<Vec3> { q.posicao(id) };
        self.jogo.quadro(&EntradaSom {
            passo: q.passo,
            tempo_s: q.tempo_s,
            eventos: &eventos,
            ouvinte,
            vento: Some(vento),
            posicao_de: Some(&posicao),
        });
    }

    /// Mixagem do quadro (offline) ou manutenção do dispositivo, e os níveis.
    pub fn mixar(&mut self, dt: f64) {
        if let Some(off) = &mut self.offline {
            let taxa = self.jogo.motor().taxa() as f64;
            let devido = dt.clamp(0.0, 0.5) * taxa + off.resto;
            let n = devido.floor() as usize;
            off.resto = devido - n as f64;
            if n > 0 {
                let ini = off.amostras.len();
                off.amostras.resize(ini + n * 2, 0.0);
                if let Err(e) = self
                    .jogo
                    .motor_mut()
                    .renderizar_em(&mut off.amostras[ini..])
                {
                    tracing::warn!("áudio offline: {e}");
                }
                off.grava.gravar_intercalado(&off.amostras[ini..]);
            }
        } else {
            self.jogo.motor_mut().manutencao();
        }
        let n = self.niveis();
        for (pico, nv) in
            self.pico_canais
                .iter_mut()
                .zip([n.musica, n.efeitos, n.vozes, n.interface])
        {
            *pico = pico.max(nv.pico);
        }
    }

    /// Níveis do mixer (painel de desempenho).
    pub fn niveis(&self) -> audio::Niveis {
        self.jogo.motor().niveis()
    }

    /// Termina: grava o WAV (offline) e devolve o resumo.
    pub fn finalizar(&mut self) -> RelatorioAudio {
        let c = self.jogo.contagem();
        let mut r = RelatorioAudio {
            picos_canais: self.pico_canais,
            eventos: c.sons,
            falas: c.falas,
            trocas_musica: c.trocas_musica,
            ..RelatorioAudio::default()
        };
        let Some(off) = self.offline.take() else {
            return r;
        };
        let taxa = self.jogo.motor().taxa();
        r.duracao_s = (off.amostras.len() / 2) as f64 / taxa as f64;
        r.pico = off.amostras.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        let soma: f64 = off.amostras.iter().map(|s| f64::from(*s).powi(2)).sum();
        r.rms = (soma / off.amostras.len().max(1) as f64).sqrt() as f32;
        match audio::salvar_wav(&off.caminho, taxa, 2, &off.amostras, FormatoWav::Float32) {
            Ok(()) => {
                tracing::info!(
                    "áudio offline gravado em {} ({:.1} s, pico {:.3}, RMS {:.4})",
                    off.caminho.display(),
                    r.duracao_s,
                    r.pico,
                    r.rms
                );
                r.arquivo = Some(off.caminho);
            }
            Err(e) => tracing::error!("não foi possível gravar {}: {e}", off.caminho.display()),
        }
        r
    }
}
