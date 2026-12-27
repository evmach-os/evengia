//! Layouts de bind group, montagem dos shaders e criação dos pipelines.

use super::types::{
    IconeInstance, LineInstance, MarcaInstancia, MeshVertex, ModeloVertex, ParticleInstance,
    SpriteInstance, layout_base, layout_ordem,
};
use crate::agua::VerticeAgua;
use crate::scene::Juntas;
use std::borrow::Cow;

pub(crate) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
pub(crate) const OVERLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(crate) const MASCARA_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

const COMMON: &str = include_str!("../shaders/common.wgsl");
const PARTICLES: &str = include_str!("../shaders/particles.wgsl");
const MESH: &str = include_str!("../shaders/mesh.wgsl");
const SKY: &str = include_str!("../shaders/sky.wgsl");
const TRANSPARENT: &str = include_str!("../shaders/transparent.wgsl");
const LINES: &str = include_str!("../shaders/lines.wgsl");
const BLOOM: &str = include_str!("../shaders/bloom.wgsl");
const COMPOSITE: &str = include_str!("../shaders/composite.wgsl");
const MARCAS: &str = include_str!("../shaders/marcas.wgsl");
const TEMPORAL: &str = include_str!("../shaders/temporal.wgsl");
const MODELO: &str = concat!(
    include_str!("../shaders/superficie.wgsl"),
    include_str!("../shaders/modelo.wgsl")
);
const SPRITE: &str = include_str!("../shaders/sprite.wgsl");
const EMISSOR: &str = include_str!("../shaders/emissor.wgsl");
const ARVORE: &str = include_str!("../shaders/arvore.wgsl");
const CHAMA: &str = include_str!("../shaders/chama.wgsl");
const AR_DO_FOGO: &str = include_str!("../shaders/ar_do_fogo.wgsl");
const GRAMADO: &str = include_str!("../shaders/gramado.wgsl");
const ICONES: &str = include_str!("../shaders/icones.wgsl");

/// Fonte completa de cada shader, como vai para a GPU (com e sem MSAA).
fn fontes(ms: bool) -> Vec<(&'static str, String)> {
    let cena = |s: &str| format!("{COMMON}\n{s}");
    let tipo = if ms {
        "texture_depth_multisampled_2d"
    } else {
        "texture_depth_2d"
    };
    vec![
        ("render_particles.wgsl", cena(PARTICLES)),
        ("render_mesh.wgsl", cena(MESH)),
        ("render_sky.wgsl", cena(SKY)),
        (
            "render_transparent.wgsl",
            cena(&TRANSPARENT.replace("SCENE_DEPTH_TYPE", tipo)),
        ),
        ("render_lines.wgsl", cena(LINES)),
        ("render_modelo.wgsl", cena(MODELO)),
        ("render_sprite.wgsl", cena(SPRITE)),
        ("render_emissor.wgsl", cena(EMISSOR)),
        ("render_icones.wgsl", cena(ICONES)),
        (
            "render_marcas.wgsl",
            cena(&MARCAS.replace("SCENE_DEPTH_TYPE", tipo)),
        ),
        ("render_arvore.wgsl", cena(ARVORE)),
        (
            "render_chama.wgsl",
            cena(&CHAMA.replace("SCENE_DEPTH_TYPE", tipo)),
        ),
        ("render_gramado.wgsl", cena(GRAMADO)),
        ("render_bloom.wgsl", BLOOM.to_string()),
        ("render_composite.wgsl", COMPOSITE.to_string()),
        (
            "render_temporal.wgsl",
            TEMPORAL.replace("SCENE_DEPTH_TYPE", tipo),
        ),
    ]
}

/// Shader do ar dos fogos próximos.
pub(super) fn ar_do_fogo() -> String {
    AR_DO_FOGO.to_string()
}

