//! Estado compartilhado entre a thread principal e a thread de áudio, só com atômicos
//! (nenhuma trava no caminho de tempo real).

use crate::dsp::ganho_para_db;
use crate::musica::EstadoMusica;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};

/// Quantas falas podem tocar ao mesmo tempo.
pub const MAX_FALAS: usize = 16;

/// Canal de mixagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Canal {
    /// Música e trilha dinâmica.
    Musica,
    /// Sons físicos (impactos, fogo, água, vento, passos).
    Efeitos,
    /// Vozes e falas do diálogo/roteiro.
    Vozes,
    /// Sons de interface.
    Interface,
}

impl Canal {
    /// Todos os canais, na ordem dos índices.
    pub const TODOS: [Canal; 4] = [
        Canal::Musica,
        Canal::Efeitos,
        Canal::Vozes,
        Canal::Interface,
    ];

    /// Índice estável (0..4).
    pub fn indice(self) -> usize {
        match self {
            Canal::Musica => 0,
            Canal::Efeitos => 1,
            Canal::Vozes => 2,
            Canal::Interface => 3,
        }
    }

    /// Nome para menus e logs.
    pub fn nome(self) -> &'static str {
        match self {
            Canal::Musica => "música",
            Canal::Efeitos => "efeitos",
            Canal::Vozes => "vozes",
            Canal::Interface => "interface",
        }
    }
}

/// Volumes do menu de opções (0..1), serializáveis para salvar as preferências do jogador.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Volumes {
    /// Volume geral.
    pub master: f32,
    /// Música.
    pub musica: f32,
    /// Efeitos físicos.
    pub efeitos: f32,
    /// Vozes.
    pub vozes: f32,
    /// Interface.
    pub interface: f32,
}

impl Default for Volumes {
    fn default() -> Self {
        Self {
            master: 1.0,
            musica: 0.8,
            efeitos: 1.0,
            vozes: 1.0,
            interface: 0.8,
        }
    }
}

impl Volumes {
    /// Volume de um canal.
    pub fn canal(&self, canal: Canal) -> f32 {
        match canal {
            Canal::Musica => self.musica,
            Canal::Efeitos => self.efeitos,
            Canal::Vozes => self.vozes,
            Canal::Interface => self.interface,
        }
    }
}

/// Nível medido de um barramento desde o último [`crate::AudioEngine::zerar_niveis`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Nivel {
    /// Pico absoluto (1,0 = 0 dBFS).
    pub pico: f32,
    /// Valor RMS (dos dois canais).
    pub rms: f32,
}

impl Nivel {
    /// Pico em dBFS.
    pub fn pico_db(&self) -> f32 {
        ganho_para_db(self.pico)
    }

    /// RMS em dBFS.
    pub fn rms_db(&self) -> f32 {
        ganho_para_db(self.rms)
    }
}

/// Medição da mixagem: níveis por canal (depois do volume), do master antes e depois da
/// dinâmica, e contadores de vozes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Niveis {
    /// Canal de música.
    pub musica: Nivel,
    /// Canal de efeitos.
    pub efeitos: Nivel,
    /// Canal de vozes.
    pub vozes: Nivel,
    /// Canal de interface.
    pub interface: Nivel,
    /// Soma dos canais antes do compressor/limitador.
    pub master_pre: Nivel,
    /// Saída final.
    pub master: Nivel,
    /// Maior redução de ganho da dinâmica do master, dB (≥ 0).
    pub reducao_db: f32,
    /// Quadros medidos.
    pub quadros: u64,
    /// Vozes de efeito tocando agora.
    pub vozes_ativas: u32,
    /// Fontes contínuas registradas (com ou sem voz).
    pub fontes_continuas: u32,
    /// Vozes roubadas por prioridade desde a criação do motor.
    pub vozes_roubadas: u64,
    /// Sons descartados por falta de voz ou de espaço desde a criação do motor.
    pub descartados: u64,
    /// Ganho atual do duck da música (1 = sem duck).
    pub duck: f32,
    /// Estados musicais soando agora e o ganho de crossfade de cada um (0..1, já com o volume
    /// do estado); entradas sem música vêm como `(Silencio, 0)`.
    pub decks_musica: [(EstadoMusica, f32); 4],
}

impl Niveis {
    /// Nível de um canal.
    pub fn canal(&self, canal: Canal) -> Nivel {
        match canal {
            Canal::Musica => self.musica,
            Canal::Efeitos => self.efeitos,
            Canal::Vozes => self.vozes,
            Canal::Interface => self.interface,
        }
    }
}

/// Barramentos medidos: 4 canais + master pré + master.
pub(crate) const N_MEDIDORES: usize = 6;
pub(crate) const MED_PRE: usize = 4;
pub(crate) const MED_MASTER: usize = 5;

#[derive(Default)]
pub(crate) struct Medidor {
    pub(crate) pico: AtomicU32,
    pub(crate) soma_q: AtomicU64,
}

