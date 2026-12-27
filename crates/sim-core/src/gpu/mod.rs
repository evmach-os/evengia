//! Porte GPU do solver (feature `gpu`): compute shaders WGSL via wgpu com o mesmo algoritmo do
//! solver de referência na CPU — predição, grade por counting sort (ordem determinística,
//! refeita no começo do passo e quando alguma partícula sai da folga), listas de vizinhos,
//! restrições por cor, contatos por gather (sem atomics de ponto flutuante), colisores, PBF,
//! shape matching (um workgroup por grupo, mesma ordem de soma), músculos, ângulos, pinos,
//! velocidades e difusão de calor/umidade.
//!
//! Há dois usos:
//!
//! - **pelo mundo** ([`enable_shared`] + [`crate::Sim::step`]): cada [`Sim`] tem o próprio
//!   [`GpuSolver`], com buffers permanentes. Cada chamada aplica o passo lançado na anterior e lança o
//!   próximo ([`crate::solver::voo`]). Só vai para a placa o que mudou desde o último envio (cada
//!   buffer tem uma cópia do que está lá, comparada em blocos), a topologia e a coloração só são
//!   refeitas quando mudam, e são codificados só os subpassos que o passo vai usar;
//! - **direto**, para ferramentas e medições: envia, roda `n` passos seguidos sem voltar à CPU e traz
//!   o resultado.
//!
//! ```no_run
//! # fn main() -> Result<(), sim_core::gpu::GpuError> {
//! let mut sim = sim_core::scenes::pile(sim_core::Dim::D3, 10).sim;
//! let mut gpu = sim_core::gpu::GpuSolver::new()?;
//! gpu.step_sim(&mut sim, 60)?; // envia, roda 60 passos na GPU e traz de volta
//! # Ok(()) }
//! ```
//!
//! No uso direto, eventos, divisão de grupos fraturados, remoção por limites e sono são feitos na CPU
//! no [`GpuSolver::download`], agregados sobre os passos rodados.
//!
//! Determinismo: na mesma máquina e driver o resultado é idêntico entre execuções (só há
//! atomics inteiros: contagens, máximos, marcadores e somas em ponto fixo). Entre CPU e GPU os
//! resultados diferem pelo arredondamento de funções transcendentais e fusão de operações (FMA); a
//! diferença começa em ~1e-7 m e cresce com o caos da cena (ver o exemplo `gpu_vs_cpu`).
//!
//! Custo de despacho: cada kernel tem o próprio bind group só com os buffers que usa
//! (descobertos por reflexão do WGSL com o naga); cada cor de restrições é um único despacho; os
//! kernels das vagas de subpasso usam despacho indireto, com zero workgroups quando a grade não
//! precisa ser refeita ou (no uso direto, em que a GPU escolhe os subpassos) a vaga não é usada.

mod contexto;
mod layout;

use crate::sim::Sim;
use crate::solver::params::wgsl_constants;
use crate::solver::voo::{ResultadoPasso, Sombra};
pub use contexto::{Contexto, OpcoesContexto};
use layout::{C_AERO, C_GONE, C_GPART, C_GROUPS, C_GSCAN, C_GTABLE, C_LAMBDA, C_PART, Packed};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Erros do porte GPU.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// Nenhum adaptador GPU disponível.
    #[error("nenhum adaptador GPU disponível: {0}")]
    NoAdapter(String),
    /// Falha ao criar o dispositivo.
    #[error("falha ao criar o dispositivo GPU: {0}")]
    Device(String),
    /// O adaptador não atende aos limites necessários.
    #[error("GPU sem suporte suficiente: {0}")]
    Unsupported(String),
    /// Erro de validação do wgpu (shader, buffer, despacho).
    #[error("erro de validação na GPU: {0}")]
    Validation(String),
    /// Falha ao ler de volta da GPU.
    #[error("falha ao ler dados da GPU: {0}")]
    Readback(String),
    /// Nenhuma simulação enviada ainda.
    #[error("nenhuma simulação enviada para a GPU (chame upload antes)")]
    NotUploaded,
    /// A simulação mudou de forma entre o envio e a leitura.
    #[error("a simulação mudou entre upload e download: {0}")]
    Mismatch(String),
}

/// Maior número de ligação usado no WGSL (grupo 0).
const MAX_BINDING: u32 = 67;
/// Ligação do uniform de faixas (deslocamento dinâmico).
const RANGE_BINDING: u32 = 60;
/// Ligação dos argumentos indiretos (storage e INDIRECT).
const IND_BINDING: u32 = 61;

/// Nomes dos kernels (pontos de entrada WGSL).
const KERNELS: &[&str] = &[
    "k_ctrl_reset",
    "k_step_begin",
    "k_choose_substeps",
    "k_substep_begin",
    "k_grid_decide",
    "k_lambda_reset",
    "k_step_end",
    "k_group_wake",
    "k_bounds",
    "k_step_finish",
    "k_publicar",
    "k_calor_listas",
    "k_face_force",
    "k_aero_gather",
    "k_predict",
    "k_grid_count",
    "k_scan_local",
    "k_scan_blocks",
    "k_scan_add",
    "k_grid_scatter",
    "k_grid_sort",
    "k_neighbors",
    "k_ext_contar",
    "k_ext_reservar",
    "k_ext_encher",
    "k_ext_ordenar",
    "k_color",
    "k_muscle",
    "k_sobra_dist",
    "k_sobra_mus",
    "k_sobra_somar",
    "k_contact_count",
    "k_contact_delta",
    "k_contact_apply",
    "k_pbf_lambda",
    "k_pbf_delta",
    "k_pbf_apply",
    "k_grupos",
    "k_shape_frame",
    "k_shape_rest",
    "k_vel_gather",
    "k_vel_grupo",
    "k_vel_segura",
    "k_vel_apply",
    "k_thermal_gather",
    "k_thermal_apply",
];

/// Ligações storage somente leitura (índices de binding).
const READ_ONLY: &[u32] = &[
    28, 29, 30, 31, 32, 36, 37, 38, 40, 42, 43, 45, 47, 48, 52, 55, 56, 57, 63, 66, 67,
];

/// Código WGSL completo (constantes geradas + arquivos do módulo).
pub fn shader_source() -> String {
    let mut s = wgsl_constants();
    s.push_str(&format!(
        "const GRID_CLASS_FIRST: u32 = {C_GPART}u;\nconst GRID_CLASSES: u32 = {}u;\nconst GRUPOS_CLASS: u32 = {C_GROUPS}u;\nconst DISPATCH_X: u32 = {}u;\n",
        C_GONE - C_GPART + 1,
        layout::DISPATCH_X
    ));
    for part in [
        include_str!("common.wgsl"),
        include_str!("collide.wgsl"),
        include_str!("step.wgsl"),
        include_str!("predict.wgsl"),
        include_str!("grid.wgsl"),
        include_str!("constraints.wgsl"),
        include_str!("contact.wgsl"),
        include_str!("fluid.wgsl"),
        include_str!("shape.wgsl"),
        include_str!("velocity.wgsl"),
        include_str!("thermal.wgsl"),
    ] {
        s.push('\n');
        s.push_str(part);
    }
    s
}