/// Módulos dos shaders de cena.
struct Modulos {
    particles: wgpu::ShaderModule,
    mesh: wgpu::ShaderModule,
    sky: wgpu::ShaderModule,
    transparent: wgpu::ShaderModule,
    lines: wgpu::ShaderModule,
    modelo: wgpu::ShaderModule,
    sprite: wgpu::ShaderModule,
    emissor: wgpu::ShaderModule,
    icones: wgpu::ShaderModule,
    marcas: wgpu::ShaderModule,
    arvore: wgpu::ShaderModule,
    chama: wgpu::ShaderModule,
    gramado: wgpu::ShaderModule,
}

impl Modulos {
    fn new(device: &wgpu::Device, ms: bool) -> Self {
        let mut v = fontes(ms)
            .into_iter()
            .map(|(nome, src)| module(device, nome, src));
        let mut prox = || v.next().expect("a lista de shaders tem um por módulo");
        Self {
            particles: prox(),
            mesh: prox(),
            sky: prox(),
            transparent: prox(),
            lines: prox(),
            modelo: prox(),
            sprite: prox(),
            emissor: prox(),
            icones: prox(),
            marcas: prox(),
            arvore: prox(),
            chama: prox(),
            gramado: prox(),
        }
    }
}

/// Layouts de bind group que não dependem da qualidade.
pub(crate) struct Layouts {
    pub frame: wgpu::BindGroupLayout,
    pub bloom: wgpu::BindGroupLayout,
    pub composite: wgpu::BindGroupLayout,
    pub material: wgpu::BindGroupLayout,
    pub imagem: wgpu::BindGroupLayout,
    pub emissor: wgpu::BindGroupLayout,
    pub arvore: wgpu::BindGroupLayout,
    /// Alturas da água, para os vértices dela.
    pub alturas: wgpu::BindGroupLayout,
    pub chamas: wgpu::BindGroupLayout,
    pub main_pl: wgpu::PipelineLayout,
    pub material_pl: wgpu::PipelineLayout,
    pub imagem_pl: wgpu::PipelineLayout,
    pub emissor_pl: wgpu::PipelineLayout,
    pub arvore_pl: wgpu::PipelineLayout,
    pub composite_pl: wgpu::PipelineLayout,
    pub composite_module: wgpu::ShaderModule,
    pub bloom_prefilter: wgpu::RenderPipeline,
    pub bloom_down: wgpu::RenderPipeline,
    pub bloom_up: wgpu::RenderPipeline,
}

fn module(device: &wgpu::Device, label: &str, src: String) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(Cow::Owned(src)),
    })
}

fn tex_entry(
    binding: u32,
    sample: wgpu::TextureSampleType,
    ms: bool,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: sample,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: ms,
        },
        count: None,
    }
}

fn uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn sampler_entry(binding: u32, ty: wgpu::SamplerBindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Sampler(ty),
        count: None,
    }
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn depth_array_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

fn float_tex() -> wgpu::TextureSampleType {
    wgpu::TextureSampleType::Float { filterable: true }
}

fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    fs: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Layouts {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: frame"),
            entries: &[
                uniform_entry(0),
                depth_array_entry(1),
                sampler_entry(2, wgpu::SamplerBindingType::Comparison),
                uniform_entry(3),
                storage_entry(4),
                depth_array_entry(5),
                storage_entry(6),
                storage_entry(7),
                storage_entry(8),
                storage_entry(9),
                storage_entry(10),
            ],
        });
        let alturas = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: alturas da água"),
            entries: &[uniform_entry(0), storage_entry(1)].map(|e| wgpu::BindGroupLayoutEntry {
                visibility: wgpu::ShaderStages::VERTEX,
                ..e
            }),
        });
        let filtro = wgpu::SamplerBindingType::Filtering;
        let mut entradas = vec![uniform_entry(0)];
        for k in 0..5 {
            entradas.push(tex_entry(1 + k * 2, float_tex(), false));
            entradas.push(sampler_entry(2 + k * 2, filtro));
        }
        let material = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: material"),
            entries: &entradas,
        });
        let imagem = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: imagem"),
            entries: &[tex_entry(0, float_tex(), false), sampler_entry(1, filtro)],
        });
        let emissor = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: emissor"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(size_of::<
                            super::types::EmissorUniform,
                        >() as u64),
                    },
                    ..uniform_entry(0)
                },
                tex_entry(1, float_tex(), false),
                sampler_entry(2, filtro),
            ],
        });
        let bloom = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: bloom"),
            entries: &[
                tex_entry(0, float_tex(), false),
                sampler_entry(1, wgpu::SamplerBindingType::Filtering),
                uniform_entry(2),
            ],
        });
        let composite = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: composite"),
            entries: &[
                tex_entry(0, float_tex(), false),
                tex_entry(1, float_tex(), false),
                tex_entry(2, float_tex(), false),
                sampler_entry(3, wgpu::SamplerBindingType::Filtering),
                uniform_entry(4),
                tex_entry(5, float_tex(), false),
            ],
        });
        let com_grupo = |label: &str, g: &wgpu::BindGroupLayout| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(&frame), Some(g)],
                immediate_size: 0,
            })
        };
        let material_pl = com_grupo("render: material", &material);
        let imagem_pl = com_grupo("render: imagem", &imagem);
        let emissor_pl = com_grupo("render: emissor", &emissor);
        let arvore = super::arvores::layout(device);
        let arvore_pl = com_grupo("render: árvores", &arvore);
        let main_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: main"),
            bind_group_layouts: &[Some(&frame)],
            immediate_size: 0,
        });
        let bloom_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: bloom"),
            bind_group_layouts: &[Some(&bloom)],
            immediate_size: 0,
        });
        let composite_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: composite"),
            bind_group_layouts: &[Some(&composite)],
            immediate_size: 0,
        });
        let bloom_module = module(device, "render_bloom.wgsl", BLOOM.to_string());
        let composite_module = module(device, "render_composite.wgsl", COMPOSITE.to_string());
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::REPLACE,
        };
        let bloom_prefilter = fullscreen_pipeline(
            device,
            "render: bloom prefiltro",
            &bloom_pl,
            &bloom_module,
            "fs_prefilter",
            HDR_FORMAT,
            None,
        );
        let bloom_down = fullscreen_pipeline(
            device,
            "render: bloom redução",
            &bloom_pl,
            &bloom_module,
            "fs_down",
            HDR_FORMAT,
            None,
        );
        let bloom_up = fullscreen_pipeline(
            device,
            "render: bloom ampliação",
            &bloom_pl,
            &bloom_module,
            "fs_up",
            HDR_FORMAT,
            Some(additive),
        );
        Self {
            alturas,
            chamas: super::chamas::layout(device),
            frame,
            bloom,
            composite,
            material,
            imagem,
            arvore,
            emissor,
            main_pl,
            material_pl,
            imagem_pl,
            arvore_pl,
            emissor_pl,
            composite_pl,
            composite_module,
            bloom_prefilter,
            bloom_down,
            bloom_up,
        }
    }

    /// Pipeline de composição para um formato de saída.
    pub(crate) fn composite_pipeline(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> wgpu::RenderPipeline {
        fullscreen_pipeline(
            device,
            "render: composição",
            &self.composite_pl,
            &self.composite_module,
            "fs_composite",
            format,
            None,
        )
    }
}

/// Pipelines que dependem da quantidade de amostras de MSAA.
pub(crate) struct Pipelines {
    pub samples: u32,
    pub scene_depth: wgpu::BindGroupLayout,
    pub temporal_grupo: wgpu::BindGroupLayout,
    pub temporal: wgpu::RenderPipeline,
    pub particles: wgpu::RenderPipeline,
    pub mesh: wgpu::RenderPipeline,
    /// Folhas do gramado.
    pub gramado: wgpu::RenderPipeline,
    /// Por modo (opaco, recorte, mistura) e por lados (um, dois).
    pub modelo: [[wgpu::RenderPipeline; 2]; 3],
    /// Tronco e copa das árvores.
    /// Tronco, profundidade da copa e cor da copa.
    pub arvore: [wgpu::RenderPipeline; 3],
    pub sky: wgpu::RenderPipeline,
    pub marcas: wgpu::RenderPipeline,
    pub water: wgpu::RenderPipeline,
    pub gas: wgpu::RenderPipeline,
    pub chama: wgpu::RenderPipeline,
    pub fagulha: wgpu::RenderPipeline,
    pub rain: wgpu::RenderPipeline,
    pub sprite: wgpu::RenderPipeline,
    pub emissor: wgpu::RenderPipeline,
    pub line: wgpu::RenderPipeline,
    pub line_ghost: wgpu::RenderPipeline,
    pub icones: wgpu::RenderPipeline,
}

