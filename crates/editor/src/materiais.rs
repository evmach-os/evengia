//! Aviso e janela dos materiais do projeto que têm versão nova na engine.
//!
//! O projeto continua com a cópia dele até a pessoa escolher: a versão nova pode mudar como uma fase se
//! resolve. Nada vem marcado sem prova em jogo.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::paineis::MENU_PROJETO;
use eframe::egui;
use materials::atualizar::Tipo;
use mcp::materiais::{DESCRICAO, MaterialAntigo, Trocados, aviso, com_grupo, explicar, levantar};
use std::collections::BTreeSet;

/// Estado da janela e do aviso.
#[derive(Default)]
pub struct Materiais {
    /// Quantos têm versão nova, da última conferência.
    quantos: usize,
    /// Problemas de que já se avisou.
    avisados: Vec<world::Diagnostic>,
    janela: Option<Janela>,
}

struct Janela {
    lista: Vec<MaterialAntigo>,
    /// Arquivos escolhidos.
    marcados: BTreeSet<String>,
    /// Campos em conflito que passam ao valor novo: (arquivo, campo).
    usar_novo: BTreeSet<(String, String)>,
    feito: Option<Trocados>,
}

impl Janela {
    fn nova(lista: Vec<MaterialAntigo>, feito: Option<Trocados>) -> Self {
        let marcados = lista
            .iter()
            .filter(|m| m.plano.novidade.marcado)
            .map(|m| m.arquivo.clone())
            .collect();
        // um grupo só vem marcado se todos dele vierem
        let marcados = lista
            .iter()
            .filter(|m| {
                com_grupo(&lista, &BTreeSet::from([m.arquivo.clone()])).is_subset(&marcados)
            })
            .map(|m| m.arquivo.clone())
            .collect();
        Self {
            lista,
            marcados,
            usar_novo: BTreeSet::new(),
            feito,
        }
    }

    /// Marca ou desmarca um material e os do grupo dele.
    fn marcar(&mut self, arquivo: &str, sim: bool) {
        let juntos = com_grupo(&self.lista, &BTreeSet::from([arquivo.to_string()]));
        if sim {
            self.marcados.extend(juntos);
        } else {
            self.marcados.retain(|a| !juntos.contains(a));
        }
    }
}

/// O que a pessoa pediu na janela.
enum Pedido {
    Trocar,
    Desfazer,
}

impl EditorApp {
    /// Confere ao abrir o projeto e avisa, sem abrir janela.
    pub(crate) fn conferir_materiais(&mut self) {
        let Some(s) = &self.sessao else {
            return;
        };
        self.materiais.quantos = levantar(&s.projeto).len();
        if let Some(t) = aviso(self.materiais.quantos) {
            self.avisar(format!("{t}: menu {MENU_PROJETO} > Atualizar materiais"));
        }
    }

    /// Avisa de cada material recusado ou com campo desconhecido, uma vez.
    pub(crate) fn avisar_problemas_materiais(&mut self) {
        let Some(d) = &self.dados else {
            return;
        };
        if d.problemas_materiais == self.materiais.avisados {
            return;
        }
        let agora = d.problemas_materiais.clone();
        let novos: Vec<String> = agora
            .iter()
            .filter(|x| !self.materiais.avisados.contains(x))
            .map(|x| format!("{}: {}", x.arquivo, x.mensagem))
            .collect();
        self.materiais.avisados = agora;
        for t in novos {
            tracing::warn!("material com problema: {t}");
            self.avisar_erro(t);
        }
    }

    /// Item do menu Projeto.
    pub(crate) fn menu_materiais(&mut self, ui: &mut egui::Ui) {
        let texto = match self.materiais.quantos {
            0 => "Atualizar materiais...".to_string(),
            n => format!("Atualizar materiais ({n})..."),
        };
        if ui.button(texto).clicked() {
            self.dialogo_materiais();
        }
    }

    /// Abre a janela com a comparação feita agora.
    pub(crate) fn dialogo_materiais(&mut self) {
        let Some(s) = &self.sessao else {
            return;
        };
        let lista = levantar(&s.projeto);
        self.materiais.quantos = lista.len();
        self.materiais.janela = Some(Janela::nova(lista, None));
    }

