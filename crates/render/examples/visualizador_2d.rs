//! Fase 0: visualizador mínimo de partículas 2D. Janela eframe/egui com o viewport wgpu do
//! `render` mostrando uma simulação 2D do `sim-core` rodando ao vivo: areia, pedras e água
//! caindo numa caixa com pinos (tabuleiro de Galton) e blocos moles presos por restrições.
//!
//! Controles: play/pausa, passo, reiniciar, visualização de depuração e preset de qualidade.
//!
//! `cargo run -p render --example visualizador_2d --release [-- --frames N]`
//! Com `--frames N` a janela fecha sozinha depois de N quadros (validação automática).

use eframe::egui;
use glam::Vec3;
use render::{
    CameraPose, ColorMap, DebugView, Dim, LineSegment, ParticleKind, Projection, QualityPreset,
    RenderParticle, RenderScene, Renderer, ScalarOverlay,
};
use sim_core::{
    Collider, DistanceConstraint, MaterialId, MaterialParams, ParticleDesc, Phase, Sim, SimConfig,
    StaticCollider,
};
use std::sync::Arc;
use std::time::Instant;

const LARGURA_CAIXA: f32 = 12.0;
const ALTURA_CAIXA: f32 = 9.0;
const MAX_PARTICULAS: usize = 3200;
const RAIO: f32 = 0.06;

struct Materiais {
    areia: MaterialId,
    pedra: MaterialId,
    agua: MaterialId,
    gelatina: MaterialId,
}

/// Monta a simulação 2D: caixa, pinos e dois blocos moles.
fn nova_simulacao() -> (Sim, Materiais, Vec<(Vec3, f32)>) {
    let mut sim = Sim::new(SimConfig {
        dim: Dim::D2,
        seed: 42,
        ..SimConfig::default()
    });
    let areia = sim.materials.push(MaterialParams {
        density: 1600.0,
        friction: 0.6,
        granular: true,
        ..MaterialParams::default()
    });
    let pedra = sim.materials.push(MaterialParams {
        density: 2600.0,
        friction: 0.7,
        stiffness: 1.0,
        ..MaterialParams::default()
    });
    let agua = sim.materials.push(MaterialParams {
        density: 1000.0,
        friction: 0.05,
        viscosity: 0.1,
        default_phase: Phase::Liquid,
        ..MaterialParams::default()
    });
    let gelatina = sim.materials.push(MaterialParams {
        density: 900.0,
        friction: 0.5,
        stiffness: 0.3,
        ..MaterialParams::default()
    });
    // paredes da caixa
    for (normal, offset) in [
        (Vec3::Y, 0.0),
        (Vec3::X, 0.0),
        (Vec3::NEG_X, -LARGURA_CAIXA),
    ] {
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane { normal, offset },
            material: pedra,
        });
    }
    // pinos em triângulo
    let mut pinos = Vec::new();
    for linha in 0..5 {
        let y = 6.6 - linha as f32 * 0.75;
        let n = 9 + (linha % 2);
        let desloc = if linha % 2 == 0 { 0.95 } else { 0.45 };
        for k in 0..n {
            let x = desloc + k as f32 * 1.15;
            if x > LARGURA_CAIXA - 0.3 {
                continue;
            }
            let c = Vec3::new(x, y, 0.0);
            sim.colliders.push(StaticCollider {
                shape: Collider::Sphere {
                    center: c,
                    radius: 0.16,
                },
                material: pedra,
            });
            pinos.push((c, 0.16));
        }
    }
    // blocos moles (restrições de distância entre vizinhos e diagonais)
    for (bx, by) in [(2.0f32, 7.6f32), (8.5, 8.0)] {
        let n = 7;
        let passo = RAIO * 2.2;
        let base = sim.particles.len() as u32;
        for j in 0..n {
            for i in 0..n {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(bx + i as f32 * passo, by + j as f32 * passo, 0.0),
                    radius: RAIO,
                    material: gelatina,
                    ..ParticleDesc::default()
                });
            }
        }
        let id = |i: u32, j: u32| base + j * n + i;
        for j in 0..n {
            for i in 0..n {
                let mut liga = |a: u32, b: u32| {
                    let pa = sim.particles.pos[a as usize];
                    let pb = sim.particles.pos[b as usize];
                    sim.add_distance(DistanceConstraint::new(a, b, pa.distance(pb), 2e-6));
                };
                if i + 1 < n {
                    liga(id(i, j), id(i + 1, j));
                }
                if j + 1 < n {
                    liga(id(i, j), id(i, j + 1));
                }
                if i + 1 < n && j + 1 < n {
                    liga(id(i, j), id(i + 1, j + 1));
                    liga(id(i + 1, j), id(i, j + 1));
                }
            }
        }
    }
    (
        sim,
        Materiais {
            areia,
            pedra,
            agua,
            gelatina,
        },
        pinos,
    )
}

