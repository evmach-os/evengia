//! Imagem do mundo na janela: recebe o desenho montado em [`crate::leitura`], renderiza com o
//! `render::Renderer` no dispositivo wgpu do eframe numa textura registrada no egui e ajusta a
//! qualidade a qualquer momento.
//!
//! Controle da câmera pelo jogador ([`ControleCamera`]): a ação `olhar` gira as câmeras de
//! terceira pessoa e de órbita em volta do alvo; sem jogador (modo espectador),
//! `andar`/`olhar` voam com a câmera livre.

use crate::leitura::Imagem;
use glam::{Vec2, Vec3};
use render::{CameraPose, QualityPreset, RenderScene, Renderer, VisualMode};
use sim_core::gpu::Contexto;
use std::sync::Arc;
use std::time::Instant;
use world::camera::CameraMode;

/// Pedido do jogador para a câmera neste quadro.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControleCamera {
    /// Giro do olhar, graus (x = direita, y = cima).
    pub olhar: Vec2,
    /// Voo da câmera livre (modo espectador): x = direita, y = cima, z = frente (-1..1).
    pub voo: Option<Vec3>,
    /// Voo acelerado.
    pub rapido: bool,
}

/// Textura do quadro registrada no egui.
struct Alvo {
    _textura: wgpu::Texture,
    view: wgpu::TextureView,
    id: egui::TextureId,
    tamanho: [u32; 2],
}

/// Medidas do último quadro desenhado.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MedidasVisao {
    /// Montagem do desenho a partir do quadro publicado, ms.
    pub extracao_ms: f64,
    /// Parte dela: a pose da câmera, ms.
    pub camera_ms: f64,
    /// Desenho (CPU + envio), ms.
    pub desenho_ms: f64,
    /// Partículas desenhadas.
    pub particulas: usize,
    /// Tamanho, px.
    pub tamanho: [u32; 2],
    /// Medidas do renderer no último quadro desenhado.
    pub render: render::FrameStats,
    /// `alpha` da interpolação visual (1 = o passo atual; até 1,5 quando o passo atrasa).
    pub alpha: f32,
    /// A extração desenhou entre dois passos.
    pub interpolado: bool,
    /// Malhas visuais da extração (peças, quebradas, tempos).
    pub malhas: render::MeshStats,
}

/// Renderização do mundo para a janela.
pub struct Visao {
    renderer: Renderer,
    device: Arc<wgpu::Device>,
    alvo: Option<Alvo>,
    /// Escala da resolução escolhida pelo jogador (0,5 a 1).
    escala: f32,
    cena: Option<RenderScene>,
    /// Pose da câmera no último quadro.
    pub pose: CameraPose,
    /// Direção do giro próprio da câmera de terceira pessoa.
    pub orbita: Option<Vec3>,
    /// Modo da câmera ativa no último quadro.
    pub modo: Option<CameraMode>,
    /// Medidas do último quadro.
    pub medidas: MedidasVisao,
    erro_avisado: bool,
}

impl std::fmt::Debug for Visao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Visao")
            .field("qualidade", &self.renderer.quality())
            .field("medidas", &self.medidas)
            .finish_non_exhaustive()
    }
}

/// Formato da textura do quadro.
const FORMATO: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Como o egui lê a mesma textura.
const FORMATO_DO_EGUI: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

impl Visao {
    /// O renderer que a visão usa. Demora segundos: pode ser feito fora da thread da janela.
    pub fn renderer(gpu: &Arc<Contexto>) -> Renderer {
        Renderer::novo(gpu, FORMATO)
    }

    /// Visão com o `renderer` feito sobre o contexto da janela.
    pub fn new(
        mut renderer: Renderer,
        gpu: &Arc<Contexto>,
        qualidade: QualityPreset,
        escala: f32,
    ) -> Self {
        renderer.set_quality(qualidade);
        tracing::info!("render: {} ({:?})", gpu.info.name, gpu.info.backend);
        Self {
            renderer,
            device: gpu.dispositivo.clone(),
            alvo: None,
            escala: escala.clamp(0.5, 1.0),
            cena: None,
            pose: CameraPose::default(),
            orbita: None,
            modo: None,
            medidas: MedidasVisao::default(),
            erro_avisado: false,
        }
    }

    /// Qualidade atual.
    pub fn qualidade(&self) -> QualityPreset {
        self.renderer.quality()
    }

    /// Modo visual: malhas (padrão) ou a depuração por partículas.
    pub fn modo_visual(&self) -> VisualMode {
        self.renderer.visual_mode()
    }

    /// Alterna malhas ↔ partículas (depuração) e devolve o modo novo.
    pub fn alternar_modo_visual(&mut self) -> VisualMode {
        let novo = match self.renderer.visual_mode() {
            VisualMode::Malhas => VisualMode::Particulas,
            VisualMode::Particulas => VisualMode::Malhas,
        };
        tracing::info!("modo visual: {novo:?}");
        self.renderer.set_visual_mode(novo);
        novo
    }

