//! Captura de tela para a `api` (`Media.Screenshot`, prints do MCP e do teste automático de
//! fases) com o runtime aberto: um renderer próprio no mesmo dispositivo wgpu da janela, criado
//! na primeira captura.

use api::{CaptureRequest, FrameCapture, Png};
use game::GameRules;
use glam::Quat;
use render::{
    CameraPose, CameraRig, CameraSwitcher, DebugView, ExtractCache, ExtractOptions, Projection,
    QuadroCameraView, Renderer, RgbaImage, active_camera_pose_quadro, entidade_em_primeira_pessoa,
    extract_quadro, overview_pose_quadro,
};
use sim_core::gpu::Contexto;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use world::{QuadroMundo, QuadroPar, World};

struct EstadoCaptura {
    renderer: Renderer,
    rig: CameraRig,
    cache: ExtractCache,
}

/// Capturador de tela do runtime.
pub struct CapturaRuntime {
    gpu: Arc<Contexto>,
    projeto: PathBuf,
    estado: Mutex<Option<EstadoCaptura>>,
}

impl std::fmt::Debug for CapturaRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturaRuntime").finish_non_exhaustive()
    }
}

impl CapturaRuntime {
    /// Capturador no contexto da janela, para o projeto dado.
    pub fn new(gpu: Arc<Contexto>, projeto: PathBuf) -> Self {
        Self {
            gpu,
            projeto,
            estado: Mutex::new(None),
        }
    }
}

fn visualizacao(nome: &str) -> Result<DebugView, String> {
    Ok(match game::input::normalizar(nome).as_str() {
        "" | "nenhuma" | "none" => DebugView::Nenhuma,
        "temperature" | "temperatura" => DebugView::Temperatura,
        "moisture" | "umidade" => DebugView::Umidade,
        "tension" | "tensao" | "stress" => DebugView::Tensao,
        "wind" | "vento" => DebugView::Vento,
        "lod" => DebugView::Lod,
        outro => return Err(format!("visualização desconhecida '{outro}'")),
    })
}

impl FrameCapture for CapturaRuntime {
    fn capture(&self, req: CaptureRequest, world: &World<GameRules>) -> Result<Png, String> {
        let img = self.desenhar(req, world)?;
        let bytes = render::encode_png(&img).map_err(|e| e.to_string())?;
        Ok(Png {
            largura: img.width(),
            altura: img.height(),
            bytes,
        })
    }

    fn capture_bgra(
        &self,
        req: CaptureRequest,
        world: &World<GameRules>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let img = self.desenhar(req, world)?;
        let (w, h) = img.dimensions();
        let mut b = img.into_raw();
        for [r, _, a, _] in b.as_chunks_mut::<4>().0 {
            std::mem::swap(r, a);
        }
        Ok((w, h, b))
    }
}

impl CapturaRuntime {
    /// Desenha o mundo como pedido e lê a textura.
    fn desenhar(&self, req: CaptureRequest, world: &World<GameRules>) -> Result<RgbaImage, String> {
        let largura = if req.largura == 0 { 1280 } else { req.largura };
        let altura = if req.altura == 0 { 720 } else { req.altura };
        let debug = visualizacao(&req.visualizacao)?;
        let mut guarda = self
            .estado
            .lock()
            .map_err(|_| "capturador indisponível (pânico anterior)".to_string())?;
        let st = guarda.get_or_insert_with(|| EstadoCaptura {
            renderer: Renderer::novo(&self.gpu, wgpu::TextureFormat::Rgba8UnormSrgb),
            rig: CameraRig::new(),
            cache: ExtractCache::new(),
        });
        let atual = QuadroMundo::de_mundo(world);
        let par = QuadroPar {
            anterior: atual.clone(),
            atual,
            ..QuadroPar::default()
        };
        let quadro = &*par.atual;
        let camera = req.camera.trim();
        let pose: CameraPose = if camera.is_empty() {
            let mut sw = CameraSwitcher::new("");
            active_camera_pose_quadro(&par, 1.0, &mut st.rig, &mut sw, 0.0)
        } else if camera == "editor" {
            overview_pose_quadro(quadro)
        } else if let Some(ent) = camera.strip_prefix("head:") {
            let (p, r) = quadro
                .olhos(ent)
                .ok_or_else(|| format!("entidade '{ent}' não existe"))?;
            CameraPose {
                position: p,
                // os olhos apontam para +Z; a câmera, para -Z
                rotation: r * Quat::from_rotation_y(std::f32::consts::PI),
                projection: Projection::Perspectiva {
                    fov: 70f32.to_radians(),
                    near: 0.05,
                    far: 2000.0,
                },
            }
        } else {
            let def = quadro
                .camera(camera)
                .ok_or_else(|| format!("câmera '{camera}' não existe"))?;
            st.rig.evaluate(def, &QuadroCameraView::new(&par, 1.0), 0.0)
        };
        st.renderer.set_debug_view(debug);
        let opts = ExtractOptions {
            projeto: Some(&self.projeto),
            esperar: true,
            primeira_pessoa: camera.strip_prefix("head:").or_else(|| {
                camera
                    .is_empty()
                    .then(|| entidade_em_primeira_pessoa(quadro))?
            }),
            ..ExtractOptions::default()
        }
        .with_camera(&pose)
        .with_debug_view(debug);
        let cena = extract_quadro(&par, &opts, &mut st.cache);
        let img = st
            .renderer
            .render_to_rgba(&cena, &pose, largura, altura)
            .map_err(|e| e.to_string())?;
        st.cache.recycle(cena);
        Ok(img)
    }
}
