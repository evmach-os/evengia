//! Câmeras: lista com modo e situação, ver no viewport (corte ou transição suave), ativar no
//! jogo com a duração escolhida, pré-visualização, criar câmeras de todos os modos (livre na vista
//! atual, órbita, fixa olhando um alvo, terceira pessoa, cabeça, trilho, 2D lateral e superior),
//! editar modo/FOV/planos e definir a câmera inicial da cena.

use crate::app::EditorApp;
use crate::camera_editor::FonteVista;
use crate::comandos::Comando;
use crate::dados::modo_camera_nome;
use glam::{Quat, Vec2, Vec3};
use world::{CameraDef, CameraMode, CameraOp, OrbitCenter, RailLook, SceneOp};

impl EditorApp {
    fn criar_camera(&mut self, modo: CameraMode, base: &str) {
        let Some(d) = &self.dados else {
            return;
        };
        let id = d.cena.unique_id(base);
        let mut def = self.camera.def_da_pose(&id, &format!("Câmera {id}"));
        def.mode = modo;
        self.fila.push(Comando::Aplicar {
            ops: vec![SceneOp::Camera(CameraOp::Adicionar { camera: def })],
            selecionar: vec![id],
        });
    }

    fn menu_nova_camera(&mut self, ui: &mut egui::Ui) {
        let pose = self.camera.ultima_pose().unwrap_or_default();
        let foco = self.vp.foco;
        let alvo = self.modelo.selecao_principal().unwrap_or_default();
        let tem_alvo = !alvo.is_empty();
        if ui.button("Livre (na vista atual)").clicked() {
            let (yaw, pitch) = crate::camera_editor::yaw_pitch_de(pose.forward());
            self.criar_camera(
                CameraMode::Free {
                    position: pose.position,
                    yaw,
                    pitch,
                },
                "camera_livre",
            );
            ui.close();
        }
        if ui.button("Fixa (na vista atual)").clicked() {
            self.criar_camera(
                CameraMode::Fixed {
                    position: pose.position,
                    rotation: pose.rotation,
                },
                "camera_fixa",
            );
            ui.close();
        }
        if ui.button("Órbita em torno do foco").clicked() {
            let r = Vec2::new(pose.position.x - foco.x, pose.position.z - foco.z)
                .length()
                .max(3.0);
            self.criar_camera(
                CameraMode::Orbit {
                    center: OrbitCenter::Point(foco),
                    radius: r,
                    height: (pose.position.y - foco.y).max(1.0),
                    speed_deg_s: 10.0,
                },
                "camera_orbita",
            );
            ui.close();
        }
        if ui.button("Trilho (daqui até o foco)").clicked() {
            let a = pose.position;
            let b = foco + Vec3::new(0.0, 2.0, 0.0);
            let meio = (a + b) * 0.5 + Vec3::new(3.0, 1.0, 0.0);
            self.criar_camera(
                CameraMode::Rail {
                    points: vec![a, meio, b],
                    look: RailLook::Point(foco),
                    duration_s: 6.0,
                    looped: false,
                },
                "camera_trilho",
            );
            ui.close();
        }
        if ui.button("2D superior").clicked() {
            self.criar_camera(
                CameraMode::Top2D {
                    target: alvo.clone(),
                    half_height: 10.0,
                    bounds: None,
                },
                "camera_superior",
            );
            ui.close();
        }
        ui.separator();
        ui.label(if tem_alvo {
            format!("Com alvo '{alvo}' (a seleção):")
        } else {
            "Selecione uma entidade para as câmeras com alvo:".to_string()
        });
        ui.add_enabled_ui(tem_alvo, |ui| {
            if ui.button("Fixa olhando o alvo").clicked() {
                self.criar_camera(
                    CameraMode::FixedLookAt {
                        position: pose.position,
                        target: alvo.clone(),
                    },
                    "camera_alvo",
                );
                ui.close();
            }
            if ui.button("Terceira pessoa").clicked() {
                self.criar_camera(
                    CameraMode::ThirdPerson {
                        target: alvo.clone(),
                        distance: 4.0,
                        height: 1.6,
                        min_distance: 0.8,
                        spring: 8.0,
                        yaw: 0.0,
                        pitch: -12.0,
                    },
                    "camera_terceira",
                );
                ui.close();
            }
            if ui.button("Cabeça (olhos do corpo)").clicked() {
                self.criar_camera(
                    CameraMode::Head {
                        entity: alvo.clone(),
                    },
                    "camera_cabeca",
                );
                ui.close();
            }
            if ui.button("2D lateral seguindo o alvo").clicked() {
                self.criar_camera(
                    CameraMode::Side2D {
                        target: alvo.clone(),
                        half_height: 6.0,
                        bounds: None,
                    },
                    "camera_lateral",
                );
                ui.close();
            }
        });
    }

