//! "Exportar jogo": o diálogo e a exportação em segundo plano, sobre `exportar::exportar`.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::navegador::{Alvo, Navegador};
use exportar::{Acompanhar, ErroExportar, Instalacao, Opcoes, Progresso, Relatorio};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

/// Campos do diálogo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Campos {
    /// Nome do jogo.
    pub nome: String,
    /// Versão.
    pub versao: String,
    /// Autor ou estúdio.
    pub empresa: String,
    /// Ícone (vazio = o da Evengia).
    pub icone: String,
    /// Pasta de destino.
    pub destino: String,
    /// Gera o `.zip`.
    pub zip: bool,
    /// Troca a exportação anterior.
    pub substituir: bool,
    /// Saves e opções na pasta do jogo.
    pub dados_na_pasta: bool,
}

impl Campos {
    /// Opções da exportação, ou o que falta preencher.
    pub fn opcoes(&self, projeto: &Path, instalacao: Instalacao) -> Result<Opcoes, String> {
        let limpo = |s: &str| s.trim().trim_matches('"').to_string();
        let destino = PathBuf::from(limpo(&self.destino));
        if !destino.is_absolute() {
            return Err("escolha a pasta de destino (caminho completo)".into());
        }
        if exportar::destino_no_projeto(projeto, &destino) {
            return Err("o destino precisa ficar fora da pasta do projeto".into());
        }
        let icone = Some(limpo(&self.icone))
            .filter(|i| !i.is_empty())
            .map(PathBuf::from);
        if let Some(i) = &icone
            && !i.is_file()
        {
            return Err(format!("o ícone {} não existe", i.display()));
        }
        Ok(Opcoes {
            projeto: projeto.to_path_buf(),
            destino,
            nome: limpo(&self.nome),
            versao: limpo(&self.versao),
            empresa: limpo(&self.empresa),
            icone,
            zip: self.zip,
            substituir: self.substituir,
            dados_na_pasta: self.dados_na_pasta,
            instalacao,
        })
    }
}

/// Qual campo o navegador preenche.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Escolhendo {
    Destino,
    Icone,
}

/// Exportação rodando.
struct Andamento {
    progresso: Arc<Mutex<Progresso>>,
    cancelar: Arc<AtomicBool>,
    thread: JoinHandle<Result<Relatorio, ErroExportar>>,
}

/// Diálogo de exportar.
pub struct Exportacao {
    campos: Campos,
    navegador: Option<(Escolhendo, Navegador)>,
    andamento: Option<Andamento>,
    resultado: Option<Result<Relatorio, String>>,
    aberto: bool,
}

impl Exportacao {
    /// Está exportando.
    pub fn rodando(&self) -> bool {
        self.andamento.is_some()
    }
}

impl Drop for Exportacao {
    fn drop(&mut self) {
        // cancelar apaga o que ficou pela metade; esperar garante isso antes de o editor sair
        if let Some(a) = self.andamento.take() {
            a.cancelar.store(true, Ordering::Relaxed);
            let _ = a.thread.join();
        }
    }
}

impl EditorApp {
    /// Abre o diálogo de exportar.
    pub(crate) fn dialogo_exportar(&mut self) {
        let Some(s) = &self.sessao else {
            return;
        };
        match &mut self.exportacao {
            Some(e) => e.aberto = true,
            None => {
                let destino = exportar::destino_padrao(&s.projeto).display().to_string();
                self.exportacao = Some(Exportacao {
                    campos: Campos {
                        nome: s.info.projeto.clone(),
                        versao: "1.0.0".into(),
                        empresa: String::new(),
                        icone: String::new(),
                        destino,
                        zip: true,
                        substituir: false,
                        dados_na_pasta: false,
                    },
                    navegador: None,
                    andamento: None,
                    resultado: None,
                    aberto: true,
                });
            }
        }
    }

