//! Painéis do editor: barra de menus, barra de ferramentas e os painéis laterais e inferior com
//! abas (hierarquia, ambiente, câmeras, jogo; inspetor, Claude/MCP, scripts; linha do tempo,
//! snapshots e replays, histórico, logs, problemas).

mod ambiente;
mod cameras;
pub(crate) mod chat;
mod claude;
pub(crate) mod consentimento;
mod hierarquia;
mod historico;
pub(crate) mod ia;
mod inspetor;
pub(crate) mod inspetor_hibrido;
mod jogo;
pub(crate) mod linha_tempo;
mod logs;
mod replays;
mod scripts;

use crate::app::EditorApp;
use crate::camera_editor::{FonteVista, ModoVista};
use crate::comandos::{Comando, RecortePrint};
use crate::ecs::{Aba, EstadoVisual, Ferramenta, ModoFerramenta, Paineis};
use render::{DebugView, QualityPreset};

/// Nome do modo visual do viewport.
pub fn nome_modo_visual(m: render::VisualMode) -> &'static str {
    match m {
        render::VisualMode::Malhas => "Malhas",
        render::VisualMode::Particulas => "Partículas (depuração)",
    }
}

/// Selo "Claude" (autor das alterações feitas pelo MCP).
pub fn selo_claude(ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new(" Claude ")
            .background_color(egui::Color32::from_rgb(204, 120, 70))
            .color(egui::Color32::WHITE)
            .small()
            .strong(),
    );
}

/// Selo do autor de uma edição.
pub fn selo_autor(ui: &mut egui::Ui, autor: world::Author) {
    match autor {
        world::Author::Claude => selo_claude(ui),
        world::Author::User => {
            ui.label(
                egui::RichText::new(" você ")
                    .background_color(egui::Color32::from_rgb(70, 110, 170))
                    .color(egui::Color32::WHITE)
                    .small(),
            );
        }
        world::Author::Script => {
            ui.label(
                egui::RichText::new(" script ")
                    .background_color(egui::Color32::from_rgb(90, 140, 90))
                    .color(egui::Color32::WHITE)
                    .small(),
            );
        }
        world::Author::AiBuilder => {
            ui.label(
                egui::RichText::new(" IA ")
                    .background_color(egui::Color32::from_rgb(140, 90, 170))
                    .color(egui::Color32::WHITE)
                    .small(),
            );
        }
    }
}

/// Nome do menu do projeto na barra: os avisos que mandam a pessoa a ele usam o mesmo.
pub(crate) const MENU_PROJETO: &str = "Projeto";

