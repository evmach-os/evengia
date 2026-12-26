//! Desfazer único do editor. O histórico da engine já junta cena e arquivos; as edições feitas sem
//! ela aberta ficam no `mcp::Desfazer`, e Ctrl+Z e Ctrl+Y seguem a ordem em que tudo foi feito.

use crate::app::EditorApp;
use mcp::{Desfazer, EdicaoArquivos, ErroDesfazer};
use world::edit::History;

/// De quem é a vez.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Vez {
    /// Uma operação de cena.
    Cena,
    /// Uma edição de arquivos.
    Arquivos(EdicaoArquivos),
    /// Nada na pilha.
    Nada,
}

/// Quem o próximo desfazer pega. `pode` = a cena tem o que desfazer.
pub fn vez_de_desfazer(arquivos: Option<&Desfazer>, cena: &History, pode: bool) -> Vez {
    escolher(arquivos.and_then(|d| d.ultimo(cena)), pode)
}

/// Quem o próximo refazer pega. `pode` = a cena tem o que refazer.
pub fn vez_de_refazer(arquivos: Option<&Desfazer>, cena: &History, pode: bool) -> Vez {
    escolher(arquivos.and_then(|d| d.proximo(cena)), pode)
}

fn escolher(arquivo: Option<EdicaoArquivos>, cena: bool) -> Vez {
    match arquivo {
        Some(e) => Vez::Arquivos(e),
        None if cena => Vez::Cena,
        None => Vez::Nada,
    }
}

/// Aviso de arquivo mudado depois da edição, esperando o usuário.
#[derive(Clone, Debug)]
pub struct ArquivoMudou {
    /// É um refazer.
    pub refazer: bool,
    /// Arquivo, relativo ao projeto.
    pub arquivo: String,
    /// O que a edição fez.
    pub descricao: String,
}

impl EditorApp {
    /// Desfazer de arquivos do projeto aberto (`None` sem o servidor MCP).
    pub(crate) fn desfazer_arquivos(&self) -> Option<Desfazer> {
        let m = self.sessao.as_ref()?.mcp.as_ref()?;
        Some(m.servidor.desfazer().clone())
    }

    /// Há o que desfazer e o que refazer, somando cena e arquivos.
    pub(crate) fn pode_desfazer_refazer(&self) -> (bool, bool) {
        let Some(d) = &self.dados else {
            return (false, false);
        };
        let lista = self
            .desfazer_arquivos()
            .map(|x| x.listar())
            .unwrap_or_default();
        (
            d.pode_desfazer || lista.iter().any(|e| !e.desfeita),
            d.pode_refazer || lista.iter().any(|e| e.desfeita),
        )
    }

    /// Ctrl+Z (`refazer = false`) ou Ctrl+Y.
    pub(crate) fn desfazer_ou_refazer(&mut self, refazer: bool) -> Result<(), String> {
        let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
        let h = s.handle.clone();
        let arquivos = self.desfazer_arquivos();
        let vez = h.with(|e| {
            let (hist, ed) = (e.history(), e.editor());
            if refazer {
                vez_de_refazer(arquivos.as_ref(), hist, ed.can_redo())
            } else {
                vez_de_desfazer(arquivos.as_ref(), hist, ed.can_undo())
            }
        });
        match vez {
            Vez::Cena => {
                let passo = h
                    .with_mut(|e| if refazer { e.refazer() } else { e.desfazer() })
                    .map_err(|e| e.to_string())?;
                self.forcar_leitura = true;
                if !passo.arquivos.is_empty() {
                    self.cadastro.esquecer_arquivos();
                }
                for c in &passo.copias {
                    self.avisar_erro(format!(
                        "\"{}\": um arquivo tinha mudado depois da edição; a versão que estava lá ficou em {}",
                        passo.descricao,
                        c.display()
                    ));
                }
                Ok(())
            }
            Vez::Arquivos(_) => self.trocar_arquivos(refazer, false),
            Vez::Nada => Err(if refazer {
                "nada para refazer".into()
            } else {
                "nada para desfazer".into()
            }),
        }
    }

