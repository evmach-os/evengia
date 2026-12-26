//! Inferência de MLPs em lote na GPU (wgpu 30, compute shaders WGSL).
//!
//! Uma passada por camada: `saída[b, o] = ativação(Σ_i W[o, i] · entrada[b, i] + viés[o])`,
//! multiplicação matriz × lote em blocos de 16 × 16 com memória de grupo (cada grupo carrega
//! fatias de 16 entradas do lote e dos pesos). Os pesos de todas as camadas ficam num único buffer
//! de armazenamento no mesmo layout plano do [`Mlp`]; as ativações alternam entre dois buffers.
//! A soma segue a ordem da CPU (`i` crescente, viés no fim), então a diferença para a CPU vem só
//! de arredondamentos do hardware (FMA, `tanh`/`exp` da GPU).
//!
//! Device próprio ([`BatchInference::new`]) ou compartilhado com o render
//! ([`BatchInference::with_device`]). [`BatchPolicy`] escolhe a GPU quando há e cai para a CPU
//! quando não há.

use crate::policy::{BatchScratch, Mlp};
use std::sync::Arc;
use std::sync::mpsc;

/// Erros da inferência na GPU.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// Nenhum adaptador disponível.
    #[error("nenhuma GPU disponível: {0}")]
    NoAdapter(String),
    /// Falha ao criar o device.
    #[error("falha ao abrir a GPU: {0}")]
    Device(String),
    /// Falha ao ler o resultado.
    #[error("falha ao ler o resultado da GPU: {0}")]
    Readback(String),
    /// Tamanhos incoerentes.
    #[error("tamanho incoerente: {0}")]
    Size(String),
    /// A rede não cabe nos limites do device.
    #[error("a rede não cabe na GPU: {0}")]
    Limits(String),
}

const TILE: u32 = 16;

const SHADER: &str = r#"
// Uma camada densa: saida[b, o] = ativacao(soma_i W[o, i] * entrada[b, i] + vies[o]).
struct Camada {
    entradas: u32,
    saidas: u32,
    lote: u32,
    desloc_w: u32,
    desloc_b: u32,
    ativacao: u32,
    _r0: u32,
    _r1: u32,
}

@group(0) @binding(0) var<storage, read> params: array<f32>;
@group(0) @binding(1) var<storage, read> entrada: array<f32>;
@group(0) @binding(2) var<storage, read_write> saida: array<f32>;
@group(0) @binding(3) var<uniform> camada: Camada;

var<workgroup> fatia_x: array<array<f32, 16>, 16>;
var<workgroup> fatia_w: array<array<f32, 16>, 16>;

fn ativar(x: f32, tipo: u32) -> f32 {
    switch tipo {
        case 1u: { return tanh(clamp(x, -15.0, 15.0)); }
        case 2u: { return select(0.0, x, x > 0.0); }
        case 3u: { return 1.0 / (1.0 + exp(-x)); }
        default: { return x; }
    }
}

@compute @workgroup_size(16, 16, 1)
fn principal(
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(workgroup_id) grupo: vec3<u32>,
) {
    let o = grupo.x * 16u + local.x;
    let b = grupo.y * 16u + local.y;
    let n = camada.entradas;
    let fatias = (n + 15u) / 16u;
    var acc = 0.0;
    for (var t = 0u; t < fatias; t = t + 1u) {
        let k = t * 16u + local.x;
        if (b < camada.lote && k < n) {
            fatia_x[local.y][local.x] = entrada[b * n + k];
        } else {
            fatia_x[local.y][local.x] = 0.0;
        }
        let ow = grupo.x * 16u + local.y;
        if (ow < camada.saidas && k < n) {
            fatia_w[local.y][local.x] = params[camada.desloc_w + ow * n + k];
        } else {
            fatia_w[local.y][local.x] = 0.0;
        }
        workgroupBarrier();
        let limite = min(16u, n - t * 16u);
        for (var j = 0u; j < limite; j = j + 1u) {
            acc = acc + fatia_w[local.x][j] * fatia_x[local.y][j];
        }
        workgroupBarrier();
    }
    if (o < camada.saidas && b < camada.lote) {
        saida[b * camada.saidas + o] = ativar(acc + params[camada.desloc_b + o], camada.ativacao);
    }
}
"#;