struct App {
    sim: Sim,
    mats: Materiais,
    pinos: Vec<(Vec3, f32)>,
    renderer: Renderer,
    device: Arc<wgpu::Device>,
    textura: Option<(wgpu::Texture, wgpu::TextureView, egui::TextureId, [u32; 2])>,
    rodando: bool,
    passo_unico: bool,
    quadros: u64,
    max_quadros: Option<u64>,
    sorteio: u64,
    ms_sim: f64,
    ms_render: f64,
    debug: DebugView,
    qualidade: QualityPreset,
}

impl App {
    fn sorteio(&mut self) -> f32 {
        self.sorteio ^= self.sorteio << 13;
        self.sorteio ^= self.sorteio >> 7;
        self.sorteio ^= self.sorteio << 17;
        (self.sorteio >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Fonte no topo da caixa: alterna areia, pedra e água.
    fn alimentar(&mut self) {
        if self.sim.particles.alive_count() >= MAX_PARTICULAS {
            return;
        }
        for _ in 0..4 {
            let x = 4.5 + self.sorteio() * 3.0;
            let y = ALTURA_CAIXA - 0.4 + self.sorteio() * 0.2;
            let fase = (self.sim.step_index / 90) % 3;
            let (material, phase) = match fase {
                0 => (self.mats.areia, Phase::Solid),
                1 => (self.mats.agua, Phase::Liquid),
                _ => (self.mats.pedra, Phase::Solid),
            };
            let vx = (self.sorteio() - 0.5) * 0.6;
            self.sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(x, y, 0.0),
                vel: Vec3::new(vx, -1.0, 0.0),
                radius: RAIO,
                material,
                phase,
                ..ParticleDesc::default()
            });
        }
    }

