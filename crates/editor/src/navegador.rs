//! Navegador de pastas e arquivos embutido (abrir projeto, abrir replay, empacotar): caminho
//! editável, subir de nível, unidades do Windows, lista de pastas e arquivos filtrados.

use std::path::{Path, PathBuf};

/// O que o navegador escolhe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alvo {
    /// Uma pasta.
    Pasta,
    /// Um arquivo com uma das extensões (sem o ponto; vazio = qualquer).
    Arquivo(Vec<String>),
}

/// Estado do navegador.
#[derive(Clone, Debug)]
pub struct Navegador {
    /// Pasta mostrada.
    pub pasta: PathBuf,
    /// Caminho digitado.
    pub texto: String,
    /// Alvo.
    pub alvo: Alvo,
    entradas: Vec<(String, PathBuf, bool)>,
    lida: Option<PathBuf>,
    erro: Option<String>,
}

impl Navegador {
    /// Navegador começando em `pasta`.
    pub fn new(pasta: PathBuf, alvo: Alvo) -> Self {
        Self {
            texto: pasta.display().to_string(),
            pasta,
            alvo,
            entradas: Vec::new(),
            lida: None,
            erro: None,
        }
    }

    fn ler(&mut self) {
        if self.lida.as_ref() == Some(&self.pasta) {
            return;
        }
        self.entradas.clear();
        self.erro = None;
        match std::fs::read_dir(&self.pasta) {
            Ok(it) => {
                for e in it.filter_map(Result::ok) {
                    let p = e.path();
                    let nome = e.file_name().to_string_lossy().into_owned();
                    if nome.starts_with('.') && nome != ".evengia" {
                        continue;
                    }
                    let pasta = p.is_dir();
                    let aceito = pasta
                        || match &self.alvo {
                            Alvo::Pasta => false,
                            Alvo::Arquivo(ext) => {
                                ext.is_empty()
                                    || ext.iter().any(|x| nome.ends_with(&format!(".{x}")))
                            }
                        };
                    if aceito {
                        self.entradas.push((nome, p, pasta));
                    }
                }
                self.entradas.sort_by(|a, b| {
                    b.2.cmp(&a.2)
                        .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
                });
            }
            Err(e) => self.erro = Some(e.to_string()),
        }
        self.lida = Some(self.pasta.clone());
    }

    fn ir(&mut self, p: &Path) {
        self.pasta = p.to_path_buf();
        self.texto = p.display().to_string();
    }

    /// Desenha; devolve o caminho escolhido (duplo clique num item aceito ou "Escolher").
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<PathBuf> {
        self.ler();
        let mut escolhido = None;
        ui.horizontal(|ui| {
            if ui.button("Acima").clicked()
                && let Some(p) = self.pasta.parent().map(Path::to_path_buf)
            {
                self.ir(&p);
            }
            let r = ui.add(egui::TextEdit::singleline(&mut self.texto).desired_width(420.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                let p = PathBuf::from(self.texto.trim().trim_matches('"'));
                if p.is_dir() {
                    self.ir(&p);
                } else if p.is_file() {
                    escolhido = Some(p);
                }
            }
        });
        #[cfg(windows)]
        ui.horizontal(|ui| {
            for letra in b'C'..=b'H' {
                let raiz = PathBuf::from(format!("{}:\\", letra as char));
                if raiz.is_dir() && ui.small_button(format!("{}:", letra as char)).clicked() {
                    self.ir(&raiz);
                }
            }
            if let Some(casa) = dirs::home_dir()
                && ui.small_button("Usuário").clicked()
            {
                self.ir(&casa);
            }
            if ui.small_button("Temporária").clicked() {
                self.ir(&std::env::temp_dir());
            }
        });
        if let Some(e) = &self.erro {
            ui.colored_label(egui::Color32::from_rgb(230, 90, 90), e);
        }
        let mut ir_para = None;
        egui::ScrollArea::vertical()
            .max_height(280.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (nome, p, pasta) in &self.entradas {
                    let projeto = *pasta && p.join("projeto.evengia.ron").is_file();
                    let rotulo = if projeto {
                        format!("[projeto] {nome}")
                    } else if *pasta {
                        format!("{nome}/")
                    } else {
                        nome.clone()
                    };
                    let r = ui.selectable_label(self.texto == p.display().to_string(), rotulo);
                    if r.clicked() {
                        self.texto = p.display().to_string();
                    }
                    if r.double_clicked() {
                        if *pasta && !(projeto && self.alvo == Alvo::Pasta) {
                            ir_para = Some(p.clone());
                        } else {
                            escolhido = Some(p.clone());
                        }
                    }
                }
            });
        if let Some(p) = ir_para {
            self.ir(&p);
        }
        ui.horizontal(|ui| {
            let p = PathBuf::from(self.texto.trim().trim_matches('"'));
            let valido = match &self.alvo {
                Alvo::Pasta => !self.texto.trim().is_empty(),
                Alvo::Arquivo(_) => p.is_file(),
            };
            if ui
                .add_enabled(valido, egui::Button::new("Escolher"))
                .clicked()
            {
                escolhido = Some(p);
            }
        });
        escolhido
    }
}
