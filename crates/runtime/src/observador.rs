//! Extensão do mundo que só observa: a cada passo, copia para o áudio os eventos que fazem som
//! (físicos, `audio.*`, `music.*`, `dialog.*`, passos). O quadro publicado guarda só os do último
//! passo, e pode haver mais de um passo por quadro da tela. Não muda o mundo, não entra no
//! snapshot (nome vazio) nem no hash; os outros eventos de jogo chegam pela central da `api`.

use crossbeam_channel::{Receiver, Sender, TrySendError};
use game::GameRules;
use std::sync::Arc;
use world::{World, WorldEvent, WorldExtension};

/// Lotes guardados antes de descartar (o áudio lê todo quadro; se travar, perde som, não a
/// simulação).
pub const CAPACIDADE: usize = 512;

/// O som se interessa por este evento.
fn sonoro(e: &WorldEvent) -> bool {
    e.fisica.is_some()
        || matches!(e.tipo.as_str(), "respawn" | "body.step")
        || ["audio.", "music.", "dialog."]
            .iter()
            .any(|p| e.tipo.starts_with(p))
}

/// Eventos sonoros de um passo.
pub type Lote = Vec<WorldEvent>;

/// Extensão observadora.
#[derive(Debug)]
pub struct Observador {
    tx: Sender<Lote>,
}

impl Observador {
    /// Canal novo (o receptor vai para o áudio).
    pub fn canal() -> (Sender<Lote>, Receiver<Lote>) {
        crossbeam_channel::bounded(CAPACIDADE)
    }

    /// Extensão que manda os lotes para `tx`.
    pub fn boxed(tx: Sender<Lote>) -> Box<dyn WorldExtension<GameRules>> {
        Box::new(Self { tx })
    }

    /// Fábrica para os mundos refeitos (troca de cena).
    pub fn fabrica(tx: Sender<Lote>) -> api::ExtensionFactory {
        Arc::new(move || vec![Self::boxed(tx.clone())])
    }
}

impl WorldExtension<GameRules> for Observador {
    fn name(&self) -> &str {
        // vazio: fora do snapshot e do hash (só observa)
        ""
    }

    fn on_events(&mut self, _world: &mut World<GameRules>, eventos: &[WorldEvent]) {
        let lote: Lote = eventos.iter().filter(|e| sonoro(e)).cloned().collect();
        if lote.is_empty() {
            return;
        }
        match self.tx.try_send(lote) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                tracing::debug!("áudio atrasado: lote de eventos descartado");
            }
        }
    }
}
