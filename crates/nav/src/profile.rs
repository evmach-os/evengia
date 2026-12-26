//! Perfil do agente que navega: tamanho, passo, inclinação, nado, calor e pulo.

use serde::{Deserialize, Serialize};

/// Parâmetros físicos de quem anda (NPC, companheiro, animal, agente de IA). O mesmo campo de
/// navegação serve a vários perfis: as células guardam só dados físicos, e o perfil decide o que
/// é passável e quanto custa no momento da busca.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentProfile {
    /// Nome do perfil (aparece em erros e relatórios).
    pub nome: String,
    /// Raio do corpo, m (folga lateral exigida em volta das paredes).
    pub raio: f32,
    /// Altura do corpo, m (vão livre mínimo acima do piso).
    pub altura: f32,
    /// Maior degrau vencido andando, m.
    pub altura_passo: f32,
    /// Inclinação máxima andável, rad.
    pub inclinacao_max: f32,
    /// Maior queda aceita ao descer de um degrau ou borda, m.
    pub queda_max: f32,
    /// Sabe nadar (atravessa água funda com custo de nado).
    pub nada: bool,
    /// Profundidade de líquido atravessada andando, m (acima disso só nadando).
    pub profundidade_vau: f32,
    /// Temperatura suportada sem dano, °C (acima disso a célula fica muito cara).
    pub tolerancia_calor: f32,
    /// Altura máxima de pulo, m (ligações de pulo no modo 2D).
    pub pulo_altura: f32,
    /// Distância horizontal máxima de pulo, m (modo 2D).
    pub pulo_distancia: f32,
    /// Velocidade de caminhada em terreno normal, m/s (tempo estimado = custo / velocidade).
    pub velocidade: f32,
}

impl Default for AgentProfile {
    fn default() -> Self {
        Self::humano()
    }
}

impl AgentProfile {
    /// Adulto humano que não nada: raio 0,3 m, altura 1,75 m, degrau 0,4 m, 40°.
    pub fn humano() -> Self {
        Self {
            nome: "humano".to_string(),
            raio: 0.3,
            altura: 1.75,
            altura_passo: 0.4,
            inclinacao_max: 40f32.to_radians(),
            queda_max: 2.0,
            nada: false,
            profundidade_vau: 0.6,
            tolerancia_calor: 60.0,
            pulo_altura: 1.2,
            pulo_distancia: 3.0,
            velocidade: 1.4,
        }
    }

    /// Humano que nada.
    pub fn nadador() -> Self {
        Self {
            nome: "nadador".to_string(),
            nada: true,
            ..Self::humano()
        }
    }

    /// Bombeiro com roupa de proteção: atravessa calor até 500 °C.
    pub fn bombeiro() -> Self {
        Self {
            nome: "bombeiro".to_string(),
            tolerancia_calor: 500.0,
            ..Self::humano()
        }
    }

    /// Animal pequeno (raposa, cão): baixo, ágil em encostas, atravessa vãos estreitos.
    pub fn animal_pequeno() -> Self {
        Self {
            nome: "animal_pequeno".to_string(),
            raio: 0.2,
            altura: 0.5,
            altura_passo: 0.3,
            inclinacao_max: 50f32.to_radians(),
            queda_max: 1.5,
            nada: true,
            profundidade_vau: 0.25,
            tolerancia_calor: 50.0,
            pulo_altura: 0.8,
            pulo_distancia: 2.0,
            velocidade: 3.0,
        }
    }

    /// Personagem de plataforma 2D: pulos altos e longos.
    pub fn plataforma() -> Self {
        Self {
            nome: "plataforma".to_string(),
            raio: 0.25,
            altura: 1.2,
            altura_passo: 0.3,
            inclinacao_max: 45f32.to_radians(),
            queda_max: 6.0,
            nada: false,
            profundidade_vau: 0.5,
            tolerancia_calor: 60.0,
            pulo_altura: 2.2,
            pulo_distancia: 4.0,
            velocidade: 4.0,
        }
    }

    /// Maior subida aceita andando numa distância horizontal `d`: o degrau ou a rampa na
    /// inclinação máxima, o que for maior.
    pub fn subida_max(&self, d: f32) -> f32 {
        self.altura_passo
            .max(d * self.inclinacao_max.min(1.55).tan())
    }

    /// Maior descida aceita andando numa distância horizontal `d`.
    pub fn descida_max(&self, d: f32) -> f32 {
        self.subida_max(d).max(self.queda_max)
    }
}
