//! O renderer wgpu: recursos reaproveitados entre quadros, descarte, sombras, cena opaca,
//! transparente ordenada, contorno, camada de depuração, bloom e composição.

mod alturas;
mod ar_do_fogo;
pub(crate) mod arvores;
mod chamas;
mod efeitos;
mod gramado;
mod luzes;
mod malhas;
mod marcadas;
mod memoria;
mod modelos;
mod pipelines;
mod prepare;
mod quadro;
mod sombras;
mod targets;
mod tempo_gpu;
mod temporal;
mod texturas;
mod types;
mod visao;

pub use tempo_gpu::TempoEtapas;

use crate::agua::{AguaBlocos, MalhaAgua, VerticeAgua};
use crate::debug::DebugView;
use crate::error::RenderError;
use crate::pendencias::{Assentar, OQueFalta, PERTO, Pendencias, notavel};
use crate::pose::CameraPose;
use crate::quality::{ControleAuto, QualityPreset, QualitySettings};
use crate::scene::{Dim, Pose, RenderScene, SurfaceMesh, SurfaceStyle, VisualMesh, VisualMode};
use crate::sky::SkyState;
use crate::surface::SurfaceParams;
use alturas::Alturas;
use efeitos::{Item, Rastros, Tipo};
use glam::Vec3;
use luzes::{FACES_MAX, LuzesQuadro, LuzesUniform};
use malhas::{CacheAgua, CacheMalhas, Chamada, Parte, TerrenoGpu};
use modelos::{CacheModelos, ChamadaModelo, ChaveParte, Parcela};
use pipelines::{Fixos, Layouts, Pipelines};
use prepare::{Alcance, FrameParams, PackedParticles};
use sim_core::Aabb;
use sim_core::gpu::Contexto;
use sombras::{CASCATAS, VistaSombra};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Instant;
use targets::{BufferDiferencial, GrowBuffer, Readback, ShadowMap, Targets};
use texturas::{Amostradores, CacheImagens, ENVIO_POR_QUADRO, chave};
use types::{
    BloomUniform, EmissorUniform, FrameUniform, IconeInstance, ParticleInstance, PostUniform,
    SpriteInstance,
};
use visao::{Tronco, distancia};

/// Imagem RGBA de 8 bits (sRGB), como sai de [`Renderer::render_to_rgba`].
pub type RgbaImage = image::RgbaImage;

/// Medidas do último quadro.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Largura, px.
    pub width: u32,
    /// Altura, px.
    pub height: u32,
    /// Escala da resolução interna, por eixo.
    pub escala: f32,
    /// Nível de qualidade em uso (no automático, o escolhido).
    pub nivel: QualityPreset,
    /// Partículas opacas desenhadas.
    pub opaque_particles: usize,
    /// Sprites de gás desenhados.
    pub gas_particles: usize,
    /// Volumes de chama desenhados.
    pub flames: usize,
    /// Partículas líquidas entregues à superfície.
    pub liquid_particles: usize,
    /// Triângulos de superfície líquida desenhados.
    pub water_triangles: usize,
    /// Triângulos de malhas opacas (sem o terreno; inclui as malhas visuais).
    pub mesh_triangles: usize,
    /// Objetos visíveis (corpos, construções, rochas, árvores, sólidos reconstruídos).
    pub visual_meshes: usize,
    /// Objetos fora da vista ou longe demais.
    pub culled_meshes: usize,
    /// Triângulos dos objetos visíveis.
    pub visual_triangles: usize,
    /// Partes de modelos visíveis.
    pub model_parts: usize,
    /// Sprites desenhados.
    pub sprites: usize,
    /// Lotes de emissores desenhados.
    pub emitters: usize,
    /// Luzes de cena visíveis.
    pub lights: usize,
    /// Partículas escondidas por estarem representadas por malhas visuais.
    pub covered_particles: usize,
    /// Triângulos do terreno desenhados.
    pub terrain_triangles: usize,
    /// Segmentos de linha de depuração.
    pub lines: usize,
    /// Riscos de chuva.
    pub rain_streaks: u32,
    /// As partículas do `Sim` foram desenhadas pelas posições que já estavam na GPU.
    pub gpu_positions: bool,
    /// Malhas enviadas à GPU neste quadro.
    pub uploaded_meshes: usize,
    /// Bytes de poses enviados neste quadro.
    pub uploaded_pose_bytes: usize,
    /// Desenhos pedidos, com as sombras.
    pub draw_calls: usize,
    /// A superfície líquida não mudou neste quadro.
    pub surface_cached: bool,
    /// Quantas vezes a placa já refez as alturas da água.
    pub surface_heights: u64,
    /// Blocos de água refeitos na última tarefa.
    pub surface_blocks: usize,
    /// Tempo da última tarefa da água (fora da thread do quadro, salvo nos prints), ms.
    pub surface_ms: f64,
    /// Tempo de preparação na CPU, ms.
    pub cpu_ms: f64,
    /// Tempo de gravação e fechamento dos comandos (sombras e cena em paralelo), ms.
    pub encode_ms: f64,
    /// Tempo de envio à fila, ms. Com o solver na mesma placa, inclui esperar a vez na fila.
    pub submit_ms: f64,
    /// Etapa mais demorada da preparação e o tempo dela, ms (a causa de um engasgo).
    pub pior_etapa: (&'static str, f64),
    /// Tempo de espera pela GPU e cópia da imagem (só nos prints), ms.
    pub readback_ms: f64,
    /// Tempo de GPU do quadro (carimbos da GPU; de um quadro recente, lido sem esperar), ms.
    /// `None` se o dispositivo não tem `TIMESTAMP_QUERY` + `TIMESTAMP_QUERY_INSIDE_ENCODERS`.
    pub gpu_ms: Option<f64>,
    /// Tempo de GPU por etapa, do mesmo quadro de [`Self::gpu_ms`].
    pub etapas: Option<TempoEtapas>,
    /// Tempo total da chamada, ms.
    pub total_ms: f64,
}

