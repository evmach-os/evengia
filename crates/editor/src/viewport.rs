//! Viewport central: render do mundo a cada quadro (extração + `Renderer` sobre o dispositivo
//! da janela), câmera do editor (voo, órbita, 2D), seleção por clique com raio na simulação,
//! destaque de seleção, ícones das entidades sem partículas, gizmos de mover/girar/escalar
//! (aplicados como `Transformar` ao soltar), pincel de material (`PintarMaterial`), inspeção da
//! partícula sob o cursor e legenda das visualizações de depuração.
//!
//! Tudo sai do último par de passos publicado (`EngineHandle::quadro`), sem esperar a simulação: a
//! câmera, o raio do cursor e a extração usam o mesmo par e o mesmo `alpha`, então o mundo e as
//! câmeras que seguem entidades andam juntos entre um passo e outro.

use crate::app::{EditorApp, TexturaEgui};
use crate::camera_editor::{EntradaCamera, FonteVista, ModoVista, projetar, raio_da_tela};
use crate::comandos::Comando;
use crate::ecs::{
    Categoria, Cursor, Destaques, EstadoVisual, Ferramenta, FormaPincel, ModoFerramenta, Pincel,
};
use crate::gizmo::{self, Arrasto, Eixo, Geometria};
use egui::{Color32, Pos2, Sense, Stroke};
use glam::{Vec2, Vec3};
use render::{CameraPose, DebugView, ExtractOptions, extract_quadro};
use sim_core::{RayTarget, Transform};
use world::quadro::QuadroMundo;
use world::scene::EntityKind;
use world::{CameraMode, CameraOp, Region, SceneOp};

/// Entidades fora do `Sim` principal (adormecidas, congeladas) montadas por quadro no viewport.
const ENTIDADES_FORA_POR_QUADRO: usize = 12;

/// Até esta distância da câmera, os ícones mostram o nome, m.
const NOME_ATE_M: f32 = 35.0;
/// Quadros entre um aviso e outro do custo do desenho.
const QUADROS_DO_CUSTO: usize = 120;

/// Quais dos rótulos, do mais ao menos importante, aparecem: quem tocaria num já posto fica de fora.
fn sem_sobrepor(r: &[egui::Rect]) -> Vec<bool> {
    let mut postos: Vec<egui::Rect> = Vec::new();
    r.iter()
        .map(|r| {
            let cabe = postos.iter().all(|p| !p.expand(2.0).intersects(*r));
            if cabe {
                postos.push(*r);
            }
            cabe
        })
        .collect()
}

/// O que está sob o cursor.
#[derive(Clone, Debug, Default)]
struct CursorLido {
    ponto: Option<Vec3>,
    info: Option<InfoParticula>,
    dona: Option<String>,
    /// Colisor estático atingido: a dona dele só é procurada no clique.
    colisor: Option<usize>,
}

/// Partícula sob o cursor.
#[derive(Clone, Debug)]
pub struct InfoParticula {
    /// Índice no `Sim`.
    pub id: u32,
    /// Material.
    pub material: String,
    /// Temperatura, °C.
    pub temperatura: f32,
    /// Umidade, 0..1.
    pub umidade: f32,
    /// Dano, 0..1.
    pub dano: f32,
    /// Fase.
    pub fase: String,
    /// Raio, m.
    pub raio: f32,
    /// Posição.
    pub posicao: Vec3,
    /// Velocidade, m/s.
    pub velocidade: Vec3,
    /// Entidade dona.
    pub entidade: Option<String>,
}

/// Estado do viewport entre quadros.
pub struct EstadoViewport {
    /// Retângulo (pontos).
    pub rect: egui::Rect,
    /// Tamanho, px.
    pub tamanho_px: [u32; 2],
    /// Passo mostrado no último quadro: o som toca o mesmo.
    pub mostrado: Option<std::sync::Arc<world::quadro::QuadroMundo>>,
    /// Pose do último quadro.
    pub pose: Option<CameraPose>,
    /// Arrasto de gizmo.
    pub arrasto: Option<Arrasto>,
    /// Parte do gizmo sob o cursor.
    pub eixo_cursor: Option<Eixo>,
    /// Partícula sob o cursor.
    pub particula: Option<InfoParticula>,
    /// Render, ms.
    pub ms_render: f64,
    /// Extração, ms.
    pub ms_extracao: f64,
    /// Tempos de GPU recentes, para o governador da simulação.
    pub custos_gpu: Vec<f64>,
    /// O jogo parou com o cursor preso: soltar no próximo quadro.
    pub soltar_cursor: bool,
    /// Medidas da última extração (partículas, tempos por etapa).
    pub stats_extracao: render::ExtractStats,
    /// Medidas das malhas visuais da última extração.
    pub stats_malhas: render::MeshStats,
    /// Medidas do último quadro do renderizador (CPU de preparo, envio à GPU).
    pub stats_render: render::FrameStats,
    /// Ponto no centro do viewport (onde entram as entidades novas).
    pub foco: Vec3,
    /// Pintando (traço em andamento).
    pub pintando: bool,
    /// Pedido de pré-visualização de câmera (id) e a pose calculada.
    pub previa: Option<(String, CameraPose)>,
    /// `alpha` da interpolação visual do último quadro (1 = o passo atual; até 1,5 quando o passo atrasa).
    pub alpha: f32,
    /// Quadros desenhados com a simulação tocando / desses, os interpolados entre dois passos
    /// (resumo dos roteiros).
    pub quadros_tocando: u64,
    /// Ver [`EstadoViewport::quadros_tocando`].
    pub quadros_interpolados: u64,
}

