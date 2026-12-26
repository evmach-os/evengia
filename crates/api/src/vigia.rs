//! Quem segurou a simulação: a trava da engine com o nome de quem a tem, e o registro de cada parada da
//! thread de passos.
//!
//! Um passo que começa com mais de [`ATRASO`] além da hora vira uma [`Parada`], com o tempo gasto
//! dormindo, esperando a trava, esperando uma tarefa e rodando, e o tempo de processador da thread. É só
//! medida: não muda a simulação.

use crate::engine::Engine;
use parking_lot::{Mutex, MutexGuard};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant};

/// Atraso a partir do qual uma parada é registrada.
pub const ATRASO: Duration = Duration::from_millis(50);
/// Posse da trava que vale guardar.
const POSSE_LONGA: Duration = Duration::from_millis(10);
/// Posses e paradas guardadas.
const GUARDADAS: usize = 32;

/// Relógio de processador e prioridade da thread atual.
#[cfg(windows)]
mod sistema {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetThreadTimes(
            thread: *mut c_void,
            criada: *mut u64,
            fim: *mut u64,
            nucleo: *mut u64,
            usuario: *mut u64,
        ) -> i32;
        fn SetThreadPriority(thread: *mut c_void, prioridade: i32) -> i32;
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(processo: *mut c_void, m: *mut Processo, bytes: u32) -> i32;
        fn GlobalMemoryStatusEx(m: *mut Global) -> i32;
    }

    /// `PROCESS_MEMORY_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct Processo {
        bytes: u32,
        falhas: u32,
        tamanhos: [usize; 8],
    }

    /// `MEMORYSTATUSEX`.
    #[repr(C)]
    #[derive(Default)]
    struct Global {
        bytes: u32,
        uso: u32,
        fisica: u64,
        fisica_livre: u64,
        outros: [u64; 5],
    }

    pub(super) fn falhas_de_pagina() -> Option<u32> {
        let mut m = Processo {
            bytes: size_of::<Processo>() as u32,
            ..Processo::default()
        };
        // SAFETY: `m` tem o formato e o tamanho declarados; pseudo-identificador do próprio processo.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.bytes) };
        (ok != 0).then_some(m.falhas)
    }

    pub(super) fn memoria_livre_mb() -> Option<u64> {
        let mut m = Global {
            bytes: size_of::<Global>() as u32,
            ..Global::default()
        };
        // SAFETY: `m` tem o formato e o tamanho declarados.
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
        (ok != 0).then_some(m.fisica_livre >> 20)
    }

    const THREAD_PRIORITY_HIGHEST: i32 = 2;

    pub(super) fn cpu_s() -> Option<f64> {
        let (mut a, mut b, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: `FILETIME` são dois `u32` em ordem baixa, alta: cabe num `u64`; os quatro ponteiros
        // são válidos durante a chamada e o identificador é o pseudo da própria thread.
        let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut a, &mut b, &mut k, &mut u) };
        (ok != 0).then_some((k + u) as f64 * 1e-7)
    }

    pub(super) fn subir_prioridade() -> bool {
        // SAFETY: pseudo-identificador da própria thread.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) != 0 }
    }
}

#[cfg(not(windows))]
mod sistema {
    pub(super) fn cpu_s() -> Option<f64> {
        None
    }

    pub(super) fn subir_prioridade() -> bool {
        false
    }

    pub(super) fn falhas_de_pagina() -> Option<u32> {
        None
    }

    pub(super) fn memoria_livre_mb() -> Option<u64> {
        None
    }
}

/// Tempo de processador da thread atual, s (`None` onde o sistema não informa). Resolução de uns 16 ms.
pub(crate) fn cpu_s() -> Option<f64> {
    sistema::cpu_s()
}

/// Sobe a prioridade da thread atual.
pub(crate) fn subir_prioridade() -> bool {
    sistema::subir_prioridade()
}

/// Alguém teve a trava por muito tempo.
#[derive(Clone, Debug, PartialEq)]
pub struct Posse {
    /// Quem: o caminho da função que pediu.
    pub quem: String,
    /// Quanto tempo a teve, ms.
    pub ms: f64,
    /// Processador que a thread dela usou nesse tempo, ms.
    pub cpu_ms: Option<f64>,
    fim: Instant,
}

