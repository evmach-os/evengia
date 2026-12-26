//! Escuta da mistura final de áudio: um anel que a thread de som enche sem travar, alocar nem
//! esperar, e que outra thread esvazia quando quiser (gravação de vídeo, MCP).
//!
//! - Quem abre o som cria uma [`Escuta`] e dá a [`Porta`] dela à fábrica do dispositivo. Cada
//!   abertura faz um anel novo, com a taxa de verdade.
//! - [`Escuta::mudou`] diz quando há (ou deixou de haver) som para ouvir. Sem dispositivo não há
//!   [`Leitor`]: "indisponível" nunca se confunde com silêncio, que chega como amostras zeradas.
//! - O [`Leitor`] segue as trocas de dispositivo sozinho. Quem lê devagar perde o mais velho além
//!   de [`SEGUNDOS`] e sabe quanto ([`Leitor::perdidas`]); quem grava não percebe.
//!
//! ```
//! let mut escuta = runtime::escuta::Escuta::nova();
//! let porta = escuta.porta();
//! assert!(escuta.mudou(true).is_none()); // nenhum dispositivo abriu
//! let mut grava = porta.abrir(48_000);
//! let mut leitor = escuta.mudou(true).flatten().unwrap();
//! grava.gravar(&[0.1, 0.3], &[0.2, 0.4]);
//! let mut som = Vec::new();
//! assert_eq!(leitor.ler(&mut som), Some((48_000, 2)));
//! assert_eq!(som, [0.1, 0.2, 0.3, 0.4]);
//! ```

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard};

/// Som guardado, s.
pub const SEGUNDOS: u32 = 2;
/// Canais entregues, intercalados: esquerdo e direito.
pub const CANAIS: u16 = 2;

/// Folga além do que se lê, em frações do anel: sem ela, uma leitura no anel cheio brigaria com
/// a gravação pela amostra mais velha.
const FOLGA: u64 = 4;

/// Tudo aqui é contado em quadros: um par esquerdo e direito.
#[derive(Debug)]
struct Anel {
    /// Pares (bits de `f32`), no lugar `índice % quantidade de pares`.
    casas: Box<[[AtomicU32; 2]]>,
    /// Quadros cuja gravação já começou.
    comecou: AtomicU64,
    /// Quadros prontos para ler.
    pronto: AtomicU64,
    /// Máximo entregue por leitura.
    limite: u64,
    taxa: u32,
}

impl Anel {
    fn novo(taxa: u32) -> Self {
        let taxa = taxa.max(1);
        let limite = u64::from(taxa) * u64::from(SEGUNDOS);
        Self {
            casas: (0..limite + limite.div_ceil(FOLGA))
                .map(|_| [AtomicU32::new(0), AtomicU32::new(0)])
                .collect(),
            comecou: AtomicU64::new(0),
            pronto: AtomicU64::new(0),
            limite,
            taxa,
        }
    }

    fn casa(&self, i: u64) -> &[AtomicU32; 2] {
        &self.casas[(i % self.casas.len() as u64) as usize]
    }
}

type Lugar = Arc<Mutex<Option<Arc<Anel>>>>;

fn atual(l: &Lugar) -> MutexGuard<'_, Option<Arc<Anel>>> {
    l.lock().unwrap_or_else(|e| e.into_inner())
}

/// Lado da thread de som: um por abertura do dispositivo.
#[derive(Debug)]
pub struct Gravador {
    anel: Arc<Anel>,
}

impl Gravador {
    /// Acrescenta um bloco, com os canais separados. Não trava, não aloca e não espera.
    pub fn gravar(&mut self, esquerdo: &[f32], direito: &[f32]) {
        self.pares(esquerdo.iter().zip(direito).map(|(e, d)| [*e, *d]));
    }

    /// Como [`Gravador::gravar`], com os canais intercalados (mixagem offline).
    pub fn gravar_intercalado(&mut self, amostras: &[f32]) {
        self.pares(amostras.as_chunks::<2>().0.iter().copied());
    }

