//! Painel do Estúdio: conversa com o agente que cria o jogo.
//!
//! A tela só copia a [`estudio::Visao`] e desenha; rede, ferramentas e disco ficam no [`Estudio`].
//! Só daqui saem as decisões do usuário: modo autônomo, teto, aceite de licença e de uso online.

mod imagens;
mod itens;
mod modelos;
mod motor_fechado;

use egui::{Align, Color32, Key, Layout, RichText, Ui};
use estudio::{EstadoEtapa, Estudio, Item, Missao, Pergunta, Plano, ResumoSessao, Situacao};
use imagens::Imagens;
use mcp::consentimento::{Gasto, ReservaPendente, Teto};
use motor::Imagem;

/// Maior anexo aceito.
const ANEXO_MAX: u64 = 20 * 1024 * 1024;
const VERDE: Color32 = Color32::from_rgb(110, 210, 130);
const AMARELO: Color32 = Color32::from_rgb(240, 190, 90);
const VERMELHO: Color32 = Color32::from_rgb(240, 110, 100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pagina {
    #[default]
    Conversa,
    Conversas,
    Modelos,
    Gasto,
}

/// Estado da tela do chat. Um por projeto aberto.
#[derive(Default)]
pub struct PainelChat {
    pagina: Pagina,
    texto: String,
    anexos: Vec<Imagem>,
    aviso: Option<String>,
    criar_jogo: bool,
    genero: Option<String>,
    imagens: Imagens,
    sessoes: Vec<ResumoSessao>,
    copia: Copia,
    resposta: String,
    confirmar_autonomo: bool,
    confirmar_zerar: bool,
    teto: Option<(String, String)>,
    perdidas: Vec<ReservaPendente>,
    modelos: modelos::TelaModelos,
    motor_fechado: motor_fechado::MotorFechado,
}

/// Cópia da visão, refeita só quando ela muda.
#[derive(Default)]
struct Copia {
    revisao: Option<u64>,
    itens: Vec<Item>,
    plano: Plano,
    situacao: Situacao,
    gasto: Gasto,
    origem: Option<String>,
    contexto: (u32, u32),
    perguntas: Vec<Vista>,
    desfaziveis: Vec<u32>,
    desfeitos: Vec<u32>,
    titulo: String,
}

/// Uma pergunta, sem o canal de resposta.
enum Vista {
    Texto(String, Vec<String>),
    Aceite(motor::PedidoAceite),
}

impl Copia {
    fn atualizar(&mut self, e: &Estudio) {
        let v = e.visao();
        if self.revisao == Some(v.revisao) {
            return;
        }
        self.revisao = Some(v.revisao);
        // Só o fim da lista muda durante uma resposta: o começo igual não é copiado de novo.
        let iguais = self
            .itens
            .iter()
            .zip(&v.itens)
            .take_while(|(a, b)| a == b)
            .count();
        self.itens.truncate(iguais);
        self.itens.extend_from_slice(&v.itens[iguais..]);
        self.plano.clone_from(&v.plano);
        self.situacao.clone_from(&v.situacao);
        self.gasto = v.gasto;
        self.origem = v.origem.as_ref().map(ToString::to_string);
        self.contexto = v.contexto;
        self.perguntas = v
            .perguntas
            .iter()
            .map(|p| match p {
                Pergunta::Texto {
                    pergunta, opcoes, ..
                } => Vista::Texto(pergunta.clone(), opcoes.clone()),
                Pergunta::Aceite { pedido, .. } => Vista::Aceite(pedido.clone()),
            })
            .collect();
        self.desfaziveis.clone_from(&v.desfaziveis);
        self.desfeitos.clone_from(&v.desfeitos);
        self.titulo.clone_from(&v.titulo);
    }
}

fn situacao(s: &Situacao) -> String {
    match s {
        Situacao::Parado => "pronto".into(),
        Situacao::Pensando => "respondendo".into(),
        Situacao::NaFila(n) => format!("na fila do motor ({n})"),
        Situacao::Carregando(e, f) => format!("{e} ({:.0}%)", 100.0 * f),
        Situacao::Usando(f) => format!("usando {f}"),
        Situacao::EsperandoTarefas => "esperando assets".into(),
        Situacao::EsperandoUsuario => "esperando você".into(),
        Situacao::Verificando(t) => format!("verificando: {t}"),
        Situacao::Compactando => "resumindo a conversa".into(),
        Situacao::Reconectando(n) => format!("reconectando ao motor ({n})"),
        Situacao::Pausado => "pausado".into(),
    }
}

impl PainelChat {
    /// Desenha o painel inteiro.
    pub fn mostrar(&mut self, ui: &mut Ui, estudio: &Estudio) {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(AMARELO, "Experimental");
            ui.weak("Confira o resultado; Ctrl+Z desfaz.");
        });
        self.copia.atualizar(estudio);
        self.cabecalho(ui, estudio);
        ui.separator();
        match self.pagina {
            Pagina::Conversa => self.conversa(ui, estudio),
            Pagina::Conversas => self.conversas(ui, estudio),
            Pagina::Modelos => self.modelos.mostrar(ui, estudio),
            Pagina::Gasto => self.gasto(ui, estudio),
        }
        self.dialogo_autonomo(ui, estudio);
        self.modelos.dialogos(ui, estudio);
    }

    fn cabecalho(&mut self, ui: &mut Ui, e: &Estudio) {
        ui.horizontal_wrapped(|ui| {
            for (p, nome) in [
                (Pagina::Conversa, "Conversa"),
                (Pagina::Conversas, "Conversas"),
                (Pagina::Modelos, "Modelos"),
                (Pagina::Gasto, "Gasto"),
            ] {
                if ui.selectable_label(self.pagina == p, nome).clicked() && self.pagina != p {
                    self.pagina = p;
                    match p {
                        Pagina::Conversas => self.sessoes = e.sessoes(),
                        Pagina::Gasto => self.perdidas = e.reservas_perdidas(),
                        _ => {}
                    }
                }
            }
            ui.separator();
            let mut autonomo = e.autonomo();
            let dica = "O agente trabalha dentro da pasta do projeto sem pedir confirmação. Só você liga e desliga; teto, licenças e uso online continuam valendo.";
            if ui
                .checkbox(&mut autonomo, "Modo autônomo")
                .on_hover_text(dica)
                .clicked()
            {
                // Ligar pede confirmação; desligar é na hora.
                if autonomo {
                    self.confirmar_autonomo = true;
                } else {
                    e.definir_autonomo(false);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let trabalhando = self.copia.situacao != Situacao::Parado;
            if trabalhando {
                ui.spinner();
            }
            ui.label(situacao(&self.copia.situacao));
            if trabalhando {
                let pausado = e.pausado();
                if ui
                    .small_button(if pausado { "Continuar" } else { "Pausar" })
                    .on_hover_text("A pausa vale antes da próxima resposta ou ferramenta.")
                    .clicked()
                {
                    e.pausar(!pausado);
                }
                if ui.small_button("Cancelar").clicked() {
                    e.cancelar();
                }
            }
            let g = &self.copia.gasto;
            let tokens = match g.teto.tokens {
                Some(t) => format!("{} de {} tokens", milhar(g.tokens), milhar(t)),
                None => format!("{} tokens", milhar(g.tokens)),
            };
            let cor = if g.sem_tokens() || (g.teto.usd > 0.0 && g.livre_usd() <= 0.0) {
                VERMELHO
            } else {
                ui.visuals().weak_text_color()
            };
            ui.colored_label(
                cor,
                format!(
                    "US$ {:.2} de {:.2} · {tokens}",
                    g.usd + g.reservado_usd,
                    g.teto.usd
                ),
            )
            .on_hover_text("Gasto e teto deste projeto. Mude em Gasto.");
            if let Some(o) = &self.copia.origem {
                ui.weak(o).on_hover_text("Quem respondeu por último.");
            }
            let (usado, max) = self.copia.contexto;
            if usado > 0 && max > 0 {
                ui.weak(format!(
                    "contexto {:.0}%",
                    100.0 * usado as f32 / max as f32
                ));
            }
        });
    }

    fn conversa(&mut self, ui: &mut Ui, e: &Estudio) {
        let motor_fora = match &e.ia().motor {
            Some(Err(m)) => Some(m.clone()),
            Some(Ok(_)) => {
                motor_fechado::aprender();
                None
            }
            None => None,
        };
        if let Some(m) = motor_fora {
            self.motor_fechado.mostrar(ui, e, &m);
        }
        self.plano(ui);
        let altura = self.altura_da_entrada();
        let livre = (ui.available_height() - altura).max(120.0);
        let ultimo_turno = self.copia.itens.last().map_or(0, |i| i.turno);
        egui::ScrollArea::vertical()
            .id_salt("conversa-estudio")
            .max_height(livre)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if self.copia.itens.is_empty() {
                    ui.weak("Peça uma mudança no projeto ou marque \"Criar um jogo completo\" e descreva o jogo.");
                }
                let mut turno = 0;
                for item in &self.copia.itens {
                    let desfeito = self.copia.desfeitos.contains(&item.turno);
                    if item.turno != turno {
                        turno = item.turno;
                        self.barra_do_turno(ui, e, turno, desfeito, turno == ultimo_turno);
                    }
                    ui.scope(|ui| {
                        if desfeito {
                            ui.set_opacity(0.5);
                        }
                        itens::mostrar(ui, item, &mut self.imagens);
                    });
                }
            });
        self.perguntas(ui, e);
        self.entrada(ui, e);
    }

    fn barra_do_turno(&self, ui: &mut Ui, e: &Estudio, turno: u32, desfeito: bool, ultimo: bool) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.weak(format!("pedido {turno}"));
            if desfeito {
                ui.weak("desfeito");
            } else if self.copia.situacao == Situacao::Parado
                && self.copia.desfaziveis.contains(&turno)
            {
                let (texto, dica) = if ultimo {
                    (
                        "Desfazer",
                        "Volta a cena e os arquivos ao que eram antes deste pedido.",
                    )
                } else {
                    (
                        "Desfazer daqui",
                        "Volta a cena e os arquivos ao que eram antes deste pedido, incluindo os pedidos seguintes.",
                    )
                };
                if ui.small_button(texto).on_hover_text(dica).clicked() {
                    e.desfazer(turno);
                }
            }
        });
    }

    fn plano(&self, ui: &mut Ui) {
        let etapas = &self.copia.plano.etapas;
        if etapas.is_empty() {
            return;
        }
        let feitas = etapas
            .iter()
            .filter(|e| e.estado == EstadoEtapa::Feita)
            .count();
        egui::CollapsingHeader::new(format!("Plano · {feitas} de {}", etapas.len()))
            .id_salt("plano-estudio")
            .show(ui, |ui| {
                for e in etapas {
                    let texto = RichText::new(&e.titulo);
                    let (marca, texto) = match e.estado {
                        EstadoEtapa::Pendente => ("a fazer", texto),
                        EstadoEtapa::Fazendo => ("fazendo", texto.strong()),
                        EstadoEtapa::Feita => ("feita", texto.color(VERDE)),
                        EstadoEtapa::Descartada => ("descartada", texto.strikethrough().weak()),
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.weak(marca);
                        ui.label(texto);
                        if !e.nota.is_empty() {
                            ui.weak(&e.nota);
                        }
                    });
                }
            });
    }

    fn perguntas(&mut self, ui: &mut Ui, e: &Estudio) {
        let mut acao: Option<Box<dyn FnOnce()>> = None;
        for (i, p) in self.copia.perguntas.iter().enumerate() {
            ui.group(|ui| match p {
                Vista::Texto(pergunta, opcoes) => {
                    ui.strong(pergunta);
                    ui.horizontal_wrapped(|ui| {
                        for o in opcoes {
                            if ui.button(o).clicked() {
                                let o = o.clone();
                                acao = Some(Box::new(move || e.responder(i, o)));
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.resposta);
                        let pode = !self.resposta.trim().is_empty();
                        if ui
                            .add_enabled(pode, egui::Button::new("Responder"))
                            .clicked()
                        {
                            let r = std::mem::take(&mut self.resposta);
                            acao = Some(Box::new(move || e.responder(i, r)));
                        }
                    });
                }
                Vista::Aceite(p) => {
                    ui.strong(format!("Gerar {}?", p.funcao));
                    ui.label(p.estimativa.to_string());
                    if p.motivos.contains(&motor::MotivoAceite::PrecoDesconhecido) {
                        ui.colored_label(
                            AMARELO,
                            "O motor não sabe quanto isto custa e o modelo pode ser pago. O teto em dólares não consegue limitar.",
                        );
                    }
                    if let Some(l) = &p.estimativa.licenca {
                        ui.label(format!("Licença: {}", l.nome));
                        if let Some(r) = &l.restricao {
                            ui.colored_label(AMARELO, r);
                        }
                        if let Some(u) = &l.url {
                            ui.hyperlink(u);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Aceitar e gerar").clicked() {
                            acao = Some(Box::new(move || e.aceitar(i, true)));
                        }
                        if ui.button("Não gerar").clicked() {
                            acao = Some(Box::new(move || e.aceitar(i, false)));
                        }
                    });
                }
            });
        }
        if let Some(a) = acao {
            a();
        }
    }

    fn altura_da_entrada(&self) -> f32 {
        let linhas = self.texto.lines().count().clamp(3, 8) as f32;
        let mut h = 70.0 + linhas * 18.0;
        if !self.anexos.is_empty() {
            h += 60.0;
        }
        if self.aviso.is_some() {
            h += 22.0;
        }
        h + self
            .copia
            .perguntas
            .iter()
            .map(|p| match p {
                Vista::Texto(..) => 100.0,
                Vista::Aceite(_) => 150.0,
            })
            .sum::<f32>()
    }

    fn entrada(&mut self, ui: &mut Ui, e: &Estudio) {
        self.receber_anexos(ui);
        if let Some(a) = &self.aviso {
            let fechar = ui.horizontal(|ui| {
                ui.colored_label(VERMELHO, a);
                ui.small_button("ok").clicked()
            });
            if fechar.inner {
                self.aviso = None;
            }
        }
        if !self.anexos.is_empty() {
            let mut tirar = None;
            ui.horizontal_wrapped(|ui| {
                for (i, a) in self.anexos.iter().enumerate() {
                    ui.vertical(|ui| {
                        self.imagens.anexo(ui, a, 40.0);
                        if ui.small_button("tirar").clicked() {
                            tirar = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = tirar {
                self.anexos.remove(i);
            }
        }
        let linhas = self.texto.lines().count().clamp(3, 8);
        let campo = egui::TextEdit::multiline(&mut self.texto)
            .hint_text("O que você quer fazer? Enter envia, Shift+Enter quebra a linha.")
            .desired_rows(linhas)
            .desired_width(f32::INFINITY)
            .return_key(egui::KeyboardShortcut::new(
                egui::Modifiers::SHIFT,
                Key::Enter,
            ));
        let r = ui.add(campo);
        let enter = r.has_focus()
            && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift && !i.modifiers.alt);
        // Colar texto já vem do egui; imagem não gera evento, então olha a tecla solta.
        let colar = r.has_focus() && ui.input(|i| i.key_released(Key::V) && i.modifiers.command);
        if colar {
            self.imagens.colar(ui.ctx(), false);
        }
        let mut enviar = false;
        ui.horizontal(|ui| {
            if ui
                .small_button("Colar imagem")
                .on_hover_text("Também dá para arrastar arquivos para cá.")
                .clicked()
            {
                self.imagens.colar(ui.ctx(), true);
            }
            let parado = self.copia.situacao == Situacao::Parado;
            if parado {
                ui.checkbox(&mut self.criar_jogo, "Criar um jogo completo")
                    .on_hover_text("O agente segue até o jogo compilar, vencer, perder e rodar sem erro, ou até parar e dizer por quê.");
            }
            if parado && self.criar_jogo {
                egui::ComboBox::from_id_salt("genero-estudio")
                    .selected_text(self.genero.as_deref().unwrap_or("o agente escolhe"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.genero, None, "o agente escolhe");
                        for g in estudio::generos() {
                            ui.selectable_value(&mut self.genero, Some(g.to_string()), g);
                        }
                    });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let pode = !self.texto.trim().is_empty();
                let nome = if parado { "Enviar" } else { "Mandar recado" };
                enviar = ui.add_enabled(pode, egui::Button::new(nome)).clicked();
            });
        });
        if (enviar || enter) && !self.texto.trim().is_empty() {
            let texto = std::mem::take(&mut self.texto).trim().to_string();
            let parado = self.copia.situacao == Situacao::Parado;
            let missao = (parado && self.criar_jogo).then(|| Missao {
                genero: self.genero.clone(),
                aprovada: false,
            });
            self.criar_jogo = false;
            e.enviar(texto, std::mem::take(&mut self.anexos), missao);
            r.request_focus();
        }
    }

    fn receber_anexos(&mut self, ui: &Ui) {
        let soltos = ui.input(|i| i.raw.dropped_files.clone());
        for f in soltos {
            self.imagens
                .abrir_arquivo(ui.ctx(), f.path().to_path_buf(), ANEXO_MAX);
        }
        for r in self.imagens.novas() {
            match r {
                Ok(i) => self.anexos.push(i),
                Err(e) => self.aviso = Some(e),
            }
        }
    }

    fn conversas(&mut self, ui: &mut Ui, e: &Estudio) {
        let livre = self.copia.situacao == Situacao::Parado;
        if !livre {
            ui.weak("Termine ou cancele o pedido em andamento para trocar de conversa.");
        }
        if ui
            .add_enabled(livre, egui::Button::new("Nova conversa"))
            .clicked()
        {
            e.nova_sessao();
            self.pagina = Pagina::Conversa;
        }
        let mut abrir = None;
        for s in &self.sessoes {
            ui.horizontal_wrapped(|ui| {
                let titulo = if s.titulo.is_empty() {
                    "(sem pedidos)"
                } else {
                    &s.titulo
                };
                if ui.add_enabled(livre, egui::Button::new(titulo)).clicked() {
                    abrir = Some(s.id.clone());
                }
                ui.weak(data(s.mudada_ms));
                if s.em_andamento {
                    ui.colored_label(AMARELO, "parou no meio; abra e mande continuar");
                }
            });
        }
        if let Some(id) = abrir {
            e.abrir_sessao(id);
            self.pagina = Pagina::Conversa;
        }
    }

    fn gasto(&mut self, ui: &mut Ui, e: &Estudio) {
        let g = self.copia.gasto;
        ui.label(format!(
            "Gasto neste projeto: US$ {:.4} e {} tokens.",
            g.usd,
            milhar(g.tokens)
        ));
        if g.reservado_usd > 0.0 {
            ui.label(format!(
                "Reservado para o que está em andamento: US$ {:.4}.",
                g.reservado_usd
            ));
        }
        ui.add_space(6.0);
        ui.label("Com o teto em dólares em zero, nada pago roda. Modelos deste computador não custam dólares.");
        ui.label("Modelo online sem preço conhecido só roda com um teto de tokens.");
        ui.weak("O agente não vê nem muda o teto. Ele fica fora da pasta do projeto.");
        ui.add_space(6.0);
        let (usd, tokens) = self.teto.get_or_insert_with(|| {
            (
                format!("{:.2}", g.teto.usd),
                g.teto.tokens.map(|t| t.to_string()).unwrap_or_default(),
            )
        });
        egui::Grid::new("teto-estudio")
            .num_columns(2)
            .show(ui, |ui| {
                ui.label("Teto em dólares");
                ui.text_edit_singleline(usd);
                ui.end_row();
                ui.label("Teto de tokens (vazio = sem limite)");
                ui.text_edit_singleline(tokens);
                ui.end_row();
            });
        let lido = ler_teto(usd, tokens);
        ui.horizontal(|ui| {
            let mudou = lido.as_ref().is_ok_and(|t| *t != g.teto);
            if ui
                .add_enabled(mudou, egui::Button::new("Salvar teto"))
                .clicked()
                && let Ok(t) = &lido
            {
                e.definir_teto(*t);
                self.teto = None;
            }
            if self.confirmar_zerar {
                ui.label("Zerar a contagem?");
                if ui.button("Zerar").clicked() {
                    e.zerar_gasto();
                    self.confirmar_zerar = false;
                }
                if ui.button("Não").clicked() {
                    self.confirmar_zerar = false;
                }
            } else if ui.button("Zerar contagem...").clicked() {
                self.confirmar_zerar = true;
            }
        });
        if let Err(m) = lido {
            ui.colored_label(VERMELHO, m);
        }
        if self.perdidas.is_empty() {
            return;
        }
        ui.separator();
        ui.heading("Reservas de uma queda");
        ui.weak(
            "Pedidos que estavam em andamento quando o editor fechou. Continuam contando no teto.",
        );
        let mut encerrar = None;
        for (i, r) in self.perdidas.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(&r.descricao);
                ui.weak(format!(
                    "até US$ {:.2} e {} tokens · {}",
                    r.usd,
                    milhar(r.tokens),
                    data(r.desde_ms)
                ));
                if ui
                    .small_button("Encerrar")
                    .on_hover_text(
                        "Conta o que o motor-llm informar; se ele não souber, o valor reservado.",
                    )
                    .clicked()
                {
                    encerrar = Some(i);
                }
            });
        }
        if let Some(i) = encerrar {
            e.encerrar_reserva(self.perdidas.remove(i));
        }
    }

    fn dialogo_autonomo(&mut self, ui: &Ui, e: &Estudio) {
        if !self.confirmar_autonomo {
            return;
        }
        egui::Modal::new(egui::Id::unique("ligar-autonomo")).show(ui.ctx(), |ui| {
            ui.set_max_width(460.0);
            ui.heading("Ligar o modo autônomo neste projeto?");
            ui.label("O agente vai criar, mudar e apagar arquivos, compilar e rodar código C# e abrir o jogo sem pedir confirmação, dentro da pasta do projeto.");
            ui.label("Continuam com você: teto de gasto, licenças, uso de modelos online e o que age fora da pasta.");
            ui.horizontal(|ui| {
                if ui.button("Ligar").clicked() {
                    e.definir_autonomo(true);
                    self.confirmar_autonomo = false;
                }
                if ui.button("Cancelar").clicked() {
                    self.confirmar_autonomo = false;
                }
            });
        });
    }
}