impl Default for EstadoViewport {
    fn default() -> Self {
        Self {
            rect: egui::Rect::NOTHING,
            tamanho_px: [1280, 720],
            pose: None,
            arrasto: None,
            eixo_cursor: None,
            particula: None,
            ms_render: 0.0,
            ms_extracao: 0.0,
            custos_gpu: Vec::new(),
            soltar_cursor: false,
            stats_extracao: render::ExtractStats::default(),
            stats_malhas: render::MeshStats::default(),
            stats_render: render::FrameStats::default(),
            foco: Vec3::ZERO,
            pintando: false,
            previa: None,
            alpha: 1.0,
            mostrado: None,
            quadros_tocando: 0,
            quadros_interpolados: 0,
        }
    }
}

fn fase_nome(p: sim_core::Phase) -> String {
    format!("{p:?}").to_lowercase()
}

/// Entidade dona de uma partícula.
fn dona_da_particula(q: &QuadroMundo, i: u32) -> Option<String> {
    let corpo = q.particulas.corpo[i as usize];
    let lista = &q.entidades.lista;
    if corpo != sim_core::BodyId::NONE
        && let Some(e) = lista.iter().find(|e| e.corpo == corpo)
    {
        return Some(e.id.clone());
    }
    q.estados
        .iter()
        .position(|s| s.particulas.de(&q.indices).contains(&i))
        .map(|k| lista[k].id.clone())
}

/// Entidade viva dona de um colisor.
fn dona_do_colisor(w: &world::World<game::GameRules>, k: usize) -> Option<String> {
    let c = w.sim.colliders.get(k)?;
    w.entities
        .values()
        .find(|e| e.colisores.iter().any(|x| x == c))
        .map(|e| e.id.clone())
}

impl EditorApp {
    /// Garante a textura do viewport (ou da prévia) no tamanho pedido.
    fn garantir_textura(
        device: &wgpu::Device,
        rs: &egui_wgpu::RenderState,
        slot: &mut Option<TexturaEgui>,
        w: u32,
        h: u32,
        rotulo: &str,
    ) -> egui::TextureId {
        if let Some(t) = slot
            && t.tamanho == [w, h]
        {
            return t.id;
        }
        let textura = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(rotulo),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let view = textura.create_view(&wgpu::TextureViewDescriptor::default());
        // o egui trabalha com as cores já codificadas: lida como sRGB, a imagem sairia escura
        let para_o_egui = textura.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        let mut er = rs.renderer.write();
        let id = match slot {
            Some(t) => {
                er.update_egui_texture_from_wgpu_texture(
                    device,
                    &para_o_egui,
                    wgpu::FilterMode::Linear,
                    t.id,
                );
                t.id
            }
            None => er.register_native_texture(device, &para_o_egui, wgpu::FilterMode::Linear),
        };
        *slot = Some(TexturaEgui {
            _textura: textura,
            view,
            id,
            tamanho: [w, h],
        });
        id
    }

    /// Entrada de câmera do quadro.
    fn entrada_camera(&self, ui: &egui::Ui, r: &egui::Response) -> EntradaCamera {
        let mut e = EntradaCamera::default();
        let sobre = r.hovered() || r.dragged();
        let (secundario, meio, alt, shift, delta, rolagem) = ui.input(|i| {
            (
                i.pointer.secondary_down(),
                i.pointer.middle_down(),
                i.modifiers.alt,
                i.modifiers.shift,
                i.pointer.delta(),
                i.smooth_scroll_delta.y,
            )
        });
        let d = Vec2::new(delta.x, delta.y);
        let orto =
            self.camera.modo != ModoVista::Perspectiva && self.camera.fonte == FonteVista::Editor;
        if sobre && rolagem != 0.0 {
            e.rolagem = rolagem / 60.0;
        }
        if !sobre && !r.dragged() {
            return e;
        }
        if secundario && (r.dragged_by(egui::PointerButton::Secondary) || r.hovered()) {
            if orto {
                e.arrasto_px = d;
            } else {
                e.olhar = Vec2::new(d.x, -d.y) * 0.25;
                ui.input(|i| {
                    use egui::Key;
                    let k = |x: Key| if i.key_down(x) { 1.0 } else { 0.0 };
                    e.voo = Vec3::new(
                        k(Key::D) - k(Key::A),
                        k(Key::E) - k(Key::Q),
                        k(Key::W) - k(Key::S),
                    );
                    e.turbo = i.modifiers.shift;
                });
            }
        } else if meio && r.dragged_by(egui::PointerButton::Middle) {
            if shift || orto {
                e.arrasto_px = d;
            } else {
                e.orbita = d * 0.3;
            }
        } else if alt && r.dragged_by(egui::PointerButton::Primary) {
            if orto {
                e.arrasto_px = d;
            } else {
                e.orbita = d * 0.3;
            }
        }
        e
    }

    /// Transformação de autoria (ou da câmera) da entidade para o gizmo.
    pub(crate) fn transform_gizmo(&self, id: &str) -> Option<Transform> {
        let d = self.dados.as_ref()?;
        let e = d.cena.entity(id)?;
        match &e.kind {
            EntityKind::Camera(c) => match &c.mode {
                CameraMode::Free {
                    position,
                    yaw,
                    pitch,
                } => Some(Transform {
                    translation: *position,
                    rotation: render::camera::yaw_pitch_rotation(
                        yaw.to_radians(),
                        pitch.to_radians(),
                    ),
                    scale: Vec3::ONE,
                }),
                CameraMode::Fixed { position, rotation } => Some(Transform {
                    translation: *position,
                    rotation: *rotation,
                    scale: Vec3::ONE,
                }),
                CameraMode::FixedLookAt { position, .. } => Some(Transform {
                    translation: *position,
                    rotation: glam::Quat::IDENTITY,
                    scale: Vec3::ONE,
                }),
                _ => None,
            },
            _ => Some(e.transform),
        }
    }