/// Pipelines de uma amostra só: sombras e máscara do contorno.
pub(crate) struct Fixos {
    pub particles_shadow: wgpu::RenderPipeline,
    pub mesh_shadow: wgpu::RenderPipeline,
    /// Tronco e copa: sombra e contorno.
    pub arvore_shadow: [wgpu::RenderPipeline; 2],
    pub arvore_mascara: [wgpu::RenderPipeline; 2],
    /// Sem e com recorte.
    pub modelo_shadow: [wgpu::RenderPipeline; 2],
    pub particles_mascara: wgpu::RenderPipeline,
    pub mesh_mascara: wgpu::RenderPipeline,
    pub modelo_mascara: wgpu::RenderPipeline,
    pub sprite_mascara: wgpu::RenderPipeline,
}

fn depth_state(write: bool, compare: wgpu::CompareFunction) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: DEPTH_FORMAT,
        depth_write_enabled: Some(write),
        depth_compare: Some(compare),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

/// Passe que só grava a profundidade da copa.
const COPA_FUNDO: &str = "render: copa (profundidade)";

struct Desc<'a> {
    label: &'a str,
    layout: &'a wgpu::PipelineLayout,
    module: &'a wgpu::ShaderModule,
    vs: &'a str,
    fs: Option<&'a str>,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    format: Option<wgpu::TextureFormat>,
    blend: Option<wgpu::BlendState>,
    depth: Option<wgpu::DepthStencilState>,
    samples: u32,
    alpha_to_coverage: bool,
    cull: Option<wgpu::Face>,
}