/// Uniforme de uma camada (mesmo layout da `struct Camada` do shader).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct LayerUniform {
    inputs: u32,
    outputs: u32,
    batch: u32,
    w_offset: u32,
    b_offset: u32,
    activation: u32,
    _r0: u32,
    _r1: u32,
}

/// Inferência em lote de um MLP na GPU.
pub struct BatchInference {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    adapter_name: String,
    pipeline: wgpu::ComputePipeline,
    bind_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    act_a: wgpu::Buffer,
    act_b: wgpu::Buffer,
    staging: wgpu::Buffer,
    uniforms: Vec<wgpu::Buffer>,
    bind_groups: Vec<wgpu::BindGroup>,
    layers: Vec<LayerUniform>,
    shape: crate::policy::MlpShape,
    capacity: usize,
    max_rows_per_dispatch: usize,
}

impl std::fmt::Debug for BatchInference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BatchInference")
            .field("adaptador", &self.adapter_name)
            .field("camadas", &self.layers.len())
            .field("capacidade", &self.capacity)
            .finish()
    }
}

/// Abre um device próprio (GPU de alto desempenho), devolvendo device, fila e nome do adaptador.
pub fn open_device() -> Result<(Arc<wgpu::Device>, Arc<wgpu::Queue>, String), GpuError> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
    let info = adapter.get_info();
    let name = format!("{} ({:?})", info.name, info.backend);
    let al = adapter.limits();
    let limits = wgpu::Limits {
        max_storage_buffer_binding_size: al.max_storage_buffer_binding_size,
        max_buffer_size: al.max_buffer_size,
        ..wgpu::Limits::default()
    };
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("evengia-agents"),
        required_features: wgpu::Features::empty(),
        required_limits: limits,
        ..Default::default()
    }))
    .map_err(|e| GpuError::Device(e.to_string()))?;
    Ok((Arc::new(device), Arc::new(queue), name))
}

impl BatchInference {
    /// Abre um device próprio e prepara a rede para lotes de até `max_batch` linhas (cresce sob
    /// demanda).
    pub fn new(mlp: &Mlp, max_batch: usize) -> Result<Self, GpuError> {
        let (device, queue, name) = open_device()?;
        let mut me = Self::with_device(device, queue, mlp, max_batch)?;
        me.adapter_name = name;
        Ok(me)
    }

