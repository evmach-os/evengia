//! Equipe de threads dos subpassos.
//!
//! Um passo tem centenas de laços paralelos curtos (dezenas de microssegundos cada). Abrir uma região
//! do rayon para cada um custa mais que o laço: as threads dormem entre um e outro. Aqui as threads
//! entram uma vez ([`com`]) e ficam girando entre os laços, que começam em cerca de um microssegundo.
//!
//! O laço é repartido em blocos pegos por ordem de chegada. Quem usa garante que o resultado não depende
//! de qual thread fez o quê (cada índice escreve só o que é seu), então nada muda com o número de
//! threads. Uma thread que o sistema tirou da CPU entre dois laços não segura ninguém: só se espera por
//! quem entrou no laço. Fora de [`com`] os laços usam o rayon.

use rayon::prelude::*;
use std::cell::{Cell, UnsafeCell};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

/// Máximo de threads (além disso os laços curtos não ganham).
const MAXIMO: usize = 16;
/// Partículas ativas por thread: com menos, a thread a mais rende pouco e disputa a CPU com o jogo.
const POR_THREAD: usize = 100;
/// Voltas girando antes de ceder a CPU.
const GIROS: u32 = 4000;

type Laco<'a> = &'a (dyn Fn(Range<usize>) + Sync);

#[derive(Clone, Copy)]
struct Tarefa {
    f: *const (dyn Fn(Range<usize>) + Sync),
    n: usize,
    grao: usize,
}

struct Equipe {
    threads: usize,
    /// Muda a cada laço.
    epoca: AtomicUsize,
    aberta: AtomicBool,
    fim: AtomicBool,
    /// Threads dentro do laço aberto.
    dentro: AtomicUsize,
    proximo: AtomicUsize,
    tarefa: UnsafeCell<Option<Tarefa>>,
    /// Alguma thread da equipe entrou em pânico num laço.
    panico: AtomicBool,
}

// SAFETY: `tarefa` só é escrita pela thread dona com o laço fechado e ninguém dentro, e só é lida por
// quem entrou com o laço aberto (ver `rodar` e `ajudar`).
unsafe impl Sync for Equipe {}

thread_local! {
    static ATUAL: Cell<*const Equipe> = const { Cell::new(std::ptr::null()) };
    /// Esta thread está dentro de um laço: os laços de dentro rodam em sequência.
    static NO_LACO: Cell<bool> = const { Cell::new(false) };
}

impl Equipe {
    fn blocos(&self, t: &Tarefa) {
        struct Sair;
        impl Drop for Sair {
            fn drop(&mut self) {
                NO_LACO.set(false);
            }
        }
        NO_LACO.set(true);
        let _sair = Sair;
        loop {
            let a = self.proximo.fetch_add(t.grao, SeqCst);
            if a >= t.n {
                return;
            }
            // SAFETY: o laço está aberto ou esta thread está contada em `dentro`; a dona só sai de
            // `rodar` (e deixa `f` morrer) depois que todas saem.
            unsafe { (*t.f)(a..(a + t.grao).min(t.n)) };
        }
    }

    /// Laço da thread dona.
    fn rodar(&self, n: usize, grao: usize, f: Laco<'_>) {
        // SAFETY: só muda o tempo de vida do ponteiro; `rodar` espera todas saírem antes de voltar.
        let f: *const (dyn Fn(Range<usize>) + Sync) = unsafe { std::mem::transmute(f) };
        let t = Tarefa { f, n, grao };
        // SAFETY: laço fechado e ninguém dentro (o fim do laço anterior esperou).
        unsafe { *self.tarefa.get() = Some(t) };
        self.proximo.store(0, SeqCst);
        self.aberta.store(true, SeqCst);
        self.epoca.fetch_add(1, SeqCst);
        // mesmo num pânico deste laço, espera quem está dentro antes de desfazer a pilha
        struct Fechar<'a>(&'a Equipe);
        impl Drop for Fechar<'_> {
            fn drop(&mut self) {
                self.0.aberta.store(false, SeqCst);
                let mut k = 0u32;
                while self.0.dentro.load(SeqCst) != 0 {
                    girar(&mut k);
                }
            }
        }
        let fechar = Fechar(self);
        self.blocos(&t);
        drop(fechar);
        assert!(
            !self.panico.load(SeqCst),
            "pânico numa thread do passo da simulação"
        );
    }

    /// Vida de uma thread ajudante.
    fn ajudar(&self) {
        let mut vista = 0;
        let mut k = 0u32;
        while !self.fim.load(SeqCst) {
            let e = self.epoca.load(SeqCst);
            if e == vista {
                girar(&mut k);
                continue;
            }
            vista = e;
            k = 0;
            self.dentro.fetch_add(1, SeqCst);
            // depois de contada: se o laço ainda está aberto, a dona vai esperar por esta thread
            if self.aberta.load(SeqCst) {
                // SAFETY: laço aberto com esta thread contada: a dona não escreve em `tarefa`.
                if let Some(t) = unsafe { *self.tarefa.get() } {
                    let r =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.blocos(&t)));
                    if r.is_err() {
                        self.panico.store(true, SeqCst);
                    }
                }
            }
            self.dentro.fetch_sub(1, SeqCst);
        }
    }
}

