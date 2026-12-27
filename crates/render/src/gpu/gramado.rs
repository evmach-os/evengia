//! Folhas do gramado na placa: um buffer por canteiro.

use super::visao::Tronco;
use crate::extract::gramado::{Canteiro, Folha, GramadoCena, com_as_que_crescem, fracao};
use glam::Vec3;
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Segmentos da folha em cada nível, e até que distância ele serve, m.
const NIVEIS: [(u16, f32); 3] = [(4, 7.0), (2, 22.0), (1, f32::MAX)];

/// Trecho de um canteiro a desenhar.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moita {
    chave: usize,
    nivel: usize,
    folhas: u32,
}

struct NaPlaca {
    folhas: Arc<Canteiro>,
    buffer: wgpu::Buffer,
    uso: u64,
}

pub(crate) struct GramadoGpu {
    canteiros: BTreeMap<usize, NaPlaca>,
    indices: wgpu::Buffer,
    faixas: Vec<std::ops::Range<u32>>,
    quadro: u64,
}

fn indices() -> (Vec<u16>, Vec<std::ops::Range<u32>>) {
    let (mut v, mut f) = (Vec::new(), Vec::new());
    for (n, (seg, _)) in NIVEIS.iter().enumerate() {
        let (ini, b) = (v.len() as u32, n as u16 * 16);
        for k in 0..seg - 1 {
            let i = b + k * 2;
            v.extend([i, i + 1, i + 2, i + 2, i + 1, i + 3]);
        }
        let i = b + (seg - 1) * 2;
        v.extend([i, i + 1, i + 2]);
        f.push(ini..v.len() as u32);
    }
    (v, f)
}

impl GramadoGpu {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let (v, faixas) = indices();
        Self {
            canteiros: BTreeMap::new(),
            indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("render: índices da grama"),
                contents: bytemuck::cast_slice(&v),
                usage: wgpu::BufferUsages::INDEX,
            }),
            faixas,
            quadro: 0,
        }
    }

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Unorm8x4, 2 => Unorm8x4, 3 => Unorm8x4, 4 => Snorm8x4
        ];
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Folha>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRS,
        }
    }

    /// Manda à placa o que falta e devolve o que se vê, de perto para longe.
    pub(crate) fn preparar(
        &mut self,
        device: &wgpu::Device,
        gramado: Option<&GramadoCena>,
        olho: Vec3,
        tronco: &Tronco,
    ) -> Vec<Moita> {
        self.quadro += 1;
        let Some(g) = gramado else {
            self.canteiros.clear();
            return Vec::new();
        };
        let mut v = Vec::new();
        for c in g.canteiros.iter() {
            if !tronco.ve(&c.limites) {
                continue;
            }
            let d = olho.clamp(c.limites.min, c.limites.max).distance(olho);
            let f = com_as_que_crescem(fracao(d, g.cheio, g.alcance));
            let f = (f / c.parte).min(1.0);
            let folhas = (c.folhas.len() as f32 * f).ceil() as u32;
            // a lista tem falhas onde não nasce grama: a folga cobre a diferença
            let folhas = (folhas + folhas / 16 + 8).min(c.folhas.len() as u32);
            if f <= 0.0 {
                continue;
            }
            let chave = Arc::as_ptr(c) as usize;
            let quadro = self.quadro;
            self.canteiros
                .entry(chave)
                .or_insert_with(|| NaPlaca {
                    folhas: c.clone(),
                    buffer: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("render: folhas da grama"),
                        contents: bytemuck::cast_slice(&c.folhas),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                    uso: 0,
                })
                .uso = quadro;
            let nivel = NIVEIS.iter().position(|n| d < n.1).unwrap_or(2);
            v.push(Moita {
                chave,
                nivel,
                folhas,
            });
        }
        // o que saiu da vista fica um pouco: quem olha em volta não reenvia tudo
        let quadro = self.quadro;
        self.canteiros
            .retain(|_, c| c.uso + 240 > quadro || Arc::strong_count(&c.folhas) > 1);
        v
    }

    /// Desenha, com a pipeline e o grupo 0 já postos.
    pub(crate) fn desenhar(&self, pass: &mut wgpu::RenderPass<'_>, moitas: &[Moita]) {
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
        for m in moitas {
            if let Some(c) = self.canteiros.get(&m.chave) {
                pass.set_vertex_buffer(0, c.buffer.slice(..));
                pass.draw_indexed(self.faixas[m.nivel].clone(), 0, 0..m.folhas);
            }
        }
    }
}