    fn pares(&mut self, pares: impl ExactSizeIterator<Item = [f32; 2]>) {
        let a = &*self.anel;
        // num bloco maior que o anel, só o fim sobrevive
        let sobra = pares.len().saturating_sub(a.casas.len());
        let inicio = a.pronto.load(Ordering::Relaxed);
        let fim = inicio + pares.len() as u64;
        // avisa antes de escrever: o leitor descarta o que pode ter mudado enquanto copiava
        a.comecou.store(fim, Ordering::Relaxed);
        fence(Ordering::Release);
        for (i, [e, d]) in (inicio..fim).zip(pares).skip(sobra) {
            let casa = a.casa(i);
            casa[0].store(e.to_bits(), Ordering::Relaxed);
            casa[1].store(d.to_bits(), Ordering::Relaxed);
        }
        a.pronto.store(fim, Ordering::Release);
    }
}

/// Por onde o dispositivo de som entra na escuta (vai para a fábrica do motor de áudio).
#[derive(Clone, Debug)]
pub struct Porta(Lugar);

impl Porta {
    /// O dispositivo abriu a `taxa` Hz: anel novo no lugar do anterior. Aloca; chame antes de o
    /// som começar, não na thread dele.
    pub fn abrir(&self, taxa: u32) -> Gravador {
        let anel = Arc::new(Anel::novo(taxa));
        *atual(&self.0) = Some(anel.clone());
        Gravador { anel }
    }
}

/// Escuta de um motor de áudio.
#[derive(Debug)]
pub struct Escuta {
    lugar: Lugar,
    ligada: bool,
}

impl Escuta {
    /// Escuta sem dispositivo.
    pub fn nova() -> Self {
        Self {
            lugar: Lugar::default(),
            ligada: false,
        }
    }

    /// A entrada para o dispositivo.
    pub fn porta(&self) -> Porta {
        Porta(self.lugar.clone())
    }

    /// Confere se há som para ouvir; `tocando` = o motor está num dispositivo que funciona (ou no
    /// offline), não no nulo. `None` = nada mudou; `Some(Some(leitor))` = passou a haver;
    /// `Some(None)` = deixou de haver.
    pub fn mudou(&mut self, tocando: bool) -> Option<Option<Leitor>> {
        let agora = tocando && atual(&self.lugar).is_some();
        if agora == self.ligada {
            return None;
        }
        self.ligada = agora;
        Some(agora.then(|| Leitor {
            lugar: self.lugar.clone(),
            // já preso a este dispositivo: se ele trocar antes da primeira leitura, o resto sai
            anel: atual(&self.lugar).clone(),
            proximo: 0,
            perdidas: 0,
        }))
    }
}

/// Lado de quem escuta.
#[derive(Debug)]
pub struct Leitor {
    lugar: Lugar,
    anel: Option<Arc<Anel>>,
    /// Próximo quadro a ler em `anel`.
    proximo: u64,
    perdidas: u64,
}

impl Leitor {
    /// Acrescenta a `out` o que foi tocado desde a última leitura (no máximo [`SEGUNDOS`], o
    /// mais novo), intercalado, e devolve a taxa, Hz, e os canais. Não espera a thread de som.
    /// Depois de uma troca de dispositivo, entrega primeiro o resto do anterior, na taxa dele.
    /// `None` = nenhum dispositivo abriu.
    pub fn ler(&mut self, out: &mut Vec<f32>) -> Option<(u32, u16)> {
        let novo = atual(&self.lugar).clone()?;
        if let Some(velho) = self.anel.clone().filter(|v| !Arc::ptr_eq(v, &novo)) {
            let antes = out.len();
            self.copiar(&velho, out);
            self.anel = None;
            if out.len() > antes {
                return Some((velho.taxa, CANAIS));
            }
        }
        if self.anel.is_none() {
            self.anel = Some(novo.clone());
            self.proximo = 0;
        }
        self.copiar(&novo, out);
        Some((novo.taxa, CANAIS))
    }

    /// Amostras por canal que a leitura não alcançou, desde o começo.
    pub fn perdidas(&self) -> u64 {
        self.perdidas
    }

