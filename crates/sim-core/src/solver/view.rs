//! Vista de escrita concorrente das partículas para as fases por cor.
//!
//! Restrições da mesma cor não compartilham partículas não fixas (coloração), e partículas fixas
//! nunca são escritas (posição, dano e pedido de acordar são guardados por `is_fixed`). Por
//! isso as restrições de uma cor podem ser resolvidas em paralelo escrevendo direto nos arrays
//! — o resultado é idêntico bit a bit ao da resolução sequencial, em qualquer número de
//! threads. Esta vista guarda ponteiros crus para os arrays e só é usada dentro dessas fases.

use crate::particle::{ParticleFlags, Particles};
use glam::Vec3;

/// Ponteiros para os arrays de partículas usados pelas restrições.
#[derive(Clone, Copy)]
pub(crate) struct PView {
    pos: *mut Vec3,
    damage: *mut f32,
    wake: *mut bool,
    prev: *const Vec3,
    vel: *const Vec3,
    radius: *const f32,
    flags: *const ParticleFlags,
    inv_mass: *const f32,
    w: *const f32,
    kind: *const u8,
    len: usize,
}

// SAFETY: a vista só é compartilhada entre threads nas fases por cor, em que cada índice de
// partícula não fixa é escrito por no máximo uma restrição e nenhum índice escrito é lido por
// outra restrição da mesma cor (ver a documentação do módulo).
unsafe impl Send for PView {}
// SAFETY: idem.
unsafe impl Sync for PView {}

impl PView {
    /// Cria a vista. Os arrays não podem ser usados por outro caminho enquanto ela existir.
    pub(crate) fn new(p: &mut Particles, w: &[f32], kind: &[u8], wake: &mut [bool]) -> Self {
        let len = p.pos.len();
        debug_assert!(w.len() >= len && kind.len() >= len && wake.len() >= len);
        Self {
            pos: p.pos.as_mut_ptr(),
            damage: p.damage.as_mut_ptr(),
            wake: wake.as_mut_ptr(),
            prev: p.prev.as_ptr(),
            vel: p.vel.as_ptr(),
            radius: p.radius.as_ptr(),
            flags: p.flags.as_ptr(),
            inv_mass: p.inv_mass.as_ptr(),
            w: w.as_ptr(),
            kind: kind.as_ptr(),
            len,
        }
    }