    fn editor_camera(&mut self, ui: &mut egui::Ui, c: &CameraDef) {
        let carregar = self
            .ui
            .camera_json
            .as_ref()
            .is_none_or(|(id, ..)| *id != c.id);
        if carregar {
            self.ui.camera_json = Some((
                c.id.clone(),
                serde_json::to_string_pretty(&c.mode).unwrap_or_default(),
                None,
            ));
        }
        let mut fov = c.fov_deg;
        let mut near = c.near;
        let mut far = c.far;
        let mut nome = c.name.clone();
        let mut aplicar = false;
        egui::Grid::new(("camera-campos", &c.id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("nome");
                aplicar |= ui.text_edit_singleline(&mut nome).lost_focus();
                ui.end_row();
                ui.label("campo de visão");
                aplicar |= ui
                    .add(
                        egui::DragValue::new(&mut fov)
                            .range(1.0..=179.0)
                            .suffix("°"),
                    )
                    .drag_stopped();
                ui.end_row();
                ui.label("planos próximo / distante");
                ui.horizontal(|ui| {
                    aplicar |= ui
                        .add(
                            egui::DragValue::new(&mut near)
                                .range(0.001..=10.0)
                                .speed(0.01),
                        )
                        .drag_stopped();
                    aplicar |= ui
                        .add(
                            egui::DragValue::new(&mut far)
                                .range(1.0..=100000.0)
                                .speed(5.0),
                        )
                        .drag_stopped();
                });
                ui.end_row();
            });
        ui.label("modo (JSON de world::CameraMode):");
        let mut modo_novo = None;
        if let Some((_, json, erro)) = &mut self.ui.camera_json {
            ui.add(
                egui::TextEdit::multiline(json)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY),
            );
            if ui.button("Aplicar modo").clicked() {
                match serde_json::from_str::<CameraMode>(json) {
                    Ok(m) => {
                        *erro = None;
                        modo_novo = Some(m);
                    }
                    Err(e) => *erro = Some(e.to_string()),
                }
            }
            if let Some(e) = erro {
                ui.colored_label(egui::Color32::from_rgb(230, 90, 90), e.as_str());
            }
        }
        if aplicar || modo_novo.is_some() {
            let mut nova = c.clone();
            nova.fov_deg = fov;
            nova.near = near;
            nova.far = far.max(near + 0.01);
            nova.name = nome;
            if let Some(m) = modo_novo {
                nova.mode = m;
                self.ui.camera_json = None;
            }
            if nova != *c {
                self.fila.push(Comando::Aplicar {
                    ops: vec![SceneOp::Camera(CameraOp::Atualizar { camera: nova })],
                    selecionar: Vec::new(),
                });
            }
        }
    }

    /// Painel de câmeras.
    pub(crate) fn painel_cameras(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let cameras = d.cameras.clone();
        let ativa_jogo = d.camera_ativa.clone();
        let inicial = d.cena.camera_ativa.clone();
        ui.horizontal(|ui| {
            ui.menu_button("Nova câmera", |ui| self.menu_nova_camera(ui));
            ui.add(
                egui::DragValue::new(&mut self.ui.transicao_camera)
                    .range(0.0..=10.0)
                    .speed(0.05)
                    .prefix("transição ")
                    .suffix(" s"),
            )
            .on_hover_text("0 = corte seco; maior = transição suave");
        });
        ui.horizontal(|ui| {
            if ui
                .selectable_label(self.camera.fonte == FonteVista::Editor, "Viewport: editor")
                .clicked()
            {
                self.fila.push(Comando::Vista {
                    fonte: FonteVista::Editor,
                    transicao_s: self.ui.transicao_camera,
                });
            }
            if ui
                .selectable_label(
                    self.camera.fonte == FonteVista::Ativa,
                    "Viewport: ativa do jogo",
                )
                .clicked()
            {
                self.fila.push(Comando::Vista {
                    fonte: FonteVista::Ativa,
                    transicao_s: self.ui.transicao_camera,
                });
            }
        });
        ui.label(format!(
            "Ativa no jogo: {} · inicial da cena: {}",
            ativa_jogo.as_deref().unwrap_or("nenhuma"),
            inicial.as_deref().unwrap_or("nenhuma")
        ));
        if let (Some(id), Some(t)) = (&self.ui.camera_previa, &self.textura_previa) {
            ui.label(format!("Pré-visualização: {id}"));
            let w = ui.available_width().min(384.0);
            ui.image((t.id, egui::vec2(w, w * 216.0 / 384.0)));
        }
        ui.separator();
        if cameras.is_empty() {
            ui.label("A cena não tem câmeras.");
        }
        for c in cameras {
            let ativa = ativa_jogo.as_deref() == Some(c.id.as_str());
            let titulo = format!(
                "{}{} ({}) · {}",
                if ativa { "[ativa] " } else { "" },
                c.name,
                c.id,
                modo_camera_nome(&c.mode)
            );
            egui::CollapsingHeader::new(titulo)
                .id_salt(("camera", &c.id))
                .default_open(self.modelo.selecao_principal().as_deref() == Some(c.id.as_str()))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let vendo = self.camera.fonte == FonteVista::Cena(c.id.clone());
                        if ui.selectable_label(vendo, "Ver no viewport").clicked() {
                            self.fila.push(Comando::Vista {
                                fonte: if vendo {
                                    FonteVista::Editor
                                } else {
                                    FonteVista::Cena(c.id.clone())
                                },
                                transicao_s: self.ui.transicao_camera,
                            });
                        }
                        if ui.button("Ativar no jogo").clicked() {
                            self.fila.push(Comando::AtivarCamera {
                                id: c.id.clone(),
                                transicao_s: self.ui.transicao_camera,
                            });
                        }
                        let previa = self.ui.camera_previa.as_deref() == Some(c.id.as_str());
                        if ui.selectable_label(previa, "Pré-visualizar").clicked() {
                            self.ui.camera_previa = if previa { None } else { Some(c.id.clone()) };
                        }
                        if ui.button("Inicial da cena").clicked() {
                            self.fila.push(Comando::Aplicar {
                                ops: vec![SceneOp::Camera(CameraOp::Ativar {
                                    id: Some(c.id.clone()),
                                })],
                                selecionar: Vec::new(),
                            });
                        }
                        if ui.button("Selecionar").clicked() {
                            self.modelo.selecionar(vec![c.id.clone()]);
                        }
                        if ui.button("Remover").clicked() {
                            self.fila.push(Comando::Aplicar {
                                ops: vec![SceneOp::Camera(CameraOp::Remover { id: c.id.clone() })],
                                selecionar: Vec::new(),
                            });
                        }
                    });
                    if let CameraMode::Free { .. } | CameraMode::Fixed { .. } = c.mode
                        && ui.button("Mover para a vista atual").clicked()
                    {
                        let pose = self.camera.ultima_pose().unwrap_or_default();
                        let (yaw, pitch) = crate::camera_editor::yaw_pitch_de(pose.forward());
                        let mut nova = c.clone();
                        nova.mode = match c.mode {
                            CameraMode::Fixed { .. } => CameraMode::Fixed {
                                position: pose.position,
                                rotation: pose.rotation,
                            },
                            _ => CameraMode::Free {
                                position: pose.position,
                                yaw,
                                pitch,
                            },
                        };
                        self.fila.push(Comando::Aplicar {
                            ops: vec![SceneOp::Camera(CameraOp::Atualizar { camera: nova })],
                            selecionar: Vec::new(),
                        });
                    }
                    self.editor_camera(ui, &c);
                });
        }
        let _ = Quat::IDENTITY;
    }
}
