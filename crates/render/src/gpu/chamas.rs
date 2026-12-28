//! Chamas na placa: os campos de todos os volumes numa textura só, e o ruído que dá forma às línguas.

use super::ar_do_fogo::ArGpu;
use crate::extract::chamas::{CAMPO, ChamaCena, LINGUA, VOLUMES_MAX};
use crate::quality::QualitySettings;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sim_core::DetRng;

/// Fagulhas de um volume, no máximo (igual ao shader).
pub(crate) const FAGULHAS: u32 = 48;
/// Lado do cubo de ruído.
const RUIDO: u32 = 64;
/// Volumes por linha e por camada do atlas.
const LINHA: usize = 6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct VolumeGpu {
    origem: [f32; 4],
    minimo: [f32; 4],
    maximo: [f32; 4],
    miolo: [f32; 4],
    borda: [f32; 4],
    base: [f32; 4],
    jeito: [f32; 4],
    atlas: [f32; 4],
    resto: [f32; 4],
    ar: [f32; 4],
    troca: [f32; 4],
}

/// Recursos das chamas; nascem na primeira cena que tem uma.
pub(crate) struct ChamasGpu {
    volumes: wgpu::Buffer,
    atlas: wgpu::Texture,
    /// Um por metade do gás do ar próprio.
    grupos: [wgpu::BindGroup; 2],
    ar: Option<ArGpu>,
    ruido: wgpu::TextureView,
    amostradores: [wgpu::Sampler; 2],
    /// Fagulhas de cada volume.
    pub fagulhas: Vec<u32>,
    /// Placa fraca: menos passos e um ruído só, antes de o quadro perder resolução.
    leve: bool,
}

/// Tempo por milhão de células do ar em que a placa passa a ser tratada como fraca, e em que deixa de ser, ms.
const PLACA_FRACA: f32 = 0.12;
const PLACA_BOA: f32 = 0.08;

pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let os_dois = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let entrada = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: os_dois,
        ty,
        count: None,
    };
    let volume = wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D3,
        multisampled: false,
    };
    let filtro = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("render: chamas"),
        entries: &[
            entrada(
                0,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
            ),
            entrada(1, volume),
            entrada(2, filtro),
            entrada(3, volume),
            entrada(4, filtro),
            entrada(5, volume),
            entrada(6, volume),
        ],
    })
}

pub(super) fn textura(
    device: &wgpu::Device,
    label: &str,
    lado: [u32; 3],
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: lado[0],
            height: lado[1],
            depth_or_array_layers: lado[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format,
        usage,
        view_formats: &[],
    })
}

pub(super) fn gravar(
    fila: &wgpu::Queue,
    t: &wgpu::Texture,
    canto: [u32; 3],
    lado: [u32; 3],
    bytes: &[u8],
    por_texel: u32,
) {
    fila.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: t,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: canto[0],
                y: canto[1],
                z: canto[2],
            },
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(lado[0] * por_texel),
            rows_per_image: Some(lado[1]),
        },
        wgpu::Extent3d {
            width: lado[0],
            height: lado[1],
            depth_or_array_layers: lado[2],
        },
    );
}

pub(super) fn canto(k: usize) -> [u32; 3] {
    [
        ((k % LINHA) * CAMPO[0]) as u32,
        0,
        ((k / LINHA) * CAMPO[2]) as u32,
    ]
}

fn grupos(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    volumes: &wgpu::Buffer,
    atlas: &wgpu::Texture,
    ruido: &wgpu::TextureView,
    amostradores: &[wgpu::Sampler; 2],
    ar: Option<&ArGpu>,
) -> [wgpu::BindGroup; 2] {
    let atlas = atlas.create_view(&Default::default());
    std::array::from_fn(|k| {
        let (gas, vento) = ar.map_or((&atlas, &atlas), |a| (&a.gas[k], &a.ar));
        let t = |v| wgpu::BindingResource::TextureView(v);
        let entradas = [
            volumes.as_entire_binding(),
            t(&atlas),
            wgpu::BindingResource::Sampler(&amostradores[0]),
            t(ruido),
            wgpu::BindingResource::Sampler(&amostradores[1]),
            t(gas),
            t(vento),
        ];
        let entradas: Vec<_> = (0..)
            .zip(entradas)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render: chamas"),
            layout,
            entries: &entradas,
        })
    })
}