    /// Usa um device já aberto (ex.: o do render).
    pub fn with_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        mlp: &Mlp,
        max_batch: usize,
    ) -> Result<Self, GpuError> {
        let limits = device.limits();
        let param_bytes = (mlp.num_params() * 4) as u64;
        if param_bytes > limits.max_storage_buffer_binding_size {
            return Err(GpuError::Limits(format!(
                "{param_bytes} bytes de parâmetros, o limite é {}",
                limits.max_storage_buffer_binding_size
            )));
        }
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("agents-mlp"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("agents-mlp-camada"),
            entries: &[
                storage(0, true),
                storage(1, true),
                storage(2, false),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("agents-mlp"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("agents-mlp"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("principal"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("agents-mlp-params"),
            size: param_bytes.max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&params, 0, bytemuck::cast_slice(mlp.params()));
        let mut layers = Vec::new();
        let mut off = 0u32;
        for l in mlp.layers() {
            let nw = (l.inputs * l.outputs) as u32;
            layers.push(LayerUniform {
                inputs: l.inputs as u32,
                outputs: l.outputs as u32,
                batch: 0,
                w_offset: off,
                b_offset: off + nw,
                activation: l.activation.code(),
                _r0: 0,
                _r1: 0,
            });
            off += nw + l.outputs as u32;
        }
        let uniforms = layers
            .iter()
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("agents-mlp-camada"),
                    size: std::mem::size_of::<LayerUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let max_groups = limits.max_compute_workgroups_per_dimension as usize;
        let width = mlp.max_width();
        let max_rows_by_buffer =
            (limits.max_storage_buffer_binding_size as usize / (width * 4)).max(TILE as usize);
        let max_rows_per_dispatch = (max_groups * TILE as usize).min(max_rows_by_buffer);
        let dummy = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 4,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let mut me = Self {
            adapter_name: "device compartilhado".into(),
            pipeline,
            bind_layout,
            params,
            act_a: dummy("agents-mlp-a"),
            act_b: dummy("agents-mlp-b"),
            staging: dummy("agents-mlp-leitura"),
            uniforms,
            bind_groups: Vec::new(),
            layers,
            shape: mlp.shape().clone(),
            capacity: 0,
            max_rows_per_dispatch,
            device,
            queue,
        };
        me.ensure_capacity(max_batch.clamp(1, max_rows_per_dispatch));
        Ok(me)
    }

    /// Nome do adaptador.
    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// O device em uso.
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// Linhas que cabem nos buffers atuais.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Troca os pesos (mesma forma), sem recriar nada.
    pub fn update_params(&mut self, mlp: &Mlp) -> Result<(), GpuError> {
        if mlp.shape() != &self.shape {
            return Err(GpuError::Size(format!(
                "a GPU foi preparada para {:?} e veio {:?}",
                self.shape.sizes(),
                mlp.shape().sizes()
            )));
        }
        self.queue
            .write_buffer(&self.params, 0, bytemuck::cast_slice(mlp.params()));
        Ok(())
    }

    fn ensure_capacity(&mut self, rows: usize) {
        if rows <= self.capacity {
            return;
        }
        let width = self.shape.max_width();
        let outputs = self.shape.outputs();
        let act_bytes = (rows * width * 4) as u64;
        let mk = |label, size, usage| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let act_usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        self.act_a = mk("agents-mlp-a", act_bytes, act_usage);
        self.act_b = mk("agents-mlp-b", act_bytes, act_usage);
        self.staging = mk(
            "agents-mlp-leitura",
            (rows * outputs * 4) as u64,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        self.bind_groups = (0..self.layers.len())
            .map(|i| {
                let (src, dst) = if i % 2 == 0 {
                    (&self.act_a, &self.act_b)
                } else {
                    (&self.act_b, &self.act_a)
                };
                self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("agents-mlp-camada"),
                    layout: &self.bind_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: self.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: src.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: dst.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.uniforms[i].as_entire_binding(),
                        },
                    ],
                })
            })
            .collect();
        self.capacity = rows;
    }

    /// Roda o lote: `input` com `lote × entradas`, `output` com `lote × saídas`. Lotes maiores
    /// que o limite de uma passada são divididos.
    pub fn run(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), GpuError> {
        let (ni, no) = (self.shape.inputs(), self.shape.outputs());
        if !input.len().is_multiple_of(ni) {
            return Err(GpuError::Size(format!(
                "entrada com {} valores não é múltipla de {ni}",
                input.len()
            )));
        }
        let rows = input.len() / ni;
        if output.len() != rows * no {
            return Err(GpuError::Size(format!(
                "saída com {} valores, o lote pede {}",
                output.len(),
                rows * no
            )));
        }
        if rows == 0 {
            return Ok(());
        }
        let chunk = self.max_rows_per_dispatch;
        self.ensure_capacity(rows.min(chunk));
        for (inp, out) in input.chunks(chunk * ni).zip(output.chunks_mut(chunk * no)) {
            self.run_chunk(inp, out, inp.len() / ni)?;
        }
        Ok(())
    }

    fn run_chunk(
        &mut self,
        input: &[f32],
        output: &mut [f32],
        rows: usize,
    ) -> Result<(), GpuError> {
        self.queue
            .write_buffer(&self.act_a, 0, bytemuck::cast_slice(input));
        for (u, buf) in self.layers.iter_mut().zip(&self.uniforms) {
            u.batch = rows as u32;
            self.queue.write_buffer(buf, 0, bytemuck::bytes_of(u));
        }
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("agents-mlp"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("agents-mlp"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            for (l, bg) in self.layers.iter().zip(&self.bind_groups) {
                pass.set_bind_group(0, bg, &[]);
                pass.dispatch_workgroups(l.outputs.div_ceil(TILE), (rows as u32).div_ceil(TILE), 1);
            }
        }
        let last = if self.layers.len() % 2 == 1 {
            &self.act_b
        } else {
            &self.act_a
        };
        let bytes = (output.len() * 4) as u64;
        enc.copy_buffer_to_buffer(last, 0, &self.staging, 0, bytes);
        self.queue.submit(Some(enc.finish()));
        let slice = self.staging.slice(..bytes);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        {
            let view = slice
                .get_mapped_range()
                .map_err(|e| GpuError::Readback(e.to_string()))?;
            output.copy_from_slice(bytemuck::cast_slice(&view));
        }
        self.staging.unmap();
        Ok(())
    }
}

/// Política em lote que usa a GPU quando há e a CPU (rayon) quando não há.
pub enum BatchPolicy {
    /// Na GPU (com uma cópia da rede na CPU para o caso de a GPU falhar).
    Gpu {
        /// Inferência na GPU.
        gpu: Box<BatchInference>,
        /// Cópia da rede.
        mlp: Mlp,
    },
    /// Na CPU.
    Cpu {
        /// A rede.
        mlp: Mlp,
        /// Buffers do lote.
        scratch: BatchScratch,
    },
}

impl std::fmt::Debug for BatchPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.backend())
    }
}