/// Ligações (grupo 0) que cada ponto de entrada usa, por reflexão do módulo com o naga.
fn reflect_bindings(src: &str) -> Result<Vec<Vec<u32>>, GpuError> {
    use wgpu::naga;
    let module = naga::front::wgsl::parse_str(src)
        .map_err(|e| GpuError::Validation(e.emit_to_string(src)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| GpuError::Validation(format!("{e:?}")))?;
    let mut out = Vec::with_capacity(KERNELS.len());
    for name in KERNELS {
        let Some(ep) = module.entry_points.iter().position(|e| e.name == *name) else {
            return Err(GpuError::Validation(format!(
                "kernel {name} não existe no WGSL"
            )));
        };
        let fi = info.get_entry_point(ep);
        let mut used: Vec<u32> = module
            .global_variables
            .iter()
            .filter(|(h, _)| !fi[*h].is_empty())
            .filter_map(|(_, v)| v.binding.as_ref().map(|b| b.binding))
            .collect();
        used.sort_unstable();
        used.dedup();
        out.push(used);
    }
    Ok(out)
}

/// Kernel compilado: pipeline, layout próprio e ligações usadas.
struct Kernel {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    bindings: Vec<u32>,
    ranged: bool,
}

/// Dispositivo e kernels compilados, divididos por todos os mundos do contexto.
struct Nucleo {
    ctx: Option<Arc<Contexto>>,
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    nome: String,
    kernels: Vec<Kernel>,
}

/// Buffer permanente e uma cópia do que está nele.
struct Buf {
    buffer: wgpu::Buffer,
    cap: u64,
    /// Bytes que a GPU tem (vazio = desconhecido: o próximo envio manda tudo).
    espelho: Vec<u8>,
}

/// Bytes trazidos da GPU, que passam a ser o espelho dos buffers.
struct Chegada {
    pos: Vec<u8>,
    vel: Vec<u8>,
    pd: Vec<u8>,
    musculos: Vec<u8>,
    grupos: Vec<u8>,
    quebras: Vec<u32>,
}

/// Vetores grandes que giram entre um passo e outro (alocar megabytes por passo custava mais que o
/// passo).
#[derive(Default)]
struct Giro {
    bytes: Vec<Vec<u8>>,
    sombras: Vec<Sombra>,
    impactos: Vec<Vec<crate::solver::ImpactRec>>,
}

impl Giro {
    /// Cópia de `v` num vetor do giro.
    fn copiar(&mut self, v: &[u8]) -> Vec<u8> {
        let mut o = self.bytes.pop().unwrap_or_default();
        o.clear();
        o.extend_from_slice(v);
        o
    }
}

/// Devolve ao giro do mundo os vetores de um resultado já aplicado.
pub(crate) fn reaproveitar(sim: &mut Sim, r: ResultadoPasso) {
    if let Some(st) = sim.cache.gpu.0.as_ref().and_then(|s| s.state.as_ref()) {
        let mut g = st.giro.lock().unwrap_or_else(|e| e.into_inner());
        if g.sombras.len() < 4 {
            g.sombras.extend([r.antes, r.depois]);
            g.impactos.push(r.impacto);
        }
    }
}

/// Estado de um mundo na GPU.
struct State {
    /// Carimbos de tempo por kernel ([`GpuSolver::medir_fases`]).
    marcas: Option<Arc<Marcas>>,
    packed: Packed,
    /// Buffers por número de ligação.
    buffers: Vec<Option<Buf>>,
    /// Bind group de cada kernel (mesma ordem de `KERNELS`); vazio = refazer.
    groups: Vec<wgpu::BindGroup>,
    range_stride: u32,
    /// Buffers de leitura livres.
    leituras: Arc<Mutex<Vec<wgpu::Buffer>>>,
    chegada: Arc<Mutex<Option<Chegada>>>,
    giro: Arc<Mutex<Giro>>,
    /// Há passos rodados cujos resultados ainda não voltaram.
    rodou: bool,
    /// Uso direto: estado enviado, passos rodados e colisores móveis.
    antes: Sombra,
    steps_run: u64,
    moveis: Vec<crate::collider::ColisorMovel>,
    /// Posições locais do estado enviado.
    salas: crate::salas::Salas,
    /// Rodízio das posições publicadas para o render.
    publicadas: [Option<PosicoesGpu>; PUBLICADOS],
}

impl State {
    fn buf(&self, binding: u32) -> &wgpu::Buffer {
        match &self.buffers[binding as usize] {
            Some(b) => &b.buffer,
            None => unreachable!("ligação {binding} sem buffer"),
        }
    }
}

/// Um carimbo de tempo antes de cada kernel de um passo.
struct Marcas {
    consultas: wgpu::QuerySet,
    nomes: std::sync::Mutex<Vec<&'static str>>,
}

impl Marcas {
    fn marcar(&self, pass: &mut wgpu::ComputePass<'_>, nome: &'static str) {
        let mut v = self.nomes.lock().unwrap_or_else(|e| e.into_inner());
        if v.len() < wgpu::QUERY_SET_MAX_QUERIES as usize {
            pass.write_timestamp(&self.consultas, v.len() as u32);
            v.push(nome);
        }
    }
}

/// Solver XPBD na GPU de **um** mundo. Ver a documentação do módulo.
pub struct GpuSolver {
    nucleo: Arc<Nucleo>,
    state: Option<State>,
}

impl std::fmt::Debug for GpuSolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuSolver")
            .field("adapter", &self.nucleo.nome)
            .field("enviado", &self.state.is_some())
            .finish()
    }
}

/// Posições de um passo na GPU, na ordem dos índices da [`Sim`] (`vec4<f32>`: xyz e raio; raio 0 = slot
/// livre). O buffer tem `BufferUsages::STORAGE` e é do dispositivo do [`Contexto`] em que o mundo
/// roda.
#[derive(Clone, Debug)]
pub struct PosicoesGpu {
    /// Buffer (pode ser maior que `quantidade`).
    pub buffer: wgpu::Buffer,
    /// Slots válidos.
    pub quantidade: u32,
    /// `Sim::step_index` depois do passo.
    pub passo: u64,
}

/// Passos cujas posições ficam na GPU: os que o relógio de exibição mistura, o lançado e folga para o quadro
/// que ainda está sendo desenhado.
const PUBLICADOS: usize = 6;

impl Sim {
    /// Posições do passo `passo` na GPU, para desenhar sem passar pela CPU. `None` se o passo rodou na
    /// CPU ou já saiu do rodízio (ficam o visível, o anterior e o que está em voo). Edições feitas na
    /// CPU depois do lançamento só aparecem no passo seguinte.
    pub fn posicoes_gpu(&self, passo: u64) -> Option<PosicoesGpu> {
        let st = self.cache.gpu.0.as_ref()?.state.as_ref()?;
        st.publicadas
            .iter()
            .flatten()
            .find(|p| p.passo == passo)
            .cloned()
    }
}

/// Lugar do [`GpuSolver`] de um mundo no cache dele. Uma cópia do mundo começa sem o dela.
#[derive(Default, Debug)]
pub(crate) struct Vaga(Option<Box<GpuSolver>>);

impl Clone for Vaga {
    fn clone(&self) -> Self {
        Self(None)
    }
}

/// Erro de validação capturado num escopo.
fn pop_scope(guard: wgpu::ErrorScopeGuard) -> Result<(), GpuError> {
    match pollster::block_on(guard.pop()) {
        Some(e) => Err(GpuError::Validation(e.to_string())),
        None => Ok(()),
    }
}

/// Índice de um kernel em `KERNELS`.
fn kidx(name: &str) -> usize {
    KERNELS.iter().position(|k| *k == name).unwrap_or(0)
}

impl GpuSolver {
    /// Cria o solver no contexto do processo ([`Contexto::compartilhado_ou_novo`]). Sem adaptador
    /// GPU, devolve `GpuError::NoAdapter` (sem pânico).
    pub fn new() -> Result<Self, GpuError> {
        Self::com_contexto(&Contexto::compartilhado_ou_novo()?)
    }

    /// Cria o solver num contexto dado (o do render, por exemplo).
    pub fn com_contexto(ctx: &Arc<Contexto>) -> Result<Self, GpuError> {
        Ok(Self::do_nucleo(Arc::new(Nucleo::do_contexto(ctx)?)))
    }

    /// Usa um dispositivo já existente. Ele precisa permitir os buffers storage por estágio que o
    /// kernel mais exigente usa (erro claro se não permitir; ver [`Contexto::limites`]).
    pub fn with_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
    ) -> Result<Self, GpuError> {
        let n = Nucleo::compilar(None, device, queue, "dispositivo externo".into())?;
        Ok(Self::do_nucleo(Arc::new(n)))
    }

    fn do_nucleo(nucleo: Arc<Nucleo>) -> Self {
        Self {
            nucleo,
            state: None,
        }
    }
}