/// Onde a thread de passos passou a maior parte de uma parada.
#[derive(Clone, Debug, PartialEq)]
pub enum Causa {
    /// Esperando a trava da engine, com quem a teve por mais tempo.
    Trava(String),
    /// Esperando, dentro do passo, uma tarefa de fundo (navegação, disco, construção).
    Tarefa,
    /// Dormindo além da hora pedida: o sistema demorou a escalar a thread.
    Sono,
    /// No passo, usando processador: o passo custou caro.
    Passo,
    /// No passo, com o processador parado: sem escala, ou esperando a placa ou o disco.
    PassoSemProcessador,
}

impl Causa {
    /// A thread quis rodar e o sistema não deixou (ou nada indica outra coisa).
    pub fn sem_processador(&self) -> bool {
        matches!(self, Causa::Sono | Causa::PassoSemProcessador)
    }
}

/// Uma parada da simulação.
#[derive(Clone, Debug, PartialEq)]
pub struct Parada {
    /// Passo que atrasou.
    pub passo: u64,
    /// Atraso além da hora, ms.
    pub atraso_ms: f64,
    /// Dormindo, ms.
    pub dormindo_ms: f64,
    /// Esperando a trava, ms.
    pub trava_ms: f64,
    /// Esperando tarefas dentro do passo, ms.
    pub tarefa_ms: f64,
    /// Rodando passos (com a espera de tarefas), ms.
    pub rodando_ms: f64,
    /// Processador usado pela thread, ms.
    pub cpu_ms: Option<f64>,
    /// Falhas de página do processo no intervalo. Muitas, com pouca memória livre, são sinal de
    /// paginação: outro programa tomou a memória.
    pub falhas_de_pagina: Option<u32>,
    /// Memória física livre na máquina no fim da parada, MB.
    pub memoria_livre_mb: Option<u64>,
    /// Onde esteve a maior parte.
    pub causa: Causa,
}

impl std::fmt::Display for Parada {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "passo {} atrasou {:.0} ms: dormindo {:.0}, esperando a trava {:.0}, tarefas {:.0}, \
             rodando {:.0}, processador ",
            self.passo,
            self.atraso_ms,
            self.dormindo_ms,
            self.trava_ms,
            self.tarefa_ms,
            self.rodando_ms
        )?;
        match self.cpu_ms {
            Some(c) => write!(f, "{c:.0} ms")?,
            None => write!(f, "desconhecido")?,
        }
        if let (Some(p), Some(m)) = (self.falhas_de_pagina, self.memoria_livre_mb) {
            write!(f, ", {p} falhas de página, {m} MB livres")?;
        }
        match &self.causa {
            Causa::Trava(q) => write!(f, "; trava com {q}"),
            Causa::Tarefa => write!(f, "; causa: tarefa de fundo"),
            Causa::Sono => write!(f, "; causa: a thread não foi escalada na hora"),
            Causa::Passo => write!(f, "; causa: passo caro"),
            Causa::PassoSemProcessador => {
                write!(f, "; causa: passo sem processador (escala, placa ou disco)")
            }
        }
    }
}

/// Um trecho de um passo demorado.
#[derive(Clone, Debug)]
struct Trecho {
    nome: &'static str,
    ms: f64,
    cpu_ms: Option<f64>,
    falhas: Option<u32>,
}

/// Onde o passo atual gastou o tempo. Mora na thread: o `world` marca o fim dos trechos dele sem conhecer a `api`.
struct Trechos {
    inicio: Instant,
    desde: Instant,
    cpu: Option<f64>,
    falhas: Option<u32>,
    lista: Vec<Trecho>,
}

thread_local! {
    static TRECHOS: RefCell<Option<Trechos>> = const { RefCell::new(None) };
}

/// Começa a contar os trechos de um passo nesta thread.
pub(crate) fn comecar_passo() {
    world::perfil::definir_marcador(marcar);
    let agora = Instant::now();
    TRECHOS.with_borrow_mut(|t| {
        let mut lista = t.take().map(|t| t.lista).unwrap_or_default();
        lista.clear();
        *t = Some(Trechos {
            inicio: agora,
            desde: agora,
            cpu: cpu_s(),
            falhas: sistema::falhas_de_pagina(),
            lista,
        });
    });
}

