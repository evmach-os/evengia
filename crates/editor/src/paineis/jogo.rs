//! Jogo: objetivos, gatilhos, vitória e derrota da seção de jogo da cena (editados por
//! `GameOp`, com desfazer), estado da partida (objetivos, resultado, variáveis), testador da
//! linguagem de condições, análise da fase com problemas clicáveis e o painel de problemas da
//! validação do projeto.

use crate::app::EditorApp;
use crate::comandos::Comando;
use egui::Color32;
use game::{Elemento, Final, GameOp, Gatilho, Gravidade, Objetivo, Saida, TipoElemento, Volume};
use glam::{Quat, Vec3};
use world::SceneOp;

fn op_jogo(op: &GameOp) -> SceneOp {
    SceneOp::Jogo(serde_json::to_value(op).unwrap_or(serde_json::Value::Null))
}

fn ron_bonito<T: serde::Serialize>(v: &T) -> String {
    ron::ser::to_string_pretty(v, ron::ser::PrettyConfig::new()).unwrap_or_default()
}

fn linhas(v: &[String]) -> String {
    v.join("\n")
}

fn de_linhas(s: &str) -> Vec<String> {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

impl EditorApp {
    fn aplicar_jogo(&mut self, op: GameOp) {
        self.fila.push(Comando::Aplicar {
            ops: vec![op_jogo(&op)],
            selecionar: Vec::new(),
        });
    }

    fn cabecalho_elemento(
        &self,
        tipo: &str,
        id: &str,
        titulo: &str,
    ) -> egui::CollapsingHeader<'static> {
        let foco = self.ui.foco_jogo.as_deref() == Some(id);
        let texto = egui::RichText::new(format!("{titulo} ({id})"));
        let texto = if foco {
            texto.color(Color32::from_rgb(255, 200, 80)).strong()
        } else {
            texto
        };
        let mut h = egui::CollapsingHeader::new(texto).id_salt(("jogo", tipo, id));
        if foco {
            h = h.open(Some(true));
        }
        h
    }

    fn editor_ron_elemento(
        &mut self,
        ui: &mut egui::Ui,
        tipo: &str,
        id: &str,
        atual: String,
    ) -> Option<String> {
        let editando = self
            .ui
            .elemento_jogo
            .as_ref()
            .is_some_and(|(t, i, ..)| t == tipo && i == id);
        if !editando {
            if ui.small_button("Editar em RON").clicked() {
                self.ui.elemento_jogo = Some((tipo.to_string(), id.to_string(), atual, None));
            }
            return None;
        }
        let mut pronto = None;
        let mut fechar = false;
        if let Some((_, _, texto, erro)) = &mut self.ui.elemento_jogo {
            ui.add(
                egui::TextEdit::multiline(texto)
                    .font(egui::TextStyle::Monospace)
                    .desired_rows(8)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal(|ui| {
                if ui.button("Aplicar RON").clicked() {
                    pronto = Some(texto.clone());
                }
                if ui.button("Cancelar").clicked() {
                    fechar = true;
                }
            });
            if let Some(e) = erro {
                ui.colored_label(Color32::from_rgb(230, 90, 90), e.as_str());
            }
        }
        if fechar {
            self.ui.elemento_jogo = None;
        }
        pronto
    }

    fn erro_ron(&mut self, e: String) {
        if let Some((.., erro)) = &mut self.ui.elemento_jogo {
            *erro = Some(e);
        }
    }

    fn secao_objetivos(&mut self, ui: &mut egui::Ui, objetivos: &[Objetivo]) {
        ui.horizontal(|ui| {
            ui.heading("Objetivos");
            if ui.small_button("+ novo").clicked() {
                let n = objetivos.len() + 1;
                let mut id = format!("objetivo_{n}");
                let mut k = n;
                while objetivos.iter().any(|o| o.id == id) {
                    k += 1;
                    id = format!("objetivo_{k}");
                }
                self.aplicar_jogo(GameOp::Adicionar {
                    elemento: Elemento::Objetivo(Objetivo {
                        id: id.clone(),
                        titulo: "Novo objetivo".into(),
                        descricao: String::new(),
                        depende_de: Vec::new(),
                        opcional: false,
                        oculto: false,
                        concluir: Some("time() > 10".into()),
                        falhar: None,
                        ao_ativar: Vec::new(),
                        ao_concluir: Vec::new(),
                        ao_falhar: Vec::new(),
                    }),
                    indice: None,
                });
                self.ui.foco_jogo = Some(id);
            }
        });
        for o in objetivos {
            self.cabecalho_elemento("objetivo", &o.id, &o.titulo)
                .show(ui, |ui| {
                    let mut novo = o.clone();
                    let chave = ui.scope_id().with(("obj-edicao", &o.id));
                    let mut buf: (String, String, String, String, String) =
                        ui.data(|d| d.get_temp(chave)).unwrap_or_else(|| {
                            (
                                o.titulo.clone(),
                                o.descricao.clone(),
                                o.concluir.clone().unwrap_or_default(),
                                o.falhar.clone().unwrap_or_default(),
                                o.depende_de.join(", "),
                            )
                        });
                    egui::Grid::new(("obj", &o.id))
                        .num_columns(2)
                        .show(ui, |ui| {
                            ui.label("título");
                            ui.text_edit_singleline(&mut buf.0);
                            ui.end_row();
                            ui.label("descrição");
                            ui.text_edit_singleline(&mut buf.1);
                            ui.end_row();
                            ui.label("concluir quando");
                            ui.add(
                                egui::TextEdit::singleline(&mut buf.2)
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.end_row();
                            ui.label("falhar quando");
                            ui.add(
                                egui::TextEdit::singleline(&mut buf.3)
                                    .font(egui::TextStyle::Monospace),
                            );
                            ui.end_row();
                            ui.label("depende de");
                            ui.text_edit_singleline(&mut buf.4);
                            ui.end_row();
                            ui.label("opções");
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut novo.opcional, "opcional");
                                ui.checkbox(&mut novo.oculto, "oculto");
                            });
                            ui.end_row();
                        });
                    novo.titulo = buf.0.clone();
                    novo.descricao = buf.1.clone();
                    novo.concluir = (!buf.2.trim().is_empty()).then(|| buf.2.trim().to_string());
                    novo.falhar = (!buf.3.trim().is_empty()).then(|| buf.3.trim().to_string());
                    novo.depende_de = buf
                        .4
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect();
                    let mudou = novo != *o;
                    ui.data_mut(|d| d.insert_temp(chave, buf));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(mudou, egui::Button::new("Aplicar"))
                            .clicked()
                        {
                            self.aplicar_jogo(GameOp::Substituir {
                                elemento: Elemento::Objetivo(novo.clone()),
                            });
                            ui.data_mut(|d| {
                                d.remove::<(String, String, String, String, String)>(chave)
                            });
                        }
                        if ui
                            .add_enabled(mudou, egui::Button::new("Descartar"))
                            .clicked()
                        {
                            ui.data_mut(|d| {
                                d.remove::<(String, String, String, String, String)>(chave)
                            });
                        }
                        if ui.button("Remover").clicked() {
                            self.aplicar_jogo(GameOp::Remover {
                                tipo: TipoElemento::Objetivo,
                                id: o.id.clone(),
                            });
                        }
                    });
                    if let Some(t) = self.editor_ron_elemento(ui, "objetivo", &o.id, ron_bonito(o))
                    {
                        match ron::from_str::<Objetivo>(&t) {
                            Ok(x) => {
                                self.aplicar_jogo(GameOp::Substituir {
                                    elemento: Elemento::Objetivo(x),
                                });
                                self.ui.elemento_jogo = None;
                            }
                            Err(e) => self.erro_ron(e.to_string()),
                        }
                    }
                });
        }
    }

    fn secao_finais(&mut self, ui: &mut egui::Ui, finais: &[Final], vitoria: bool) {
        let (nome, tipo) = if vitoria {
            ("Vitória", TipoElemento::Vitoria)
        } else {
            ("Derrota", TipoElemento::Derrota)
        };
        ui.horizontal(|ui| {
            ui.heading(nome);
            if ui.small_button("+ novo").clicked() {
                let base = if vitoria { "vitoria" } else { "derrota" };
                let mut id = base.to_string();
                let mut k = 1;
                while finais.iter().any(|f| f.id == id) {
                    k += 1;
                    id = format!("{base}_{k}");
                }
                let f = Final {
                    id: id.clone(),
                    titulo: if vitoria {
                        "Venceu".into()
                    } else {
                        "Perdeu".into()
                    },
                    condicoes: vec![if vitoria {
                        "objectives_done()".into()
                    } else {
                        "dead(\"jogador\")".into()
                    }],
                    qualquer: false,
                    saida: Saida::default(),
                };
                self.aplicar_jogo(GameOp::Adicionar {
                    elemento: if vitoria {
                        Elemento::Vitoria(f)
                    } else {
                        Elemento::Derrota(f)
                    },
                    indice: None,
                });
                self.ui.foco_jogo = Some(id);
            }
        });
        for f in finais {
            self.cabecalho_elemento(nome, &f.id, &f.titulo)
                .show(ui, |ui| {
                    let chave = ui.scope_id().with(("final", &f.id));
                    let mut buf: (String, String, bool) = ui
                        .data(|d| d.get_temp(chave))
                        .unwrap_or_else(|| (f.titulo.clone(), linhas(&f.condicoes), f.qualquer));
                    ui.horizontal(|ui| {
                        ui.label("título");
                        ui.text_edit_singleline(&mut buf.0);
                    });
                    ui.label("condições (uma por linha):");
                    ui.add(
                        egui::TextEdit::multiline(&mut buf.1)
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(2)
                            .desired_width(f32::INFINITY),
                    );
                    ui.checkbox(&mut buf.2, "basta uma das condições");
                    let mut novo = f.clone();
                    novo.titulo = buf.0.clone();
                    novo.condicoes = de_linhas(&buf.1);
                    novo.qualquer = buf.2;
                    let mudou = novo != *f;
                    ui.data_mut(|d| d.insert_temp(chave, buf));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(mudou, egui::Button::new("Aplicar"))
                            .clicked()
                        {
                            self.aplicar_jogo(GameOp::Substituir {
                                elemento: if vitoria {
                                    Elemento::Vitoria(novo.clone())
                                } else {
                                    Elemento::Derrota(novo.clone())
                                },
                            });
                            ui.data_mut(|d| d.remove::<(String, String, bool)>(chave));
                        }
                        if ui
                            .add_enabled(mudou, egui::Button::new("Descartar"))
                            .clicked()
                        {
                            ui.data_mut(|d| d.remove::<(String, String, bool)>(chave));
                        }
                        if ui.button("Remover").clicked() {
                            self.aplicar_jogo(GameOp::Remover {
                                tipo,
                                id: f.id.clone(),
                            });
                        }
                    });
                });
        }
    }

    fn secao_gatilhos(&mut self, ui: &mut egui::Ui, gatilhos: &[Gatilho]) {
        ui.horizontal(|ui| {
            ui.heading("Gatilhos");
            if ui.small_button("+ novo no foco").clicked() {
                let mut id = "gatilho".to_string();
                let mut k = 1;
                while gatilhos.iter().any(|g| g.id == id) {
                    k += 1;
                    id = format!("gatilho_{k}");
                }
                let g = Gatilho::new(
                    &id,
                    Volume::Caixa {
                        centro: self.vp.foco + Vec3::Y,
                        meia: Vec3::splat(1.5),
                        rotacao: Quat::IDENTITY,
                    },
                );
                self.aplicar_jogo(GameOp::Adicionar {
                    elemento: Elemento::Gatilho(g),
                    indice: None,
                });
                self.ui.foco_jogo = Some(id);
            }
        });
        for g in gatilhos {
            let titulo = if g.nome.is_empty() {
                "gatilho"
            } else {
                &g.nome
            };
            self.cabecalho_elemento("gatilho", &g.id, titulo)
                .show(ui, |ui| {
                    ui.label(format!(
                        "{} · {} efeito(s) ao entrar, {} ao sair{}{}",
                        match &g.volume {
                            Volume::Caixa { centro, meia, .. } => format!(
                                "caixa em ({:.1}, {:.1}, {:.1}) ± ({:.1}, {:.1}, {:.1})",
                                centro.x, centro.y, centro.z, meia.x, meia.y, meia.z
                            ),
                            outro => format!("{outro:?}").chars().take(60).collect(),
                        },
                        g.ao_entrar.len(),
                        g.ao_sair.len(),
                        if g.uma_vez { " · uma vez" } else { "" },
                        if g.ativo { "" } else { " · desligado" }
                    ));
                    ui.horizontal(|ui| {
                        let mut ativo = g.ativo;
                        if ui.checkbox(&mut ativo, "ativo").changed() {
                            let mut n = g.clone();
                            n.ativo = ativo;
                            self.aplicar_jogo(GameOp::Substituir {
                                elemento: Elemento::Gatilho(n),
                            });
                        }
                        let mut uma = g.uma_vez;
                        if ui.checkbox(&mut uma, "uma vez").changed() {
                            let mut n = g.clone();
                            n.uma_vez = uma;
                            self.aplicar_jogo(GameOp::Substituir {
                                elemento: Elemento::Gatilho(n),
                            });
                        }
                        if ui.button("Remover").clicked() {
                            self.aplicar_jogo(GameOp::Remover {
                                tipo: TipoElemento::Gatilho,
                                id: g.id.clone(),
                            });
                        }
                    });
                    if let Some(t) = self.editor_ron_elemento(ui, "gatilho", &g.id, ron_bonito(g)) {
                        match ron::from_str::<Gatilho>(&t) {
                            Ok(x) => {
                                self.aplicar_jogo(GameOp::Substituir {
                                    elemento: Elemento::Gatilho(x),
                                });
                                self.ui.elemento_jogo = None;
                            }
                            Err(e) => self.erro_ron(e.to_string()),
                        }
                    }
                });
        }
    }

    /// Analisa a fase do mundo vivo (botão Analisar e roteiro `AnalisarFase`): guarda o
    /// resultado para o painel e avisa o resumo. `false` sem projeto aberto.
    pub(crate) fn analisar_fase(&mut self) -> bool {
        let Some(s) = &self.sessao else {
            return false;
        };
        let a = s.handle.with(|e| e.analyze_game());
        if a.simulacao {
            // sem objetivos, vitória nem derrota: não há partida a analisar
            self.avisar(format!(
                "análise da fase: cena de simulação (sem regras de jogo), {} problema(s)",
                a.problemas.len()
            ));
        } else {
            self.avisar(format!(
                "análise da fase: {} problema(s), vitória {}alcançável",
                a.problemas.len(),
                if a.vitoria_alcancavel { "" } else { "in" }
            ));
        }
        self.ui.analise = Some(a);
        true
    }

    fn secao_analise(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.heading("Análise da fase");
            if ui.button("Analisar").clicked() {
                self.analisar_fase();
            }
        });
        let Some(a) = self.ui.analise.clone() else {
            ui.label("Clique em Analisar para checar objetivos bloqueados, ciclos e finais inalcançáveis.");
            return;
        };
        if a.simulacao {
            // sem objetivos, vitória nem derrota: não há partida, e isso não é problema
            ui.label("Cena de simulação (sem regras de jogo)");
        } else {
            ui.label(format!(
                "vitória {} · derrota {} · ordem: {}",
                if a.vitoria_alcancavel {
                    "alcançável"
                } else {
                    "INALCANÇÁVEL"
                },
                if a.derrota_alcancavel {
                    "alcançável"
                } else {
                    "inalcançável"
                },
                if a.ordem_objetivos.is_empty() {
                    "-".to_string()
                } else {
                    a.ordem_objetivos.join(" > ")
                }
            ));
        }
        for (o, motivo) in &a.objetivos_bloqueados {
            ui.colored_label(
                Color32::from_rgb(240, 170, 80),
                format!("bloqueado: {o} ({motivo})"),
            );
        }
        for c in &a.ciclos {
            ui.colored_label(
                Color32::from_rgb(240, 110, 100),
                format!("ciclo: {}", c.join(" > ")),
            );
        }
        if a.problemas.is_empty() {
            ui.colored_label(
                Color32::from_rgb(110, 210, 130),
                "nenhum problema encontrado",
            );
        }
        for p in &a.problemas {
            let cor = match p.gravidade {
                Gravidade::Erro => Color32::from_rgb(240, 110, 100),
                Gravidade::Aviso => Color32::from_rgb(240, 190, 90),
            };
            let r = ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("[{}] {}: {}", p.codigo, p.local, p.mensagem))
                        .color(cor),
                )
                .sense(egui::Sense::click()),
            );
            if r.on_hover_text("clique para ir ao elemento").clicked() {
                self.ir_para_problema(&p.local, &p.mensagem);
            }
        }
    }

    /// Foca o elemento de jogo ou a entidade citada num problema.
    fn ir_para_problema(&mut self, local: &str, mensagem: &str) {
        let Some(d) = &self.dados else {
            return;
        };
        let g = &d.cena.game;
        let ids: Vec<String> = g
            .objetivos
            .iter()
            .map(|o| o.id.clone())
            .chain(g.gatilhos.iter().map(|x| x.id.clone()))
            .chain(g.vitoria.iter().map(|x| x.id.clone()))
            .chain(g.derrota.iter().map(|x| x.id.clone()))
            .collect();
        let citado = |id: &str| {
            local.contains(&format!("'{id}'"))
                || local.contains(&format!("\"{id}\""))
                || local.contains(&format!("[{id}]"))
                || local
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|p| p == id)
        };
        if let Some(id) = ids.iter().find(|id| citado(id)) {
            self.ui.foco_jogo = Some(id.clone());
            return;
        }
        let ent = d
            .cena
            .entidades
            .iter()
            .find(|e| citado(&e.id) || mensagem.contains(&format!("\"{}\"", e.id)))
            .map(|e| e.id.clone());
        if let Some(id) = ent {
            self.modelo.selecionar(vec![id]);
            self.fila.push(Comando::FocarSelecao);
        } else {
            self.avisar_erro(format!("não achei o elemento de '{local}'"));
        }
    }

    /// Painel de jogo.
    pub(crate) fn painel_jogo(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.dados else {
            return;
        };
        let g = d.cena.game.clone();
        let objetivos_vivos = d.objetivos.clone();
        let resultado = d.resultado.clone();
        let vars = d.variaveis.clone();
        ui.label(format!(
            "Partida: {} · jogador: {}",
            match &resultado {
                game::Outcome::Jogando => "jogando".to_string(),
                game::Outcome::Venceu(f) => format!("venceu ({f:?})"),
                game::Outcome::Perdeu(f) => format!("perdeu ({f:?})"),
            },
            g.jogador.as_deref().unwrap_or("-")
        ));
        egui::CollapsingHeader::new(format!("Estado dos objetivos ({})", objetivos_vivos.len()))
            .id_salt("objetivos-vivos")
            .show(ui, |ui| {
                for o in &objetivos_vivos {
                    ui.label(format!("{} · {} · {}", o.id, o.status.as_str(), o.titulo));
                }
            });
        egui::CollapsingHeader::new(format!("Variáveis ({})", vars.len()))
            .id_salt("variaveis")
            .show(ui, |ui| {
                for (k, v) in &vars {
                    ui.label(format!("{k} = {}", v.to_ron()));
                }
            });
        ui.horizontal(|ui| {
            ui.label("condição:");
            ui.add(
                egui::TextEdit::singleline(&mut self.ui.expressao)
                    .font(egui::TextStyle::Monospace)
                    .hint_text("distance(\"player\",\"porta\") < 2")
                    .desired_width(200.0),
            );
            if ui.button("Avaliar").clicked()
                && let Some(s) = &self.sessao
            {
                let ex = self.ui.expressao.clone();
                self.ui.resultado_expressao =
                    Some(s.handle.with(|e| e.evaluate(&ex).map(|v| v.to_ron())));
            }
        });
        match &self.ui.resultado_expressao {
            Some(Ok(v)) => {
                ui.colored_label(Color32::from_rgb(110, 210, 130), format!("= {v}"));
            }
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
            }
            None => {}
        }
        ui.separator();
        self.secao_objetivos(ui, &g.objetivos);
        ui.separator();
        self.secao_gatilhos(ui, &g.gatilhos);
        ui.separator();
        self.secao_finais(ui, &g.vitoria, true);
        ui.separator();
        self.secao_finais(ui, &g.derrota, false);
        ui.separator();
        self.secao_analise(ui);
    }

    /// Painel de problemas (validação do projeto).
    pub(crate) fn painel_problemas(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("Validar projeto").clicked() {
                self.fila.push(Comando::Validar);
            }
            if let Some(d) = &self.ui.diagnosticos {
                let (e, a, _) = world::project::summarize(d);
                ui.label(format!("{e} erro(s), {a} aviso(s)"));
            }
        });
        // o que o mundo aberto recusou ou não conhece aparece sem precisar validar
        let mut diags = self
            .dados
            .as_ref()
            .map(|d| d.problemas_materiais.clone())
            .unwrap_or_default();
        match &self.ui.diagnosticos {
            Some(v) => {
                let outros: Vec<_> = v.iter().filter(|d| !diags.contains(d)).cloned().collect();
                diags.extend(outros);
            }
            None => {
                ui.label("Clique em Validar projeto (cenas, prefabs e materiais).");
                if diags.is_empty() {
                    return;
                }
            }
        }
        if diags.is_empty() {
            ui.colored_label(
                Color32::from_rgb(110, 210, 130),
                "nenhum problema encontrado",
            );
        }
        let cena_atual = self
            .dados
            .as_ref()
            .map(|d| d.cena_caminho.clone())
            .unwrap_or_default();
        for d in diags {
            let cor = match d.severidade {
                world::Severity::Erro => Color32::from_rgb(240, 110, 100),
                world::Severity::Aviso => Color32::from_rgb(240, 190, 90),
            };
            let r = ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "{}:{}:{} [{}] {}",
                        d.arquivo, d.linha, d.coluna, d.codigo, d.mensagem
                    ))
                    .color(cor)
                    .monospace(),
                )
                .sense(egui::Sense::click()),
            );
            if r.on_hover_text("clique: abrir a cena e selecionar a entidade citada")
                .clicked()
            {
                if d.arquivo.ends_with(".scene.ron") && d.arquivo != cena_atual {
                    self.fila.push(Comando::AbrirCena(d.arquivo.clone()));
                } else {
                    self.ir_para_problema(&d.mensagem, &d.mensagem);
                }
            }
        }
    }
}
