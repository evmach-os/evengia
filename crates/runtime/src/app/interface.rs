//! Telas, comandos da interface, atalhos e opções do jogador.

use super::{Adiado, App, EstadoTelas, Telas, mapa_de_valor, slot_de};
use crate::dados::{self, DadosUi};
use crate::entrada::QuadroEntrada;
use crate::leitura::Retorno;
use crate::opcoes::{NIVEIS_DO_PAINEL, PREF_STATS, PREF_STATS_CANTO, nivel_por_nome};
use crate::saves;
use crate::sobreposicao::Nivel;
use game::comandos;
use render::QualityPreset;
use runtime::stats::Canto;
use std::time::Instant;
use ui::data::{PREF_ESCALA, PREF_PLACA, PREF_SINCRONIA, PREF_TELA_CHEIA};
use ui::{ComandoJogo, TipoTela, UiCommand, Value};
use world::ValueMap;

/// Tela que recebe o foco (a de cima com o que focar).
pub(super) fn tela_interativa(lay: &ui::UiLayout) -> Option<&ui::LayoutTela> {
    lay.telas.iter().rev().find(|t| match t.tipo {
        TipoTela::Menu | TipoTela::Modal => true,
        TipoTela::Sobreposicao => !t.focaveis.is_empty(),
        TipoTela::Hud => false,
    })
}

impl App {
    /// As telas do jogo (HUD, diálogo) ficam sempre no fundo da pilha durante a partida, menos
    /// as escondidas por `ui.hide`.
    pub(super) fn garantir_telas_jogo(&mut self) {
        if !self.jogo_iniciado || self.carregando() {
            return;
        }
        let pilha = self.ui.pilha();
        let jogo: Vec<String> = self
            .telas
            .jogo
            .iter()
            .filter(|t| !self.ocultas.contains(*t))
            .cloned()
            .collect();
        let ok = pilha.len() >= jogo.len() && pilha[..jogo.len()] == jogo[..];
        if ok {
            return;
        }
        let mut nova = jogo.clone();
        nova.extend(pilha.into_iter().filter(|t| !self.telas.jogo.contains(t)));
        let ids: Vec<&str> = nova.iter().map(String::as_str).collect();
        if let Err(e) = self.ui.substituir_pilha(&ids) {
            tracing::warn!("telas do jogo: {e}");
        }
    }

    pub(super) fn marcar_opcoes(&mut self) {
        self.opcoes.volumes = self.som.volumes();
        self.opcoes.qualidade = self.visao.qualidade().nome().to_string();
        self.opcoes_sujas.get_or_insert_with(Instant::now);
    }

    pub(super) fn salvar_opcoes(&mut self, forcar: bool) {
        let Some(t) = self.opcoes_sujas else {
            return;
        };
        if !forcar && t.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        self.opcoes_sujas = None;
        if let Some(a) = &self.arquivo_opcoes {
            match self.opcoes.salvar(a) {
                Ok(()) => tracing::debug!("opções salvas em {}", a.display()),
                Err(e) => tracing::warn!("não foi possível salvar as opções: {e}"),
            }
        }
    }

    pub(super) fn evento_do_runtime(
        &mut self,
        tipo: &str,
        dados: &Value,
        ctx: &egui::Context,
    ) -> bool {
        match game::input::normalizar(tipo).as_str() {
            "ir_menu_principal" | "menu_principal" | "voltar_ao_menu" => {
                self.adiar(Adiado::MenuPrincipal);
            }
            "proxima_fase" => match self.proxima_fase.clone() {
                Some(p) => self.adiar(Adiado::ProximaFase(p)),
                None => {
                    self.sobre
                        .avisar(Nivel::Info, "Não há próxima fase: voltando ao menu.");
                    self.adiar(Adiado::MenuPrincipal);
                }
            },
            "recarregar_checkpoint" | "tentar_de_novo" | "voltar_checkpoint" => {
                self.tentar_de_novo();
            }
            "reiniciar_fase" => self.adiar(Adiado::ReiniciarFase),
            "carregar_save" | "carregar_jogo" | "continuar_jogo" => {
                let slot = slot_de(dados);
                let nome = if slot <= 0 {
                    String::new()
                } else {
                    saves::nome_do_slot(slot)
                };
                self.adiar(Adiado::CarregarSave(nome));
            }
            "salvar_jogo" | "salvar" => {
                let nome = saves::nome_do_slot(slot_de(dados));
                self.salvar_jogo(&nome);
            }
            "restaurar_controles" => {
                use ui::ControlsBackend as _;
                self.controles.restaurar_padrao();
                self.ponte.configurar(&self.controles, self.ui.telas());
                match self.controles.salvar() {
                    Ok(_) => self
                        .sobre
                        .avisar(Nivel::Sucesso, "Controles padrão restaurados."),
                    Err(e) => self.sobre.avisar(Nivel::Erro, e),
                }
            }
            "sair" | "sair_do_jogo" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => return false,
        }
        true
    }

