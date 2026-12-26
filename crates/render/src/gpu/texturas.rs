//! Texturas na GPU: níveis reduzidos gerados fora da thread do quadro e envio com teto por
//! quadro, para um modelo grande não travar a imagem quando aparece.

use crate::tarefas::Vez;
use crossbeam_channel::{Receiver, unbounded};
use glam::Vec4;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use visual::Textura;

/// Bytes de textura e malha enviados por quadro.
pub(crate) const ENVIO_POR_QUADRO: usize = 24 * 1024 * 1024;

/// Níveis de uma textura, do maior ao de 1 px.
pub(crate) struct Niveis {
    pub largura: u32,
    pub altura: u32,
    pub srgb: bool,
    pub modo: ModoAmostra,
    pub niveis: Vec<Vec<u8>>,
}

/// Como a textura é lida.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModoAmostra {
    /// 0 prende na borda, 1 repete, 2 repete espelhada.
    borda: u8,
    pixelada: bool,
}

impl ModoAmostra {
    pub(crate) const REPETIR: Self = Self {
        borda: 1,
        pixelada: false,
    };

    fn da(t: &Textura) -> Self {
        Self {
            borda: match (t.repetir, t.espelhar) {
                (false, _) => 0,
                (true, false) => 1,
                (true, true) => 2,
            },
            pixelada: t.pixelada,
        }
    }
}

fn tabela_srgb() -> &'static [f32; 256] {
    static T: OnceLock<[f32; 256]> = OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f32 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

fn para_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn ler(px: &[u8], srgb: bool) -> Vec4 {
    let l = |v: u8| f32::from(v) / 255.0;
    if srgb {
        let t = tabela_srgb();
        Vec4::new(
            t[px[0] as usize],
            t[px[1] as usize],
            t[px[2] as usize],
            l(px[3]),
        )
    } else {
        Vec4::new(l(px[0]), l(px[1]), l(px[2]), l(px[3]))
    }
}

/// Metade da resolução: média de 2×2 em espaço linear. A cor pesa pelo alfa, para o fundo
/// transparente não escurecer a borda dos recortes.
fn reduzir(px: &[u8], w: u32, h: u32, srgb: bool) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    out.par_chunks_mut(nw as usize * 4)
        .enumerate()
        .for_each(|(y, linha)| {
            for x in 0..nw as usize {
                let mut soma = Vec4::ZERO;
                let mut simples = Vec4::ZERO;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w as usize - 1);
                    let sy = (y * 2 + dy).min(h as usize - 1);
                    let k = (sy * w as usize + sx) * 4;
                    let c = ler(&px[k..k + 4], srgb);
                    simples += c;
                    soma += (c.truncate() * c.w).extend(c.w);
                }
                let a = simples.w / 4.0;
                let rgb = if srgb && soma.w > 1e-4 {
                    soma.truncate() / soma.w
                } else {
                    simples.truncate() / 4.0
                };
                let g = |v: f32| {
                    let v = if srgb { para_srgb(v) } else { v };
                    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                };
                linha[x * 4..x * 4 + 4].copy_from_slice(&[
                    g(rgb.x),
                    g(rgb.y),
                    g(rgb.z),
                    (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
                ]);
            }
        });
    (out, nw, nh)
}

/// Gera os níveis. `limite` = maior lado aceito pela GPU (reduz até caber). Uma textura com os
/// dados incompletos vira um pixel magenta.
pub(crate) fn gerar_niveis(t: &Textura, limite: u32) -> Niveis {
    let (mut w, mut h) = (t.largura, t.altura);
    let certo = w > 0 && h > 0 && t.rgba.len() == w as usize * h as usize * 4;
    let mut px = if certo {
        t.rgba.clone()
    } else {
        tracing::warn!("textura \"{}\" incompleta ({w}×{h})", t.nome);
        (w, h) = (1, 1);
        vec![255, 0, 255, 255]
    };
    while w.max(h) > limite.max(1) {
        (px, w, h) = reduzir(&px, w, h, t.srgb);
    }
    let (largura, altura) = (w, h);
    let mut niveis = vec![px];
    while w.max(h) > 1 {
        let (n, nw, nh) = reduzir(&niveis[niveis.len() - 1], w, h, t.srgb);
        niveis.push(n);
        (w, h) = (nw, nh);
    }
    Niveis {
        largura,
        altura,
        srgb: t.srgb,
        modo: ModoAmostra::da(t),
        niveis,
    }
}

