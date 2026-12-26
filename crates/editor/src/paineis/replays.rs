//! Snapshots e replays: salvar e carregar snapshots nomeados, gravar replay, listar os replays
//! do projeto (inclusive as partidas do teste automático), reproduzir conferindo os hashes e
//! abrir no editor para reproduzir passo a passo.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::versoes::snapshot_nao_abre;
use std::path::{Path, PathBuf};

/// Pastas do projeto onde procurar replays (gravações, teste automático de fases).
const PASTAS_REPLAYS: [&str; 4] = [
    ".evengia/replays",
    ".evengia/playtest",
    ".evengia/testes",
    "replays",
];

fn procurar_replays(raiz: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for rel in PASTAS_REPLAYS {
        let mut pilha = vec![raiz.join(rel)];
        while let Some(p) = pilha.pop() {
            let Ok(it) = std::fs::read_dir(&p) else {
                continue;
            };
            for e in it.filter_map(Result::ok) {
                let c = e.path();
                if c.is_dir() {
                    pilha.push(c);
                } else if c.extension().is_some_and(|x| x == "evreplay") {
                    v.push(c);
                }
            }
        }
    }
    v.sort_by_key(|p| {
        std::cmp::Reverse(
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH),
        )
    });
    v
}

impl EditorApp {
    /// Painel de snapshots e replays.
    pub(crate) fn painel_replays(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.sessao else {
            return;
        };
        let h = s.handle.clone();
        let raiz = s.projeto.clone();
        if self.ui.snapshots_sujos {
            self.ui.snapshots = Some(
                h.with(|e| e.snapshots())
                    .map(|v| {
                        v.into_iter()
                            .map(|s| {
                                let motivo = snapshot_nao_abre(&s.caminho);
                                (s, motivo)
                            })
                            .collect()
                    })
                    .map_err(|e| e.to_string()),
            );
            self.ui.replays = procurar_replays(&raiz);
            self.ui.snapshots_sujos = false;
        }
        self.painel_replay_passo(ui);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.heading("Snapshots");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.ui.nome_snapshot)
                        .hint_text("nome")
                        .desired_width(140.0),
                );
                if ui.button("Salvar").clicked() {
                    let n = if self.ui.nome_snapshot.trim().is_empty() {
                        format!("snap_{}", self.dados.as_ref().map_or(0, |d| d.passo))
                    } else {
                        self.ui.nome_snapshot.trim().to_string()
                    };
                    self.fila.push(Comando::SalvarSnapshot(n));
                }
                if ui.small_button("recarregar").clicked() {
                    self.ui.snapshots_sujos = true;
                }
            });
            match self.ui.snapshots.clone() {
                Some(Ok(lista)) => {
                    if lista.is_empty() {
                        ui.label("nenhum snapshot salvo");
                    }
                    for (sn, motivo) in lista {
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    motivo.is_none(),
                                    egui::Button::new("Carregar").small(),
                                )
                                .clicked()
                            {
                                self.fila.push(Comando::CarregarSnapshot(sn.nome.clone()));
                            }
                            ui.label(format!(
                                "{} · passo {} · {:.2} anos · {} KiB",
                                sn.nome,
                                sn.passo,
                                sn.anos_mundo,
                                sn.tamanho / 1024
                            ));
                        });
                        if let Some(m) = motivo {
                            ui.colored_label(egui::Color32::from_rgb(240, 190, 90), m);
                        }
                    }
                }
                Some(Err(e)) => {
                    ui.colored_label(egui::Color32::from_rgb(240, 110, 100), e);
                }
                None => {}
            }
            let ui = &mut cols[1];
            ui.heading("Replays");
            let gravando = self.dados.as_ref().is_some_and(|d| d.gravando);
            ui.horizontal(|ui| {
                if gravando {
                    ui.colored_label(egui::Color32::from_rgb(240, 90, 90), "gravando");
                    if ui.button("Parar e salvar").clicked() {
                        self.fila.push(Comando::PararGravacao);
                    }
                } else {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.ui.nome_replay)
                            .hint_text("nome (opcional)")
                            .desired_width(120.0),
                    );
                    if ui.button("Gravar").clicked() {
                        self.fila.push(Comando::GravarReplay(
                            self.ui.nome_replay.trim().to_string(),
                        ));
                    }
                }
                if ui.button("Abrir arquivo...").clicked() {
                    self.dialogo_abrir_replay();
                }
                if ui.small_button("recarregar").clicked() {
                    self.ui.snapshots_sujos = true;
                }
            });
            if self.ui.replays.is_empty() {
                ui.label("nenhum replay no projeto");
            }
            for r in self.ui.replays.clone() {
                let rel = r
                    .strip_prefix(&raiz)
                    .map(|p| p.display().to_string().replace('\\', "/"))
                    .unwrap_or_else(|_| r.display().to_string());
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Passo a passo")
                        .on_hover_text("Abrir no editor e reproduzir passo a passo")
                        .clicked()
                    {
                        self.fila.push(Comando::AbrirReplay(r.clone()));
                    }
                    if ui
                        .small_button("Conferir")
                        .on_hover_text("Reproduzir inteiro conferindo os hashes")
                        .clicked()
                    {
                        self.fila.push(Comando::ReproduzirReplay(rel.clone()));
                    }
                    let teste = rel.contains("playtest") || rel.contains("testes");
                    ui.label(format!(
                        "{}{rel}",
                        if teste { "[teste automático] " } else { "" }
                    ));
                });
            }
        });
    }

    fn painel_replay_passo(&mut self, ui: &mut egui::Ui) {
        let Some(r) = &self.replay else {
            return;
        };
        let passo = self.dados.as_ref().map_or(0, |d| d.passo);
        let (ini, fim) = (r.passo_inicial, r.passo_final());
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!(
                    "Replay passo a passo: {}",
                    r.caminho.file_name().unwrap_or_default().to_string_lossy()
                ));
                ui.label(format!(
                    "seed {} · cena {} · passo {passo} de {ini}..{fim}",
                    r.seed, r.cena
                ));
            });
            let progresso = if fim > ini {
                (passo.saturating_sub(ini)) as f32 / (fim - ini) as f32
            } else {
                1.0
            };
            ui.add(egui::ProgressBar::new(progresso.clamp(0.0, 1.0)).show_percentage());
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut self.ui.passos_replay)
                        .range(1..=100000)
                        .prefix("passos "),
                );
                if ui.button("Avançar").clicked() {
                    self.fila
                        .push(Comando::AvancarReplay(self.ui.passos_replay));
                }
                if ui.button("+1").clicked() {
                    self.fila.push(Comando::AvancarReplay(1));
                }
                if ui.button("+60").clicked() {
                    self.fila.push(Comando::AvancarReplay(60));
                }
                if ui.button("Até o fim").clicked() {
                    self.fila
                        .push(Comando::AvancarReplay(fim.saturating_sub(passo) as u32));
                }
                if ui.button("Voltar 1").clicked() {
                    self.fila.push(Comando::Voltar(1));
                }
                if ui.button("Fechar").clicked() {
                    self.fila.push(Comando::FecharReplay);
                }
            });
            for m in r.outra_fisica.iter().chain(&r.outro_motor) {
                ui.colored_label(egui::Color32::from_rgb(240, 190, 90), m);
            }
            match r.divergencia {
                Some((p, a, b)) => {
                    ui.colored_label(
                        egui::Color32::from_rgb(240, 110, 100),
                        format!("divergiu no passo {p}: esperado {a:016x}, obtido {b:016x}"),
                    );
                }
                None => {
                    ui.label(format!(
                        "{} hash(es) conferido(s), sem divergência{}",
                        r.conferidos,
                        if passo >= fim {
                            format!(" · hash final gravado {:016x}", r.hash_final)
                        } else {
                            String::new()
                        }
                    ));
                }
            }
            let entradas: Vec<String> = r
                .entradas_do_passo(passo)
                .map(|e| format!("{e:?}"))
                .collect();
            if !r.ultimas_entradas.is_empty() {
                ui.label(format!(
                    "entradas aplicadas no último avanço: {}",
                    r.ultimas_entradas.len()
                ));
                for e in r.ultimas_entradas.iter().take(6) {
                    ui.label(egui::RichText::new(e).monospace().small());
                }
            }
            if !entradas.is_empty() {
                ui.label(format!("próximo passo tem {} entrada(s)", entradas.len()));
            }
        });
        ui.separator();
    }
}
