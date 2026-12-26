//! Linha do tempo: tocar, pausar, avançar quadro a quadro, velocidade, ritmo da simulação
//! (adaptativo ou passo fixo, com as métricas dos ritmos), voltar no tempo pelo anel de
//! snapshots da engine (slider), relógio do mundo e eras (acelerar N anos com snapshot e abrir o
//! mundo em qualquer ponto da história simulada).
//!
//! Voltar no tempo volta a simulação, não as edições de cena: as operações feitas na cena
//! autoral (editor, MCP, IA, desfazer/refazer) no passo alcançado ou depois — inclusive com a
//! simulação parada — são aplicadas de novo no estado restaurado (`api::Engine::rewind`).

use crate::app::EditorApp;
use crate::comandos::Comando;
use api::engine::{RhythmMetrics, Ritmo};
use world::ritmo::{DT_MAX_MS, DT_MIN_MS, PREDEFINICOES_MS};

/// Texto curto do ritmo (`adaptativo`, `fixo 50 ms`, `fixo (passo da cena)`).
pub(crate) fn texto_ritmo(r: Ritmo) -> String {
    match r {
        Ritmo::Adaptativo => "adaptativo".into(),
        Ritmo::Fixo(dt) if dt > 0.0 => format!("fixo {:.1} ms", dt * 1000.0),
        Ritmo::Fixo(_) => "fixo (passo da cena)".into(),
    }
}

/// Ritmo pelo nome: `adaptativo`, `cena` (= `Fixo(0)`), `fixo` (passo da cena) ou `fixo:<ms>`
/// (ex.: `fixo:100`).
pub(crate) fn ritmo_por_nome(s: &str) -> Option<Ritmo> {
    let t = s.trim().to_lowercase();
    match t.as_str() {
        "adaptativo" | "auto" => Some(Ritmo::Adaptativo),
        "cena" | "fixo" => Some(Ritmo::Fixo(0.0)),
        _ => {
            let ms: f32 = t
                .strip_prefix("fixo:")
                .or_else(|| t.strip_prefix("fixo "))?
                .trim()
                .trim_end_matches("ms")
                .trim()
                .replace(',', ".")
                .parse()
                .ok()?;
            (ms.is_finite() && ms > 0.0)
                .then(|| Ritmo::Fixo(ms.clamp(DT_MIN_MS, DT_MAX_MS) / 1000.0))
        }
    }
}

/// Linhas das métricas dos ritmos (painel do editor e sobreposição de desempenho).
pub(crate) fn linhas_ritmo(m: &RhythmMetrics) -> Vec<String> {
    let passo = match m.predefinicao {
        Some(_) => format!("{:.0} ms (predefinição)", m.dt_ms),
        None => format!("{:.1} ms (livre)", m.dt_ms),
    };
    let mut v = vec![
        format!(
            "ritmo {} · passo {passo} · {} subpasso(s)",
            texto_ritmo(m.modo),
            m.subpassos
        ),
        format!(
            "custo do passo p50 {:.2} ms · p99 {:.2} ms · carga {:.0}% · {:.0} passos/s",
            m.custo_p50_ms,
            m.custo_p99_ms,
            m.carga * 100.0,
            m.passos_por_s
        ),
        format!(
            "latência das entradas: média {:.1} ms · máx {:.1} ms · {} troca(s) de passo{}",
            m.latencia_entrada_ms,
            m.latencia_entrada_max_ms,
            m.trocas,
            m.alvo_ms
                .map(|a| format!(" · alvo {a:.1} ms"))
                .unwrap_or_default()
        ),
    ];
    if let Some(s) = &m.salvamento {
        v.push(format!(
            "salvamento automático: {} gravado(s), {} pulado(s){}",
            s.salvos,
            s.pulados,
            s.erro
                .as_ref()
                .map(|e| format!(" · erro: {e}"))
                .unwrap_or_default()
        ));
    }
    v
}

