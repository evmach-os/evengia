//! Sinal de cancelamento, compartilhado entre quem pede e quem executa.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Sinal de cancelamento de um pedido (clonável; cancelar vale para todos os clones).
#[derive(Clone, Debug, Default)]
pub struct Cancelamento {
    inner: Arc<CancelInner>,
}

#[derive(Debug, Default)]
struct CancelInner {
    flag: AtomicBool,
    notify: tokio::sync::Notify,
}

impl Cancelamento {
    /// Novo sinal, não cancelado.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancela.
    pub fn cancelar(&self) {
        self.inner.flag.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    /// Já foi cancelado.
    pub fn cancelado(&self) -> bool {
        self.inner.flag.load(Ordering::SeqCst)
    }

    /// Espera o cancelamento.
    pub async fn esperar(&self) {
        loop {
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.cancelado() {
                return;
            }
            notified.await;
        }
    }
}