    /// Operação que leva a entidade para a transformação dada (câmeras mudam a definição).
    pub(crate) fn op_transformar(&self, id: &str, t: Transform) -> Option<SceneOp> {
        let d = self.dados.as_ref()?;
        let e = d.cena.entity(id)?;
        Some(match &e.kind {
            EntityKind::Camera(c) => {
                let mut nova = c.clone();
                nova.mode = match &c.mode {
                    CameraMode::Free { .. } => {
                        let (yaw, pitch) =
                            crate::camera_editor::yaw_pitch_de(t.rotation * Vec3::NEG_Z);
                        CameraMode::Free {
                            position: t.translation,
                            yaw,
                            pitch,
                        }
                    }
                    CameraMode::Fixed { .. } => CameraMode::Fixed {
                        position: t.translation,
                        rotation: t.rotation,
                    },
                    CameraMode::FixedLookAt { target, .. } => CameraMode::FixedLookAt {
                        position: t.translation,
                        target: target.clone(),
                    },
                    outro => outro.clone(),
                };
                SceneOp::Camera(CameraOp::Atualizar { camera: nova })
            }
            _ => SceneOp::Transformar {
                id: id.to_string(),
                transform: t,
            },
        })
    }

    /// Aplica uma transformação nova (gizmo, inspetor, roteiro).
    pub(crate) fn aplicar_transform(&mut self, id: &str, t: Transform) -> Result<(), String> {
        let op = self
            .op_transformar(id, t)
            .ok_or_else(|| format!("'{id}' não está na cena autoral"))?;
        self.fila.push(Comando::Aplicar {
            ops: vec![op],
            selecionar: Vec::new(),
        });
        Ok(())
    }

