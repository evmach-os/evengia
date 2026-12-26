//! Roteiros de verificação de cada projeto de exemplo.

pub mod criatura;
pub mod eras;
pub mod fase_2d;
pub mod fase_3d;
pub mod humano;
pub mod mundo_aberto;
pub mod vale_v1;

/// Resultado de uma conferência.
pub struct Checagem {
    /// Passou.
    pub ok: bool,
    /// O que foi conferido (com os números).
    pub texto: String,
}

/// Conferência.
pub fn checa(ok: bool, texto: impl Into<String>) -> Checagem {
    Checagem {
        ok,
        texto: texto.into(),
    }
}

/// Título de etapa.
pub fn etapa(t: &str) {
    println!("\n  -- {t} --");
}