impl Niveis {
    pub(crate) fn bytes(&self) -> usize {
        self.niveis.iter().map(Vec::len).sum()
    }

    /// Cria a textura na GPU.
    pub(crate) fn enviar(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render: textura"),
            size: wgpu::Extent3d {
                width: self.largura,
                height: self.altura,
                depth_or_array_layers: 1,
            },
            mip_level_count: self.niveis.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if self.srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (k, dados) in self.niveis.iter().enumerate() {
            let w = (self.largura >> k).max(1);
            let h = (self.altura >> k).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: k as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                dados,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }
}

/// Amostradores por borda e suavização.
pub(crate) struct Amostradores {
    todos: [[wgpu::Sampler; 2]; 3],
    pub anisotropia: u16,
}

impl Amostradores {
    pub(crate) fn new(device: &wgpu::Device, anisotropia: u16) -> Self {
        let novo = |modo, pixelada: bool| {
            let filtro = if pixelada {
                wgpu::FilterMode::Nearest
            } else {
                wgpu::FilterMode::Linear
            };
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("render: textura"),
                address_mode_u: modo,
                address_mode_v: modo,
                address_mode_w: modo,
                mag_filter: filtro,
                min_filter: filtro,
                mipmap_filter: if pixelada {
                    wgpu::MipmapFilterMode::Nearest
                } else {
                    wgpu::MipmapFilterMode::Linear
                },
                // o filtro anisotrópico exige os três lineares
                anisotropy_clamp: if pixelada {
                    1
                } else {
                    anisotropia.clamp(1, 16)
                },
                ..Default::default()
            })
        };
        Self {
            todos: [
                wgpu::AddressMode::ClampToEdge,
                wgpu::AddressMode::Repeat,
                wgpu::AddressMode::MirrorRepeat,
            ]
            .map(|m| [novo(m, false), novo(m, true)]),
            anisotropia,
        }
    }

    pub(crate) fn de(&self, m: ModoAmostra) -> &wgpu::Sampler {
        &self.todos[m.borda as usize][usize::from(m.pixelada)]
    }
}

/// Grupo textura + amostrador (sprites e emissores), por imagem.
enum Imagem {
    Preparando(Receiver<Niveis>),
    Esperando(Niveis),
    Pronta {
        view: wgpu::TextureView,
        modo: ModoAmostra,
        grupo: wgpu::BindGroup,
    },
}

/// Imagens soltas (sprites, efeitos), guardadas pelo endereço do `Arc`.
#[derive(Default)]
pub(crate) struct CacheImagens {
    imagens: BTreeMap<usize, (Arc<Textura>, Imagem, u64)>,
    quadro: u64,
    /// Quem pede agora faz falta na imagem.
    pub(crate) notar: bool,
    /// Imagens pedidas neste quadro por quem faz falta.
    notadas: BTreeSet<usize>,
}

/// Chave de um `Arc` (vale enquanto o cache segura uma cópia dele).
pub(crate) fn chave<T>(a: &Arc<T>) -> usize {
    Arc::as_ptr(a) as usize
}