fn pipeline(device: &wgpu::Device, d: Desc<'_>) -> wgpu::RenderPipeline {
    let solto = matches!(
        d.label,
        "render: gás"
            | "render: chuva"
            | "render: sprites"
            | "render: emissores"
            | "render: chamas"
            | "render: fagulhas"
    );
    let targets = [d.format.map(|format| wgpu::ColorTargetState {
        format,
        blend: d.blend,
        // na cena, o alfa guarda só o que é solto (o acúmulo no tempo o lê)
        write_mask: if d.label == COPA_FUNDO {
            wgpu::ColorWrites::empty()
        } else if format == HDR_FORMAT && !solto {
            wgpu::ColorWrites::COLOR
        } else {
            wgpu::ColorWrites::ALL
        },
    })];
    let targets: &[Option<wgpu::ColorTargetState>] =
        if d.format.is_some() { &targets } else { &[] };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(d.label),
        layout: Some(d.layout),
        vertex: wgpu::VertexState {
            module: d.module,
            entry_point: Some(d.vs),
            compilation_options: Default::default(),
            buffers: d.buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: d.cull,
            ..Default::default()
        },
        depth_stencil: d.depth,
        multisample: wgpu::MultisampleState {
            count: d.samples,
            mask: !0,
            alpha_to_coverage_enabled: d.alpha_to_coverage && d.samples > 1,
        },
        fragment: d.fs.map(|fs| wgpu::FragmentState {
            module: d.module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Fixos {
    pub(crate) fn new(device: &wgpu::Device, layouts: &Layouts) -> Self {
        let m = Modulos::new(device, false);
        let part_buf = [Some(ParticleInstance::layout())];
        let mesh_buf = [
            Some(MeshVertex::layout()),
            Some(Juntas::layout()),
            Some(layout_base()),
        ];
        let modelo_buf = [Some(ModeloVertex::layout()), Some(layout_base())];
        let sprite_buf = [Some(SpriteInstance::layout())];
        let shadow_depth = wgpu::DepthStencilState {
            bias: wgpu::DepthBiasState {
                constant: 2,
                slope_scale: 2.0,
                clamp: 0.0,
            },
            ..depth_state(true, wgpu::CompareFunction::LessEqual)
        };
        let sombra = |label, layout, module, vs, fs, buffers, depth| {
            pipeline(
                device,
                Desc {
                    label,
                    layout,
                    module,
                    vs,
                    fs,
                    buffers,
                    format: None,
                    blend: None,
                    depth: Some(depth),
                    samples: 1,
                    alpha_to_coverage: false,
                    cull: None,
                },
            )
        };
        let mascara = |label, layout, module, vs, fs, buffers| {
            pipeline(
                device,
                Desc {
                    label,
                    layout,
                    module,
                    vs,
                    fs: Some(fs),
                    buffers,
                    format: Some(MASCARA_FORMAT),
                    blend: None,
                    depth: None,
                    samples: 1,
                    alpha_to_coverage: false,
                    cull: None,
                },
            )
        };
        Self {
            particles_shadow: sombra(
                "render: partículas (sombra)",
                &layouts.main_pl,
                &m.particles,
                "vs_shadow",
                Some("fs_shadow"),
                &part_buf[..],
                depth_state(true, wgpu::CompareFunction::LessEqual),
            ),
            mesh_shadow: sombra(
                "render: malhas (sombra)",
                &layouts.main_pl,
                &m.mesh,
                "vs_mesh_shadow",
                None,
                &mesh_buf[..],
                shadow_depth.clone(),
            ),
            arvore_shadow: [
                ("vs_tronco_sombra", None),
                ("vs_copa_sombra", Some("fs_copa_sombra")),
            ]
            .map(|(vs, fs)| {
                sombra(
                    "render: árvores (sombra)",
                    &layouts.arvore_pl,
                    &m.arvore,
                    vs,
                    fs,
                    &mesh_buf[..],
                    shadow_depth.clone(),
                )
            }),
            arvore_mascara: [
                ("vs_tronco_sombra", "fs_tronco_mascara"),
                ("vs_copa_mascara", "fs_copa_mascara"),
            ]
            .map(|(vs, fs)| {
                mascara(
                    "render: árvores (contorno)",
                    &layouts.arvore_pl,
                    &m.arvore,
                    vs,
                    fs,
                    &mesh_buf[..],
                )
            }),
            modelo_shadow: [None, Some("fs_modelo_sombra")].map(|fs| {
                sombra(
                    "render: modelos (sombra)",
                    &layouts.material_pl,
                    &m.modelo,
                    "vs_modelo_sombra",
                    fs,
                    &modelo_buf[..],
                    shadow_depth.clone(),
                )
            }),
            particles_mascara: mascara(
                "render: partículas (contorno)",
                &layouts.main_pl,
                &m.particles,
                "vs_main",
                "fs_mascara",
                &part_buf[..],
            ),
            mesh_mascara: mascara(
                "render: malhas (contorno)",
                &layouts.main_pl,
                &m.mesh,
                "vs_mesh_mascara",
                "fs_mesh_mascara",
                &mesh_buf[..],
            ),
            modelo_mascara: mascara(
                "render: modelos (contorno)",
                &layouts.material_pl,
                &m.modelo,
                "vs_modelo_sombra",
                "fs_modelo_mascara",
                &modelo_buf[..],
            ),
            sprite_mascara: mascara(
                "render: sprites (contorno)",
                &layouts.imagem_pl,
                &m.sprite,
                "vs_sprite",
                "fs_sprite_mascara",
                &sprite_buf[..],
            ),
        }
    }
}

impl Pipelines {
    pub(crate) fn new(device: &wgpu::Device, layouts: &Layouts, samples: u32) -> Self {
        let ms = samples > 1;
        let scene_depth = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: profundidade da cena"),
            entries: &[wgpu::BindGroupLayoutEntry {
                visibility: wgpu::ShaderStages::FRAGMENT,
                ..tex_entry(0, wgpu::TextureSampleType::Depth, ms)
            }],
        });
        let transparent_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: transparente"),
            bind_group_layouts: &[Some(&layouts.frame), Some(&scene_depth)],
            immediate_size: 0,
        });
        let agua_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: água"),
            bind_group_layouts: &[
                Some(&layouts.frame),
                Some(&scene_depth),
                Some(&layouts.alturas),
            ],
            immediate_size: 0,
        });
        let chama_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("render: chamas"),
            bind_group_layouts: &[
                Some(&layouts.frame),
                Some(&scene_depth),
                Some(&layouts.chamas),
            ],
            immediate_size: 0,
        });
        let temporal_grupo = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("render: temporal"),
            entries: &[
                uniform_entry(0),
                tex_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: true },
                    false,
                ),
                tex_entry(
                    2,
                    wgpu::TextureSampleType::Float { filterable: true },
                    false,
                ),
                sampler_entry(3, wgpu::SamplerBindingType::Filtering),
                tex_entry(4, wgpu::TextureSampleType::Depth, ms),
            ],
        });
        let temporal = {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("render: temporal"),
                bind_group_layouts: &[Some(&temporal_grupo)],
                immediate_size: 0,
            });
            let tipo = if ms {
                "texture_depth_multisampled_2d"
            } else {
                "texture_depth_2d"
            };
            let modulo = module(
                device,
                "render_temporal.wgsl",
                TEMPORAL.replace("SCENE_DEPTH_TYPE", tipo),
            );
            fullscreen_pipeline(
                device,
                "render: temporal",
                &layout,
                &modulo,
                "fs_temporal",
                HDR_FORMAT,
                None,
            )
        };
        let m = Modulos::new(device, ms);
        let premul = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let part_buf = [Some(ParticleInstance::layout())];
        let mesh_buf = [
            Some(MeshVertex::layout()),
            Some(Juntas::layout()),
            Some(layout_base()),
        ];
        let modelo_buf = [Some(ModeloVertex::layout()), Some(layout_base())];
        let water_buf = [Some(VerticeAgua::layout())];
        let line_buf = [Some(LineInstance::layout())];
        let sprite_buf = [Some(SpriteInstance::layout())];
        let icone_buf = [Some(IconeInstance::layout())];
        let ordem_buf = [Some(layout_ordem())];

        let opaco = |label, layout, module, vs, fs, buffers, write, a2c, cull| {
            pipeline(
                device,
                Desc {
                    label,
                    layout,
                    module,
                    vs,
                    fs: Some(fs),
                    buffers,
                    format: Some(HDR_FORMAT),
                    blend: None,
                    depth: Some(depth_state(write, wgpu::CompareFunction::GreaterEqual)),
                    samples,
                    alpha_to_coverage: a2c,
                    cull,
                },
            )
        };
        let transp = |label, layout, module, vs, fs, buffers, cull| {
            pipeline(
                device,
                Desc {
                    label,
                    layout,
                    module,
                    vs,
                    fs: Some(fs),
                    buffers,
                    format: Some(HDR_FORMAT),
                    blend: premul,
                    depth: Some(depth_state(false, wgpu::CompareFunction::GreaterEqual)),
                    samples,
                    alpha_to_coverage: false,
                    cull,
                },
            )
        };
        let camada = |label, module, vs, fs, buffers, compare| {
            pipeline(
                device,
                Desc {
                    label,
                    layout: &layouts.main_pl,
                    module,
                    vs,
                    fs: Some(fs),
                    buffers,
                    format: Some(OVERLAY_FORMAT),
                    blend: premul,
                    depth: Some(depth_state(false, compare)),
                    samples,
                    alpha_to_coverage: false,
                    cull: None,
                },
            )
        };
        let lados = [Some(wgpu::Face::Back), None];
        let modelo_opaco = |label, a2c| {
            lados.map(|cull| {
                opaco(
                    label,
                    &layouts.material_pl,
                    &m.modelo,
                    "vs_modelo",
                    "fs_modelo",
                    &modelo_buf[..],
                    true,
                    a2c,
                    cull,
                )
            })
        };
        Self {
            samples,
            particles: opaco(
                "render: partículas",
                &layouts.main_pl,
                &m.particles,
                "vs_main",
                "fs_main",
                &part_buf[..],
                true,
                true,
                None,
            ),
            mesh: opaco(
                "render: malhas",
                &layouts.main_pl,
                &m.mesh,
                "vs_mesh",
                "fs_mesh",
                &mesh_buf[..],
                true,
                false,
                None,
            ),
            gramado: opaco(
                "render: gramado",
                &layouts.main_pl,
                &m.gramado,
                "vs_grama",
                "fs_grama",
                &[Some(super::gramado::GramadoGpu::layout())],
                true,
                false,
                None,
            ),
            // a copa tem muitas camadas de folha: primeiro só a profundidade, com o recorte; depois a
            // luz, paga uma vez por pixel, na folha da frente
            arvore: [
                (
                    "render: troncos",
                    "vs_tronco",
                    "fs_tronco",
                    true,
                    wgpu::CompareFunction::GreaterEqual,
                ),
                (
                    COPA_FUNDO,
                    "vs_copa",
                    "fs_copa_fundo",
                    true,
                    wgpu::CompareFunction::GreaterEqual,
                ),
                (
                    "render: copas",
                    "vs_copa",
                    "fs_copa",
                    false,
                    wgpu::CompareFunction::Equal,
                ),
            ]
            .map(|(label, vs, fs, grava, compara)| {
                pipeline(
                    device,
                    Desc {
                        label,
                        layout: &layouts.arvore_pl,
                        module: &m.arvore,
                        vs,
                        fs: Some(fs),
                        buffers: &mesh_buf[..],
                        format: Some(HDR_FORMAT),
                        blend: None,
                        depth: Some(depth_state(grava, compara)),
                        samples,
                        alpha_to_coverage: label == COPA_FUNDO,
                        cull: None,
                    },
                )
            }),
            modelo: [
                modelo_opaco("render: modelos", false),
                modelo_opaco("render: modelos (recorte)", true),
                lados.map(|cull| {
                    transp(
                        "render: modelos (transparentes)",
                        &layouts.material_pl,
                        &m.modelo,
                        "vs_modelo",
                        "fs_modelo",
                        &modelo_buf[..],
                        cull,
                    )
                }),
            ],
            sky: opaco(
                "render: céu",
                &layouts.main_pl,
                &m.sky,
                "vs_sky",
                "fs_sky",
                &[],
                false,
                false,
                None,
            ),
            marcas: pipeline(
                device,
                Desc {
                    label: "render: marcas",
                    layout: &transparent_pl,
                    module: &m.marcas,
                    vs: "vs_marca",
                    fs: Some("fs_marca"),
                    buffers: &[Some(MarcaInstancia::layout())],
                    format: Some(HDR_FORMAT),
                    blend: premul,
                    // as faces de trás, sem teste: vale com a câmera dentro da caixa
                    depth: Some(depth_state(false, wgpu::CompareFunction::Always)),
                    samples,
                    alpha_to_coverage: false,
                    cull: Some(wgpu::Face::Front),
                },
            ),
            water: transp(
                "render: água",
                &agua_pl,
                &m.transparent,
                "vs_water",
                "fs_water",
                &water_buf[..],
                None,
            ),
            gas: transp(
                "render: gás",
                &transparent_pl,
                &m.transparent,
                "vs_gas",
                "fs_gas",
                &part_buf[..],
                None,
            ),
            chama: pipeline(
                device,
                Desc {
                    label: "render: chamas",
                    layout: &chama_pl,
                    module: &m.chama,
                    vs: "vs_chama",
                    fs: Some("fs_chama"),
                    buffers: &[],
                    format: Some(HDR_FORMAT),
                    blend: premul,
                    // as faces de trás, sem teste: vale com a câmera dentro do fogo
                    depth: Some(depth_state(false, wgpu::CompareFunction::Always)),
                    samples,
                    alpha_to_coverage: false,
                    cull: Some(wgpu::Face::Front),
                },
            ),
            fagulha: transp(
                "render: fagulhas",
                &chama_pl,
                &m.chama,
                "vs_fagulha",
                "fs_fagulha",
                &[],
                None,
            ),
            rain: transp(
                "render: chuva",
                &transparent_pl,
                &m.transparent,
                "vs_rain",
                "fs_rain",
                &[],
                None,
            ),
            sprite: transp(
                "render: sprites",
                &layouts.imagem_pl,
                &m.sprite,
                "vs_sprite",
                "fs_sprite",
                &sprite_buf[..],
                None,
            ),
            emissor: transp(
                "render: emissores",
                &layouts.emissor_pl,
                &m.emissor,
                "vs_emissor",
                "fs_emissor",
                &ordem_buf[..],
                None,
            ),
            line: camada(
                "render: linhas",
                &m.lines,
                "vs_line",
                "fs_line",
                &line_buf[..],
                wgpu::CompareFunction::GreaterEqual,
            ),
            line_ghost: camada(
                "render: linhas (fantasma)",
                &m.lines,
                "vs_line",
                "fs_line_ghost",
                &line_buf[..],
                wgpu::CompareFunction::Always,
            ),
            icones: camada(
                "render: ícones",
                &m.icones,
                "vs_icone",
                "fs_icone",
                &icone_buf[..],
                wgpu::CompareFunction::Always,
            ),
            scene_depth,
            temporal_grupo,
            temporal,
        }
    }
}

