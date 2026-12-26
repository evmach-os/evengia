//! Captura de tela do editor ([`api::FrameCapture`]) para os prints do MCP e da API: renderiza
//! o mundo fora da tela num `Renderer` próprio que divide o dispositivo de GPU com a janela.
//!
//! Câmeras aceitas: `"editor"` (a pose atual do viewport, com a visualização e a seleção dele),
//! `""` (a câmera ativa do mundo), `"head:<entidade>"` (olhos do corpo) e o id de qualquer
//! câmera da cena. A captura roda na thread de quem pediu (com o lock da engine), sem passar
//! pela thread da interface, então responde mesmo com a janela ocupada.

use api::{CaptureRequest, FrameCapture, Png};
use game::GameRules;
use glam::{Quat, Vec3};
use parking_lot::{Mutex, RwLock};
use render::{
    CameraPose, CameraRig, DebugView, ExtractCache, ExtractOptions, HeadPoseSource, LodRegion,
    LodRegionsSource, Projection, QualityPreset, Renderer, WorldCameraView, extract_scene,
    overview_pose,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use world::{SceneGame, World};

/// Regiões de nível de detalhe do mundo, para a visualização `lod`.
pub struct FonteLod<'a, G: SceneGame>(pub &'a World<G>);

impl<G: SceneGame> LodRegionsSource for FonteLod<'_, G> {
    fn lod_regions(&self, out: &mut Vec<LodRegion>) {
        for r in self.0.lod_regions() {
            out.push(LodRegion {
                bounds: r.caixa,
                level: 2u8.saturating_sub(r.nivel.detail()),
            });
        }
    }

    fn max_lod_level(&self) -> u8 {
        2
    }
}

/// Olhos dos personagens e dos corpos articulados (câmeras de cabeça).
pub struct FonteCabecas<'a, G: SceneGame>(pub &'a World<G>);

impl<G: SceneGame> HeadPoseSource for FonteCabecas<'_, G> {
    fn head_eye_pose(&self, entity: &str) -> Option<(Vec3, Quat)> {
        // os olhos do mundo olham para +Z; a câmera, para -Z
        self.0
            .olhos_do_personagem(entity)
            .or_else(|| world::head_eye_pose(self.0, entity))
            .map(|(p, r)| (p, r * Quat::from_rotation_y(std::f32::consts::PI)))
    }
}

/// Visualização de depuração pelo nome do contrato (`temperature`, `moisture`, `tension`,
/// `wind`, `lod`) ou pelo nome em português.
pub fn visualizacao_por_nome(nome: &str) -> Option<DebugView> {
    Some(match nome.trim() {
        "" | "nenhuma" | "none" => DebugView::Nenhuma,
        "temperature" | "temperatura" => DebugView::Temperatura,
        "moisture" | "umidade" => DebugView::Umidade,
        "tension" | "tensao" | "tensão" => DebugView::Tensao,
        "wind" | "vento" => DebugView::Vento,
        "lod" => DebugView::Lod,
        _ => return None,
    })
}

/// Estado do viewport que a captura enxerga (atualizado pela interface a cada quadro).
#[derive(Clone, Debug)]
pub struct EstadoViewportCompartilhado {
    /// Pose atual do viewport.
    pub pose: Option<CameraPose>,
    /// Visualização de depuração do viewport.
    pub visualizacao: DebugView,
    /// Qualidade.
    pub qualidade: QualityPreset,
    /// Malhas ou partículas (depuração).
    pub modo_visual: render::VisualMode,
    /// Tamanho do viewport, px.
    pub tamanho: [u32; 2],
    /// Seleção.
    pub selecionados: BTreeSet<String>,
}

impl Default for EstadoViewportCompartilhado {
    fn default() -> Self {
        Self {
            pose: None,
            visualizacao: DebugView::Nenhuma,
            qualidade: QualityPreset::Media,
            modo_visual: render::VisualMode::Malhas,
            tamanho: [1280, 720],
            selecionados: BTreeSet::new(),
        }
    }
}

/// Medida de uma captura.
#[derive(Clone, Debug, Default)]
pub struct MedidaCaptura {
    /// Câmera pedida.
    pub camera: String,
    /// Tamanho, px.
    pub tamanho: [u32; 2],
    /// Tempo total (extração, render, leitura e PNG), ms.
    pub ms: f64,
    /// Bytes do PNG.
    pub bytes: usize,
}

/// Partes da captura compartilhadas com a interface.
#[derive(Clone)]
pub struct CapturaCompartilhada {
    /// Estado do viewport.
    pub viewport: Arc<RwLock<EstadoViewportCompartilhado>>,
    /// Últimas medidas (mais recente no fim).
    pub medidas: Arc<Mutex<Vec<MedidaCaptura>>>,
    renderer: Arc<Mutex<Option<Renderer>>>,
    contexto: Arc<render::Contexto>,
    /// Arquivos que mudaram no disco, para o cache da captura reler.
    pub mudancas: Arc<Mutex<Vec<import::AssetChanged>>>,
    /// Pasta do projeto aberto, de onde o viewport tira modelos e imagens.
    pub projeto: Arc<Mutex<Option<PathBuf>>>,
}

impl CapturaCompartilhada {
    /// Partes novas sobre o dispositivo da janela (o renderer da captura nasce no primeiro
    /// pedido).
    pub fn new(contexto: Arc<render::Contexto>) -> Self {
        Self {
            viewport: Arc::new(RwLock::new(EstadoViewportCompartilhado::default())),
            medidas: Arc::new(Mutex::new(Vec::new())),
            renderer: Arc::new(Mutex::new(None)),
            contexto,
            mudancas: Arc::default(),
            projeto: Arc::default(),
        }
    }

