//! Alturas da superfície da água refeitas na placa, entre uma malha da CPU e a seguinte.
//!
//! A CPU leva de décimos de segundo a mais de um segundo para refazer a malha de um rio. Com ela vem um
//! [`Mapa`]: o chão, as paredes e que colunas têm uma altura só. A placa soma as gotas de agora sobre o mapa, e os
//! vértices andam com a coluna deles. O mapa troca junto com a malha, então as duas concordam sobre onde a emenda
//! com a parte 3D passa. Sem isto, ou com erro, a malha da CPU vale como está.

use super::pipelines::Layouts;
use super::targets::GrowBuffer;
use super::uniform_buffer;
use crate::agua::Gota;
use crate::campo::colunas::Mapa;
use crate::error::RenderError;
use bytemuck::{Pod, Zeroable};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Os passos e sobre o que cada um anda.
const PASSOS: [(&str, Sobre); 10] = [
    ("limpar", Sobre::Caixas),
    ("niveis", Sobre::Gotas),
    ("topos", Sobre::Gotas),
    ("guardar", Sobre::Gotas),
    ("apoiar", Sobre::Gotas),
    ("colunas", Sobre::Colunas),
    ("alisar1", Sobre::Colunas),
    ("alisar2", Sobre::Colunas),
    ("subida", Sobre::Colunas),
    ("beira", Sobre::Colunas),
];

#[derive(Clone, Copy)]
enum Sobre {
    Caixas,
    Gotas,
    Colunas,
}

/// Palavras por caixa em `marca` e gotas que cabem em cada uma, como no shader.
const PALAVRAS: u32 = 8;
const CABEM: u32 = 32;
/// Grupos por linha do despacho, e invocações por linha nos passos de 64 em 64.
const LINHA: u32 = 4096;

/// Intervalo mínimo entre duas contas: a 60 quadros por segundo, sai uma a cada dois.
const INTERVALO: Duration = Duration::from_millis(20);

/// Buffers de armazenamento que a conta usa.
const ARMAZENAM: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Conta {
    n: [u32; 2],
    caixas: [u32; 2],
    origem: [f32; 2],
    celula: f32,
    h: f32,
    iso: f32,
    wnorm: f32,
    ymin: f32,
    nivel: f32,
    gotas: u32,
    ladrilhos: u32,
    linha: u32,
    folga: u32,
}

/// O que os vértices leem.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Janela {
    origem: [f32; 2],
    celula: f32,
    ligado: f32,
    n: [u32; 2],
    folga: [u32; 2],
}

pub(super) struct Alturas {
    passos: Vec<wgpu::ComputePipeline>,
    layout: wgpu::BindGroupLayout,
    conta: wgpu::Buffer,
    janela: wgpu::Buffer,
    gotas: GrowBuffer,
    fixo: GrowBuffer,
    ladrilhos: GrowBuffer,
    marca: GrowBuffer,
    lista: GrowBuffer,
    extra: GrowBuffer,
    a: GrowBuffer,
    b: GrowBuffer,
    grupo: wgpu::BindGroup,
    grupo_do_desenho: wgpu::BindGroup,
    /// Mapa que está na placa.
    mapa: Option<Arc<Mapa>>,
    enviadas: Vec<[f32; 4]>,
    rascunho: Vec<[f32; 4]>,
    ultima: Option<Instant>,
    /// Grupos de cada passo, quando este quadro refaz as alturas.
    despacho: Option<[(u32, u32); PASSOS.len()]>,
    vezes: u64,
    maior_buffer: u64,
}

fn grupo_do_desenho(
    device: &wgpu::Device,
    layouts: &Layouts,
    janela: &wgpu::Buffer,
    alturas: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("render: alturas da água"),
        layout: &layouts.alturas,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: janela.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: alturas.as_entire_binding(),
            },
        ],
    })
}

/// Para desenhar sem alturas: a janela zerada diz que não há.
pub(super) fn grupo_vazio(device: &wgpu::Device, layouts: &Layouts) -> wgpu::BindGroup {
    let janela = uniform_buffer(device, "render: água sem alturas", size_of::<Janela>());
    let nada = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("render: água sem alturas"),
        size: 16,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    grupo_do_desenho(device, layouts, &janela, &nada)
}