impl Nucleo {
    /// A "placa" por software do Windows serve para desenhar, não para simular: é mais lenta que o motor da
    /// CPU, e o driver dela derruba o processo nos shaders do solver.
    fn do_contexto(ctx: &Arc<Contexto>) -> Result<Self, GpuError> {
        if ctx.info.device_type == wgpu::DeviceType::Cpu {
            return Err(GpuError::NoAdapter(format!(
                "{} é emulada por software",
                ctx.info.name
            )));
        }
        Self::compilar(
            Some(ctx.clone()),
            ctx.dispositivo.clone(),
            ctx.fila.clone(),
            ctx.info.name.clone(),
        )
    }

    fn perdido(&self) -> bool {
        self.ctx.as_ref().is_some_and(|c| c.perdido())
    }

    fn compilar(
        ctx: Option<Arc<Contexto>>,
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        nome: String,
    ) -> Result<Self, GpuError> {
        let src = shader_source();
        let used = reflect_bindings(&src)?;
        let limits = device.limits();
        let max_storage = used
            .iter()
            .map(|b| b.iter().filter(|&&x| x != 0 && x != RANGE_BINDING).count() as u32)
            .max()
            .unwrap_or(0);
        if limits.max_storage_buffers_per_shader_stage < max_storage {
            return Err(GpuError::Unsupported(format!(
                "o dispositivo permite {} buffers storage por estágio; o solver precisa de {} \
                 (crie-o com os limites do adaptador)",
                limits.max_storage_buffers_per_shader_stage, max_storage
            )));
        }
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sim-core solver"),
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let mut kernels = Vec::with_capacity(KERNELS.len());
        for (k, name) in KERNELS.iter().enumerate() {
            let entries: Vec<wgpu::BindGroupLayoutEntry> = used[k]
                .iter()
                .map(|&b| wgpu::BindGroupLayoutEntry {
                    binding: b,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: if b == 0 {
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        }
                    } else if b == RANGE_BINDING {
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: true,
                            min_binding_size: wgpu::BufferSize::new(32),
                        }
                    } else {
                        wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage {
                                read_only: READ_ONLY.contains(&b),
                            },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        }
                    },
                    count: None,
                })
                .collect();
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(name),
                entries: &entries,
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            });
            kernels.push(Kernel {
                pipeline,
                layout,
                ranged: used[k].contains(&RANGE_BINDING),
                bindings: used[k].clone(),
            });
        }
        pop_scope(scope)?;
        Ok(Self {
            ctx,
            device,
            queue,
            nome,
            kernels,
        })
    }
}

/// Bloco de comparação dos envios parciais, bytes.
const BLOCO: usize = 4096;

impl State {
    fn novo(dev: &wgpu::Device) -> Self {
        Self {
            marcas: None,
            packed: Packed::default(),
            buffers: (0..=MAX_BINDING).map(|_| None).collect(),
            groups: Vec::new(),
            range_stride: dev.limits().min_uniform_buffer_offset_alignment.max(32),
            leituras: Arc::default(),
            chegada: Arc::default(),
            giro: Arc::default(),
            rodou: false,
            antes: Sombra::default(),
            steps_run: 0,
            moveis: Vec::new(),
            salas: Default::default(),
            publicadas: Default::default(),
        }
    }

    /// Guarda o estado enviado.
    fn sombrear(&mut self, sim: &Sim) {
        let nova = self
            .giro
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sombras
            .pop();
        self.antes = nova.unwrap_or_default();
        self.antes.copiar(sim);
    }

    /// Garante um buffer de pelo menos `bytes` na ligação `b`. Cresce com folga e nunca encolhe.
    fn reservar(&mut self, dev: &wgpu::Device, b: u32, bytes: u64) {
        let atual = &mut self.buffers[b as usize];
        if atual.as_ref().is_some_and(|x| x.cap >= bytes) {
            return;
        }
        // mínimo de 256 bytes: cobre um elemento de qualquer estrutura (binding nunca vazio)
        let folga = if atual.is_some() { bytes / 4 } else { 0 };
        let cap = (bytes + folga).max(256).next_multiple_of(256);
        let usage = match b {
            0 | RANGE_BINDING => wgpu::BufferUsages::UNIFORM,
            IND_BINDING => wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            _ => wgpu::BufferUsages::STORAGE,
        };
        *atual = Some(Buf {
            buffer: dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sim-core"),
                size: cap,
                usage: usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            cap,
            espelho: Vec::new(),
        });
        self.groups.clear();
    }

    /// Envia `dados` para a ligação `b`, só os blocos diferentes do que a GPU já tem.
    fn enviar(&mut self, nuc: &Nucleo, b: u32, dados: &[u8]) {
        self.reservar(&nuc.device, b, dados.len() as u64);
        let Some(buf) = &mut self.buffers[b as usize] else {
            return;
        };
        if dados.is_empty() {
            return;
        }
        if buf.espelho.len() != dados.len() {
            nuc.queue.write_buffer(&buf.buffer, 0, dados);
            buf.espelho.clear();
            buf.espelho.extend_from_slice(dados);
            return;
        }
        let muda: Vec<usize> = if dados.len() > 64 * BLOCO {
            use rayon::prelude::*;
            dados
                .par_chunks(BLOCO)
                .zip(buf.espelho.par_chunks(BLOCO))
                .enumerate()
                .with_min_len(16)
                .filter(|(_, (a, b))| a != b)
                .map(|(k, _)| k)
                .collect()
        } else {
            dados
                .chunks(BLOCO)
                .zip(buf.espelho.chunks(BLOCO))
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(k, _)| k)
                .collect()
        };
        // blocos seguidos vão num envio só
        let mut q = 0;
        while q < muda.len() {
            let ini = muda[q];
            let mut fim = ini + 1;
            q += 1;
            while q < muda.len() && muda[q] == fim {
                fim += 1;
                q += 1;
            }
            let (a, z) = (ini * BLOCO, (fim * BLOCO).min(dados.len()));
            nuc.queue.write_buffer(&buf.buffer, a as u64, &dados[a..z]);
            buf.espelho[a..z].copy_from_slice(&dados[a..z]);
        }
    }

    /// Atualiza os espelhos dos buffers que a GPU escreveu desde o último envio.
    fn conferir_espelhos(&mut self) {
        if !std::mem::take(&mut self.rodou) {
            return;
        }
        let chegada = self
            .chegada
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let giro = self.giro.clone();
        let mut por = |b: u32, v: Vec<u8>| {
            if let Some(x) = &mut self.buffers[b as usize] {
                let velho = std::mem::replace(&mut x.espelho, v);
                let mut g = giro.lock().unwrap_or_else(|e| e.into_inner());
                if g.bytes.len() < 8 {
                    g.bytes.push(velho);
                }
            }
        };
        match chegada {
            Some(c) => {
                por(2, c.pos);
                por(4, c.vel);
                por(5, c.pd);
                por(39, c.musculos);
                por(44, c.grupos);
                // os alvos cinemáticos atendidos são zerados no fim do passo
                if let Some(x) = &mut self.buffers[33] {
                    x.espelho.fill(0);
                }
                if let Some(x) = &mut self.buffers[34] {
                    let t = std::mem::size_of::<layout::Dist>();
                    let campo = std::mem::offset_of!(layout::Dist, broken);
                    for (w, bits) in c.quebras.iter().enumerate() {
                        for q in (0..32).filter(|q| bits >> q & 1 != 0) {
                            let o = (w * 32 + q) * t + campo;
                            if let Some(e) = x.espelho.get_mut(o..o + 4) {
                                e.copy_from_slice(&1u32.to_ne_bytes());
                            }
                        }
                    }
                }
            }
            // o resultado não voltou: o que a GPU tem é desconhecido
            None => {
                for b in [2, 4, 5, 33, 34, 39, 44] {
                    por(b, Vec::new());
                }
            }
        }
    }
}