#[cfg(test)]
mod tests {
    use wgpu::naga;

    /// Todos os shaders passam na validação do naga, sem GPU, e têm os pontos de entrada que os
    /// pipelines pedem.
    #[test]
    fn shaders_validos() {
        for ms in [false, true] {
            for (nome, src) in super::fontes(ms) {
                let modulo = naga::front::wgsl::parse_str(&src)
                    .unwrap_or_else(|e| panic!("{nome}: {}", e.emit_to_string(&src)));
                naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::default(),
                )
                .validate(&modulo)
                .unwrap_or_else(|e| panic!("{nome}: {}", e.emit_to_string(&src)));
                assert!(
                    !modulo.entry_points.is_empty(),
                    "{nome} sem ponto de entrada"
                );
            }
        }
    }

    /// Os blocos uniformes têm nos shaders o mesmo tamanho das estruturas em Rust.
    #[test]
    fn tamanhos_dos_uniforms() {
        use crate::gpu::{luzes, types};
        let espera = [
            ("Frame", size_of::<types::FrameUniform>()),
            ("Luz", size_of::<luzes::LuzGpu>()),
            ("Luzes", size_of::<luzes::LuzesUniform>()),
            ("Pose", size_of::<crate::scene::Pose>()),
            ("Material", size_of::<types::MaterialUniform>()),
            ("Emissor", size_of::<types::EmissorUniform>()),
            ("Post", size_of::<types::PostUniform>()),
            ("Bloom", size_of::<types::BloomUniform>()),
        ];
        let mut vistos = std::collections::BTreeSet::new();
        for (nome, src) in super::fontes(false) {
            let m = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{nome}: {e}"));
            for (_, t) in m.types.iter() {
                let Some(tn) = t.name.as_deref() else {
                    continue;
                };
                if let (Some((_, n)), naga::TypeInner::Struct { span, .. }) =
                    (espera.iter().find(|(e, _)| *e == tn), &t.inner)
                {
                    assert_eq!(*span as usize, *n, "{nome}: {tn}");
                    vistos.insert(tn.to_string());
                }
            }
        }
        assert_eq!(vistos.len(), espera.len());
    }
}