impl Alturas {
    pub(super) fn nova(device: &wgpu::Device, layouts: &Layouts) -> Result<Self, RenderError> {
        let limites = device.limits();
        if limites.max_storage_buffers_per_shader_stage < ARMAZENAM
            || limites.max_compute_workgroups_per_dimension < LINHA
            || device.adapter_info().device_type == wgpu::DeviceType::Cpu
        {
            return Err(RenderError::Dispositivo(
                "a placa não aceita a conta das alturas".into(),
            ));
        }
        let escopo = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let modulo = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("render_alturas.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/alturas.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: conta das alturas"),
            entries: &std::array::from_fn::<_, { ARMAZENAM as usize + 1 }, _>(|i| {
                wgpu::BindGroupLayoutEntry {
                    binding: i as u32,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: match i {
                            0 => wgpu::BufferBindingType::Uniform,
                            _ => wgpu::BufferBindingType::Storage { read_only: i < 4 },
                        },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }
            }),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: conta das alturas"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let passos = PASSOS
            .iter()
            .map(|(p, _)| {
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(p),
                    layout: Some(&pl),
                    module: &modulo,
                    entry_point: Some(p),
                    compilation_options: Default::default(),
                    cache: None,
                })
            })
            .collect();
        let novo = |label| GrowBuffer::new(device, label, wgpu::BufferUsages::STORAGE);
        let conta = uniform_buffer(device, "render: água (conta)", size_of::<Conta>());
        let janela = uniform_buffer(device, "render: água (janela)", size_of::<Janela>());
        let bufs = [
            "render: água (gotas)",
            "render: água (mapa)",
            "render: água (ladrilhos)",
            "render: água (caixas)",
            "render: água (listas)",
            "render: água (película)",
            "render: água (alturas)",
            "render: água (alturas prontas)",
        ]
        .map(novo);
        let grupo = grupo_da_conta(device, &layout, &conta, &bufs.each_ref());
        let grupo_do_desenho = grupo_do_desenho(device, layouts, &janela, &bufs[7].buffer);
        if let Some(e) = pollster::block_on(escopo.pop()) {
            return Err(RenderError::Dispositivo(e.to_string()));
        }
        let [gotas, fixo, ladrilhos, marca, lista, extra, a, b] = bufs;
        Ok(Self {
            passos,
            layout,
            conta,
            janela,
            gotas,
            fixo,
            ladrilhos,
            marca,
            lista,
            extra,
            a,
            b,
            grupo,
            grupo_do_desenho,
            mapa: None,
            enviadas: Vec::new(),
            rascunho: Vec::new(),
            ultima: None,
            despacho: None,
            vezes: 0,
            maior_buffer: limites
                .max_storage_buffer_binding_size
                .min(limites.max_buffer_size),
        })
    }

    pub(super) fn para_o_desenho(&self) -> &wgpu::BindGroup {
        &self.grupo_do_desenho
    }

    /// Quantas vezes as alturas já foram refeitas.
    pub(super) fn vezes(&self) -> u64 {
        self.vezes
    }

    /// Envia o que mudou e decide se este quadro refaz as alturas. `mapa` é o da malha que está em cena.
    pub(super) fn preparar(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &Layouts,
        mapa: Option<&Arc<Mapa>>,
        gotas: &[Gota],
        esperar: bool,
    ) {
        self.despacho = None;
        let Some(m) = mapa else {
            if self.mapa.take().is_some() {
                queue.write_buffer(&self.janela, 0, bytemuck::bytes_of(&Janela::default()));
            }
            return;
        };
        let trocou = self.mapa.as_ref().is_none_or(|v| !Arc::ptr_eq(v, m));
        let cedo = self.ultima.is_some_and(|t| t.elapsed() < INTERVALO);
        if cedo && !trocou && !esperar {
            return;
        }
        let cell = m.params.cell_size.max(1e-4);
        let h = m.params.kernel_radius.max(1e-4);
        let origem = m.de.map(|v| v as f32 * cell);
        let fim = [0, 1].map(|e| origem[e] + m.n[e] as f32 * cell);
        // só a água limpa: a lama é da malha 3D
        let mut v = std::mem::take(&mut self.rascunho);
        v.clear();
        let (mut ymin, mut raio) = (f32::MAX, 0f32);
        v.extend(
            gotas
                .iter()
                .filter(|g| {
                    let p = g.pos;
                    g.densidade < 0.5
                        && p.is_finite()
                        && p.x >= origem[0]
                        && p.x < fim[0]
                        && p.z >= origem[1]
                        && p.z < fim[1]
                })
                .map(|g| {
                    ymin = ymin.min(g.pos.y);
                    raio = raio.max(g.raio);
                    let w = (u32::from(meia(g.raio)) << 16) | u32::from(meia(g.espuma));
                    [g.pos.x, g.pos.y, g.pos.z, f32::from_bits(w)]
                }),
        );
        if v.is_empty() || (!trocou && iguais(&v, &self.enviadas)) {
            self.rascunho = v;
            // sem gota na janela, vale a malha
            if trocou {
                self.mapa = None;
                queue.write_buffer(&self.janela, 0, bytemuck::bytes_of(&Janela::default()));
            }
            return;
        }
        let colunas = u64::from(m.n[0]) * u64::from(m.n[1]);
        let caixas = m.n.map(|n| (n as f32 * cell / h).ceil() as u32 + 1);
        let k = u64::from(caixas[0]) * u64::from(caixas[1]);
        let n = v.len() as u64;
        let [marca, lista, extra] = [k * u64::from(PALAVRAS) * 4, k * u64::from(CABEM) * 4, n * 8];
        // os buffers crescem para a potência de dois seguinte
        let maior = [colunas * 16, n * 16, marca, lista].into_iter().max();
        if maior.is_some_and(|b| b.next_power_of_two() > self.maior_buffer) {
            if trocou {
                tracing::warn!("água grande demais para a placa: ela fica na malha da CPU");
                queue.write_buffer(&self.janela, 0, bytemuck::bytes_of(&Janela::default()));
            }
            self.mapa = Some(m.clone());
            self.rascunho = v;
            return;
        }
        let mut refez = false;
        for (b, bytes) in [
            (&mut self.marca, marca),
            (&mut self.lista, lista),
            (&mut self.extra, extra),
            (&mut self.a, colunas * 16),
            (&mut self.b, colunas * 16),
        ] {
            refez |= b.reserve(device, bytes);
        }
        refez |= self.gotas.write(device, queue, bytemuck::cast_slice(&v));
        if trocou {
            refez |= self
                .fixo
                .write(device, queue, bytemuck::cast_slice(&m.fixo));
            refez |= self
                .ladrilhos
                .write(device, queue, bytemuck::cast_slice(&m.ladrilhos));
            let j = Janela {
                origem,
                celula: cell,
                ligado: 1.0,
                n: m.n,
                folga: [0; 2],
            };
            queue.write_buffer(&self.janela, 0, bytemuck::bytes_of(&j));
        }
        if refez {
            self.grupo = grupo_da_conta(
                device,
                &self.layout,
                &self.conta,
                &[
                    &self.gotas,
                    &self.fixo,
                    &self.ladrilhos,
                    &self.marca,
                    &self.lista,
                    &self.extra,
                    &self.a,
                    &self.b,
                ],
            );
            self.grupo_do_desenho = grupo_do_desenho(device, layouts, &self.janela, &self.b.buffer);
        }
        let conta = Conta {
            n: m.n,
            caixas,
            origem,
            celula: cell,
            h,
            iso: m.params.iso,
            wnorm: 315.0 / (64.0 * std::f32::consts::PI * h * h * h),
            ymin: ymin - 0.01,
            nivel: 2.0 * raio.max(1e-4),
            gotas: v.len() as u32,
            ladrilhos: m.ladrilhos.len() as u32,
            linha: LINHA,
            folga: 0,
        };
        queue.write_buffer(&self.conta, 0, bytemuck::bytes_of(&conta));
        self.despacho = Some(PASSOS.map(|(_, s)| match s {
            Sobre::Caixas => (LINHA / 64, (k as u32 * PALAVRAS).div_ceil(LINHA)),
            Sobre::Gotas => (LINHA / 64, conta.gotas.div_ceil(LINHA)),
            // nove grupos de 8 × 8 por ladrilho
            Sobre::Colunas => {
                let g = conta.ladrilhos * 9;
                (g.min(LINHA), g.div_ceil(LINHA))
            }
        }));
        self.mapa = Some(m.clone());
        self.rascunho = std::mem::replace(&mut self.enviadas, v);
        self.ultima = Some(Instant::now());
        self.vezes += 1;
    }

    /// Grava a conta, se este quadro a refaz.
    pub(super) fn gravar(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(d) = &self.despacho else { return };
        let mut p = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("render: alturas da água"),
            timestamp_writes: None,
        });
        p.set_bind_group(0, &self.grupo, &[]);
        for (passo, (x, y)) in self.passos.iter().zip(d) {
            p.set_pipeline(passo);
            p.dispatch_workgroups(*x, *y, 1);
        }
    }
}