/// Prepara a simulação para o passo na CPU: topologia, alvos, explosões, sono, classes e taxas.
fn preparar(sim: &mut Sim) {
    crate::solver::ensure_topology(sim);
    crate::solver::forces::begin_step(sim);
    crate::sono::inicio(sim);
    crate::solver::classificar(sim);
    crate::solver::marcar_rapidas(sim);
}

/// Tamanhos lidos de volta, na ordem dos trechos do buffer de leitura.
#[derive(Clone, Copy)]
struct Tamanhos {
    n: u64,
    dist: u64,
    musculos: u64,
    grupos: u64,
    moveis: u64,
}

impl Tamanhos {
    /// (ligação, bytes) de cada trecho.
    fn trechos(&self) -> [(u32, u64); 9] {
        [
            (2, self.n * 16),
            (4, self.n * 16),
            (5, self.n * 48),
            (16, self.n * 16),
            (39, self.musculos * 48),
            (44, self.grupos * 48),
            (58, self.dist.div_ceil(32) * 4),
            (59, self.moveis * 56),
            (1, std::mem::size_of::<layout::Ctrl>() as u64),
        ]
    }

    fn total(&self) -> u64 {
        self.trechos()
            .iter()
            .map(|t| t.1.next_multiple_of(16))
            .sum()
    }
}

/// Passo enviado, à espera da leitura. Não depende do [`GpuSolver`]: pode ser esperado de qualquer
/// thread, ao serializar ou copiar a simulação.
struct Leitura {
    nucleo: Arc<Nucleo>,
    indice: wgpu::SubmissionIndex,
    buffer: wgpu::Buffer,
    pronto: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    livres: Arc<Mutex<Vec<wgpu::Buffer>>>,
    chegada: Arc<Mutex<Option<Chegada>>>,
    giro: Arc<Mutex<Giro>>,
    tam: Tamanhos,
    volta: Arc<layout::Volta>,
    antes: Sombra,
    moveis: Vec<crate::collider::ColisorMovel>,
    salas: crate::salas::Salas,
    dt: f32,
    passos: u32,
    nan: u32,
}

/// Tempo máximo à espera de um passo antes de dar a placa por perdida.
const ESPERA_MAX: std::time::Duration = std::time::Duration::from_secs(20);

impl Leitura {
    fn esperar(mut self) -> Result<ResultadoPasso, GpuError> {
        let nuc = &self.nucleo;
        let ler = |e: String| GpuError::Readback(e);
        nuc.device
            .poll(wgpu::PollType::Wait {
                submission_index: Some(self.indice.clone()),
                timeout: Some(ESPERA_MAX),
            })
            .map_err(|e| ler(e.to_string()))?;
        if nuc.perdido() {
            return Err(ler("a placa foi perdida".into()));
        }
        self.pronto
            .recv_timeout(ESPERA_MAX)
            .map_err(|e| ler(e.to_string()))?
            .map_err(|e| ler(e.to_string()))?;
        let r = {
            let vista = self
                .buffer
                .get_mapped_range(..)
                .map_err(|e| ler(e.to_string()))?;
            let mut o = 0usize;
            let partes = self.tam.trechos().map(|(_, t)| {
                let p = &vista[o..o + t as usize];
                o += t.next_multiple_of(16) as usize;
                p
            });
            let [pos, vel, pd, impacto, musculos, grupos, quebras, acum, ctrl] = partes;
            let ctrl: layout::Ctrl = bytemuck::pod_read_unaligned(ctrl);
            let quebras: Vec<u32> = bytemuck::pod_collect_to_vec(quebras);
            let mut g = self.giro.lock().unwrap_or_else(|e| e.into_inner());
            // a memória mapeada pode ser lenta de ler aos pedaços: uma cópia, que já é o espelho
            let c = Chegada {
                pos: g.copiar(pos),
                vel: g.copiar(vel),
                pd: g.copiar(pd),
                musculos: musculos.to_vec(),
                grupos: grupos.to_vec(),
                quebras,
            };
            let imp = g.copiar(impacto);
            let antes = std::mem::take(&mut self.antes);
            let r = self.montar(&c, &imp, acum, &ctrl, antes, &mut g);
            g.bytes.push(imp);
            *self.chegada.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
            r
        };
        self.buffer.unmap();
        self.livres
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.buffer.clone());
        Ok(r)
    }

    /// Resultado na ordem original.
    fn montar(
        &self,
        c: &Chegada,
        impacto: &[u8],
        acum: &[u8],
        ctrl: &layout::Ctrl,
        antes: Sombra,
        giro: &mut Giro,
    ) -> ResultadoPasso {
        let (pos, vel, pd) = (&c.pos[..], &c.vel[..], &c.pd[..]);
        let v = &*self.volta;
        let inv = &v.inv;
        let n = inv.len();
        fn item<T: bytemuck::AnyBitPattern>(b: &[u8], k: usize) -> T {
            let t = std::mem::size_of::<T>();
            bytemuck::pod_read_unaligned(&b[k * t..(k + 1) * t])
        }
        let v3 = |b: &[u8], i: usize| glam::Vec3::from_slice(&item::<[f32; 4]>(b, i)[..3]);
        let p = |i: usize| item::<layout::PData>(pd, inv[i] as usize);
        let salas = &self.salas;
        let mut resto = Vec::new();
        if !salas.centros.is_empty() {
            resto.resize(n, glam::Vec3::ZERO);
            crate::solver::par_fill(&mut resto, crate::solver::PAR_LIGHT, |i| {
                crate::salas::ao_mundo(v3(pos, inv[i] as usize), salas.centro(i)).1
            });
        }
        let mut depois = giro.sombras.pop().unwrap_or_default();
        depois.preencher(
            n,
            |i| v3(pos, inv[i] as usize) + salas.centro(i),
            |i| v3(vel, inv[i] as usize),
            |i| {
                let d = p(i);
                let e = [d.inv_mass, d.radius, d.temperature, d.moisture, d.damage];
                (e, crate::ParticleFlags(d.flags))
            },
        );
        let mut recs = giro.impactos.pop().unwrap_or_default();
        recs.resize(n, Default::default());
        crate::solver::par_fill(&mut recs, crate::solver::PAR_LIGHT, |i| {
            let r: [f32; 4] = item(impacto, inv[i] as usize);
            crate::solver::ImpactRec {
                impulse: r[0],
                other: r[1].to_bits(),
                splash: r[2],
                splash_material: r[3].to_bits(),
            }
        });
        let mut mus = vec![(0, 0, 0.0, 0.0); v.musculos.len()];
        for (g, &(k, a, b)) in v.musculos.iter().enumerate() {
            let m: layout::Muscle = item(&c.musculos, g);
            mus[k as usize] = (a, b, m.tension, m.length);
        }
        let mut partidas = Vec::new();
        for (w, bits) in c.quebras.iter().enumerate() {
            for q in (0..32).filter(|q| bits >> q & 1 != 0) {
                partidas.push(v.dist[w * 32 + q]);
            }
        }
        partidas.sort_unstable();
        let nd = ctrl.dens_n.max(1) as f32;
        ResultadoPasso {
            antes,
            depois,
            impacto: recs,
            quebras: partidas,
            musculos: mus,
            grupos: v
                .grupos
                .iter()
                .enumerate()
                .map(|(g, &(p, q))| {
                    let r: layout::Group = item(&c.grupos, g);
                    (p, q, glam::Quat::from_array(r.rot))
                })
                .collect(),
            moveis: self.moveis.clone(),
            acum: (0..self.moveis.len() * 7)
                .map(|k| item::<[u32; 2]>(acum, k))
                .map(|[lo, hi]| (hi as i32 as i64) << 32 | lo as i64)
                .collect(),
            stats: crate::solver::StepStats {
                substeps: ctrl.n_sub,
                subpassos_ilhas: ctrl.n_sub * ctrl.taxa,
                contacts: ctrl.contatos / 2,
                density_error: ctrl.dens_soma as f32 / 4096.0 / nd,
                density_max: f32::from_bits(ctrl.dens_max),
                grid_builds: ctrl.grid_builds,
                motor: crate::motor::Motor::Gpu,
                estouro_vizinhos: ctrl.estouro,
                nan_corrigidos: ctrl.nan + self.nan,
                ..Default::default()
            },
            dt: self.dt,
            passos: self.passos,
            resto,
        }
    }
}

