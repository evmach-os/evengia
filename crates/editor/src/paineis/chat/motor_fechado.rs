//! Aviso de que a IA local não está aberta, com o botão que a abre. O caminho do programa é aprendido
//! enquanto ele roda, achado nos atalhos do Windows ou dito uma vez.

use super::AMARELO;
use crate::ferramentas::deteccao::{comando_sem_janela, rodar_com_prazo};
use crate::ferramentas::estado::pasta_config;
use egui::Ui;
use estudio::Estudio;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const EXECUTAVEL: &str = "EvMachMotorLLM";
/// Onde fica guardado o caminho do programa.
const ARQUIVO: &str = "motor-llm.txt";
/// Quanto esperar o programa responder depois de aberto.
const ABRINDO: Duration = Duration::from_secs(60);

/// Estado do aviso.
#[derive(Default)]
pub struct MotorFechado {
    aberto_em: Option<Instant>,
    consultado_em: Option<Instant>,
    /// Caminho digitado, quando o programa não foi achado.
    caminho: Option<String>,
    erro: Option<String>,
}

fn arquivo() -> Option<PathBuf> {
    pasta_config().map(|p| p.join(ARQUIVO))
}

fn guardar(p: &Path) {
    if let Some(a) = arquivo() {
        let r = a
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&a, p.display().to_string()));
        if let Err(e) = r {
            tracing::warn!("caminho da IA local: {e}");
        }
    }
}

/// Com a IA local respondendo, guarda onde ela está. Uma vez por execução, noutra thread.
pub fn aprender() {
    static FEITO: OnceLock<()> = OnceLock::new();
    if !cfg!(windows) || FEITO.set(()).is_err() || guardado().is_some() {
        return;
    }
    std::thread::spawn(|| {
        let mut c = comando_sem_janela(Path::new("powershell"));
        c.args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "(Get-Process -Name {EXECUTAVEL} -ErrorAction SilentlyContinue | Select-Object -First 1).Path"
            ));
        if let Ok(s) = rodar_com_prazo(c, Duration::from_secs(15)) {
            let p = PathBuf::from(s.stdout.trim());
            if p.is_file() {
                guardar(&p);
            }
        }
    });
}

fn guardado() -> Option<PathBuf> {
    let p = PathBuf::from(
        std::fs::read_to_string(pastas::para_ler(ARQUIVO)?)
            .ok()?
            .trim(),
    );
    p.is_file().then_some(p)
}

fn e_o_programa(a: &Path) -> bool {
    let nome = a
        .file_stem()
        .map(|n| {
            n.to_string_lossy()
                .to_lowercase()
                .replace([' ', '-', '_'], "")
        })
        .unwrap_or_default();
    let abre = a
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("exe"));
    abre && nome.contains("motorllm")
}

/// O programa ou um atalho dele nestas pastas, até `fundo` pastas abaixo.
fn nas_pastas(pastas: &[PathBuf], fundo: u32) -> Option<PathBuf> {
    pastas.iter().find_map(|p| {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .collect();
        v.sort();
        let (dentro, arquivos): (Vec<_>, Vec<_>) = v.into_iter().partition(|a| a.is_dir());
        arquivos.into_iter().find(|a| e_o_programa(a)).or_else(|| {
            (fundo > 0)
                .then(|| nas_pastas(&dentro, fundo - 1))
                .flatten()
        })
    })
}

fn achar() -> Option<PathBuf> {
    guardado().or_else(|| {
        let var = |v: &str, resto: &str| Some(PathBuf::from(std::env::var_os(v)?).join(resto));
        let menu = "Microsoft/Windows/Start Menu/Programs";
        let pastas: Vec<PathBuf> = [
            var("APPDATA", menu),
            var("ProgramData", menu),
            var("USERPROFILE", "Desktop"),
        ]
        .into_iter()
        .flatten()
        .collect();
        nas_pastas(&pastas, 2)
    })
}

/// Abre o programa ou o atalho, como um duplo clique.
fn abrir(p: &Path) -> Result<(), String> {
    comando_sem_janela(Path::new("explorer"))
        .arg(p)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("não abri {}: {e}", p.display()))
}

impl MotorFechado {
    /// Desenha o aviso. `detalhe` = o erro da ligação.
    pub fn mostrar(&mut self, ui: &mut Ui, e: &Estudio, detalhe: &str) {
        let abrindo = self.aberto_em.is_some_and(|t| t.elapsed() < ABRINDO);
        if abrindo {
            // pergunta de novo sozinho até ela responder
            if self
                .consultado_em
                .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
            {
                self.consultado_em = Some(Instant::now());
                e.atualizar_ia();
            }
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        ui.horizontal_wrapped(|ui| {
            if abrindo {
                ui.spinner();
                ui.label("Abrindo a IA local…");
                return;
            }
            ui.colored_label(AMARELO, "A IA local não está aberta.");
            if ui.button("Abrir").clicked() {
                match achar() {
                    Some(p) => self.tentar(&p),
                    None => {
                        self.caminho.get_or_insert_default();
                    }
                }
            }
            if ui.button("Tentar de novo").clicked() {
                e.atualizar_ia();
            }
        });
        if let Some(mut c) = self.caminho.take() {
            ui.label(format!(
                "Não achei o programa. Onde está o {EXECUTAVEL}.exe?"
            ));
            let usar = ui
                .horizontal(|ui| {
                    let campo = egui::TextEdit::singleline(&mut c)
                        .hint_text(format!("C:\\...\\{EXECUTAVEL}.exe"));
                    ui.add(campo);
                    ui.button("Usar").clicked()
                })
                .inner;
            let p = PathBuf::from(c.trim().trim_matches('"'));
            if usar && p.is_file() {
                guardar(&p);
                self.tentar(&p);
            } else {
                if usar {
                    self.erro = Some(format!("{} não existe", p.display()));
                }
                self.caminho = Some(c);
            }
        }
        if let Some(x) = &self.erro {
            ui.colored_label(AMARELO, x);
        }
        egui::CollapsingHeader::new("Detalhe")
            .id_salt("motor-fechado")
            .show(ui, |ui| ui.weak(detalhe));
    }

    fn tentar(&mut self, p: &Path) {
        match abrir(p) {
            Ok(()) => {
                self.erro = None;
                self.aberto_em = Some(Instant::now());
            }
            Err(x) => self.erro = Some(x),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn acha_o_atalho_pelo_nome() {
        let raiz = std::env::temp_dir().join(format!("evengia-motor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let menu = raiz.join("menu/EvMach");
        std::fs::create_dir_all(&menu).unwrap();
        std::fs::write(menu.join("Motor de jogos.lnk"), "").unwrap();
        std::fs::write(menu.join("motor-llm.txt"), "").unwrap();
        assert_eq!(nas_pastas(&[raiz.join("nada"), raiz.join("menu")], 2), None);
        std::fs::write(menu.join("EvMach Motor-LLM.lnk"), "").unwrap();
        assert_eq!(
            nas_pastas(&[raiz.join("menu")], 2),
            Some(menu.join("EvMach Motor-LLM.lnk"))
        );
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