fn ler_teto(usd: &str, tokens: &str) -> Result<Teto, String> {
    let usd = usd
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or("O teto em dólares é um número, como 5 ou 2,50.")?;
    let limpo: String = tokens
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    let tokens = match limpo.as_str() {
        "" => None,
        t => Some(
            t.parse::<u64>()
                .map_err(|_| "O teto de tokens é um número inteiro, como 500000.")?,
        ),
    };
    Ok(Teto { usd, tokens })
}

/// Número com pontos de milhar.
fn milhar(n: u64) -> String {
    let s = n.to_string();
    let mut r = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            r.push('.');
        }
        r.push(c);
    }
    r
}

/// Tamanho em GB ou MB.
fn tamanho(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
    } else {
        format!("{:.0} MB", bytes as f64 / f64::from(1 << 20))
    }
}

/// Data e hora UTC de um instante em ms Unix.
fn data(ms: u64) -> String {
    let s = ms / 1000;
    // Dias civis a partir da época (algoritmo de Howard Hinnant).
    let z = (s / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dia = doy - (153 * mp + 2) / 5 + 1;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    let ano = yoe + era * 400 + i64::from(mes <= 2);
    format!(
        "{dia:02}/{mes:02}/{ano} {:02}:{:02} UTC",
        s / 3600 % 24,
        s / 60 % 60
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn teto_aceita_virgula_e_recusa_lixo() {
        let t = ler_teto(" 2,50 ", "1.000.000").unwrap();
        assert_eq!((t.usd, t.tokens), (2.5, Some(1_000_000)));
        assert_eq!(ler_teto("0", "").unwrap().tokens, None);
        for (u, t) in [("", ""), ("-1", ""), ("inf", ""), ("1", "muitos")] {
            assert!(ler_teto(u, t).is_err(), "{u} {t}");
        }
    }

    #[test]
    fn textos_de_numero_e_data() {
        assert_eq!(milhar(1_234_567), "1.234.567");
        assert_eq!(milhar(12), "12");
        assert_eq!(data(1_798_070_400_000), "24/12/2026 00:00 UTC");
    }
}
