//! Logs da engine e do editor (buffer `api::LogBuffer`): nível mínimo, filtro por texto,
//! seguir o fim e limpar.

use crate::app::EditorApp;
use api::{LogBuffer, LogLevel};
use egui::Color32;

fn cor(n: LogLevel) -> Color32 {
    match n {
        LogLevel::Trace => Color32::from_gray(110),
        LogLevel::Debug => Color32::from_gray(150),
        LogLevel::Info => Color32::from_gray(210),
        LogLevel::Warn => Color32::from_rgb(240, 190, 90),
        LogLevel::Error => Color32::from_rgb(240, 110, 100),
    }
}

fn horario(ms: i64) -> String {
    let s = (ms / 1000).rem_euclid(86_400);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        (s / 60) % 60,
        s % 60,
        ms.rem_euclid(1000)
    )
}

impl EditorApp {
    /// Painel de logs.
    pub(crate) fn painel_logs(&mut self, ui: &mut egui::Ui) {
        let buffer = self
            .sessao
            .as_ref()
            .map(|s| s.handle.logs())
            .unwrap_or_else(LogBuffer::global);
        let minimo = self.ui.nivel_logs.unwrap_or(LogLevel::Info);
        ui.horizontal(|ui| {
            ui.label("nível:");
            for n in [
                LogLevel::Debug,
                LogLevel::Info,
                LogLevel::Warn,
                LogLevel::Error,
            ] {
                if ui.selectable_label(minimo == n, n.as_str()).clicked() {
                    self.ui.nivel_logs = Some(n);
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.ui.filtro_logs)
                    .hint_text("filtrar")
                    .desired_width(160.0),
            );
            ui.checkbox(&mut self.ui.logs_seguir, "seguir");
            if ui.button("Limpar").clicked() {
                buffer.clear();
            }
            ui.label(format!("{} linhas", buffer.len()));
        });
        let filtro = self.ui.filtro_logs.trim().to_lowercase();
        for l in buffer.lines(600, minimo) {
            if !filtro.is_empty()
                && !l.mensagem.to_lowercase().contains(&filtro)
                && !l.origem.to_lowercase().contains(&filtro)
            {
                continue;
            }
            ui.label(
                egui::RichText::new(format!(
                    "{} {:5} [{}] {}",
                    horario(l.horario_ms),
                    l.nivel.as_str(),
                    l.origem,
                    l.mensagem
                ))
                .monospace()
                .size(11.5)
                .color(cor(l.nivel)),
            );
        }
    }
}