    fn cena(&self) -> RenderScene {
        let mut cena = RenderScene::new(Dim::D2);
        cena.environment.sky_color = Some([0.05, 0.09, 0.16]);
        let p = &self.sim.particles;
        let mut temperatura = Vec::new();
        let mut tensao_p = Vec::new();
        let mut tensao_max = vec![0f32; p.len()];
        let mut linhas_tensao = Vec::new();
        for c in &self.sim.constraints.distance {
            if c.broken || !p.is_alive(c.a) || !p.is_alive(c.b) {
                continue;
            }
            let (a, b) = (p.pos[c.a as usize], p.pos[c.b as usize]);
            let s = (a.distance(b) - c.rest).abs() / c.rest.max(1e-6);
            tensao_max[c.a as usize] = tensao_max[c.a as usize].max(s);
            tensao_max[c.b as usize] = tensao_max[c.b as usize].max(s);
            linhas_tensao.push(render::ConstraintLine { a, b, tension: s });
        }
        for i in p.alive() {
            let k = i as usize;
            let m = p.material[k];
            let (cor, kind) = if m == self.mats.areia {
                ([0.62, 0.42, 0.16, 1.0], ParticleKind::Granular)
            } else if m == self.mats.agua {
                ([0.05, 0.25, 0.75, 1.0], ParticleKind::Liquido)
            } else if m == self.mats.gelatina {
                ([0.75, 0.08, 0.25, 1.0], ParticleKind::Solido)
            } else if m == self.mats.pedra {
                ([0.3, 0.3, 0.32, 1.0], ParticleKind::Solido)
            } else {
                ([1.0, 0.0, 1.0, 1.0], ParticleKind::Solido)
            };
            let mut rp = RenderParticle::new(p.pos[k], p.radius[k], cor, kind);
            rp.state.wet = p.moisture[k];
            cena.particles.push(rp);
            temperatura.push(p.temperature[k]);
            tensao_p.push(tensao_max[k]);
        }
        cena.overlays.temperature = Some(ScalarOverlay::new(
            temperatura,
            (0.0, 60.0),
            ColorMap::Inferno,
        ));
        cena.overlays.stress = Some(ScalarOverlay::new(tensao_p, (0.0, 0.15), ColorMap::Turbo));
        cena.overlays.constraints = linhas_tensao;
        cena.overlays.tension_range = (0.0, 0.15);
        // caixa e pinos como linhas
        let borda = [0.8, 0.85, 0.9, 1.0];
        let (w, h) = (LARGURA_CAIXA, ALTURA_CAIXA);
        for (a, b) in [
            (Vec3::new(0.0, h, 0.0), Vec3::new(0.0, 0.0, 0.0)),
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(w, 0.0, 0.0)),
            (Vec3::new(w, 0.0, 0.0), Vec3::new(w, h, 0.0)),
        ] {
            cena.overlays.lines.push(LineSegment {
                a,
                b,
                color: borda,
                width_px: 3.0,
            });
        }
        for (c, r) in &self.pinos {
            let n = 16;
            for k in 0..n {
                let a0 = k as f32 / n as f32 * std::f32::consts::TAU;
                let a1 = (k + 1) as f32 / n as f32 * std::f32::consts::TAU;
                cena.overlays.lines.push(LineSegment::new(
                    *c + Vec3::new(a0.cos(), a0.sin(), 0.0) * *r,
                    *c + Vec3::new(a1.cos(), a1.sin(), 0.0) * *r,
                    borda,
                ));
            }
        }
        cena
    }

    fn camera(&self, aspect: f32) -> CameraPose {
        let meia_altura = (ALTURA_CAIXA * 0.5 + 0.4).max((LARGURA_CAIXA * 0.5 + 0.4) / aspect);
        CameraPose {
            position: Vec3::new(LARGURA_CAIXA * 0.5, ALTURA_CAIXA * 0.5, 20.0),
            rotation: glam::Quat::IDENTITY,
            projection: Projection::Ortografica {
                meia_altura,
                near: 0.1,
                far: 100.0,
            },
        }
    }

    fn garantir_textura(&mut self, rs: &egui_wgpu::RenderState, w: u32, h: u32) -> egui::TextureId {
        if let Some((_, _, id, tam)) = &self.textura
            && *tam == [w, h]
        {
            return *id;
        }
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("visualizador 2d"),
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
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        // o egui trabalha com as cores já codificadas: lida como sRGB, a imagem sairia escura
        let para_o_egui = tex.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8Unorm),
            ..Default::default()
        });
        let mut er = rs.renderer.write();
        let id = match &self.textura {
            Some((_, _, id, _)) => {
                er.update_egui_texture_from_wgpu_texture(
                    &self.device,
                    &para_o_egui,
                    wgpu::FilterMode::Linear,
                    *id,
                );
                *id
            }
            None => {
                er.register_native_texture(&self.device, &para_o_egui, wgpu::FilterMode::Linear)
            }
        };
        self.textura = Some((tex, view, id, [w, h]));
        id
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("controles").show(ui, |ui| {
            ui.horizontal(|ui| {
                let rotulo = if self.rodando { "⏸ Pausa" } else { "▶ Play" };
                if ui.button(rotulo).clicked() {
                    self.rodando = !self.rodando;
                }
                if ui.button("⏭ Passo").clicked() {
                    self.passo_unico = true;
                }
                if ui.button("⟲ Reiniciar").clicked() {
                    let (sim, mats, pinos) = nova_simulacao();
                    self.sim = sim;
                    self.mats = mats;
                    self.pinos = pinos;
                }
                ui.separator();
                egui::ComboBox::from_label("Depuração")
                    .selected_text(self.debug.nome())
                    .show_ui(ui, |ui| {
                        for v in [DebugView::Nenhuma, DebugView::Temperatura, DebugView::Tensao] {
                            ui.selectable_value(&mut self.debug, v, v.nome());
                        }
                    });
                egui::ComboBox::from_label("Qualidade")
                    .selected_text(self.qualidade.nome())
                    .show_ui(ui, |ui| {
                        for q in QualityPreset::ALL {
                            ui.selectable_value(&mut self.qualidade, q, q.nome());
                        }
                    });
                ui.separator();
                ui.label(format!(
                    "partículas {} | passo {} | t {:.2} s | sim {:.2} ms | render {:.2} ms | quadro {}",
                    self.sim.particles.alive_count(),
                    self.sim.step_index,
                    self.sim.time,
                    self.ms_sim,
                    self.ms_render,
                    self.quadros
                ));
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.rodando || self.passo_unico {
                let t = Instant::now();
                self.alimentar();
                self.sim.step();
                self.ms_sim = t.elapsed().as_secs_f64() * 1000.0;
                self.passo_unico = false;
            }
            let Some(rs) = frame.wgpu_render_state() else {
                ui.label("sem wgpu");
                return;
            };
            let tam = ui.available_size();
            let ppp = ctx.pixels_per_point();
            let w = ((tam.x * ppp) as u32).max(16);
            let h = ((tam.y * ppp) as u32).max(16);
            let id = self.garantir_textura(rs, w, h);
            self.renderer.set_debug_view(self.debug);
            self.renderer.set_quality(self.qualidade);
            let cena = self.cena();
            let camera = self.camera(w as f32 / h as f32);
            if let Some((_, view, _, _)) = &self.textura {
                let t = Instant::now();
                if let Err(e) = self.renderer.render(&cena, &camera, view, w, h) {
                    tracing::error!("falha ao desenhar: {e}");
                }
                self.ms_render = t.elapsed().as_secs_f64() * 1000.0;
            }
            ui.image((id, tam));
            if self.max_quadros == Some(self.quadros + 1) {
                // último quadro da validação: grava o mesmo viewport em PNG
                match self.renderer.render_to_png(&cena, &camera, w, h) {
                    Ok(png) => {
                        let pasta = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                            .join("../../target/a-render/prints");
                        let _ = std::fs::create_dir_all(&pasta);
                        let caminho = pasta.join("visualizador_2d.png");
                        match std::fs::write(&caminho, png) {
                            Ok(()) => println!("print do viewport: {}", caminho.display()),
                            Err(e) => eprintln!("falha ao gravar o print: {e}"),
                        }
                    }
                    Err(e) => eprintln!("falha no print: {e}"),
                }
            }
        });
        self.quadros += 1;
        if let Some(max) = self.max_quadros
            && self.quadros == max
        {
            println!(
                "{} quadros: {} partículas vivas, passo {}, sim {:.2} ms, render {:.2} ms — fechando",
                self.quadros,
                self.sim.particles.alive_count(),
                self.sim.step_index,
                self.ms_sim,
                self.ms_render
            );
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let max_quadros = args
        .iter()
        .position(|a| a == "--frames")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok());
    let opcoes = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 820.0])
            .with_title("Evengia — visualizador 2D (Fase 0)"),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "evengia-visualizador-2d",
        opcoes,
        Box::new(move |cc| {
            let rs = cc
                .wgpu_render_state
                .as_ref()
                .ok_or("o eframe não criou o contexto wgpu")?;
            let device = Arc::new(rs.device.clone());
            let queue = Arc::new(rs.queue.clone());
            let renderer =
                Renderer::with_device(device.clone(), queue, wgpu::TextureFormat::Rgba8UnormSrgb);
            let (sim, mats, pinos) = nova_simulacao();
            Ok(Box::new(App {
                sim,
                mats,
                pinos,
                renderer,
                device,
                textura: None,
                rodando: true,
                passo_unico: false,
                quadros: 0,
                max_quadros,
                sorteio: 0x1234_5678_9abc_def1,
                ms_sim: 0.0,
                ms_render: 0.0,
                debug: DebugView::Nenhuma,
                qualidade: QualityPreset::Medio,
            }))
        }),
    )
}
