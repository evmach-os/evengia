//! O que salta de um material quando algo pisa ou bate nele. Só o desenho lê: nada daqui chega à simulação.

use crate::def::MaterialDef;
use serde::{Deserialize, Serialize};
use sim_core::Phase;

/// Jeito do respingo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TipoRespingo {
    /// Não levanta nada.
    Nenhum,
    /// Gotas e coroa.
    Gotas,
    /// Borrifo grosso, baixo e pesado.
    Lama,
    /// Grãos que saltam e caem.
    Graos,
    /// Poeira que fica no ar, com alguns torrões.
    Poeira,
    /// Pó branco e flocos.
    Neve,
    /// Folhas e capim cortado que flutuam.
    Folhas,
    /// Lascas compridas.
    Lascas,
    /// Faíscas.
    Faiscas,
    /// Pó fino e pedrisco.
    Po,
    /// Cacos transparentes.
    Cacos,
}

/// Seção `respingo` do material. Não vai no snapshot: vale a do projeto aberto, pelo nome.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RespingoDef {
    /// Jeito (`None` = o que combina com a fase, o som e o grão do material).
    pub tipo: Option<TipoRespingo>,
    /// Quantidade em relação à normal (0 = nada).
    pub quantidade: f32,
    /// Altura em relação à normal.
    pub altura: f32,
    /// Cor (sRGB); `None` = a do material.
    pub cor: Option<[f32; 3]>,
}

impl Default for RespingoDef {
    fn default() -> Self {
        Self {
            tipo: None,
            quantidade: 1.0,
            altura: 1.0,
            cor: None,
        }
    }
}

impl MaterialDef {
    /// O que salta deste material.
    pub fn tipo_do_respingo(&self) -> TipoRespingo {
        use TipoRespingo as T;
        if let Some(t) = self.respingo.tipo {
            return t;
        }
        match self.physics.default_phase {
            Phase::Gas => return T::Nenhum,
            Phase::Liquid => {
                return if self.visual.emissive > 0.0 {
                    // lava
                    T::Faiscas
                } else if self.name == "sangue" {
                    // tem regra própria, com a escolha do jogador
                    T::Nenhum
                } else if self.sound == "agua" {
                    T::Gotas
                } else {
                    T::Lama
                };
            }
            Phase::Solid => {}
        }
        match self.sound.as_str() {
            "areia" => T::Graos,
            "neve" => T::Neve,
            "folha" => T::Folhas,
            "terra" => T::Poeira,
            // plástico soa como madeira, mas não tem fibra que beba água
            "madeira" if self.physics.water_absorption > 0.1 => T::Lascas,
            "metal" => T::Faiscas,
            "pedra" => T::Po,
            "vidro" | "gelo" => T::Cacos,
            _ => T::Nenhum,
        }
    }
}