    /// Enquadra a seleção (ou o mundo).
    pub(crate) fn focar_selecao(&mut self) {
        let ids = self.modelo.r::<crate::ecs::Selecao>().ids.clone();
        let mut pts = Vec::new();
        for id in &ids {
            if let Some(n) = self.modelo.no(id) {
                pts.push(n.posicao);
            }
        }
        let d = self.camera.duracao_transicao;
        let Some(s) = &self.sessao else {
            return;
        };
        if pts.is_empty() {
            let p = render::overview_pose_quadro(&s.handle.quadro().atual);
            self.camera
                .olhar_para(p.position, p.position + p.forward() * 12.0);
            return;
        }
        let c = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        let q = s.handle.quadro().atual;
        let raio = pts
            .iter()
            .copied()
            .chain(
                ids.last()
                    .map(|id| q.particulas_de(id))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|i| q.particulas.pos[i as usize]),
            )
            .map(|p| p.distance(c))
            .fold(0.0f32, f32::max);
        self.camera.enquadrar(c, raio.max(1.0), d);
    }

    /// Desenha e opera o viewport.
    pub(crate) fn viewport(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::from_rgb(18, 20, 24)))
            .show(ui, |ui| {
                self.faixa_do_menu(ui);
                self.viewport_dentro(ui)
            });
    }

    fn viewport_dentro(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.interact(rect, crate::jogar::id_viewport(), Sense::click_and_drag());
        ui.advance_cursor_after_rect(rect);
        if std::mem::take(&mut self.vp.soltar_cursor) {
            crate::jogar::prender(ui.ctx(), false);
        }
        self.vp.rect = rect;
        let ppp = ui.ctx().pixels_per_point();
        let w = ((rect.width() * ppp) as u32).max(16);
        let h = ((rect.height() * ppp) as u32).max(16);
        self.vp.tamanho_px = [w, h];
        let Some(sessao) = &self.sessao else {
            self.viewport_vazio(ui, rect);
            return;
        };
        let handle = sessao.handle.clone();
        let painter = ui.painter_at(rect);
        let tamanho = Vec2::new(rect.width(), rect.height());
        let aspecto = w as f32 / h as f32;
        let uv_cheio = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        if self.tarefa.is_some() {
            if let Some(t) = &self.textura {
                painter.image(t.id, rect, uv_cheio, Color32::from_gray(110));
            }
            let titulo = self
                .tarefa
                .as_ref()
                .map(|t| t.titulo.clone())
                .unwrap_or_default();
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("{titulo}..."),
                egui::FontId::proportional(18.0),
                Color32::WHITE,
            );
            return;
        }
        // o clique dá o teclado e o mouse ao jogo; com Ctrl, continua selecionando
        if self.jogar.partida.is_some()
            && resp.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.primary_pressed() && !i.modifiers.command)
        {
            self.jogar.pedir_foco = true;
        }
        let entrada_do_jogo = self.quadro_do_jogo(ui.ctx(), rect, (w, h));
        let jogando = self.jogo_com_foco(ui.ctx());
        let mouse = resp
            .hover_pos()
            .or_else(|| resp.interact_pointer_pos())
            .filter(|_| !jogando)
            .map(|p| Vec2::new(p.x - rect.min.x, p.y - rect.min.y));
        let voando = !jogando
            && ui.input(|i| i.pointer.secondary_down())
            && (resp.hovered() || resp.dragged());
        let alt = ui.input(|i| i.modifiers.alt);
        let ctrl = ui.input(|i| i.modifiers.command);
        let entrada = if jogando {
            entrada_do_jogo
        } else {
            self.entrada_camera(ui, &resp)
        };
        let visual = self.modelo.r::<EstadoVisual>().clone();
        let destaques = self.modelo.r::<Destaques>().clone();
        let ferramenta = self.modelo.r::<Ferramenta>().clone();
        // as molas da câmera andam pelo tempo entre quadros na tela, não pelo da CPU
        let dt = self.cadencia.na_tela(f64::from(self.dt)).min(0.25) as f32;
        let previa_id = self.ui.camera_previa.clone();
        let orto =
            self.camera.fonte == FonteVista::Editor && self.camera.modo != ModoVista::Perspectiva;
        let modo_vista = self.camera.modo;

        // Câmera, raio sob o cursor, foco e extração sobre o mesmo par de passos publicado.
        let t0 = std::time::Instant::now();
        handle.depurar_quadro(render::depuracao_para(visual.visualizacao));
        let par = handle.quadro_na_tela(&mut self.relogio, self.cadencia.monitor());
        let q = &*par.atual;
        let alpha = par.alpha();
        let pose = self.camera.atualizar(&par, alpha, &entrada, dt, tamanho.y);
        let nenhum = sim_core::BodyId::NONE;
        let mut cursor = CursorLido::default();
        if let Some(m) = mouse
            && !voando
            && m.x >= 0.0
            && m.y >= 0.0
            && m.x <= tamanho.x
            && m.y <= tamanho.y
        {
            let (o, d) = raio_da_tela(&pose, aspecto, m / tamanho);
            if let Some(hit) = q.raio(o, d, 5000.0, nenhum) {
                cursor.ponto = Some(hit.point);
                match hit.target {
                    RayTarget::Particle(i) => {
                        let k = i as usize;
                        let p = &q.particulas;
                        cursor.dona = dona_da_particula(q, i);
                        cursor.info = Some(InfoParticula {
                            id: i,
                            material: q.materiais.name(p.material[k]).to_string(),
                            temperatura: p.temperatura[k],
                            umidade: p.umidade[k],
                            dano: p.dano[k],
                            fase: fase_nome(p.fase[k]),
                            raio: p.raio[k],
                            posicao: p.pos[k],
                            velocidade: p.vel[k],
                            entidade: cursor.dona.clone(),
                        });
                    }
                    RayTarget::Collider(k) => cursor.colisor = Some(k),
                }
            } else if orto {
                cursor.ponto = plano_orto(o, d, modo_vista);
            }
        }
        let (o, d) = raio_da_tela(&pose, aspecto, Vec2::splat(0.5));
        let foco = match q.raio(o, d, 400.0, nenhum) {
            Some(hit) => hit.point,
            None if orto => plano_orto(o, d, modo_vista).unwrap_or(o + d * 12.0),
            None => o + d * 12.0,
        };
        let projeto = self.captura.projeto.lock().clone();
        let mut opts = ExtractOptions::default()
            .with_camera(&pose)
            .with_debug_view(visual.visualizacao)
            .with_alpha(alpha);
        opts.projeto = projeto.as_deref();
        opts.icones = visual.icones && !jogando;
        // em primeira pessoa, o jogador não vê o próprio modelo
        if self.jogar.partida.is_some() && self.camera.fonte == FonteVista::Ativa {
            opts.primeira_pessoa = render::entidade_em_primeira_pessoa(q);
            opts.some_perto = render::camera_em_terceira_pessoa(q);
        }
        opts.selected = destaques.selecionados.clone();
        opts.hovered = destaques.sob_cursor.clone();
        opts.reconstruct_liquids = visual.liquidos;
        // casas, árvores e rochas adormecidas (longe dos focos do LOD) aparecem montadas
        // da definição, algumas por quadro, das mais perto da câmera para as mais longe:
        // abrir um mapa grande não congela a janela montando tudo no primeiro quadro
        opts.outside_max_builds = ENTIDADES_FORA_POR_QUADRO;
        let cena = extract_quadro(&par, &opts, &mut self.cache);
        let previa = previa_id.as_ref().and_then(|id| {
            let p = crate::camera_editor::CameraEditor::pose_previa(
                &mut self.rig_previa,
                &par,
                alpha,
                id,
                dt,
            )?;
            let mut o2 = ExtractOptions::default().with_camera(&p).with_alpha(alpha);
            o2.projeto = projeto.as_deref();
            o2.reconstruct_liquids = false;
            let c = extract_quadro(&par, &o2, &mut self.cache_previa);
            Some((id.clone(), p, c))
        });
        self.vp.ms_extracao = t0.elapsed().as_secs_f64() * 1000.0;
        self.vp.stats_extracao = *self.cache.stats();
        self.vp.stats_malhas = self.cache.mesh_stats();
        self.vp.alpha = alpha;
        if alpha != 1.0 {
            self.vp.quadros_tocando += 1;
            if self.cache.stats().interpolated {
                self.vp.quadros_interpolados += 1;
            }
        }
        self.vp.pose = Some(pose);
        self.vp.mostrado = Some(par.atual.clone());
        self.vp.foco = foco;
        let CursorLido {
            ponto,
            info,
            dona,
            colisor,
        } = cursor;
        let raiz = dona
            .as_deref()
            .and_then(|d| self.dados.as_ref().and_then(|x| x.raiz_autoral(d)));
        {
            let mut c = self.modelo.m::<Cursor>();
            c.entidade = if alt {
                dona.clone()
            } else {
                raiz.clone().or(dona.clone())
            };
            c.particula = info.as_ref().map(|i| i.id);
            c.ponto = ponto;
        }
        self.vp.particula = info;

        // Render do mundo na textura do viewport.
        let t1 = std::time::Instant::now();
        let rs = self.render_state.clone();
        let id_textura =
            Self::garantir_textura(&self.device, &rs, &mut self.textura, w, h, "viewport");
        self.renderer.set_quality(visual.qualidade);
        self.renderer.set_debug_view(visual.visualizacao);
        self.renderer.set_visual_mode(visual.modo_visual);
        self.renderer_previa.set_visual_mode(visual.modo_visual);
        if let Some(t) = &self.textura
            && let Err(e) = self.renderer.render(&cena, &pose, &t.view, w, h)
        {
            tracing::error!("viewport: falha ao desenhar: {e}");
        }
        self.cache.recycle(cena);
        if let Some((id, p, c)) = previa {
            let tid = Self::garantir_textura(
                &self.device,
                &rs,
                &mut self.textura_previa,
                384,
                216,
                "prévia",
            );
            if let Some(t) = &self.textura_previa
                && let Err(e) = self.renderer_previa.render(&c, &p, &t.view, 384, 216)
            {
                tracing::warn!("prévia da câmera: {e}");
            }
            self.cache_previa.recycle(c);
            self.vp.previa = Some((id, p));
            let _ = tid;
        } else {
            self.vp.previa = None;
        }
        self.vp.ms_render = t1.elapsed().as_secs_f64() * 1000.0;
        self.vp.stats_render = *self.renderer.last_stats();
        self.vp.custos_gpu.extend(self.vp.stats_render.gpu_ms);
        if self.vp.custos_gpu.len() >= QUADROS_DO_CUSTO {
            // simulação na mesma placa: ela reserva o tempo do desenho (p95)
            let v = &mut self.vp.custos_gpu;
            v.sort_by(f64::total_cmp);
            let p95 = v[(v.len() * 95).div_ceil(100) - 1];
            v.clear();
            let dividida = sim_core::gpu::shared_enabled();
            handle.informar_quadro(if dividida { p95 } else { 0.0 });
        }
        painter.image(id_textura, rect, uv_cheio, Color32::WHITE);

        let vp = pose.view_projection(aspecto);
        let origem = rect.min;
        let tela = |p: Vec3| projetar(&vp, p, tamanho).map(|v| origem + egui::vec2(v.x, v.y));

        // Grade do chão (ou do plano XY no 2D).
        if visual.grade && !jogando && self.camera.fonte == FonteVista::Editor {
            desenhar_grade(&painter, &tela, modo_vista, pose.position);
        }

        // Ícones das entidades que não se veem sozinhas.
        let mut icones: Vec<(String, Pos2)> = Vec::new();
        let mut rotulos = Vec::new();
        if visual.icones && !jogando {
            for (no, sel) in self.modelo.nos() {
                if no.categoria == Categoria::Entidade && no.particulas > 0 {
                    continue;
                }
                if !no.autoral && no.particulas > 0 {
                    continue;
                }
                let Some(p) = tela(no.posicao) else {
                    continue;
                };
                if !rect.expand(-2.0).contains(p) {
                    continue;
                }
                // modelos e sprites se clicam direto
                if !sel && matches!(no.tipo.as_str(), "modelo" | "sprite") {
                    continue;
                }
                let cor = if sel {
                    Color32::from_rgb(255, 150, 40)
                } else {
                    cor_categoria(no.categoria)
                };
                // marcadores, luzes, câmeras e emissores já têm ícone no render
                let do_render =
                    matches!(no.tipo.as_str(), "marcador" | "luz" | "camera" | "emissor");
                if !do_render {
                    painter.circle_filled(p, 7.0, Color32::from_black_alpha(160));
                    painter.text(
                        p,
                        egui::Align2::CENTER_CENTER,
                        sigla_categoria(no.categoria),
                        egui::FontId::monospace(10.0),
                        cor,
                    );
                }
                if sel || !do_render {
                    painter.circle_stroke(p, 7.0, Stroke::new(2.0, cor));
                }
                // de longe, os nomes se amontoam e não se leem
                let longe = no.posicao.distance(pose.position);
                if sel || longe < NOME_ATE_M {
                    let texto = painter.layout_no_wrap(
                        no.nome.clone(),
                        egui::FontId::proportional(11.0),
                        cor.gamma_multiply(0.9),
                    );
                    let r = egui::Align2::LEFT_BOTTOM
                        .anchor_size(p + egui::vec2(10.0, -10.0), texto.size());
                    // a seleção, depois o que está perto do cursor e, sem ele, da câmera
                    let ordem = match mouse {
                        _ if sel => -1.0,
                        Some(m) => (p - origem - egui::vec2(m.x, m.y)).length(),
                        None => longe,
                    };
                    rotulos.push((ordem, r, texto));
                }
                icones.push((no.id.clone(), p));
            }
        }
        rotulos.sort_by(|a, b| a.0.total_cmp(&b.0));
        let retangulos: Vec<egui::Rect> = rotulos.iter().map(|r| r.1).collect();
        for ((_, r, texto), cabe) in rotulos.into_iter().zip(sem_sobrepor(&retangulos)) {
            if cabe {
                painter.galley(r.min, texto, Color32::PLACEHOLDER);
            }
        }

        // Gizmo da seleção principal.
        let geo = Geometria { vp, tamanho, pose };
        let principal = self.modelo.selecao_principal();
        let com_gizmo = matches!(
            ferramenta.modo,
            ModoFerramenta::Mover | ModoFerramenta::Girar | ModoFerramenta::Escalar
        );
        let t_gizmo = principal
            .as_deref()
            .filter(|_| com_gizmo && !jogando)
            .and_then(|id| self.transform_gizmo(id).map(|t| (id.to_string(), t)));
        if let Some((id, t)) = &t_gizmo {
            if self.vp.arrasto.is_none() {
                self.vp.eixo_cursor = match mouse {
                    Some(m) if !voando && !alt => {
                        gizmo::testar(&geo, t, ferramenta.modo, ferramenta.local, m)
                    }
                    _ => None,
                };
            }
            if resp.drag_started_by(egui::PointerButton::Primary)
                && !alt
                && let Some(eixo) = self.vp.eixo_cursor
            {
                let inicio = ui
                    .input(|i| i.pointer.press_origin())
                    .map(|p| Vec2::new(p.x - rect.min.x, p.y - rect.min.y))
                    .or(mouse)
                    .unwrap_or_default();
                self.vp.arrasto = Some(Arrasto {
                    id: id.clone(),
                    modo: ferramenta.modo,
                    eixo,
                    inicial: *t,
                    atual: *t,
                    mouse_inicio: inicio,
                });
            }
        } else {
            self.vp.eixo_cursor = None;
        }
        if let Some(a) = &mut self.vp.arrasto
            && let Some(m) = mouse
            && resp.dragged_by(egui::PointerButton::Primary)
        {
            a.atual = gizmo::arrastar(
                &geo,
                a,
                ferramenta.local,
                ferramenta.passo_mover,
                ferramenta.passo_girar,
                m,
            );
        }
        if self.vp.arrasto.is_some()
            && !resp.dragged_by(egui::PointerButton::Primary)
            && let Some(a) = self.vp.arrasto.take()
            && a.atual != a.inicial
            && let Err(e) = self.aplicar_transform(&a.id, a.atual)
        {
            self.avisar_erro(e);
        }
        if let Some((_, t)) = &t_gizmo {
            let mostrar = self.vp.arrasto.as_ref().map_or(*t, |a| a.atual);
            let destaque = self
                .vp
                .arrasto
                .as_ref()
                .map(|a| a.eixo)
                .or(self.vp.eixo_cursor);
            if let Some(a) = &self.vp.arrasto {
                if let (Some(p0), Some(p1)) =
                    (tela(a.inicial.translation), tela(a.atual.translation))
                {
                    painter
                        .line_segment([p0, p1], Stroke::new(1.0, Color32::from_white_alpha(120)));
                    painter.circle_stroke(
                        p0,
                        4.0,
                        Stroke::new(1.0, Color32::from_white_alpha(120)),
                    );
                }
                if let Some(p) = tela(a.atual.translation) {
                    painter.text(
                        p + egui::vec2(14.0, 14.0),
                        egui::Align2::LEFT_TOP,
                        gizmo::descricao(a),
                        egui::FontId::monospace(12.0),
                        Color32::WHITE,
                    );
                }
            }
            gizmo::desenhar(
                &painter,
                origem,
                &geo,
                &mostrar,
                ferramenta.modo,
                ferramenta.local,
                destaque,
            );
        }

        // Pincel de material.
        if ferramenta.modo == ModoFerramenta::Pincel && !voando && !alt && !jogando {
            let pincel = self.modelo.r::<Pincel>().clone();
            let plano_xy = self.dados.as_ref().is_some_and(|d| d.dim == "2d")
                || modo_vista == ModoVista::OrtoLateral && orto;
            if let Some(c) = ponto {
                let pts: Vec<Pos2> = contorno_pincel(c, pincel.raio, plano_xy)
                    .into_iter()
                    .filter_map(&tela)
                    .collect();
                painter.add(egui::Shape::line(
                    pts,
                    Stroke::new(2.0, Color32::from_rgb(255, 120, 220)),
                ));
                if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()) {
                    let mut p = self.modelo.m::<Pincel>();
                    let longe = p.traco.last().is_none_or(|u| u.distance(c) > p.raio * 0.7);
                    if longe {
                        p.traco.push(c);
                    }
                    self.vp.pintando = true;
                }
            }
            for c in &self.modelo.r::<Pincel>().traco {
                if let Some(p) = tela(*c) {
                    painter.circle_stroke(
                        p,
                        5.0,
                        Stroke::new(1.5, Color32::from_rgb(255, 120, 220)),
                    );
                }
            }
        }
        if self.vp.pintando && !ui.input(|i| i.pointer.primary_down()) {
            self.vp.pintando = false;
            let traco = std::mem::take(&mut self.modelo.m::<Pincel>().traco);
            if !traco.is_empty() {
                let p = self.modelo.r::<Pincel>().clone();
                let ops: Vec<SceneOp> = traco.iter().map(|c| op_pintura(&p, *c)).collect();
                let n = ops.len();
                self.fila.push(Comando::Aplicar {
                    ops: vec![SceneOp::Lote {
                        ops,
                        descricao: Some(format!("pintar {} ({n} carimbos)", p.material)),
                    }],
                    selecionar: Vec::new(),
                });
            }
        }

        // Clique: seleção (ícone, depois o raio na simulação).
        if resp.clicked_by(egui::PointerButton::Primary)
            && !jogando
            && ferramenta.modo != ModoFerramenta::Pincel
            && (alt || self.vp.eixo_cursor.is_none())
        {
            let clique = resp.interact_pointer_pos();
            let por_icone = clique.and_then(|c| {
                icones
                    .iter()
                    .map(|(id, p)| (id, p.distance(c)))
                    .filter(|(_, d)| *d < 12.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, _)| id.clone())
            });
            let da_raiz = |id: String| {
                let raiz = self.dados.as_ref().and_then(|x| x.raiz_autoral(&id));
                raiz.filter(|_| !alt).unwrap_or(id)
            };
            let alvo = por_icone.or_else(|| {
                let c = clique?;
                let uv = Vec2::new(
                    (c.x - rect.min.x) / rect.width().max(1.0),
                    (c.y - rect.min.y) / rect.height().max(1.0),
                );
                let (o, d) = raio_da_tela(&pose, aspecto, uv);
                // corpo rígido, terreno ou partícula; o quadro não diz de quem é um colisor
                let fisico = handle.with_mut(|e| {
                    let a = e.raio(o, d, 5000.0, &[]).ok().flatten()?;
                    let dona = if a.entidade.is_empty() {
                        colisor.and_then(|k| dona_do_colisor(e.world(), k))
                    } else {
                        Some(a.entidade)
                    };
                    Some((a.distancia, dona))
                });
                let solto = crate::selecao::sem_fisica(q, o, d, pose.rotation);
                match (fisico, solto) {
                    (Some((f, dona)), Some((s, id))) => {
                        if s < f {
                            Some(id)
                        } else {
                            dona
                        }
                    }
                    (Some((_, dona)), None) => dona,
                    (None, solto) => solto.map(|(_, id)| id),
                }
                .map(da_raiz)
            });
            tracing::debug!("clique no viewport em {clique:?}: {alvo:?}");
            match alvo {
                Some(id) if ctrl => self.modelo.alternar_selecao(&id),
                Some(id) => self.modelo.selecionar(vec![id]),
                None if !ctrl => self.modelo.selecionar(Vec::new()),
                None => {}
            }
        }
        if resp.double_clicked_by(egui::PointerButton::Primary) && !jogando {
            self.focar_selecao();
        }

        // Informação da partícula sob o cursor.
        if let (Some(i), Some(m)) = (&self.vp.particula, mouse)
            && self.vp.arrasto.is_none()
            && !voando
        {
            let texto = format!(
                "{} · {:.1} °C · umidade {:.2} · dano {:.2} · {}{}",
                i.material,
                i.temperatura,
                i.umidade,
                i.dano,
                i.fase,
                i.entidade
                    .as_ref()
                    .map(|e| format!(" · {e}"))
                    .unwrap_or_default()
            );
            let p = origem + egui::vec2(m.x + 16.0, m.y + 18.0);
            let galley =
                painter.layout_no_wrap(texto, egui::FontId::proportional(12.0), Color32::WHITE);
            let caixa = egui::Rect::from_min_size(p, galley.size()).expand(4.0);
            painter.rect_filled(caixa, 3.0, Color32::from_black_alpha(180));
            let cor = if i.material == "desconhecido" {
                Color32::from_rgb(255, 80, 220)
            } else {
                Color32::WHITE
            };
            painter.galley(p, galley, cor);
        }

        self.desenhar_jogo(&painter, ui.ctx(), rect, (w, h));
        if !jogando {
            self.sobreposicoes(&painter, rect, &visual);
        }
        if voando {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        } else if self.vp.eixo_cursor.is_some() || self.vp.arrasto.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if entrada.ativa() || voando {
            ui.ctx().request_repaint();
        }
    }

    /// Textos e legenda por cima do viewport.
    fn sobreposicoes(&self, painter: &egui::Painter, rect: egui::Rect, visual: &EstadoVisual) {
        let mut linhas = vec![format!(
            "{} · {}",
            self.camera.fonte.nome(),
            if self.camera.fonte == FonteVista::Editor {
                self.camera.modo.nome()
            } else {
                "câmera da cena"
            }
        )];
        if visual.visualizacao != DebugView::Nenhuma {
            linhas.push(format!("visualização: {}", visual.visualizacao.nome()));
        }
        if let Some(d) = &self.dados {
            if d.tocando {
                linhas.push(format!("tocando ×{:.2}", d.velocidade));
            }
            if d.gravando {
                linhas.push("gravando replay".into());
            }
        }
        if let Some(r) = &self.replay {
            linhas.push(format!(
                "replay {} (passos {}..{})",
                r.caminho.file_name().unwrap_or_default().to_string_lossy(),
                r.passo_inicial,
                r.passo_final()
            ));
        }
        // no editor a cena não é coberta: só se avisa que ainda chega coisa
        let p = self.cache.pendencias().juntar(self.renderer.pendencias());
        if !p.pronto() && p.o_que != render::OQueFalta::Imagem {
            linhas.push(format!(
                "montando a imagem: {} de {}",
                p.total - p.faltam,
                p.total
            ));
        }
        let mut y = rect.min.y + 8.0;
        for l in linhas {
            painter.text(
                egui::pos2(rect.min.x + 10.0, y),
                egui::Align2::LEFT_TOP,
                l,
                egui::FontId::proportional(13.0),
                Color32::from_white_alpha(220),
            );
            y += 17.0;
        }
        // Legenda dos mapas de calor.
        let (titulo, faixa, mapa) = match visual.visualizacao {
            DebugView::Temperatura => ("temperatura, °C", (-10.0, 110.0), render::ColorMap::Turbo),
            DebugView::Umidade => ("umidade", (0.0, 1.0), render::ColorMap::Azul),
            DebugView::Tensao => ("deformação relativa", (0.0, 0.1), render::ColorMap::Turbo),
            _ => return,
        };
        let larg = 180.0;
        let x0 = rect.max.x - larg - 16.0;
        let y0 = rect.min.y + 12.0;
        painter.rect_filled(
            egui::Rect::from_min_size(
                egui::pos2(x0 - 6.0, y0 - 4.0),
                egui::vec2(larg + 12.0, 44.0),
            ),
            4.0,
            Color32::from_black_alpha(160),
        );
        let n = 48;
        for i in 0..n {
            let t = i as f32 / (n - 1) as f32;
            let c = mapa.sample_srgb(t);
            let cor = Color32::from_rgb(
                (c[0] * 255.0) as u8,
                (c[1] * 255.0) as u8,
                (c[2] * 255.0) as u8,
            );
            let xa = x0 + larg * i as f32 / n as f32;
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(xa, y0 + 16.0),
                    egui::vec2(larg / n as f32 + 0.5, 10.0),
                ),
                0.0,
                cor,
            );
        }
        painter.text(
            egui::pos2(x0, y0),
            egui::Align2::LEFT_TOP,
            titulo,
            egui::FontId::proportional(11.0),
            Color32::WHITE,
        );
        painter.text(
            egui::pos2(x0, y0 + 28.0),
            egui::Align2::LEFT_TOP,
            format!("{}", faixa.0),
            egui::FontId::proportional(10.0),
            Color32::WHITE,
        );
        painter.text(
            egui::pos2(x0 + larg, y0 + 28.0),
            egui::Align2::RIGHT_TOP,
            format!("{}", faixa.1),
            egui::FontId::proportional(10.0),
            Color32::WHITE,
        );
    }

    fn viewport_vazio(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let mut filho = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink(40.0))
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        filho.add_space(rect.height() * 0.25);
        filho.heading("Evengia — editor");
        if self.tarefa.is_some() {
            filho.spinner();
            filho.label(
                self.tarefa
                    .as_ref()
                    .map(|t| t.titulo.clone())
                    .unwrap_or_default(),
            );
            return;
        }
        filho.label("Abra ou crie um projeto para começar.");
        filho.add_space(8.0);
        if filho.button("Novo projeto...").clicked() {
            self.dialogo_novo();
        }
        if filho.button("Abrir projeto...").clicked() {
            self.dialogo_abrir();
        }
        let recentes = self.prefs.recentes.clone();
        if !recentes.is_empty() {
            filho.add_space(8.0);
            filho.label("Recentes:");
            for p in recentes {
                if filho.link(p.display().to_string()).clicked() {
                    self.fila.push(Comando::AbrirProjeto {
                        pasta: p,
                        cena: None,
                    });
                }
            }
        }
    }
}

