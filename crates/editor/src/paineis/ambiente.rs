//! Ambiente e fontes de clima: hora, estação, latitude, tipo de clima, temperatura média e
//! amplitudes, umidade, vento predominante e aceleração do tempo (`DefinirAmbiente`); fontes
//! e condições da cena (nuvens com umidade e altitude, nascentes, ventos regionais, curvas de
//! temperatura por hora do dia e estação, pontos de ignição) editadas com `Fonte`.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::roteiro::TipoNovo;
use crate::valor;
use egui::{Color32, Pos2, Sense, Stroke};
use glam::{Vec2, Vec3};
use world::scene::{EntityKind, TipoClima};
use world::{Ambiente, SceneOp, SourceDef, TemperatureCurve};

const CLIMAS: [(TipoClima, &str); 5] = [
    (TipoClima::Temperado, "temperado"),
    (TipoClima::Tropical, "tropical"),
    (TipoClima::Arido, "árido"),
    (TipoClima::Frio, "frio"),
    (TipoClima::Polar, "polar"),
];

/// Editor gráfico de uma curva cíclica (pontos x, deslocamento): arrastar move, duplo clique
/// acrescenta, botão direito remove. Devolve se mudou.
pub fn editor_curva(
    ui: &mut egui::Ui,
    id: egui::Id,
    pontos: &mut Vec<(f32, f32)>,
    periodo: f32,
    faixa_y: f32,
    rotulo_x: &str,
) -> bool {
    let largura = ui.available_width().clamp(160.0, 420.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(largura, 110.0), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, Color32::from_gray(28));
    let para_tela = |x: f32, y: f32| {
        Pos2::new(
            rect.min.x + x / periodo * rect.width(),
            rect.center().y - y / faixa_y * rect.height() * 0.5,
        )
    };
    let do_mouse = |m: Pos2| {
        (
            ((m.x - rect.min.x) / rect.width() * periodo).clamp(0.0, periodo),
            ((rect.center().y - m.y) / (rect.height() * 0.5) * faixa_y).clamp(-faixa_y, faixa_y),
        )
    };
    p.line_segment(
        [
            Pos2::new(rect.min.x, rect.center().y),
            Pos2::new(rect.max.x, rect.center().y),
        ],
        Stroke::new(1.0, Color32::from_gray(70)),
    );
    for k in 0..=4 {
        let x = rect.min.x + rect.width() * k as f32 / 4.0;
        p.line_segment(
            [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
            Stroke::new(1.0, Color32::from_gray(45)),
        );
        p.text(
            Pos2::new(x + 2.0, rect.max.y - 2.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{:.0}", periodo * k as f32 / 4.0),
            egui::FontId::proportional(9.0),
            Color32::from_gray(140),
        );
    }
    p.text(
        rect.min + egui::vec2(4.0, 2.0),
        egui::Align2::LEFT_TOP,
        format!("{rotulo_x} · ±{faixa_y:.0} °C"),
        egui::FontId::proportional(10.0),
        Color32::from_gray(170),
    );
    let mut ordenados = pontos.clone();
    ordenados.sort_by(|a, b| a.0.total_cmp(&b.0));
    if !ordenados.is_empty() {
        let n = 96;
        let mut linha = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let x = periodo * i as f32 / n as f32;
            let y = TemperatureCurve::sample_cyclic(&ordenados, x, periodo).unwrap_or(0.0);
            linha.push(para_tela(x, y));
        }
        p.add(egui::Shape::line(
            linha,
            Stroke::new(2.0, Color32::from_rgb(250, 160, 80)),
        ));
    }
    let mut mudou = false;
    let arrastando_id = id.with("arrastando");
    let mut arrastando: Option<usize> = ui.data(|d| d.get_temp(arrastando_id));
    if resp.drag_started()
        && let Some(m) = resp.interact_pointer_pos()
    {
        arrastando = pontos
            .iter()
            .enumerate()
            .map(|(i, (x, y))| (i, para_tela(*x, *y).distance(m)))
            .filter(|(_, d)| *d < 10.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i);
    }
    if let (Some(i), Some(m)) = (arrastando, resp.interact_pointer_pos())
        && resp.dragged()
        && i < pontos.len()
    {
        pontos[i] = do_mouse(m);
        mudou = true;
    }
    if resp.drag_stopped() {
        arrastando = None;
    }
    ui.data_mut(|d| {
        if let Some(i) = arrastando {
            d.insert_temp(arrastando_id, i);
        } else {
            d.remove::<usize>(arrastando_id);
        }
    });
    if resp.double_clicked()
        && let Some(m) = resp.interact_pointer_pos()
    {
        pontos.push(do_mouse(m));
        mudou = true;
    }
    if resp.secondary_clicked()
        && let Some(m) = resp.interact_pointer_pos()
        && let Some(i) = pontos
            .iter()
            .enumerate()
            .map(|(i, (x, y))| (i, para_tela(*x, *y).distance(m)))
            .filter(|(_, d)| *d < 10.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    {
        pontos.remove(i);
        mudou = true;
    }
    for (x, y) in pontos.iter() {
        p.circle_filled(para_tela(*x, *y), 4.0, Color32::WHITE);
    }
    resp.on_hover_text("arraste os pontos; duplo clique acrescenta; botão direito remove");
    mudou
}

fn numero(
    ui: &mut egui::Ui,
    rotulo: &str,
    v: &mut f32,
    faixa: std::ops::RangeInclusive<f32>,
    vel: f64,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(rotulo);
        ui.add(
            egui::DragValue::new(v)
                .range(faixa)
                .speed(vel)
                .max_decimals(3),
        )
        .changed()
    })
    .inner
}

