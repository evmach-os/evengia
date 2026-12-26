//! Vozes e falas: reprodução sincronizável com a linha do tempo do roteiro.
//!
//! Cada fala tem um id (texto). A posição de reprodução (`position_s`) é publicada pela thread
//! de áudio a cada bloco (≤ 2,7 ms a 48 kHz, ou o tamanho do buffer do dispositivo) e serve
//! para a linha do tempo do roteiro e para a sincronia labial (`amplitude`). Enquanto alguma
//! fala soa, a música é abaixada automaticamente (duck).

use crate::buffer::{CacheCompartilhado, SampleBuffer, travar};
use crate::compartilhado::{
    Compartilhado, FALA_ESPERANDO, FALA_LIVRE, FALA_TERMINADA, FALA_TOCANDO, MAX_FALAS,
};
use crate::dsp::db_para_ganho;
use crate::erro::AudioError;
use crate::mixer::{Comando, Enviador};
use glam::Vec3;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

/// De onde vem o áudio de uma fala.
#[derive(Clone, Debug)]
pub enum FonteFala {
    /// Arquivo WAV ou OGG Vorbis (carregado pelo cache e reamostrado para a taxa de saída).
    Arquivo(PathBuf),
    /// Buffer já em memória (reamostrado se a taxa for diferente da saída).
    Buffer(Arc<SampleBuffer>),
}

impl From<PathBuf> for FonteFala {
    fn from(p: PathBuf) -> Self {
        FonteFala::Arquivo(p)
    }
}

impl From<&Path> for FonteFala {
    fn from(p: &Path) -> Self {
        FonteFala::Arquivo(p.to_path_buf())
    }
}

impl From<&str> for FonteFala {
    fn from(p: &str) -> Self {
        FonteFala::Arquivo(PathBuf::from(p))
    }
}

impl From<Arc<SampleBuffer>> for FonteFala {
    fn from(b: Arc<SampleBuffer>) -> Self {
        FonteFala::Buffer(b)
    }
}

impl From<SampleBuffer> for FonteFala {
    fn from(b: SampleBuffer) -> Self {
        FonteFala::Buffer(Arc::new(b))
    }
}

/// Estado de uma fala.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EstadoFala {
    /// Pedida, aguardando a thread de áudio ou o atraso inicial.
    Esperando,
    /// Tocando.
    Tocando,
    /// Terminou ou foi parada (ou o id é desconhecido).
    Terminada,
}

#[derive(Debug)]
struct Linha {
    slot: usize,
    geracao: u32,
    inicio_s: f32,
    duracao_s: f32,
    /// Mantém o buffer vivo na thread principal enquanto a fala existe.
    _buffer: Arc<SampleBuffer>,
}

/// Tocador de falas.
pub struct VoicePlayer {
    env: Enviador,
    comp: Arc<Compartilhado>,
    cache: CacheCompartilhado,
    taxa: u32,
    linhas: BTreeMap<String, Linha>,
    proxima_geracao: u32,
    duck_db: f32,
}

impl std::fmt::Debug for VoicePlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoicePlayer")
            .field("linhas", &self.linhas.keys().collect::<Vec<_>>())
            .field("duck_db", &self.duck_db)
            .finish()
    }
}

/// Duck padrão da música durante falas, dB.
pub const DUCK_PADRAO_DB: f32 = -10.0;

impl VoicePlayer {
    pub(crate) fn novo(
        env: Enviador,
        comp: Arc<Compartilhado>,
        cache: CacheCompartilhado,
        taxa: u32,
    ) -> Self {
        Self {
            env,
            comp,
            cache,
            taxa,
            linhas: BTreeMap::new(),
            proxima_geracao: 1,
            duck_db: DUCK_PADRAO_DB,
        }
    }

    fn preparar(&self, fonte: FonteFala) -> Result<Arc<SampleBuffer>, AudioError> {
        let mut cache = travar(&self.cache);
        Ok(match fonte {
            FonteFala::Arquivo(p) => cache.carregar(p)?,
            FonteFala::Buffer(b) => cache.adaptar(b),
        })
    }