    /// Começa a exportar em segundo plano.
    pub(crate) fn exportar(&mut self, campos: Campos) -> Result<(), String> {
        let projeto = self
            .sessao
            .as_ref()
            .ok_or("nenhum projeto aberto")?
            .projeto
            .clone();
        if self.exportacao.as_ref().is_some_and(Exportacao::rodando) {
            return Err("já há uma exportação em andamento".into());
        }
        let instalacao = Instalacao::localizar().map_err(|e| e.to_string())?;
        let op = campos.opcoes(&projeto, instalacao)?;
        let progresso = Arc::new(Mutex::new(Progresso {
            fracao: 0.0,
            etapa: "Começando".into(),
        }));
        let cancelar = Arc::new(AtomicBool::new(false));
        let (p2, c2) = (progresso.clone(), cancelar.clone());
        let thread = std::thread::Builder::new()
            .name("evengia-exportar".into())
            .spawn(move || {
                exportar::exportar(
                    &op,
                    &Acompanhar {
                        progresso: &move |p| *p2.lock() = p,
                        cancelar: &c2,
                    },
                )
            })
            .map_err(|e| e.to_string())?;
        self.exportacao = Some(Exportacao {
            campos,
            navegador: None,
            andamento: Some(Andamento {
                progresso,
                cancelar,
                thread,
            }),
            resultado: None,
            aberto: true,
        });
        Ok(())
    }

    /// Colhe a exportação que terminou.
    pub(crate) fn atualizar_exportacao(&mut self) {
        let Some(e) = &mut self.exportacao else {
            return;
        };
        if !e.andamento.as_ref().is_some_and(|a| a.thread.is_finished()) {
            return;
        }
        let Some(a) = e.andamento.take() else {
            return;
        };
        let r = match a.thread.join() {
            Ok(r) => r.map_err(|e| e.to_string()),
            Err(_) => Err("a exportação entrou em pânico".into()),
        };
        e.resultado = Some(r.clone());
        match r {
            Ok(r) => {
                for a in &r.avisos {
                    tracing::warn!("exportar: {a}");
                }
                self.avisar(format!(
                    "jogo exportado em {} ({} aviso(s))",
                    r.pasta.display(),
                    r.avisos.len()
                ));
            }
            Err(m) => {
                if let Some(r) = &mut self.roteiro {
                    r.registrar_erro(&m);
                }
                self.avisar_erro(m);
            }
        }
    }

