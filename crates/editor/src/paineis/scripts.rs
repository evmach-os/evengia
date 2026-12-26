//! Scripts C#: estado reportado pelo host (`evengia-scripthost`), scripts carregados, recargas e
//! diagnósticos de compilação clicáveis (abrem o arquivo na linha no VS Code, ou no programa
//! padrão do sistema).

use crate::app::EditorApp;
use crate::ferramentas::deteccao::comando_sem_janela;
use std::path::Path;

/// Abre um arquivo na linha (VS Code se houver; senão o programa padrão).
fn abrir_arquivo(caminho: &Path, linha: u32, coluna: u32) -> Result<(), String> {
    if let Ok(code) = which::which("code") {
        let mut c = comando_sem_janela(&code);
        c.arg("-g").arg(format!(
            "{}:{}:{}",
            caminho.display(),
            linha.max(1),
            coluna.max(1)
        ));
        return c.spawn().map(|_| ()).map_err(|e| e.to_string());
    }
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]).arg(caminho);
        c.spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(caminho)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

impl EditorApp {
    /// Painel dos scripts.
    pub(crate) fn painel_scripts(&mut self, ui: &mut egui::Ui) {
        let (Some(d), Some(s)) = (&self.dados, &self.sessao) else {
            return;
        };
        let st = d.scripts.clone();
        let pid = d.host_pid;
        let projeto = s.projeto.clone();
        let grpc = s.grpc.as_ref().map(|g| g.uri());
        ui.label(format!(
            "API gRPC: {}",
            grpc.as_deref()
                .unwrap_or("desligada (scripts indisponíveis)")
        ));
        if let Some(m) = &s.modbridge {
            ui.label(format!("ModBridge (Control API): {}", m.uri()));
        }
        ui.label(format!(
            "host: {} · estado: {} · pid {}",
            if st.host.is_empty() { "-" } else { &st.host },
            if st.estado.is_empty() {
                "sem notícia"
            } else {
                &st.estado
            },
            pid.map_or("-".to_string(), |p| p.to_string())
        ));
        ui.label(format!(
            "{} script(s) · última recarga {} ms · {} recarga(s)",
            st.scripts.len(),
            st.ultima_recarga_ms,
            st.recargas
        ));
        if !st.scripts.is_empty() {
            egui::CollapsingHeader::new("Scripts carregados")
                .id_salt("scripts-carregados")
                .show(ui, |ui| {
                    for x in &st.scripts {
                        ui.label(x);
                    }
                });
        }
        ui.separator();
        let erros = st
            .diagnosticos
            .iter()
            .filter(|x| x.severidade == "error")
            .count();
        ui.label(format!(
            "Diagnósticos: {} ({erros} erro(s))",
            st.diagnosticos.len()
        ));
        if st.diagnosticos.is_empty() {
            ui.label("Nenhum diagnóstico.");
        }
        let mut abrir = None;
        for x in &st.diagnosticos {
            let cor = match x.severidade.as_str() {
                "error" => egui::Color32::from_rgb(240, 110, 100),
                "warning" => egui::Color32::from_rgb(240, 190, 90),
                _ => egui::Color32::from_gray(180),
            };
            let r = ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "{}({},{}): {} {}: {}",
                        x.arquivo, x.linha, x.coluna, x.severidade, x.codigo, x.mensagem
                    ))
                    .monospace()
                    .color(cor),
                )
                .sense(egui::Sense::click()),
            );
            if r.on_hover_text("clique para abrir o arquivo na linha")
                .clicked()
            {
                abrir = Some((x.arquivo.clone(), x.linha, x.coluna));
            }
        }
        if let Some((arq, l, c)) = abrir {
            let p = Path::new(&arq);
            let caminho = if p.is_absolute() {
                p.to_path_buf()
            } else {
                projeto.join(arq.replace('\\', "/"))
            };
            match abrir_arquivo(&caminho, l, c) {
                Ok(()) => self.avisar(format!("abrindo {}:{l}", caminho.display())),
                Err(e) => {
                    self.avisar_erro(format!("não foi possível abrir {}: {e}", caminho.display()))
                }
            }
        }
    }
}