impl EditorApp {
    /// Painel da linha do tempo.
    pub(crate) fn painel_linha_tempo(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let (tocando, passo, tempo, vel, dt) = (d.tocando, d.passo, d.tempo_s, d.velocidade, d.dt);
        let rewind = d.rewind.clone();
        let (hora, dia, anos) = (d.hora, d.dia, d.anos);
        ui.horizontal(|ui| {
            if ui
                .button(if tocando { "Pausar" } else { "Tocar" })
                .clicked()
            {
                self.fila.push(Comando::AlternarTocar);
            }
            if ui.button("Passo").clicked() {
                self.fila.push(Comando::Passo(1));
            }
            if ui.button("+10 passos").clicked() {
                self.fila.push(Comando::Passo(10));
            }
            if ui.button("Voltar 1 passo").clicked() {
                self.fila.push(Comando::Voltar(1));
            }
            if ui.button("Voltar 1 s").clicked() {
                self.fila
                    .push(Comando::Voltar((1.0 / dt.max(1e-6)).round() as u32));
            }
            if ui.button("Reiniciar").clicked() {
                self.fila.push(Comando::Reiniciar);
            }
            ui.separator();
            ui.label(format!(
                "passo {passo} · {tempo:.2} s · dt {:.2} ms · ×{vel:.2}",
                dt * 1000.0
            ));
        });
        ui.horizontal(|ui| {
            ui.label("velocidade:");
            for v in [0.1f32, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0] {
                if ui
                    .selectable_label((vel - v).abs() < 1e-3, format!("×{v}"))
                    .clicked()
                {
                    self.fila.push(Comando::Velocidade(v));
                }
            }
        });
        self.ui_ritmo(ui);
        ui.separator();
        // Voltar no tempo pelo anel.
        match (rewind.first().copied(), rewind.last().copied()) {
            (Some(min), Some(_)) if passo > min => {
                let mut alvo = self.ui.alvo_voltar.unwrap_or(passo).clamp(min, passo);
                ui.horizontal(|ui| {
                    ui.label("voltar no tempo:");
                    let r = ui.add(
                        egui::Slider::new(&mut alvo, min..=passo)
                            .text("passo")
                            .clamping(egui::SliderClamping::Always),
                    );
                    if r.dragged() || r.has_focus() {
                        self.ui.alvo_voltar = Some(alvo);
                    }
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        if alvo < passo {
                            self.fila.push(Comando::VoltarAte(alvo));
                        }
                        self.ui.alvo_voltar = None;
                    }
                });
                ui.label(
                    egui::RichText::new(format!(
                        "anel com {} snapshots, do passo {min} ao {} ({:.1} s guardados)",
                        rewind.len(),
                        rewind.last().copied().unwrap_or(min),
                        (passo - min) as f64 * dt
                    ))
                    .small()
                    .weak(),
                )
                .on_hover_text(
                    "Voltar no tempo volta a simulação, não as edições: o que foi feito na cena \
                     (editor, Claude, IA, desfazer/refazer) no passo alcançado ou depois, mesmo \
                     com a simulação parada, é aplicado de novo no estado restaurado. Ações do \
                     jogo depois do ponto são descartadas.",
                );
            }
            _ => {
                ui.label("voltar no tempo: toque a simulação para encher o anel de snapshots.");
            }
        }
        ui.separator();
        ui.label(format!(
            "relógio do mundo: {hora:05.2} h · dia {dia:.0} · {anos:.3} anos"
        ));
        ui.horizontal(|ui| {
            ui.label("acelerar eras:");
            ui.add(
                egui::DragValue::new(&mut self.ui.anos_eras)
                    .range(0.01..=1.0e6)
                    .speed(1.0)
                    .suffix(" anos"),
            );
            ui.add(
                egui::TextEdit::singleline(&mut self.ui.snapshot_era)
                    .hint_text("nome do snapshot (opcional)")
                    .desired_width(150.0),
            );
            if ui.button("Acelerar").clicked() {
                let nome = self.ui.snapshot_era.trim().to_string();
                self.fila.push(Comando::AcelerarEras {
                    anos: self.ui.anos_eras,
                    snapshot: (!nome.is_empty()).then_some(nome),
                });
                self.ui.eras = None;
            }
        });
        if self.ui.eras.is_none()
            && let Some(s) = &self.sessao
        {
            let pasta = s.projeto.join(world::timeline::ERAS_DIR);
            self.ui.eras = Some(
                s.handle
                    .with(|e| e.timeline())
                    .map(|v| {
                        v.into_iter()
                            .map(|e| {
                                let motivo =
                                    crate::versoes::snapshot_nao_abre(&pasta.join(&e.arquivo));
                                (e, motivo)
                            })
                            .collect()
                    })
                    .map_err(|e| e.to_string()),
            );
        }
        ui.horizontal(|ui| {
            ui.label("eras gravadas:");
            if ui.small_button("recarregar").clicked() {
                self.ui.eras = None;
            }
        });
        match self.ui.eras.clone() {
            Some(Ok(eras)) if !eras.is_empty() => {
                egui::Grid::new("eras")
                    .striped(true)
                    .num_columns(5)
                    .show(ui, |ui| {
                        ui.label("era");
                        ui.label("anos");
                        ui.label("passo");
                        ui.label("descrição");
                        ui.label("");
                        ui.end_row();
                        for (e, motivo) in eras {
                            ui.label(&e.nome);
                            ui.label(format!("{:.2}", e.anos_mundo));
                            ui.label(e.passo.to_string());
                            ui.label(&e.descricao);
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(motivo.is_none(), egui::Button::new("Abrir"))
                                    .clicked()
                                {
                                    self.fila.push(Comando::AbrirEra(e.nome.clone()));
                                }
                                if let Some(m) = motivo {
                                    ui.colored_label(egui::Color32::from_rgb(240, 190, 90), m);
                                }
                            });
                            ui.end_row();
                        }
                    });
            }
            Some(Ok(_)) => {
                ui.label("nenhuma era gravada (acelere com um nome de snapshot para gravar).");
            }
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::from_rgb(240, 110, 100), e);
            }
            None => {}
        }
    }
}

