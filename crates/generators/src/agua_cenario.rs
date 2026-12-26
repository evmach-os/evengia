//! Água que só enfeita: uma superfície parada, sem partículas nem física (gerador `agua_cenario`).

use crate::error::GenError;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

/// Parâmetros da água de cenário (RON). O nível é a altura da entidade, e a forma é **uma** das três:
/// `raio`, `tamanho` ou `contorno`, em volta da posição dela.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AguaCenario {
    /// Líquido que dá a cor.
    pub material: String,
    /// Disco deste raio, m (0 = não).
    pub raio: f32,
    /// Retângulo: largura em x e em z, m.
    pub tamanho: Vec2,
    /// Contorno simples (sem se cruzar), em x e z; o `y` não conta.
    pub contorno: Vec<Vec3>,
}

impl Default for AguaCenario {
    fn default() -> Self {
        Self {
            material: "agua".into(),
            raio: 0.0,
            tamanho: Vec2::ZERO,
            contorno: Vec::new(),
        }
    }
}

impl AguaCenario {
    /// Contorno da superfície no plano dela, com a origem na entidade.
    pub fn margem(&self) -> Result<Vec<Vec2>, GenError> {
        let erro = |m: &str| Err(GenError::InvalidParam(m.into()));
        let formas = [
            self.raio != 0.0,
            self.tamanho != Vec2::ZERO,
            !self.contorno.is_empty(),
        ];
        if formas.iter().filter(|f| **f).count() != 1 {
            return erro("a água de cenário pede uma forma: `raio`, `tamanho` ou `contorno`");
        }
        let finito = self.raio.is_finite()
            && self.tamanho.is_finite()
            && self.contorno.iter().all(|p| p.is_finite());
        if !finito || self.raio < 0.0 || self.tamanho.min_element() < 0.0 {
            return erro("medida da água de cenário fora do domínio");
        }
        if self.raio > 0.0 {
            // corda de até uns 6 m na beira
            let n = (self.raio.ceil() as u32).clamp(24, 96);
            return Ok((0..n)
                .map(|k| Vec2::from_angle(TAU * k as f32 / n as f32) * self.raio)
                .collect());
        }
        if self.contorno.is_empty() {
            let m = self.tamanho * 0.5;
            if m.min_element() <= 0.0 {
                return erro("`tamanho` da água de cenário pede as duas medidas");
            }
            return Ok(vec![
                Vec2::new(-m.x, -m.y),
                Vec2::new(m.x, -m.y),
                m,
                Vec2::new(-m.x, m.y),
            ]);
        }
        if self.contorno.len() < 3 {
            return erro("`contorno` da água de cenário pede três pontos ou mais");
        }
        Ok(self.contorno.iter().map(|p| Vec2::new(p.x, p.z)).collect())
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_agua_de_cenario_pede_uma_forma_so() {
        let a = AguaCenario::default();
        assert!(a.margem().is_err(), "sem forma");
        let disco = AguaCenario {
            raio: 420.0,
            ..a.clone()
        };
        let m = disco.margem().expect("disco");
        assert_eq!(m.len(), 96);
        assert!(m.iter().all(|p| (p.length() - 420.0).abs() < 0.01));
        let duas = AguaCenario {
            tamanho: Vec2::ONE,
            ..disco
        };
        assert!(duas.margem().is_err(), "duas formas");
        let caixa = AguaCenario {
            tamanho: Vec2::new(6.0, 2.0),
            ..a.clone()
        };
        assert_eq!(caixa.margem().expect("caixa")[2], Vec2::new(3.0, 1.0));
        let risco = AguaCenario {
            contorno: vec![Vec3::ZERO, Vec3::X],
            ..a
        };
        assert!(risco.margem().is_err(), "dois pontos");
    }
}