impl GpuSolver {
    /// Nome do adaptador.
    pub fn adapter_name(&self) -> &str {
        &self.nucleo.nome
    }

    /// Dispositivo wgpu em uso.
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.nucleo.device
    }

    /// Envia o estado de uma simulação já preparada ([`preparar`]): cria ou aumenta os buffers que
    /// faltarem e manda só o que mudou.
    fn enviar(&mut self, sim: &Sim, fixos: Option<(u32, u32)>) -> Result<(), GpuError> {
        let nuc = self.nucleo.clone();
        if nuc.perdido() {
            return Err(GpuError::Device("a placa foi perdida".into()));
        }
        let dev = &nuc.device;
        let scope = dev.push_error_scope(wgpu::ErrorFilter::Validation);
        let st = self.state.get_or_insert_with(|| State::novo(dev));
        st.conferir_espelhos();
        let mut k = std::mem::take(&mut st.packed);
        layout::atualizar(sim, &mut k, fixos);
        let n = k.params.n.max(1) as u64;
        let table = k.table as u64;
        let nmax = crate::solver::params::MAX_NEIGHBORS as u64;
        // buffers de trabalho: só o tamanho importa (os que precisam começar em zero são zerados
        // pelos kernels ou no começo do passo; um buffer novo já vem zerado)
        for (b, bytes) in [
            (3, n * 16),
            (6, n * 4),
            (7, n * 4),
            (8, n * 16),
            (10, n * 16),
            (11, n * 16),
            (12, n * 4),
            (13, n * 4),
            (14, n * 4),
            (15, n * 4),
            (16, n * 16),
            (17, n * 8),
            (18, table * 4),
            (19, (table + 1) * 4),
            (20, table * 4),
            (21, n * 4),
            (22, n * 16),
            (23, n * 16),
            (24, n * 16),
            (25, table.div_ceil(1024) * 4),
            (26, n * nmax * 4),
            (27, n * 4),
            (35, k.n_lambdas as u64 * 4),
            (41, k.aeros.len() as u64 * 16),
            (49, k.groups.len() as u64 * 80),
            (51, n * 4),
            (53, n * 16),
            (54, n * 16),
            (64, n * nmax * 4),
            (65, k.dist.len().max(k.muscles.len()) as u64 * 32),
            (62, n * 16),
            (58, k.dist.len().div_ceil(32) as u64 * 4),
            (59, sim.moveis.len() as u64 * 56),
            (IND_BINDING, k.ind_base.len() as u64 * 4),
        ] {
            st.reservar(dev, b, bytes);
        }
        let stride = st.range_stride as usize;
        let mut faixas = vec![0u8; k.ranges.len() * stride];
        for (o, r) in faixas.chunks_mut(stride).zip(&k.ranges) {
            o[..32].copy_from_slice(bytemuck::bytes_of(r));
        }
        fn b<T: bytemuck::NoUninit>(v: &[T]) -> &[u8] {
            bytemuck::cast_slice(v)
        }
        for (lig, dados) in [
            (0, bytemuck::bytes_of(&k.params)),
            (2, b(&k.pos)),
            (4, b(&k.vel)),
            (5, b(&k.pd)),
            (28, b(&k.mats)),
            (29, b(&k.cols)),
            (30, b(&k.heights)),
            (31, b(&k.winds)),
            (32, b(&k.blasts)),
            (33, b(&k.kin)),
            (34, b(&k.dist)),
            (36, b(&k.vols)),
            (37, b(&k.angles)),
            (38, b(&k.pins)),
            (39, b(&k.muscles)),
            (40, b(&k.aeros)),
            (42, b(&k.aero_off)),
            (43, b(&k.aero_list)),
            (44, b(&k.groups)),
            (45, b(&k.gparts)),
            (47, b(&k.rest_off)),
            (48, b(&k.group_of)),
            (52, b(&k.ind_base)),
            (55, b(&k.group_bond_off)),
            (56, b(&k.group_bonds)),
            (57, b(&k.perm)),
            (66, b(&k.sobra_part)),
            (67, b(&k.sobra_ent)),
            (RANGE_BINDING, &faixas),
        ] {
            st.enviar(&nuc, lig, dados);
        }
        // campos de distância: grandes e imutáveis, só quando entra um novo
        if std::mem::take(&mut k.campos_novos) || st.buffers[63].is_none() {
            st.enviar(&nuc, 63, b(&k.campos));
        }
        // o controle muda na GPU a cada passo: vai inteiro
        st.reservar(dev, 1, std::mem::size_of::<layout::Ctrl>() as u64);
        nuc.queue
            .write_buffer(st.buf(1), 0, bytemuck::bytes_of(&k.ctrl));
        st.packed = k;
        if st.groups.is_empty() {
            // um bind group por kernel, só com as ligações que ele usa
            let groups = nuc
                .kernels
                .iter()
                .zip(KERNELS)
                .map(|(k, name)| {
                    let entries: Vec<wgpu::BindGroupEntry> = k
                        .bindings
                        .iter()
                        .map(|&b| wgpu::BindGroupEntry {
                            binding: b,
                            resource: if b == RANGE_BINDING {
                                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                    buffer: st.buf(b),
                                    offset: 0,
                                    size: wgpu::BufferSize::new(32),
                                })
                            } else {
                                st.buf(b).as_entire_binding()
                            },
                        })
                        .collect();
                    dev.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(name),
                        layout: &k.layout,
                        entries: &entries,
                    })
                })
                .collect();
            st.groups = groups;
        }
        pop_scope(scope)
    }

    /// Codifica `n` passos num buffer de comandos e o envia. `publicar`: copia as posições para o
    /// rodízio do render como as do passo dado.
    fn rodar(
        &mut self,
        n: u32,
        zerar: bool,
        publicar: Option<u64>,
    ) -> Result<wgpu::SubmissionIndex, GpuError> {
        let nuc = self.nucleo.clone();
        let st = self.state.as_mut().ok_or(GpuError::NotUploaded)?;
        st.rodou = true;
        let destino = publicar.map(|passo| {
            let quantidade = st.packed.params.n;
            let bytes = quantidade.max(1) as u64 * 16;
            let vaga = &mut st.publicadas[(passo % PUBLICADOS as u64) as usize];
            let buffer = match vaga.take().filter(|p| p.buffer.size() >= bytes) {
                Some(p) => p.buffer,
                None => nuc.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sim-core posições"),
                    size: (bytes + bytes / 4).next_multiple_of(256),
                    usage: wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                }),
            };
            *vaga = Some(PosicoesGpu {
                buffer: buffer.clone(),
                quantidade,
                passo,
            });
            (buffer, quantidade)
        });
        let st = &*st;
        let scope = nuc.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut enc = nuc
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sim-core passos"),
            });
        if zerar {
            enc.clear_buffer(st.buf(58), 0, None);
            enc.clear_buffer(st.buf(59), 0, None);
        }
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("sim-core"),
                timestamp_writes: None,
            });
            for _ in 0..n {
                nuc.encode_step(&mut pass, st);
            }
            if let Some((_, q)) = &destino {
                let (x, y) = layout::groups_for((*q).max(1), crate::solver::params::WG);
                nuc.bind(&mut pass, st, kidx("k_publicar"), 0);
                pass.dispatch_workgroups(x, y, 1);
            }
        }
        if let Some((buffer, q)) = &destino
            && *q > 0
        {
            enc.copy_buffer_to_buffer(st.buf(62), 0, buffer, 0, *q as u64 * 16);
        }
        let i = nuc.queue.submit(Some(enc.finish()));
        pop_scope(scope)?;
        Ok(i)
    }

    /// Copia os resultados para um buffer de leitura e pede o mapeamento (sem esperar).
    fn ler(&mut self, dt: f32, passos: u32, nan: u32) -> Result<Leitura, GpuError> {
        let nuc = self.nucleo.clone();
        let st = self.state.as_mut().ok_or(GpuError::NotUploaded)?;
        let k = &st.packed;
        let tam = Tamanhos {
            n: k.params.n as u64,
            dist: k.dist.len() as u64,
            musculos: k.muscles.len() as u64,
            grupos: k.groups.len() as u64,
            moveis: st.moveis.len() as u64,
        };
        let total = tam.total();
        let scope = nuc.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let livre = {
            let mut l = st.leituras.lock().unwrap_or_else(|e| e.into_inner());
            l.retain(|b| b.size() >= total);
            l.pop()
        };
        let buffer = livre.unwrap_or_else(|| {
            nuc.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sim-core leitura"),
                size: (total + total / 4).next_multiple_of(256),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let mut enc = nuc
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sim-core leitura"),
            });
        let mut o = 0;
        for (b, t) in tam.trechos() {
            if t > 0 {
                enc.copy_buffer_to_buffer(st.buf(b), 0, &buffer, o, t);
            }
            o += t.next_multiple_of(16);
        }
        let indice = nuc.queue.submit(Some(enc.finish()));
        let (tx, pronto) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        pop_scope(scope)?;
        Ok(Leitura {
            nucleo: nuc,
            indice,
            buffer,
            pronto,
            livres: st.leituras.clone(),
            chegada: st.chegada.clone(),
            giro: st.giro.clone(),
            tam,
            volta: st.packed.volta.clone(),
            antes: std::mem::take(&mut st.antes),
            moveis: std::mem::take(&mut st.moveis),
            salas: std::mem::take(&mut st.salas),
            dt,
            passos,
            nan,
        })
    }

    /// Uso direto: envia o estado completo da simulação (o que mudou desde o último envio).
    pub fn upload(&mut self, sim: &Sim) -> Result<(), GpuError> {
        let mut c = sim.clone();
        preparar(&mut c);
        sem_explosoes(&mut c);
        crate::salas::entrar(&mut c);
        self.enviar(&c, None)?;
        if let Some(st) = &mut self.state {
            st.salas = std::mem::take(&mut c.cache.salas);
            st.sombrear(sim);
            st.moveis.clone_from(&sim.moveis);
            st.steps_run = 0;
        }
        Ok(())
    }

    /// Uso direto: roda `n` passos na GPU (sem esperar terminar; use [`Self::finish`] ou
    /// [`Self::download`]). Os subpassos são escolhidos por ela a cada passo.
    pub fn step(&mut self, n: u32) -> Result<(), GpuError> {
        let mut left = n;
        while left > 0 {
            let novo = self.state.as_ref().is_some_and(|s| s.steps_run == 0);
            // vários passos por buffer de comandos
            let chunk = left.min(16);
            self.rodar(chunk, novo, None)?;
            if let Some(st) = &mut self.state {
                st.steps_run += chunk as u64;
            }
            left -= chunk;
        }
        Ok(())
    }

    /// Espera a GPU terminar o trabalho enviado.
    pub fn finish(&self) -> Result<(), GpuError> {
        self.nucleo
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .map(|_| ())
            .map_err(|e| GpuError::Readback(e.to_string()))
    }

    /// Uso direto: traz o estado de volta para a simulação enviada e faz na CPU o fim de passo,
    /// agregado sobre os passos rodados. O que a CPU mudar nele volta para a GPU, que fica pronta para
    /// continuar.
    pub fn download(&mut self, sim: &mut Sim) -> Result<(), GpuError> {
        let st = self.state.as_ref().ok_or(GpuError::NotUploaded)?;
        let passos = st.steps_run as u32;
        if passos == 0 {
            return Ok(());
        }
        let (n, m) = (st.packed.params.n as usize, sim.particles.len());
        if n != m || sim.constraints.distance.len() != st.packed.dist.len() {
            return Err(GpuError::Mismatch(format!(
                "partículas {n} → {m}, distâncias {} → {}",
                st.packed.dist.len(),
                sim.constraints.distance.len()
            )));
        }
        let r = self.ler(sim.config.dt, passos, 0)?.esperar()?;
        crate::sono::consumir_nascidas(sim);
        sim.kinematic_targets.clear();
        sem_explosoes(sim);
        crate::solver::voo::aplicar(sim, r);
        crate::solver::build_public_grid(sim);
        self.upload(sim)
    }

    /// Há uma simulação enviada na GPU.
    pub fn is_uploaded(&self) -> bool {
        self.state.is_some()
    }

    /// Atalho: envia a simulação, roda `n` passos na GPU e traz o resultado de volta.
    pub fn step_sim(&mut self, sim: &mut Sim, n: u32) -> Result<(), GpuError> {
        self.upload(sim)?;
        self.step(n)?;
        self.download(sim)
    }
}