/// Fim de um trecho do passo.
pub(crate) fn marcar(nome: &'static str) {
    TRECHOS.with_borrow_mut(|t| {
        let Some(t) = t else {
            return;
        };
        let (agora, cpu, falhas) = (Instant::now(), cpu_s(), sistema::falhas_de_pagina());
        t.lista.push(Trecho {
            nome,
            ms: (agora - t.desde).as_secs_f64() * 1000.0,
            cpu_ms: cpu.zip(t.cpu).map(|(b, a)| (b - a) * 1000.0),
            falhas: falhas.zip(t.falhas).map(|(b, a)| b.wrapping_sub(a)),
        });
        (t.desde, t.cpu, t.falhas) = (agora, cpu, falhas);
    });
}

/// Fim do passo: um passo que passou de [`ATRASO`] sai no log por trechos, do mais caro ao mais barato.
pub(crate) fn terminar_passo(passo: u64) {
    let texto = TRECHOS.with_borrow_mut(|t| {
        let t = t.as_mut()?;
        let total = t.inicio.elapsed();
        if total < ATRASO {
            return None;
        }
        t.lista.sort_by(|a, b| b.ms.total_cmp(&a.ms));
        let partes: Vec<String> = t
            .lista
            .iter()
            .filter(|x| x.ms >= 1.0)
            .map(|x| {
                let cpu = x.cpu_ms.map_or("?".into(), |c| format!("{c:.0}"));
                let falhas = x.falhas.map_or("?".into(), |f| f.to_string());
                format!(
                    "{} {:.0} ms (processador {cpu}, {falhas} falhas de página)",
                    x.nome, x.ms
                )
            })
            .collect();
        Some(format!(
            "passo {passo} levou {:.0} ms: {}",
            total.as_secs_f64() * 1000.0,
            partes.join(", ")
        ))
    });
    if let Some(t) = texto {
        tracing::warn!("simulação: {t}");
    }
}

/// A engine e quem a segura.
pub(crate) struct Trava {
    engine: Mutex<Engine>,
    posses: Mutex<VecDeque<Posse>>,
    paradas: Mutex<VecDeque<Parada>>,
}

impl Trava {
    pub(crate) fn new(engine: Engine) -> Self {
        Self {
            engine: Mutex::new(engine),
            posses: Mutex::default(),
            paradas: Mutex::default(),
        }
    }

    /// Espera a trava.
    pub(crate) fn travar(&self, quem: &'static str) -> Guarda<'_> {
        self.guardar(self.engine.lock(), quem)
    }

    /// A trava, se estiver livre.
    pub(crate) fn tentar(&self, quem: &'static str) -> Option<Guarda<'_>> {
        Some(self.guardar(self.engine.try_lock()?, quem))
    }

    /// Espera a trava até `prazo`.
    pub(crate) fn esperar(&self, prazo: Duration, quem: &'static str) -> Option<Guarda<'_>> {
        Some(self.guardar(self.engine.try_lock_for(prazo)?, quem))
    }

    /// Onde a engine mora, para reconhecer a que a própria thread já tem em mãos (ver `handle::EmMaos`).
    pub(crate) fn ponteiro(&self) -> *mut Engine {
        self.engine.data_ptr()
    }

    fn guardar<'a>(&'a self, g: MutexGuard<'a, Engine>, quem: &'static str) -> Guarda<'a> {
        Guarda {
            g: Some(g),
            trava: self,
            quem,
            desde: Instant::now(),
            cpu: cpu_s(),
        }
    }

    /// Paradas mais recentes, da mais velha à mais nova.
    pub(crate) fn paradas(&self) -> Vec<Parada> {
        self.paradas.lock().iter().cloned().collect()
    }

    /// Registra uma parada.
    pub(crate) fn parou(&self, p: Parada) {
        guardar(&mut self.paradas.lock(), p);
    }

    /// Quem teve a trava por mais tempo desde `inicio`.
    pub(crate) fn dona_desde(&self, inicio: Instant) -> Option<Posse> {
        self.posses
            .lock()
            .iter()
            .filter(|p| p.fim >= inicio)
            .max_by(|a, b| a.ms.total_cmp(&b.ms))
            .cloned()
    }
}

fn guardar<T>(v: &mut VecDeque<T>, x: T) {
    if v.len() >= GUARDADAS {
        v.pop_front();
    }
    v.push_back(x);
}

/// A engine travada. Ao soltar, uma posse longa fica registrada.
pub(crate) struct Guarda<'a> {
    g: Option<MutexGuard<'a, Engine>>,
    trava: &'a Trava,
    quem: &'static str,
    desde: Instant,
    cpu: Option<f64>,
}

