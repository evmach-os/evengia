//! "Abrir no Blender": o modelo do projeto abre no Blender com o add-on da engine (crate `blender`),
//! e salvar lá troca o arquivo do projeto. Sem o add-on, ou sem um Blender que ele aceite, o
//! executável detectado abre uma cópia solta, e a exportação de volta é manual.

use crate::app::EditorApp;
use crate::ferramentas::deteccao::Ferramenta;
use blender::{Blender, ErroBlender, Evento};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

/// Ligação do editor com o Blender do projeto.
#[derive(Default)]
pub struct LigacaoBlender {
    sessao: Arc<OnceLock<Arc<Blender>>>,
    /// Modelo sendo aberto.
    abrindo: Option<(String, JoinHandle<Result<(), ErroBlender>>)>,
    /// Janela do convite aberta: o texto para colar no Blender, ou por que não há.
    convite: Option<Result<String, String>>,
}

/// O add-on não serve aqui, mas o Blender pode abrir o arquivo solto.
fn cabe_avulso(e: &ErroBlender) -> bool {
    matches!(
        e,
        ErroBlender::AddonAusente(_)
            | ErroBlender::NaoInstalado { .. }
            | ErroBlender::VersaoAntiga { .. }
    )
}

/// Aviso de um evento: texto e se é problema.
fn texto_do_evento(e: &Evento) -> Option<(String, bool)> {
    match e {
        Evento::Conectou { versao } => Some((format!("Blender {versao} ligado ao projeto"), false)),
        Evento::Atualizado { arquivo } => {
            Some((format!("{arquivo} atualizado pelo Blender"), false))
        }
        Evento::Desligou { motivo } => Some((format!("o Blender desligou: {motivo}"), true)),
        Evento::Outro { .. } => None,
    }
}

