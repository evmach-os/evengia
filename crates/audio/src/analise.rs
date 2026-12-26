//! Medições sobre amostras renderizadas (pico, RMS, continuidade, hash para determinismo).

use crate::dsp::ganho_para_db;

/// Pico e RMS de um trecho.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Estatisticas {
    /// Pico absoluto (1,0 = 0 dBFS).
    pub pico: f32,
    /// RMS.
    pub rms: f32,
    /// Amostras medidas.
    pub amostras: usize,
}

impl Estatisticas {
    /// Pico em dBFS.
    pub fn pico_db(&self) -> f32 {
        ganho_para_db(self.pico)
    }

    /// RMS em dBFS.
    pub fn rms_db(&self) -> f32 {
        ganho_para_db(self.rms)
    }
}

/// Mede todas as amostras.
pub fn medir(amostras: &[f32]) -> Estatisticas {
    let mut pico = 0.0f32;
    let mut soma = 0.0f64;
    for &s in amostras {
        pico = pico.max(s.abs());
        soma += (s as f64) * (s as f64);
    }
    Estatisticas {
        pico,
        rms: if amostras.is_empty() {
            0.0
        } else {
            (soma / amostras.len() as f64).sqrt() as f32
        },
        amostras: amostras.len(),
    }
}

/// Mede um canal de um sinal intercalado.
pub fn medir_canal(intercalado: &[f32], canais: usize, canal: usize) -> Estatisticas {
    let canais = canais.max(1);
    let mut pico = 0.0f32;
    let mut soma = 0.0f64;
    let mut n = 0usize;
    for q in intercalado.chunks_exact(canais) {
        let s = q[canal.min(canais - 1)];
        pico = pico.max(s.abs());
        soma += (s as f64) * (s as f64);
        n += 1;
    }
    Estatisticas {
        pico,
        rms: if n == 0 {
            0.0
        } else {
            (soma / n as f64).sqrt() as f32
        },
        amostras: n,
    }
}

/// RMS por janela (quadros estéreo intercalados): uma entrada a cada `janela` quadros.
pub fn rms_por_janela(intercalado: &[f32], janela: usize) -> Vec<f32> {
    let janela = janela.max(1);
    intercalado
        .chunks(janela * 2)
        .map(|c| medir(c).rms)
        .collect()
}

/// Maior variação entre janelas de RMS consecutivas, em dB, ignorando janelas abaixo de
/// `piso_db` (silêncio). Um corte seco aparece como um salto grande.
pub fn maior_salto_db(rms: &[f32], piso_db: f32) -> f32 {
    let mut maior = 0.0f32;
    for par in rms.windows(2) {
        let (a, b) = (ganho_para_db(par[0]), ganho_para_db(par[1]));
        if a < piso_db && b < piso_db {
            continue;
        }
        maior = maior.max((a.max(piso_db) - b.max(piso_db)).abs());
    }
    maior
}

/// Hash FNV-1a dos bits das amostras (compara renderizações bit a bit).
pub fn hash_amostras(amostras: &[f32]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in amostras {
        for b in s.to_bits().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}
