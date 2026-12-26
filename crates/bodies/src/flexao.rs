//! Flexão dos joelhos no pulo: dobra antes de saltar, estica ao sair e amortece a queda.

use serde::{Deserialize, Serialize};

/// Preparo do pulo de quem não diz outro, s.
pub const PREPARO_S: f32 = 0.1;
/// Quanto leva para esticar as pernas ao sair do chão, s.
const SAIDA_S: f32 = 0.08;
/// Na queda: até o mais fundo e até ficar de pé, s.
const POUSO_S: (f32, f32) = (0.07, 0.28);
/// Velocidade de queda em que a flexão começa e em que é a maior, m/s.
const QUEDA: (f32, f32) = (1.5, 9.0);

/// O que os joelhos estão fazendo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Fase {
    /// Nada.
    #[default]
    Parada,
    /// Dobrando para saltar.
    Preparo,
    /// Esticando, já no ar.
    Saida,
    /// Amortecendo a queda, com esta parte da maior flexão, 0..1.
    Pouso(f32),
}

/// Flexão dos joelhos de um corpo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flexao {
    /// Fase.
    pub fase: Fase,
    /// Tempo nela, s.
    pub t: f32,
}

fn suave(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

impl Flexao {
    /// Entra numa fase.
    pub fn entrar(&mut self, fase: Fase) {
        *self = Self { fase, t: 0.0 };
    }

    /// Tocou o chão a `queda` m/s. Descer um degrau não dobra os joelhos.
    pub fn pousar(&mut self, queda: f32) {
        let a = ((queda - QUEDA.0) / (QUEDA.1 - QUEDA.0)).clamp(0.0, 1.0);
        self.entrar(if a > 0.0 {
            Fase::Pouso(a)
        } else {
            Fase::Parada
        });
    }

    /// Passa o tempo. O preparo só acaba quando o corpo salta.
    pub fn avancar(&mut self, dt: f32) {
        self.t += dt;
        let fim = match self.fase {
            Fase::Parada => 0.0,
            Fase::Preparo => return,
            Fase::Saida => SAIDA_S,
            Fase::Pouso(_) => POUSO_S.1,
        };
        if self.t >= fim {
            *self = Self::default();
        }
    }

    /// Quanto os joelhos estão dobrados agora, 0..1, com um preparo de `preparo` s.
    pub fn fundo(&self, preparo: f32) -> f32 {
        match self.fase {
            Fase::Parada => 0.0,
            Fase::Preparo => suave(self.t / preparo.max(1e-3)),
            Fase::Saida => 1.0 - suave(self.t / SAIDA_S),
            Fase::Pouso(a) => {
                let (desce, fim) = POUSO_S;
                a * if self.t < desce {
                    suave(self.t / desce)
                } else {
                    1.0 - suave((self.t - desce) / (fim - desce))
                }
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn dobra_estica_e_volta_a_zero() {
        for dt in [1.0 / 60.0, 1.0 / 240.0] {
            let mut f = Flexao::default();
            f.entrar(Fase::Preparo);
            for _ in 0..(PREPARO_S / dt).round() as u32 {
                f.avancar(dt);
            }
            assert!((f.fundo(PREPARO_S) - 1.0).abs() < 1e-3);
            f.entrar(Fase::Saida);
            assert_eq!(f.fundo(PREPARO_S), 1.0);
            for _ in 0..(0.5 / dt) as u32 {
                f.avancar(dt);
            }
            assert_eq!(f, Flexao::default());
        }
    }

    #[test]
    fn a_queda_dobra_na_medida_da_velocidade() {
        let fundo = |v: f32| {
            let mut f = Flexao::default();
            f.pousar(v);
            (0..40).fold(0.0f32, |m, _| {
                f.avancar(0.01);
                m.max(f.fundo(PREPARO_S))
            })
        };
        assert_eq!(fundo(1.0), 0.0);
        assert!(fundo(3.0) > 0.0 && fundo(3.0) < fundo(6.0) && fundo(6.0) < fundo(9.0));
        assert_eq!(fundo(30.0), fundo(9.0));
    }
}