    pub(super) fn tratar_comando(&mut self, cmd: UiCommand, ctx: &egui::Context) {
        tracing::debug!("interface: {cmd:?}");
        match cmd {
            UiCommand::AbrirTela(_) => self.som.interface("confirmar"),
            UiCommand::FecharTela | UiCommand::Voltar => self.som.interface("cancelar"),
            UiCommand::Continuar => self.som.interface("confirmar"),
            UiCommand::IniciarJogo(c) => {
                self.som.interface("confirmar");
                self.adiar(Adiado::IniciarJogo(c));
            }
            UiCommand::Sair => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            UiCommand::DefinirVariavel { nome, valor } => {
                if self.jogo.vars.contains_key(&nome) {
                    self.comandos.pedir(move |e| {
                        if let Err(x) = e.set_var(&nome, Some(valor)) {
                            tracing::warn!("variável '{nome}': {x}");
                        }
                        Retorno::default()
                    });
                } else {
                    self.usar_preferencia(&nome, &valor);
                    self.opcoes.preferencias.insert(nome, valor);
                    self.marcar_opcoes();
                }
                self.som.interface("clique");
            }
            // opção do jogador, guardada com volume e controles: não é assunto das regras da fase
            UiCommand::EmitirEvento { tipo, dados } if tipo == "opcao" => {
                let mapa = mapa_de_valor(&dados);
                if let (Some(Value::Text(nome)), Some(valor)) =
                    (mapa.get("nome"), mapa.get("valor"))
                {
                    self.opcoes.preferencias.insert(nome.clone(), valor.clone());
                    self.marcar_opcoes();
                }
                self.som.interface("clique");
            }
            UiCommand::EmitirEvento { tipo, dados } => {
                self.som.interface("confirmar");
                let tratado = self.evento_do_runtime(&tipo, &dados, ctx);
                if self.jogo_iniciado {
                    let origem = self.jogo.jogador.clone().unwrap_or_default();
                    let mapa = mapa_de_valor(&dados);
                    self.comandos.pedir(move |e| {
                        if let Err(x) = e.fire_event(&tipo, &origem, "interface", mapa)
                            && !tratado
                        {
                            tracing::warn!("evento '{tipo}': {x}");
                        }
                        Retorno::default()
                    });
                } else if !tratado {
                    tracing::info!("evento de interface '{tipo}' fora do jogo (ignorado)");
                }
            }
            UiCommand::Remapear { acao, indice } => {
                self.controles.iniciar(&acao, indice, self.quadro);
                self.sobre.avisar(
                    Nivel::Info,
                    format!("Aperte a nova tecla ou botão para \"{acao}\" (Esc cancela)."),
                );
            }
            UiCommand::CancelarRemapeamento => {
                use ui::ControlsBackend as _;
                self.controles.cancelar_captura();
                self.som.interface("cancelar");
                self.sobre.avisar(Nivel::Info, "Remapeamento cancelado.");
            }
            UiCommand::DefinirVolume { canal, valor } => {
                self.som.definir_volume(dados::canal_audio(canal), valor);
                self.marcar_opcoes();
                self.som.interface("clique");
            }
            UiCommand::DefinirQualidade(q) => match QualityPreset::por_nome(&q) {
                Some(p) => {
                    self.visao.definir_qualidade(p);
                    self.marcar_opcoes();
                    self.som.interface("clique");
                }
                None => tracing::warn!("qualidade '{q}' desconhecida"),
            },
            UiCommand::EscolherOpcaoDialogo(i) => {
                // sem opções, a caixa de diálogo mostra só "Continuar": pula a fala
                let opcao = self
                    .jogo
                    .dialogo
                    .as_ref()
                    .and_then(|d| d.opcoes.get(i))
                    .map(|o| o.indice);
                self.comandos.pedir(move |e| {
                    let r = match opcao {
                        Some(idx) => e.choose(idx),
                        None => e.advance_dialog(),
                    };
                    Retorno::de(r.map_err(|x| format!("Diálogo: {x}")))
                });
            }
            UiCommand::UsarItem(item) => {
                let Some(j) = self.jogo.jogador.clone() else {
                    return;
                };
                let mut d = ValueMap::new();
                d.insert("item".into(), Value::Text(item.clone()));
                d.insert("entidade".into(), Value::Text(j.clone()));
                self.comandos.pedir(move |e| {
                    let r = e.fire_event("usar_item", &j, &item, d);
                    Retorno::de(r.map_err(|x| format!("Usar {item}: {x}")))
                });
            }
            UiCommand::Jogo(c) => self.comando_de_jogo(c, ctx),
        }
    }