    /// Troca o que está marcado na janela.
    fn trocar_materiais(&mut self) -> Result<(), String> {
        let d = self.desfazer_arquivos().ok_or(
            "a troca precisa do servidor MCP ligado: é ele que guarda o desfazer dos arquivos",
        )?;
        let Some(j) = &self.materiais.janela else {
            return Ok(());
        };
        let escolhidos: Vec<_> = j
            .lista
            .iter()
            .filter(|m| j.marcados.contains(&m.arquivo))
            .map(|m| {
                let campos = j
                    .usar_novo
                    .iter()
                    .filter(|(a, _)| *a == m.arquivo)
                    .map(|(_, c)| c.clone())
                    .collect();
                (m.clone(), campos)
            })
            .collect();
        let r = mcp::materiais::atualizar(&d, "user", &escolhidos)?;
        self.cadastro.esquecer_arquivos();
        self.forcar_leitura = true;
        self.avisar(format!(
            "materiais atualizados: {} (Ctrl+Z desfaz)",
            r.arquivos.join(", ")
        ));
        let lista = levantar(d.projeto());
        self.materiais.quantos = lista.len();
        self.materiais.janela = Some(Janela::nova(lista, Some(r)));
        Ok(())
    }

    /// A troca ainda é a última coisa feita: o Ctrl+Z pega ela, e não outra edição.
    fn troca_e_a_ultima(&self) -> bool {
        let Some(s) = &self.sessao else {
            return false;
        };
        let daqui = self.desfazer_arquivos();
        s.handle.with(|e| {
            let h = e.history();
            match daqui.and_then(|d| d.ultimo(h)) {
                Some(x) => x.descricao == DESCRICAO,
                None => h
                    .entradas
                    .iter()
                    .rfind(|x| !x.desfeita)
                    .is_some_and(|x| x.descricao == DESCRICAO),
            }
        })
    }

    /// Janela da atualização.
    pub(crate) fn janela_materiais(&mut self, ctx: &egui::Context) {
        let pode_desfazer = self
            .materiais
            .janela
            .as_ref()
            .is_some_and(|j| j.feito.is_some())
            && self.troca_e_a_ultima();
        let Some(j) = &mut self.materiais.janela else {
            return;
        };
        let mut aberto = true;
        let mut pedido = None;
        egui::Window::new("Atualizar materiais")
            .open(&mut aberto)
            .default_width(620.0)
            .show(ctx, |ui| {
                if let Some(f) = &j.feito {
                    ui.label(format!("Trocados: {}.", f.arquivos.join(", ")));
                    ui.label("Teste as fases que usam estes materiais.");
                    ui.label(
                        egui::RichText::new(format!(
                            "O que havia também ficou em {}",
                            mcp::sandbox::caminho_exibicao(&f.copia)
                        ))
                        .small()
                        .weak(),
                    );
                    if ui
                        .add_enabled(pode_desfazer, egui::Button::new("Desfazer a troca"))
                        .on_disabled_hover_text(
                            "Já desfeita, ou há edições mais novas: use Ctrl+Z até chegar nela",
                        )
                        .clicked()
                    {
                        pedido = Some(Pedido::Desfazer);
                    }
                    ui.separator();
                }
                if j.lista.is_empty() {
                    ui.label("Nenhum outro material do projeto tem versão nova na engine.");
                    return;
                }
                ui.label(
                    "Este projeto tem cópias próprias destes materiais, de uma versão anterior da engine. A \
                     versão nova pode mudar o jogo: escolha uma a uma e teste as fases depois. O que você mudou \
                     fica como está.",
                );
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let mut mudar = None;
                        for m in &j.lista {
                            ui.separator();
                            let mut sim = j.marcados.contains(&m.arquivo);
                            let nome = egui::RichText::new(&m.plano.nome).strong();
                            if ui.checkbox(&mut sim, nome).on_hover_text(&m.arquivo).changed() {
                                mudar = Some((m.arquivo.clone(), sim));
                            }
                            ui.indent(&m.arquivo, |ui| {
                                for l in explicar(&m.plano) {
                                    ui.label(l);
                                }
                                let juntos: Vec<&str> = j
                                    .lista
                                    .iter()
                                    .filter(|o| {
                                        o.arquivo != m.arquivo
                                            && m.plano.novidade.grupo.is_some()
                                            && o.plano.novidade.grupo == m.plano.novidade.grupo
                                    })
                                    .map(|o| o.plano.nome.as_str())
                                    .collect();
                                if !juntos.is_empty() {
                                    ui.label(format!(
                                        "troca junto com {}: um vira o outro no jogo",
                                        juntos.join(" e ")
                                    ));
                                }
                                conflitos(ui, m, &mut j.usar_novo);
                                campos(ui, m);
                            });
                        }
                        if let Some((a, sim)) = mudar {
                            j.marcar(&a, sim);
                        }
                    });
                ui.separator();
                let n = j.marcados.len();
                if ui
                    .add_enabled(n > 0, egui::Button::new(format!("Atualizar os escolhidos ({n})")))
                    .on_hover_text("Guarda uma cópia antes; Ctrl+Z desfaz")
                    .clicked()
                {
                    pedido = Some(Pedido::Trocar);
                }
            });
        if !aberto {
            self.materiais.janela = None;
        }
        match pedido {
            Some(Pedido::Trocar) => {
                if let Err(e) = self.trocar_materiais() {
                    self.avisar_erro(e);
                }
            }
            Some(Pedido::Desfazer) => {
                self.fila.push(Comando::Desfazer);
                self.fila.push(Comando::ConferirMateriais);
            }
            None => {}
        }
    }

    /// Refaz a comparação da janela aberta.
    pub(crate) fn reler_materiais(&mut self) {
        if self.materiais.janela.is_some() {
            self.dialogo_materiais();
        }
    }
}