    /// Troca a qualidade (vale no próximo quadro).
    pub fn definir_qualidade(&mut self, q: QualityPreset) {
        if self.renderer.quality() != q {
            tracing::info!("qualidade gráfica: {}", q.nome());
            self.renderer.set_quality(q);
        }
    }

    /// Escala da resolução do mundo (a interface fica na da janela).
    pub fn definir_escala(&mut self, e: f32) {
        self.escala = e.clamp(0.5, 1.0);
    }

    /// O mundo foi trocado: o último desenho não vale mais.
    pub fn reiniciar(&mut self) {
        self.cena = None;
        self.orbita = None;
    }

    /// Guarda o desenho novo e devolve o anterior, para reaproveitar os vetores.
    pub fn receber(&mut self, i: Imagem, ms: f64) -> Option<RenderScene> {
        self.pose = i.pose;
        self.orbita = i.orbita;
        self.modo = i.modo;
        self.medidas.extracao_ms = ms;
        self.medidas.camera_ms = i.camera_ms;
        self.medidas.particulas = i.cena.particles.len();
        self.medidas.alpha = i.alpha;
        self.medidas.interpolado = i.interpolado;
        self.medidas.malhas = i.malhas;
        self.cena.replace(i.cena)
    }

    /// O que o último quadro desenhado ainda não tinha.
    pub fn pendencias(&self) -> render::Pendencias {
        self.renderer.pendencias()
    }

    /// Falta desenhar o mundo pela primeira vez.
    pub fn vazia(&self) -> bool {
        self.cena.is_none()
    }

    fn garantir_alvo(&mut self, rs: &egui_wgpu::RenderState, w: u32, h: u32) {
        if self.alvo.as_ref().is_some_and(|a| a.tamanho == [w, h]) {
            return;
        }
        let textura = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("runtime: quadro"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMATO,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[FORMATO_DO_EGUI],
        });
        let view = textura.create_view(&wgpu::TextureViewDescriptor::default());
        // o egui trabalha com as cores já codificadas: lida como sRGB, a imagem sairia escura
        let para_o_egui = textura.create_view(&wgpu::TextureViewDescriptor {
            format: Some(FORMATO_DO_EGUI),
            ..Default::default()
        });
        let mut er = rs.renderer.write();
        let id = match &self.alvo {
            Some(a) => {
                er.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &para_o_egui,
                    wgpu::FilterMode::Linear,
                    a.id,
                );
                a.id
            }
            None => {
                er.register_native_texture(&self.device, &para_o_egui, wgpu::FilterMode::Linear)
            }
        };
        self.alvo = Some(Alvo {
            _textura: textura,
            view,
            id,
            tamanho: [w, h],
        });
    }

    /// Desenha de novo no alvo do último quadro, sem passar pela janela.
    pub fn redesenhar(&mut self) -> Result<(), String> {
        let (Some(alvo), Some(cena)) = (&self.alvo, &self.cena) else {
            return Err("o mundo ainda não foi desenhado".into());
        };
        let [w, h] = alvo.tamanho;
        self.renderer
            .render(cena, &self.pose, &alvo.view, w, h)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Espera a placa terminar tudo o que foi enviado.
    pub fn esperar_placa(&self) -> Result<(), String> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Desenha a cena guardada (tamanho da janela em px) e devolve a textura para o egui. Com
    /// `coberto` (uma tela opaca cobre o mundo) devolve a textura como está.
    pub fn desenhar(
        &mut self,
        rs: &egui_wgpu::RenderState,
        tamanho: [u32; 2],
        coberto: bool,
    ) -> Option<egui::TextureId> {
        self.medidas.desenho_ms = 0.0;
        self.medidas.render = render::FrameStats::default();
        if tamanho[0] < 8 || tamanho[1] < 8 || self.cena.is_none() {
            return None;
        }
        if coberto && let Some(a) = &self.alvo {
            return Some(a.id);
        }
        let limite = self.device.limits().max_texture_dimension_2d;
        let [w, h] = tamanho.map(|x| ((x as f32 * self.escala).round() as u32).clamp(8, limite));
        self.garantir_alvo(rs, w, h);
        let t0 = Instant::now();
        let (alvo, cena) = (self.alvo.as_ref()?, self.cena.as_ref()?);
        let r = self.renderer.render(cena, &self.pose, &alvo.view, w, h);
        if let Err(e) = r {
            if !self.erro_avisado {
                tracing::error!("falha ao desenhar o quadro: {e}");
                self.erro_avisado = true;
            }
        } else {
            self.erro_avisado = false;
        }
        self.medidas.render = *self.renderer.last_stats();
        self.medidas.desenho_ms = t0.elapsed().as_secs_f64() * 1000.0;
        self.medidas.tamanho = [w, h];
        Some(alvo.id)
    }
}
