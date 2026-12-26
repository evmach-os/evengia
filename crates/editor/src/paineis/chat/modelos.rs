//! Escolha de modelo por função, downloads com licença e consentimento dos modelos online.

use super::{AMARELO, VERDE, VERMELHO, tamanho};
use egui::{RichText, Ui};
use estudio::{EstadoIa, Estudio};
use motor::{
    AceitePessoa, Baixavel, Escolha, EstadoBaixa, Funcao, ModeloInfo, Situacao, UsoComercial,
};

/// Estado desta página.
#[derive(Default)]
pub(super) struct TelaModelos {
    /// Modelo cuja licença está na tela.
    licenca: Option<Baixavel>,
    leu_licenca: bool,
    /// O texto do consentimento online está na tela.
    online: bool,
    leu_online: bool,
}

fn rotulo(m: &ModeloInfo) -> String {
    let nome = if m.nome.is_empty() { &m.id } else { &m.nome };
    let mut t = nome.clone();
    match m.online {
        Some(true) => t.push_str(" · online"),
        Some(false) => t.push_str(" · nesta máquina"),
        None => t.push_str(" · local de execução não informado"),
    }
    if m.situacao == Situacao::Ausente {
        t.push_str(if m.online == Some(true) {
            " · sem chave no motor"
        } else {
            " · não baixado"
        });
    }
    t
}

fn preco(m: &ModeloInfo) -> Option<String> {
    match (m.online, m.preco) {
        (Some(false), _) => None,
        (_, Some(p)) if p.por_geracao > 0.0 => {
            Some(format!("US$ {:.2} por geração", p.por_geracao))
        }
        (_, Some(p)) => Some(format!(
            "US$ {:.2} de entrada e {:.2} de saída por milhão de tokens",
            p.entrada_por_milhao, p.saida_por_milhao
        )),
        _ => Some("preço não informado".into()),
    }
}