    /// Nível do painel de desempenho ao abrir: o da linha de comando ou o guardado nas opções.
    pub(super) fn aplicar_stats(&mut self, pedido: Option<u8>) {
        let texto = |n: &str| self.opcoes.preferencias.get(n).cloned().unwrap_or_default();
        let (nivel, canto) = (texto(PREF_STATS), texto(PREF_STATS_CANTO));
        self.usar_preferencia(PREF_STATS_CANTO, &canto);
        match pedido {
            Some(n) => self.stats.definir(n),
            None => self.usar_preferencia(PREF_STATS, &nivel),
        }
    }

    fn guardar_stats(&mut self) {
        let nome = NIVEIS_DO_PAINEL[usize::from(self.stats.nivel())];
        self.opcoes
            .preferencias
            .insert(PREF_STATS.into(), Value::Text(nome.into()));
        self.marcar_opcoes();
    }

    /// Ctrl+Shift+Alt+S troca o nível do painel de desempenho. O S sai da entrada até ser solto, para não
    /// virar comando do jogo.
    pub(super) fn atalho_dos_niveis(&mut self, q: &mut QuadroEntrada) {
        let com = |a: &str, b: &str| q.raw.teclas.contains(a) || q.raw.teclas.contains(b);
        let modificadores = com("ctrl_esq", "ctrl_dir")
            && com("shift_esq", "shift_dir")
            && com("alt_esq", "alt_dir");
        if q.novas.tecla("s") && modificadores {
            self.s_do_atalho = true;
            self.stats.alternar_nivel();
            self.guardar_stats();
        }
        if self.s_do_atalho {
            self.s_do_atalho = q.raw.teclas.remove("s");
            q.novas.teclas.retain(|t| t != "s");
        }
    }

    pub(super) fn atalhos(&mut self, q: &QuadroEntrada) {
        if q.novas.tecla("f3") {
            self.stats.ligar_ou_desligar();
            self.guardar_stats();
        }
        // depuração, só com o painel aberto: as linhas técnicas e, com Shift, malhas ↔ partículas
        if self.stats.nivel() > 0 && q.novas.tecla("f4") && !q.shift {
            self.stats.depuracao = !self.stats.depuracao;
            self.stats.definir(3);
        } else if self.stats.nivel() > 0 && q.novas.tecla("f4") {
            let m = self.visao.alternar_modo_visual();
            self.sobre.avisar(
                Nivel::Info,
                match m {
                    render::VisualMode::Malhas => "Visual: malhas",
                    render::VisualMode::Particulas => "Visual: partículas (depuração)",
                },
            );
        }
        if q.novas.tecla("f5") {
            self.salvar_jogo("rapido");
        }
        if q.novas.tecla("f9") {
            self.adiar(Adiado::CarregarSave(String::new()));
        }
        if q.novas.tecla("f6") {
            let atual = self.visao.qualidade();
            let todas = QualityPreset::ALL;
            let i = todas.iter().position(|x| *x == atual).unwrap_or(0);
            let nova = todas[(i + 1) % todas.len()];
            self.visao.definir_qualidade(nova);
            self.marcar_opcoes();
            self.sobre
                .avisar(Nivel::Info, format!("Qualidade: {}", nova.nome()));
        }
        if q.novas.tecla("f11") {
            let ligada = !self.tela_cheia;
            self.usar_tela_cheia(ligada);
            self.opcoes
                .preferencias
                .insert(PREF_TELA_CHEIA.into(), Value::Bool(ligada));
            self.marcar_opcoes();
        }
    }

