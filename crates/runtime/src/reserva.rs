//! Memória para o jogo: enquanto ele roda, pede ao motor de IA local que não a ocupe. Tudo numa
//! thread à parte; motor fechado ou que recusa não atrasa nem impede o jogo.

use motor::{Motor, PedidoReserva};
use std::time::Duration;
use tokio::sync::oneshot;

/// Memória da placa e do sistema pedida para o jogo.
const BYTES_VRAM: u64 = 4 << 30;
const BYTES_RAM: u64 = 4 << 30;
/// Espera entre tentativas com o motor fechado.
const TENTAR_DE_NOVO: Duration = Duration::from_secs(60);

/// Reserva em vigor. Soltar libera.
#[derive(Debug)]
pub struct ReservaDaPlaca {
    _parar: oneshot::Sender<()>,
}

impl ReservaDaPlaca {
    /// Pede a reserva na placa `placa` (nome do driver) em segundo plano.
    pub fn pedir(placa: String) -> Option<Self> {
        let (tx, rx) = oneshot::channel();
        let r = std::thread::Builder::new()
            .name("evengia-reserva-ia".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match rt {
                    Ok(rt) => rt.block_on(async {
                        tokio::select! {
                            _ = rx => {}
                            () = manter(placa) => {}
                        }
                    }),
                    Err(e) => tracing::debug!("reserva de memória: {e}"),
                }
            });
        match r {
            Ok(_) => Some(Self { _parar: tx }),
            Err(e) => {
                tracing::debug!("reserva de memória: {e}");
                None
            }
        }
    }
}

async fn manter(placa: String) {
    let motor = Motor::novo();
    let pedido = PedidoReserva {
        cliente: "evengia-runtime".into(),
        placa,
        bytes_vram: BYTES_VRAM,
        bytes_ram: BYTES_RAM,
    };
    loop {
        match motor.reservar_placa(pedido.clone()).await {
            Ok(_reserva) => {
                tracing::info!("motor de IA: memória reservada para o jogo");
                // vale enquanto existir e se refaz sozinha
                std::future::pending::<()>().await;
            }
            Err(e) => tracing::debug!("motor de IA: sem reserva de memória ({e})"),
        }
        tokio::time::sleep(TENTAR_DE_NOVO).await;
    }
}
