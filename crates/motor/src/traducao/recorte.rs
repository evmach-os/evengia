//! Enquadramento do que foi recortado: o motor devolve só o retângulo do objeto.

use crate::ErroMotor;
use image::{ImageFormat, RgbaImage, imageops};
use std::io::Cursor;

/// Margem de cada lado, como fração do quadro.
const MARGEM: f32 = 0.06;
/// Alfa a partir do qual o ponto é do objeto.
const ALFA: u8 = 8;

fn abrir(png: &[u8]) -> Result<RgbaImage, ErroMotor> {
    image::load_from_memory(png)
        .map(|i| i.to_rgba8())
        .map_err(|e| ErroMotor::PedidoInvalido(format!("imagem ilegível: {e}")))
}

/// Largura e altura.
pub(super) fn tamanho(png: &[u8]) -> Result<[u32; 2], ErroMotor> {
    abrir(png).map(|i| [i.width(), i.height()])
}

/// A imagem ainda tem fundo: quase nenhum ponto transparente.
pub(super) fn tem_fundo(png: &[u8]) -> Result<bool, ErroMotor> {
    let i = abrir(png)?;
    let vazios = i.pixels().filter(|p| p.0[3] < ALFA).count();
    Ok(vazios * 100 < i.pixels().len())
}

/// O objeto centrado num quadro do tamanho pedido, com margem, sem deformar.
pub(super) fn enquadrar(png: &[u8], [l, a]: [u32; 2]) -> Result<Vec<u8>, ErroMotor> {
    let mut i = abrir(png)?;
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in i.enumerate_pixels() {
        if p.0[3] >= ALFA {
            (x0, y0) = (x0.min(x), y0.min(y));
            (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
        }
    }
    if x0 >= x1 {
        return Err(ErroMotor::PedidoInvalido(
            "o recorte ficou vazio: descreva um objeto só, inteiro, num fundo liso".into(),
        ));
    }
    let objeto = imageops::crop(&mut i, x0, y0, x1 - x0, y1 - y0).to_image();
    let util = |n: u32| n as f32 * (1.0 - 2.0 * MARGEM);
    let escala = (util(l) / objeto.width() as f32).min(util(a) / objeto.height() as f32);
    let lado = |n: u32| ((n as f32 * escala).round() as u32).max(1);
    let objeto = imageops::resize(
        &objeto,
        lado(objeto.width()),
        lado(objeto.height()),
        imageops::FilterType::Lanczos3,
    );
    let mut quadro = RgbaImage::new(l, a);
    imageops::overlay(
        &mut quadro,
        &objeto,
        i64::from((l - objeto.width()) / 2),
        i64::from((a - objeto.height()) / 2),
    );
    let mut saida = Cursor::new(Vec::new());
    quadro
        .write_to(&mut saida, ImageFormat::Png)
        .map_err(|e| ErroMotor::PedidoInvalido(format!("imagem não gravada: {e}")))?;
    Ok(saida.into_inner())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn png(i: &RgbaImage) -> Vec<u8> {
        let mut c = Cursor::new(Vec::new());
        i.write_to(&mut c, ImageFormat::Png).unwrap();
        c.into_inner()
    }

    #[test]
    fn recorte_volta_no_tamanho_pedido_com_margem() {
        // 136 x 100 opaco, como o motor devolve.
        let r = RgbaImage::from_pixel(136, 100, image::Rgba([10, 20, 200, 255]));
        assert!(tem_fundo(&png(&r)).unwrap());
        let q = enquadrar(&png(&r), [512, 512]).unwrap();
        assert_eq!(tamanho(&q).unwrap(), [512, 512]);
        assert!(!tem_fundo(&q).unwrap());
        let i = abrir(&q).unwrap();
        assert_eq!(i.get_pixel(256, 256).0[3], 255);
        assert_eq!(i.get_pixel(20, 256).0[3], 0);
        assert_eq!(i.get_pixel(256, 40).0[3], 0, "não deforma");
        assert!(enquadrar(&png(&RgbaImage::new(8, 8)), [64, 64]).is_err());
    }
}
