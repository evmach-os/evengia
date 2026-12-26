//! Folga já medida, guardada entre buscas.
//!
//! Medir onde o corpo cabe em cada célula é o caro da navegação, e o resultado só depende da geometria em
//! volta e do tamanho do corpo. Cada tile tem um selo que muda quando algo ao alcance dele muda; a memória
//! vale enquanto o selo for o mesmo. O valor é sempre o que a conta daria na hora: a memória só poupa tempo,
//! e a ordem das buscas não muda resultado nenhum.

use crate::folga::Encaixe;
use crate::profile::AgentProfile;
use crate::tile::ColRect;
use crate::world::NavWorld;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Tamanhos de corpo guardados por tile.
const CORPOS: usize = 6;
/// Até onde uma mudança alcança a folga de uma célula, m (o maior corpo guardado, a sobra e a reta até a
/// vizinha).
const ALCANCE: f32 = 4.0;
/// Corpo mais largo que isto é medido sem guardar.
const RAIO_MAX: f32 = 2.0;

/// Como o corpo vai do ponto de uma célula ao da vizinha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ligacao {
    /// Não vai.
    Fechada,
    /// Em linha reta.
    Reta,
    /// Dobrando num batente.
    Dobra,
}

/// O que se sabe de uma célula para um tamanho de corpo.
#[derive(Debug, Default)]
pub(crate) struct Medida {
    /// Onde o corpo cabe (`None` = em lugar nenhum dela).
    pub encaixe: OnceLock<Option<Encaixe>>,
    /// Ligações às oito vizinhas: 8 bits das já conferidas, 8 das retas e 8 das com dobra.
    retas: AtomicU32,
}

impl Medida {
    /// A ligação à vizinha `dir`. `None` = ainda não conferida.
    pub fn reta(&self, dir: u32) -> Option<Ligacao> {
        let r = self.retas.load(Ordering::Relaxed);
        let ha = |b: u32| r >> (dir + b) & 1 != 0;
        ha(0).then(|| match (ha(8), ha(16)) {
            (true, _) => Ligacao::Reta,
            (_, true) => Ligacao::Dobra,
            _ => Ligacao::Fechada,
        })
    }

    pub fn guardar_reta(&self, dir: u32, l: Ligacao) {
        let bits = 1u32 << dir
            | u32::from(l == Ligacao::Reta) << (dir + 8)
            | u32::from(l == Ligacao::Dobra) << (dir + 16);
        self.retas.fetch_or(bits, Ordering::Relaxed);
    }
}

type Corpo = [u32; 3];
type Medidas = Arc<Vec<Medida>>;

/// Memória das folgas, dividida entre as cópias do mundo de navegação.
#[derive(Clone, Debug, Default)]
pub(crate) struct Memoria(Arc<Mutex<BTreeMap<(u32, Corpo), (u64, Medidas)>>>);

/// Selo nunca usado neste processo: duas cópias do mundo que mudam cada uma para um lado não se confundem.
fn selo_novo() -> u64 {
    static PROXIMO: AtomicU64 = AtomicU64::new(1);
    PROXIMO.fetch_add(1, Ordering::Relaxed)
}

impl NavWorld {
    /// As medidas do tile para o corpo do perfil (`None` = corpo que não se guarda).
    pub(crate) fn medidas(&self, slot: u32, p: &AgentProfile) -> Option<Medidas> {
        if !self.three_d() || p.raio > RAIO_MAX {
            return None;
        }
        let corpo = [p.raio, p.altura, p.altura_passo].map(f32::to_bits);
        let selo = self.selos[slot as usize];
        let mut m = self
            .memoria
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((s, v)) = m.get(&(slot, corpo))
            && *s == selo
        {
            return Some(v.clone());
        }
        let do_tile = (slot, [0; 3])..=(slot, [u32::MAX; 3]);
        // de outra geometria, ou corpos demais: fora
        let velhas: Vec<_> = (m.range(do_tile.clone()))
            .filter(|(_, (s, _))| *s != selo)
            .map(|(k, _)| *k)
            .collect();
        for k in velhas {
            m.remove(&k);
        }
        if m.range(do_tile.clone()).count() >= CORPOS
            && let Some(k) = m.range(do_tile).next().map(|(k, _)| *k)
        {
            m.remove(&k);
        }
        let n = self.tile(slot).cells.len();
        let v: Medidas = Arc::new((0..n).map(|_| Medida::default()).collect());
        m.insert((slot, corpo), (selo, v.clone()));
        Some(v)
    }

    /// Algo mudou nestas colunas: o que foi medido ao alcance delas não vale mais.
    pub(crate) fn esquecer_folgas(&mut self, r: ColRect) {
        let r = r.grow((ALCANCE / self.cell).ceil() as i32, self.three_d());
        self.selos.resize(self.tiles.len(), 0);
        let selo = selo_novo();
        for &s in self.indice.values() {
            if !r.intersect(&self.tile_rect(self.tile(s))).is_empty() {
                self.selos[s as usize] = selo;
            }
        }
    }

    /// O mesmo, para o mundo inteiro.
    pub(crate) fn esquecer_todas_as_folgas(&mut self) {
        self.selos.clear();
        self.selos.resize(self.tiles.len(), selo_novo());
    }
}