fn area_opcional(ui: &mut egui::Ui, area: &mut Option<Vec3>, padrao: Vec3) -> bool {
    let mut mudou = false;
    let mut tem = area.is_some();
    if ui.checkbox(&mut tem, "regional (com área)").changed() {
        *area = tem.then_some(padrao);
        mudou = true;
    }
    if let Some(a) = area {
        ui.label("meias dimensões, m");
        mudou |= valor::vec3(ui, a, 0.05);
    }
    mudou
}

/// Editor de uma fonte. Devolve se mudou.
fn editor_fonte(ui: &mut egui::Ui, id: &str, f: &mut SourceDef) -> bool {
    let mut m = false;
    match f {
        SourceDef::Nuvem {
            umidade,
            altitude,
            area,
            taxa,
            deriva,
        } => {
            m |= numero(ui, "umidade (saturação)", umidade, 0.0..=1.0, 0.01);
            m |= numero(ui, "altitude da base, m", altitude, 0.0..=5000.0, 0.1);
            ui.horizontal(|ui| {
                ui.label("área (x, z), m");
                m |= ui
                    .add(egui::DragValue::new(&mut area.x).speed(0.05))
                    .changed();
                m |= ui
                    .add(egui::DragValue::new(&mut area.y).speed(0.05))
                    .changed();
            });
            m |= numero(ui, "chuva máx., mm/h", taxa, 0.0..=5000.0, 0.5);
            m |= ui.checkbox(deriva, "levada pelo vento").changed();
        }
        SourceDef::Nascente {
            taxa,
            material,
            velocidade,
        } => {
            m |= numero(ui, "vazão, L/s", taxa, 0.0..=1000.0, 0.05);
            ui.horizontal(|ui| {
                ui.label("material");
                m |= ui
                    .add(egui::TextEdit::singleline(material).desired_width(100.0))
                    .changed();
            });
            ui.label("velocidade inicial, m/s");
            m |= valor::vec3(ui, velocidade, 0.05);
        }
        SourceDef::Vento {
            direcao,
            velocidade,
            rajada,
            area,
        } => {
            ui.label("direção");
            m |= valor::vec3(ui, direcao, 0.02);
            m |= numero(ui, "velocidade, m/s", velocidade, 0.0..=100.0, 0.1);
            m |= numero(ui, "rajadas, m/s", rajada, 0.0..=50.0, 0.1);
            m |= area_opcional(ui, area, Vec3::new(8.0, 6.0, 8.0));
        }
        SourceDef::Ignicao {
            pos,
            temperatura,
            raio,
            instante,
        } => {
            ui.label("posição local");
            m |= valor::vec3(ui, pos, 0.02);
            m |= numero(ui, "temperatura, °C", temperatura, -50.0..=3000.0, 1.0);
            m |= numero(ui, "raio, m", raio, 0.01..=50.0, 0.01);
            m |= numero(ui, "instante, s", instante, 0.0..=1.0e6, 0.1);
        }
        SourceDef::Temperatura { curva, area } => {
            let mut tem_base = curva.base.is_some();
            if ui.checkbox(&mut tem_base, "média própria").changed() {
                curva.base = tem_base.then_some(20.0);
                m = true;
            }
            if let Some(b) = &mut curva.base {
                m |= numero(ui, "média, °C", b, -80.0..=80.0, 0.1);
            }
            ui.label("por hora do dia (vazio = ciclo padrão)");
            m |= editor_curva(
                ui,
                egui::Id::unique(("curva-hora", id)),
                &mut curva.por_hora,
                24.0,
                20.0,
                "hora",
            );
            ui.label("por dia do ano (vazio = ciclo sazonal padrão)");
            m |= editor_curva(
                ui,
                egui::Id::unique(("curva-estacao", id)),
                &mut curva.por_estacao,
                365.0,
                20.0,
                "dia",
            );
            m |= area_opcional(ui, area, Vec3::new(6.0, 4.0, 6.0));
        }
    }
    m
}

