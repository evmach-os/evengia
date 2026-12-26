//! Confirmações dos pedidos do Claude em texto. As decisões do usuário (modo autônomo, teto, gasto e
//! aceites) ficam no chat, um lugar só; o painel do Claude mostra a situação e leva até lá.

use crate::app::EditorApp;
use egui::Color32;
use mcp::{Consentimento, OrigemRegra};
use std::time::{Duration, Instant};

const RELER: Duration = Duration::from_secs(1);

/// Situação lida do arquivo de decisões.
#[derive(Default)]
pub struct EstadoConsentimento {
    lido: Option<Instant>,
    autonomo: bool,
    gasto: String,
}

/// Por que um pedido precisa de confirmação, em texto.
pub fn motivo(o: &OrigemRegra) -> String {
    match o {
        OrigemRegra::Grupo(g) => format!("o grupo {} pede confirmação", g.nome_exibicao()),
        OrigemRegra::Ferramenta(n) => format!("a ferramenta {n} pede confirmação"),
        OrigemRegra::SomenteLeitura => "o projeto está em modo somente leitura".into(),
        OrigemRegra::CodigoLivre => {
            "esta chamada roda código livre no seu computador (por exemplo, Python no Blender): leia o código abaixo antes de aprovar"
                .into()
        }
        OrigemRegra::ForaDoProjeto => {
            "ela age FORA da pasta do projeto, e isso sempre pede a sua confirmação, até no modo autônomo"
                .into()
        }
        OrigemRegra::TrocaArquivos => {
            "ela troca arquivos que já existem no projeto, e isso sempre pede a sua confirmação, até no modo autônomo"
                .into()
        }
        OrigemRegra::ArquivoInvalido(e) => format!("o arquivo de permissões é inválido: {e}"),
    }
}

/// A confirmação vale para esta chamada, não para o grupo: lembrar não mudaria nada.
pub fn sempre_pergunta(o: &OrigemRegra) -> bool {
    matches!(
        o,
        OrigemRegra::ForaDoProjeto | OrigemRegra::CodigoLivre | OrigemRegra::TrocaArquivos
    )
}

impl EditorApp {
    /// Situação do modo autônomo e do gasto, com o atalho para mudar no chat.
    pub(crate) fn bloco_consentimento(&mut self, ui: &mut egui::Ui, c: &Consentimento) {
        let e = &mut self.ui.consentimento;
        if e.lido.is_none_or(|t| t.elapsed() > RELER) {
            e.autonomo = c.autonomo();
            e.gasto = match c.gasto() {
                Ok(g) if g.teto.definido() => {
                    format!("Gasto: US$ {:.2} de US$ {:.2}", g.usd, g.teto.usd)
                }
                Ok(_) => "Sem teto de gasto: nada pago passa".into(),
                Err(x) => x.to_string(),
            };
            e.lido = Some(Instant::now());
        }
        let mut erro = None;
        ui.horizontal_wrapped(|ui| {
            if e.autonomo {
                ui.colored_label(Color32::from_rgb(240, 190, 90), "Modo autônomo ligado");
                // desligar fica sempre à mão, mesmo se o chat não abrir
                if ui.small_button("Desligar").clicked() {
                    erro = c.definir_autonomo(false).err();
                    e.lido = None;
                }
            } else {
                ui.label("Modo autônomo desligado");
            }
            ui.label(format!("· {}", e.gasto));
            if ui.small_button("Mudar no chat").clicked() {
                self.modelo
                    .m::<crate::ecs::Paineis>()
                    .mostrar(crate::ecs::Aba::Chat);
            }
        });
        if let Some(x) = erro {
            self.avisar_erro(x.to_string());
        }
    }

    /// Aba do chat. Sem projeto, oferece criar ou abrir um.
    pub(crate) fn painel_chat(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.sessao else {
            ui.heading("Criar um jogo com a IA");
            ui.label("O chat trabalha dentro de um projeto. Crie um ou abra o seu.");
            let livre = self.tarefa.is_none();
            if ui
                .add_enabled(livre, egui::Button::new("Novo projeto..."))
                .clicked()
            {
                self.dialogo_novo();
            }
            if ui
                .add_enabled(livre, egui::Button::new("Abrir projeto..."))
                .clicked()
            {
                self.dialogo_abrir();
            }
            return;
        };
        match &s.estudio {
            Ok(e) => self.chat.mostrar(ui, e),
            Err(m) => {
                ui.colored_label(Color32::from_rgb(240, 190, 90), m);
            }
        }
    }
}