    /// Capturador para entregar à engine.
    pub fn capturador(&self) -> Box<dyn FrameCapture> {
        Box::new(CapturaEditor {
            partes: self.clone(),
            cache: Mutex::new(ExtractCache::new()),
        })
    }

    /// Cria o renderer da captura agora (evita o custo no primeiro print).
    pub fn preaquecer(&self) {
        let mut r = self.renderer.lock();
        if r.is_none() {
            *r = Some(Renderer::novo(
                &self.contexto,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            ));
        }
    }
}

/// Capturador entregue à engine.
pub struct CapturaEditor {
    partes: CapturaCompartilhada,
    cache: Mutex<ExtractCache>,
}

/// Pose de uma câmera pedida pela API.
pub fn pose_pedida(
    camera: &str,
    world: &World<GameRules>,
    rig: &mut CameraRig,
    pose_editor: Option<CameraPose>,
) -> Result<CameraPose, String> {
    let cabecas = FonteCabecas(world);
    let pose = match camera {
        "editor" => pose_editor.unwrap_or_else(|| overview_pose(world)),
        "" => match world.active_camera() {
            Some(def) => {
                let view = WorldCameraView::new(world).with_heads(Some(&cabecas));
                rig.evaluate(def, &view, 0.0)
            }
            None => pose_editor.unwrap_or_else(|| overview_pose(world)),
        },
        c if c.starts_with("head:") => {
            let id = &c["head:".len()..];
            let (p, r) = cabecas
                .head_eye_pose(id)
                .ok_or_else(|| format!("'{id}' não tem cabeça (personagem ou corpo articulado)"))?;
            CameraPose {
                position: p,
                rotation: r,
                projection: Projection::Perspectiva {
                    fov: 70f32.to_radians(),
                    near: 0.02,
                    far: 1500.0,
                },
            }
        }
        id => {
            let def = world
                .camera(id)
                .ok_or_else(|| format!("câmera '{id}' não existe"))?;
            let view = WorldCameraView::new(world).with_heads(Some(&cabecas));
            rig.evaluate(def, &view, 0.0)
        }
    };
    Ok(pose)
}

impl CapturaEditor {
    /// Desenha o pedido fora da tela. `esperar` = até os arquivos e malhas ficarem prontos.
    fn desenhar(
        &self,
        req: &CaptureRequest,
        world: &World<GameRules>,
        esperar: bool,
    ) -> Result<render::RgbaImage, String> {
        let vp = self.partes.viewport.read().clone();
        let largura = if req.largura == 0 {
            vp.tamanho[0]
        } else {
            req.largura
        }
        .max(16);
        let altura = if req.altura == 0 {
            vp.tamanho[1]
        } else {
            req.altura
        }
        .max(16);
        let editor = req.camera == "editor";
        let visualizacao = if editor && req.visualizacao.is_empty() {
            vp.visualizacao
        } else {
            visualizacao_por_nome(&req.visualizacao)
                .ok_or_else(|| format!("visualização '{}' desconhecida", req.visualizacao))?
        };
        let pose = {
            // estado novo a cada print: a câmera pode ter mudado desde o último
            let mut rig = CameraRig::new();
            pose_pedida(&req.camera, world, &mut rig, vp.pose)?
        };
        let lod = FonteLod(world);
        let mut opts = ExtractOptions::default()
            .with_camera(&pose)
            .with_debug_view(visualizacao);
        opts.lod = Some(&lod);
        opts.projeto = world.raiz.as_deref();
        opts.esperar = esperar;
        if editor {
            opts.selected = vp.selecionados.clone();
        }
        let cena = {
            let mut cache = self.cache.lock();
            cache.recarregar(&std::mem::take(&mut *self.partes.mudancas.lock()));
            extract_scene(world, &opts, &mut cache)
        };
        let imagem = {
            let mut guarda = self.partes.renderer.lock();
            let r = guarda.get_or_insert_with(|| {
                Renderer::novo(&self.partes.contexto, wgpu::TextureFormat::Rgba8UnormSrgb)
            });
            r.set_quality(vp.qualidade);
            r.set_debug_view(visualizacao);
            r.set_visual_mode(vp.modo_visual);
            r.render_to_rgba(&cena, &pose, largura, altura)
        };
        self.cache.lock().recycle(cena);
        imagem.map_err(|e| e.to_string())
    }
}

impl FrameCapture for CapturaEditor {
    fn capture(&self, req: CaptureRequest, world: &World<GameRules>) -> Result<Png, String> {
        let t0 = Instant::now();
        let imagem = self.desenhar(&req, world, true)?;
        let (largura, altura) = imagem.dimensions();
        let png = render::encode_png(&imagem).map_err(|e| e.to_string())?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        tracing::info!(
            "captura '{}' {largura}×{altura} em {ms:.1} ms ({} bytes)",
            if req.camera.is_empty() {
                "ativa"
            } else {
                req.camera.as_str()
            },
            png.len()
        );
        let mut m = self.partes.medidas.lock();
        m.push(MedidaCaptura {
            camera: req.camera.clone(),
            tamanho: [largura, altura],
            ms,
            bytes: png.len(),
        });
        let excesso = m.len().saturating_sub(64);
        m.drain(..excesso);
        Ok(Png {
            largura,
            altura,
            bytes: png,
        })
    }

    fn capture_bgra(
        &self,
        req: CaptureRequest,
        world: &World<GameRules>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        // captura contínua: o que ainda carrega aparece nos quadros seguintes
        let imagem = self.desenhar(&req, world, false)?;
        let (largura, altura) = imagem.dimensions();
        let mut pixels = imagem.into_raw();
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Ok((largura, altura, pixels))
    }
}
