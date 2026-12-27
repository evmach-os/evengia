//! Trabalho fora do passo: compressão, disco, navegação, geração de construções.
//!
//! Quem pede guarda a [`Tarefa`] e aplica o resultado num passo **marcado na hora do pedido**,
//! nunca "quando ficar pronto": o mundo é o mesmo com a máquina rápida ou lenta. Se o passo
//! marcado chega antes do fim, [`Tarefa::esperar`] espera (ou calcula ali mesmo, se nenhuma
//! thread tinha começado).

use crossbeam_channel::{Sender, unbounded};
use parking_lot::Mutex;
use std::cell::Cell;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

thread_local! {
    /// Quanto esta thread esperou por tarefas desde a última leitura.
    static ESPERA: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Quanto a thread atual esperou por tarefas desde a última chamada (e zera): para medir.
pub fn tomar_espera() -> Duration {
    ESPERA.take()
}

/// Soma ao que a thread atual esperou: para quem espera por tarefas de outro jeito.
pub fn contar_espera(t: Duration) {
    ESPERA.set(ESPERA.get() + t);
}

/// Threads de trabalho de fundo. São threads comuns, e não um pool do rayon: uma thread do rayon
/// que espera uma junção rouba outra tarefa, e uma tarefa roubada que espera a primeira travaria.
const THREADS: usize = 3;

type Servico = Box<dyn FnOnce() + Send>;

fn fila() -> Option<&'static Sender<Servico>> {
    static FILA: OnceLock<Option<Sender<Servico>>> = OnceLock::new();
    FILA.get_or_init(|| {
        let (tx, rx) = unbounded::<Servico>();
        let mut alguma = false;
        for k in 0..THREADS {
            let rx = rx.clone();
            let t = std::thread::Builder::new()
                .name(format!("evengia-tarefa-{k}"))
                .spawn(move || {
                    for f in rx {
                        // um trabalho que falha não leva a thread junto; quem espera por ele
                        // recebe `None`
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
                    }
                });
            match t {
                Ok(_) => alguma = true,
                Err(e) => tracing::warn!("thread de tarefas: {e}"),
            }
        }
        alguma.then_some(tx)
    })
    .as_ref()
}

struct Interno<T> {
    trabalho: Mutex<Option<Box<dyn FnOnce() -> T + Send>>>,
    valor: OnceLock<T>,
}

impl<T> Interno<T> {
    /// Espera o resultado, ou calcula aqui se ninguém começou.
    fn esperar(&self) {
        if rayon::current_thread_index().is_none() {
            return self.executar();
        }
        // uma thread do rayon não pode dormir: o laço paralelo da tarefa que outra thread calcula precisa dela, e com
        // todas dormindo ninguém o termina
        while self.valor.get().is_none() {
            if let Some(mut g) = self.trabalho.try_lock() {
                if let Some(f) = g.take() {
                    let _ = self.valor.set(f());
                }
                return;
            }
            if rayon::yield_now() != Some(rayon::Yield::Executed) {
                std::thread::sleep(Duration::from_micros(50));
            }
        }
    }

    fn executar(&self) {
        // a trava fica presa durante o cálculo: quem espera dorme nela
        let mut g = self.trabalho.lock();
        if let Some(f) = g.take() {
            let _ = self.valor.set(f());
        }
    }
}

/// Resultado calculado por uma thread de fundo (clones apontam para o mesmo).
pub struct Tarefa<T> {
    interno: Arc<Interno<T>>,
}

impl<T> Clone for Tarefa<T> {
    fn clone(&self) -> Self {
        Self {
            interno: self.interno.clone(),
        }
    }
}

impl<T> std::fmt::Debug for Tarefa<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tarefa")
            .field("pronta", &self.pronta())
            .finish()
    }
}

impl<T: Send + Sync + 'static> Tarefa<T> {
    /// Manda calcular `f`.
    pub fn nova(f: impl FnOnce() -> T + Send + 'static) -> Self {
        let interno = Arc::new(Interno {
            trabalho: Mutex::new(Some(Box::new(f) as Box<dyn FnOnce() -> T + Send>)),
            valor: OnceLock::new(),
        });
        if let Some(tx) = fila() {
            let i = interno.clone();
            // sem thread para receber, quem esperar calcula
            let _ = tx.send(Box::new(move || i.executar()));
        }
        Self { interno }
    }
}

impl<T> Tarefa<T> {
    /// Tarefa já com o resultado.
    pub fn feita(valor: T) -> Self {
        let v = OnceLock::new();
        let _ = v.set(valor);
        Self {
            interno: Arc::new(Interno {
                trabalho: Mutex::new(None),
                valor: v,
            }),
        }
    }

    /// Já terminou.
    pub fn pronta(&self) -> bool {
        self.interno.valor.get().is_some()
    }

    /// O resultado, se já terminou.
    pub fn ver(&self) -> Option<&T> {
        self.interno.valor.get()
    }

    /// Como [`Tarefa::esperar`], ficando com o resultado: só copia se outro clone da tarefa ainda o tem.
    pub fn tomar(self) -> Option<T>
    where
        T: Clone,
    {
        self.esperar()?;
        match Arc::try_unwrap(self.interno) {
            Ok(i) => i.valor.into_inner(),
            Err(i) => i.valor.get().cloned(),
        }
    }

    /// O resultado, esperando se preciso. `None` só se o cálculo falhou com pânico.
    pub fn esperar(&self) -> Option<&T> {
        if self.interno.valor.get().is_none() {
            let t0 = Instant::now();
            self.interno.esperar();
            ESPERA.set(ESPERA.get() + t0.elapsed());
        }
        self.interno.valor.get()
    }
}
