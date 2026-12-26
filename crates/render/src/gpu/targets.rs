//! Recursos de GPU reaproveitados entre quadros: buffers que crescem sob demanda, alvos de
//! renderização que dependem do tamanho, mapa de sombras e leitura de volta para a CPU.

use super::pipelines::{
    DEPTH_FORMAT, HDR_FORMAT, Layouts, MASCARA_FORMAT, OVERLAY_FORMAT, Pipelines,
};

/// Buffer de vértices/instâncias/índices que só cresce (dobra de tamanho quando falta).
pub(crate) struct GrowBuffer {
    pub buffer: wgpu::Buffer,
    capacity: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowBuffer {
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
    ) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let capacity = 4096;
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: capacity,
                usage,
                mapped_at_creation: false,
            }),
            capacity,
            usage,
            label,
        }
    }

    /// Copia `data` para o início do buffer, recriando-o maior se preciso. Devolve `true` se o
    /// buffer foi recriado (os grupos que o usam precisam ser refeitos).
    pub(crate) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &[u8],
    ) -> bool {
        if data.is_empty() {
            return false;
        }
        debug_assert!((data.len() as u64).is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT));
        let novo = self.reserve(device, data.len() as u64);
        queue.write_buffer(&self.buffer, 0, data);
        novo
    }

    /// Garante a capacidade (o conteúdo se perde quando cresce).
    pub(crate) fn reserve(&mut self, device: &wgpu::Device, needed: u64) -> bool {
        if needed <= self.capacity {
            return false;
        }
        self.capacity = needed.next_power_of_two();
        self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(self.label),
            size: self.capacity,
            usage: self.usage,
            mapped_at_creation: false,
        });
        true
    }
}

/// Pedaço comparado e reenviado por [`BufferDiferencial`], bytes.
const PEDACO: usize = 16 * 1024;

/// Partes de `novo` diferentes de `velho`, em pedaços vizinhos juntos (deslocamentos em bytes).
pub(crate) fn diferencas(velho: &[u8], novo: &[u8]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for ini in (0..novo.len()).step_by(PEDACO) {
        let fim = (ini + PEDACO).min(novo.len());
        if velho.get(ini..fim) == Some(&novo[ini..fim]) {
            continue;
        }
        match out.last_mut() {
            Some(r) if r.end == ini => r.end = fim,
            _ => out.push(ini..fim),
        }
    }
    out
}

/// Buffer que guarda uma cópia do último conteúdo e só envia o que mudou.
pub(crate) struct BufferDiferencial {
    pub gpu: GrowBuffer,
    enviado: Vec<u8>,
}

impl BufferDiferencial {
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
    ) -> Self {
        Self {
            gpu: GrowBuffer::new(device, label, usage),
            enviado: Vec::new(),
        }
    }

    /// Devolve (o buffer foi recriado, bytes enviados).
    pub(crate) fn write(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &[u8],
    ) -> (bool, usize) {
        let novo = self.gpu.reserve(device, data.len() as u64);
        if novo {
            self.enviado.clear();
        }
        let mut bytes = 0;
        for r in diferencas(&self.enviado, data) {
            bytes += r.len();
            queue.write_buffer(&self.gpu.buffer, r.start as u64, &data[r]);
        }
        if bytes > 0 || self.enviado.len() > data.len() {
            // o que sobra depois do fim continua igual na GPU: só cresce
            if self.enviado.len() < data.len() {
                self.enviado.resize(data.len(), 0);
            }
            self.enviado[..data.len()].copy_from_slice(data);
        }
        (novo, bytes)
    }
}

/// Mapas de sombra: uma camada por cascata ou face.
pub(crate) struct ShadowMap {
    pub size: u32,
    pub camadas: Vec<wgpu::TextureView>,
    /// Todas as camadas (leitura no shader).
    pub view: wgpu::TextureView,
}

impl ShadowMap {
    pub(crate) fn new(device: &wgpu::Device, size: u32, camadas: u32) -> Self {
        let size = size.max(1);
        let camadas = camadas.max(1);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render: mapa de sombras"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: camadas,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let vista = |base: u32, n: u32, dim| {
            tex.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dim),
                base_array_layer: base,
                array_layer_count: Some(n),
                ..Default::default()
            })
        };
        Self {
            size,
            camadas: (0..camadas)
                .map(|k| vista(k, 1, wgpu::TextureViewDimension::D2))
                .collect(),
            view: vista(0, camadas, wgpu::TextureViewDimension::D2Array),
        }
    }
}