/// Estado de uma fala.
pub(crate) const FALA_LIVRE: u8 = 0;
pub(crate) const FALA_ESPERANDO: u8 = 1;
pub(crate) const FALA_TOCANDO: u8 = 2;
pub(crate) const FALA_TERMINADA: u8 = 3;

#[derive(Default)]
pub(crate) struct SlotFala {
    /// Geração da fala que ocupa o slot (muda a cada `play_line`).
    pub(crate) geracao: AtomicU32,
    pub(crate) estado: AtomicU8,
    /// Posição de reprodução em quadros (negativa enquanto espera o início).
    pub(crate) posicao: AtomicI64,
    /// RMS do último bloco (bits de f32), para sincronia labial.
    pub(crate) amplitude: AtomicU32,
}

/// Estado compartilhado.
pub(crate) struct Compartilhado {
    volumes: [AtomicU32; 5],
    pub(crate) medidores: [Medidor; N_MEDIDORES],
    pub(crate) quadros_medidos: AtomicU64,
    pub(crate) ganho_min: AtomicU32,
    pub(crate) reset: AtomicU32,
    pub(crate) vozes_ativas: AtomicU32,
    pub(crate) fontes: AtomicU32,
    pub(crate) roubos: AtomicU64,
    pub(crate) descartes: AtomicU64,
    pub(crate) duck: AtomicU32,
    pub(crate) quadros_total: AtomicU64,
    pub(crate) falhou: AtomicBool,
    pub(crate) falas: [SlotFala; MAX_FALAS],
    pub(crate) decks_estado: [AtomicU8; 4],
    pub(crate) decks_ganho: [AtomicU32; 4],
}

fn f32_atomico(v: f32) -> AtomicU32 {
    AtomicU32::new(v.to_bits())
}

impl Compartilhado {
    pub(crate) fn novo(volumes: Volumes) -> Self {
        Self {
            volumes: [
                f32_atomico(volumes.musica.clamp(0.0, 1.0)),
                f32_atomico(volumes.efeitos.clamp(0.0, 1.0)),
                f32_atomico(volumes.vozes.clamp(0.0, 1.0)),
                f32_atomico(volumes.interface.clamp(0.0, 1.0)),
                f32_atomico(volumes.master.clamp(0.0, 1.0)),
            ],
            medidores: Default::default(),
            quadros_medidos: AtomicU64::new(0),
            ganho_min: f32_atomico(1.0),
            reset: AtomicU32::new(0),
            vozes_ativas: AtomicU32::new(0),
            fontes: AtomicU32::new(0),
            roubos: AtomicU64::new(0),
            descartes: AtomicU64::new(0),
            duck: f32_atomico(1.0),
            quadros_total: AtomicU64::new(0),
            falhou: AtomicBool::new(false),
            falas: Default::default(),
            decks_estado: Default::default(),
            decks_ganho: Default::default(),
        }
    }

    /// Volume do canal (índices 0..4) ou do master (índice 4).
    pub(crate) fn volume(&self, i: usize) -> f32 {
        f32::from_bits(self.volumes[i].load(Ordering::Relaxed))
    }

    pub(crate) fn definir_volume(&self, i: usize, v: f32) {
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.volumes[i].store(v.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn volumes(&self) -> Volumes {
        Volumes {
            musica: self.volume(0),
            efeitos: self.volume(1),
            vozes: self.volume(2),
            interface: self.volume(3),
            master: self.volume(4),
        }
    }

    pub(crate) fn niveis(&self) -> Niveis {
        let quadros = self.quadros_medidos.load(Ordering::Acquire);
        let n = (quadros * 2).max(1) as f64;
        let nivel = |i: usize| {
            let m = &self.medidores[i];
            Nivel {
                pico: f32::from_bits(m.pico.load(Ordering::Relaxed)),
                rms: (f64::from_bits(m.soma_q.load(Ordering::Relaxed)) / n).sqrt() as f32,
            }
        };
        Niveis {
            musica: nivel(0),
            efeitos: nivel(1),
            vozes: nivel(2),
            interface: nivel(3),
            master_pre: nivel(MED_PRE),
            master: nivel(MED_MASTER),
            reducao_db: -ganho_para_db(f32::from_bits(self.ganho_min.load(Ordering::Relaxed)))
                .min(0.0),
            quadros,
            vozes_ativas: self.vozes_ativas.load(Ordering::Relaxed),
            fontes_continuas: self.fontes.load(Ordering::Relaxed),
            vozes_roubadas: self.roubos.load(Ordering::Relaxed),
            descartados: self.descartes.load(Ordering::Relaxed),
            duck: f32::from_bits(self.duck.load(Ordering::Relaxed)),
            decks_musica: std::array::from_fn(|i| {
                (
                    EstadoMusica::de_indice(self.decks_estado[i].load(Ordering::Relaxed)),
                    f32::from_bits(self.decks_ganho[i].load(Ordering::Relaxed)),
                )
            }),
        }
    }

    pub(crate) fn zerar_niveis(&self) {
        self.reset.fetch_add(1, Ordering::AcqRel);
    }
}
