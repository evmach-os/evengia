//! Imagens PNG e JPEG → [`visual::Textura`].

use super::{ler_limitado, limites, relativo_seguro};
use crate::ImportError;
use image::{ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use visual::Textura;

fn formato(bytes: &[u8]) -> Result<ImageFormat, String> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Ok(ImageFormat::Png),
        [0xFF, 0xD8, 0xFF, ..] => Ok(ImageFormat::Jpeg),
        [0xAB, b'K', b'T', b'X', ..] => Err("textura KTX não suportada: use PNG ou JPEG".into()),
        [b'R', b'I', b'F', b'F', ..] => Err("textura WebP não suportada: use PNG ou JPEG".into()),
        _ => Err("imagem em formato desconhecido: use PNG ou JPEG".into()),
    }
}

/// Largura e altura, sem decodificar os pixels.
pub(super) fn dimensoes(bytes: &[u8]) -> Result<(u32, u32), String> {
    let (l, a) = ImageReader::with_format(Cursor::new(bytes), formato(bytes)?)
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    if l == 0 || a == 0 || l > limites::LADO_TEXTURA || a > limites::LADO_TEXTURA {
        return Err(format!(
            "imagem de {l} x {a} px fora do limite de {} px",
            limites::LADO_TEXTURA
        ));
    }
    Ok((l, a))
}

pub(super) fn decodificar(bytes: &[u8], nome: &str, srgb: bool) -> Result<Textura, String> {
    dimensoes(bytes)?;
    let mut r = ImageReader::with_format(Cursor::new(bytes), formato(bytes)?);
    let mut l = Limits::default();
    l.max_image_width = Some(limites::LADO_TEXTURA);
    l.max_image_height = Some(limites::LADO_TEXTURA);
    l.max_alloc = Some(u64::from(limites::LADO_TEXTURA).pow(2) * 8);
    r.limits(l);
    let img = r.decode().map_err(|e| e.to_string())?.into_rgba8();
    Ok(Textura {
        nome: nome.to_string(),
        largura: img.width(),
        altura: img.height(),
        srgb,
        repetir: true,
        espelhar: false,
        pixelada: false,
        rgba: img.into_raw(),
    })
}

/// Carrega uma imagem do projeto (sprites, emissores, materiais). `srgb` = é cor, não dado.
pub fn carregar_textura(
    raiz: &Path,
    caminho: &str,
    srgb: bool,
) -> Result<Arc<Textura>, ImportError> {
    let rel = relativo_seguro(caminho)?;
    let bytes = ler_limitado(&raiz.join(&rel), limites::ARQUIVO)?;
    decodificar(&bytes, &rel, srgb)
        .map(Arc::new)
        .map_err(|e| ImportError::modelo(caminho, e))
}