fn iguais(a: &[[f32; 4]], b: &[[f32; 4]]) -> bool {
    bytemuck::cast_slice::<_, u8>(a) == bytemuck::cast_slice::<_, u8>(b)
}

fn grupo_da_conta(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    conta: &wgpu::Buffer,
    bufs: &[&GrowBuffer; ARMAZENAM as usize],
) -> wgpu::BindGroup {
    let entradas: Vec<wgpu::BindGroupEntry<'_>> = [conta]
        .into_iter()
        .chain(bufs.iter().map(|b| &b.buffer))
        .enumerate()
        .map(|(i, b)| wgpu::BindGroupEntry {
            binding: i as u32,
            resource: b.as_entire_binding(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("render: conta das alturas"),
        layout,
        entries: &entradas,
    })
}

/// Meia precisão, para valores de 0 a 65 mil.
fn meia(v: f32) -> u16 {
    let b = v.max(0.0).to_bits();
    if b < 0x3880_0000 {
        0
    } else {
        (((b - 0x3800_0000) + 0x1000) >> 13).min(0x7bff) as u16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meia_precisao() {
        assert_eq!(
            [0.0, 1.0, 0.25, 0.05].map(meia),
            [0, 0x3c00, 0x3400, 0x2a66]
        );
        assert_eq!(meia(1e9), 0x7bff);
    }
}
