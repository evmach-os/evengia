//! Leitura de estados salvos por versões anteriores.
//!
//! O estado binário (postcard) não guarda nomes de campo: um campo novo no meio dele desalinha tudo o que
//! vem depois. Quem lê um estado antigo põe a leitura dentro de [`lendo`] com a versão em que ele foi
//! salvo, e cada campo mais novo que ela usa um leitor que não consome nada e devolve o valor de antes
//! (`#[serde(deserialize_with = "crate::formato::...")]`). Vale para o que estiver aninhado, em qualquer
//! crate, e não muda a leitura de RON e JSON, que usam a versão atual.

use crate::SIM_FORMAT_VERSION;
use glam::Mat3;
use serde::{Deserialize, Deserializer};
use std::cell::Cell;

/// Versão mais antiga da simulação que ainda se lê.
pub const SIM_FORMAT_MINIMO: u32 = 2;

thread_local! {
    static LENDO: Cell<u32> = const { Cell::new(SIM_FORMAT_VERSION) };
}

/// Versão da simulação do estado que esta thread está lendo (a atual, fora de [`lendo`]).
pub fn versao_lida() -> u32 {
    LENDO.get()
}

/// Roda `ler` numa leitura de estado salvo com a versão `versao` da simulação.
pub fn lendo<T>(versao: u32, ler: impl FnOnce() -> T) -> T {
    struct Volta(u32);
    impl Drop for Volta {
        fn drop(&mut self) {
            LENDO.set(self.0);
        }
    }
    let _volta = Volta(LENDO.replace(versao));
    ler()
}

/// Campo que nasceu na versão 3: num estado anterior, o valor padrão.
pub fn novo_na_3<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    if versao_lida() < 3 {
        Ok(T::default())
    } else {
        T::deserialize(d)
    }
}

/// Campo que nasceu na versão 4: num estado anterior, o valor padrão.
pub(crate) fn novo_na_4<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    if versao_lida() < 4 {
        Ok(T::default())
    } else {
        T::deserialize(d)
    }
}

/// Matriz que nasceu na versão 3: num estado anterior, zero (o padrão do tipo é a identidade).
pub(crate) fn matriz_nova_na_3<'de, D: Deserializer<'de>>(d: D) -> Result<Mat3, D::Error> {
    if versao_lida() < 3 {
        Ok(Mat3::ZERO)
    } else {
        Mat3::deserialize(d)
    }
}

/// `MaterialParams::wettability`, que nasceu na versão 3 com padrão diferente de zero.
pub(crate) fn molhabilidade<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    if versao_lida() < 3 {
        Ok(crate::MaterialParams::default().wettability)
    } else {
        f32::deserialize(d)
    }
}