    pub(super) fn recarregar_ui(&mut self, ctx: &egui::Context) {
        if self.exportado {
            return;
        }
        let r = self.ui.recarregar_se_mudou();
        if r.is_empty() {
            return;
        }
        for x in r {
            match x.resultado {
                ui::ResultadoRecarga::Recarregado { telas, avisos } => {
                    self.erros_ui.retain(|e| !e.starts_with(&x.arquivo));
                    self.sobre.avisar(
                        Nivel::Info,
                        format!(
                            "Interface recarregada: {} ({})",
                            x.arquivo,
                            telas.join(", ")
                        ),
                    );
                    for a in avisos {
                        tracing::debug!("interface: {a}");
                    }
                }
                ui::ResultadoRecarga::Removido => {
                    tracing::info!("interface: {} removido", x.arquivo);
                }
                ui::ResultadoRecarga::Rejeitado(d)
                    if d.iter().any(|x| x.codigo == "tela-duplicada")
                        && let Some(r) = crate::ui_padrao::ceder(&mut self.ui, &x.arquivo) =>
                {
                    self.erros_ui.retain(|e| !e.starts_with(&x.arquivo));
                    match r {
                        Ok(telas) => self.sobre.avisar(
                            Nivel::Info,
                            format!(
                                "Interface recarregada: {} ({}) no lugar da padrão",
                                x.arquivo,
                                telas.join(", ")
                            ),
                        ),
                        Err(m) => {
                            self.erros_ui.push(m.clone());
                            self.sobre.avisar(Nivel::Erro, format!("Interface: {m}"));
                        }
                    }
                }
                ui::ResultadoRecarga::Rejeitado(d) => {
                    let m = d.first().map(|x| x.to_string()).unwrap_or_default();
                    self.erros_ui.retain(|e| !e.starts_with(&x.arquivo));
                    self.erros_ui.push(m.clone());
                    self.sobre.avisar(Nivel::Erro, format!("Interface: {m}"));
                }
            }
        }
        self.imagens.limpar();
        ui::egui_backend::esquecer_texturas(ctx);
        self.numero_lido = None;
        crate::ui_padrao::completar(&mut self.ui);
        self.telas = Telas::detectar(&self.ui);
        self.ponte.configurar(&self.controles, self.ui.telas());
    }