impl Nucleo {
    /// Prepara um kernel: pipeline e bind group (com o deslocamento da faixa, se usar).
    fn bind(&self, pass: &mut wgpu::ComputePass<'_>, st: &State, k: usize, range: u32) {
        if let Some(m) = &st.marcas {
            m.marcar(pass, KERNELS[k]);
        }
        let kern = &self.kernels[k];
        pass.set_pipeline(&kern.pipeline);
        if kern.ranged {
            pass.set_bind_group(0, &st.groups[k], &[range * st.range_stride]);
        } else {
            pass.set_bind_group(0, &st.groups[k], &[]);
        }
    }

    fn encode_step(&self, pass: &mut wgpu::ComputePass<'_>, st: &State) {
        let k = &st.packed;
        let pr = &k.params;
        let n = pr.n;
        let wg = crate::solver::params::WG;
        let ind_buf = st.buf(IND_BINDING);
        // despacho direto (fora das vagas de subpasso)
        let direct = |pass: &mut wgpu::ComputePass<'_>, name: &str, items: u32, per: u32| {
            if items == 0 {
                return;
            }
            let (x, y) = layout::groups_for(items, per);
            self.bind(pass, st, kidx(name), 0);
            pass.dispatch_workgroups(x, y, 1);
        };
        let single = |pass: &mut wgpu::ComputePass<'_>, name: &str| {
            self.bind(pass, st, kidx(name), 0);
            pass.dispatch_workgroups(1, 1, 1);
        };
        // despacho indireto: zero workgroups quando a vaga está inativa (ou a grade não é refeita)
        let indirect = |pass: &mut wgpu::ComputePass<'_>, name: &str, class: u32, range: u32| {
            self.bind(pass, st, kidx(name), range);
            pass.dispatch_workgroups_indirect(ind_buf, class as u64 * 12);
        };
        let has_aero = !k.aeros.is_empty();
        let has_groups = !k.groups.is_empty();
        let thermal = pr.opts & 1 != 0;
        let slots = layout::vagas(k);
        let iterations = pr.sub[2];
        let collide_its = pr.counts3[1].max(1);
        let soft_extra = pr.counts3[2] != 0;
        let last = pr.counts3[3] != 0;
        // com os contatos por último, eles rodam nas últimas `collide_its` iterações
        let first_collide = if last {
            iterations.saturating_sub(collide_its.min(iterations))
        } else {
            0
        };
        single(pass, "k_ctrl_reset");
        direct(pass, "k_step_begin", n, wg);
        if has_groups {
            direct(pass, "k_grupos", k.groups.len() as u32, 1);
        }
        single(pass, "k_choose_substeps");
        for _ in 0..slots {
            single(pass, "k_substep_begin");
            if has_aero {
                indirect(pass, "k_face_force", C_AERO, 0);
                indirect(pass, "k_aero_gather", C_PART, 0);
            }
            indirect(pass, "k_predict", C_PART, 0);
            single(pass, "k_grid_decide");
            indirect(pass, "k_grid_count", C_GPART, 0);
            indirect(pass, "k_scan_local", C_GSCAN, 0);
            indirect(pass, "k_scan_blocks", C_GONE, 0);
            indirect(pass, "k_scan_add", C_GTABLE, 0);
            indirect(pass, "k_grid_scatter", C_GPART, 0);
            indirect(pass, "k_grid_sort", C_GTABLE, 0);
            indirect(pass, "k_neighbors", C_GPART, 0);
            for e in [
                "k_ext_contar",
                "k_ext_reservar",
                "k_ext_encher",
                "k_ext_ordenar",
            ] {
                indirect(pass, e, C_GPART, 0);
            }
            if k.n_lambdas > 0 {
                indirect(pass, "k_lambda_reset", C_LAMBDA, 0);
            }
            for it in 0..iterations {
                let collide = it >= first_collide && it < first_collide + collide_its;
                // iterações extras (sem contatos) só refinam as restrições rígidas
                let stiff_only = !collide && !soft_extra;
                // a sobra vem antes das cores: a última palavra é do Gauss-Seidel (e das juntas)
                let sobra = |pass: &mut wgpu::ComputePass<'_>, q: usize, calc: &str| {
                    if let Some(s) = &k.sobra_plan[q] {
                        indirect(pass, calc, s.calc.1, s.calc.0);
                        indirect(pass, "k_sobra_somar", s.somar.1, s.somar.0);
                    }
                };
                if !(stiff_only && k.sobra_plan[0].is_some_and(|s| s.reforco)) {
                    sobra(pass, 0, "k_sobra_dist");
                }
                let rigidas = k.color_plan.iter().filter(|c| c.rigida);
                for c in rigidas {
                    if !stiff_only {
                        indirect(pass, "k_color", c.class, c.range);
                    } else if c.nucleo.1 > 0 {
                        indirect(pass, "k_color", c.nucleo.2, c.nucleo.0);
                    }
                }
                if !stiff_only {
                    sobra(pass, 1, "k_sobra_dist");
                    for c in k.color_plan.iter().filter(|c| !c.rigida) {
                        indirect(pass, "k_color", c.class, c.range);
                    }
                }
                let contatos = |pass: &mut wgpu::ComputePass<'_>| {
                    indirect(pass, "k_contact_count", C_PART, 0);
                    indirect(pass, "k_contact_delta", C_PART, 0);
                    indirect(pass, "k_contact_apply", C_PART, 0);
                    if k.has_liquid {
                        indirect(pass, "k_pbf_lambda", C_PART, 0);
                        indirect(pass, "k_pbf_delta", C_PART, 0);
                        indirect(pass, "k_pbf_apply", C_PART, 0);
                    }
                };
                if collide && !last {
                    contatos(pass);
                }
                if has_groups {
                    indirect(pass, "k_shape_frame", C_GROUPS, 0);
                    indirect(pass, "k_shape_rest", C_GROUPS, 0);
                }
                sobra(pass, 2, "k_sobra_mus");
                for c in &k.muscle_plan {
                    indirect(pass, "k_muscle", c.class, c.range);
                }
                if collide && last {
                    contatos(pass);
                }
            }
            indirect(pass, "k_vel_gather", C_PART, 0);
            if has_groups {
                indirect(pass, "k_vel_grupo", C_GROUPS, 0);
                if k.n_parados > 0 {
                    indirect(pass, "k_vel_segura", C_GROUPS, 0);
                }
            }
            indirect(pass, "k_vel_apply", C_PART, 0);
        }
        if thermal {
            if k.listas_do_calor {
                single(pass, "k_calor_listas");
                for e in [
                    "k_neighbors",
                    "k_ext_contar",
                    "k_ext_reservar",
                    "k_ext_encher",
                    "k_ext_ordenar",
                ] {
                    direct(pass, e, n, wg);
                }
            }
            direct(pass, "k_thermal_gather", n, wg);
            direct(pass, "k_thermal_apply", n, wg);
        }
        direct(pass, "k_step_end", n, wg);
        if has_groups {
            direct(pass, "k_group_wake", k.groups.len() as u32, 1);
        }
        direct(pass, "k_bounds", n, wg);
        single(pass, "k_step_finish");
    }
}