/// Cor de um ícone por categoria.
pub fn cor_categoria(c: Categoria) -> Color32 {
    match c {
        Categoria::Entidade => Color32::from_rgb(200, 200, 200),
        Categoria::Camera => Color32::from_rgb(120, 190, 255),
        Categoria::Fonte => Color32::from_rgb(110, 220, 230),
        Categoria::Marcador => Color32::from_rgb(250, 210, 90),
        Categoria::Luz => Color32::from_rgb(255, 240, 150),
        Categoria::Pintura => Color32::from_rgb(230, 140, 220),
    }
}

/// Texto curto do ícone.
pub fn sigla_categoria(c: Categoria) -> &'static str {
    match c {
        Categoria::Entidade => "E",
        Categoria::Camera => "C",
        Categoria::Fonte => "F",
        Categoria::Marcador => "M",
        Categoria::Luz => "L",
        Categoria::Pintura => "P",
    }
}

/// Pontos do contorno do pincel (círculo no plano do chão ou da tela 2D).
pub fn contorno_pincel(centro: Vec3, raio: f32, plano_xy: bool) -> Vec<Vec3> {
    (0..=40)
        .map(|i| {
            let a = i as f32 / 40.0 * std::f32::consts::TAU;
            if plano_xy {
                centro + Vec3::new(a.cos() * raio, a.sin() * raio, 0.0)
            } else {
                centro + Vec3::new(a.cos() * raio, 0.0, a.sin() * raio)
            }
        })
        .collect()
}