impl TelaModelos {
    pub(super) fn mostrar(&mut self, ui: &mut Ui, e: &Estudio) {
        // Copia e solta: as tarefas do estúdio escrevem aqui.
        let ia: EstadoIa = e.ia().clone();
        ui.horizontal_wrapped(|ui| {
            match &ia.motor {
                None => {
                    ui.weak("procurando o motor-llm");
                }
                Some(Err(m)) => {
                    ui.colored_label(AMARELO, m);
                }
                Some(Ok(m)) => {
                    let mut t = format!(
                        "motor-llm {} · protocolo {} · {} na fila",
                        m.versao_motor, m.versao_protocolo, m.na_fila
                    );
                    for p in &m.placas {
                        t.push_str(&format!(
                            " · {}: {} livres de {}",
                            p.nome,
                            tamanho(p.vram_livre),
                            tamanho(p.vram_total)
                        ));
                    }
                    ui.label(t);
                }
            }
            if ia.consultando {
                ui.spinner();
            } else if ui.small_button("Atualizar").clicked() {
                e.atualizar_ia();
            }
        });
        if let Some(m) = &ia.erro {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(VERMELHO, m);
                if ui.small_button("ok").clicked() {
                    e.limpar_erro();
                }
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("modelos-estudio")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.escolhas(ui, e, &ia);
                ui.separator();
                self.online(ui, e, &ia);
                ui.separator();
                self.downloads(ui, e, &ia);
            });
    }

    fn escolhas(&self, ui: &mut Ui, e: &Estudio, ia: &EstadoIa) {
        ui.heading("Modelo de cada função");
        ui.weak(
            "\"Usar o padrão\" não manda modelo nenhum: vale o que está definido no motor-llm.",
        );
        egui::Grid::new("modelos-funcao")
            .num_columns(3)
            .striped(true)
            .show(ui, |ui| {
                for f in Funcao::TODAS {
                    ui.label(f.nome());
                    let atual = e.escolha(f);
                    let opcoes: Vec<&ModeloInfo> = ia
                        .modelos
                        .iter()
                        .filter(|m| m.funcoes.contains(&f))
                        .collect();
                    let padrao = opcoes.iter().find(|m| m.padrao_em.contains(&f)).copied();
                    let nome = match &atual {
                        Escolha::Padrao => "Usar o padrão".to_string(),
                        Escolha::Modelo(id) => opcoes
                            .iter()
                            .find(|m| m.id == *id)
                            .map_or_else(|| format!("{id} (o motor não tem)"), |m| rotulo(m)),
                    };
                    egui::ComboBox::from_id_salt(("modelo", f.nome()))
                        .selected_text(nome)
                        .width(280.0)
                        .show_ui(ui, |ui| {
                            // Sempre presente, mesmo sem motor ou sem modelos.
                            if ui
                                .selectable_label(atual == Escolha::Padrao, "Usar o padrão")
                                .clicked()
                            {
                                e.escolher(f, Escolha::Padrao);
                            }
                            for m in &opcoes {
                                let marcado = atual.id() == Some(m.id.as_str());
                                if ui.selectable_label(marcado, rotulo(m)).clicked() {
                                    e.escolher(f, Escolha::Modelo(m.id.clone()));
                                }
                            }
                        });
                    let em_uso = match atual.id() {
                        Some(id) => opcoes.iter().find(|m| m.id == id).copied(),
                        None => padrao,
                    };
                    ui.horizontal_wrapped(|ui| match em_uso {
                        Some(m) => {
                            if atual == Escolha::Padrao {
                                ui.weak(format!("hoje: {}", rotulo(m)));
                            }
                            if let Some(p) = preco(m) {
                                ui.weak(p);
                            }
                            if let Some(r) = m.licenca.as_ref().and_then(|l| l.restricao.as_ref()) {
                                ui.colored_label(AMARELO, r);
                            }
                            if f == Funcao::Conversa && !m.capacidades.ferramentas {
                                ui.colored_label(AMARELO, "não usa ferramentas");
                            }
                            if let Some(e) = &m.erro {
                                ui.colored_label(VERMELHO, e);
                            }
                        }
                        None => {
                            ui.weak("nenhum disponível");
                        }
                    });
                    ui.end_row();
                }
            });
    }

    fn online(&mut self, ui: &mut Ui, e: &Estudio, ia: &EstadoIa) {
        ui.heading("Modelos online");
        let Some(c) = &ia.online else {
            ui.weak("Sem informação do motor-llm.");
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if c.aceito {
                ui.colored_label(VERDE, "Você aceitou enviar dados a provedores online.");
                if ui.button("Revogar").clicked() {
                    e.decidir_online(None);
                }
            } else {
                ui.label("Desligados: nada sai deste computador pelos modelos.");
                if ui.button("Ler e decidir...").clicked() {
                    self.online = true;
                    self.leu_online = false;
                }
            }
        });
        let com_chave: Vec<&str> = c
            .provedores
            .iter()
            .filter(|p| p.chave_configurada)
            .map(|p| p.nome.as_str())
            .collect();
        ui.weak(if com_chave.is_empty() {
            "Nenhum provedor com chave. As chaves ficam só na tela do motor-llm.".into()
        } else {
            format!("Com chave no motor-llm: {}.", com_chave.join(", "))
        });
    }

    fn downloads(&mut self, ui: &mut Ui, e: &Estudio, ia: &EstadoIa) {
        ui.heading("Baixar modelos");
        let Some(b) = &ia.baixaveis else {
            ui.weak("O motor-llm aberto não oferece downloads por aqui (precisa do protocolo 8). Use a tela dele.");
            return;
        };
        ui.weak(format!("Livre no disco: {}.", tamanho(b.disco_livre)));
        for f in Funcao::TODAS {
            let lista: Vec<&Baixavel> = b.modelos.iter().filter(|m| m.funcao == f).collect();
            if lista.is_empty() {
                continue;
            }
            egui::CollapsingHeader::new(f.nome())
                .id_salt(("baixar", f.nome()))
                .show(ui, |ui| {
                    for m in lista {
                        self.baixavel(ui, e, ia, m, b.disco_livre);
                    }
                });
        }
    }

    fn baixavel(&mut self, ui: &mut Ui, e: &Estudio, ia: &EstadoIa, m: &Baixavel, livre: u64) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(&m.nome).on_hover_text(&m.descricao);
            if m.recomendado {
                ui.colored_label(VERDE, "recomendado");
            }
            ui.weak(tamanho(m.bytes));
            ui.weak(&m.licenca.nome);
            if let Some(r) = &m.licenca.restricao {
                ui.colored_label(AMARELO, r);
            }
            if let Some((fracao, etapa)) = ia.downloads.get(&(m.funcao, m.id.clone())) {
                ui.add(
                    egui::ProgressBar::new(*fracao)
                        .desired_width(160.0)
                        .text(etapa),
                );
                if ui.small_button("Parar").clicked() {
                    e.parar_download(m.funcao, &m.id);
                }
                return;
            }
            match m.estado {
                EstadoBaixa::Pronto => {
                    ui.colored_label(VERDE, "baixado");
                }
                EstadoBaixa::Baixando | EstadoBaixa::NaFila | EstadoBaixa::Conferindo => {
                    ui.weak("baixando pelo motor-llm");
                }
                EstadoBaixa::Ausente | EstadoBaixa::Erro | EstadoBaixa::Cancelado => {
                    let falta = m.bytes.saturating_sub(m.bytes_baixados);
                    let nome = if m.bytes_baixados > 0 {
                        "Continuar"
                    } else {
                        "Baixar"
                    };
                    let botao = ui
                        .add_enabled(falta <= livre, egui::Button::new(nome).small())
                        .on_disabled_hover_text("Não cabe no disco dos modelos.");
                    if botao.clicked() {
                        if m.licenca.exige_aceite {
                            self.licenca = Some(m.clone());
                            self.leu_licenca = false;
                        } else {
                            e.baixar(m.funcao, m.id.clone(), None);
                        }
                    }
                    if let Some(x) = &m.erro {
                        ui.colored_label(VERMELHO, x);
                    }
                }
            }
        });
    }

    /// Diálogos de aceite: os únicos lugares que criam um [`AceitePessoa`].
    pub(super) fn dialogos(&mut self, ui: &Ui, e: &Estudio) {
        if let Some(m) = self.licenca.clone() {
            egui::Modal::new(egui::Id::unique("licenca-modelo")).show(ui.ctx(), |ui| {
                ui.set_max_width(520.0);
                ui.heading(format!("Licença de {}", m.nome));
                ui.label(&m.licenca.nome);
                let (uso, cor) = match m.uso_comercial {
                    UsoComercial::Livre => ("Uso comercial permitido.", VERDE),
                    UsoComercial::ComLimite => ("Uso comercial com limite.", AMARELO),
                    UsoComercial::Proibido => (
                        "Uso comercial proibido: não use em jogo que vá à venda.",
                        VERMELHO,
                    ),
                    UsoComercial::Desconhecido => ("Uso comercial não informado.", AMARELO),
                };
                ui.label(RichText::new(uso).color(cor));
                if let Some(r) = &m.licenca.restricao {
                    ui.label(r);
                }
                if let Some(u) = &m.licenca.url {
                    ui.hyperlink_to("Ler a licença inteira", u);
                }
                ui.checkbox(&mut self.leu_licenca, "Li a licença e aceito os termos.");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.leu_licenca, egui::Button::new("Aceitar e baixar"))
                        .clicked()
                    {
                        let aceite = AceitePessoa::registrar(m.versao_licenca.clone());
                        e.baixar(m.funcao, m.id.clone(), Some(aceite));
                        self.licenca = None;
                    }
                    if ui.button("Cancelar").clicked() {
                        self.licenca = None;
                    }
                });
            });
        }
        if self.online {
            let Some(c) = e.ia().online.clone() else {
                self.online = false;
                return;
            };
            egui::Modal::new(egui::Id::unique("consentimento-online")).show(ui.ctx(), |ui| {
                ui.set_max_width(560.0);
                ui.heading(&c.titulo);
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| ui.label(&c.texto));
                ui.checkbox(&mut self.leu_online, "Li e aceito.");
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(self.leu_online, egui::Button::new("Aceitar"))
                        .clicked()
                    {
                        e.decidir_online(Some(AceitePessoa::registrar(c.versao.clone())));
                        self.online = false;
                    }
                    if ui.button("Cancelar").clicked() {
                        self.online = false;
                    }
                });
            });
        }
    }
}