/// Quadro que passa disto na CPU do render vai para o log com a etapa culpada, ms.
const ENGASGO_MS: f64 = 25.0;

/// Mede as etapas de um quadro e guarda a pior.
struct Etapas {
    desde: Instant,
    pior: (&'static str, f64),
}

impl Etapas {
    fn nova() -> Self {
        Self {
            desde: Instant::now(),
            pior: ("", 0.0),
        }
    }

    /// Fecha a etapa que acabou.
    fn fim(&mut self, nome: &'static str) {
        let agora = Instant::now();
        let ms = (agora - self.desde).as_secs_f64() * 1000.0;
        if ms > self.pior.1 {
            self.pior = (nome, ms);
        }
        self.desde = agora;
    }
}

/// Uniform e grupo de uma vista (câmera, cascata ou face de luz).
struct VistaGpu {
    buf: wgpu::Buffer,
    grupo: wgpu::BindGroup,
}

/// Superfície pronta da cena, convertida para a GPU.
enum SuperficieGpu {
    Liquida(Option<Arc<MalhaAgua>>),
    Opaca(Arc<VisualMesh>),
}

/// O que um passe de sombra desenha.
#[derive(Default)]
struct ListaSombra {
    terreno: Vec<Range<u32>>,
    objetos: Vec<Chamada>,
    modelos: Vec<ChamadaModelo>,
    particulas: Range<u32>,
}

/// Vetores reaproveitados entre quadros.
#[derive(Default)]
struct Rascunho {
    particulas: PackedParticles,
    /// Poses dos modelos.
    poses: Vec<Pose>,
    /// A neutra, as da cena e as dos modelos, como vão para a GPU.
    todas_poses: Vec<Pose>,
    parcelas: Vec<Parcela>,
    bases: Vec<u32>,
    ordem: Vec<(u64, u32, u32)>,
    ordem_modelos: Vec<(ChaveParte, u32)>,
    itens: Vec<Item>,
    gas: Vec<ParticleInstance>,
    sprites: Vec<SpriteInstance>,
    lotes_emissor: Vec<(EmissorUniform, usize)>,
    bytes_emissor: Vec<u8>,
    chaves_emissor: Vec<(f32, u32)>,
    ordem_emissor: Vec<u32>,
}

/// Renderer de cenas de partículas, malhas, modelos e efeitos sobre wgpu 30.
///
/// Os recursos de GPU são criados uma vez e reaproveitados: malhas pela revisão, modelos e
/// imagens pelo `Arc`, poses reenviadas só onde mudaram, alvos por tamanho.
pub struct Renderer {
    device: Arc<wgpu::Device>,
    queue: Arc<wgpu::Queue>,
    output_format: wgpu::TextureFormat,
    contexto: Option<Arc<Contexto>>,
    quality: QualityPreset,
    auto: ControleAuto,
    alvo_ms: f32,
    debug_view: DebugView,
    visual_mode: VisualMode,
    layouts: Layouts,
    fixos: Fixos,
    linear_sampler: wgpu::Sampler,
    shadow_sampler: wgpu::Sampler,
    amostradores: Amostradores,
    camera: VistaGpu,
    vistas_sombra: Vec<VistaGpu>,
    vista_teto: Option<VistaGpu>,
    /// Lugar da vista de cima que está no mapa; `None` = refazer.
    teto_pronto: Option<[i32; 3]>,
    /// Algo da cena mudou depois do último mapa de cima.
    teto_velho: bool,
    luzes_buf: wgpu::Buffer,
    celulas_buf: wgpu::Buffer,
    post_buf: wgpu::Buffer,
    temporal: temporal::Temporal,
    /// Os prints são quadros seguidos.
    sequencia: bool,
    bloom_buf: wgpu::Buffer,
    shadow: ShadowMap,
    shadow_local: ShadowMap,
    shadow_vazio: ShadowMap,
    /// Direção do sol nos mapas de sombra.
    sol_das_sombras: Vec3,
    /// Luz desenhada em cada primeira face do mapa das luzes (posição, alcance, direção).
    faces_prontas: [Option<([u32; 4], [u32; 4])>; FACES_MAX],
    /// Pipelines por quantidade de amostras de MSAA (trocar de nível não recompila).
    pipelines: Vec<Pipelines>,
    ativo: usize,
    composites: Vec<(wgpu::TextureFormat, wgpu::RenderPipeline)>,
    /// Alvos dos últimos tamanhos, o atual primeiro.
    targets: Vec<Targets>,
    readback: Option<Readback>,
    opaque_buf: BufferDiferencial,
    gas_buf: GrowBuffer,
    marca_buf: GrowBuffer,
    chamas: Option<chamas::ChamasGpu>,
    contorno_buf: GrowBuffer,
    line_buf: GrowBuffer,
    icone_buf: GrowBuffer,
    sprite_buf: GrowBuffer,
    emissor_buf: GrowBuffer,
    ordem_buf: GrowBuffer,
    grupos_emissor: BTreeMap<usize, wgpu::BindGroup>,
    bases_buf: BufferDiferencial,
    poses_buf: BufferDiferencial,
    marcas_buf: BufferDiferencial,
    solver: Option<(wgpu::Buffer, wgpu::Buffer)>,
    malhas: CacheMalhas,
    modelos: CacheModelos,
    imagens: CacheImagens,
    arvores: arvores::ArvoresGpu,
    memoria: memoria::MemoriaGpu,
    gramado: gramado::GramadoGpu,
    agua_gpu: CacheAgua,
    agua: AguaBlocos,
    /// Alturas da água na placa; `None` = a água sai só da malha da CPU.
    alturas: Option<Alturas>,
    sem_alturas: wgpu::BindGroup,
    faltam: Assentar,
    superficies: BTreeMap<usize, (Arc<SurfaceMesh>, SuperficieGpu, u64)>,
    terrain: Option<TerrenoGpu>,
    horizonte: Option<TerrenoGpu>,
    luzes: LuzesQuadro,
    rastros: Rastros,
    rascunho: Rascunho,
    quadro: u64,
    stats: FrameStats,
    tempo_gpu: Option<tempo_gpu::TempoGpu>,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("output_format", &self.output_format)
            .field("adapter", &self.adapter_info().map(|a| &a.name))
            .field("quality", &self.quality)
            .field("debug_view", &self.debug_view)
            .finish_non_exhaustive()
    }
}