    /// Toca uma fala não espacial (centralizada).
    ///
    /// `inicio_s` é a posição dentro da fala onde a reprodução começa: 0 toca do começo; um
    /// valor positivo pula o trecho (para ressincronizar quando a linha do tempo já passou do
    /// início da fala); um valor negativo atrasa o início em `-inicio_s` segundos. Um id que já
    /// está tocando é substituído.
    pub fn play_line(
        &mut self,
        id: &str,
        fonte: impl Into<FonteFala>,
        inicio_s: f32,
    ) -> Result<(), AudioError> {
        self.tocar(id, fonte.into(), inicio_s, None, 1.0)
    }

    /// Toca uma fala espacializada na posição `pos` (personagem falando no mundo).
    pub fn play_line_em(
        &mut self,
        id: &str,
        fonte: impl Into<FonteFala>,
        inicio_s: f32,
        pos: Vec3,
    ) -> Result<(), AudioError> {
        self.tocar(id, fonte.into(), inicio_s, Some(pos), 1.0)
    }

    /// Toca uma fala com ganho próprio (0..4) e posição opcional.
    pub fn play_line_com(
        &mut self,
        id: &str,
        fonte: impl Into<FonteFala>,
        inicio_s: f32,
        pos: Option<Vec3>,
        ganho: f32,
    ) -> Result<(), AudioError> {
        self.tocar(id, fonte.into(), inicio_s, pos, ganho)
    }

    fn tocar(
        &mut self,
        id: &str,
        fonte: FonteFala,
        inicio_s: f32,
        pos: Option<Vec3>,
        ganho: f32,
    ) -> Result<(), AudioError> {
        if !inicio_s.is_finite() {
            return Err(AudioError::Parametro(format!(
                "inicio_s inválido ({inicio_s}) para a fala \"{id}\""
            )));
        }
        let buffer = self.preparar(fonte)?;
        self.manutencao();
        // Reaproveita o slot do mesmo id; senão um livre; senão o da fala mais antiga.
        let slot = match self.linhas.remove(id) {
            Some(antiga) => antiga.slot,
            None => {
                let ocupados: Vec<usize> = self.linhas.values().map(|l| l.slot).collect();
                match (0..MAX_FALAS).find(|s| !ocupados.contains(s)) {
                    Some(s) => s,
                    None => {
                        let (id_velho, slot) = self
                            .linhas
                            .iter()
                            .min_by_key(|(_, l)| l.geracao)
                            .map(|(k, l)| (k.clone(), l.slot))
                            .ok_or_else(|| AudioError::Parametro("sem slot de fala".into()))?;
                        tracing::warn!(
                            "limite de {MAX_FALAS} falas simultâneas: \"{id_velho}\" foi interrompida"
                        );
                        self.linhas.remove(&id_velho);
                        slot
                    }
                }
            }
        };
        let geracao = self.proxima_geracao;
        self.proxima_geracao = self.proxima_geracao.wrapping_add(1).max(1);
        let inicio = (inicio_s as f64 * self.taxa as f64).round() as i64;
        self.env.enviar(Comando::FalaTocar {
            slot,
            geracao,
            buffer: buffer.clone(),
            inicio,
            pos,
            ganho: ganho.clamp(0.0, 4.0),
        })?;
        self.linhas.insert(
            id.to_owned(),
            Linha {
                slot,
                geracao,
                inicio_s,
                duracao_s: buffer.duracao_s(),
                _buffer: buffer,
            },
        );
        Ok(())
    }

    /// Para uma fala. Devolve se ela existia.
    pub fn stop_line(&mut self, id: &str) -> bool {
        match self.linhas.remove(id) {
            Some(l) => {
                if let Err(e) = self.env.enviar(Comando::FalaParar {
                    slot: l.slot,
                    geracao: l.geracao,
                }) {
                    tracing::warn!("não foi possível parar a fala \"{id}\": {e}");
                }
                true
            }
            None => false,
        }
    }

    /// Para todas as falas.
    pub fn stop_all(&mut self) {
        let ids: Vec<String> = self.linhas.keys().cloned().collect();
        for id in ids {
            self.stop_line(&id);
        }
    }