impl EditorApp {
    /// Barra de menus.
    pub(crate) fn menus(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("menus").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                self.menu_projeto(ui);
                self.menu_editar(ui);
                self.menu_ver(ui);
                self.menu_simulacao(ui);
                ui.menu_button("Ferramentas externas", |ui| {
                    if ui.button("Ferramentas externas...").clicked() {
                        self.ferramentas.tela_aberta = true;
                    }
                    if ui.button("Abrir o Blender").clicked() {
                        self.fila.push(Comando::AbrirNoBlender(String::new()));
                    }
                    if ui
                        .add_enabled(
                            self.sessao.is_some(),
                            egui::Button::new("Ligar um Blender aberto..."),
                        )
                        .clicked()
                    {
                        self.convidar_blender();
                    }
                    if ui.button("Assistente da primeira abertura...").clicked() {
                        self.ferramentas.assistente_aberto = true;
                    }
                    if ui
                        .add_enabled(
                            !self.ferramentas.detectando(),
                            egui::Button::new("Verificar de novo"),
                        )
                        .clicked()
                    {
                        self.ferramentas.verificar_de_novo();
                    }
                });
                ui.menu_button("Claude/MCP", |ui| {
                    if ui.button("Painel do Claude/MCP").clicked() {
                        self.modelo.m::<Paineis>().mostrar(Aba::Claude);
                    }
                    let ro = self
                        .sessao
                        .as_ref()
                        .and_then(|s| s.mcp.as_ref())
                        .map(|m| m.servidor.permissoes().config().somente_leitura);
                    if let Some(mut ro) = ro
                        && ui.checkbox(&mut ro, "Modo somente leitura").changed()
                        && let Some(m) = self.sessao.as_ref().and_then(|s| s.mcp.as_ref())
                        && let Err(e) = m.servidor.permissoes().definir_somente_leitura(ro)
                    {
                        self.avisar_erro(format!("permissões: {e}"));
                    }
                    if ui.button("Registrar no Claude Code...").clicked() {
                        self.ferramentas.tela_aberta = true;
                    }
                });
                ui.menu_button("Ajuda", |ui| {
                    if ui.button("Atalhos").clicked() {
                        self.ui.dialogos.atalhos = true;
                    }
                    if ui.button("Sobre").clicked() {
                        self.ui.dialogos.sobre = true;
                    }
                });
            });
        });
    }

    fn menu_projeto(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(MENU_PROJETO, |ui| {
            if ui.button("Novo...").clicked() {
                self.dialogo_novo();
            }
            if ui.button("Abrir...").clicked() {
                self.dialogo_abrir();
            }
            ui.menu_button("Recentes", |ui| {
                for p in self.prefs.recentes.clone() {
                    if ui.button(p.display().to_string()).clicked() {
                        self.fila.push(Comando::AbrirProjeto {
                            pasta: p,
                            cena: None,
                        });
                    }
                }
            });
            let aberto = self.sessao.is_some();
            ui.separator();
            ui.add_enabled_ui(aberto, |ui| {
                ui.menu_button("Abrir cena", |ui| {
                    let cenas = self.cadastro.cenas().to_vec();
                    for c in cenas {
                        if ui.button(&c).clicked() {
                            self.fila.push(Comando::AbrirCena(c));
                        }
                    }
                });
                if ui.button("Salvar cena (Ctrl+S)").clicked() {
                    self.fila.push(Comando::SalvarCena(String::new()));
                }
                if ui.button("Salvar cena como...").clicked() {
                    let atual = self
                        .dados
                        .as_ref()
                        .map(|d| d.cena_caminho.clone())
                        .unwrap_or_else(|| "cenas/nova.scene.ron".into());
                    self.ui.dialogos.salvar_como = Some(atual);
                }
                if ui.button("Empacotar...").clicked() {
                    let padrao = self
                        .sessao
                        .as_ref()
                        .map(|s| {
                            let nome = s.info.projeto.replace([' ', '/', '\\'], "_");
                            s.projeto
                                .parent()
                                .unwrap_or(&s.projeto)
                                .join(format!("{nome}.evpack"))
                                .display()
                                .to_string()
                        })
                        .unwrap_or_default();
                    self.ui.dialogos.empacotar = Some(padrao);
                }
                if ui.button("Exportar jogo...").clicked() {
                    self.dialogo_exportar();
                }
                self.menu_materiais(ui);
                if ui.button("Validar projeto").clicked() {
                    self.fila.push(Comando::Validar);
                }
                if ui.button("Fechar projeto").clicked() {
                    self.fila.push(Comando::FecharProjeto);
                }
            });
            ui.separator();
            if ui.button("Sair").clicked() {
                self.fila.push(Comando::Sair);
            }
        });
    }

    fn menu_editar(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Editar", |ui| {
            let (desf, ref_) = self.pode_desfazer_refazer();
            if ui
                .add_enabled(desf, egui::Button::new("Desfazer").shortcut_text("Ctrl+Z"))
                .clicked()
            {
                self.fila.push(Comando::Desfazer);
            }
            if ui
                .add_enabled(ref_, egui::Button::new("Refazer").shortcut_text("Ctrl+Y"))
                .clicked()
            {
                self.fila.push(Comando::Refazer);
            }
            ui.separator();
            let tem_sel = self.modelo.selecao_principal().is_some();
            if ui
                .add_enabled(
                    tem_sel,
                    egui::Button::new("Duplicar").shortcut_text("Ctrl+D"),
                )
                .clicked()
            {
                self.duplicar_selecao();
            }
            if ui
                .add_enabled(
                    tem_sel,
                    egui::Button::new("Remover").shortcut_text("Delete"),
                )
                .clicked()
            {
                self.remover_selecao();
            }
            if ui.button("Limpar seleção").clicked() {
                self.modelo.selecionar(Vec::new());
            }
        });
    }

    fn menu_ver(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Ver", |ui| {
            ui.menu_button("Painel de desempenho", |ui| {
                let antes = (self.stats.nivel(), self.stats.canto);
                for (n, nome) in [
                    (0, "Desligado"),
                    (1, "Quadros por segundo"),
                    (2, "Processador, placa e memória"),
                    (3, "Completo"),
                ] {
                    if ui.radio(self.stats.nivel() == n, nome).clicked() {
                        self.stats.definir(n);
                    }
                }
                ui.separator();
                for c in runtime::stats::Canto::TODOS {
                    ui.radio_value(&mut self.stats.canto, c, c.nome());
                }
                ui.weak("F3 liga e desliga · Ctrl+Shift+Alt+S troca o nível");
                if antes != (self.stats.nivel(), self.stats.canto) {
                    self.guardar_painel();
                }
            });
            let rotulo = if self.desempenho.is_some() {
                "Parar e exportar desempenho (Ctrl+Shift+F12)"
            } else {
                "Gravar desempenho (Ctrl+Shift+F12)"
            };
            if ui
                .button(rotulo)
                .on_hover_text(
                    "Grava cada quadro (CPU da interface, espera pela simulação, extração por \
                     etapa, render na CPU e na GPU, uso de CPU do processo e do sistema, custo \
                     do passo) e, ao parar, exporta .csv e um resumo .md em \
                     <projeto>/.evengia/desempenho/.",
                )
                .clicked()
            {
                self.alternar_desempenho();
                ui.close();
            }
            ui.separator();
            {
                let mut p = self.modelo.m::<Paineis>();
                ui.checkbox(&mut p.esquerda, "Painel esquerdo");
                ui.checkbox(&mut p.direita, "Painel direito");
                ui.checkbox(&mut p.baixo, "Painel de baixo");
            }
            ui.menu_button("Painéis", |ui| {
                for a in Aba::ESQUERDA
                    .into_iter()
                    .chain(Aba::DIREITA)
                    .chain(Aba::BAIXO)
                {
                    if ui.button(a.nome()).clicked() {
                        self.modelo.m::<Paineis>().mostrar(a);
                    }
                }
            });
            ui.separator();
            ui.menu_button("Visualização de depuração", |ui| {
                let atual = self.modelo.r::<EstadoVisual>().visualizacao;
                for (i, v) in DebugView::ALL.into_iter().enumerate() {
                    if ui
                        .selectable_label(
                            atual == v,
                            format!("{} ({})", nome_visualizacao(v), i + 1),
                        )
                        .clicked()
                    {
                        self.fila.push(Comando::Visualizacao(v));
                    }
                }
            });
            ui.menu_button("Malhas / partículas", |ui| {
                let atual = self.modelo.r::<EstadoVisual>().modo_visual;
                for m in [render::VisualMode::Malhas, render::VisualMode::Particulas] {
                    if ui
                        .selectable_label(atual == m, format!("{} (P)", nome_modo_visual(m)))
                        .clicked()
                    {
                        self.fila.push(Comando::ModoVisual(m));
                    }
                }
            });
            ui.menu_button("Qualidade", |ui| {
                let atual = self.modelo.r::<EstadoVisual>().qualidade;
                for q in QualityPreset::ALL {
                    if ui.selectable_label(atual == q, q.nome()).clicked() {
                        self.fila.push(Comando::Qualidade(q));
                    }
                }
            });
            ui.menu_button("Projeção do editor", |ui| {
                for m in [
                    ModoVista::Perspectiva,
                    ModoVista::OrtoLateral,
                    ModoVista::OrtoSuperior,
                ] {
                    if ui
                        .selectable_label(self.camera.modo == m, m.nome())
                        .clicked()
                    {
                        self.fila.push(Comando::ModoVista(m));
                    }
                }
            });
            ui.menu_button("Câmera do viewport", |ui| self.lista_fontes_vista(ui));
            ui.separator();
            {
                let mut v = self.modelo.m::<EstadoVisual>();
                ui.checkbox(&mut v.icones, "Ícones das entidades");
                ui.checkbox(&mut v.grade, "Grade");
                ui.checkbox(&mut v.liquidos, "Superfície dos líquidos");
            }
            ui.separator();
            if ui.button("Print do viewport...").clicked() {
                let arquivo = self.arquivo_print("viewport");
                self.fila.push(Comando::Print {
                    arquivo,
                    recorte: RecortePrint::Viewport,
                });
            }
        });
    }

    /// Arquivo de print padrão (`<projeto>/.evengia/prints/<nome>_<passo>.png`).
    pub(crate) fn arquivo_print(&self, nome: &str) -> std::path::PathBuf {
        let base = self
            .sessao
            .as_ref()
            .map(|s| s.projeto.join(".evengia").join("prints"))
            .unwrap_or_else(|| std::env::temp_dir().join("evengia-prints"));
        let passo = self.dados.as_ref().map_or(0, |d| d.passo);
        base.join(format!("{nome}_{passo}_{}.png", self.quadros))
    }

    fn lista_fontes_vista(&mut self, ui: &mut egui::Ui) {
        let d = self.ui.transicao_camera;
        if ui
            .selectable_label(self.camera.fonte == FonteVista::Editor, "Câmera do editor")
            .clicked()
        {
            self.fila.push(Comando::Vista {
                fonte: FonteVista::Editor,
                transicao_s: d,
            });
        }
        if ui
            .selectable_label(
                self.camera.fonte == FonteVista::Ativa,
                "Câmera ativa do jogo",
            )
            .clicked()
        {
            self.fila.push(Comando::Vista {
                fonte: FonteVista::Ativa,
                transicao_s: d,
            });
        }
        let cams: Vec<(String, String)> = self
            .dados
            .as_ref()
            .map(|x| {
                x.cameras
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect()
            })
            .unwrap_or_default();
        for (id, nome) in cams {
            let f = FonteVista::Cena(id.clone());
            if ui
                .selectable_label(self.camera.fonte == f, format!("{nome} ({id})"))
                .clicked()
            {
                self.fila.push(Comando::Vista {
                    fonte: f,
                    transicao_s: d,
                });
            }
        }
    }

    fn menu_simulacao(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Simulação", |ui| {
            let tocando = self.dados.as_ref().is_some_and(|d| d.tocando);
            ui.add_enabled_ui(self.sessao.is_some(), |ui| {
                if ui
                    .button(if tocando {
                        "Pausar (Espaço)"
                    } else {
                        "Tocar (Espaço)"
                    })
                    .clicked()
                {
                    self.fila.push(Comando::AlternarTocar);
                }
                if ui.button("Parar (volta ao estado da cena)").clicked() {
                    self.fila.push(Comando::PararJogo);
                }
                if ui.button("Jogar em janela").clicked() {
                    self.pedir_janela_jogo();
                }
                ui.checkbox(
                    &mut self.jogar.completo,
                    "Ao tocar, mostrar a interface do jogo, com som e controles",
                );
                ui.separator();
                if ui.button("Avançar um passo (.)").clicked() {
                    self.fila.push(Comando::Passo(1));
                }
                if ui.button("Voltar 1 s (,)").clicked() {
                    self.fila.push(Comando::Voltar(60));
                }
                if ui.button("Reiniciar (refaz o mundo da cena)").clicked() {
                    self.fila.push(Comando::Reiniciar);
                }
                ui.menu_button("Velocidade", |ui| {
                    for v in [0.1f32, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0] {
                        if ui.button(format!("×{v}")).clicked() {
                            self.fila.push(Comando::Velocidade(v));
                        }
                    }
                });
                ui.menu_button("Acelerar eras", |ui| {
                    for anos in [1.0f64, 10.0, 100.0, 1000.0] {
                        if ui.button(format!("{anos} anos")).clicked() {
                            self.fila.push(Comando::AcelerarEras {
                                anos,
                                snapshot: None,
                            });
                        }
                    }
                    if ui.button("Linha do tempo...").clicked() {
                        self.modelo.m::<Paineis>().mostrar(Aba::LinhaDoTempo);
                    }
                });
                let gravando = self.dados.as_ref().is_some_and(|d| d.gravando);
                if !gravando {
                    if ui.button("Gravar replay").clicked() {
                        self.fila.push(Comando::GravarReplay(String::new()));
                    }
                } else if ui.button("Parar gravação").clicked() {
                    self.fila.push(Comando::PararGravacao);
                }
                if ui.button("Abrir replay...").clicked() {
                    self.dialogo_abrir_replay();
                }
            });
        });
    }

    /// Barra de ferramentas abaixo dos menus.
    pub(crate) fn barra_ferramentas(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("ferramentas").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                {
                    let mut f = self.modelo.m::<Ferramenta>();
                    for m in [
                        ModoFerramenta::Selecionar,
                        ModoFerramenta::Mover,
                        ModoFerramenta::Girar,
                        ModoFerramenta::Escalar,
                        ModoFerramenta::Pincel,
                    ] {
                        let curto = match m {
                            ModoFerramenta::Selecionar => "Selecionar",
                            ModoFerramenta::Mover => "Mover",
                            ModoFerramenta::Girar => "Girar",
                            ModoFerramenta::Escalar => "Escalar",
                            ModoFerramenta::Pincel => "Pincel",
                        };
                        if ui
                            .selectable_label(f.modo == m, curto)
                            .on_hover_text(m.nome())
                            .clicked()
                        {
                            f.modo = m;
                        }
                    }
                    ui.checkbox(&mut f.local, "local");
                    ui.label("encaixe");
                    ui.add(
                        egui::DragValue::new(&mut f.passo_mover)
                            .range(0.0..=10.0)
                            .speed(0.05)
                            .suffix(" m"),
                    );
                    ui.add(
                        egui::DragValue::new(&mut f.passo_girar)
                            .range(0.0..=90.0)
                            .speed(0.5)
                            .suffix("°"),
                    );
                }
                if self.modelo.r::<Ferramenta>().modo == ModoFerramenta::Pincel {
                    ui.separator();
                    self.opcoes_pincel(ui);
                }
                ui.separator();
                let aberto = self.sessao.is_some();
                let tocando = self.dados.as_ref().is_some_and(|d| d.tocando);
                ui.add_enabled_ui(aberto, |ui| {
                    if ui
                        .button(if tocando { "Pausar" } else { "Tocar" })
                        .on_hover_text("Espaço")
                        .clicked()
                    {
                        self.fila.push(Comando::AlternarTocar);
                    }
                    if ui
                        .button("Parar")
                        .on_hover_text("O mundo volta ao estado da cena")
                        .clicked()
                    {
                        self.fila.push(Comando::PararJogo);
                    }
                    if ui
                        .button("Jogar em janela")
                        .on_hover_text("Abre o jogo como o jogador vê, em outra janela")
                        .clicked()
                    {
                        self.pedir_janela_jogo();
                    }
                    if ui.button("Passo").on_hover_text(".").clicked() {
                        self.fila.push(Comando::Passo(1));
                    }
                    if ui.button("Voltar 1 s").on_hover_text(",").clicked() {
                        self.fila.push(Comando::Voltar(60));
                    }
                    if ui.button("Reiniciar").clicked() {
                        self.fila.push(Comando::Reiniciar);
                    }
                    let mut v = self.dados.as_ref().map_or(1.0, |d| d.velocidade);
                    if ui
                        .add(
                            egui::Slider::new(&mut v, 0.05..=16.0)
                                .logarithmic(true)
                                .text("×")
                                .max_decimals(2),
                        )
                        .changed()
                    {
                        self.fila.push(Comando::Velocidade(v));
                    }
                });
                ui.separator();
                let atual = self.modelo.r::<EstadoVisual>().visualizacao;
                egui::ComboBox::from_id_salt("visualizacao")
                    .selected_text(nome_visualizacao(atual))
                    .show_ui(ui, |ui| {
                        for v in DebugView::ALL {
                            if ui
                                .selectable_label(atual == v, nome_visualizacao(v))
                                .clicked()
                            {
                                self.fila.push(Comando::Visualizacao(v));
                            }
                        }
                    });
                let modo = self.camera.modo;
                egui::ComboBox::from_id_salt("projecao")
                    .selected_text(modo.nome())
                    .show_ui(ui, |ui| {
                        for m in [
                            ModoVista::Perspectiva,
                            ModoVista::OrtoLateral,
                            ModoVista::OrtoSuperior,
                        ] {
                            if ui.selectable_label(modo == m, m.nome()).clicked() {
                                self.fila.push(Comando::ModoVista(m));
                            }
                        }
                    });
                egui::ComboBox::from_id_salt("fonte-vista")
                    .selected_text(self.camera.fonte.nome())
                    .show_ui(ui, |ui| self.lista_fontes_vista(ui));
                ui.add(
                    egui::DragValue::new(&mut self.ui.transicao_camera)
                        .range(0.0..=10.0)
                        .speed(0.05)
                        .prefix("transição ")
                        .suffix(" s"),
                )
                .on_hover_text("Duração da troca de câmera (0 = corte seco)");
                self.camera.duracao_transicao = self.ui.transicao_camera;
                ui.add(
                    egui::DragValue::new(&mut self.camera.velocidade)
                        .range(0.5..=200.0)
                        .speed(0.2)
                        .prefix("voo ")
                        .suffix(" m/s"),
                );
            });
        });
    }

    /// Opções do pincel de material (material, raio, forma, só sobre um material).
    fn opcoes_pincel(&mut self, ui: &mut egui::Ui) {
        let materiais: Vec<String> = self
            .sessao
            .as_ref()
            .map(|s| crate::leitura::materiais(&s.handle))
            .unwrap_or_default();
        let mut p = self.modelo.m::<crate::ecs::Pincel>();
        ui.label("material");
        egui::ComboBox::from_id_salt("pincel-material")
            .selected_text(p.material.clone())
            .show_ui(ui, |ui| {
                for m in &materiais {
                    if ui.selectable_label(p.material == *m, m).clicked() {
                        p.material = m.clone();
                    }
                }
            });
        ui.add(
            egui::DragValue::new(&mut p.raio)
                .range(0.05..=50.0)
                .speed(0.02)
                .prefix("raio ")
                .suffix(" m"),
        );
        for (f, n) in [
            (crate::ecs::FormaPincel::Esfera, "esfera"),
            (crate::ecs::FormaPincel::Caixa, "caixa"),
        ] {
            if ui.selectable_label(p.forma == f, n).clicked() {
                p.forma = f;
            }
        }
        ui.label("só sobre");
        egui::ComboBox::from_id_salt("pincel-apenas")
            .selected_text(if p.apenas.is_empty() {
                "todas as sólidas".to_string()
            } else {
                p.apenas.clone()
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(p.apenas.is_empty(), "todas as sólidas")
                    .clicked()
                {
                    p.apenas.clear();
                }
                for m in &materiais {
                    if ui.selectable_label(p.apenas == *m, m).clicked() {
                        p.apenas = m.clone();
                    }
                }
            });
    }

    /// Painéis laterais e inferior.
    pub(crate) fn paineis(&mut self, ui: &mut egui::Ui) {
        let p = self.modelo.r::<Paineis>().clone();
        if p.esquerda {
            egui::Panel::left("painel-esquerdo")
                .resizable(true)
                .default_size(300.0)
                .min_size(220.0)
                .show(ui, |ui| {
                    let aba = abas(ui, &Aba::ESQUERDA, p.aba_esquerda);
                    self.modelo.m::<Paineis>().aba_esquerda = aba;
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("rolagem-esquerda")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.aba(ui, aba));
                });
        }
        if p.direita {
            egui::Panel::right("painel-direito")
                .resizable(true)
                .default_size(340.0)
                .min_size(240.0)
                .show(ui, |ui| {
                    let aba = abas(ui, &Aba::DIREITA, p.aba_direita);
                    self.modelo.m::<Paineis>().aba_direita = aba;
                    ui.separator();
                    // o chat tem a sua própria rolagem
                    if aba == Aba::Chat {
                        self.aba(ui, aba);
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("rolagem-direita")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.aba(ui, aba));
                });
        }
        if p.baixo {
            egui::Panel::bottom("painel-baixo")
                .resizable(true)
                .default_size(270.0)
                .min_size(140.0)
                .show(ui, |ui| {
                    let aba = abas(ui, &Aba::BAIXO, p.aba_baixo);
                    self.modelo.m::<Paineis>().aba_baixo = aba;
                    ui.separator();
                    // barra sempre à vista quando algo não cabe: a que só surge sob o cursor não diz que há
                    // mais embaixo
                    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                    egui::ScrollArea::vertical()
                        .id_salt("rolagem-baixo")
                        .auto_shrink([false, false])
                        .stick_to_bottom(aba == Aba::Logs && self.ui.logs_seguir)
                        .show(ui, |ui| self.aba(ui, aba));
                });
        }
    }

    fn aba(&mut self, ui: &mut egui::Ui, aba: Aba) {
        if self.sessao.is_none() && !matches!(aba, Aba::Logs | Aba::Claude | Aba::Chat) {
            ui.label("Nenhum projeto aberto.");
            return;
        }
        match aba {
            Aba::Hierarquia => self.painel_hierarquia(ui),
            Aba::Ambiente => self.painel_ambiente(ui),
            Aba::Cameras => self.painel_cameras(ui),
            Aba::Jogo => self.painel_jogo(ui),
            Aba::Inspetor => self.painel_inspetor(ui),
            Aba::Claude => self.painel_claude(ui),
            Aba::Scripts => self.painel_scripts(ui),
            Aba::LinhaDoTempo => self.painel_linha_tempo(ui),
            Aba::Replays => self.painel_replays(ui),
            Aba::Historico => self.painel_historico(ui),
            Aba::Logs => self.painel_logs(ui),
            Aba::Problemas => self.painel_problemas(ui),
            Aba::Playtest => self.painel_playtest(ui),
            Aba::Construcao => self.painel_construcao(ui),
            Aba::Chat => self.painel_chat(ui),
            Aba::JanelaJogo => self.painel_janela_jogo(ui),
        }
    }
}

/// Nome de uma visualização para a interface.
pub fn nome_visualizacao(v: DebugView) -> &'static str {
    match v {
        DebugView::Nenhuma => "normal",
        DebugView::Temperatura => "temperatura",
        DebugView::Umidade => "umidade",
        DebugView::Tensao => "tensão nas restrições",
        DebugView::Vento => "vetores de vento",
        DebugView::Lod => "nível de detalhe",
    }
}

fn abas(ui: &mut egui::Ui, todas: &[Aba], atual: Aba) -> Aba {
    let mut a = atual;
    ui.horizontal_wrapped(|ui| {
        for x in todas {
            if ui.selectable_label(a == *x, x.nome()).clicked() {
                a = *x;
            }
        }
    });
    a
}