/// Alvos de tamanhos recentes guardados (o automático vai e volta entre poucas escalas).
const ALVOS_GUARDADOS: usize = 3;

/// Tempo de GPU alvo do modo automático: um quadro de 60 Hz com folga para o passo da simulação.
const ALVO_PADRAO_MS: f32 = 11.0;

struct Partilhados<'a> {
    luzes: &'a wgpu::Buffer,
    celulas: &'a wgpu::Buffer,
    poses: &'a wgpu::Buffer,
    marcas: &'a wgpu::Buffer,
    /// Memória do chão em volta da câmera.
    memoria: &'a wgpu::Buffer,
    /// Posições do solver (passo anterior e atual).
    solver: (&'a wgpu::Buffer, &'a wgpu::Buffer),
    sampler: &'a wgpu::Sampler,
}

fn frame_bind_group(
    device: &wgpu::Device,
    layouts: &Layouts,
    buf: &wgpu::Buffer,
    sol: &wgpu::TextureView,
    locais: &wgpu::TextureView,
    p: &Partilhados<'_>,
) -> wgpu::BindGroup {
    let recursos = [
        buf.as_entire_binding(),
        wgpu::BindingResource::TextureView(sol),
        wgpu::BindingResource::Sampler(p.sampler),
        p.luzes.as_entire_binding(),
        p.celulas.as_entire_binding(),
        wgpu::BindingResource::TextureView(locais),
        p.poses.as_entire_binding(),
        p.solver.0.as_entire_binding(),
        p.solver.1.as_entire_binding(),
        p.marcas.as_entire_binding(),
        p.memoria.as_entire_binding(),
    ];
    let entries: Vec<wgpu::BindGroupEntry<'_>> = recursos
        .into_iter()
        .enumerate()
        .map(|(k, resource)| wgpu::BindGroupEntry {
            binding: k as u32,
            resource,
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("render: frame"),
        layout: &layouts.frame,
        entries: &entries,
    })
}