    fn estado_slot(&self, l: &Linha) -> (EstadoFala, i64) {
        let s = &self.comp.falas[l.slot];
        if s.geracao.load(Ordering::Acquire) != l.geracao {
            // A thread de áudio ainda não começou esta fala.
            return (EstadoFala::Esperando, -1);
        }
        let pos = s.posicao.load(Ordering::Relaxed);
        let estado = match s.estado.load(Ordering::Acquire) {
            FALA_ESPERANDO => EstadoFala::Esperando,
            FALA_TOCANDO => EstadoFala::Tocando,
            FALA_LIVRE | FALA_TERMINADA => EstadoFala::Terminada,
            _ => EstadoFala::Terminada,
        };
        (estado, pos)
    }

    /// Posição de reprodução da fala, s (negativa enquanto espera um início atrasado).
    /// `None` se o id não existe ou a fala terminou.
    pub fn position_s(&self, id: &str) -> Option<f32> {
        let l = self.linhas.get(id)?;
        let s = &self.comp.falas[l.slot];
        if s.geracao.load(Ordering::Acquire) != l.geracao {
            return Some(l.inicio_s);
        }
        let (estado, pos) = self.estado_slot(l);
        match estado {
            EstadoFala::Terminada => None,
            _ => Some(pos as f32 / self.taxa as f32),
        }
    }

    /// Estado da fala (`Terminada` para id desconhecido).
    pub fn state(&self, id: &str) -> EstadoFala {
        match self.linhas.get(id) {
            Some(l) => self.estado_slot(l).0,
            None => EstadoFala::Terminada,
        }
    }

    /// Se a fala está tocando ou aguardando o início.
    pub fn is_playing(&self, id: &str) -> bool {
        self.state(id) != EstadoFala::Terminada
    }

    /// Duração total da fala, s.
    pub fn duration_s(&self, id: &str) -> Option<f32> {
        self.linhas.get(id).map(|l| l.duracao_s)
    }

    /// Amplitude (RMS) recente da fala, 0..1 — para abrir a boca na sincronia labial.
    pub fn amplitude(&self, id: &str) -> f32 {
        match self.linhas.get(id) {
            Some(l) => {
                let s = &self.comp.falas[l.slot];
                if s.geracao.load(Ordering::Acquire) != l.geracao {
                    return 0.0;
                }
                f32::from_bits(s.amplitude.load(Ordering::Relaxed))
            }
            None => 0.0,
        }
    }

    /// Se alguma fala está soando.
    pub fn falando(&self) -> bool {
        self.linhas
            .values()
            .any(|l| self.estado_slot(l).0 == EstadoFala::Tocando)
    }

    /// Ids das falas ativas (tocando ou esperando), em ordem alfabética.
    pub fn ativas(&self) -> Vec<String> {
        self.linhas
            .iter()
            .filter(|(_, l)| self.estado_slot(l).0 != EstadoFala::Terminada)
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Define quanto a música abaixa durante as falas, em dB (≤ 0; 0 desliga o duck).
    pub fn definir_duck_db(&mut self, db: f32) -> Result<(), AudioError> {
        if !db.is_finite() || db > 0.0 || db < -60.0 {
            return Err(AudioError::Parametro(format!(
                "duck de {db} dB fora de -60..0"
            )));
        }
        self.env.enviar(Comando::Duck {
            ganho: db_para_ganho(db),
        })?;
        self.duck_db = db;
        Ok(())
    }

    /// Duck atual, dB.
    pub fn duck_db(&self) -> f32 {
        self.duck_db
    }

    /// Esquece falas que já terminaram (libera os buffers na thread principal).
    pub(crate) fn manutencao(&mut self) {
        let terminadas: Vec<String> = self
            .linhas
            .iter()
            .filter(|(_, l)| {
                let s = &self.comp.falas[l.slot];
                s.geracao.load(Ordering::Acquire) == l.geracao
                    && s.estado.load(Ordering::Acquire) == FALA_TERMINADA
            })
            .map(|(k, _)| k.clone())
            .collect();
        for id in terminadas {
            self.linhas.remove(&id);
        }
    }
}
