//! Inspetor: transformação, nome/id, etiquetas e o "kind" da entidade selecionada (campos
//! tipados para os geradores comuns e editor genérico de `Value`, inclusive em RON); inspetor de
//! corpo (músculos com ativação e tensão, ângulos, centro de massa, dor) e da partícula sob o
//! cursor (material, temperatura, umidade, dano, fase).

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::valor::{self, TextoRon};
use glam::{EulerRot, Quat, Vec3};
use sim_core::Transform;
use world::scene::EntityKind;
use world::{SceneEntity, SceneOp, Value};

/// Campo tipado de parâmetro de gerador.
enum Campo {
    Real(&'static str, &'static str, f64, f64),
    Inteiro(&'static str, &'static str),
    Logico(&'static str, &'static str),
    Texto(&'static str, &'static str),
    Vetor(&'static str, &'static str),
    Escolha(&'static str, &'static str, &'static [&'static str]),
}

fn campos_do_gerador(tipo: &str) -> &'static [Campo] {
    match tipo {
        "arvore" => &[
            Campo::Escolha(
                "especie",
                "espécie",
                &[
                    "Carvalho",
                    "Pinheiro",
                    "Betula",
                    "Samambaia",
                    "Azaleia",
                    "Aveleira",
                    "Lavanda",
                    "Cotoneaster",
                    "Buxo",
                    "AlecrimDoCampo",
                    "Hibisco",
                    "Sabugueiro",
                    "Bambu",
                ],
            ),
            Campo::Real("idade_anos", "idade, anos", 0.5, 200.0),
            Campo::Inteiro("seed", "semente"),
            Campo::Real("espacamento", "espaçamento, m", 0.02, 1.0),
            Campo::Logico("folhas", "folhas"),
            Campo::Inteiro("folhas_por_ponta", "folhas por ponta"),
        ],
        "rocha" => &[
            Campo::Vetor("tamanho", "tamanho, m"),
            Campo::Real("rugosidade", "rugosidade", 0.0, 1.0),
            Campo::Inteiro("facetas", "facetas"),
            Campo::Real("espacamento", "espaçamento, m", 0.02, 1.0),
            Campo::Inteiro("seed", "semente"),
            Campo::Texto("material", "material"),
        ],
        "bloco" => &[
            Campo::Vetor("tamanho", "tamanho, m"),
            Campo::Texto("material", "material"),
            Campo::Real("raio", "raio da partícula, m", 0.01, 1.0),
        ],
        "plano" | "chao" => &[
            Campo::Texto("material", "material"),
            Campo::Real("altura", "altura, m", -100.0, 100.0),
        ],
        "terreno" => &[
            Campo::Inteiro("parametros.seed", "semente"),
            Campo::Real("parametros.resolucao", "resolução, m", 0.05, 10.0),
            Campo::Inteiro("parametros.oitavas", "oitavas"),
            Campo::Real("parametros.frequencia", "frequência", 0.001, 1.0),
            Campo::Real(
                "parametros.escala_altura",
                "escala de altura, m",
                0.0,
                200.0,
            ),
            Campo::Real("parametros.cristas", "cristas", 0.0, 1.0),
            Campo::Real("parametros.distorcao", "distorção", 0.0, 20.0),
            Campo::Texto("parametros.rocha", "material da rocha"),
            Campo::Real("espacamento_solo", "espaçamento do solo, m", 0.05, 2.0),
        ],
        _ => &[],
    }
}

/// Valor padrão de um campo (dos `Default` dos geradores).
fn padrao(tipo: &str, campo: &str) -> Option<Value> {
    let v = match tipo {
        "arvore" => Value::from_serialize(&generators::TreeParams::default()).ok()?,
        "rocha" => Value::from_serialize(&generators::RockParams::default()).ok()?,
        "terreno" => Value::from_serialize(&generators::TerrainSpec::default()).ok()?,
        _ => return None,
    };
    v.get_path(campo)
}

