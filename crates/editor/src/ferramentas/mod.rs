//! Ferramentas externas: detecção ([`deteccao`]), estado persistido ([`estado`]), o assistente
//! da primeira abertura e a tela "Ferramentas externas" das configurações (refazer a
//! verificação, caminhos manuais, registrar o servidor MCP nos programas de IA).

pub mod deteccao;
pub mod estado;
mod programas_ia;

use deteccao::{Deteccao, Ferramenta};
use estado::{ADIAMENTO_S, EstadoFerramentas, agora_s};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Interface e estado das ferramentas externas.
pub struct PainelFerramentas {
    /// Estado persistido.
    pub estado: EstadoFerramentas,
    /// Última detecção (vazia enquanto a primeira roda).
    pub deteccoes: Vec<Deteccao>,
    detectando: Option<Receiver<Vec<Deteccao>>>,
    /// Tela "Ferramentas externas" aberta.
    pub tela_aberta: bool,
    /// Assistente da primeira abertura aberto.
    pub assistente_aberto: bool,
    /// O assistente pode abrir sozinho (desligado nos roteiros de automação).
    pub assistente_automatico: bool,
    passo_assistente: usize,
    entradas_manuais: [String; 4],
    programas: programas_ia::ProgramasIa,
    /// Endereço do MCP HTTP do editor.
    pub url_mcp: String,
    caminho_mcp_manual: String,
    erro: Option<String>,
}

impl PainelFerramentas {
    /// Carrega o estado e começa a detecção em segundo plano.
    pub fn new(assistente_automatico: bool) -> Self {
        let estado = EstadoFerramentas::carregar();
        let entradas_manuais = Ferramenta::TODAS.map(|f| {
            estado
                .escolha(f)
                .caminho_manual
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        });
        let mut p = Self {
            estado,
            deteccoes: Vec::new(),
            detectando: None,
            tela_aberta: false,
            assistente_aberto: false,
            assistente_automatico,
            passo_assistente: 0,
            entradas_manuais,
            programas: Default::default(),
            url_mcp: format!("http://127.0.0.1:{}/mcp", crate::claude::PORTA_MCP),
            caminho_mcp_manual: String::new(),
            erro: None,
        };
        p.verificar_de_novo();
        p
    }

    /// Refaz a verificação de todas as ferramentas (numa thread).
    pub fn verificar_de_novo(&mut self) {
        let manuais = self.estado.caminhos_manuais();
        let (tx, rx) = channel();
        let r = std::thread::Builder::new()
            .name("evengia-ferramentas".into())
            .spawn(move || {
                let d = deteccao::detectar_todas(&manuais);
                let _ = tx.send(d);
            });
        match r {
            Ok(_) => self.detectando = Some(rx),
            Err(e) => self.erro = Some(format!("não foi possível iniciar a detecção: {e}")),
        }
    }

    /// Abre o assistente na página dada (`None` fecha).
    pub fn abrir_assistente(&mut self, pagina: Option<usize>) {
        match pagina {
            Some(p) => {
                self.assistente_aberto = true;
                self.passo_assistente = p.min(Ferramenta::TODAS.len());
            }
            None => self.assistente_aberto = false,
        }
    }

    /// A detecção está rodando.
    pub fn detectando(&self) -> bool {
        self.detectando.is_some()
    }

    /// Resultado da detecção de uma ferramenta.
    pub fn deteccao(&self, f: Ferramenta) -> Option<&Deteccao> {
        self.deteccoes.iter().find(|d| d.ferramenta == f)
    }

    /// Ferramentas que faltam e devem ser perguntadas no assistente.
    fn pendentes(&self) -> Vec<Ferramenta> {
        Ferramenta::TODAS
            .into_iter()
            .filter(|f| {
                self.deteccao(*f).is_some_and(|d| !d.encontrada())
                    && !self.estado.escolha(*f).pulada
                    && !self.estado.adiada(*f)
            })
            .collect()
    }