fn uniform_buffer(device: &wgpu::Device, label: &str, size: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn output_mode(format: wgpu::TextureFormat) -> Result<f32, RenderError> {
    use wgpu::TextureFormat as F;
    if format.is_srgb() {
        return Ok(0.0);
    }
    match format {
        F::Rgba8Unorm | F::Bgra8Unorm | F::Rgb10a2Unorm => Ok(1.0),
        F::Rgba16Float | F::Rgba32Float | F::Rg11b10Ufloat => Ok(2.0),
        other => Err(RenderError::FormatoNaoSuportado(other)),
    }
}

impl Renderer {
    /// Cria um renderer sem janela na placa mais potente, ou na de nome
    /// [`crate::placa::VAR_PLACA`] (respeita `WGPU_BACKEND`).
    pub fn new_headless() -> Result<Self, RenderError> {
        let d = crate::placa::criar_contexto(None)?;
        tracing::info!(
            "render sem janela em {} ({:?}, {:?})",
            d.info.name,
            d.info.backend,
            d.info.device_type
        );
        Ok(Self::novo(&d, Readback::FORMAT))
    }

    /// Cria um renderer sobre um contexto de GPU: o de
    /// [`crate::placa::criar_contexto`] ou o de [`crate::placa::contexto_da_janela`]. `format` é o formato
    /// dos alvos passados a [`Renderer::render`].
    pub fn novo(d: &Arc<Contexto>, format: wgpu::TextureFormat) -> Self {
        let mut r = Self::with_device(d.dispositivo.clone(), d.fila.clone(), format);
        r.contexto = Some(d.clone());
        r
    }

    /// Cria um renderer sobre um dispositivo e uma fila soltos. `format` é o formato dos alvos
    /// passados a [`Renderer::render`].
    pub fn with_device(
        device: Arc<wgpu::Device>,
        queue: Arc<wgpu::Queue>,
        format: wgpu::TextureFormat,
    ) -> Self {
        let tempo_gpu = tempo_gpu::TempoGpu::new(&device, &queue);
        let quality = QualityPreset::default();
        let settings = quality.settings();
        let layouts = Layouts::new(&device);
        let sampler = |label, compare| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare,
                ..Default::default()
            })
        };
        let linear_sampler = sampler("render: linear", None);
        let shadow_sampler = sampler("render: sombra", Some(wgpu::CompareFunction::LessEqual));
        let luzes_buf = uniform_buffer(&device, "render: luzes", size_of::<LuzesUniform>());
        let luzes = LuzesQuadro::default();
        let celulas_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("render: grade de luzes"),
            size: size_of_val(&luzes.celulas[..]) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let marcas_buf =
            BufferDiferencial::new(&device, "render: superfícies", wgpu::BufferUsages::STORAGE);
        let poses_buf =
            BufferDiferencial::new(&device, "render: poses", wgpu::BufferUsages::STORAGE);
        let shadow_vazio = ShadowMap::new(&device, 1, 1);
        let memoria = memoria::MemoriaGpu::new(&device);
        let gramado = gramado::GramadoGpu::new(&device);
        let camera = {
            let buf = uniform_buffer(&device, "render: frame", size_of::<FrameUniform>());
            let grupo = frame_bind_group(
                &device,
                &layouts,
                &buf,
                &shadow_vazio.view,
                &shadow_vazio.view,
                &Partilhados {
                    luzes: &luzes_buf,
                    celulas: &celulas_buf,
                    poses: &poses_buf.gpu.buffer,
                    marcas: &marcas_buf.gpu.buffer,
                    memoria: &memoria.buffer,
                    solver: (&poses_buf.gpu.buffer, &poses_buf.gpu.buffer),
                    sampler: &shadow_sampler,
                },
            );
            VistaGpu { buf, grupo }
        };
        let vb = wgpu::BufferUsages::VERTEX;
        let agua_gpu = CacheAgua::default();
        // com e sem MSAA desde já: compilar quando o automático troca de nível pararia o jogo por
        // mais de cem milissegundos
        let amostras = [settings.msaa_samples, 5 - settings.msaa_samples.min(4)];
        let (fixos, (a, b)) = rayon::join(
            || Fixos::new(&device, &layouts),
            || {
                rayon::join(
                    || Pipelines::new(&device, &layouts, amostras[0]),
                    || Pipelines::new(&device, &layouts, amostras[1]),
                )
            },
        );
        let sem_alturas = alturas::grupo_vazio(&device, &layouts);
        let mut r = Self {
            alturas: None,
            sem_alturas,
            fixos,
            pipelines: vec![a, b],
            opaque_buf: BufferDiferencial::new(&device, "render: partículas", vb),
            gas_buf: GrowBuffer::new(&device, "render: gás", vb),
            marca_buf: GrowBuffer::new(&device, "render: marcas", vb),
            chamas: None,
            contorno_buf: GrowBuffer::new(&device, "render: contorno", vb),
            line_buf: GrowBuffer::new(&device, "render: linhas", vb),
            icone_buf: GrowBuffer::new(&device, "render: ícones", vb),
            sprite_buf: GrowBuffer::new(&device, "render: sprites", vb),
            emissor_buf: GrowBuffer::new(&device, "render: emissores", wgpu::BufferUsages::UNIFORM),
            ordem_buf: GrowBuffer::new(&device, "render: emissores (ordem)", vb),
            bases_buf: BufferDiferencial::new(&device, "render: instâncias", vb),
            temporal: temporal::Temporal::new(&device),
            sequencia: false,
            post_buf: uniform_buffer(&device, "render: pós", size_of::<PostUniform>()),
            bloom_buf: uniform_buffer(&device, "render: bloom", size_of::<BloomUniform>()),
            // os mapas de verdade nascem no primeiro quadro, no tamanho do nível
            shadow: ShadowMap::new(&device, 1, 1),
            shadow_local: ShadowMap::new(&device, 1, 1),
            shadow_vazio,
            sol_das_sombras: Vec3::ZERO,
            faces_prontas: [None; FACES_MAX],
            amostradores: Amostradores::new(&device, settings.anisotropy),
            modelos: CacheModelos::new(&device, &queue),
            poses_buf,
            marcas_buf,
            solver: None,
            camera,
            vistas_sombra: Vec::new(),
            vista_teto: None,
            teto_pronto: None,
            teto_velho: false,
            luzes_buf,
            celulas_buf,
            luzes,
            grupos_emissor: BTreeMap::new(),
            malhas: CacheMalhas::default(),
            imagens: CacheImagens::default(),
            arvores: arvores::ArvoresGpu::default(),
            memoria,
            gramado,
            agua: AguaBlocos::com_envio(agua_gpu.envio(&device)),
            faltam: Assentar::default(),
            agua_gpu,
            superficies: BTreeMap::new(),
            device,
            queue,
            output_format: format,
            contexto: None,
            quality,
            auto: ControleAuto::default(),
            alvo_ms: ALVO_PADRAO_MS,
            debug_view: DebugView::Nenhuma,
            visual_mode: VisualMode::Malhas,
            layouts,
            linear_sampler,
            shadow_sampler,
            ativo: 0,
            composites: Vec::new(),
            targets: Vec::new(),
            readback: None,
            terrain: None,
            horizonte: None,
            rastros: Rastros::default(),
            rascunho: Rascunho::default(),
            quadro: 0,
            stats: FrameStats::default(),
            tempo_gpu,
        };
        r.set_agua_na_placa(true);
        r
    }

    /// O solver usa o dispositivo deste renderer: os buffers dele podem ser lidos aqui.
    fn divide_a_placa(&self) -> bool {
        let c = Contexto::compartilhado();
        matches!((&self.contexto, c), (Some(a), Some(b)) if Arc::ptr_eq(a, &b))
    }

    /// Contexto de GPU, quando o renderer nasceu de um: é o que se entrega ao solver
    /// ([`crate::placa::entregar`]) para dividir a placa.
    pub fn contexto(&self) -> Option<&Arc<Contexto>> {
        self.contexto.as_ref()
    }

    /// Dispositivo de GPU.
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// Fila de comandos.
    pub fn queue(&self) -> &Arc<wgpu::Queue> {
        &self.queue
    }

    /// Formato dos alvos de [`Renderer::render`].
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.output_format
    }

    /// Placa em uso (quando o renderer nasceu de um contexto).
    pub fn adapter_info(&self) -> Option<&wgpu::AdapterInfo> {
        self.contexto.as_ref().map(|d| &d.info)
    }

    /// Nível de qualidade pedido.
    pub fn quality(&self) -> QualityPreset {
        self.quality
    }

    /// Troca o nível de qualidade; os recursos afetados são recriados no próximo quadro.
    pub fn set_quality(&mut self, quality: QualityPreset) {
        if self.quality != quality {
            self.auto = ControleAuto::default();
        }
        self.quality = quality;
    }

    /// Tempo de GPU que o modo automático tenta manter por quadro, ms. Com o solver na mesma
    /// placa, desconte o tempo do passo.
    pub fn set_target_ms(&mut self, ms: f32) {
        if ms.is_finite() {
            self.alvo_ms = ms.clamp(1.0, 100.0);
        }
    }

    /// Nível em uso e escala da resolução interna (só o automático muda os dois).
    pub fn effective_quality(&self) -> (QualityPreset, f32) {
        match self.quality {
            QualityPreset::Auto => (self.auto.nivel(), self.auto.escala()),
            q => (q, 1.0),
        }
    }

    /// Os próximos prints são quadros seguidos de um vídeo: valem os efeitos que olham para o quadro
    /// anterior, como na tela. Desligado, cada print é uma imagem avulsa.
    pub fn set_sequencia(&mut self, sim: bool) {
        self.sequencia = sim;
    }

    /// Visualização de depuração atual.
    pub fn debug_view(&self) -> DebugView {
        self.debug_view
    }

    /// Troca a visualização de depuração.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.debug_view = view;
    }

    /// Modo visual atual (malhas ou partículas).
    pub fn visual_mode(&self) -> VisualMode {
        self.visual_mode
    }

    /// Troca o modo visual: [`VisualMode::Particulas`] é a visualização de depuração que
    /// mostra todas as partículas como esferas (sem as malhas visuais). Os mapas de calor
    /// (temperatura, umidade, tensão) também mostram as partículas.
    pub fn set_visual_mode(&mut self, mode: VisualMode) {
        self.visual_mode = mode;
    }

    /// Liga ou desliga as alturas da água na placa (nascem ligadas). Com elas, a água de rio e lago anda entre uma
    /// malha da CPU e a seguinte. A beira ainda não: a água que avança na margem espera a malha.
    pub fn set_agua_na_placa(&mut self, sim: bool) {
        if !sim {
            self.alturas = None;
        } else if self.alturas.is_none() {
            self.alturas = Alturas::nova(&self.device, &self.layouts)
                .inspect_err(|e| tracing::warn!("água sem as alturas na placa: {e}"))
                .ok();
        }
    }

    /// O que o último quadro ainda não pôde desenhar, mais os quadros que a imagem leva para assentar.
    /// Junte com [`crate::ExtractCache::pendencias`].
    pub fn pendencias(&self) -> Pendencias {
        self.faltam.agora
    }

    fn contar_pendencias(&mut self, acumula: bool) {
        let mut p = Pendencias::default();
        let (faltam, prontos) = self.modelos.pendentes();
        p.mais(faltam, prontos, OQueFalta::Modelos);
        let (faltam, prontas) = self.imagens.pendentes();
        p.mais(faltam, prontas, OQueFalta::Texturas);
        p.mais(usize::from(self.agua.por_chegar()), 0, OQueFalta::Agua);
        self.faltam
            .quadro(p, if acumula { temporal::ASSENTA } else { 1 });
    }

    /// Medidas do último quadro.
    pub fn last_stats(&self) -> &FrameStats {
        &self.stats
    }

    fn check_size(&self, w: u32, h: u32) -> Result<(), RenderError> {
        let limite = self.device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > limite || h > limite {
            return Err(RenderError::TamanhoInvalido {
                largura: w,
                altura: h,
                limite,
            });
        }
        Ok(())
    }

    fn ensure_resources(&mut self, settings: &QualitySettings, w: u32, h: u32) {
        if self.pipelines[self.ativo].samples != settings.msaa_samples {
            let achado = self
                .pipelines
                .iter()
                .position(|p| p.samples == settings.msaa_samples);
            self.ativo = achado.unwrap_or_else(|| {
                self.pipelines.push(Pipelines::new(
                    &self.device,
                    &self.layouts,
                    settings.msaa_samples,
                ));
                self.pipelines.len() - 1
            });
            self.targets.clear();
        }
        // o dispositivo do editor pode ter limites menores que o nível pede
        let limite = self.device.limits().max_texture_dimension_2d;
        let lado = settings.shadow_map_size.min(limite);
        let n = settings.shadow_cascades.clamp(1, CASCATAS as u32);
        if self.shadow.size != lado || self.shadow.camadas.len() != n as usize + 1 {
            // a última camada é a vista de cima (onde a chuva não chega)
            self.shadow = ShadowMap::new(&self.device, lado, n + 1);
            self.teto_pronto = None;
            self.grupo_da_camera();
        }
        if self.amostradores.anisotropia != settings.anisotropy {
            self.amostradores = Amostradores::new(&self.device, settings.anisotropy);
            self.imagens
                .refazer_grupos(&self.device, &self.layouts.imagem, &self.amostradores);
            self.modelos
                .refazer_grupos(&self.device, &self.layouts.material, &self.amostradores);
            self.grupos_emissor.clear();
        }
        let serve = |t: &Targets| {
            t.width == w
                && t.height == h
                && t.samples == settings.msaa_samples
                && t.bloom_requested == settings.bloom_mips
        };
        match self.targets.iter().position(serve) {
            Some(0) => {}
            Some(i) => {
                let t = self.targets.remove(i);
                self.targets.insert(0, t);
            }
            None => {
                self.targets.truncate(ALVOS_GUARDADOS - 1);
                self.targets.insert(
                    0,
                    Targets::new(
                        &self.device,
                        &self.layouts,
                        &self.pipelines[self.ativo],
                        &self.linear_sampler,
                        &self.bloom_buf,
                        &self.post_buf,
                        &self.temporal.buf,
                        w,
                        h,
                        settings.bloom_mips,
                    ),
                );
            }
        }
    }

    /// Mapa das luzes de cena: só existe quando alguma projeta sombra.
    fn garantir_sombra_local(&mut self, lado: u32) {
        if self.shadow_local.size != lado || self.shadow_local.camadas.len() != FACES_MAX {
            self.shadow_local = ShadowMap::new(&self.device, lado, FACES_MAX as u32);
            self.faces_prontas = [None; FACES_MAX];
            self.grupo_da_camera();
        }
    }

    fn grupo(&self, buf: &wgpu::Buffer, sombras: bool) -> wgpu::BindGroup {
        let (sol, locais) = if sombras {
            (&self.shadow.view, &self.shadow_local.view)
        } else {
            (&self.shadow_vazio.view, &self.shadow_vazio.view)
        };
        frame_bind_group(
            &self.device,
            &self.layouts,
            buf,
            sol,
            locais,
            &Partilhados {
                luzes: &self.luzes_buf,
                celulas: &self.celulas_buf,
                poses: &self.poses_buf.gpu.buffer,
                marcas: &self.marcas_buf.gpu.buffer,
                memoria: &self.memoria.buffer,
                // sem posições do solver, um buffer qualquer ocupa o lugar (o shader não o lê)
                solver: self.solver.as_ref().map_or(
                    (&self.poses_buf.gpu.buffer, &self.poses_buf.gpu.buffer),
                    |(a, b)| (a, b),
                ),
                sampler: &self.shadow_sampler,
            },
        )
    }

    fn grupo_da_camera(&mut self) {
        self.camera.grupo = self.grupo(&self.camera.buf, true);
    }

    /// Refaz todos os grupos (o buffer de poses foi recriado).
    fn refazer_grupos(&mut self) {
        self.grupo_da_camera();
        if let Some(v) = self.vista_teto.take() {
            let grupo = self.grupo(&v.buf, false);
            self.vista_teto = Some(VistaGpu { buf: v.buf, grupo });
        }
        for k in 0..self.vistas_sombra.len() {
            self.vistas_sombra[k].grupo = self.grupo(&self.vistas_sombra[k].buf, false);
        }
    }

    fn composite_for(&mut self, format: wgpu::TextureFormat) -> usize {
        if let Some(i) = self.composites.iter().position(|(f, _)| *f == format) {
            return i;
        }
        let p = self.layouts.composite_pipeline(&self.device, format);
        self.composites.push((format, p));
        self.composites.len() - 1
    }

    /// Desenha a cena no alvo `target` (formato [`Renderer::output_format`]) de
    /// `width`×`height` px e envia os comandos à fila.
    pub fn render(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        target: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        let format = self.output_format;
        self.render_with_format(scene, camera, target, format, width, height)
    }

    /// Como [`Renderer::render`], para um alvo de outro formato.
    pub fn render_with_format(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        let t0 = Instant::now();
        self.check_size(width, height)?;
        let comandos = self.encode(scene, camera, target, format, width, height, false)?;
        let t1 = Instant::now();
        self.queue.submit(comandos);
        self.stats.submit_ms = t1.elapsed().as_secs_f64() * 1000.0;
        if let Some(t) = &mut self.tempo_gpu {
            t.depois_do_envio(&self.device);
            self.stats.etapas = t.ultimo();
            self.stats.gpu_ms = t.ultimo().map(|e| e.total());
        }
        self.chamas_medidas();
        if self.quality == QualityPreset::Auto {
            // sem carimbos da GPU, o tempo de CPU é a única pista
            let medido = match &self.tempo_gpu {
                Some(t) => t.recem_chegado().map(|e| e.total() as f32),
                None => Some(t0.elapsed().as_secs_f32() * 1000.0),
            };
            if let Some(ms) = medido
                && self.auto.registrar(ms, self.alvo_ms)
            {
                tracing::debug!(
                    "qualidade automática: {} em {:.0}%",
                    self.auto.nivel().nome(),
                    self.auto.escala() * 100.0
                );
            }
        }
        self.stats.total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(())
    }

    /// Desenha a cena fora da tela e devolve a imagem RGBA (sRGB) de `width`×`height`. Espera o
    /// que normalmente fica pronto depois (água, texturas): o print sai completo.
    pub fn render_to_rgba(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, RenderError> {
        let t0 = Instant::now();
        self.check_size(width, height)?;
        if self
            .readback
            .as_ref()
            .is_none_or(|r| r.width != width || r.height != height)
        {
            self.readback = Some(Readback::new(&self.device, width, height));
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("render: print"),
            });
        let Some(rb) = self.readback.take() else {
            return Err(RenderError::Leitura("alvo de leitura ausente".into()));
        };
        let res = self.encode(
            scene,
            camera,
            &rb.view,
            Readback::FORMAT,
            width,
            height,
            true,
        );
        let comandos = match res {
            Ok(c) => c,
            Err(e) => {
                self.readback = Some(rb);
                return Err(e);
            }
        };
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &rb.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &rb.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(rb.padded_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue
            .submit(comandos.into_iter().chain([encoder.finish()]));
        let t_read = Instant::now();
        let img = read_back(&self.device, &rb);
        self.readback = Some(rb);
        if let Some(t) = &mut self.tempo_gpu {
            t.depois_do_envio(&self.device);
        }
        self.chamas_medidas();
        let img = img?;
        self.stats.readback_ms = t_read.elapsed().as_secs_f64() * 1000.0;
        self.stats.total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        Ok(img)
    }

    /// O ar do fogo mede a placa: numa lenta, as chamas gastam menos.
    fn chamas_medidas(&mut self) {
        let medida = self.tempo_gpu.as_ref().and_then(|t| t.recem_chegado());
        if let (Some(e), Some(c)) = (medida, &mut self.chamas) {
            c.medido(e.fogo as f32);
        }
    }

    /// Como [`Renderer::render_to_rgba`], já codificado em PNG.
    pub fn render_to_png(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, RenderError> {
        let img = self.render_to_rgba(scene, camera, width, height)?;
        encode_png(&img)
    }

    /// Sequência curta de quadros em PNG (um por par cena/câmera).
    pub fn render_sequence_png<'a>(
        &mut self,
        frames: impl IntoIterator<Item = (&'a RenderScene, &'a CameraPose)>,
        width: u32,
        height: u32,
    ) -> Result<Vec<Vec<u8>>, RenderError> {
        frames
            .into_iter()
            .map(|(s, c)| self.render_to_png(s, c, width, height))
            .collect()
    }
}

