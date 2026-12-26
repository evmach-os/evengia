//! Imagens nos resultados: o que sai para o cliente cabe no que ele mostra ao modelo.
//!
//! Os clientes recusam ou reduzem por conta própria imagens grandes (o limite usual é 5 MB em
//! base64 e cerca de 1568 px no maior lado). Aqui a redução é nossa, com filtro bom, e o texto do
//! resultado diz o tamanho original. Só vale na saída do servidor: quem chama no próprio processo
//! ([`crate::Catalogo`]) recebe a imagem original.

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, codecs::jpeg::JpegEncoder, imageops::FilterType};

use crate::tool::{Content, ToolError};

/// Maior lado enviado, px. Acima disso o modelo não ganha detalhe.
pub const LADO_MAX: u32 = 1568;
/// PNG maior que isto vira JPEG, bytes.
const PNG_MAX: usize = 700 * 1024;

/// Reduz os blocos de imagem para o cliente; um texto depois da imagem diz o que mudou.
pub fn para_o_cliente(conteudo: Vec<Content>) -> Vec<Content> {
    let mut saida = Vec::with_capacity(conteudo.len());
    for c in conteudo {
        let Content::Image { data, mime_type } = &c else {
            saida.push(c);
            continue;
        };
        match reduzir(data, mime_type) {
            Some((nova, aviso)) => {
                saida.push(nova);
                saida.extend(aviso.map(Content::texto));
            }
            None => saida.push(c),
        }
    }
    saida
}

/// `None` = já serve como está (ou não é uma imagem que saibamos abrir).
fn reduzir(data: &str, mime: &str) -> Option<(Content, Option<String>)> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    let formato = ImageFormat::from_mime_type(mime)?;
    let (l, a) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), formato)
        .into_dimensions()
        .ok()?;
    let grande = l.max(a) > LADO_MAX;
    if !grande && bytes.len() <= PNG_MAX {
        return None;
    }
    let mut img = image::load_from_memory_with_format(&bytes, formato).ok()?;
    let mut aviso = None;
    if grande {
        img = img.resize(LADO_MAX, LADO_MAX, FilterType::Triangle);
        aviso = Some(format!(
            "Imagem de {l}×{a} mostrada em {}×{}. Para ver detalhe, peça só uma parte (`recorte`) ou um tamanho menor.",
            img.width(),
            img.height()
        ));
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 88)
        .encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
        .ok()?;
    Some((Content::imagem(&jpeg, "image/jpeg"), aviso))
}

/// Parte de um PNG, em frações da imagem: `[x, y, largura, altura]` a partir do canto superior
/// esquerdo.
pub fn recortar(png: &[u8], area: [f64; 4]) -> Result<Vec<u8>, ToolError> {
    let [x, y, w, h] = area;
    if !area.iter().all(|v| (0.0..=1.0).contains(v)) || w <= 0.0 || h <= 0.0 {
        return Err(ToolError::new(
            "`recorte` é [x, y, largura, altura] em frações de 0 a 1; a metade direita é [0.5, 0, 0.5, 1]",
        ));
    }
    let img = image::load_from_memory_with_format(png, ImageFormat::Png)
        .map_err(|e| ToolError::new(format!("print ilegível: {e}")))?;
    let (l, a) = (f64::from(img.width()), f64::from(img.height()));
    let px = ((x * l) as u32).min(img.width().saturating_sub(1));
    let py = ((y * a) as u32).min(img.height().saturating_sub(1));
    let pl = ((w * l).round() as u32).clamp(1, img.width() - px);
    let pa = ((h * a).round() as u32).clamp(1, img.height() - py);
    let mut saida = std::io::Cursor::new(Vec::new());
    img.crop_imm(px, py, pl, pa)
        .write_to(&mut saida, ImageFormat::Png)
        .map_err(|e| ToolError::new(format!("recorte: {e}")))?;
    Ok(saida.into_inner())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn png(l: u32, a: u32, ruido: bool) -> Vec<u8> {
        let mut s = 1u32;
        let img = image::RgbaImage::from_fn(l, a, |x, y| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = if ruido { (s >> 24) as u8 } else { 40 };
            image::Rgba([v, (x % 256) as u8, (y % 256) as u8, 255])
        });
        let mut c = std::io::Cursor::new(Vec::new());
        img.write_to(&mut c, ImageFormat::Png).unwrap();
        c.into_inner()
    }

    fn abrir(c: &Content) -> (DynamicImage, String, usize) {
        let Content::Image { data, mime_type } = c else {
            panic!("não é imagem")
        };
        let b = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        (
            image::load_from_memory(&b).unwrap(),
            mime_type.clone(),
            data.len(),
        )
    }

    #[test]
    fn imagem_grande_cabe_no_cliente() {
        let r = para_o_cliente(vec![Content::png(&png(1920, 1080, true))]);
        let (img, mime, tamanho) = abrir(&r[0]);
        assert_eq!((img.width(), img.height()), (1568, 882));
        assert_eq!(mime, "image/jpeg");
        assert!(tamanho < 5_000_000);
        assert!(matches!(&r[1], Content::Text { text } if text.contains("1920×1080")));
        let r = para_o_cliente(vec![Content::png(&png(3840, 2160, true))]);
        assert!(abrir(&r[0]).2 < 5_000_000);
    }

    #[test]
    fn imagem_pequena_passa_igual() {
        let c = Content::png(&png(320, 180, false));
        assert_eq!(para_o_cliente(vec![c.clone()]), vec![c]);
    }

    #[test]
    fn recorte_em_fracoes() {
        let p = png(200, 100, false);
        let r = recortar(&p, [0.5, 0.0, 0.5, 1.0]).unwrap();
        let i = image::load_from_memory(&r).unwrap();
        assert_eq!((i.width(), i.height()), (100, 100));
        assert!(recortar(&p, [1.0, 1.0, 1.0, 1.0]).is_ok());
        assert!(recortar(&p, [0.0, 0.0, 0.0, 1.0]).is_err());
        assert!(recortar(&p, [0.0, 0.0, 2.0, 1.0]).is_err());
    }
}
