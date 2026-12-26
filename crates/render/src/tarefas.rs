//! Threads do render, separadas das da simulação. No pool global do rayon, uma montagem longa
//! ocuparia os núcleos do passo, e um laço do quadro esperaria o passo terminar.

use rayon::{ThreadPool, ThreadPoolBuilder};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

fn pool(nome: &'static str, threads: usize) -> Option<ThreadPool> {
    ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(move |i| format!("{nome} {i}"))
        .build()
        .map_err(|e| tracing::warn!("sem pool próprio ({nome}): {e}; usando o global"))
        .ok()
}

/// Um oitavo dos núcleos para as montagens e um quarto para os laços do quadro.
fn tamanhos(nucleos: usize) -> (usize, usize) {
    ((nucleos / 8).clamp(1, 3), (nucleos / 4).clamp(1, 4))
}

fn nucleos() -> usize {
    std::thread::available_parallelism().map_or(4, usize::from)
}

/// Quem passa na frente nas montagens. Muda só a ordem em que ficam prontas, nunca o que sai delas.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Vez {
    /// O chão.
    Chao,
    /// O que está em volta de quem vê.
    Perto,
    /// O resto do mundo.
    Longe,
}

type Tarefa = Box<dyn FnOnce() + Send>;

/// Montagens à espera: pela vez e, na mesma vez, por ordem de chegada.
#[derive(Default)]
struct Espera {
    fila: BTreeMap<(Vez, u64), Tarefa>,
    chegou: u64,
}

impl Espera {
    fn por(&mut self, vez: Vez, f: Tarefa) {
        self.chegou += 1;
        self.fila.insert((vez, self.chegou), f);
    }

    fn proxima(&mut self) -> Option<Tarefa> {
        self.fila.pop_first().map(|x| x.1)
    }
}

/// Uma tela cobre o mundo: as montagens usam também o pool da simulação, que está parada.
static TAPADO: AtomicBool = AtomicBool::new(false);

/// Ver [`crate::ExtractOptions::tapado`].
pub(crate) fn tapar(sim: bool) {
    TAPADO.store(sim, Ordering::Relaxed);
}

/// Roda à parte, no pool das montagens (malhas, água, texturas, leitura de arquivos). Os laços
/// paralelos de dentro ficam no mesmo pool.
pub(crate) fn montar(f: impl FnOnce() + Send + 'static) {
    montar_na_vez(Vez::Perto, f);
}

/// Como [`montar`], na vez dada.
pub(crate) fn montar_na_vez(vez: Vez, f: impl FnOnce() + Send + 'static) {
    static P: OnceLock<Option<ThreadPool>> = OnceLock::new();
    static E: Mutex<Espera> = Mutex::new(Espera {
        fila: BTreeMap::new(),
        chegou: 0,
    });
    let espera = || E.lock().unwrap_or_else(PoisonError::into_inner);
    espera().por(vez, Box::new(f));
    // um chamado por tarefa: cada um pega a da vez, não a que o chamou
    let roda = move || {
        let t = espera().proxima();
        if let Some(t) = t {
            t();
        }
    };
    if TAPADO.load(Ordering::Relaxed) {
        // quem chegar primeiro pega a tarefa; o outro chamado não acha nada
        rayon::spawn(roda);
    }
    match P.get_or_init(|| pool("render-montagem", tamanhos(nucleos()).0)) {
        Some(p) => p.spawn(roda),
        None => rayon::spawn(roda),
    }
}

/// Roda agora, com os laços paralelos no pool do quadro.
pub(crate) fn no_quadro<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    static P: OnceLock<Option<ThreadPool>> = OnceLock::new();
    match P.get_or_init(|| pool("render-quadro", tamanhos(nucleos()).1)) {
        Some(p) => p.install(f),
        None => f(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_chao_passa_na_frente_e_na_mesma_vez_vale_a_chegada() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut e = Espera::default();
        for (vez, n) in [
            (Vez::Longe, 1),
            (Vez::Perto, 2),
            (Vez::Perto, 3),
            (Vez::Chao, 4),
        ] {
            let tx = tx.clone();
            e.por(vez, Box::new(move || tx.send(n).expect("canal")));
        }
        while let Some(t) = e.proxima() {
            t();
        }
        drop(tx);
        assert_eq!(rx.iter().collect::<Vec<i32>>(), [4, 2, 3, 1]);
    }

    #[test]
    fn pools_pequenos_e_separados() {
        assert_eq!(tamanhos(1), (1, 1));
        assert_eq!(tamanhos(16), (2, 4));
        assert_eq!(tamanhos(64), (3, 4));
        let nome = || std::thread::current().name().unwrap_or("").to_string();
        assert!(no_quadro(nome).starts_with("render-quadro"));
        let (tx, rx) = std::sync::mpsc::channel();
        montar(move || {
            let _ = tx.send((nome(), rayon::current_num_threads()));
        });
        let (n, threads) = rx.recv().expect("a tarefa roda");
        assert!(n.starts_with("render-montagem"));
        assert_eq!(threads, tamanhos(nucleos()).0);
    }
}