    /// Atualiza a detecção em andamento e abre o assistente quando for a hora.
    pub fn atualizar(&mut self) {
        if let Some(rx) = &self.detectando {
            match rx.try_recv() {
                Ok(d) => {
                    for x in &d {
                        tracing::info!(
                            "ferramenta {}: {}",
                            x.ferramenta.nome(),
                            match (&x.caminho, &x.versao) {
                                (Some(c), Some(v)) => format!("{} ({v})", c.display()),
                                (Some(c), None) => c.display().to_string(),
                                _ => "não encontrada".into(),
                            }
                        );
                    }
                    self.deteccoes = d;
                    self.detectando = None;
                    if self.assistente_automatico
                        && (!self.estado.primeira_abertura_concluida
                            || !self.pendentes().is_empty())
                    {
                        self.assistente_aberto = true;
                        self.passo_assistente = 0;
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.detectando = None;
                    self.erro = Some("a detecção das ferramentas parou sem resultado".into());
                }
            }
        }
    }

    fn salvar(&mut self) {
        if let Err(e) = self.estado.salvar() {
            self.erro = Some(format!("não foi possível salvar ferramentas.ron: {e}"));
        }
    }

    fn definir_manual(&mut self, i: usize, f: Ferramenta) {
        let t = self.entradas_manuais[i]
            .trim()
            .trim_matches('"')
            .to_string();
        self.estado.escolha_mut(f).caminho_manual = (!t.is_empty()).then(|| PathBuf::from(t));
        self.salvar();
        self.verificar_de_novo();
    }

    /// Caminho do `evengia-mcp` (manual ou detectado).
    fn evengia_mcp(&self) -> Option<PathBuf> {
        let m = self.caminho_mcp_manual.trim().trim_matches('"');
        if !m.is_empty() {
            return Some(PathBuf::from(m));
        }
        deteccao::caminho_evengia_mcp()
    }

    /// Comandos que registram a Evengia em cada programa de IA, para mostrar.
    pub fn comandos_de_registro(&self) -> Vec<String> {
        let Some(mcp) = self.evengia_mcp() else {
            return Vec::new();
        };
        mcp::registro::Programa::TODOS
            .map(|p| {
                let l = mcp::registro::Ligacao::do_editor(mcp.display().to_string(), &p.perfis());
                p.comando_manual(&l)
            })
            .into()
    }

    // -----------------------------------------------------------------------------------------
    // Interface
    // -----------------------------------------------------------------------------------------

    fn ui_status(ui: &mut egui::Ui, d: Option<&Deteccao>, detectando: bool) {
        match d {
            Some(d) if d.encontrada() => {
                ui.colored_label(egui::Color32::from_rgb(90, 200, 120), "encontrada");
                if let Some(c) = &d.caminho {
                    ui.label(
                        egui::RichText::new(c.display().to_string())
                            .monospace()
                            .small(),
                    );
                }
                ui.label(format!(
                    "versão: {} · origem: {}",
                    d.versao.as_deref().unwrap_or("desconhecida"),
                    d.origem.as_ref().map_or("?", |o| o.descricao())
                ));
            }
            Some(_) => {
                ui.colored_label(egui::Color32::from_rgb(230, 170, 60), "não encontrada");
            }
            None if detectando => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("verificando...");
                });
            }
            None => {
                ui.label("ainda não verificada");
            }
        }
        if let Some(d) = d {
            for n in &d.notas {
                ui.label(egui::RichText::new(n).small().weak());
            }
        }
    }

    fn ui_instrucoes(ui: &mut egui::Ui, f: Ferramenta) {
        ui.label(f.para_que_serve());
        ui.horizontal(|ui| {
            ui.label("Site oficial:");
            ui.hyperlink(f.link());
        });
        ui.label(egui::RichText::new("Passo a passo:").strong());
        for (i, p) in f.passo_a_passo().iter().enumerate() {
            ui.label(format!("{}. {p}", i + 1));
        }
    }

    /// Registro do servidor MCP nos programas de IA.
    fn ui_programas(&mut self, ui: &mut egui::Ui) {
        let mcp = self.evengia_mcp();
        self.programas.ui(ui, mcp.clone(), &self.url_mcp);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("evengia-mcp:");
            ui.add(
                egui::TextEdit::singleline(&mut self.caminho_mcp_manual)
                    .hint_text(mcp.map_or_else(
                        || "caminho do evengia-mcp.exe".into(),
                        |p| p.display().to_string(),
                    ))
                    .desired_width(420.0),
            );
        });
    }

    /// Tela "Ferramentas externas" (janela das configurações).
    pub fn ui_tela(&mut self, ctx: &egui::Context) {
        if !self.tela_aberta {
            return;
        }
        let mut aberta = true;
        egui::Window::new("Ferramentas externas")
            .open(&mut aberta)
            .default_width(620.0)
            .default_height(820.0)
            .vscroll(true)
            .show(ctx, |ui| {
                ui.heading("Programas de IA (MCP)");
                self.ui_programas(ui);
                ui.separator();
                ui.label(
                    "Nenhuma ferramenta externa é obrigatória: sem elas a engine continua \
                     funcional com SDF e geradores.",
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(!self.detectando(), egui::Button::new("Verificar de novo"))
                        .clicked()
                    {
                        self.verificar_de_novo();
                    }
                    if self.detectando() {
                        ui.spinner();
                    }
                    if ui.button("Abrir assistente").clicked() {
                        self.assistente_aberto = true;
                        self.passo_assistente = 0;
                    }
                });
                if let Some(e) = &self.erro {
                    ui.colored_label(egui::Color32::from_rgb(230, 90, 90), e);
                }
                for (i, f) in Ferramenta::TODAS.into_iter().enumerate() {
                    ui.separator();
                    ui.heading(f.nome());
                    let d = self.deteccao(f).cloned();
                    Self::ui_status(ui, d.as_ref(), self.detectando());
                    let escolha = self.estado.escolha(f);
                    if escolha.pulada {
                        ui.horizontal(|ui| {
                            ui.label("Marcada como pulada.");
                            if ui.small_button("Voltar a perguntar").clicked() {
                                self.estado.escolha_mut(f).pulada = false;
                                self.salvar();
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Caminho manual:");
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut self.entradas_manuais[i])
                                .desired_width(330.0)
                                .hint_text(match f {
                                    Ferramenta::Blender => "C:\\...\\blender.exe",
                                    Ferramenta::Mpfb => "pasta da extensão mpfb",
                                    Ferramenta::OpenSim => "C:\\OpenSim 4.5",
                                    Ferramenta::ClaudeCode => "C:\\...\\claude.exe",
                                }),
                        );
                        let enter = r.lost_focus() && ui.input(|x| x.key_pressed(egui::Key::Enter));
                        if ui.button("Usar").clicked() || enter {
                            self.definir_manual(i, f);
                        }
                    });
                    if !d.as_ref().is_some_and(Deteccao::encontrada) {
                        egui::CollapsingHeader::new(format!("Como instalar o {}", f.nome()))
                            .id_salt(("instalar", f.chave()))
                            .show(ui, |ui| Self::ui_instrucoes(ui, f));
                    }
                }
                if let Some(c) = EstadoFerramentas::caminho() {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!("Estado salvo em {}", c.display()))
                            .small()
                            .weak(),
                    );
                }
            });
        self.tela_aberta = aberta;
    }

    /// Assistente da primeira abertura (uma página por ferramenta e o resumo).
    pub fn ui_assistente(&mut self, ctx: &egui::Context) {
        if !self.assistente_aberto {
            return;
        }
        let total = Ferramenta::TODAS.len();
        let mut fechar = false;
        egui::Modal::new(egui::Id::unique("assistente-ferramentas")).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.heading("Bem-vindo à Evengia: ferramentas externas");
            ui.label(
                "A engine procura as ferramentas opcionais que ampliam o editor. Nenhuma é \
                 obrigatória: sem elas tudo funciona com SDF e geradores.",
            );
            ui.separator();
            if self.passo_assistente < total {
                let f = Ferramenta::TODAS[self.passo_assistente];
                ui.heading(format!(
                    "{} ({}/{total})",
                    f.nome(),
                    self.passo_assistente + 1
                ));
                let d = self.deteccao(f).cloned();
                Self::ui_status(ui, d.as_ref(), self.detectando());
                let encontrada = d.as_ref().is_some_and(Deteccao::encontrada);
                ui.add_space(4.0);
                if encontrada {
                    ui.label(f.para_que_serve());
                    if f == Ferramenta::ClaudeCode {
                        ui.add_space(4.0);
                        self.ui_programas(ui);
                    }
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(260.0)
                        .show(ui, |ui| Self::ui_instrucoes(ui, f));
                    ui.horizontal(|ui| {
                        ui.label("Já instalou em outro lugar?");
                        let i = self.passo_assistente;
                        ui.add(
                            egui::TextEdit::singleline(&mut self.entradas_manuais[i])
                                .desired_width(260.0)
                                .hint_text("caminho"),
                        );
                        if ui.button("Usar").clicked() {
                            self.definir_manual(i, f);
                        }
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.passo_assistente > 0, egui::Button::new("Voltar"))
                        .clicked()
                    {
                        self.passo_assistente -= 1;
                    }
                    if ui
                        .add_enabled(!self.detectando(), egui::Button::new("Verificar de novo"))
                        .clicked()
                    {
                        self.verificar_de_novo();
                    }
                    if !encontrada {
                        if ui
                            .button("Pular")
                            .on_hover_text("Não perguntar mais por esta ferramenta")
                            .clicked()
                        {
                            let e = self.estado.escolha_mut(f);
                            e.pulada = true;
                            e.lembrar_depois_ate = None;
                            self.salvar();
                            self.passo_assistente += 1;
                        }
                        if ui
                            .button("Lembrar depois")
                            .on_hover_text("Perguntar de novo daqui a 3 dias")
                            .clicked()
                        {
                            self.estado.escolha_mut(f).lembrar_depois_ate =
                                Some(agora_s() + ADIAMENTO_S);
                            self.salvar();
                            self.passo_assistente += 1;
                        }
                    }
                    if ui.button("Próxima").clicked() {
                        self.passo_assistente += 1;
                    }
                });
            } else {
                ui.heading("Resumo");
                for f in Ferramenta::TODAS {
                    let d = self.deteccao(f);
                    let e = self.estado.escolha(f);
                    let status = match d {
                        Some(d) if d.encontrada() => format!(
                            "encontrada{}",
                            d.versao
                                .as_ref()
                                .map(|v| format!(" ({v})"))
                                .unwrap_or_default()
                        ),
                        Some(_) if e.pulada => "pulada".into(),
                        Some(_) if self.estado.adiada(f) => "lembrar depois".into(),
                        Some(_) => "não encontrada".into(),
                        None => "verificando".into(),
                    };
                    ui.label(format!("{}: {status}", f.nome()));
                }
                ui.label(
                    "Você pode refazer a verificação e configurar caminhos em Ferramentas \
                     externas (menu Ferramentas externas).",
                );
                ui.horizontal(|ui| {
                    if ui.button("Voltar").clicked() {
                        self.passo_assistente = total - 1;
                    }
                    if ui.button("Concluir").clicked() {
                        fechar = true;
                    }
                });
            }
        });
        if fechar {
            self.estado.primeira_abertura_concluida = true;
            self.salvar();
            self.assistente_aberto = false;
        }
    }
}