impl ChamasGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        fila: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let uso = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        let camadas = VOLUMES_MAX.div_ceil(LINHA);
        let atlas = textura(
            device,
            "render: campos das chamas",
            [
                (LINHA * CAMPO[0]) as u32,
                CAMPO[1] as u32,
                (camadas * CAMPO[2]) as u32,
            ],
            wgpu::TextureFormat::Rg8Unorm,
            uso,
        );
        let ruido = textura(
            device,
            "render: ruído das chamas",
            [RUIDO; 3],
            wgpu::TextureFormat::Rgba8Unorm,
            uso,
        );
        let mut rng = DetRng::new(0x6368_616d_6173);
        let bytes: Vec<u8> = (0..RUIDO.pow(3) * 4)
            .map(|_| rng.range_f32(0.0, 255.99) as u8)
            .collect();
        gravar(fila, &ruido, [0; 3], [RUIDO; 3], &bytes, 4);
        let volumes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("render: volumes de chama"),
            size: (VOLUMES_MAX * size_of::<VolumeGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let amostrador = |modo| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("render: chamas"),
                address_mode_u: modo,
                address_mode_v: modo,
                address_mode_w: modo,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let amostradores = [
            amostrador(wgpu::AddressMode::ClampToEdge),
            amostrador(wgpu::AddressMode::Repeat),
        ];
        let ruido = ruido.create_view(&Default::default());
        // sem ar próprio, qualquer textura serve no lugar dele
        let grupos = grupos(
            device,
            layout,
            &volumes,
            &atlas,
            &ruido,
            &amostradores,
            None,
        );
        Self {
            volumes,
            atlas,
            grupos,
            ar: None,
            ruido,
            amostradores,
            fagulhas: Vec::new(),
            leve: false,
        }
    }

    pub(crate) fn grupo(&self) -> &wgpu::BindGroup {
        &self.grupos[self.ar.as_ref().map_or(0, |a| a.paridade)]
    }

    /// Recebe o tempo do ar na placa, ms.
    pub(crate) fn medido(&mut self, ms: f32) {
        let Some(a) = &mut self.ar else { return };
        a.medido(ms);
        if let Some(v) = a.por_milhao {
            self.leve = v > if self.leve { PLACA_BOA } else { PLACA_FRACA };
        }
    }

    /// Grava os passos do ar.
    pub(crate) fn gravar_ar(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(a) = &self.ar {
            a.gravar(encoder);
        }
    }

    /// Envia as chamas `quais` de `chamas`, nessa ordem. `exposicao` = a do quadro: à noite ela sobe, e a chama não
    /// pode virar um borrão branco.
    pub(crate) fn enviar(
        &mut self,
        fila: &wgpu::Queue,
        chamas: &[ChamaCena],
        quais: &[u32],
        olho: Vec3,
        s: &QualitySettings,
        exposicao: f32,
        tempo: f32,
        (device, layout): (&wgpu::Device, &wgpu::BindGroupLayout),
    ) {
        self.fagulhas.clear();
        let quais = &quais[..quais.len().min(VOLUMES_MAX)];
        let com_ar = quais.iter().any(|&i| chamas[i as usize].ar.is_some());
        if com_ar && s.flame_air > 0 && self.ar.is_none() {
            let atlas = self.atlas.create_view(&Default::default());
            let [liso, volta] = &self.amostradores;
            let ar = ArGpu::new(
                device,
                &atlas,
                &self.ruido,
                liso,
                volta,
                &super::pipelines::ar_do_fogo(),
            );
            self.grupos = grupos(
                device,
                layout,
                &self.volumes,
                &self.atlas,
                &self.ruido,
                &self.amostradores,
                Some(&ar),
            );
            self.ar = Some(ar);
        }
        let leve = self.leve || s.flame_steps < 18;
        let voltas = s.flame_pressure.min(if leve { 8 } else { u32::MAX });
        let teto = if leve {
            s.flame_air.min(2)
        } else {
            s.flame_air
        };
        let lugares = match &mut self.ar {
            Some(a) => a.preparar(fila, chamas, quais, tempo, (teto, voltas)),
            None => vec![None; quais.len()],
        };
        let dados: Vec<VolumeGpu> = (quais.iter().enumerate())
            .map(|(k, &i)| {
                let c = &chamas[i as usize];
                let onde = canto(k);
                let bytes: &[u8] = bytemuck::cast_slice(&c.campo);
                gravar(fila, &self.atlas, onde, CAMPO.map(|v| v as u32), bytes, 2);
                let meio = (c.caixa.min + c.caixa.max) * 0.5;
                let longe = (meio.distance(olho) / c.altura.max(0.1)).max(1.0);
                // de longe a chama tem poucos pixels: menos passos dão o mesmo desenho
                let beira = c.ar.as_ref().and_then(|a| a.beira);
                let cheios = if leve { 8 } else { s.flame_steps };
                let passos = (cheios as f32 * (10.0 / longe).powf(0.5).clamp(0.35, 1.0)).max(6.0);
                let p = &c.perfil;
                let fagulhas = p.fagulhas * (1.2 * c.potencia_kw.sqrt()).min(FAGULHAS as f32);
                let vistas = if longe > 40.0 { 0.0 } else { fagulhas };
                self.fagulhas.push((vistas as u32).min(FAGULHAS));
                let lingua = (LINGUA * c.altura).clamp(0.03, 0.8);
                let v = |a: Vec3, w: f32| a.extend(w).to_array();
                VolumeGpu {
                    origem: v(c.origem, c.celula),
                    minimo: v(c.caixa.min, c.altura),
                    maximo: v(c.caixa.max, c.peso),
                    miolo: v(p.miolo, 2.5 * p.brilho / exposicao.max(0.1).powf(0.8)),
                    borda: v(p.borda, p.pe),
                    base: v(p.base, 0.5),
                    jeito: [
                        c.inclina.x,
                        c.inclina.y,
                        lingua,
                        (0.95 * (9.8 * c.altura).sqrt()).max(0.5),
                    ],
                    atlas: [onde[0] as f32, onde[1] as f32, onde[2] as f32, passos],
                    ar: c.ar.as_ref().map_or([0.0; 4], |a| v(a.origem, a.celula)),
                    troca: [
                        lugares[k].map_or(0.0, |l| l.1),
                        f32::from(u8::from(leve)),
                        beira.unwrap_or(0.0),
                        f32::from(u8::from(beira.is_some())),
                    ],
                    resto: [
                        lugares[k].map_or(-1.0, |l| l.0 as f32),
                        // a fuligem tapa o que está atrás; o gás que queima inteiro deixa ver
                        0.75 * p.brilho.min(1.0),
                        f32::from(u8::from(s.flame_steps > 14 && longe < 12.0)),
                        2.6 / (0.22 * c.altura).clamp(0.03, 1.0),
                    ],
                }
            })
            .collect();
        if !dados.is_empty() {
            fila.write_buffer(&self.volumes, 0, bytemuck::cast_slice(&dados));
        }
    }
}
