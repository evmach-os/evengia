//! Ícone do executável: `.ico` aproveitado como está, PNG virando vários tamanhos, ou o da Evengia.

use crate::ErroExportar;
use crate::pe::{IDIOMA_PT_BR, Id, RT_GROUP_ICON, RT_ICON, Recurso, ler_recursos};
use image::{RgbaImage, imageops};
use std::path::Path;

/// Lados gerados a partir de um PNG.
pub const LADOS: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// Uma imagem do ícone, no formato em que vai para o recurso.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Imagem {
    /// Lado, px.
    pub lado: u32,
    /// Bits por pixel.
    pub bits: u16,
    /// PNG inteiro, ou DIB sem o cabeçalho de arquivo.
    pub dados: Vec<u8>,
}

/// Imagem pronta para a janela do jogo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconeJanela {
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// Pixels RGBA, de cima para baixo.
    pub rgba: Vec<u8>,
}

fn invalido(caminho: &Path, texto: impl std::fmt::Display) -> ErroExportar {
    ErroExportar::Opcao(format!("ícone {}: {texto}", caminho.display()))
}

/// Lê o ícone escolhido.
pub fn carregar(caminho: &Path) -> Result<Vec<Imagem>, ErroExportar> {
    let bytes = std::fs::read(caminho).map_err(crate::io(caminho))?;
    if bytes.starts_with(&[0, 0, 1, 0]) {
        return ler_ico(&bytes).ok_or_else(|| invalido(caminho, "arquivo .ico inválido"));
    }
    if !bytes.starts_with(b"\x89PNG") {
        return Err(invalido(caminho, "use um arquivo .png ou .ico"));
    }
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| invalido(caminho, e))?;
    de_imagem(&img.to_rgba8())
}

/// O ícone da Evengia: um "E" de partículas num quadrado de cantos redondos.
pub fn padrao() -> Result<Vec<Imagem>, ErroExportar> {
    de_imagem(&desenhar_padrao())
}

fn desenhar_padrao() -> RgbaImage {
    const LETRA: [&str; 7] = [
        "#####", "#....", "#....", "####.", "#....", "#....", "#####",
    ];
    let cobertura = |distancia: f32| (0.5 - distancia).clamp(0.0, 1.0);
    RgbaImage::from_fn(256, 256, |x, y| {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let fora = |p: f32| ((p - 128.0).abs() - 80.0).max(0.0);
        let quadro = cobertura(fora(px).hypot(fora(py)) - 44.0);
        let mut cor = [22.0 + py * 0.06, 30.0 + py * 0.10, 48.0 + py * 0.14];
        for (l, linha) in LETRA.iter().enumerate() {
            for (c, ponto) in linha.bytes().enumerate() {
                if ponto != b'#' {
                    continue;
                }
                let (cx, cy) = (68.0 + c as f32 * 30.0, 38.0 + l as f32 * 30.0);
                let a = cobertura((px - cx).hypot(py - cy) - 13.0);
                let t = l as f32 / 6.0;
                let particula = [255.0 - 40.0 * t, 190.0 - 90.0 * t, 70.0 - 20.0 * t];
                for (v, p) in cor.iter_mut().zip(particula) {
                    *v += (p - *v) * a;
                }
            }
        }
        image::Rgba([
            cor[0] as u8,
            cor[1] as u8,
            cor[2] as u8,
            (quadro * 255.0) as u8,
        ])
    })
}

fn de_imagem(img: &RgbaImage) -> Result<Vec<Imagem>, ErroExportar> {
    let (l, a) = img.dimensions();
    if l == 0 || a == 0 {
        return Err(ErroExportar::Opcao("ícone sem pixels".into()));
    }
    let lado = l.max(a);
    let quadrada = if l == a {
        img.clone()
    } else {
        let mut q = RgbaImage::new(lado, lado);
        imageops::replace(
            &mut q,
            img,
            i64::from((lado - l) / 2),
            i64::from((lado - a) / 2),
        );
        q
    };
    LADOS
        .iter()
        .map(|&lado| {
            let r = imageops::resize(&quadrada, lado, lado, imageops::FilterType::Lanczos3);
            let dados = if lado >= 256 {
                let mut png = std::io::Cursor::new(Vec::new());
                r.write_to(&mut png, image::ImageFormat::Png)
                    .map_err(|e| ErroExportar::Opcao(format!("ícone: {e}")))?;
                png.into_inner()
            } else {
                dib(&r)
            };
            Ok(Imagem {
                lado,
                bits: 32,
                dados,
            })
        })
        .collect()
}

