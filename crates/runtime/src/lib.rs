//! Parte do runtime que outros programas usam: o protocolo do canal de controle do jogo
//! ([`controle`]) a escuta da mistura de áudio ([`escuta`]) e o
//! ritmo dos quadros ([`tela`]). A janela do jogo fica no
//! executável `evengia-runtime` (feature `jogo`).

#![warn(missing_docs)]

#[cfg(feature = "painel")]
pub mod acoes;
pub mod apertos;
pub mod controle;
pub mod escuta;
#[cfg(feature = "painel")]
pub mod lugar;
#[cfg(feature = "painel")]
pub mod stats;
pub mod tela;
