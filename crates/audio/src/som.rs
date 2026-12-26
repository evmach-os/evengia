//! Pedido de um som por amostra: posição, volume, tom, canal, laço e chave para parar.

use crate::buffer::SampleBuffer;
use crate::compartilhado::Canal;
use glam::Vec3;
use std::sync::Arc;

/// Fade padrão de uma parada por chave, s.
pub const FADE_PARADA_S: f32 = 0.08;

/// Som a tocar com [`crate::AudioEngine::tocar_som`].
#[derive(Clone, Debug)]
pub struct PedidoSom {
    /// Amostras.
    pub buffer: Arc<SampleBuffer>,
    /// Chave para parar, mover ou atualizar o som; obrigatória com `repetir`.
    pub chave: Option<String>,
    /// Posição no mundo, m; sem ela o som toca centralizado, sem atenuação.
    pub posicao: Option<Vec3>,
    /// Volume, 0..4 (1 = como está no buffer).
    pub volume: f32,
    /// Velocidade de leitura: 2 = uma oitava acima e metade da duração.
    pub tom: f32,
    /// Canal de mixagem.
    pub canal: Canal,
    /// Repete até ser parado. Pedir de novo com a mesma chave atualiza o laço em curso.
    pub repetir: bool,
    /// Rampa de entrada, s.
    pub entrada_s: f32,
    /// Rampa antes do fim natural, s (sem efeito com `repetir`).
    pub saida_s: f32,
    /// Peso na disputa por vozes: a menor `prioridade × nível audível` cede a vez.
    pub prioridade: f32,
}

impl PedidoSom {
    /// Efeito tocado uma vez, sem posição, no volume e tom originais.
    pub fn novo(buffer: Arc<SampleBuffer>) -> Self {
        Self {
            buffer,
            chave: None,
            posicao: None,
            volume: 1.0,
            tom: 1.0,
            canal: Canal::Efeitos,
            repetir: false,
            entrada_s: 0.0,
            saida_s: 0.0,
            prioridade: 3.0,
        }
    }
}