fn euler_graus(q: Quat) -> Vec3 {
    let (x, y, z) = q.to_euler(EulerRot::XYZ);
    Vec3::new(x.to_degrees(), y.to_degrees(), z.to_degrees())
}

fn quat_de_graus(e: Vec3) -> Quat {
    Quat::from_euler(
        EulerRot::XYZ,
        e.x.to_radians(),
        e.y.to_radians(),
        e.z.to_radians(),
    )
}

impl EditorApp {
    fn definir_prop(&mut self, id: &str, caminho: &str, valor: Option<Value>) {
        self.fila.push(Comando::Aplicar {
            ops: vec![SceneOp::DefinirPropriedade {
                id: Some(id.to_string()),
                caminho: caminho.to_string(),
                valor,
            }],
            selecionar: Vec::new(),
        });
    }

    fn inspetor_transform(&mut self, ui: &mut egui::Ui, id: &str, t: Transform, autoral: bool) {
        let precisa = self
            .ui
            .transform_edicao
            .as_ref()
            .is_none_or(|(i, ..)| i != id);
        let ocupado = ui.ctx().memory(|m| m.focused().is_some()) || ui.ctx().dragged_id().is_some();
        if precisa || !ocupado {
            self.ui.transform_edicao = Some((
                id.to_string(),
                t.translation,
                euler_graus(t.rotation),
                t.scale,
            ));
        }
        let Some((_, pos, rot, esc)) = &mut self.ui.transform_edicao else {
            return;
        };
        let mut aplicar = false;
        let mut linha = |ui: &mut egui::Ui, rotulo: &str, v: &mut Vec3, vel: f64| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(rotulo).strong());
                for c in [&mut v.x, &mut v.y, &mut v.z] {
                    let r = ui.add(egui::DragValue::new(c).speed(vel).max_decimals(3));
                    if r.drag_stopped()
                        || (r.lost_focus() && r.changed())
                        || (r.changed() && !r.dragged() && !r.has_focus())
                    {
                        aplicar = true;
                    }
                    if r.lost_focus() {
                        aplicar = true;
                    }
                }
            });
        };
        egui::Grid::new("transform").num_columns(1).show(ui, |ui| {
            linha(ui, "posição", pos, 0.02);
            ui.end_row();
            linha(ui, "rotação°", rot, 0.5);
            ui.end_row();
            linha(ui, "escala  ", esc, 0.01);
            ui.end_row();
        });
        let nova = Transform {
            translation: *pos,
            rotation: quat_de_graus(*rot),
            scale: *esc,
        };
        if aplicar
            && (nova.translation != t.translation
                || (nova.rotation.dot(t.rotation).abs() < 0.999_999)
                || nova.scale != t.scale)
        {
            if autoral {
                if let Err(e) = self.aplicar_transform(id, nova) {
                    self.avisar_erro(e);
                }
            } else {
                self.fila.push(Comando::MoverVivo {
                    id: id.to_string(),
                    transform: nova,
                });
            }
        }
    }

    fn inspetor_tags(&mut self, ui: &mut egui::Ui, e: &SceneEntity) {
        ui.horizontal_wrapped(|ui| {
            ui.label("etiquetas:");
            let mut tirar = None;
            for t in &e.tags {
                if ui
                    .small_button(format!("{t} x"))
                    .on_hover_text("remover")
                    .clicked()
                {
                    tirar = Some(t.clone());
                }
            }
            if let Some(t) = tirar {
                let novas: Vec<Value> = e
                    .tags
                    .iter()
                    .filter(|x| **x != t)
                    .map(|x| Value::Text(x.clone()))
                    .collect();
                self.definir_prop(&e.id, "tags", Some(Value::List(novas)));
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.ui.nova_tag)
                    .hint_text("nova")
                    .desired_width(80.0),
            );
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.small_button("+").clicked() || enter) && !self.ui.nova_tag.trim().is_empty() {
                let mut novas: Vec<Value> = e.tags.iter().map(|x| Value::Text(x.clone())).collect();
                novas.push(Value::Text(self.ui.nova_tag.trim().to_string()));
                self.ui.nova_tag.clear();
                self.definir_prop(&e.id, "tags", Some(Value::List(novas)));
            }
        });
    }

    fn inspetor_campos_gerador(
        &mut self,
        ui: &mut egui::Ui,
        e: &SceneEntity,
        tipo: &str,
        params: &Value,
    ) {
        let campos = campos_do_gerador(tipo);
        if campos.is_empty() {
            return;
        }
        ui.label(egui::RichText::new(format!("Gerador '{tipo}'")).strong());
        egui::Grid::new(("campos", &e.id))
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                for c in campos {
                    let (chave, rotulo) = match c {
                        Campo::Real(k, r, ..)
                        | Campo::Inteiro(k, r)
                        | Campo::Logico(k, r)
                        | Campo::Texto(k, r)
                        | Campo::Vetor(k, r)
                        | Campo::Escolha(k, r, _) => (*k, *r),
                    };
                    let atual = params.get_path(chave).or_else(|| padrao(tipo, chave));
                    ui.label(rotulo);
                    let caminho = format!("kind.params.{chave}");
                    let id_campo = ui.scope_id().with(("campo", &e.id, chave));
                    match c {
                        Campo::Real(_, _, min, max) => {
                            let mut x: f64 =
                                ui.data(|d| d.get_temp(id_campo)).unwrap_or_else(|| {
                                    atual.as_ref().and_then(Value::as_f64).unwrap_or(0.0)
                                });
                            let r = ui.add(
                                egui::DragValue::new(&mut x)
                                    .range(*min..=*max)
                                    .speed(0.01)
                                    .max_decimals(3),
                            );
                            if r.dragged() || r.has_focus() {
                                ui.data_mut(|d| d.insert_temp(id_campo, x));
                            }
                            if r.drag_stopped() || r.lost_focus() {
                                ui.data_mut(|d| d.remove::<f64>(id_campo));
                                self.definir_prop(&e.id, &caminho, Some(Value::Float(x)));
                            }
                        }
                        Campo::Inteiro(..) => {
                            let mut x: i64 =
                                ui.data(|d| d.get_temp(id_campo)).unwrap_or_else(|| {
                                    atual.as_ref().and_then(Value::as_i64).unwrap_or(0)
                                });
                            let r = ui.add(egui::DragValue::new(&mut x).speed(0.2));
                            if r.dragged() || r.has_focus() {
                                ui.data_mut(|d| d.insert_temp(id_campo, x));
                            }
                            if r.drag_stopped() || r.lost_focus() {
                                ui.data_mut(|d| d.remove::<i64>(id_campo));
                                self.definir_prop(&e.id, &caminho, Some(Value::Int(x)));
                            }
                        }
                        Campo::Logico(..) => {
                            let mut b = atual.as_ref().map(Value::truthy).unwrap_or(false);
                            if ui.checkbox(&mut b, "").changed() {
                                self.definir_prop(&e.id, &caminho, Some(Value::Bool(b)));
                            }
                        }
                        Campo::Texto(..) => {
                            let mut s: String =
                                ui.data(|d| d.get_temp(id_campo)).unwrap_or_else(|| {
                                    atual
                                        .as_ref()
                                        .and_then(|v| v.as_str().map(str::to_string))
                                        .unwrap_or_default()
                                });
                            let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(120.0));
                            if r.has_focus() {
                                ui.data_mut(|d| d.insert_temp(id_campo, s.clone()));
                            }
                            if r.lost_focus() {
                                ui.data_mut(|d| d.remove::<String>(id_campo));
                                self.definir_prop(&e.id, &caminho, Some(Value::Text(s)));
                            }
                        }
                        Campo::Vetor(..) => {
                            let mut v: Vec3 =
                                ui.data(|d| d.get_temp(id_campo)).unwrap_or_else(|| {
                                    atual.as_ref().and_then(Value::as_vec3).unwrap_or(Vec3::ONE)
                                });
                            let mut fim = false;
                            let mut mexendo = false;
                            ui.horizontal(|ui| {
                                for c in [&mut v.x, &mut v.y, &mut v.z] {
                                    let r =
                                        ui.add(egui::DragValue::new(c).speed(0.01).max_decimals(3));
                                    mexendo |= r.dragged() || r.has_focus();
                                    fim |= r.drag_stopped() || r.lost_focus();
                                }
                            });
                            if mexendo {
                                ui.data_mut(|d| d.insert_temp(id_campo, v));
                            }
                            if fim {
                                ui.data_mut(|d| d.remove::<Vec3>(id_campo));
                                self.definir_prop(&e.id, &caminho, Some(Value::Vec3(v)));
                            }
                        }
                        Campo::Escolha(_, _, opcoes) => {
                            let atual_s = atual
                                .as_ref()
                                .and_then(|v| v.as_str().map(str::to_string))
                                .unwrap_or_else(|| opcoes[0].to_string());
                            egui::ComboBox::from_id_salt(id_campo)
                                .selected_text(&atual_s)
                                .show_ui(ui, |ui| {
                                    for o in *opcoes {
                                        if ui.selectable_label(atual_s == *o, *o).clicked() {
                                            self.definir_prop(
                                                &e.id,
                                                &caminho,
                                                Some(Value::Text(o.to_string())),
                                            );
                                        }
                                    }
                                });
                        }
                    }
                    ui.end_row();
                }
            });
    }

    fn inspetor_kind(&mut self, ui: &mut egui::Ui, e: &SceneEntity) {
        let com_campos = self.inspetor_hibrido(ui, e);
        if let EntityKind::Gerador { tipo, params } = &e.kind {
            let (t, p) = (tipo.clone(), params.clone());
            self.inspetor_campos_gerador(ui, e, &t, &p);
        }
        if let EntityKind::Corpo { controlador, .. } = &e.kind {
            ui.horizontal(|ui| {
                ui.label("controlador:");
                let id_campo = ui.scope_id().with(("controlador", &e.id));
                let mut s: String = ui
                    .data(|d| d.get_temp(id_campo))
                    .unwrap_or_else(|| controlador.clone().unwrap_or_default());
                let r = ui.add(
                    egui::TextEdit::singleline(&mut s)
                        .hint_text("jogador, equilibrio, marcha:auto:1.0, ia:<arquivo>"),
                );
                if r.has_focus() {
                    ui.data_mut(|d| d.insert_temp(id_campo, s.clone()));
                }
                if r.lost_focus() {
                    ui.data_mut(|d| d.remove::<String>(id_campo));
                    let v = (!s.trim().is_empty()).then(|| Value::Text(s.trim().to_string()));
                    self.definir_prop(&e.id, "kind.controlador", v);
                }
            });
        }
        let fresco = Value::from_serialize(&e.kind).unwrap_or_else(|_| Value::map());
        // Recomeça a edição ao trocar de entidade ou quando a cena mudou e não há edição local.
        let recomecar = match &self.ui.kind_edicao {
            None => true,
            Some((id, base, edicao)) => *id != e.id || (*base != fresco && *edicao == *base),
        };
        if recomecar {
            self.ui.kind_edicao = Some((e.id.clone(), fresco.clone(), fresco.clone()));
            self.ui.kind_ron = None;
        }
        egui::CollapsingHeader::new("Tipo (editor genérico)")
            .id_salt(("kind", &e.id))
            .default_open(!com_campos && !matches!(e.kind, EntityKind::Gerador { .. }))
            .show(ui, |ui| {
                let mut aplicar = None;
                let mut abrir_ron = None;
                if let Some((_, base, v)) = &mut self.ui.kind_edicao {
                    valor::editor(ui, egui::Id::unique(("kind-editor", &e.id)), "kind", v);
                    let mudado = *v != fresco;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(mudado, egui::Button::new("Aplicar"))
                            .clicked()
                        {
                            aplicar = Some(v.clone());
                        }
                        if ui
                            .add_enabled(mudado, egui::Button::new("Descartar"))
                            .clicked()
                        {
                            *v = fresco.clone();
                            *base = fresco.clone();
                        }
                        if ui.button("Editar em RON").clicked() {
                            abrir_ron = Some(v.to_ron_pretty());
                        }
                    });
                }
                if let Some(t) = abrir_ron {
                    self.ui.kind_ron = Some((
                        e.id.clone(),
                        TextoRon {
                            texto: t,
                            erro: None,
                        },
                    ));
                }
                let mut lido = None;
                if let Some((id, ron)) = &mut self.ui.kind_ron
                    && *id == e.id
                {
                    lido = valor::editor_ron(ui, ron);
                }
                if let Some(v) = lido {
                    self.ui.kind_edicao = Some((e.id.clone(), fresco.clone(), v));
                    self.ui.kind_ron = None;
                }
                if let Some(v) = aplicar {
                    self.definir_prop(&e.id, "kind", Some(v));
                    self.ui.kind_edicao = None;
                }
            });
    }

    fn inspetor_corpo(&mut self, ui: &mut egui::Ui) {
        let Some(b) = self.dados.as_ref().and_then(|d| d.corpo.clone()) else {
            return;
        };
        egui::CollapsingHeader::new(format!("Corpo: {} ({})", b.nome, b.especie))
            .id_salt("corpo")
            .default_open(true)
            .show(ui, |ui| {
                egui::Grid::new("corpo-geral")
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label("controle");
                        ui.label(&b.controle);
                        ui.end_row();
                        ui.label("ativo no sim");
                        ui.label(if b.ativo { "sim" } else { "não (agregado)" });
                        ui.end_row();
                        ui.label("massa / altura");
                        ui.label(format!("{:.1} kg / {:.2} m", b.massa, b.altura));
                        ui.end_row();
                        ui.label("centro de massa");
                        ui.label(format!(
                            "({:.2}, {:.2}, {:.2})",
                            b.centro_massa.x, b.centro_massa.y, b.centro_massa.z
                        ));
                        ui.end_row();
                        ui.label("velocidade");
                        ui.label(format!("{:.2} m/s", b.velocidade.length()));
                        ui.end_row();
                        ui.label("dor");
                        ui.add(
                            egui::ProgressBar::new(b.dor.clamp(0.0, 1.0))
                                .text(format!("{:.2}", b.dor)),
                        );
                        ui.end_row();
                        ui.label("dano médio");
                        ui.add(
                            egui::ProgressBar::new(b.dano.clamp(0.0, 1.0))
                                .text(format!("{:.2}", b.dano)),
                        );
                        ui.end_row();
                        ui.label("temperatura pele / núcleo");
                        ui.label(format!(
                            "{:.1} / {:.1} °C",
                            b.temperatura_pele, b.temperatura_nucleo
                        ));
                        ui.end_row();
                        ui.label("apoio");
                        ui.label(format!(
                            "{} ({} contatos){}",
                            if b.apoio { "no chão" } else { "no ar" },
                            b.contatos,
                            if b.caido { ", caído" } else { "" }
                        ));
                        ui.end_row();
                        ui.label("expressão");
                        ui.label(if b.expressao.is_empty() {
                            "neutra"
                        } else {
                            &b.expressao
                        });
                        ui.end_row();
                    });
                egui::CollapsingHeader::new(format!("Músculos ({})", b.musculos.len()))
                    .id_salt("musculos")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::Grid::new("musculos")
                            .num_columns(4)
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("músculo");
                                ui.label("ativação");
                                ui.label("tensão");
                                ui.label("compr.");
                                ui.end_row();
                                for (i, m) in b.musculos.iter().enumerate() {
                                    let a = b.ativacoes.get(i).copied().unwrap_or(0.0);
                                    ui.label(m);
                                    ui.add(
                                        egui::ProgressBar::new(a.clamp(0.0, 1.0))
                                            .desired_width(90.0)
                                            .text(format!("{a:.2}")),
                                    );
                                    ui.label(format!(
                                        "{:.0} N",
                                        b.tensoes.get(i).copied().unwrap_or(0.0)
                                    ));
                                    ui.label(format!(
                                        "{:.2}",
                                        b.comprimentos.get(i).copied().unwrap_or(0.0)
                                    ));
                                    ui.end_row();
                                }
                            });
                    });
                egui::CollapsingHeader::new(format!("Ângulos ({})", b.angulos.len()))
                    .id_salt("angulos")
                    .show(ui, |ui| {
                        egui::Grid::new("angulos")
                            .num_columns(2)
                            .striped(true)
                            .show(ui, |ui| {
                                for (n, a) in &b.angulos {
                                    ui.label(n);
                                    ui.label(format!("{:.1}°", a.to_degrees()));
                                    ui.end_row();
                                }
                            });
                    });
                egui::CollapsingHeader::new(format!("Ossos ({})", b.ossos.len()))
                    .id_salt("ossos")
                    .show(ui, |ui| {
                        for (n, p, _, contato) in &b.ossos {
                            ui.label(format!(
                                "{n}: ({:.2}, {:.2}, {:.2}){}",
                                p.x,
                                p.y,
                                p.z,
                                if *contato > 0.0 { " · contato" } else { "" }
                            ));
                        }
                    });
            });
    }

    fn inspetor_particula(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new("Partícula sob o cursor")
            .id_salt("particula")
            .default_open(true)
            .show(ui, |ui| match &self.vp.particula {
                Some(p) => {
                    egui::Grid::new("particula-grade")
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("índice");
                            ui.label(p.id.to_string());
                            ui.end_row();
                            ui.label("material");
                            if p.material == "desconhecido" {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 80, 220),
                                    "desconhecido (sem tabela)",
                                );
                            } else {
                                ui.label(&p.material);
                            }
                            ui.end_row();
                            ui.label("temperatura");
                            ui.label(format!("{:.2} °C", p.temperatura));
                            ui.end_row();
                            ui.label("umidade");
                            ui.add(
                                egui::ProgressBar::new(p.umidade.clamp(0.0, 1.0))
                                    .text(format!("{:.3}", p.umidade)),
                            );
                            ui.end_row();
                            ui.label("dano");
                            ui.add(
                                egui::ProgressBar::new(p.dano.clamp(0.0, 1.0))
                                    .text(format!("{:.3}", p.dano)),
                            );
                            ui.end_row();
                            ui.label("fase");
                            ui.label(&p.fase);
                            ui.end_row();
                            ui.label("raio");
                            ui.label(format!("{:.3} m", p.raio));
                            ui.end_row();
                            ui.label("posição");
                            ui.label(format!(
                                "({:.2}, {:.2}, {:.2})",
                                p.posicao.x, p.posicao.y, p.posicao.z
                            ));
                            ui.end_row();
                            ui.label("velocidade");
                            ui.label(format!("{:.2} m/s", p.velocidade.length()));
                            ui.end_row();
                            ui.label("entidade");
                            ui.label(p.entidade.clone().unwrap_or_else(|| "nenhuma".into()));
                            ui.end_row();
                        });
                }
                None => {
                    ui.label("Passe o mouse sobre o mundo no viewport.");
                }
            });
    }

    /// Painel do inspetor.
    pub(crate) fn painel_inspetor(&mut self, ui: &mut egui::Ui) {
        let sel = self.modelo.selecao_principal();
        let n_sel = self.modelo.r::<crate::ecs::Selecao>().ids.len();
        match sel {
            None => {
                ui.label("Nada selecionado. Clique no viewport ou na hierarquia.");
            }
            Some(id) => {
                if n_sel > 1 {
                    ui.label(format!("{n_sel} selecionadas; mostrando a principal."));
                }
                let entidade = self
                    .dados
                    .as_ref()
                    .and_then(|d| d.cena.entity(&id).cloned());
                match entidade {
                    Some(e) => self.inspetor_entidade(ui, &e),
                    None => self.inspetor_viva(ui, &id),
                }
            }
        }
        ui.separator();
        self.inspetor_corpo(ui);
        self.inspetor_particula(ui);
    }

    fn inspetor_entidade(&mut self, ui: &mut egui::Ui, e: &SceneEntity) {
        ui.heading(if e.nome.is_empty() { &e.id } else { &e.nome });
        ui.label(format!("id: {} · tipo: {}", e.id, e.kind.name()));
        ui.horizontal(|ui| {
            ui.label("nome:");
            let id_campo = ui.scope_id().with(("nome", &e.id));
            let mut s: String = ui
                .data(|d| d.get_temp(id_campo))
                .unwrap_or_else(|| e.nome.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(160.0));
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id_campo, s.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id_campo));
                if s.trim() != e.nome && !s.trim().is_empty() {
                    self.fila.push(Comando::Aplicar {
                        ops: vec![SceneOp::Renomear {
                            id: e.id.clone(),
                            nome: Some(s.trim().to_string()),
                            novo_id: None,
                        }],
                        selecionar: Vec::new(),
                    });
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("id:");
            let id_campo = ui.scope_id().with(("novo-id", &e.id));
            let mut s: String = ui
                .data(|d| d.get_temp(id_campo))
                .unwrap_or_else(|| e.id.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut s).desired_width(160.0));
            if r.has_focus() {
                ui.data_mut(|d| d.insert_temp(id_campo, s.clone()));
            }
            if r.lost_focus() {
                ui.data_mut(|d| d.remove::<String>(id_campo));
                let novo = s.trim().to_string();
                if novo != e.id && !novo.is_empty() {
                    self.fila.push(Comando::Aplicar {
                        ops: vec![SceneOp::Renomear {
                            id: e.id.clone(),
                            nome: None,
                            novo_id: Some(novo.clone()),
                        }],
                        selecionar: vec![novo],
                    });
                }
            }
        });
        if let Some(t) = self.transform_gizmo(&e.id) {
            ui.separator();
            self.inspetor_transform(ui, &e.id, t, true);
        }
        ui.separator();
        self.inspetor_tags(ui, e);
        if let Some(q) = &e.quando {
            ui.label(format!("só quando: {q}"));
        }
        ui.separator();
        self.inspetor_kind(ui, e);
    }

    fn inspetor_viva(&mut self, ui: &mut egui::Ui, id: &str) {
        let Some(v) = self.dados.as_ref().and_then(|d| d.vivas.get(id).cloned()) else {
            ui.label(format!("'{id}' não existe mais."));
            return;
        };
        ui.heading(if v.nome.is_empty() { &v.id } else { &v.nome });
        ui.label(format!(
            "id: {} · tipo: {} · {}",
            v.id,
            v.tipo,
            match &v.grupo {
                Some(g) => format!("filho de '{g}'"),
                None => "criada em jogo".into(),
            }
        ));
        ui.label(format!(
            "{} partículas · {}",
            v.particulas,
            if v.vivo { "viva" } else { "morta" }
        ));
        ui.label("Mexer aqui vale só no mundo vivo (comando gravado no replay).");
        let t = Transform {
            translation: v.posicao,
            ..Transform::default()
        };
        self.inspetor_transform(ui, id, t, false);
        if !v.tags.is_empty() {
            ui.label(format!("etiquetas: {}", v.tags.join(", ")));
        }
        if let Some(g) = &v.grupo
            && ui.button(format!("Selecionar o dono '{g}'")).clicked()
        {
            self.modelo.selecionar(vec![g.clone()]);
        }
    }
}
