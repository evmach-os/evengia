//! Painel do Claude/MCP: servidor HTTP embutido (endereço, anúncio no projeto, ferramentas,
//! sessões), permissões por grupo editáveis (permitir, confirmar, bloquear), modo somente
//! leitura, política sem editor, pedidos de confirmação, histórico das ações do Claude e o tempo
//! dos prints pedidos pela captura.

use crate::app::EditorApp;
use crate::comandos::Comando;
use crate::paineis::selo_claude;
use egui::Color32;
use mcp::{Permissao, PoliticaSemEditor, ResultadoAcao, ToolGroup};

const PERMISSOES: [(Permissao, &str); 3] = [
    (Permissao::Permitir, "permitir"),
    (Permissao::Confirmar, "confirmar"),
    (Permissao::Bloquear, "bloquear"),
];

impl EditorApp {
    /// Painel do Claude/MCP.
    pub(crate) fn painel_claude(&mut self, ui: &mut egui::Ui) {
        let Some(s) = &self.sessao else {
            ui.label("Abra um projeto: o servidor MCP HTTP sobe junto (127.0.0.1:47961).");
            return;
        };
        let Some(m) = &s.mcp else {
            ui.colored_label(
                Color32::from_rgb(240, 190, 90),
                "Servidor MCP desligado nesta sessão (veja os avisos na abertura).",
            );
            return;
        };
        let servidor = m.servidor.clone();
        let projeto = s.projeto.clone();
        ui.horizontal(|ui| {
            selo_claude(ui);
            ui.label(format!("MCP HTTP em {} ({})", m.url, m.endereco));
        });
        ui.label(
            egui::RichText::new(format!(
                "anúncio: {} · provedores: internos, arquivos{}",
                mcp::editor::EditorInfo::caminho(&projeto).display(),
                if m.provedores.is_empty() {
                    String::new()
                } else {
                    format!(", {}", m.provedores.join(", "))
                }
            ))
            .small(),
        );
        let ferramentas = servidor.ferramentas();
        ui.label(format!(
            "{} ferramentas · {} sessão(ões) ativa(s) · {} pedido(s) de confirmação esperando",
            ferramentas.len(),
            servidor.sessoes_ativas(),
            self.canal.pedidos_pendentes() + usize::from(self.pedido_confirmacao.is_some())
        ));
        if ui
            .button("Registrar no Claude Code / ferramentas externas...")
            .clicked()
        {
            self.ferramentas.tela_aberta = true;
        }
        ui.separator();
        self.bloco_consentimento(ui, servidor.consentimento());
        ui.separator();
        // Permissões.
        let perm = servidor.permissoes();
        let cfg = perm.config();
        ui.heading("Permissões por grupo");
        if let Some(e) = perm.erro_arquivo() {
            ui.colored_label(Color32::from_rgb(240, 110, 100), e);
        }
        let mut ro = cfg.somente_leitura;
        if ui
            .checkbox(
                &mut ro,
                "Modo somente leitura (só leitura, visão e validação)",
            )
            .changed()
            && let Err(e) = perm.definir_somente_leitura(ro)
        {
            self.avisar_erro(format!("permissões: {e}"));
        }
        egui::Grid::new("permissoes")
            .striped(true)
            .num_columns(2)
            .show(ui, |ui| {
                for g in ToolGroup::TODOS {
                    let atual = cfg.grupos.obter(g);
                    let n = ferramentas.iter().filter(|f| f.grupo == g).count();
                    ui.label(format!("{} ({n})", g.nome_exibicao()));
                    ui.horizontal(|ui| {
                        for (p, nome) in PERMISSOES {
                            if ui.selectable_label(atual == p, nome).clicked()
                                && atual != p
                                && let Err(e) = perm.definir_grupo(g, p)
                            {
                                self.avisar_erro(format!("permissões: {e}"));
                            }
                        }
                    });
                    ui.end_row();
                }
            });
        ui.horizontal(|ui| {
            ui.label("sem editor (evengia-mcp headless):");
            for (p, n) in [
                (PoliticaSemEditor::Recusar, "recusar o que pede confirmação"),
                (PoliticaSemEditor::Permitir, "permitir"),
            ] {
                if ui.selectable_label(cfg.sem_editor == p, n).clicked()
                    && cfg.sem_editor != p
                    && let Err(e) = perm.definir_sem_editor(p)
                {
                    self.avisar_erro(format!("permissões: {e}"));
                }
            }
        });
        ui.label(
            egui::RichText::new(format!("salvas em {}", perm.descricao_arquivo()))
                .small()
                .weak(),
        );
        ui.separator();
        // Prints.
        ui.heading("Prints pela captura");
        let medidas = self.captura.medidas.lock().clone();
        match medidas.last() {
            Some(u) => {
                let max = medidas.iter().map(|x| x.ms).fold(0.0, f64::max);
                ui.label(format!(
                    "último: '{}' {}×{} ({} KiB) em {:.0} ms · {} captura(s), máx {:.0} ms (meta < 1000 ms)",
                    if u.camera.is_empty() { "ativa" } else { &u.camera },
                    u.tamanho[0],
                    u.tamanho[1],
                    u.bytes / 1024,
                    u.ms,
                    medidas.len(),
                    max
                ));
            }
            None => {
                ui.label("nenhum print pedido ainda.");
            }
        }
        if ui.button("Medir um print do editor agora").clicked() {
            let arquivo = self.arquivo_print("captura_editor");
            self.fila.push(Comando::PrintCaptura {
                arquivo,
                camera: "editor".into(),
                visualizacao: String::new(),
            });
        }
        ui.separator();
        // Histórico.
        let historico = self.canal.historico();
        ui.horizontal(|ui| {
            ui.heading("Ações do Claude");
            ui.label(format!("({})", historico.len()));
            if ui.small_button("limpar").clicked() {
                self.canal.limpar_historico();
            }
        });
        if historico.is_empty() {
            ui.label("Nenhuma ação do Claude nesta sessão.");
        }
        for e in historico.iter().rev().take(200) {
            ui.horizontal_wrapped(|ui| {
                selo_claude(ui);
                let (cor, res) = match &e.resultado {
                    ResultadoAcao::Sucesso => (Color32::from_rgb(110, 210, 130), "ok".to_string()),
                    ResultadoAcao::Erro { mensagem } => (
                        Color32::from_rgb(240, 110, 100),
                        format!("erro: {}", mensagem.lines().next().unwrap_or("")),
                    ),
                    ResultadoAcao::Recusado { motivo } => (
                        Color32::from_rgb(240, 190, 90),
                        format!("recusado: {}", motivo.lines().next().unwrap_or("")),
                    ),
                };
                ui.label(egui::RichText::new(&e.ferramenta).strong());
                ui.label(format!("({})", e.grupo.nome_exibicao()));
                ui.colored_label(cor, res);
                ui.label(
                    egui::RichText::new(format!("{:.0} ms · {}", e.duracao_ms, e.horario))
                        .small()
                        .weak(),
                );
            })
            .response
            .on_hover_text(&e.resumo_argumentos);
        }
    }
}