impl EditorApp {
    /// Painel de ambiente e fontes.
    pub(crate) fn painel_ambiente(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let cena_amb = d.cena.ambiente.clone();
        let (hora, dia, anos) = (d.hora, d.dia, d.anos);
        let fontes: Vec<(String, String, SourceDef, sim_core::Transform)> = d
            .cena
            .entidades
            .iter()
            .filter_map(|e| match &e.kind {
                EntityKind::Fonte(f) => {
                    Some((e.id.clone(), e.nome.clone(), f.clone(), e.transform))
                }
                _ => None,
            })
            .collect();
        let foco = self.vp.foco;
        // sem esperar o passo da simulação: lock ocupado = a última leitura
        let id_clima = egui::Id::unique("ambiente_clima_foco");
        let clima = self
            .sessao
            .as_ref()
            .and_then(|s| s.handle.try_with(|e| e.world().climate_at(foco)))
            .inspect(|c| {
                ui.data_mut(|d| {
                    d.insert_temp(id_clima, *c);
                });
            })
            .or_else(|| ui.data(|d| d.get_temp::<world::ClimateSample>(id_clima)));
        ui.label(format!(
            "Mundo agora: {hora:05.2} h, dia {dia:.0}, {anos:.2} anos"
        ));
        if let Some(c) = clima {
            ui.label(format!(
                "No foco do viewport: {:.1} °C, umidade {:.0}%, chuva {:.1} mm/h, vento {:.1} m/s, nuvens {:.0}%",
                c.temperatura,
                c.umidade_relativa * 100.0,
                c.precipitacao,
                c.vento.length(),
                c.nuvens * 100.0
            ));
        }
        ui.separator();
        if self.ui.ambiente.is_none() {
            self.ui.ambiente = Some(cena_amb.clone());
        }
        egui::CollapsingHeader::new("Ambiente da cena")
            .id_salt("ambiente")
            .default_open(true)
            .show(ui, |ui| {
                let mut aplicar = false;
                let mut descartar = false;
                if let Some(a) = &mut self.ui.ambiente {
                    editar_ambiente(ui, a);
                    let mudou = *a != cena_amb;
                    ui.horizontal(|ui| {
                        aplicar = ui
                            .add_enabled(mudou, egui::Button::new("Aplicar"))
                            .clicked();
                        descartar = ui
                            .add_enabled(mudou, egui::Button::new("Descartar"))
                            .clicked();
                        if ui.button("Predefinição do clima").clicked() {
                            *a = Ambiente::preset(a.clima, a.latitude);
                        }
                    });
                }
                if aplicar && let Some(a) = self.ui.ambiente.clone() {
                    self.fila.push(Comando::Aplicar {
                        ops: vec![SceneOp::DefinirAmbiente { ambiente: a }],
                        selecionar: Vec::new(),
                    });
                }
                if descartar {
                    self.ui.ambiente = Some(cena_amb.clone());
                }
            });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label("Nova fonte no foco:");
            for (t, n) in [
                (TipoNovo::Nuvem, "nuvem"),
                (TipoNovo::Nascente, "nascente"),
                (TipoNovo::Vento, "vento"),
                (TipoNovo::Temperatura, "temperatura"),
                (TipoNovo::Ignicao, "ignição"),
            ] {
                if ui.button(n).clicked()
                    && let Err(e) = self.adicionar(t, None, None)
                {
                    self.avisar_erro(e);
                }
            }
        });
        if fontes.is_empty() {
            ui.label("A cena não tem fontes de clima.");
        }
        for (id, nome, fonte, t) in fontes {
            let chave = egui::Id::unique(("fonte-edicao", &id));
            let mut edicao: SourceDef = ui
                .data(|d| d.get_temp(chave))
                .unwrap_or_else(|| fonte.clone());
            let selecionada = self.modelo.selecao_principal().as_deref() == Some(id.as_str());
            egui::CollapsingHeader::new(format!(
                "{} · {} ({id})",
                fonte.name(),
                if nome.is_empty() { &id } else { &nome }
            ))
            .id_salt(("fonte", &id))
            .default_open(selecionada)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.small_button("selecionar").clicked() {
                        self.modelo.selecionar(vec![id.clone()]);
                    }
                    ui.label(format!(
                        "em ({:.1}, {:.1}, {:.1})",
                        t.translation.x, t.translation.y, t.translation.z
                    ));
                });
                editor_fonte(ui, &id, &mut edicao);
                let mudou = edicao != fonte;
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(mudou, egui::Button::new("Aplicar"))
                        .clicked()
                    {
                        self.fila.push(Comando::Aplicar {
                            ops: vec![SceneOp::Fonte {
                                id: Some(id.clone()),
                                fonte: edicao.clone(),
                                transform: t,
                            }],
                            selecionar: Vec::new(),
                        });
                    }
                    if ui
                        .add_enabled(mudou, egui::Button::new("Descartar"))
                        .clicked()
                    {
                        edicao = fonte.clone();
                    }
                    if ui.button("Remover").clicked() {
                        self.fila.push(Comando::Aplicar {
                            ops: vec![SceneOp::RemoverEntidade { id: id.clone() }],
                            selecionar: Vec::new(),
                        });
                    }
                });
            });
            if edicao != fonte {
                ui.data_mut(|d| d.insert_temp(chave, edicao));
            } else {
                ui.data_mut(|d| d.remove::<SourceDef>(chave));
            }
        }
    }
}