impl BatchPolicy {
    /// Tenta a GPU; sem ela (ou com erro ao abrir), fica na CPU e registra o motivo.
    pub fn new(mlp: &Mlp, max_batch: usize) -> Self {
        match BatchInference::new(mlp, max_batch) {
            Ok(g) => BatchPolicy::Gpu {
                gpu: Box::new(g),
                mlp: mlp.clone(),
            },
            Err(e) => {
                tracing::warn!("inferência em lote na CPU: {e}");
                Self::cpu(mlp)
            }
        }
    }

    /// Sempre na CPU.
    pub fn cpu(mlp: &Mlp) -> Self {
        BatchPolicy::Cpu {
            mlp: mlp.clone(),
            scratch: BatchScratch::default(),
        }
    }

    /// Está na GPU.
    pub fn is_gpu(&self) -> bool {
        matches!(self, BatchPolicy::Gpu { .. })
    }

    /// Onde roda (texto para relatório).
    pub fn backend(&self) -> String {
        match self {
            BatchPolicy::Gpu { gpu, .. } => format!("GPU {}", gpu.adapter_name()),
            BatchPolicy::Cpu { .. } => "CPU (rayon)".into(),
        }
    }

    /// A rede atual.
    pub fn mlp(&self) -> &Mlp {
        match self {
            BatchPolicy::Gpu { mlp, .. } | BatchPolicy::Cpu { mlp, .. } => mlp,
        }
    }

    /// Troca os pesos (mesma forma).
    pub fn update_params(&mut self, new: &Mlp) -> Result<(), GpuError> {
        match self {
            BatchPolicy::Gpu { gpu, mlp } => {
                gpu.update_params(new)?;
                mlp.set_params(new.params())
                    .map_err(|e| GpuError::Size(e.to_string()))
            }
            BatchPolicy::Cpu { mlp, .. } => {
                if mlp.shape() != new.shape() {
                    return Err(GpuError::Size("forma diferente da preparada".into()));
                }
                mlp.set_params(new.params())
                    .map_err(|e| GpuError::Size(e.to_string()))
            }
        }
    }

    /// Roda o lote. Se a GPU falhar ao ler o resultado, cai para a CPU nesta chamada e nas
    /// seguintes.
    pub fn run(&mut self, input: &[f32], output: &mut [f32]) -> Result<(), GpuError> {
        match self {
            BatchPolicy::Gpu { gpu, mlp } => match gpu.run(input, output) {
                Err(GpuError::Readback(e)) => {
                    tracing::warn!("GPU falhou ({e}); seguindo na CPU");
                    *self = Self::cpu(&mlp.clone());
                    self.run(input, output)
                }
                r => r,
            },
            BatchPolicy::Cpu { mlp, scratch } => {
                let (ni, no) = (mlp.inputs(), mlp.outputs());
                if !input.len().is_multiple_of(ni) || output.len() != input.len() / ni * no {
                    return Err(GpuError::Size(format!(
                        "lote com {} entradas e {} saídas para uma rede {ni} → {no}",
                        input.len(),
                        output.len()
                    )));
                }
                mlp.forward_batch_par(input, output, scratch);
                Ok(())
            }
        }
    }
}
