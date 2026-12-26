//! Painéis dos agentes: **teste automático de fases** (`agents::playtest`: partidas headless
//! em paralelo sobre a cena autoral atual, relatório, bloqueios, e as partidas problemáticas
//! abertas como replay passo a passo no editor) e **construção assistida por IA**
//! (`agents::builder`: o pedido vira um rascunho; cada operação gerada aparece numa lista de
//! mudanças que é aceita ou descartada uma a uma, com autor `ai-builder` no desfazer).
//!
//! A situação de cada mudança segue o histórico de edição: cada mudança aceita guarda o índice
//! da entrada do histórico que a aplicou; desfeita com Ctrl+Z ela volta a pendente (e pode ser
//! aceita de novo), refeita volta a aplicada.

use crate::app::EditorApp;
use crate::comandos::Comando;
use agents::builder::{self, Agrupamento, ContextoProjeto, Rascunho, Selecao};
use agents::playtest::{self, AnaliseEstatica, Controle, PlaytestConfig, RelatorioPlaytest};
use egui::Color32;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::Instant;

/// Teste em andamento.
pub struct TesteRodando {
    thread: JoinHandle<Result<RelatorioPlaytest, String>>,
    controle: Controle,
    total: usize,
    inicio: Instant,
}

/// Estado dos painéis dos agentes.
pub struct EstadoIa {
    /// Partidas do teste.
    pub partidas: usize,
    /// Tempo máximo por partida, s.
    pub tempo_max_s: f64,
    /// Semente do teste.
    pub seed: u64,
    /// Fios (0 = todos).
    pub fios: usize,
    /// Teste rodando.
    pub teste: Option<TesteRodando>,
    /// Último relatório.
    pub relatorio: Option<Result<RelatorioPlaytest, String>>,
    /// Última análise estática.
    pub analise: Option<Result<AnaliseEstatica, String>>,
    /// Pedido da construção.
    pub pedido: String,
    /// Só o planejador por regras (sem motor-llm).
    pub so_regras: bool,
    /// Gerando rascunho.
    pub gerando: Option<JoinHandle<Result<Rascunho, String>>>,
    /// Rascunho atual.
    pub rascunho: Option<Rascunho>,
    /// Mudanças aceitas: índice no rascunho → índice da entrada do histórico de edição que a
    /// aplicou (a situação vem do histórico: desfeita = pendente de novo).
    pub aplicadas: BTreeMap<usize, u64>,
    /// Último erro.
    pub erro: Option<String>,
}

impl Default for EstadoIa {
    fn default() -> Self {
        Self {
            partidas: 32,
            tempo_max_s: 60.0,
            seed: 1,
            fios: 0,
            teste: None,
            relatorio: None,
            analise: None,
            pedido: String::new(),
            so_regras: false,
            gerando: None,
            rascunho: None,
            aplicadas: BTreeMap::new(),
            erro: None,
        }
    }
}

impl EstadoIa {
    /// Pede o cancelamento do teste em andamento (as partidas param na próxima decisão).
    pub fn cancelar_teste(&self) {
        if let Some(t) = &self.teste {
            t.controle.cancelar.store(true, Ordering::Relaxed);
        }
    }
}

impl EditorApp {
    fn config_playtest(&self) -> Option<PlaytestConfig> {
        let s = self.sessao.as_ref()?;
        let d = self.dados.as_ref()?;
        let mut cfg = PlaytestConfig::new(&s.projeto);
        cfg.cena = Some(d.cena_caminho.clone());
        cfg.cena_em_memoria = Some((*d.cena).clone());
        cfg.partidas = self.ia.partidas.max(1);
        cfg.tempo_max_s = self.ia.tempo_max_s.max(1.0);
        cfg.seed = self.ia.seed;
        cfg.threads = self.ia.fios;
        Some(cfg)
    }