/// DIB de 32 bits de baixo para cima, com a máscara de transparência que o formato exige.
fn dib(img: &RgbaImage) -> Vec<u8> {
    let (l, a) = img.dimensions();
    let linha_mascara = (l.div_ceil(8) as usize).next_multiple_of(4);
    let mut b = Vec::new();
    for v in [40, l, a * 2] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    let tamanho = l * a * 4 + linha_mascara as u32 * a;
    for v in [0, tamanho, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for y in (0..a).rev() {
        for x in 0..l {
            let [r, g, z, t] = img.get_pixel(x, y).0;
            b.extend([z, g, r, t]);
        }
    }
    for y in (0..a).rev() {
        let mut linha = vec![0u8; linha_mascara];
        for x in 0..l {
            if img.get_pixel(x, y).0[3] == 0 {
                linha[x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
        b.extend(linha);
    }
    b
}

fn ler_ico(b: &[u8]) -> Option<Vec<Imagem>> {
    let n = usize::from(u16::from_le_bytes([*b.get(4)?, *b.get(5)?]));
    if n == 0 || n > 64 {
        return None;
    }
    (0..n)
        .map(|i| {
            let e = b.get(6 + i * 16..22 + i * 16)?;
            let tamanho = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let inicio = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            let dados = b.get(inicio..inicio.checked_add(tamanho)?)?.to_vec();
            if dados.len() < 40 {
                return None;
            }
            let bits = u16::from_le_bytes([e[6], e[7]]);
            Some(Imagem {
                lado: if e[0] == 0 { 256 } else { u32::from(e[0]) },
                bits: if bits == 0 { 32 } else { bits },
                dados,
            })
        })
        .collect()
}

/// Recursos do ícone: um por imagem e o grupo que as reúne.
pub fn recursos(imagens: &[Imagem]) -> Vec<Recurso> {
    let recurso = |tipo, id, dados| Recurso {
        tipo: Id::Numero(tipo),
        id: Id::Numero(id),
        idioma: Id::Numero(IDIOMA_PT_BR),
        dados,
    };
    let mut grupo = vec![0, 0, 1, 0];
    grupo.extend((imagens.len() as u16).to_le_bytes());
    let mut v = Vec::new();
    for (i, img) in imagens.iter().enumerate() {
        let id = i as u16 + 1;
        // 256 é escrito como zero
        let lado = img.lado as u8;
        grupo.extend([lado, lado, 0, 0]);
        grupo.extend(1u16.to_le_bytes());
        grupo.extend(img.bits.to_le_bytes());
        grupo.extend((img.dados.len() as u32).to_le_bytes());
        grupo.extend(id.to_le_bytes());
        v.push(recurso(RT_ICON, u32::from(id), img.dados.clone()));
    }
    v.push(recurso(RT_GROUP_ICON, 1, grupo));
    v
}

/// Maior imagem do ícone de um executável, para a janela do jogo.
pub fn do_executavel(exe: &Path) -> Option<IconeJanela> {
    let recursos = ler_recursos(&std::fs::read(exe).ok()?).ok()?;
    recursos
        .iter()
        .filter(|r| r.tipo == Id::Numero(RT_ICON))
        .filter_map(|r| decodificar(&r.dados))
        .max_by_key(|i| i.largura)
}

fn decodificar(b: &[u8]) -> Option<IconeJanela> {
    if b.starts_with(b"\x89PNG") {
        let i = image::load_from_memory_with_format(b, image::ImageFormat::Png)
            .ok()?
            .to_rgba8();
        return Some(IconeJanela {
            largura: i.width(),
            altura: i.height(),
            rgba: i.into_raw(),
        });
    }
    let campo = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let (l, a) = (campo(4)?, campo(8)? / 2);
    let bits = u16::from_le_bytes(b.get(14..16)?.try_into().ok()?);
    // sem compressão, 32 bits; os formatos antigos ficam de fora
    if campo(0)? != 40 || bits != 32 || campo(16)? != 0 || l == 0 || a == 0 || l > 1024 || a > 1024
    {
        return None;
    }
    let pixels = b.get(40..40 + (l * a * 4) as usize)?;
    let rgba = pixels
        .chunks_exact((l * 4) as usize)
        .rev()
        .flat_map(|linha| linha.as_chunks::<4>().0)
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    Some(IconeJanela {
        largura: l,
        altura: a,
        rgba,
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn png_retangular_vira_todos_os_tamanhos() {
        let img = RgbaImage::from_pixel(40, 20, image::Rgba([200, 100, 50, 255]));
        let v = de_imagem(&img).unwrap();
        assert_eq!(v.iter().map(|i| i.lado).collect::<Vec<_>>(), LADOS);
        assert!(v[6].dados.starts_with(b"\x89PNG"));
        let i = decodificar(&v[2].dados).unwrap();
        assert_eq!((i.largura, i.altura), (32, 32));
        let pixel = |x: usize, y: usize| &i.rgba[(y * 32 + x) * 4..][..4];
        assert_eq!(pixel(16, 16), [200, 100, 50, 255]);
        assert_eq!(pixel(16, 0)[3], 0, "a sobra fica transparente");
    }

    #[test]
    fn ico_e_lido_e_o_defeituoso_recusado() {
        let imagens = de_imagem(&desenhar_padrao()).unwrap();
        let mut b = vec![0, 0, 1, 0, 1, 0];
        b.extend([32, 32, 0, 0, 1, 0, 32, 0]);
        b.extend((imagens[2].dados.len() as u32).to_le_bytes());
        b.extend(22u32.to_le_bytes());
        b.extend(&imagens[2].dados);
        assert_eq!(ler_ico(&b), Some(vec![imagens[2].clone()]));
        assert_eq!(ler_ico(&b[..b.len() - 1]), None);
        assert_eq!(ler_ico(&[0, 0, 1, 0, 255, 255]), None);
    }

    #[test]
    fn grupo_cita_todas_as_imagens() {
        let imagens = padrao().unwrap();
        let r = recursos(&imagens);
        assert_eq!(r.len(), LADOS.len() + 1);
        assert_eq!(r[LADOS.len()].dados.len(), 6 + LADOS.len() * 14);
    }
}