impl EditorApp {
    /// Ritmo da simulação (adaptativo ou passo fixo) e as métricas dos ritmos.
    fn ui_ritmo(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let m = d.ritmo.clone();
        ui.horizontal(|ui| {
            ui.label("ritmo:");
            let adaptativo = m.modo == Ritmo::Adaptativo;
            if ui
                .selectable_label(adaptativo, "Adaptativo")
                .on_hover_text(
                    "O governador mede o custo dos passos e escolhe o menor passo (100 a 10 ms, \
                     livre abaixo de 10 ms até 2 ms) que cabe com folga no tempo real.",
                )
                .clicked()
                && !adaptativo
            {
                self.fila.push(Comando::Ritmo(Ritmo::Adaptativo));
            }
            // o passo escolhido acompanha o ritmo da engine (roteiros, MCP, outra sessão)
            if self.ui.ritmo_visto != Some(m.modo) || self.ui.ritmo_fixo_ms <= 0.0 {
                self.ui.ritmo_fixo_ms = match m.modo {
                    Ritmo::Fixo(dt) if dt > 0.0 => dt * 1000.0,
                    _ => m.dt_ms,
                };
                self.ui.ritmo_visto = Some(m.modo);
            }
            let fixo = matches!(m.modo, Ritmo::Fixo(_));
            if ui
                .selectable_label(fixo, "Fixo")
                .on_hover_text(
                    "Um passo só, o escolhido ao lado (o quadro interpola entre os passos).",
                )
                .clicked()
            {
                self.fila
                    .push(Comando::Ritmo(Ritmo::Fixo(self.ui.ritmo_fixo_ms / 1000.0)));
            }
            egui::ComboBox::from_id_salt("ritmo_fixo")
                .width(80.0)
                .selected_text(format!("{:.1} ms", self.ui.ritmo_fixo_ms))
                .show_ui(ui, |ui| {
                    for p in PREDEFINICOES_MS {
                        if ui
                            .selectable_label(
                                (self.ui.ritmo_fixo_ms - p).abs() < 0.05,
                                format!("{p:.0} ms"),
                            )
                            .clicked()
                        {
                            self.ui.ritmo_fixo_ms = p;
                            self.fila.push(Comando::Ritmo(Ritmo::Fixo(p / 1000.0)));
                        }
                    }
                });
            let r = ui.add(
                egui::DragValue::new(&mut self.ui.ritmo_fixo_ms)
                    .range(DT_MIN_MS..=DT_MAX_MS)
                    .speed(0.5)
                    .max_decimals(1)
                    .suffix(" ms"),
            );
            if r.drag_stopped() || r.lost_focus() {
                self.fila
                    .push(Comando::Ritmo(Ritmo::Fixo(self.ui.ritmo_fixo_ms / 1000.0)));
            }
        });
        for l in linhas_ritmo(&m) {
            ui.label(egui::RichText::new(l).small().weak());
        }
    }
}