    /// Atualiza as tarefas dos agentes (teste e rascunho).
    pub(crate) fn atualizar_ia(&mut self) {
        if self
            .ia
            .teste
            .as_ref()
            .is_some_and(|t| t.thread.is_finished())
            && let Some(t) = self.ia.teste.take()
        {
            let r = t
                .thread
                .join()
                .unwrap_or_else(|_| Err("o teste entrou em pânico".into()));
            match &r {
                Ok(rel) => {
                    self.avisar(format!(
                        "teste da fase: {} partidas, vitória {:.0}%, derrota {:.0}%, {} problemática(s) em {:.1} s",
                        rel.jogadas,
                        rel.venceu_pct,
                        rel.perdeu_pct,
                        rel.problematicas.len(),
                        rel.duracao_s
                    ));
                    self.ui.snapshots_sujos = true;
                }
                Err(e) => self.avisar_erro(format!("teste da fase: {e}")),
            }
            self.ia.relatorio = Some(r);
        }
        if self
            .ia
            .gerando
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
            && let Some(t) = self.ia.gerando.take()
        {
            match t
                .join()
                .unwrap_or_else(|_| Err("a construção entrou em pânico".into()))
            {
                Ok(r) => {
                    self.avisar(format!(
                        "rascunho ({}): {} mudança(s) propostas",
                        r.backend,
                        r.operacoes.len()
                    ));
                    self.ia.rascunho = Some(r);
                    self.ia.aplicadas.clear();
                    self.ia.erro = None;
                }
                Err(e) => self.ia.erro = Some(e),
            }
        }
        self.sincronizar_rascunho();
    }

    /// Começa o teste automático da cena autoral atual (numa thread).
    pub(crate) fn iniciar_playtest(&mut self) -> Result<(), String> {
        if self.ia.teste.is_some() {
            return Err("já há um teste rodando".into());
        }
        let cfg = self.config_playtest().ok_or("nenhum projeto aberto")?;
        let ctl = Controle::default();
        let c2 = ctl.clone();
        let total = cfg.partidas;
        let thread = std::thread::Builder::new()
            .name("evengia-editor-playtest".into())
            .spawn(move || playtest::executar_com(&cfg, &c2).map_err(|e| e.to_string()))
            .map_err(|e| format!("teste da fase: {e}"))?;
        self.ia.teste = Some(TesteRodando {
            thread,
            controle: ctl,
            total,
            inicio: Instant::now(),
        });
        Ok(())
    }

    /// Começa a gerar o rascunho do pedido atual (numa thread).
    pub(crate) fn iniciar_construcao(&mut self) -> Result<(), String> {
        let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
        let pedido = self.ia.pedido.trim().to_string();
        if pedido.is_empty() {
            return Err("pedido vazio".into());
        }
        let h = s.handle.clone();
        // o motor da sessão: o mesmo teto, o mesmo aceite e a mesma conexão do MCP e do chat
        let motor = (!self.ia.so_regras).then(|| self.opcoes_sessao.motor.clone());
        let t = std::thread::Builder::new()
            .name("evengia-editor-construcao".into())
            .spawn(move || {
                let ctx = ContextoProjeto::da_engine(&h);
                mcp::construir_rascunho(&pedido, &ctx, motor.as_ref())
            })
            .map_err(|e| e.to_string())?;
        self.ia.gerando = Some(t);
        Ok(())
    }

    /// Mudanças do rascunho aplicadas agora: as aceitas cuja entrada do histórico de edição
    /// não está desfeita.
    pub(crate) fn mudancas_aplicadas(&self) -> BTreeSet<usize> {
        let Some(d) = &self.dados else {
            return BTreeSet::new();
        };
        let desfeita: BTreeMap<u64, bool> =
            d.historico.iter().map(|e| (e.indice, e.desfeita)).collect();
        self.ia
            .aplicadas
            .iter()
            .filter(|(_, k)| desfeita.get(k) == Some(&false))
            .map(|(i, _)| *i)
            .collect()
    }

    /// Mudanças aceitas que foram desfeitas no histórico (Ctrl+Z).
    fn mudancas_desfeitas(&self) -> BTreeSet<usize> {
        let Some(d) = &self.dados else {
            return BTreeSet::new();
        };
        let desfeitas: BTreeSet<u64> = d
            .historico
            .iter()
            .filter(|e| e.desfeita)
            .map(|e| e.indice)
            .collect();
        self.ia
            .aplicadas
            .iter()
            .filter(|(_, k)| desfeitas.contains(k))
            .map(|(i, _)| *i)
            .collect()
    }