fn tex(
    device: &wgpu::Device,
    label: &str,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    samples: u32,
    mips: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: mips,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// Alvos que dependem do tamanho da imagem e das amostras de MSAA.
pub(crate) struct Targets {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    /// Níveis de bloom pedidos pelo preset (os criados podem ser menos em imagens pequenas).
    pub bloom_requested: u32,
    /// Cor HDR multiamostrada (só com MSAA).
    pub hdr_ms: Option<wgpu::TextureView>,
    /// Cor HDR resolvida (lida pelo bloom e pela composição).
    pub hdr: wgpu::TextureView,
    pub depth: wgpu::TextureView,
    pub overlay_ms: Option<wgpu::TextureView>,
    pub overlay: wgpu::TextureView,
    /// Código do destaque de cada pixel (contorno de seleção).
    pub mascara: wgpu::TextureView,
    /// Uma vista por nível da cadeia de bloom.
    pub bloom_mips: Vec<wgpu::TextureView>,
    /// Grupo de leitura do HDR resolvido (pré-filtro).
    pub bloom_from_hdr: wgpu::BindGroup,
    /// `bloom_read[i]` lê o nível `i`.
    pub bloom_read: Vec<wgpu::BindGroup>,
    pub composite: wgpu::BindGroup,
    pub scene_depth: wgpu::BindGroup,
    hdr_tex: wgpu::Texture,
    historia: [(wgpu::Texture, wgpu::TextureView); 2],
    temporal: [wgpu::BindGroup; 2],
}

impl Targets {
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        pipelines: &Pipelines,
        sampler: &wgpu::Sampler,
        bloom_buf: &wgpu::Buffer,
        post_buf: &wgpu::Buffer,
        temporal_buf: &wgpu::Buffer,
        width: u32,
        height: u32,
        bloom_levels: u32,
    ) -> Self {
        let samples = pipelines.samples;
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let rtt = rt | wgpu::TextureUsages::TEXTURE_BINDING;
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let hdr_ms = (samples > 1).then(|| {
            view(&tex(
                device,
                "render: hdr msaa",
                width,
                height,
                HDR_FORMAT,
                samples,
                1,
                rt,
            ))
        });
        let hdr_tex = tex(
            device,
            "render: hdr",
            width,
            height,
            HDR_FORMAT,
            1,
            1,
            rtt | wgpu::TextureUsages::COPY_DST,
        );
        let hdr = view(&hdr_tex);
        let historia: [(wgpu::Texture, wgpu::TextureView); 2] = std::array::from_fn(|_| {
            let t = tex(
                device,
                "render: história",
                width,
                height,
                HDR_FORMAT,
                1,
                1,
                rtt | wgpu::TextureUsages::COPY_SRC,
            );
            let v = view(&t);
            (t, v)
        });
        let depth = view(&tex(
            device,
            "render: profundidade",
            width,
            height,
            DEPTH_FORMAT,
            samples,
            1,
            rtt,
        ));
        let overlay_ms = (samples > 1).then(|| {
            view(&tex(
                device,
                "render: camada msaa",
                width,
                height,
                OVERLAY_FORMAT,
                samples,
                1,
                rt,
            ))
        });
        let overlay = view(&tex(
            device,
            "render: camada",
            width,
            height,
            OVERLAY_FORMAT,
            1,
            1,
            rtt,
        ));

        let mascara = view(&tex(
            device,
            "render: máscara do contorno",
            width,
            height,
            MASCARA_FORMAT,
            1,
            1,
            rtt,
        ));

        // cadeia de bloom: começa na metade da resolução
        let bw = (width / 2).max(1);
        let bh = (height / 2).max(1);
        let max_mips = 32 - bw.min(bh).max(1).leading_zeros();
        let mips = bloom_levels.clamp(1, max_mips.max(1));
        let bloom_tex = tex(device, "render: bloom", bw, bh, HDR_FORMAT, 1, mips, rtt);
        let mut bloom_mips = Vec::new();
        for m in 0..mips {
            bloom_mips.push(bloom_tex.create_view(&wgpu::TextureViewDescriptor {
                label: Some("render: bloom nível"),
                base_mip_level: m,
                mip_level_count: Some(1),
                ..Default::default()
            }));
        }
        let bloom_group = |v: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("render: bloom leitura"),
                layout: &layouts.bloom,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(v),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: bloom_buf.as_entire_binding(),
                    },
                ],
            })
        };
        let bloom_from_hdr = bloom_group(&hdr);
        let bloom_read = bloom_mips.iter().map(bloom_group).collect();
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render: composição"),
            layout: &layouts.composite,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&bloom_mips[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&overlay),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: post_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&mascara),
                },
            ],
        });
        // quem escreve na história k lê a outra
        let temporal = [1usize, 0].map(|outra| {
            use wgpu::BindingResource as R;
            let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("render: temporal"),
                layout: &pipelines.temporal_grupo,
                entries: &[
                    e(0, temporal_buf.as_entire_binding()),
                    e(1, R::TextureView(&hdr)),
                    e(2, R::TextureView(&historia[outra].1)),
                    e(3, R::Sampler(sampler)),
                    e(4, R::TextureView(&depth)),
                ],
            })
        });
        let scene_depth = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render: profundidade da cena"),
            layout: &pipelines.scene_depth,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&depth),
            }],
        });
        Self {
            width,
            height,
            samples,
            bloom_requested: bloom_levels,
            hdr_ms,
            hdr,
            depth,
            overlay_ms,
            overlay,
            mascara,
            bloom_mips,
            bloom_from_hdr,
            bloom_read,
            composite,
            scene_depth,
            hdr_tex,
            historia,
            temporal,
        }
    }

    /// Mistura a cena com a história `1 - lado`, guarda em `lado` e devolve à cena.
    pub(crate) fn acumular(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        lado: usize,
    ) {
        super::fullscreen_pass(
            encoder,
            "render: temporal",
            &self.historia[lado].1,
            pipeline,
            &self.temporal[lado],
            true,
        );
        encoder.copy_texture_to_texture(
            self.historia[lado].0.as_image_copy(),
            self.hdr_tex.as_image_copy(),
            self.hdr_tex.size(),
        );
    }

    /// Vista onde a cena HDR é desenhada e, com MSAA, a de resolução.
    pub(crate) fn hdr_attachment(&self) -> (&wgpu::TextureView, Option<&wgpu::TextureView>) {
        match &self.hdr_ms {
            Some(ms) => (ms, Some(&self.hdr)),
            None => (&self.hdr, None),
        }
    }

    /// Vista da camada de depuração e, com MSAA, a de resolução.
    pub(crate) fn overlay_attachment(&self) -> (&wgpu::TextureView, Option<&wgpu::TextureView>) {
        match &self.overlay_ms {
            Some(ms) => (ms, Some(&self.overlay)),
            None => (&self.overlay, None),
        }
    }
}

