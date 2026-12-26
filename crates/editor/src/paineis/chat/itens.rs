//! Blocos da conversa: falas, cartões de ferramenta e de asset, avisos e verificação.

use super::imagens::Imagens;
use super::{AMARELO, VERDE, VERMELHO, milhar};
use egui::{Color32, RichText, Ui};
use estudio::{EstadoItem, Item, TipoItem};
use serde_json::Value;

/// Maior texto de resultado mostrado, em caracteres (o inteiro fica no registro).
const RESULTADO_MAX: usize = 6000;

fn estado(e: EstadoItem) -> (&'static str, Color32) {
    match e {
        EstadoItem::Rodando => ("rodando", AMARELO),
        EstadoItem::Ok => ("ok", VERDE),
        EstadoItem::Erro => ("erro", VERMELHO),
        EstadoItem::Recusada => ("recusada", AMARELO),
        EstadoItem::Cancelada => ("cancelada", Color32::GRAY),
    }
}

fn texto(ui: &mut Ui, t: &str) {
    ui.add(egui::Label::new(t).wrap().selectable(true));
}

pub(super) fn mostrar(ui: &mut Ui, item: &Item, imagens: &mut Imagens) {
    ui.push_id(item.id, |ui| match &item.tipo {
        TipoItem::Usuario { texto: t } => {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.strong("Você");
                texto(ui, t);
                galeria(ui, item, imagens, 90.0);
            });
        }
        TipoItem::Assistente {
            texto: t,
            pensamento,
            origem,
            custo,
            uso,
        } => {
            if !pensamento.is_empty() {
                egui::CollapsingHeader::new(RichText::new("raciocínio").weak())
                    .id_salt("pensamento")
                    .show(ui, |ui| texto(ui, pensamento));
            }
            if !t.is_empty() {
                texto(ui, t);
            }
            if let Some(o) = origem {
                ui.label(
                    RichText::new(format!(
                        "{o} · {custo} · {} tokens",
                        milhar(uso.cobraveis())
                    ))
                    .small()
                    .weak(),
                );
            }
        }
        TipoItem::Ferramenta {
            nome,
            argumentos,
            estado: e,
            resultado,
            progresso,
            ms,
        } => {
            let (rotulo, cor) = estado(*e);
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    if *e == EstadoItem::Rodando {
                        ui.spinner();
                    }
                    ui.strong(nome);
                    ui.colored_label(cor, rotulo);
                    if *ms > 0 {
                        ui.weak(format!("{:.1} s", *ms as f64 / 1000.0));
                    }
                    if !progresso.is_empty() {
                        ui.weak(progresso);
                    }
                });
                if matches!(e, EstadoItem::Erro | EstadoItem::Recusada)
                    && let Some(l) = resultado.lines().next()
                {
                    ui.colored_label(cor, l);
                }
                galeria(ui, item, imagens, 160.0);
                egui::CollapsingHeader::new(RichText::new("detalhes").weak())
                    .id_salt("detalhes")
                    .show(ui, |ui| {
                        ui.weak("argumentos");
                        ui.add(egui::Label::new(RichText::new(argumentos).monospace()).wrap());
                        if !resultado.is_empty() {
                            ui.weak("resultado");
                            let curto: String = resultado.chars().take(RESULTADO_MAX).collect();
                            texto(ui, &curto);
                            if curto.len() < resultado.len() {
                                ui.weak("(continua no registro da conversa)");
                            }
                        }
                    });
            });
        }
        TipoItem::Tarefa {
            titulo,
            estado: e,
            fracao,
            mensagem,
            dados,
            ..
        } => asset(ui, item, imagens, (titulo, *e, *fracao, mensagem, dados)),
        TipoItem::Aviso { texto: t, grave } => {
            ui.colored_label(if *grave { VERMELHO } else { AMARELO }, t);
        }
        TipoItem::Verificacao(r) => {
            ui.group(|ui| {
                ui.set_width(ui.available_width());
                let (t, cor) = if r.aprovado() {
                    ("Jogo aprovado na verificação", VERDE)
                } else if r.interrompida {
                    ("Verificação interrompida", AMARELO)
                } else {
                    ("O jogo ainda não passou na verificação", VERMELHO)
                };
                ui.label(RichText::new(t).strong().color(cor));
                for c in &r.criterios {
                    let (m, cor) = if c.ok {
                        ("ok", VERDE)
                    } else {
                        ("falhou", VERMELHO)
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(cor, m);
                        ui.label(&c.titulo);
                        ui.weak(c.detalhe.lines().next().unwrap_or_default())
                            .on_hover_text(&c.detalhe);
                    });
                }
                galeria(ui, item, imagens, 160.0);
            });
        }
    });
    ui.add_space(4.0);
}

fn asset(
    ui: &mut Ui,
    item: &Item,
    imagens: &mut Imagens,
    (titulo, e, fracao, mensagem, dados): (&str, EstadoItem, f32, &str, &Value),
) {
    let (rotulo, cor) = estado(e);
    let campo = |k: &str| dados[k].as_str().filter(|s| !s.is_empty());
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.strong(titulo);
            ui.colored_label(cor, rotulo);
            if let Some(a) = campo("arquivo") {
                ui.monospace(a);
            }
        });
        if e == EstadoItem::Rodando {
            ui.add(egui::ProgressBar::new(fracao).text(mensagem));
            if let Some(d) = dados["pedido"]["descricao"].as_str() {
                ui.weak(d);
            }
        } else if e != EstadoItem::Ok {
            ui.colored_label(cor, mensagem);
        }
        galeria(ui, item, imagens, 160.0);
        let mut partes = Vec::new();
        if let Some(m) = campo("modelo") {
            partes.push(m.to_string());
        }
        match dados["online"].as_bool() {
            Some(true) => partes.push("online".into()),
            Some(false) => partes.push("nesta máquina".into()),
            None => {}
        }
        if e == EstadoItem::Ok && campo("arquivo").is_some() {
            partes.push(match dados["custo_usd"].as_f64() {
                Some(v) => format!("US$ {v:.4}"),
                None => "custo não informado".into(),
            });
        }
        if let Some(l) = campo("licenca") {
            partes.push(format!("licença {l}"));
        }
        if !partes.is_empty() {
            ui.label(RichText::new(partes.join(" · ")).small().weak());
        }
        if let Some(r) = campo("restricao") {
            ui.colored_label(AMARELO, format!("Atenção à licença: {r}"));
        }
    });
}

fn galeria(ui: &mut Ui, item: &Item, imagens: &mut Imagens, altura: f32) {
    if item.imagens.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for c in &item.imagens {
            imagens.arquivo(ui, c, altura);
        }
    });
}