    pub(super) fn rotulo_print(&self) -> String {
        let pilha = self.ui.pilha();
        pilha
            .iter()
            .rev()
            .find(|t| {
                self.ui
                    .tela(t)
                    .is_some_and(|d| d.tipo != TipoTela::Hud && d.tipo != TipoTela::Sobreposicao)
            })
            .cloned()
            .or_else(|| {
                if self.jogo.dialogo.is_some() {
                    Some("dialogo".into())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| if self.jogo_iniciado { "jogo" } else { "inicio" }.into())
    }

    /// Situação das telas abertas.
    pub(super) fn estado_telas(&self, tamanho: (u32, u32)) -> EstadoTelas {
        let dados = dados_ui!(self, tamanho);
        let lay = self.ui.layout(tamanho, &dados);
        let topo = tela_interativa(&lay);
        EstadoTelas {
            topo_jogo: topo.is_some_and(|t| self.telas.jogo.contains(&t.id)),
            interativa: topo.is_some(),
            coberto: lay
                .telas
                .iter()
                .any(|t| t.fundo.is_some_and(|c| c.0[3] == 255)),
        }
    }

    /// Opções de vídeo valem na hora, menos a placa: o dispositivo nasce com a janela.
    fn usar_preferencia(&mut self, nome: &str, valor: &Value) {
        match nome {
            PREF_PLACA => {
                let nome = valor.as_str().unwrap_or_default();
                let aviso = match nome {
                    "" => "A placa mais potente será usada na próxima abertura do jogo".into(),
                    n if n == self.placa.em_uso => format!("Placa de vídeo: {n}"),
                    n => format!("{n} será usada na próxima abertura do jogo"),
                };
                self.sobre.avisar(Nivel::Info, aviso);
            }
            PREF_ESCALA => self.visao.definir_escala(valor.as_f32().unwrap_or(1.0)),
            PREF_SINCRONIA => self.sincronia = Some(valor.truthy()),
            PREF_TELA_CHEIA => self.usar_tela_cheia(valor.truthy()),
            PREF_STATS => {
                let n = valor.as_str().and_then(nivel_por_nome).unwrap_or(0);
                self.stats.definir(n);
            }
            PREF_STATS_CANTO => {
                self.stats.canto = valor.as_str().and_then(Canto::por_nome).unwrap_or_default();
            }
            _ => {}
        }
    }

    fn usar_tela_cheia(&mut self, ligada: bool) {
        self.tela_cheia = ligada;
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(ligada));
    }

    /// Pedidos das telas às regras do jogo; as opções, as fases e os menus seguem pelos comandos
    /// genéricos.
    fn comando_de_jogo(&mut self, c: ComandoJogo, ctx: &egui::Context) {
        let Some(j) = self.jogo.jogador.clone().filter(|_| self.jogo_iniciado) else {
            return self.tratar_comando(c.equivalente(), ctx);
        };
        let entrada = match &c {
            ComandoJogo::FabricarReceita(r) => comandos::fabricar(&j, r),
            ComandoJogo::Comprar {
                loja,
                item,
                quantidade,
            } => comandos::comprar(&j, loja, item, *quantidade),
            ComandoJogo::Vender {
                loja,
                item,
                quantidade,
            } => comandos::vender(&j, loja, item, *quantidade),
            ComandoJogo::Construir(c) => {
                let f = self.visao.pose.forward();
                comandos::construir(&j, c, None, (-f.x).atan2(-f.z).to_degrees())
            }
            ComandoJogo::EmpunharArma(a) => comandos::equipar(&j, a),
            ComandoJogo::Salvar(id) => {
                let id = if id.is_empty() { "rapido" } else { id }.to_string();
                return self.salvar_jogo(&id);
            }
            ComandoJogo::Carregar(id) => return self.adiar(Adiado::CarregarSave(id.clone())),
            _ => return self.tratar_comando(c.equivalente(), ctx),
        };
        self.vitrines_em = None;
        self.comandos
            .pedir(move |e| Retorno::de(e.game_input(entrada).map_err(|x| x.to_string())));
    }

    /// Respostas das mudanças pedidas ao mundo.
    pub(super) fn receber_respostas(&mut self) {
        for r in self.comandos.respostas() {
            if let Some(s) = r.som {
                self.som.interface(s);
            }
            if let Some((n, t)) = r.aviso {
                self.sobre.avisar(n, t);
            }
            if r.salvou {
                self.salvos = None;
            }
            if let Some(v) = r.vitrines {
                self.vitrines = v;
            }
            match r.respawn {
                Some(Ok(cp)) => {
                    self.mostrar_telas_jogo();
                    self.som.parar_falas();
                    self.sobre
                        .avisar(Nivel::Info, format!("De volta ao checkpoint ({cp})"));
                }
                Some(Err(e)) => {
                    self.voltando = None;
                    tracing::warn!("respawn: {e}; recomeçando a fase");
                    self.adiar(Adiado::ReiniciarFase);
                }
                None => {}
            }
        }
    }

    pub(super) fn atualizar_virtuais(&mut self) {
        let salvos = self.salvos.get_or_insert_with(|| self.saves.listar());
        let tem_save = salvos.iter().any(|s| s.incompativel.is_none());
        let v = &mut self.virtuais;
        v.insert("tem_save".into(), Value::Bool(tem_save));
        v.insert("cena".into(), Value::Text(self.jogo.cena.clone()));
        v.insert("projeto".into(), Value::Text(self.nome_projeto.clone()));
        v.insert("tempo_jogo".into(), Value::Float(self.jogo.tempo_s));
        v.insert("fps".into(), Value::Float(self.medidas.fps_recente()));
        v.insert(
            "jogando".into(),
            Value::Bool(self.jogo_iniciado && self.jogo.outcome.jogando()),
        );
    }

    pub(super) fn status_scripts(&mut self) {
        let s = &self.publicado.painel.scripts;
        if *s == self.scripts {
            return;
        }
        let s = s.clone();
        if !self.exportado {
            if s.recargas > self.scripts.recargas && !s.has_errors() && self.quadro > 1 {
                self.sobre.avisar(
                    Nivel::Info,
                    format!("Scripts recarregados em {} ms", s.ultima_recarga_ms),
                );
            }
            if s.has_errors() && !self.scripts.has_errors() {
                self.sobre
                    .avisar(Nivel::Erro, "Erro de compilação nos scripts C#");
            }
        }
        self.scripts = s;
    }

    /// Material que não carregou, ou não inteiro: o que é feito dele nasce errado ou não nasce, e sem aviso parece defeito da fase.
    pub(super) fn status_materiais(&mut self) {
        let novos = &self.publicado.painel.problemas_materiais;
        if *novos == self.problemas_materiais {
            return;
        }
        // no jogo exportado, só o registro, que a engine já escreveu ao montar o mundo
        if !self.exportado {
            for d in novos {
                if !self.problemas_materiais.contains(d) {
                    tracing::warn!("material com problema: {d}");
                }
            }
        }
        self.problemas_materiais.clone_from(novos);
    }

    pub(super) fn cursor(&mut self, ctx: &egui::Context, jogo_ativo: bool) {
        // com o canal de controle mandando, o mouse continua de quem está na máquina
        let prender =
            jogo_ativo && !self.automatico && !self.comandado && self.entrada.janela_focada();
        if prender == self.cursor_preso {
            return;
        }
        self.cursor_preso = prender;
        let modo = if prender {
            egui::CursorGrab::Confined
        } else {
            egui::CursorGrab::None
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(modo));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!prender));
    }
}
