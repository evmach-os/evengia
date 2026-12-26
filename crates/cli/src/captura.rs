//! Capturador de tela por render headless: implementa `api::FrameCapture` com
//! `render::Renderer::new_headless` + `render::extract`.
//!
//! A GPU é inicializada numa thread própria logo na criação (aquecimento), para que o primeiro
//! print não pague esse custo; depois, cada print reaproveita o renderer, o cache de extração
//! (geometria estática) e o rig de câmeras. Câmeras: vazio = a ativa da cena; `editor` = vista
//! geral (não há viewport de editor no modo headless); `head:<entidade>` = olhos do corpo; outro
//! = id de câmera.

use std::sync::Arc;
use std::time::{Duration, Instant};

use api::{CaptureRequest, FrameCapture, Png};
use game::GameRules;
use glam::{Quat, Vec3};
use parking_lot::{Condvar, Mutex};
use render::{
    CameraPose, CameraRig, CameraSwitcher, DebugView, ExtractCache, ExtractOptions, HeadPoseSource,
    LodRegion, LodRegionsSource, Projection, Renderer, WorldCameraView, active_camera_pose_with,
    extract_scene, overview_pose,
};
use world::World;

/// Tamanho padrão do print.
const PADRAO: (u32, u32) = (960, 540);
/// Prazo para a GPU ficar pronta.
const PRAZO_GPU: Duration = Duration::from_secs(60);

struct Contexto {
    renderer: Renderer,
    cache: ExtractCache,
    chave_estatica: Option<(String, usize)>,
}

#[derive(Default)]
struct Estado {
    contexto: Option<Result<Contexto, String>>,
}

/// Capturador de tela por render headless (ver o módulo).
pub struct CapturaRender {
    estado: Arc<(Mutex<Estado>, Condvar)>,
}

impl std::fmt::Debug for CapturaRender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturaRender").finish_non_exhaustive()
    }
}

impl Default for CapturaRender {
    fn default() -> Self {
        Self::new()
    }
}

impl CapturaRender {
    /// Cria o capturador e começa a inicializar a GPU em segundo plano.
    pub fn new() -> Self {
        let estado: Arc<(Mutex<Estado>, Condvar)> = Arc::default();
        let e2 = estado.clone();
        let r = std::thread::Builder::new()
            .name("evengia-render-headless".into())
            .spawn(move || {
                let inicio = Instant::now();
                let r = Renderer::new_headless().map_err(|e| e.to_string());
                match &r {
                    Ok(rd) => tracing::info!(
                        "render headless pronto em {:.0} ms{}",
                        inicio.elapsed().as_secs_f64() * 1000.0,
                        rd.adapter_info()
                            .map(|i| format!(" ({}, {:?})", i.name, i.backend))
                            .unwrap_or_default()
                    ),
                    Err(e) => tracing::warn!("render headless indisponível: {e}"),
                }
                let ctx = r.map(|renderer| Contexto {
                    renderer,
                    cache: ExtractCache::new(),
                    chave_estatica: None,
                });
                let (m, cv) = &*e2;
                m.lock().contexto = Some(ctx);
                cv.notify_all();
            });
        if let Err(e) = r {
            estado.0.lock().contexto = Some(Err(format!(
                "não foi possível criar a thread do render: {e}"
            )));
        }
        Self { estado }
    }
}

/// Olhos de uma entidade como câmera. `world::head_eye_pose` olha para +Z; a câmera, para -Z.
fn olhos(world: &World<GameRules>, entidade: &str) -> Option<(Vec3, Quat)> {
    let (p, r) = world
        .olhos_do_personagem(entidade)
        .or_else(|| world::head_eye_pose(world, entidade))?;
    Some((p, r * Quat::from_rotation_y(std::f32::consts::PI)))
}

/// Poses da cabeça dos corpos articulados e dos personagens.
struct Cabecas<'a>(&'a World<GameRules>);

impl HeadPoseSource for Cabecas<'_> {
    fn head_eye_pose(&self, entity: &str) -> Option<(Vec3, Quat)> {
        olhos(self.0, entity)
    }
}

/// Regiões de nível de detalhe do mundo (para a visualização `lod`).
struct Regioes<'a>(&'a World<GameRules>);

impl LodRegionsSource for Regioes<'_> {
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

fn visualizacao(nome: &str) -> DebugView {
    match nome {
        "temperature" => DebugView::Temperatura,
        "moisture" => DebugView::Umidade,
        "tension" => DebugView::Tensao,
        "wind" => DebugView::Vento,
        "lod" => DebugView::Lod,
        _ => DebugView::Nenhuma,
    }
}