/// Argumentos do Blender para abrir ou importar um arquivo.
pub fn argumentos(arquivo: &Path) -> Result<Vec<String>, String> {
    let caminho = arquivo.display().to_string();
    let ext = arquivo
        .extension()
        .map(|x| x.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let operador = match ext.as_str() {
        "blend" => return Ok(vec![caminho]),
        "glb" | "gltf" => "bpy.ops.import_scene.gltf",
        "fbx" => "bpy.ops.import_scene.fbx",
        "obj" => "bpy.ops.wm.obj_import",
        _ => return Err(format!("o Blender não abre '{caminho}' por aqui")),
    };
    // uma cadeia JSON também é uma cadeia Python válida: nada no nome do arquivo vira código
    let nome = serde_json::to_string(&caminho).map_err(|e| e.to_string())?;
    Ok(vec![
        "--python-expr".into(),
        format!(
            "import bpy; bpy.ops.wm.read_homefile(use_empty=True); {operador}(filepath={nome})"
        ),
    ])
}

impl EditorApp {
    /// Abre um modelo do projeto no Blender (vazio = o Blender sem modelo).
    pub(crate) fn abrir_no_blender(&mut self, rel: &str) -> Result<(), String> {
        if rel.is_empty() {
            self.abrir_blender_avulso(Vec::new())?;
            self.avisar("abrindo o Blender, sem ligação com o projeto".into());
            return Ok(());
        }
        if self.cadastro.absoluto(rel).is_none() {
            return Err(format!("'{rel}' não existe no projeto"));
        }
        if let Some((outro, _)) = &self.blender.abrindo {
            return Err(format!("espere o Blender terminar de abrir {outro}"));
        }
        let raiz = self
            .sessao
            .as_ref()
            .ok_or("nenhum projeto aberto")?
            .projeto
            .clone();
        let sessao = self.blender.sessao.clone();
        let arquivo = rel.to_string();
        let thread = std::thread::Builder::new()
            .name("evengia-abrir-blender".into())
            .spawn(move || {
                let b = blender::compartilhado(&raiz)?;
                let b = sessao.get_or_init(|| b);
                b.enviar_objeto(&arquivo).map(|_| ())
            })
            .map_err(|e| e.to_string())?;
        self.blender.abrindo = Some((rel.to_string(), thread));
        self.avisar(format!("abrindo {rel} no Blender"));
        Ok(())
    }

    /// Resultado da abertura e avisos da sessão.
    pub(crate) fn atualizar_blender(&mut self) {
        let eventos = self
            .blender
            .sessao
            .get()
            .map(|b| b.eventos())
            .unwrap_or_default();
        if eventos.iter().any(|e| matches!(e, Evento::Conectou { .. })) {
            self.blender.convite = None;
        }
        for (texto, problema) in eventos.iter().filter_map(texto_do_evento) {
            if problema {
                self.avisar_erro(texto);
            } else {
                self.avisar(texto);
            }
        }
        let Some((rel, t)) = self.blender.abrindo.take_if(|(_, t)| t.is_finished()) else {
            return;
        };
        match t.join() {
            Ok(Ok(())) => self.avisar(format!(
                "{rel} aberto no Blender: salvar lá (Ctrl+S) atualiza o projeto"
            )),
            Ok(Err(e)) if cabe_avulso(&e) => match self.abrir_solto(&rel) {
                Ok(()) => self.avisar_erro(format!(
                    "{e}. {rel} abriu no Blender sem ligação: exporte de volta à mão para o mesmo arquivo, ou ligue esse Blender pelo convite (menu Ferramentas externas)"
                )),
                Err(m) => self.avisar_erro(format!("{e}; {m}")),
            },
            Ok(Err(e)) => self.avisar_erro(format!("{rel} no Blender: {e}")),
            Err(_) => self.avisar_erro(format!("abrir {rel} no Blender entrou em pânico")),
        }
    }

    /// Pede um convite para um Blender que o usuário já tem aberto.
    pub(crate) fn convidar_blender(&mut self) {
        let Some(s) = &self.sessao else {
            return;
        };
        let r = blender::compartilhado(&s.projeto).and_then(|b| {
            let b = self.blender.sessao.get_or_init(|| b);
            b.convite()
        });
        self.blender.convite = Some(r.map_err(|e| e.to_string()));
    }

    /// Janela do convite.
    pub(crate) fn dialogo_convite(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.blender.convite else {
            return;
        };
        let (mut aberto, mut outro) = (true, false);
        egui::Window::new("Ligar um Blender aberto")
            .open(&mut aberto)
            .default_width(480.0)
            .show(ctx, |ui| {
                match c {
                    Ok(texto) => {
                        ui.label("1. Copie o convite:");
                        ui.horizontal(|ui| {
                            ui.monospace(texto);
                            if ui.button("Copiar").clicked() {
                                ui.ctx().copy_text(texto.clone());
                            }
                        });
                        ui.label("2. No Blender, no painel Evengia, use o convite copiado.");
                        ui.weak("Vale uma vez, por dez minutos, só nesta máquina.");
                        match blender::localizar_addon(None) {
                            Ok(p) => ui.weak(format!(
                                "O Blender precisa do add-on da engine, que está em {}.",
                                p.display()
                            )),
                            Err(e) => ui.weak(e.to_string()),
                        };
                    }
                    Err(e) => {
                        ui.colored_label(egui::Color32::from_rgb(240, 190, 90), e);
                    }
                }
                outro = ui.button("Gerar outro convite").clicked();
            });
        if outro {
            self.convidar_blender();
        } else if !aberto {
            self.blender.convite = None;
        }
    }

    fn abrir_solto(&mut self, rel: &str) -> Result<(), String> {
        let arquivo = self
            .cadastro
            .absoluto(rel)
            .ok_or_else(|| format!("'{rel}' não existe no projeto"))?;
        let args = argumentos(&crate::sessao::simplificar_caminho(&arquivo))?;
        self.abrir_blender_avulso(args)
    }

    /// Roda o executável detectado.
    fn abrir_blender_avulso(&mut self, args: Vec<String>) -> Result<(), String> {
        let exe = self
            .ferramentas
            .deteccao(Ferramenta::Blender)
            .and_then(|d| d.caminho.clone());
        let Some(exe) = exe else {
            self.ferramentas.tela_aberta = true;
            return Err("informe o caminho do Blender em Ferramentas externas".into());
        };
        let mut filho = Command::new(&exe)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("não foi possível abrir {}: {e}", exe.display()))?;
        std::thread::spawn(move || {
            if let Ok(s) = filho.wait()
                && !s.success()
            {
                tracing::warn!("o Blender fechou com erro ({s})");
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_do_arquivo_nao_vira_codigo() {
        let a = argumentos(Path::new("a\"); import os; (\".glb")).unwrap();
        assert!(a[1].ends_with(r#"(filepath="a\"); import os; (\".glb")"#));
    }

    #[test]
    fn so_a_falta_do_addon_ou_da_versao_abre_solto() {
        assert!(cabe_avulso(&ErroBlender::AddonAusente("x".into())));
        assert!(!cabe_avulso(&ErroBlender::Caiu("x".into())));
        assert!(!cabe_avulso(&ErroBlender::QuedasDemais(3)));
    }

    #[test]
    fn blend_abre_direto() {
        assert_eq!(argumentos(Path::new("x.blend")).unwrap(), ["x.blend"]);
        assert!(argumentos(Path::new("x.png")).is_err());
    }
}