// ---------------------------------------------------------------------------------------------
// Passo dos mundos: `Sim::step` usa a GPU quando ligada e escolhida
// ---------------------------------------------------------------------------------------------

static LIGADO: AtomicBool = AtomicBool::new(false);
static NUCLEO: Mutex<Option<Arc<Nucleo>>> = Mutex::new(None);
/// Preparo em andamento noutra thread ([`preparar_em_fundo`]).
static PREPARO: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// Abaixo disto (partículas vivas ao abrir a cena) o motor é a CPU, sem medir: o envio e a volta
/// custam mais que o ganho.
pub const SHARED_MIN_PARTICLES: usize = 1500;

/// Permite (ou não) que os mundos do processo usem a GPU. Ao ligar, compila os kernels no contexto do
/// processo ([`Contexto::compartilhado_ou_novo`]; o render pode ter entregue o dele) e devolve o nome
/// do adaptador. Cada mundo escolhe o motor ao abrir ([`Sim::escolher_motor`]). O resultado continua
/// determinístico na mesma máquina e driver, mas difere do da CPU no arredondamento (ver o módulo).
pub fn enable_shared(ligar: bool) -> Result<String, GpuError> {
    if !ligar {
        // o preparo ligaria de novo ao terminar
        esperar_preparo();
        LIGADO.store(false, Ordering::SeqCst);
        return Ok(String::new());
    }
    let mut g = NUCLEO.lock().unwrap_or_else(|e| e.into_inner());
    let nucleo = match g.as_ref().filter(|n| !n.perdido()) {
        Some(n) => n.clone(),
        None => {
            let n = Arc::new(Nucleo::do_contexto(&Contexto::compartilhado_ou_novo()?)?);
            *g = Some(n.clone());
            n
        }
    };
    LIGADO.store(true, Ordering::SeqCst);
    Ok(nucleo.nome.clone())
}

/// Como [`enable_shared`], noutra thread: compilar os kernels leva segundos na primeira vez, e a cena pode
/// ser montada enquanto isso. `pronto` recebe o resultado. Quem precisa da GPU (medir o motor de uma cena
/// com partículas bastantes, dar um passo nela) espera; a escolha do motor e o replay são os mesmos de um
/// preparo à vista. Uma cena com poucas partículas fica na CPU sem esperar.
pub fn preparar_em_fundo(pronto: impl FnOnce(Result<String, GpuError>) + Send + 'static) {
    let mut p = PREPARO.lock().unwrap_or_else(|e| e.into_inner());
    if p.is_some() {
        return;
    }
    // sem thread, quem chamou segue na CPU, como numa máquina sem GPU
    match std::thread::Builder::new()
        .name("evengia-gpu".into())
        .spawn(move || pronto(enable_shared(true)))
    {
        Ok(t) => *p = Some(t),
        Err(e) => tracing::warn!("simulação na CPU: não foi possível preparar a GPU: {e}"),
    }
}

/// Espera o preparo de [`preparar_em_fundo`], se houver um.
pub fn esperar_preparo() {
    // com a trava na mão: quem chegar junto também espera
    let mut p = PREPARO.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(t) = p.take() {
        let _ = t.join();
    }
}

/// O passo na GPU está permitido. Não espera o preparo.
pub fn shared_enabled() -> bool {
    LIGADO.load(Ordering::SeqCst)
}

fn sem_explosoes(sim: &mut Sim) {
    sim.force_fields
        .retain(|f| !matches!(f, crate::sim::ForceField::Blast { .. }));
}