    /// Acompanha o histórico: a marca de aceita do rascunho segue o desfazer/refazer, e
    /// mudanças cuja entrada sumiu do histórico (outra cena aberta) voltam a pendentes.
    fn sincronizar_rascunho(&mut self) {
        let (aplicadas, desfeitas) = (self.mudancas_aplicadas(), self.mudancas_desfeitas());
        let ia = &mut self.ia;
        let Some(r) = &mut ia.rascunho else {
            return;
        };
        ia.aplicadas
            .retain(|i, _| aplicadas.contains(i) || desfeitas.contains(i));
        for (i, m) in r.operacoes.iter_mut().enumerate() {
            if aplicadas.contains(&i) {
                m.aceita = Some(true);
            } else if m.aceita == Some(true) {
                m.aceita = None;
            }
        }
    }

    /// Aceita todas as mudanças pendentes do rascunho (uma por passo de desfazer).
    pub(crate) fn aceitar_pendentes(&mut self) -> Result<usize, String> {
        let aplicadas = self.mudancas_aplicadas();
        let r = self.ia.rascunho.as_ref().ok_or("nenhum rascunho")?;
        let pendentes: Vec<usize> = (0..r.operacoes.len())
            .filter(|i| !aplicadas.contains(i) && r.operacoes[*i].aceita != Some(false))
            .collect();
        let n = pendentes.len();
        self.aplicar_mudancas(&pendentes, Agrupamento::UmPorOperacao);
        Ok(n)
    }

