//! Montagem fora da thread do quadro: cada pedido tem uma chave (o que é) e uma assinatura (de que
//! estado); quem pede segue com o que tinha até o resultado chegar.

use crate::tarefas::Vez;
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

type Resultado<T> = (u64, u64, Option<T>);

/// Fila de montagens de um tipo.
pub(crate) struct Oficina<T> {
    tx: Sender<Resultado<T>>,
    rx: Receiver<Resultado<T>>,
    em_voo: BTreeSet<u64>,
    /// Pedidos que quebraram: não são refeitos com a mesma assinatura.
    falhas: BTreeMap<u64, u64>,
    /// Quantas já terminaram.
    feitas: usize,
}

impl<T> Default for Oficina<T> {
    fn default() -> Self {
        let (tx, rx) = unbounded();
        Self {
            tx,
            rx,
            em_voo: BTreeSet::new(),
            falhas: BTreeMap::new(),
            feitas: 0,
        }
    }
}

impl<T: Send + 'static> Oficina<T> {
    /// Montagens em andamento.
    pub(crate) fn em_andamento(&self) -> usize {
        self.em_voo.len()
    }

    /// Montagens terminadas desde o começo.
    pub(crate) fn feitas(&self) -> usize {
        self.feitas
    }

    /// Esta montagem quebrou e não será refeita.
    pub(crate) fn falhou(&self, chave: u64, assinatura: u64) -> bool {
        self.falhas.get(&chave) == Some(&assinatura)
    }

    /// Manda montar. Com um pedido da mesma chave em andamento, não faz nada (`false`): o próximo
    /// quadro pede de novo se o resultado não servir.
    pub(crate) fn pedir(
        &mut self,
        chave: u64,
        assinatura: u64,
        montar: impl FnOnce() -> T + Send + 'static,
    ) -> bool {
        self.pedir_na_vez(Vez::Perto, chave, assinatura, montar)
    }

    /// Como [`Self::pedir`], na vez dada.
    pub(crate) fn pedir_na_vez(
        &mut self,
        vez: Vez,
        chave: u64,
        assinatura: u64,
        montar: impl FnOnce() -> T + Send + 'static,
    ) -> bool {
        if self.em_voo.contains(&chave) || self.falhou(chave, assinatura) {
            return false;
        }
        self.em_voo.insert(chave);
        let tx = self.tx.clone();
        crate::tarefas::montar_na_vez(vez, move || {
            let r = catch_unwind(AssertUnwindSafe(montar)).ok();
            // quem pediu pode ter sido descartado
            let _ = tx.send((chave, assinatura, r));
        });
        true
    }

    /// Resultados prontos: (chave, assinatura, resultado). Com `esperar`, todos os pedidos.
    pub(crate) fn colher(&mut self, esperar: bool) -> Vec<(u64, u64, T)> {
        let mut out = Vec::new();
        while !self.em_voo.is_empty() {
            let r = if esperar {
                self.rx.recv().ok()
            } else {
                self.rx.try_recv().ok()
            };
            let Some((chave, assinatura, r)) = r else {
                break;
            };
            self.em_voo.remove(&chave);
            self.feitas += 1;
            match r {
                Some(t) => out.push((chave, assinatura, t)),
                None => {
                    tracing::error!("a montagem de uma malha falhou");
                    self.falhas.insert(chave, assinatura);
                }
            }
        }
        // a ordem de chegada varia; a de aplicação, não
        out.sort_by_key(|(c, a, _)| (*c, *a));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_pedido_por_chave_e_falha_nao_repete() {
        let mut o: Oficina<u32> = Oficina::default();
        assert!(o.pedir(1, 10, || 5));
        assert!(!o.pedir(1, 11, || 6));
        assert!(o.pedir(2, 1, || panic!("montagem com defeito")));
        assert_eq!(o.colher(true), vec![(1, 10, 5)]);
        assert_eq!(o.em_andamento(), 0);
        assert!(!o.pedir(2, 1, || 7));
        assert!(o.pedir(2, 2, || 8));
        assert_eq!(o.colher(true), vec![(2, 2, 8)]);
    }
}
