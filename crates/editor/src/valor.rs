//! Editor genérico de `world::Value` (o "kind" das entidades, parâmetros de geradores,
//! propriedades de marcadores): árvore com mapas, listas e escalares editáveis, troca de tipo,
//! acrescentar e remover itens, e o modo texto em RON.

use egui::Ui;
use glam::Vec3;
use world::{Value, ValueMap};

/// Nomes dos tipos de valor, na ordem do seletor.
const TIPOS: [&str; 7] = ["bool", "int", "float", "texto", "vec3", "lista", "mapa"];

fn tipo_de(v: &Value) -> usize {
    match v {
        Value::Bool(_) => 0,
        Value::Int(_) => 1,
        Value::Float(_) => 2,
        Value::Text(_) => 3,
        Value::Vec3(_) => 4,
        Value::List(_) => 5,
        Value::Map(_) => 6,
    }
}

/// Converte um valor para outro tipo, preservando o que der.
fn converter(v: &Value, tipo: usize) -> Value {
    match tipo {
        0 => Value::Bool(v.truthy()),
        1 => Value::Int(v.as_f64().map_or(0, |f| f.round() as i64)),
        2 => Value::Float(v.as_f64().unwrap_or(0.0)),
        3 => Value::Text(match v {
            Value::Text(s) => s.clone(),
            outro => outro.to_ron(),
        }),
        4 => Value::Vec3(v.as_vec3().unwrap_or(Vec3::ZERO)),
        5 => Value::List(match v {
            Value::List(l) => l.clone(),
            outro => vec![outro.clone()],
        }),
        _ => Value::Map(match v {
            Value::Map(m) => m.clone(),
            _ => ValueMap::new(),
        }),
    }
}

/// Valor resumido numa linha (cabeçalhos de mapas e listas).
pub fn resumo(v: &Value) -> String {
    match v {
        Value::Map(m) => format!("{{{} campos}}", m.len()),
        Value::List(l) => format!("[{} itens]", l.len()),
        outro => {
            let t = outro.to_ron();
            if t.chars().count() > 40 {
                t.chars().take(40).collect::<String>() + "…"
            } else {
                t
            }
        }
    }
}

fn seletor_tipo(ui: &mut Ui, id: egui::Id, v: &mut Value) -> bool {
    let atual = tipo_de(v);
    let mut novo = atual;
    egui::ComboBox::from_id_salt(id.with("tipo"))
        .width(58.0)
        .selected_text(TIPOS[atual])
        .show_ui(ui, |ui| {
            for (i, t) in TIPOS.iter().enumerate() {
                ui.selectable_value(&mut novo, i, *t);
            }
        });
    if novo != atual {
        *v = converter(v, novo);
        true
    } else {
        false
    }
}

/// Editor de um escalar (sem o seletor de tipo). Devolve se mudou.
fn escalar(ui: &mut Ui, v: &mut Value) -> bool {
    match v {
        Value::Bool(b) => ui.checkbox(b, "").changed(),
        Value::Int(i) => ui.add(egui::DragValue::new(i).speed(1.0)).changed(),
        Value::Float(f) => ui
            .add(egui::DragValue::new(f).speed(0.01).max_decimals(4))
            .changed(),
        Value::Text(s) => ui
            .add(egui::TextEdit::singleline(s).desired_width(160.0))
            .changed(),
        Value::Vec3(p) => vec3(ui, p, 0.01),
        _ => false,
    }
}

/// Três campos arrastáveis para um vetor. Devolve se mudou.
pub fn vec3(ui: &mut Ui, p: &mut Vec3, velocidade: f64) -> bool {
    let mut mudou = false;
    ui.horizontal(|ui| {
        for (rotulo, c) in [("x", &mut p.x), ("y", &mut p.y), ("z", &mut p.z)] {
            ui.label(rotulo);
            mudou |= ui
                .add(
                    egui::DragValue::new(c)
                        .speed(velocidade)
                        .max_decimals(3)
                        .min_decimals(2),
                )
                .changed();
        }
    });
    mudou
}