fn fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    group: &wgpu::BindGroup,
    clear: bool,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

fn read_back(device: &wgpu::Device, rb: &Readback) -> Result<RgbaImage, RenderError> {
    let slice = rb.buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| RenderError::Leitura(e.to_string()))?;
    rx.recv()
        .map_err(|e| RenderError::Leitura(e.to_string()))?
        .map_err(|e| RenderError::Leitura(e.to_string()))?;
    let mut pixels = Vec::with_capacity((rb.width * rb.height * 4) as usize);
    {
        let data = slice
            .get_mapped_range()
            .map_err(|e| RenderError::Leitura(e.to_string()))?;
        let row = (rb.width * 4) as usize;
        for y in 0..rb.height as usize {
            let start = y * rb.padded_row as usize;
            pixels.extend_from_slice(&data[start..start + row]);
        }
    }
    rb.buffer.unmap();
    RgbaImage::from_raw(rb.width, rb.height, pixels)
        .ok_or_else(|| RenderError::Leitura("tamanho do buffer não confere".into()))
}

/// Codifica uma imagem RGBA em PNG.
pub fn encode_png(img: &RgbaImage) -> Result<Vec<u8>, RenderError> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| RenderError::Png(e.to_string()))?;
    Ok(out.into_inner())
}

/// Caixa que envolve as partículas e o terreno da cena (ajuda a enquadrar câmeras).
pub fn scene_bounds(scene: &RenderScene) -> Option<Aabb> {
    let mut b = Aabb::EMPTY;
    for p in &scene.particles {
        if p.position.is_finite() {
            b.grow(p.position);
        }
    }
    if let Some(t) = &scene.terrain {
        let tb = t.bounds();
        if tb.min.is_finite() {
            b.grow(tb.min);
            b.grow(tb.max);
        }
    }
    (b.min.x <= b.max.x).then_some(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{ParticleKind, PosicoesCena, RenderParticle, SEM_INTERPOLAR};
    use glam::Mat4;
    use sim_core::gpu::PosicoesGpu;

    /// Desenhar pelas posições do solver dá a mesma imagem que pelas da CPU, com interpolação e com
    /// uma partícula que não interpola. Sem placa, não há o que comparar.
    #[test]
    fn posicoes_do_solver_iguais_as_da_cpu() {
        let Ok(mut r) = Renderer::new_headless() else {
            eprintln!("sem placa de vídeo: teste pulado");
            return;
        };
        crate::placa::entregar(r.contexto().expect("nasceu de um contexto"));
        const ALPHA: f32 = 0.35;
        const N: u32 = 400;
        // índices com buracos, como no `Sim` depois de mortes
        let sim = |k: u32| k * 2 + 3;
        let livre = [0.0f32; 4];
        let mut antes = vec![livre; sim(N) as usize];
        let mut agora = antes.clone();
        let mut cena = RenderScene::default();
        for k in 0..N {
            let a = Vec3::new((k % 20) as f32, 0.0, (k / 20) as f32) * 0.25;
            let b = a + Vec3::new(0.05, 0.1 + 0.001 * k as f32, 0.0);
            let i = sim(k) as usize;
            antes[i] = a.extend(0.1).to_array();
            agora[i] = b.extend(0.1).to_array();
            let salta = k % 7 == 0;
            let p = if salta { b } else { a.lerp(b, ALPHA) };
            let cor = [0.2 + 0.7 * (k % 5) as f32 / 5.0, 0.4, 0.3, 1.0];
            cena.particles
                .push(RenderParticle::new(p, 0.1, cor, ParticleKind::Solido));
            cena.indices_sim
                .push(sim(k) | if salta { SEM_INTERPOLAR } else { 0 });
        }
        let cam = CameraPose::look_at(
            Vec3::new(2.5, 5.0, 9.0),
            Vec3::new(2.5, 0.0, 2.5),
            Vec3::Y,
            crate::Projection::default(),
        );
        let cpu = r.render_to_rgba(&cena, &cam, 320, 200).expect("pela CPU");
        assert!(!r.last_stats().gpu_positions);
        let buf = |v: &[[f32; 4]], passo| PosicoesGpu {
            buffer: malhas::buffer(
                r.device(),
                "teste",
                bytemuck::cast_slice(v),
                wgpu::BufferUsages::STORAGE,
            ),
            quantidade: v.len() as u32,
            passo,
        };
        cena.posicoes = Some(PosicoesCena {
            anterior: buf(&antes, 1),
            atual: buf(&agora, 2),
            alpha: ALPHA,
        });
        let gpu = r.render_to_rgba(&cena, &cam, 320, 200).expect("pela GPU");
        assert!(r.last_stats().gpu_positions);
        // a cena aparece, e as duas diferem no máximo por arredondamento em poucas bordas
        let fundo = cpu.get_pixel(0, 0);
        assert!(cpu.pixels().filter(|p| *p != fundo).count() > 5000);
        let longe = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| {
            a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > 6)
        };
        let ruins = cpu
            .pixels()
            .zip(gpu.pixels())
            .filter(|(a, b)| longe(a, b))
            .count();
        assert!(ruins < 320 * 200 / 500, "{ruins} pixels diferentes");
    }

    /// Objeto pequeno colado à lente não tapa a tela; a um passo dela aparece inteiro, e sem a marca nada muda.
    #[test]
    fn colado_a_lente_se_desfaz() {
        let Ok(mut r) = Renderer::new_headless() else {
            eprintln!("sem placa de vídeo: teste pulado");
            return;
        };
        let caixa = Arc::new(import::modelo::forma("caixa").expect("forma pronta"));
        let cam = CameraPose::look_at(
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(0.0, 2.0, -1.0),
            Vec3::Y,
            crate::Projection::default(),
        );
        // quantos pixels do meio da tela mudam com a caixa ali
        let mut muda = |distancia: f32, some_perto: bool| {
            let mut fora = RenderScene::default();
            let vazia = r.render_to_rgba(&fora, &cam, 160, 90).expect("sem a caixa");
            let lugar = Mat4::from_scale_rotation_translation(
                Vec3::splat(0.2),
                glam::Quat::IDENTITY,
                Vec3::new(0.0, 2.0, -distancia),
            );
            fora.modelos.push(crate::ModeloCena {
                some_perto,
                cor: [1.0, 0.1, 0.1, 1.0],
                ..crate::ModeloCena::novo(caixa.clone(), lugar)
            });
            let com = r.render_to_rgba(&fora, &cam, 160, 90).expect("com a caixa");
            let mudou = vazia.pixels().zip(com.pixels()).filter(|(a, b)| a != b);
            mudou.count()
        };
        assert!(muda(0.3, false) > 3000);
        assert!(muda(0.3, true) < 50);
        let (inteira, marcada) = (muda(2.0, false), muda(2.0, true));
        assert!(inteira > 50, "{inteira}");
        assert_eq!(inteira, marcada);
        let (cheia, meia) = (muda(0.8, false), muda(0.8, true));
        assert!(meia > cheia / 4 && meia < cheia, "{meia} de {cheia}");
    }
}