/// Pose da câmera pedida. O estado (mola, órbita) nasce a cada print: guardado, uma câmera alterada depois do
/// primeiro continuaria mostrando a vista antiga.
fn pose(camera: &str, world: &World<GameRules>) -> Result<CameraPose, String> {
    let cabecas = Cabecas(world);
    let (mut rig, mut switcher) = (CameraRig::new(), CameraSwitcher::new(""));
    match camera {
        "" => {
            // Algumas câmeras (terceira pessoa, transições) convergem com o tempo.
            let mut pose = overview_pose(world);
            for _ in 0..4 {
                pose = active_camera_pose_with(world, &mut rig, &mut switcher, 0.5, Some(&cabecas));
            }
            Ok(pose)
        }
        "editor" => Ok(overview_pose(world)),
        c if c.starts_with("head:") => {
            let id = &c["head:".len()..];
            let (olho, rotacao) =
                olhos(world, id).ok_or_else(|| format!("'{id}' não tem cabeça"))?;
            // Olho um pouco à frente e plano próximo além do raio das partículas da cabeça:
            // a vista não mostra o próprio crânio por dentro.
            let rotacao = rotacao.normalize();
            Ok(CameraPose {
                position: olho + rotacao * Vec3::NEG_Z * 0.05,
                rotation: rotacao,
                projection: Projection::Perspectiva {
                    fov: 70f32.to_radians(),
                    near: 0.18,
                    far: 1000.0,
                },
            })
        }
        id => {
            let def = world
                .camera(id)
                .cloned()
                .ok_or_else(|| format!("câmera '{id}' não existe"))?;
            let view = WorldCameraView::new(world).with_heads(Some(&cabecas));
            let mut pose = rig.evaluate(&def, &view, 0.0);
            for _ in 0..3 {
                pose = rig.evaluate(&def, &view, 0.5);
            }
            Ok(pose)
        }
    }
}

impl FrameCapture for CapturaRender {
    fn capture(&self, req: CaptureRequest, world: &World<GameRules>) -> Result<Png, String> {
        let img = self.desenhar(&req, world)?;
        Ok(Png {
            largura: img.width(),
            altura: img.height(),
            bytes: render::encode_png(&img).map_err(|e| e.to_string())?,
        })
    }

    fn capture_bgra(
        &self,
        req: CaptureRequest,
        world: &World<GameRules>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        let img = self.desenhar(&req, world)?;
        let (largura, altura) = img.dimensions();
        let mut bytes = img.into_raw();
        for p in bytes.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        Ok((largura, altura, bytes))
    }
}

impl CapturaRender {
    /// Desenha o pedido, em RGBA.
    fn desenhar(
        &self,
        req: &CaptureRequest,
        world: &World<GameRules>,
    ) -> Result<render::RgbaImage, String> {
        let (m, cv) = &*self.estado;
        let mut estado = m.lock();
        let limite = Instant::now() + PRAZO_GPU;
        while estado.contexto.is_none() {
            if cv.wait_until(&mut estado, limite).timed_out() {
                return Err("a GPU não ficou pronta a tempo".into());
            }
        }
        let ctx = match estado.contexto.as_mut() {
            Some(Ok(c)) => c,
            Some(Err(e)) => return Err(format!("render headless indisponível: {e}")),
            None => return Err("render headless indisponível".into()),
        };
        let largura = if req.largura == 0 {
            PADRAO.0
        } else {
            req.largura
        };
        let altura = if req.altura == 0 {
            PADRAO.1
        } else {
            req.altura
        };
        let vista = visualizacao(&req.visualizacao);
        // A geometria estática muda quando o mundo é refeito (outra cena, recarga).
        let chave = (world.scene.nome.clone(), world.sim.colliders.len());
        if ctx.chave_estatica.as_ref() != Some(&chave) {
            ctx.cache.invalidate_static();
            ctx.chave_estatica = Some(chave);
        }
        let pose = pose(&req.camera, world)?;
        let regioes = Regioes(world);
        let mut opts = ExtractOptions::default()
            .with_camera(&pose)
            .with_debug_view(vista);
        // sem a pasta, modelos, sprites e materiais visuais não aparecem; o print espera a leitura
        opts.projeto = world.raiz.as_deref();
        opts.esperar = true;
        if vista == DebugView::Lod {
            opts.lod = Some(&regioes);
        }
        ctx.renderer.set_debug_view(vista);
        let cena = extract_scene(world, &opts, &mut ctx.cache);
        let img = ctx
            .renderer
            .render_to_rgba(&cena, &pose, largura, altura)
            .map_err(|e| e.to_string());
        ctx.cache.recycle(cena);
        img
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};

    #[test]
    fn camera_alterada_muda_o_print_seguinte() {
        let base = std::env::temp_dir().join(format!("evengia-pose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        world::Project::create(&base, "pose").unwrap();
        let mut c = EngineConfig::new(&base, EngineMode::Headless);
        c.scripts = ScriptHostMode::Off;
        let e = EngineHandle::open(c).unwrap();
        for y in [3.0f32, 40.0] {
            let modo = format!(r#"{{"Free":{{"position":[0,{y},9],"yaw":0,"pitch":0}}}}"#);
            let p = e.with_mut(|e| {
                e.upsert_camera_json("foto", "", &modo, 60.0, world::Author::Claude)
                    .unwrap();
                e.set_active_camera("foto", 0.0).unwrap();
                pose("", e.world()).unwrap()
            });
            assert!((p.position.y - y).abs() < 1e-3, "{:?}", p.position);
        }
        drop(e);
        let _ = std::fs::remove_dir_all(&base);
    }
}
