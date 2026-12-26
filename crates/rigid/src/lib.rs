//! Física rígida sobre o Rapier 0.36: corpos, colisores, juntas, consultas, personagem cinemático e
//! veículo por raios, em 3D e 2D pela mesma API.
//!
//! - [`MundoRigido`]: o mundo. Corpos têm número próprio ([`CorpoId`]), nunca reaproveitado; os
//!   eventos do passo saem ordenados e o estado inteiro é serializável, então snapshot e replay
//!   continuam bit a bit.
//! - [`Personagem`]: cápsula cinemática com gravidade, pulo, rampa, degrau, agachar e nado.
//! - [`Veiculo`]: chassi dinâmico com suspensão, tração, freio e aderência por raios.
//!
//! - [`campo`]: distância com sinal em grade de uma malha, para o `Sim` colidir com formas ocas.
//!
//! O crate não conhece cenas nem partículas; quem liga os dois mundos é a extensão `rigidos` do
//! `world`. Contrato: docs/CONTRACTS.md.

#![warn(missing_docs)]

mod antigo;
mod batida;
pub mod campo;
mod mundo;
mod personagem;
mod tipos;
mod veiculo;

mod d3 {
    pub(crate) use rapier3d as rp;
    pub(crate) mod tipos {
        pub(crate) use crate::tipos::*;
    }
    #[path = "../conv3.rs"]
    mod conv;
    #[path = "../nucleo.rs"]
    mod nucleo;
    pub(crate) use nucleo::{Nucleo, forma_valida};
}

// o núcleo é o mesmo arquivo nas duas dimensões, de propósito
#[allow(clippy::duplicate_mod)]
mod d2 {
    pub(crate) use rapier2d as rp;
    pub(crate) mod tipos {
        pub(crate) use crate::tipos::*;
    }
    #[path = "../conv2.rs"]
    mod conv;
    #[path = "../nucleo.rs"]
    mod nucleo;
    pub(crate) use nucleo::{Nucleo, forma_valida};
}

pub use antigo::MundoDaVersao1;
pub use mundo::{MundoRigido, PASSO_MAX_S, subpassos};
pub use personagem::{EntradaPersonagem, EventosPersonagem, ParamsPersonagem, Personagem};
pub use tipos::*;
pub use veiculo::{EntradaVeiculo, EstadoRoda, ParamsRoda, ParamsVeiculo, Veiculo};