fn editar_ambiente(ui: &mut egui::Ui, a: &mut Ambiente) {
    egui::Grid::new("ambiente-grade")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            ui.label("hora inicial");
            ui.add(egui::Slider::new(&mut a.hora_inicial, 0.0..=24.0).suffix(" h"));
            ui.end_row();
            ui.label("dia do ano");
            ui.add(egui::Slider::new(&mut a.dia_do_ano, 0.0..=365.0));
            ui.end_row();
            ui.label("ano inicial");
            ui.add(egui::DragValue::new(&mut a.ano_inicial));
            ui.end_row();
            ui.label("latitude");
            ui.add(egui::Slider::new(&mut a.latitude, -90.0..=90.0).suffix("°"));
            ui.end_row();
            ui.label("clima");
            egui::ComboBox::from_id_salt("clima")
                .selected_text(CLIMAS.iter().find(|c| c.0 == a.clima).map_or("?", |c| c.1))
                .show_ui(ui, |ui| {
                    for (c, n) in CLIMAS {
                        ui.selectable_value(&mut a.clima, c, n);
                    }
                });
            ui.end_row();
            ui.label("temperatura média");
            ui.add(
                egui::DragValue::new(&mut a.temperatura_media)
                    .speed(0.1)
                    .suffix(" °C"),
            );
            ui.end_row();
            ui.label("amplitude diária");
            ui.add(
                egui::DragValue::new(&mut a.amplitude_diaria)
                    .speed(0.1)
                    .range(0.0..=60.0)
                    .suffix(" °C"),
            );
            ui.end_row();
            ui.label("amplitude sazonal");
            ui.add(
                egui::DragValue::new(&mut a.amplitude_sazonal)
                    .speed(0.1)
                    .range(0.0..=60.0)
                    .suffix(" °C"),
            );
            ui.end_row();
            ui.label("umidade base");
            ui.add(egui::Slider::new(&mut a.umidade_base, 0.0..=1.0));
            ui.end_row();
            ui.label("vento: direção");
            valor::vec3(ui, &mut a.vento.direcao, 0.02);
            ui.end_row();
            ui.label("vento: velocidade");
            ui.add(
                egui::DragValue::new(&mut a.vento.velocidade)
                    .speed(0.1)
                    .range(0.0..=80.0)
                    .suffix(" m/s"),
            );
            ui.end_row();
            ui.label("vento: rajadas");
            ui.add(
                egui::DragValue::new(&mut a.vento.rajada)
                    .speed(0.1)
                    .range(0.0..=40.0)
                    .suffix(" m/s"),
            );
            ui.end_row();
            ui.label("aceleração do tempo");
            ui.add(
                egui::DragValue::new(&mut a.aceleracao_tempo)
                    .speed(0.5)
                    .range(0.0..=1.0e7)
                    .prefix("×"),
            );
            ui.end_row();
        });
    let _ = Vec2::ZERO;
}