    fn copiar(&mut self, a: &Anel, out: &mut Vec<f32>) {
        let fim = a.pronto.load(Ordering::Acquire);
        let inicio = self.proximo.max(fim.saturating_sub(a.limite));
        let antes = out.len();
        out.extend((inicio..fim).flat_map(|i| {
            let [e, d] = a.casa(i);
            [e, d].map(|x| f32::from_bits(x.load(Ordering::Relaxed)))
        }));
        fence(Ordering::Acquire);
        // o que a gravação alcançou durante a cópia não vale
        let vivo = a
            .comecou
            .load(Ordering::Relaxed)
            .saturating_sub(a.casas.len() as u64);
        let atropeladas = vivo.saturating_sub(inicio).min(fim - inicio);
        out.drain(antes..antes + 2 * atropeladas as usize);
        self.perdidas += inicio - self.proximo + atropeladas;
        self.proximo = fim;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn aberta(taxa: u32) -> (Escuta, Gravador, Leitor) {
        let mut e = Escuta::nova();
        let g = e.porta().abrir(taxa);
        let l = e.mudou(true).flatten().unwrap();
        (e, g, l)
    }

    fn ler(l: &mut Leitor) -> Vec<f32> {
        let mut v = Vec::new();
        l.ler(&mut v).unwrap();
        v
    }

    #[test]
    fn entrega_uma_vez_e_em_ordem() {
        let (_e, mut g, mut l) = aberta(10);
        assert!(ler(&mut l).is_empty());
        g.gravar(&[1.0, 3.0], &[2.0, 4.0]);
        g.gravar_intercalado(&[5.0, 6.0, 7.0]); // o 7 não tem par
        assert_eq!(ler(&mut l), [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert!(ler(&mut l).is_empty());
        assert_eq!(l.perdidas(), 0);
    }

    #[test]
    fn sem_leitura_fica_o_mais_novo_e_conta_o_perdido() {
        // 10 Hz: 2 s = 20 quadros
        let (_e, mut g, mut l) = aberta(10);
        for i in 0..100 {
            g.gravar(&[i as f32], &[0.0]);
        }
        let v = ler(&mut l);
        assert_eq!((v.len(), v[0], v[38]), (40, 80.0, 99.0));
        assert_eq!(l.perdidas(), 80);
        // um bloco maior que o anel inteiro
        let grande: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        g.gravar(&grande, &grande);
        let v = ler(&mut l);
        assert_eq!((v.len(), v[0], v[39]), (40, 980.0, 999.0));
        assert_eq!(l.perdidas(), 80 + 980);
    }

    #[test]
    fn silencio_chega_como_amostras() {
        let (_e, mut g, mut l) = aberta(10);
        g.gravar(&[0.0; 4], &[0.0; 4]);
        assert_eq!(ler(&mut l), [0.0; 8]);
    }

    #[test]
    fn sem_dispositivo_nao_ha_leitor() {
        let mut e = Escuta::nova();
        assert!(e.mudou(true).is_none());
        let _g = e.porta().abrir(48_000);
        // o motor caiu para o nulo depois de tentar abrir
        assert!(e.mudou(false).is_none());
        assert!(matches!(e.mudou(true), Some(Some(_))));
        assert!(e.mudou(true).is_none());
        assert!(matches!(e.mudou(false), Some(None)));
    }

    #[test]
    fn segue_a_troca_de_taxa() {
        let (e, mut g, mut l) = aberta(44_100);
        g.gravar(&[1.0], &[1.0]);
        let mut g2 = e.porta().abrir(48_000);
        g2.gravar(&[2.0], &[2.0]);
        let mut v = Vec::new();
        assert_eq!(l.ler(&mut v), Some((44_100, 2)));
        assert_eq!(v, [1.0, 1.0]);
        v.clear();
        assert_eq!(l.ler(&mut v), Some((48_000, 2)));
        assert_eq!(v, [2.0, 2.0]);
        // sem resto no anterior, a taxa nova sai na primeira leitura
        let _g3 = e.porta().abrir(96_000);
        v.clear();
        assert_eq!(l.ler(&mut v), Some((96_000, 2)));
        assert!(v.is_empty());
    }

    #[test]
    fn duas_threads_nao_misturam_canais_nem_ordem() {
        let (_e, mut g, mut l) = aberta(1000);
        let t = std::thread::spawn(move || {
            for bloco in 0..5_000u32 {
                let e: Vec<f32> = (0..32).map(|i| (bloco * 32 + i) as f32).collect();
                let d: Vec<f32> = e.iter().map(|x| -x).collect();
                g.gravar(&e, &d);
            }
        });
        let (mut ultimo, mut lidas) = (-1.0, 0);
        loop {
            let acabou = t.is_finished();
            for q in ler(&mut l).chunks(2) {
                assert_eq!(q[0], -q[1]);
                assert!(q[0] > ultimo);
                ultimo = q[0];
                lidas += 1;
            }
            if acabou {
                break;
            }
        }
        t.join().unwrap();
        assert_eq!(ultimo, 159_999.0);
        assert_eq!(lidas + l.perdidas(), 160_000);
    }
}