    /// Painel do teste automático de fases.
    pub(crate) fn painel_playtest(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.ia.partidas)
                    .range(1..=4096)
                    .prefix("partidas "),
            );
            ui.add(
                egui::DragValue::new(&mut self.ia.tempo_max_s)
                    .range(1.0..=3600.0)
                    .prefix("até ")
                    .suffix(" s"),
            );
            ui.add(egui::DragValue::new(&mut self.ia.seed).prefix("semente "));
            ui.add(
                egui::DragValue::new(&mut self.ia.fios)
                    .range(0..=256)
                    .prefix("fios "),
            )
            .on_hover_text("0 = todos os núcleos");
        });
        ui.horizontal(|ui| {
            let rodando = self.ia.teste.is_some();
            if ui
                .add_enabled(!rodando, egui::Button::new("Testar a fase"))
                .on_hover_text("Agentes jogam a cena autoral atual (com as mudanças não salvas)")
                .clicked()
                && let Err(e) = self.iniciar_playtest()
            {
                self.avisar_erro(e);
            }
            if ui
                .add_enabled(!rodando, egui::Button::new("Só a análise estática"))
                .clicked()
                && let Some(cfg) = self.config_playtest()
            {
                self.ia.analise = Some(playtest::analisar_cena(&cfg).map_err(|e| e.to_string()));
            }
            if let Some(t) = &self.ia.teste {
                let feitas = t.controle.feitas.load(Ordering::Relaxed);
                ui.add(
                    egui::ProgressBar::new(feitas as f32 / t.total.max(1) as f32)
                        .desired_width(160.0)
                        .text(format!(
                            "{feitas}/{} · {:.0} s",
                            t.total,
                            t.inicio.elapsed().as_secs_f64()
                        )),
                );
                if ui.button("Cancelar").clicked() {
                    t.controle.cancelar.store(true, Ordering::Relaxed);
                }
                ui.ctx().request_repaint();
            }
        });
        if let Some(a) = &self.ia.analise {
            match a {
                Ok(a) => {
                    ui.label(format!(
                        "análise estática: lógica {} · vitória {} · derrota {} · ordem {}",
                        if a.logica_ok { "ok" } else { "com erros" },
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
                        a.ordem_objetivos.join(" > ")
                    ));
                }
                Err(e) => {
                    ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                }
            }
        }
        let Some(r) = self.ia.relatorio.clone() else {
            return;
        };
        let rel = match r {
            Ok(r) => r,
            Err(e) => {
                ui.colored_label(Color32::from_rgb(240, 110, 100), e);
                return;
            }
        };
        ui.separator();
        ui.label(format!(
            "{:?}: {} partidas · vitória {:.0}% · derrota {:.0}% · tempo esgotado {:.0}% · erros {}",
            rel.veredito, rel.jogadas, rel.venceu_pct, rel.perdeu_pct, rel.tempo_esgotado_pct, rel.erros
        ));
        if let Some(t) = &rel.tempo_vitoria {
            ui.label(format!(
                "tempo até vencer: média {:.1} s, mediana {:.1} s, p90 {:.1} s",
                t.media, t.mediana, t.p90
            ));
        }
        for (c, n) in &rel.causas_derrota {
            ui.label(format!("derrota: {c} ({n})"));
        }
        for b in &rel.bloqueios {
            let r = ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("bloqueio em '{}': {}", b.objetivo, b.motivo))
                        .color(Color32::from_rgb(240, 150, 90)),
                )
                .sense(egui::Sense::click()),
            );
            if r.clicked()
                && let Some(p) = b.onde
            {
                self.camera.enquadrar(p, 3.0, self.camera.duracao_transicao);
            }
        }
        for t in &rel.travamentos {
            let r = ui.add(
                egui::Label::new(format!(
                    "trava em {} ({} partidas) perto de ({:.1}, {:.1}, {:.1})",
                    t.objetivo.as_deref().unwrap_or("-"),
                    t.partidas,
                    t.posicao_media.x,
                    t.posicao_media.y,
                    t.posicao_media.z
                ))
                .sense(egui::Sense::click()),
            );
            if r.on_hover_text("clique para enquadrar").clicked() {
                self.camera
                    .enquadrar(t.posicao_media, 3.0, self.camera.duracao_transicao);
            }
        }
        if !rel.problematicas.is_empty() {
            ui.label(
                egui::RichText::new(format!(
                    "Partidas problemáticas ({})",
                    rel.problematicas.len()
                ))
                .strong(),
            );
        }
        let projeto = self.sessao.as_ref().map(|s| s.projeto.clone());
        for p in rel.problematicas.iter().take(50) {
            ui.horizontal(|ui| {
                if let Some(rp) = &p.replay {
                    let abs = match &projeto {
                        Some(pr) if rp.is_relative() => pr.join(rp),
                        _ => rp.clone(),
                    };
                    if ui.small_button("Abrir replay").clicked() {
                        self.fila.push(Comando::AbrirReplay(abs));
                    }
                }
                ui.label(format!(
                    "#{} {} ({}) · {}",
                    p.indice,
                    p.fim,
                    p.estrategia.nome(),
                    p.motivos.join("; ")
                ));
            });
        }
        if let Some(t) = &rel.arquivos.texto {
            ui.label(
                egui::RichText::new(format!("relatório: {}", t.display()))
                    .small()
                    .weak(),
            );
        }
    }

    /// Painel da construção assistida por IA.
    pub(crate) fn painel_construcao(&mut self, ui: &mut egui::Ui) {
        ui.label("Descreva a fase; o rascunho vira uma lista de mudanças para aceitar uma a uma.");
        ui.add(
            egui::TextEdit::multiline(&mut self.ia.pedido)
                .hint_text("vila ribeirinha com ponte quebrada e uma missão de resgate")
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal(|ui| {
            ui.checkbox(
                &mut self.ia.so_regras,
                "só o planejador local (sem motor-llm)",
            );
            let gerando = self.ia.gerando.is_some();
            if ui
                .add_enabled(
                    !gerando && !self.ia.pedido.trim().is_empty(),
                    egui::Button::new("Gerar rascunho"),
                )
                .clicked()
                && let Err(e) = self.iniciar_construcao()
            {
                self.ia.erro = Some(e);
            }
            if gerando {
                ui.spinner();
                ui.label("gerando...");
                ui.ctx().request_repaint();
            }
        });
        if let Some(e) = &self.ia.erro {
            ui.colored_label(Color32::from_rgb(240, 110, 100), e);
        }
        let Some(r) = self.ia.rascunho.clone() else {
            return;
        };
        ui.separator();
        ui.label(egui::RichText::new(format!("Rascunho ({}): {}", r.backend, r.resumo)).strong());
        for a in &r.avisos {
            ui.colored_label(Color32::from_rgb(240, 190, 90), a);
        }
        let aplicadas = self.mudancas_aplicadas();
        let desfeitas = self.mudancas_desfeitas();
        let pendentes: Vec<usize> = (0..r.operacoes.len())
            .filter(|i| !aplicadas.contains(i) && r.operacoes[*i].aceita != Some(false))
            .collect();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !pendentes.is_empty(),
                    egui::Button::new(format!("Aceitar as {} pendentes", pendentes.len())),
                )
                .clicked()
            {
                self.aplicar_mudancas(&pendentes, Agrupamento::UmPorOperacao);
            }
            if ui
                .add_enabled(
                    !pendentes.is_empty(),
                    egui::Button::new("Aceitar como um passo só"),
                )
                .clicked()
            {
                self.aplicar_mudancas(&pendentes, Agrupamento::PassoUnico);
            }
            if ui.button("Descartar o rascunho").clicked() {
                self.ia.rascunho = None;
                self.ia.aplicadas.clear();
            }
        });
        for (i, m) in r.operacoes.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                let aplicada = aplicadas.contains(&i);
                match (aplicada, m.aceita) {
                    (true, _) => {
                        ui.colored_label(Color32::from_rgb(110, 210, 130), "aplicada");
                    }
                    (false, None) if desfeitas.contains(&i) => {
                        ui.colored_label(Color32::from_rgb(230, 170, 60), "desfeita")
                            .on_hover_text("desfeita com Ctrl+Z; Ctrl+Y refaz, ou aceite de novo");
                        if ui.small_button("Aceitar de novo").clicked() {
                            self.aplicar_mudancas(&[i], Agrupamento::UmPorOperacao);
                        }
                    }
                    (false, Some(false)) => {
                        ui.colored_label(Color32::from_gray(140), "descartada");
                        if ui.small_button("reconsiderar").clicked()
                            && let Some(r) = &mut self.ia.rascunho
                            && let Some(x) = r.operacoes.get_mut(i)
                        {
                            x.aceita = None;
                        }
                    }
                    (false, _) => {
                        if ui.small_button("Aceitar").clicked() {
                            self.aplicar_mudancas(&[i], Agrupamento::UmPorOperacao);
                        }
                        if ui.small_button("Descartar").clicked()
                            && let Some(r) = &mut self.ia.rascunho
                        {
                            r.recusar(i);
                        }
                    }
                }
                ui.label(
                    egui::RichText::new(format!("[{}]", m.categoria))
                        .small()
                        .weak(),
                );
                ui.label(&m.descricao);
            });
        }
    }

    /// Aplica as mudanças dadas do rascunho (autor `ai-builder`, pela API). Cada passo de
    /// desfazer guarda a entrada do histórico que o aplicou (uma por mudança, ou uma para o
    /// grupo com [`Agrupamento::PassoUnico`]).
    fn aplicar_mudancas(&mut self, indices: &[usize], agrupamento: Agrupamento) {
        let Some(h) = self.sessao.as_ref().map(|s| s.handle.clone()) else {
            return;
        };
        let grupos: Vec<Vec<usize>> = match agrupamento {
            Agrupamento::PassoUnico => vec![indices.to_vec()],
            Agrupamento::UmPorOperacao => indices.iter().map(|&i| vec![i]).collect(),
        };
        let mut aplicadas = 0usize;
        let mut falhas: Vec<String> = Vec::new();
        {
            let ia = &mut self.ia;
            let Some(r) = &mut ia.rascunho else {
                return;
            };
            for g in grupos {
                let mut sub = r.clone();
                for (i, m) in sub.operacoes.iter_mut().enumerate() {
                    m.aceita = Some(g.contains(&i));
                }
                match builder::aplicar(&h, &mut sub, &Selecao::Marcadas, agrupamento) {
                    Ok(res) => {
                        falhas.extend(res.falhas.iter().map(|(i, e)| format!("#{i}: {e}")));
                        if res.aplicadas.is_empty() {
                            continue;
                        }
                        let entrada = h.with(|e| e.history().last().map(|x| x.indice));
                        for i in &res.aplicadas {
                            if let Some(k) = entrada {
                                ia.aplicadas.insert(*i, k);
                            }
                            r.aceitar(*i);
                            aplicadas += 1;
                        }
                    }
                    Err(e) => falhas.push(e.to_string()),
                }
            }
        }
        self.forcar_leitura = true;
        if falhas.is_empty() {
            self.avisar(format!("{aplicadas} mudança(s) do rascunho aplicadas"));
        } else {
            self.avisar_erro(format!("mudanças que falharam: {}", falhas.join(" | ")));
        }
    }
}