/// Editor recursivo. `id` identifica o valor (estado dos cabeçalhos e campos novos).
pub fn editor(ui: &mut Ui, id: egui::Id, rotulo: &str, v: &mut Value) -> bool {
    let mut mudou = false;
    match v {
        Value::Map(_) | Value::List(_) => {
            let cab = egui::CollapsingHeader::new(format!("{rotulo}  {}", resumo(v)))
                .id_salt(id)
                .default_open(rotulo.is_empty() || rotulo == "kind")
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("tipo");
                        mudou |= seletor_tipo(ui, id, v);
                    });
                    match v {
                        Value::Map(m) => mudou |= mapa(ui, id, m),
                        Value::List(l) => mudou |= lista(ui, id, l),
                        _ => {}
                    }
                });
            let _ = cab;
        }
        _ => {
            ui.horizontal(|ui| {
                if !rotulo.is_empty() {
                    ui.label(rotulo);
                }
                mudou |= escalar(ui, v);
                mudou |= seletor_tipo(ui, id, v);
            });
        }
    }
    mudou
}

fn mapa(ui: &mut Ui, id: egui::Id, m: &mut ValueMap) -> bool {
    let mut mudou = false;
    let mut remover = None;
    for (k, valor) in m.iter_mut() {
        ui.horizontal_top(|ui| {
            if ui
                .small_button("x")
                .on_hover_text(format!("remover '{k}'"))
                .clicked()
            {
                remover = Some(k.clone());
            }
            ui.vertical(|ui| {
                mudou |= editor(ui, id.with(k.as_str()), k, valor);
            });
        });
    }
    if let Some(k) = remover {
        m.remove(&k);
        mudou = true;
    }
    let chave_id = id.with("nova-chave");
    let mut nova: String = ui.data_mut(|d| d.get_temp(chave_id).unwrap_or_default());
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut nova)
                .hint_text("novo campo")
                .desired_width(110.0),
        );
        if ui.small_button("+ campo").clicked() && !nova.trim().is_empty() {
            m.entry(nova.trim().to_string())
                .or_insert(Value::Float(0.0));
            nova.clear();
            mudou = true;
        }
    });
    ui.data_mut(|d| d.insert_temp(chave_id, nova));
    mudou
}

fn lista(ui: &mut Ui, id: egui::Id, l: &mut Vec<Value>) -> bool {
    let mut mudou = false;
    let mut remover = None;
    for (i, valor) in l.iter_mut().enumerate() {
        ui.horizontal_top(|ui| {
            if ui.small_button("x").clicked() {
                remover = Some(i);
            }
            ui.vertical(|ui| {
                mudou |= editor(ui, id.with(i), &format!("[{i}]"), valor);
            });
        });
    }
    if let Some(i) = remover {
        l.remove(i);
        mudou = true;
    }
    if ui.small_button("+ item").clicked() {
        let novo = l.last().cloned().unwrap_or(Value::Float(0.0));
        l.push(novo);
        mudou = true;
    }
    mudou
}

/// Estado do modo texto (RON) de um valor.
#[derive(Clone, Debug, Default)]
pub struct TextoRon {
    /// Texto em edição.
    pub texto: String,
    /// Erro da última leitura.
    pub erro: Option<String>,
}

/// Editor em texto RON: devolve o valor lido quando o usuário clica em "Ler".
pub fn editor_ron(ui: &mut Ui, estado: &mut TextoRon) -> Option<Value> {
    ui.add(
        egui::TextEdit::multiline(&mut estado.texto)
            .font(egui::TextStyle::Monospace)
            .desired_rows(8)
            .desired_width(f32::INFINITY),
    );
    let mut lido = None;
    ui.horizontal(|ui| {
        if ui.button("Ler RON").clicked() {
            match Value::from_ron(&estado.texto) {
                Ok(v) => {
                    estado.erro = None;
                    lido = Some(v);
                }
                Err(e) => estado.erro = Some(e.to_string()),
            }
        }
    });
    if let Some(e) = &estado.erro {
        ui.colored_label(egui::Color32::from_rgb(230, 90, 90), e);
    }
    lido
}