/// Um valor curto na linha; o inteiro fica no texto ao passar o mouse.
fn curto(v: Option<&String>) -> String {
    let v = v.map_or("(sem o campo)", String::as_str);
    if v.chars().count() <= 40 {
        v.to_string()
    } else {
        v.chars().take(37).chain("...".chars()).collect()
    }
}

fn inteiro(v: Option<&String>) -> &str {
    v.map_or("(sem o campo)", String::as_str)
}

/// Campos que a pessoa e a engine mudaram, com a escolha de cada um.
fn conflitos(ui: &mut egui::Ui, m: &MaterialAntigo, usar_novo: &mut BTreeSet<(String, String)>) {
    for c in m.plano.do_tipo(Tipo::Escolher) {
        let chave = (m.arquivo.clone(), c.nome.clone());
        let mut novo = usar_novo.contains(&chave);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}: você e a engine mudaram.", c.nome));
            ui.radio_value(
                &mut novo,
                false,
                format!("o seu: {}", curto(c.seu.as_ref())),
            )
            .on_hover_text(inteiro(c.seu.as_ref()));
            ui.radio_value(
                &mut novo,
                true,
                format!("o novo: {}", curto(c.novo.as_ref())),
            )
            .on_hover_text(inteiro(c.novo.as_ref()));
        });
        if novo {
            usar_novo.insert(chave);
        } else {
            usar_novo.remove(&chave);
        }
    }
}

/// Os outros campos diferentes, recolhidos.
fn campos(ui: &mut egui::Ui, m: &MaterialAntigo) {
    egui::CollapsingHeader::new("Campos que mudam")
        .id_salt(("campos", &m.arquivo))
        .show(ui, |ui| {
            for c in &m.plano.campos {
                let (seu, novo) = (curto(c.seu.as_ref()), curto(c.novo.as_ref()));
                let t = match c.tipo {
                    Tipo::Atualiza => format!("{}: {seu} -> {novo}", c.nome),
                    Tipo::Mantem => format!("{}: fica o seu, {seu} (na engine: {novo})", c.nome),
                    Tipo::Escolher => continue,
                };
                ui.label(egui::RichText::new(t).small())
                    .on_hover_text(format!(
                        "no projeto: {}\nna engine: {}",
                        inteiro(c.seu.as_ref()),
                        inteiro(c.novo.as_ref())
                    ));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use materials::atualizar::{Novidade, Plano};

    fn material(nome: &str, grupo: Option<&str>, marcado: bool) -> MaterialAntigo {
        MaterialAntigo {
            arquivo: format!("materiais/{nome}.material.ron"),
            plano: Plano {
                nome: nome.into(),
                origem: String::new(),
                nova: String::new(),
                campos: Vec::new(),
                novidade: Novidade {
                    grupo: grupo.map(str::to_string),
                    marcado,
                    ..Default::default()
                },
            },
        }
    }

    #[test]
    fn grupo_marca_e_desmarca_junto_e_so_vem_marcado_inteiro() {
        let mut j = Janela::nova(
            vec![
                material("agua", None, true),
                material("cinza", None, false),
                material("lama", Some("solo"), true),
                material("terra", Some("solo"), false),
            ],
            None,
        );
        let agua = "materiais/agua.material.ron".to_string();
        assert_eq!(j.marcados, BTreeSet::from([agua.clone()]));
        j.marcar("materiais/terra.material.ron", true);
        assert_eq!(j.marcados.len(), 3);
        j.marcar("materiais/lama.material.ron", false);
        assert_eq!(j.marcados, BTreeSet::from([agua]));
    }
}