    /// Desfaz ou refaz a edição de arquivos da vez. Sem `forcar`, um arquivo mudado depois abre
    /// o aviso em vez de perder a mudança.
    pub(crate) fn trocar_arquivos(&mut self, refazer: bool, forcar: bool) -> Result<(), String> {
        let d = self
            .desfazer_arquivos()
            .ok_or("o desfazer de arquivos precisa do servidor MCP ligado")?;
        let r = if refazer {
            d.refazer(forcar)
        } else {
            d.desfazer(forcar)
        };
        match r {
            Ok(e) => {
                self.cadastro.esquecer_arquivos();
                self.avisar(format!(
                    "{}: {} ({})",
                    if refazer {
                        "arquivos refeitos"
                    } else {
                        "arquivos desfeitos"
                    },
                    e.descricao,
                    e.caminhos.join(", ")
                ));
                let cena = self.dados.as_ref().map(|d| d.cena_caminho.clone());
                if cena.is_some_and(|c| e.caminhos.contains(&c)) {
                    self.avisar_erro(
                        "o arquivo da cena aberta mudou no disco: abra a cena de novo para ver"
                            .into(),
                    );
                }
                Ok(())
            }
            Err(ErroDesfazer::Mudou(arquivo)) if self.roteiro.is_none() => {
                let descricao = d
                    .listar()
                    .into_iter()
                    .filter(|e| e.desfeita == refazer)
                    .reduce(|a, b| if refazer { a } else { b })
                    .map(|e| e.descricao)
                    .unwrap_or_default();
                self.ui.dialogos.arquivo_mudou = Some(ArquivoMudou {
                    refazer,
                    arquivo,
                    descricao,
                });
                Ok(())
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Aviso de arquivo mudado depois da edição.
    pub(crate) fn dialogo_arquivo_mudou(&mut self, ctx: &egui::Context) {
        let Some(a) = self.ui.dialogos.arquivo_mudou.clone() else {
            return;
        };
        let verbo = if a.refazer { "Refazer" } else { "Desfazer" };
        let mut decisao = None;
        egui::Modal::new(egui::Id::unique("arquivo-mudou")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading("O arquivo mudou depois desta edição");
            ui.label(format!("Edição: {}", a.descricao));
            ui.label(format!(
                "`{}` foi mudado por outro programa ou à mão. {verbo} agora apaga essa mudança.",
                a.arquivo
            ));
            ui.horizontal(|ui| {
                if ui.button("Cancelar").clicked() {
                    decisao = Some(false);
                }
                if ui.button(format!("{verbo} mesmo assim")).clicked() {
                    decisao = Some(true);
                }
            });
        });
        if let Some(sim) = decisao {
            self.ui.dialogos.arquivo_mudou = None;
            if sim && let Err(e) = self.trocar_arquivos(a.refazer, true) {
                self.avisar_erro(e);
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Arc;
    use world::Author;
    use world::edit::HistoryEntry;

    fn novo(nome: &str) -> (PathBuf, Desfazer) {
        let p = std::env::temp_dir().join(format!(
            "evengia-editor-desfazer-{nome}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let s = Arc::new(mcp::ProjectSandbox::new(&p).unwrap());
        (s.raiz().to_path_buf(), Desfazer::new(s))
    }

    fn editar(d: &Desfazer, raiz: &std::path::Path) -> i64 {
        let arq = raiz.join("a.txt");
        let mut e = d.abrir("usuario", "escrever");
        e.antes(&arq).unwrap();
        std::fs::write(&arq, "x").unwrap();
        e.concluir();
        d.listar().last().unwrap().horario_ms
    }

    fn cena(horario_ms: i64, desfeita: bool) -> History {
        History {
            entradas: vec![HistoryEntry {
                indice: 1,
                autor: Author::User,
                descricao: "mover".into(),
                horario_ms,
                desfeita,
            }],
        }
    }

    #[test]
    fn a_edicao_mais_nova_vem_primeiro() {
        let (raiz, d) = novo("ordem");
        let t = editar(&d, &raiz);
        assert!(matches!(
            vez_de_desfazer(Some(&d), &cena(t - 1000, false), true),
            Vez::Arquivos(_)
        ));
        assert_eq!(
            vez_de_desfazer(Some(&d), &cena(t + 1000, false), true),
            Vez::Cena
        );
    }

    #[test]
    fn refaz_na_ordem_em_que_foi_feito() {
        let (raiz, d) = novo("refazer");
        let t = editar(&d, &raiz);
        d.desfazer(false).unwrap();
        // a cena foi feita antes: volta primeiro
        assert_eq!(
            vez_de_refazer(Some(&d), &cena(t - 1000, true), true),
            Vez::Cena
        );
        assert!(matches!(
            vez_de_refazer(Some(&d), &cena(t + 1000, true), true),
            Vez::Arquivos(_)
        ));
    }

    #[test]
    fn sem_arquivos_vale_a_cena_e_sem_nada_avisa() {
        let h = cena(5, false);
        assert_eq!(vez_de_desfazer(None, &h, true), Vez::Cena);
        assert_eq!(vez_de_desfazer(None, &h, false), Vez::Nada);
    }
}