#[inline]
fn girar(k: &mut u32) {
    *k += 1;
    if *k < GIROS {
        std::hint::spin_loop();
    } else {
        std::thread::yield_now();
    }
}

/// Roda `f` com a equipe de pé: os laços dela nesta thread são repartidos sem abrir regiões do rayon.
/// `ativas`: partículas que vão trabalhar, para a equipe ter o tamanho do trabalho.
pub(crate) fn com<R>(ativas: usize, f: impl FnOnce() -> R) -> R {
    // uma thread do pool fica livre para quem usar o rayon no meio
    let threads = rayon::current_num_threads()
        .min(MAXIMO)
        .min(2 + ativas / POR_THREAD);
    if threads < 3 || !ATUAL.get().is_null() {
        return f();
    }
    let e = Equipe {
        threads,
        epoca: AtomicUsize::new(0),
        aberta: AtomicBool::new(false),
        fim: AtomicBool::new(false),
        dentro: AtomicUsize::new(0),
        proximo: AtomicUsize::new(0),
        tarefa: UnsafeCell::new(None),
        panico: AtomicBool::new(false),
    };
    struct Encerrar<'a>(&'a Equipe);
    impl Drop for Encerrar<'_> {
        fn drop(&mut self) {
            ATUAL.set(std::ptr::null());
            self.0.fim.store(true, SeqCst);
        }
    }
    rayon::in_place_scope(|s| {
        for _ in 0..threads - 2 {
            s.spawn(|_| e.ajudar());
        }
        ATUAL.set(&e);
        let _encerrar = Encerrar(&e);
        f()
    })
}

/// Executa `f` sobre as faixas que cobrem `0..n`: na equipe, se houver uma (blocos de `grao`); no
/// rayon, a partir de `min` itens; senão em sequência.
pub(crate) fn faixas(n: usize, min: usize, grao: usize, f: impl Fn(Range<usize>) + Sync + Send) {
    if NO_LACO.get() {
        if n > 0 {
            f(0..n);
        }
        return;
    }
    let e = ATUAL.get();
    if !e.is_null() {
        // SAFETY: `ATUAL` só aponta para a equipe enquanto `com` está na pilha desta thread.
        let e = unsafe { &*e };
        if n > grao {
            // blocos menores que `grao` não compensam; poucos blocos grandes desequilibram
            let bloco = grao.max(n / (e.threads * 8));
            e.rodar(n, bloco, &f);
        } else if n > 0 {
            f(0..n);
        }
    } else if n >= min {
        let bloco = grao.max(n / (rayon::current_num_threads() * 4).max(1));
        (0..n.div_ceil(bloco))
            .into_par_iter()
            .for_each(|k| f(k * bloco..((k + 1) * bloco).min(n)));
    } else if n > 0 {
        f(0..n);
    }
}

/// [`faixas`] por índice.
#[inline]
pub(crate) fn cada(n: usize, min: usize, grao: usize, f: impl Fn(usize) + Sync + Send) {
    faixas(n, min, grao, |r| r.for_each(&f));
}

/// Junta, em ordem de faixa, o que `f` devolve para cada faixa de `grao` itens.
pub(crate) fn juntar<T: Send>(
    n: usize,
    min: usize,
    grao: usize,
    f: impl Fn(Range<usize>, &mut Vec<T>) + Sync + Send,
) -> Vec<T> {
    let q = n.div_ceil(grao);
    let mut partes: Vec<Vec<T>> = Vec::new();
    partes.resize_with(q, Vec::new);
    let p = super::view::SlicePtr::new(&mut partes);
    cada(q, min.div_ceil(grao), 1, |k| {
        // SAFETY: cada faixa escreve só a própria parte.
        f(k * grao..((k + 1) * grao).min(n), unsafe { p.get(k) });
    });
    partes.into_iter().flatten().collect()
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn cada_indice_uma_vez() {
        let soma = com(usize::MAX / 2, || {
            let mut total = 0;
            for n in [0usize, 1, 7, 100, 5000] {
                for _ in 0..200 {
                    let v: Vec<AtomicU64> = (0..n).map(|_| AtomicU64::new(0)).collect();
                    cada(n, 1, 16, |i| {
                        v[i].fetch_add(i as u64 + 1, SeqCst);
                    });
                    assert!(
                        v.iter()
                            .enumerate()
                            .all(|(i, x)| x.load(SeqCst) == i as u64 + 1)
                    );
                    total += n;
                }
            }
            total
        });
        assert_eq!(soma, 200 * 5108);
        let j = com(usize::MAX / 2, || {
            juntar(1000, 1, 37, |r, o| {
                o.extend(r.filter(|x| x % 3 == 0));
            })
        });
        assert_eq!(j, (0..1000).filter(|x| x % 3 == 0).collect::<Vec<_>>());
    }

    #[test]
    #[should_panic(expected = "pânico")]
    fn panico_nao_trava() {
        com(usize::MAX / 2, || {
            cada(1000, 1, 1, |i| assert!(i != 500, "pânico de teste"))
        });
    }
}
