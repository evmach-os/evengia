//! Ouvinte e espacialização: atenuação por distância, pan estéreo e filtro de oclusão.

use crate::dsp::pan_potencia_constante;
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Ouvinte (normalmente a câmera ou a cabeça do jogador). Y para cima, mão direita; sem
/// rotação o ouvinte olha para -Z e a direita dele é +X.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listener {
    /// Posição, m.
    pub posicao: Vec3,
    /// Orientação.
    pub orientacao: Quat,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            posicao: Vec3::ZERO,
            orientacao: Quat::IDENTITY,
        }
    }
}

impl Listener {
    /// Novo ouvinte.
    pub fn new(posicao: Vec3, orientacao: Quat) -> Self {
        Self {
            posicao,
            orientacao,
        }
    }

    /// Ouvinte em `posicao` olhando para `alvo`, com Y para cima.
    pub fn olhando_para(posicao: Vec3, alvo: Vec3) -> Self {
        let frente = (alvo - posicao).try_normalize().unwrap_or(Vec3::NEG_Z);
        let mut direita = frente.cross(Vec3::Y);
        if direita.length_squared() < 1e-8 {
            direita = Vec3::X;
        }
        let direita = direita.normalize();
        let cima = direita.cross(frente).normalize();
        let m = Mat3::from_cols(direita, cima, -frente);
        Self {
            posicao,
            orientacao: Quat::from_mat3(&m).normalize(),
        }
    }

    /// Direção para onde o ouvinte olha.
    pub fn frente(&self) -> Vec3 {
        self.orientacao * Vec3::NEG_Z
    }

    /// Direção à direita do ouvinte.
    pub fn direita(&self) -> Vec3 {
        self.orientacao * Vec3::X
    }
}

/// Parâmetros de espacialização.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigEspacial {
    /// Até esta distância (m) não há atenuação.
    pub distancia_referencia: f32,
    /// A partir desta distância (m) o som é inaudível (rampa nos últimos 20%).
    pub distancia_maxima: f32,
    /// Fator de queda (1 = inverso da distância, como no mundo real).
    pub rolloff: f32,
    /// Corte (Hz) aplicado a sons atrás do ouvinte (abafamento leve da cabeça); 0 desliga.
    pub corte_traseiro_hz: f32,
    /// Atenuação (0..1) aplicada quando a oclusão é total.
    pub atenuacao_oclusao: f32,
    /// Largura do pan (0 = mono, 1 = fonte lateral só num ouvido). Abaixo de 1 imita a sombra
    /// da cabeça: uma fonte totalmente à esquerda ainda chega, mais baixa, ao ouvido direito.
    pub largura_pan: f32,
}

impl Default for ConfigEspacial {
    fn default() -> Self {
        Self {
            distancia_referencia: 1.5,
            distancia_maxima: 80.0,
            rolloff: 1.0,
            corte_traseiro_hz: 9000.0,
            atenuacao_oclusao: 0.6,
            largura_pan: 0.8,
        }
    }
}

/// Resultado da espacialização de uma fonte.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Espacializacao {
    /// Ganho total (distância × oclusão).
    pub ganho: f32,
    /// Ganho do canal esquerdo (pan de potência constante, sem o `ganho`).
    pub esquerdo: f32,
    /// Ganho do canal direito.
    pub direito: f32,
    /// Corte do passa-baixa (Hz); acima de 18 kHz equivale a sem filtro.
    pub corte_hz: f32,
    /// Distância até o ouvinte, m.
    pub distancia: f32,
}

impl ConfigEspacial {
    /// Ganho de distância (modelo inverso com referência e corte suave no máximo).
    pub fn ganho_distancia(&self, d: f32) -> f32 {
        let r = self.distancia_referencia.max(0.01);
        let mut g = if d <= r {
            1.0
        } else {
            r / (r + self.rolloff.max(0.0) * (d - r))
        };
        let max = self.distancia_maxima.max(r * 1.01);
        let inicio_rampa = max * 0.8;
        if d >= max {
            g = 0.0;
        } else if d > inicio_rampa {
            g *= (max - d) / (max - inicio_rampa);
        }
        g
    }

    /// Espacializa uma fonte em `pos` para o `ouvinte`, com `oclusao` em 0..1.
    pub fn calcular(&self, ouvinte: &Listener, pos: Vec3, oclusao: f32) -> Espacializacao {
        let rel = pos - ouvinte.posicao;
        let d = rel.length();
        let local = ouvinte.orientacao.inverse() * rel;
        let mut pan = if d > 1e-4 {
            (local.x / d).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        // Perto demais da cabeça o pan perde sentido: centraliza suavemente.
        pan *= (d / 0.5).clamp(0.0, 1.0) * self.largura_pan.clamp(0.0, 1.0);
        let (esquerdo, direito) = pan_potencia_constante(pan);
        let oc = oclusao.clamp(0.0, 1.0);
        let ganho = self.ganho_distancia(d) * (1.0 - self.atenuacao_oclusao.clamp(0.0, 1.0) * oc);
        let mut corte = 20_000.0f32;
        if self.corte_traseiro_hz > 0.0 && d > 1e-4 {
            // -local.z é "para frente"; atrás (frente < 0) o corte cai até corte_traseiro_hz.
            let frente = -local.z / d;
            if frente < 0.0 {
                let t = (-frente).clamp(0.0, 1.0);
                corte = corte + (self.corte_traseiro_hz - corte) * t;
            }
        }
        // Distância também tira agudos (absorção do ar), suave.
        corte = corte.min(20_000.0 / (1.0 + d / 120.0));
        if oc > 0.0 {
            // Oclusão total abafa até ~500 Hz.
            let alvo = 500.0;
            corte = corte * (alvo / corte).powf(oc);
        }
        Espacializacao {
            ganho,
            esquerdo,
            direito,
            corte_hz: corte,
            distancia: d,
        }
    }
}