/// Prepara e lança o próximo passo do mundo na GPU.
fn lancar(sim: &mut Sim) -> Result<(), GpuError> {
    // um replay ou um save gravado na GPU começa nela
    if sim.cache.gpu.0.is_none() {
        esperar_preparo();
    }
    if !shared_enabled() {
        return Err(GpuError::Unsupported("a GPU está desligada".into()));
    }
    let mut solver = match sim.cache.gpu.0.take() {
        Some(s) => s,
        None => {
            let g = NUCLEO.lock().unwrap_or_else(|e| e.into_inner());
            let n = g.clone().ok_or(GpuError::NotUploaded)?;
            Box::new(GpuSolver::do_nucleo(n))
        }
    };
    preparar(sim);
    // as explosões já viraram velocidade
    sem_explosoes(sim);
    let fixos = crate::solver::forces::choose_substeps(sim);
    let volta = crate::salas::entrar(sim);
    let enviado = solver.enviar(sim, Some(fixos));
    crate::salas::sair(sim, volta);
    enviado?;
    if let Some(st) = &mut solver.state {
        st.salas.clone_from(&sim.cache.salas);
        st.sombrear(sim);
        st.moveis.clone_from(&sim.moveis);
    }
    solver.rodar(1, true, Some(sim.step_index + 1))?;
    let leitura = solver.ler(sim.config.dt, 1, sim.cache.nan)?;
    sim.voo.lancar(Box::new(move || {
        leitura.esperar().map_err(|e| e.to_string())
    }));
    sim.cache.gpu.0 = Some(solver);
    // o passo lançado já consumiu
    sim.kinematic_targets.clear();
    Ok(())
}

/// Um passo do mundo com a GPU: aplica o lançado na chamada anterior (na primeira, lança e espera) e
/// lança o próximo. `false`: o passo é da CPU (motor escolhido, ou a GPU falhou).
pub(crate) fn passo(sim: &mut Sim) -> bool {
    use crate::motor::Motor;
    if !sim.voo.ha() {
        if sim.motor.motor != Motor::Gpu {
            return false;
        }
        if let Err(e) = lancar(sim) {
            sim.motor_falhou(e.to_string());
            return false;
        }
    }
    if !sim.aplicar_voo() {
        return false;
    }
    if sim.motor.motor == Motor::Gpu
        && let Err(e) = lancar(sim)
    {
        sim.motor_falhou(e.to_string());
    }
    true
}

/// Passos cronometrados por motor em [`medir_motor`]. Vale o mais rápido: o que atrapalha (outro programa,
/// outra thread da abertura) só soma tempo.
const PASSOS_MEDIDOS: usize = 3;

/// Ver [`Sim::medir_motor`]. O relógio só entra aqui: o resultado vira estado.
pub(crate) fn medir_motor(sim: &Sim) -> Option<crate::motor::MedidaMotor> {
    use crate::motor::{MedidaMotor, Motor};
    if sim.particles.alive_count() < SHARED_MIN_PARTICLES {
        return None;
    }
    esperar_preparo();
    if !shared_enabled() {
        return None;
    }
    let medir = |motor: Motor| -> Option<f32> {
        let mut c = sim.clone();
        c.definir_motor(motor);
        // o primeiro passo cria buffers e aquece caches; não conta
        c.step();
        let mut melhor = f32::INFINITY;
        for _ in 0..PASSOS_MEDIDOS {
            let t = std::time::Instant::now();
            c.step();
            melhor = melhor.min(t.elapsed().as_secs_f32() * 1000.0);
        }
        (c.motor.motor == motor).then_some(melhor)
    };
    Some(MedidaMotor {
        cpu_ms: medir(Motor::Cpu)?,
        gpu_ms: medir(Motor::Gpu)?,
        dividida: Contexto::do_desenho(),
    })
}

impl GpuSolver {
    /// Recursos do dispositivo que [`GpuSolver::medir_fases`] usa.
    pub const RECURSOS_FASES: wgpu::Features =
        wgpu::Features::TIMESTAMP_QUERY.union(wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES);

    /// Roda um passo (uso direto, depois de [`GpuSolver::upload`]) e devolve quanto cada kernel levou na
    /// placa, ms, somado sobre os subpassos, e quantas vezes foi chamado. Exige um dispositivo com
    /// `TIMESTAMP_QUERY` e `TIMESTAMP_QUERY_INSIDE_PASSES`.
    pub fn medir_fases(&mut self) -> Result<Vec<(&'static str, f64, u32)>, GpuError> {
        let (dev, fila) = (self.nucleo.device.clone(), self.nucleo.queue.clone());
        if !dev.features().contains(Self::RECURSOS_FASES) {
            return Err(GpuError::Unsupported("sem carimbos de tempo".into()));
        }
        let m = Arc::new(Marcas {
            consultas: dev.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("sim-core fases"),
                ty: wgpu::QueryType::Timestamp,
                count: wgpu::QUERY_SET_MAX_QUERIES,
            }),
            nomes: Default::default(),
        });
        self.state.as_mut().ok_or(GpuError::NotUploaded)?.marcas = Some(m.clone());
        let r = self.step(1);
        if let Some(st) = &mut self.state {
            st.marcas = None;
        }
        r?;
        let nomes = std::mem::take(&mut *m.nomes.lock().unwrap_or_else(|e| e.into_inner()));
        let bytes = (nomes.len() as u64 * 8).max(8);
        let criar = |usage| {
            dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sim-core fases"),
                size: bytes,
                usage,
                mapped_at_creation: false,
            })
        };
        let a = criar(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let b = criar(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let mut enc = dev.create_command_encoder(&Default::default());
        enc.resolve_query_set(&m.consultas, 0..nomes.len() as u32, &a, 0);
        enc.copy_buffer_to_buffer(&a, 0, &b, 0, bytes);
        fila.submit(Some(enc.finish()));
        b.map_async(wgpu::MapMode::Read, .., |_| {});
        self.finish()?;
        let dados = b
            .get_mapped_range(..)
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let t: Vec<u64> = dados
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        let passo = fila.get_timestamp_period() as f64 * 1e-6;
        let mut soma: Vec<(&'static str, f64, u32)> = Vec::new();
        for (w, nome) in t.windows(2).zip(&nomes) {
            let ms = w[1].saturating_sub(w[0]) as f64 * passo;
            match soma.iter_mut().find(|s| s.0 == *nome) {
                Some(s) => (s.1, s.2) = (s.1 + ms, s.2 + 1),
                None => soma.push((nome, ms, 1)),
            }
        }
        Ok(soma)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// O WGSL é válido e todo kernel existe (não precisa de placa).
    #[test]
    fn shader_valido() {
        let usados = reflect_bindings(&shader_source()).expect("WGSL inválido");
        assert_eq!(usados.len(), KERNELS.len());
        assert!(usados.iter().flatten().all(|&b| b <= MAX_BINDING));
    }

    /// As estruturas têm o tamanho das do WGSL.
    #[test]
    fn tamanhos_iguais_aos_do_wgsl() {
        use wgpu::naga;
        let m = naga::front::wgsl::parse_str(&shader_source()).expect("WGSL inválido");
        let tam = |nome: &str| {
            m.types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(nome))
                .and_then(|(_, t)| match &t.inner {
                    naga::TypeInner::Struct { span, .. } => Some(*span as usize),
                    _ => None,
                })
        };
        for (nome, rust) in [
            ("Params", std::mem::size_of::<layout::Params>()),
            ("Ctrl", std::mem::size_of::<layout::Ctrl>()),
            ("PData", std::mem::size_of::<layout::PData>()),
            ("Mat", std::mem::size_of::<layout::Mat>()),
            ("Col", std::mem::size_of::<layout::Col>()),
            ("Dist", std::mem::size_of::<layout::Dist>()),
            ("Muscle", std::mem::size_of::<layout::Muscle>()),
            ("Group", std::mem::size_of::<layout::Group>()),
        ] {
            assert_eq!(tam(nome), Some(rust), "{nome}");
        }
    }
}