    /// Janela do diálogo.
    pub(crate) fn janela_exportar(&mut self, ctx: &egui::Context) {
        let sujo = self.dados.as_ref().is_some_and(|d| d.sujo);
        let Some(e) = &mut self.exportacao else {
            return;
        };
        if !e.aberto {
            return;
        }
        let mut aberto = true;
        let mut comecar = false;
        egui::Window::new("Exportar jogo para Windows")
            .open(&mut aberto)
            .default_width(560.0)
            .show(ctx, |ui| {
                if let Some(a) = &e.andamento {
                    let p = a.progresso.lock().clone();
                    ui.add(egui::ProgressBar::new(p.fracao).text(p.etapa));
                    if a.cancelar.load(Ordering::Relaxed) {
                        ui.label("cancelando...");
                    } else if ui.button("Cancelar").clicked() {
                        a.cancelar.store(true, Ordering::Relaxed);
                    }
                    return;
                }
                let c = &mut e.campos;
                let mut escolher = None;
                egui::Grid::new("exportar").num_columns(2).show(ui, |ui| {
                    for (nome, v) in [
                        ("nome", &mut c.nome),
                        ("versão", &mut c.versao),
                        ("empresa", &mut c.empresa),
                    ] {
                        ui.label(nome);
                        ui.text_edit_singleline(v);
                        ui.end_row();
                    }
                    for (nome, v, qual) in [
                        ("ícone", &mut c.icone, Escolhendo::Icone),
                        ("destino", &mut c.destino, Escolhendo::Destino),
                    ] {
                        ui.label(nome);
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(v).desired_width(380.0));
                            if ui.button("...").clicked() {
                                escolher = Some(qual);
                            }
                        });
                        ui.end_row();
                    }
                });
                ui.checkbox(&mut c.zip, "gerar também o .zip");
                ui.checkbox(
                    &mut c.substituir,
                    "trocar uma exportação anterior deste jogo",
                );
                ui.checkbox(
                    &mut c.dados_na_pasta,
                    "guardar saves e opções na pasta do jogo",
                )
                .on_hover_text(
                    "Desligado, ficam na pasta do usuário do Windows, como em qualquer jogo.",
                );
                if let Some(q) = escolher {
                    let alvo = match q {
                        Escolhendo::Destino => Alvo::Pasta,
                        Escolhendo::Icone => Alvo::Arquivo(vec!["ico".into(), "png".into()]),
                    };
                    let inicio = Path::new(c.destino.trim())
                        .ancestors()
                        .find(|p| p.is_dir())
                        .map(Path::to_path_buf)
                        .or_else(dirs::home_dir)
                        .unwrap_or_else(|| PathBuf::from("."));
                    e.navegador = Some((q, Navegador::new(inicio, alvo)));
                }
                if let Some((q, nav)) = &mut e.navegador {
                    ui.separator();
                    if let Some(p) = nav.ui(ui) {
                        let texto = p.display().to_string();
                        match q {
                            Escolhendo::Destino => c.destino = texto,
                            Escolhendo::Icone => c.icone = texto,
                        }
                        e.navegador = None;
                    }
                    ui.separator();
                }
                let rotulo = if sujo {
                    "Salvar a cena e exportar"
                } else {
                    "Exportar"
                };
                comecar = ui.button(rotulo).clicked();
                match &e.resultado {
                    Some(Ok(r)) => {
                        ui.separator();
                        ui.strong(format!(
                            "Pronto: {} arquivos, {:.1} MB",
                            r.arquivos,
                            r.bytes as f64 / 1e6
                        ));
                        ui.label(r.executavel.display().to_string());
                        if let Some(z) = &r.zip {
                            ui.label(z.display().to_string());
                        }
                        if !r.avisos.is_empty() {
                            ui.strong("Confira antes de distribuir:");
                            for a in &r.avisos {
                                ui.colored_label(egui::Color32::from_rgb(240, 190, 90), a);
                            }
                        }
                    }
                    Some(Err(m)) => {
                        ui.colored_label(egui::Color32::from_rgb(240, 110, 100), m);
                    }
                    None => {}
                }
            });
        e.aberto = aberto;
        if comecar {
            let campos = e.campos.clone();
            if sujo {
                self.fila.push(Comando::SalvarCena(String::new()));
            }
            self.fila.push(Comando::Exportar(campos));
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn campos(destino: &Path) -> Campos {
        Campos {
            nome: " Meu jogo ".into(),
            versao: "1.0.0".into(),
            empresa: String::new(),
            icone: String::new(),
            destino: destino.display().to_string(),
            zip: false,
            substituir: false,
            dados_na_pasta: false,
        }
    }

    #[test]
    fn recusa_destino_no_projeto_e_icone_ausente() {
        let base = std::env::temp_dir();
        let projeto = base.join("meu-projeto");
        let inst = Instalacao {
            runtime: base.clone(),
            host: None,
            assets: base.clone(),
        };
        let ok = campos(&base.join("saida"));
        assert_eq!(ok.opcoes(&projeto, inst.clone()).unwrap().nome, "Meu jogo");
        assert!(
            campos(&projeto.join("saida"))
                .opcoes(&projeto, inst.clone())
                .is_err()
        );
        assert!(
            campos(Path::new("relativo"))
                .opcoes(&projeto, inst.clone())
                .is_err()
        );
        let sem_icone = Campos {
            icone: base.join("nao-existe.ico").display().to_string(),
            ..ok
        };
        assert!(sem_icone.opcoes(&projeto, inst).is_err());
    }
}
