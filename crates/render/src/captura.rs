//! Captura do quadro final: copia uma textura já desenhada (a cena com a interface por cima) para a
//! CPU sem travar o quadro.
//!
//! No eframe a textura da janela não é acessível ao aplicativo; lá, o quadro final da janela sai por
//! `egui::ViewportCommand::Screenshot`. Isto serve a quem desenha num alvo próprio.

use crate::error::RenderError;
use crate::gpu::RgbaImage;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

struct Copia {
    buffer: wgpu::Buffer,
    largura: u32,
    altura: u32,
    linha: u32,
    bgra: bool,
    chegou: Receiver<Result<(), wgpu::BufferAsyncError>>,
}

/// Captura em andamento, no máximo uma por vez.
#[derive(Default)]
pub struct CapturaQuadro {
    copia: Option<Copia>,
}

impl std::fmt::Debug for CapturaQuadro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturaQuadro")
            .field("em_andamento", &self.copia.is_some())
            .finish()
    }
}

/// `true` se o formato traz o azul primeiro.
fn ordem(f: wgpu::TextureFormat) -> Result<bool, RenderError> {
    use wgpu::TextureFormat as F;
    match f {
        F::Rgba8Unorm | F::Rgba8UnormSrgb => Ok(false),
        F::Bgra8Unorm | F::Bgra8UnormSrgb => Ok(true),
        outro => Err(RenderError::FormatoNaoSuportado(outro)),
    }
}

/// Tira o enchimento das linhas, põe em RGBA e deixa opaco.
fn arrumar(dados: &[u8], largura: u32, altura: u32, linha: u32, bgra: bool) -> Vec<u8> {
    let util = largura as usize * 4;
    let mut out = Vec::with_capacity(util * altura as usize);
    for l in dados.chunks(linha as usize).take(altura as usize) {
        for p in l[..util].as_chunks::<4>().0 {
            let [a, g, c, _] = *p;
            out.extend(if bgra { [c, g, a, 255] } else { [a, g, c, 255] });
        }
    }
    out
}

impl CapturaQuadro {
    /// Copia `textura` como ela está depois do que já foi enviado à fila. Ela precisa de
    /// `TextureUsages::COPY_SRC`. Com outra captura em andamento, não faz nada e devolve `false`.
    pub fn pedir(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textura: &wgpu::Texture,
    ) -> Result<bool, RenderError> {
        if self.copia.is_some() {
            return Ok(false);
        }
        let bgra = ordem(textura.format())?;
        if !textura.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            return Err(RenderError::Leitura(
                "a textura não permite cópia (falta COPY_SRC)".into(),
            ));
        }
        let (largura, altura) = (textura.width(), textura.height());
        let linha = (largura * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("render: captura do quadro"),
            size: u64::from(linha) * u64::from(altura),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("render: captura do quadro"),
        });
        encoder.copy_texture_to_buffer(
            textura.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(linha),
                    rows_per_image: Some(altura),
                },
            },
            wgpu::Extent3d {
                width: largura,
                height: altura,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let (tx, chegou) = channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.copia = Some(Copia {
            buffer,
            largura,
            altura,
            linha,
            bgra,
            chegou,
        });
        Ok(true)
    }

    /// Imagem pedida, se já chegou. Com `esperar`, bloqueia até chegar. `None` = nada pedido ou
    /// ainda a caminho.
    pub fn pegar(
        &mut self,
        device: &wgpu::Device,
        esperar: bool,
    ) -> Option<Result<RgbaImage, RenderError>> {
        let c = self.copia.as_ref()?;
        let modo = if esperar {
            wgpu::PollType::wait_indefinitely()
        } else {
            wgpu::PollType::Poll
        };
        if let Err(e) = device.poll(modo) {
            self.copia = None;
            return Some(Err(RenderError::Leitura(e.to_string())));
        }
        let r = match c.chegou.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(RenderError::Leitura("cópia perdida".into())),
            Ok(Err(e)) => Err(RenderError::Leitura(e.to_string())),
            Ok(Ok(())) => c
                .buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|e| RenderError::Leitura(e.to_string()))
                .and_then(|d| {
                    let px = arrumar(&d, c.largura, c.altura, c.linha, c.bgra);
                    RgbaImage::from_raw(c.largura, c.altura, px)
                        .ok_or_else(|| RenderError::Leitura("tamanho do buffer não confere".into()))
                }),
        };
        self.copia = None;
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linhas_sem_enchimento_e_cores_na_ordem() {
        let d = [
            1, 2, 3, 0, 4, 5, 6, 9, 0, 0, 0, 0, 7, 8, 9, 1, 10, 11, 12, 2, 0, 0, 0, 0,
        ];
        assert_eq!(
            arrumar(&d, 2, 2, 12, true),
            vec![3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
        assert_eq!(arrumar(&d, 1, 1, 12, false), vec![1, 2, 3, 255]);
        assert!(ordem(wgpu::TextureFormat::Rgba16Float).is_err());
    }
}