impl Guarda<'_> {
    fn registrar(&self) {
        let d = self.desde.elapsed();
        if d < POSSE_LONGA {
            return;
        }
        let cpu_ms = cpu_s().zip(self.cpu).map(|(b, a)| (b - a) * 1000.0);
        guardar(
            &mut self.trava.posses.lock(),
            Posse {
                quem: self.quem.replace("::{{closure}}", ""),
                ms: d.as_secs_f64() * 1000.0,
                cpu_ms,
                fim: Instant::now(),
            },
        );
    }

    /// Solta entregando a quem espera há mais tempo.
    pub(crate) fn soltar_justo(mut self) {
        self.registrar();
        if let Some(g) = self.g.take() {
            MutexGuard::unlock_fair(g);
        }
    }
}

impl Drop for Guarda<'_> {
    fn drop(&mut self) {
        if self.g.is_some() {
            self.registrar();
        }
    }
}

impl Deref for Guarda<'_> {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        // só `soltar_justo` esvazia, e ele consome a guarda
        self.g.as_ref().expect("guarda com a trava")
    }
}

impl DerefMut for Guarda<'_> {
    fn deref_mut(&mut self) -> &mut Engine {
        self.g.as_mut().expect("guarda com a trava")
    }
}

/// Onde a thread de passos esteve desde a última conta de tempo.
#[derive(Default)]
pub(crate) struct Diario {
    /// Sono pedido.
    pub(crate) pedido: Duration,
    pub(crate) dormindo: Duration,
    pub(crate) trava: Duration,
    pub(crate) rodando: Duration,
    /// Começo da primeira espera pela trava.
    pub(crate) esperou_desde: Option<Instant>,
    cpu: Option<f64>,
    falhas: Option<u32>,
}

impl Diario {
    /// Diário novo, contando daqui.
    pub(crate) fn novo() -> Self {
        Self {
            cpu: cpu_s(),
            falhas: sistema::falhas_de_pagina(),
            ..Self::default()
        }
    }

    /// Trava a engine, contando a espera.
    pub(crate) fn travar<'a>(&mut self, t: &'a Trava) -> Guarda<'a> {
        let t0 = Instant::now();
        let g = t.travar("thread de simulação");
        self.trava += t0.elapsed();
        self.esperou_desde.get_or_insert(t0);
        g
    }

    /// Passou `decorrido` desde a última conta: foi uma parada?
    pub(crate) fn conferir(&self, decorrido: Duration, passo: u64, t: &Trava) -> Option<Parada> {
        // zera a cada volta, com parada ou sem ela
        let tarefa = world::tarefa::tomar_espera();
        let atraso = decorrido.checked_sub(self.pedido)?;
        if atraso < ATRASO {
            return None;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let cpu_ms = cpu_s().zip(self.cpu).map(|(b, a)| (b - a) * 1000.0);
        let sono = self.dormindo.saturating_sub(self.pedido);
        let maior = self.trava.max(self.rodando).max(sono);
        let causa = if maior == self.trava {
            let dona = self.esperou_desde.and_then(|i| t.dona_desde(i));
            Causa::Trava(dona.map_or("desconhecido".into(), |p| {
                let cpu = p
                    .cpu_ms
                    .map_or(String::new(), |c| format!(", {c:.0} de processador"));
                format!("{} ({:.0} ms{cpu})", p.quem, p.ms)
            }))
        } else if maior == self.rodando {
            if tarefa * 2 >= self.rodando {
                Causa::Tarefa
            } else if cpu_ms.is_some_and(|c| c < 0.3 * ms(self.rodando)) {
                Causa::PassoSemProcessador
            } else {
                Causa::Passo
            }
        } else {
            Causa::Sono
        };
        Some(Parada {
            passo,
            atraso_ms: ms(atraso),
            dormindo_ms: ms(self.dormindo),
            trava_ms: ms(self.trava),
            tarefa_ms: ms(tarefa),
            rodando_ms: ms(self.rodando),
            cpu_ms,
            falhas_de_pagina: sistema::falhas_de_pagina()
                .zip(self.falhas)
                .map(|(b, a)| b.wrapping_sub(a)),
            memoria_livre_mb: sistema::memoria_livre_mb(),
            causa,
        })
    }
}