fn grupo_de_imagem(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("render: imagem"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

impl CacheImagens {
    /// (faltam, prontas) entre as pedidas neste quadro por quem faz falta na imagem.
    pub(crate) fn pendentes(&self) -> (usize, usize) {
        let usadas = (self.notadas.iter()).filter_map(|c| self.imagens.get(c));
        let (mut faltam, mut prontas) = (0, 0);
        for (_, i, _) in usadas {
            match i {
                Imagem::Pronta { .. } => prontas += 1,
                _ => faltam += 1,
            }
        }
        (faltam, prontas)
    }

    pub(crate) fn comecar(&mut self) {
        self.quadro += 1;
        self.notadas.clear();
        self.notar = true;
        let q = self.quadro;
        if q.is_multiple_of(64) {
            self.imagens.retain(|_, (_, _, uso)| *uso + 600 > q);
        }
    }

    /// Esquece os grupos (os amostradores mudaram).
    pub(crate) fn refazer_grupos(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        am: &Amostradores,
    ) {
        for (_, img, _) in self.imagens.values_mut() {
            if let Imagem::Pronta {
                view, modo, grupo, ..
            } = img
            {
                *grupo = grupo_de_imagem(device, layout, view, am.de(*modo));
            }
        }
    }

    /// Pede a imagem; devolve se já está pronta. `verba` = bytes que ainda cabem no quadro.
    pub(crate) fn garantir(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        am: &Amostradores,
        t: &Arc<Textura>,
        esperar: bool,
        verba: &mut usize,
    ) -> bool {
        let limite = device.limits().max_texture_dimension_2d;
        let q = self.quadro;
        let vez = if self.notar {
            self.notadas.insert(chave(t));
            Vez::Perto
        } else {
            Vez::Longe
        };
        let (_, img, uso) = self.imagens.entry(chave(t)).or_insert_with(|| {
            let (tx, rx) = unbounded();
            let copia = t.clone();
            crate::tarefas::montar_na_vez(vez, move || {
                let _ = tx.send(gerar_niveis(&copia, limite));
            });
            (t.clone(), Imagem::Preparando(rx), q)
        });
        *uso = q;
        if let Imagem::Preparando(rx) = img {
            let r = if esperar {
                rx.recv().ok()
            } else {
                rx.try_recv().ok()
            };
            match r {
                Some(n) => *img = Imagem::Esperando(n),
                None => return false,
            }
        }
        if let Imagem::Esperando(n) = img {
            // a que passa da verba inteira entra sozinha num quadro
            if !esperar && n.bytes() > *verba && *verba < ENVIO_POR_QUADRO {
                return false;
            }
            *verba = verba.saturating_sub(n.bytes());
            let view = n.enviar(device, queue);
            let modo = n.modo;
            let grupo = grupo_de_imagem(device, layout, &view, am.de(modo));
            *img = Imagem::Pronta { view, modo, grupo };
        }
        true
    }

    pub(crate) fn grupo(&self, chave: usize) -> Option<&wgpu::BindGroup> {
        match self.imagens.get(&chave) {
            Some((_, Imagem::Pronta { grupo, .. }, _)) => Some(grupo),
            _ => None,
        }
    }

    pub(crate) fn vista(&self, chave: usize) -> Option<(&wgpu::TextureView, ModoAmostra)> {
        match self.imagens.get(&chave) {
            Some((_, Imagem::Pronta { view, modo, .. }, _)) => Some((view, *modo)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(w: u32, h: u32, srgb: bool, px: impl Fn(u32, u32) -> [u8; 4]) -> Textura {
        Textura {
            largura: w,
            altura: h,
            srgb,
            rgba: (0..h)
                .flat_map(|y| (0..w).flat_map(|x| px(x, y)).collect::<Vec<_>>())
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn niveis_ate_um_pixel() {
        let n = gerar_niveis(&t(8, 2, false, |_, _| [10, 20, 30, 255]), 4096);
        let tam: Vec<usize> = n.niveis.iter().map(Vec::len).collect();
        assert_eq!(tam, vec![64, 16, 8, 4]);
        assert_eq!(n.niveis[3], vec![10, 20, 30, 255]);
        let n = gerar_niveis(&t(8, 8, false, |_, _| [1, 2, 3, 4]), 4);
        assert_eq!((n.largura, n.niveis.len()), (4, 3));
    }

    #[test]
    fn media_linear_e_borda_sem_fundo() {
        // xadrez preto e branco: 50% de luz, que em sRGB é 188
        let n = gerar_niveis(
            &t(2, 2, true, |x, y| {
                let v = if (x + y) % 2 == 0 { 255 } else { 0 };
                [v, v, v, 255]
            }),
            64,
        );
        assert!((i32::from(n.niveis[1][0]) - 188).abs() <= 1);
        // vermelho opaco com preto transparente continua vermelho puro
        let n = gerar_niveis(
            &t(
                2,
                2,
                true,
                |x, _| if x == 0 { [255, 0, 0, 255] } else { [0; 4] },
            ),
            64,
        );
        assert_eq!(n.niveis[1], vec![255, 0, 0, 128]);
    }

    #[test]
    fn incompleta_vira_magenta() {
        let n = gerar_niveis(
            &Textura {
                largura: 4,
                altura: 4,
                ..Default::default()
            },
            64,
        );
        assert_eq!(n.niveis, vec![vec![255, 0, 255, 255]]);
    }
}