    /// Posição.
    ///
    /// # Safety
    /// `i < len` e nenhuma outra thread escrevendo `i` ao mesmo tempo.
    #[inline]
    pub(crate) unsafe fn pos(&self, i: usize) -> Vec3 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama.
        unsafe { *self.pos.add(i) }
    }

    /// Soma à posição.
    ///
    /// # Safety
    /// `i < len` e só esta thread acessa `i` agora.
    #[inline]
    pub(crate) unsafe fn add_pos(&self, i: usize, d: Vec3) {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama. Partículas sem massa efetiva (fixas podem estar em
        // várias restrições da cor) nunca são escritas.
        unsafe {
            if *self.w.add(i) > 0.0 {
                *self.pos.add(i) += d;
            }
        }
    }

    /// Posição no início do subpasso.
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn prev(&self, i: usize) -> Vec3 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; `prev` não é escrito nas fases por cor.
        unsafe { *self.prev.add(i) }
    }

    /// Velocidade prevista.
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn vel(&self, i: usize) -> Vec3 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; `vel` não é escrito nas fases por cor.
        unsafe { *self.vel.add(i) }
    }

    /// Raio.
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn radius(&self, i: usize) -> f32 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; o raio não muda no passo.
        unsafe { *self.radius.add(i) }
    }

    /// Dano.
    ///
    /// # Safety
    /// `i < len` e nenhuma outra thread escrevendo `i`.
    #[inline]
    pub(crate) unsafe fn damage(&self, i: usize) -> f32 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama.
        unsafe { *self.damage.add(i) }
    }

    /// Soma dano (nunca em partículas fixas, que podem estar em várias restrições da cor).
    ///
    /// # Safety
    /// `i < len` e só esta thread acessa `i` se ela não for fixa.
    #[inline]
    pub(crate) unsafe fn add_damage(&self, i: usize, amount: f32) {
        // SAFETY: garantido por quem chama.
        unsafe {
            if !self.fixed(i) {
                let d = self.damage.add(i);
                *d = (*d + amount).min(1.0);
            }
        }
    }

    /// Classes (bits `K_*`) das partículas dadas, juntas; índices fora da lista não contam.
    #[inline]
    pub(crate) fn classes(&self, ids: &[u32]) -> u8 {
        (ids.iter().filter(|&&i| (i as usize) < self.len)).fold(0, |k, &i| {
            // SAFETY: índice conferido; a classe não muda no passo.
            k | unsafe { self.kind(i as usize) }
        })
    }

    /// Partícula fixa para a coloração (ver `solver::is_fixed`).
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn fixed(&self, i: usize) -> bool {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; marcadores e massa não mudam nas fases por cor.
        unsafe { super::is_fixed(*self.flags.add(i), *self.inv_mass.add(i)) }
    }

    /// A partícula `i` está viva.
    ///
    /// # Safety
    /// Nenhuma (confere o limite).
    #[inline]
    pub(crate) unsafe fn alive(&self, i: u32) -> bool {
        let k = i as usize;
        // SAFETY: índice conferido; marcadores não mudam nas fases por cor.
        k < self.len && unsafe { !(*self.flags.add(k)).contains(ParticleFlags::DEAD) }
    }

    /// Inverso de massa efetivo do passo.
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn w(&self, i: usize) -> f32 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; só leitura.
        unsafe { *self.w.add(i) }
    }

    /// Classe da partícula no passo.
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn kind(&self, i: usize) -> u8 {
        debug_assert!(i < self.len);
        // SAFETY: garantido por quem chama; só leitura.
        unsafe { *self.kind.add(i) }
    }

    /// Pede para acordar (só partículas não fixas).
    ///
    /// # Safety
    /// `i < len`.
    #[inline]
    pub(crate) unsafe fn set_wake(&self, i: usize) {
        // SAFETY: garantido por quem chama.
        unsafe {
            if !self.fixed(i) {
                // várias restrições de uma sobra podem pedir pela mesma partícula
                std::sync::atomic::AtomicBool::from_ptr(self.wake.add(i))
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

/// Ponteiro cru para um array de itens acessados por índice disjunto entre threads.
#[derive(Clone, Copy)]
pub(crate) struct SlicePtr<T> {
    ptr: *mut T,
    len: usize,
}

// SAFETY: cada índice é acessado por no máximo uma thread (garantido por quem usa).
unsafe impl<T: Send> Send for SlicePtr<T> {}
// SAFETY: idem.
unsafe impl<T: Send> Sync for SlicePtr<T> {}

impl<T> SlicePtr<T> {
    /// Ponteiro para o slice inteiro.
    pub(crate) fn new(s: &mut [T]) -> Self {
        Self {
            ptr: s.as_mut_ptr(),
            len: s.len(),
        }
    }

    /// Cópia do item `i`.
    ///
    /// # Safety
    /// `i < len` e nenhuma referência mutável ao item viva ao mesmo tempo.
    #[inline]
    pub(crate) unsafe fn ler(&self, i: usize) -> T
    where
        T: Copy,
    {
        assert!(i < self.len, "índice fora do slice");
        // SAFETY: limite conferido; ausência de escrita garantida por quem chama.
        unsafe { *self.ptr.add(i) }
    }

    /// Referência mutável ao item `i`.
    ///
    /// # Safety
    /// `i < len` e nenhuma outra referência ao item `i` viva ao mesmo tempo.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn get(&self, i: usize) -> &mut T {
        assert!(i < self.len, "índice fora do slice");
        // SAFETY: limite conferido; exclusividade garantida por quem chama.
        unsafe { &mut *self.ptr.add(i) }
    }
}

impl<T> SlicePtr<T> {
    /// Sub-slice mutável `[start, start + len)`.
    ///
    /// # Safety
    /// Nenhuma outra referência a itens da faixa viva ao mesmo tempo.
    #[inline]
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn slice(&self, start: usize, len: usize) -> &mut [T] {
        assert!(start + len <= self.len, "faixa fora do slice");
        // SAFETY: limite conferido; exclusividade garantida por quem chama.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.add(start), len) }
    }
}