/// Operação de pintura de um carimbo do pincel.
pub fn op_pintura(p: &Pincel, centro: Vec3) -> SceneOp {
    let regiao = match p.forma {
        FormaPincel::Esfera => Region::Esfera {
            centro: Vec3::ZERO,
            raio: p.raio,
        },
        FormaPincel::Caixa => Region::Caixa {
            min: Vec3::splat(-p.raio),
            max: Vec3::splat(p.raio),
        },
    };
    SceneOp::PintarMaterial {
        id: None,
        regiao,
        material: p.material.clone(),
        apenas: (!p.apenas.trim().is_empty()).then(|| p.apenas.trim().to_string()),
        transform: Transform {
            translation: centro,
            ..Transform::default()
        },
    }
}

/// Interseção do raio com o plano das vistas 2D (z = 0 na lateral, y = 0 na superior).
fn plano_orto(o: Vec3, d: Vec3, modo: ModoVista) -> Option<Vec3> {
    let n = match modo {
        ModoVista::OrtoSuperior => Vec3::Y,
        _ => Vec3::Z,
    };
    let den = d.dot(n);
    if den.abs() < 1e-6 {
        return None;
    }
    let t = -o.dot(n) / den;
    (t > 0.0).then(|| o + d * t)
}

/// Grade de referência (1 m, com linhas de 10 m mais fortes).
fn desenhar_grade(
    painter: &egui::Painter,
    tela: &dyn Fn(Vec3) -> Option<Pos2>,
    modo: ModoVista,
    camera: Vec3,
) {
    let (cx, cz) = match modo {
        ModoVista::OrtoLateral => (camera.x.round(), camera.y.round()),
        _ => (camera.x.round(), camera.z.round()),
    };
    let alcance = 30i32;
    let ponto = |a: f32, b: f32| match modo {
        ModoVista::OrtoLateral => Vec3::new(a, b, 0.0),
        _ => Vec3::new(a, 0.0, b),
    };
    let a = alcance as f32;
    for k in -alcance..=alcance {
        let x = cx + k as f32;
        let z = cz + k as f32;
        for (p0, p1, forte) in [
            (ponto(x, cz - a), ponto(x, cz + a), (x as i32) % 10 == 0),
            (ponto(cx - a, z), ponto(cx + a, z), (z as i32) % 10 == 0),
        ] {
            let cor = if forte {
                Color32::from_white_alpha(38)
            } else {
                Color32::from_white_alpha(16)
            };
            // Segmentos curtos para a perspectiva não perder linhas que passam atrás da câmera.
            let passos = 12;
            for i in 0..passos {
                let t0 = i as f32 / passos as f32;
                let t1 = (i + 1) as f32 / passos as f32;
                if let (Some(a), Some(b)) = (tela(p0.lerp(p1, t0)), tela(p0.lerp(p1, t1))) {
                    painter.line_segment([a, b], Stroke::new(1.0, cor));
                }
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn rotulos_que_se_tocam_dao_lugar_ao_primeiro() {
        let r =
            |x: f32, y: f32| egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(60.0, 12.0));
        // o segundo toca o primeiro; o terceiro só tocaria o segundo, que não aparece
        let v = [r(0.0, 0.0), r(50.0, 5.0), r(100.0, 10.0)];
        assert_eq!(sem_sobrepor(&v), [true, false, true]);
    }
}
