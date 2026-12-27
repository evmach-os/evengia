//! Medida de cintilação: pixels que vão e voltam entre quadros seguidos. Movimento de verdade muda
//! um pixel e não o devolve no quadro seguinte; superfícies que disputam o mesmo plano, sombra que
//! treme e malha que alterna, sim.

use crate::gpu::RgbaImage;

/// Diferença de luminância (0..255) que conta como mudança visível.
const MUDOU: i16 = 14;

/// Idas e voltas em toda a sequência para o pixel contar como piscando.
const VEZES: u8 = 3;

/// Acumula uma sequência de quadros.
#[derive(Clone, Debug, Default)]
pub struct MedidorCintilacao {
    largura: u32,
    altura: u32,
    anteriores: [Vec<u8>; 2],
    trocas: Vec<u8>,
    quadros: usize,
}

impl MedidorCintilacao {
    /// Acrescenta um quadro (todos do mesmo tamanho).
    pub fn quadro(&mut self, img: &RgbaImage) {
        let luz: Vec<u8> = img
            .pixels()
            .map(|p| {
                let [r, g, b, _] = p.0.map(u32::from);
                ((r * 54 + g * 183 + b * 19) >> 8) as u8
            })
            .collect();
        if (self.largura, self.altura) != img.dimensions() {
            *self = Self::default();
            (self.largura, self.altura) = img.dimensions();
            self.trocas = vec![0; luz.len()];
        }
        if self.quadros >= 2 {
            let [velho, meio] = &self.anteriores;
            for (k, t) in self.trocas.iter_mut().enumerate() {
                let (a, b, c) = (i16::from(velho[k]), i16::from(meio[k]), i16::from(luz[k]));
                // foi e voltou: o do meio destoa dos dois lados, para o mesmo lado
                if (b - a).abs() >= MUDOU
                    && (b - c).abs() >= MUDOU
                    && (b > a) == (b > c)
                    && (a - c).abs() < (b - a).abs() / 2
                {
                    *t = t.saturating_add(1);
                }
            }
        }
        self.anteriores.swap(0, 1);
        self.anteriores[1] = luz;
        self.quadros += 1;
    }

    /// Fração dos pixels que piscam, 0..1.
    pub fn fracao(&self) -> f64 {
        let n = self.trocas.iter().filter(|t| **t >= VEZES).count();
        n as f64 / self.trocas.len().max(1) as f64
    }

    /// Fração dos pixels que piscam aqui e não em `outro`, 0..1 (os dois com quadros do mesmo tamanho).
    pub fn fracao_so_aqui(&self, outro: &Self) -> f64 {
        let pares = self.trocas.iter().zip(&outro.trocas);
        let n = pares.filter(|(a, b)| **a >= VEZES && **b < VEZES).count();
        n as f64 / self.trocas.len().max(1) as f64
    }

    /// Mapa de calor sobre o último quadro escurecido: amarelo e vermelho onde pisca.
    pub fn mapa(&self) -> RgbaImage {
        let mut m = RgbaImage::new(self.largura, self.altura);
        for ((p, t), l) in m.pixels_mut().zip(&self.trocas).zip(&self.anteriores[1]) {
            let c = l / 3;
            p.0 = match t {
                0 => [c, c, c, 255],
                t if *t < VEZES => [c, c, c.saturating_add(70), 255],
                t => [255, 230u8.saturating_sub(t.saturating_mul(9)), 0, 255],
            };
        }
        m
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quadro(f: impl Fn(u32, u32) -> u8) -> RgbaImage {
        RgbaImage::from_fn(40, 20, |x, y| {
            let v = f(x, y);
            image::Rgba([v, v, v, 255])
        })
    }

    #[test]
    fn separa_piscar_de_andar() {
        let mut m = MedidorCintilacao::default();
        for t in 0..60u32 {
            // uma faixa de 4 colunas pisca; um bloco anda uma coluna por quadro; o fundo clareia
            m.quadro(&quadro(|x, y| match (x, y) {
                (0..4, _) => 100 + (t % 2) as u8 * 60,
                (x, 5..9) if x > 5 && x - 6 < t % 60 => 220,
                _ => 60 + t as u8,
            }));
        }
        assert!((m.fracao() - 0.1).abs() < 1e-9, "{}", m.fracao());
        let mapa = m.mapa();
        assert_eq!(mapa.get_pixel(1, 1).0[0], 255);
        assert!(mapa.get_pixel(20, 1).0[0] < 100);
    }
}
