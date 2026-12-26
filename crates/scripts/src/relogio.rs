//! Tempo máximo de uma chamada a script, com a mesma regra do C# (`ScriptGuard`): o tempo dentro da engine não conta, e
//! só estoura quem gastou CPU ou passou de dez vezes o limite.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Quantas vezes o limite vale para quem mal recebeu CPU.
const SEM_CPU: u32 = 10;

/// Relógio das chamadas de um motor, uma de cada vez.
pub struct Relogio {
    base: Instant,
    limite: AtomicU64,
    inicio: AtomicU64,
    na_engine: AtomicU64,
    cpu: AtomicU64,
    estourou: AtomicBool,
    /// Corta na conferência de número tal, sem olhar o relógio da máquina, e quantas faltam.
    #[cfg(test)]
    conferencias: (AtomicU64, AtomicU64),
}

impl Relogio {
    pub fn new() -> Self {
        Self {
            base: Instant::now(),
            limite: AtomicU64::new(u64::MAX),
            inicio: AtomicU64::new(0),
            na_engine: AtomicU64::new(0),
            cpu: AtomicU64::new(0),
            estourou: AtomicBool::new(false),
            #[cfg(test)]
            conferencias: Default::default(),
        }
    }

    fn agora(&self) -> u64 {
        self.base.elapsed().as_nanos() as u64
    }

    /// Passa a contar conferências do interpretador em vez de tempo.
    #[cfg(test)]
    pub fn por_conferencias(&self, n: u64) {
        self.conferencias.0.store(n, Ordering::Relaxed);
    }

    /// Começa a contar uma chamada.
    pub fn comecar(&self, limite: Duration) {
        #[cfg(test)]
        self.conferencias.1.store(
            self.conferencias.0.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.limite
            .store(limite.as_nanos() as u64, Ordering::Relaxed);
        self.na_engine.store(0, Ordering::Relaxed);
        self.estourou.store(false, Ordering::Relaxed);
        self.cpu.store(cpu_da_thread(), Ordering::Relaxed);
        self.inicio.store(self.agora(), Ordering::Relaxed);
    }

    /// Desconta o tempo de uma chamada à engine.
    pub fn descontar(&self, d: Duration) {
        self.na_engine
            .fetch_add(d.as_nanos() as u64, Ordering::Relaxed);
    }

    /// Consultado pelo interpretador de tempos em tempos: a chamada passou do limite.
    pub fn conferir(&self) -> bool {
        #[cfg(test)]
        if self.conferencias.0.load(Ordering::Relaxed) > 0 {
            let faltam = self.conferencias.1.load(Ordering::Relaxed);
            self.conferencias
                .1
                .store(faltam.saturating_sub(1), Ordering::Relaxed);
            if faltam <= 1 {
                self.estourou.store(true, Ordering::Relaxed);
            }
            return faltam <= 1;
        }
        let limite = self.limite.load(Ordering::Relaxed);
        let gasto = (self.agora() - self.inicio.load(Ordering::Relaxed))
            .saturating_sub(self.na_engine.load(Ordering::Relaxed));
        if gasto < limite {
            return false;
        }
        let cpu = cpu_da_thread().saturating_sub(self.cpu.load(Ordering::Relaxed));
        let passou = cpu >= limite || gasto >= limite.saturating_mul(SEM_CPU as u64);
        if passou {
            self.estourou.store(true, Ordering::Relaxed);
        }
        passou
    }

    /// A chamada foi interrompida.
    pub fn estourou(&self) -> bool {
        self.estourou.load(Ordering::Relaxed)
    }
}

/// CPU gasta por esta thread, ns.
#[cfg(windows)]
fn cpu_da_thread() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn GetThreadTimes(t: isize, a: *mut u64, b: *mut u64, k: *mut u64, u: *mut u64) -> i32;
    }
    let (mut a, mut b, mut k, mut u) = (0, 0, 0, 0);
    // SAFETY: quatro variáveis locais do tamanho de um FILETIME, e a thread é a atual.
    if unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) } == 0 {
        return u64::MAX;
    }
    (k + u) * 100
}

#[cfg(not(windows))]
fn cpu_da_thread() -> u64 {
    // começo e fim iguais dariam zero de CPU; sem medida, a chamada só estoura em dez vezes o limite
    0
}