/// Textura de saída e buffer de leitura para os prints headless.
pub(crate) struct Readback {
    pub width: u32,
    pub height: u32,
    pub padded_row: u32,
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub buffer: wgpu::Buffer,
}

impl Readback {
    pub(crate) const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = tex(
            device,
            "render: saída do print",
            width,
            height,
            Self::FORMAT,
            1,
            1,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let padded_row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("render: leitura do print"),
            size: padded_row as u64 * height as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            width,
            height,
            padded_row,
            view: texture.create_view(&wgpu::TextureViewDescriptor::default()),
            texture,
            buffer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_o_que_mudou_e_reenviado() {
        let a = vec![7u8; PEDACO * 5 + 100];
        assert!(diferencas(&a, &a).is_empty());
        assert_eq!(diferencas(&[], &a), vec![0..a.len()]);
        let mut b = a.clone();
        b[PEDACO * 2 + 5] = 1;
        assert_eq!(diferencas(&a, &b), vec![PEDACO * 2..PEDACO * 3]);
        b[PEDACO * 3] = 1;
        assert_eq!(diferencas(&a, &b), vec![PEDACO * 2..PEDACO * 4]);
        b.truncate(PEDACO);
        assert!(diferencas(&a, &b).is_empty());
        let mut c = a.clone();
        c.extend([1, 2, 3, 4]);
        assert_eq!(diferencas(&a, &c), vec![PEDACO * 5..c.len()]);
    }
}
