//! "Jogar em janela": abre o `evengia-runtime` de verdade no projeto e na cena atuais, pelo canal
//! de controle (`mcp::jogo`), e mostra estado, erros e log dele num painel. É o mesmo jogo que as
//! ferramentas `jogo_*` do MCP comandam: há no máximo um por projeto, e ele fecha com o editor.
//!
//! Uma thread própria fala com o jogo; a interface só lê [`Retrato`].

use crate::app::EditorApp;
use crate::comandos::Comando;
use egui::Color32;
use mcp::jogo::{JogoAberto, JogoDoProjeto, OpcoesJogo};
use parking_lot::Mutex;
use runtime::controle::{
    DesempenhoJogo, ErroControle, ErrosJogo, EstadoJogo, LinhaLog, LogJogo, Pedido,
};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

const PRAZO_PEDIDO: Duration = Duration::from_secs(10);
/// Intervalo entre leituras.
const INTERVALO: Duration = Duration::from_millis(500);
/// Linhas de log guardadas.
const LINHAS: usize = 1000;

/// Situação da janela do jogo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Fase {
    /// Abrindo.
    #[default]
    Abrindo,
    /// Aberta e respondendo.
    Aberta,
    /// Fechada (pelo jogador, pelo editor ou pelo Claude).
    Fechada,
    /// Não abriu ou parou de responder.
    Falhou(String),
}

/// O que se sabe do jogo aberto.
#[derive(Clone, Debug, Default)]
pub struct Retrato {
    /// Fase.
    pub fase: Fase,
    /// Estado.
    pub estado: EstadoJogo,
    /// Erros.
    pub erros: ErrosJogo,
    /// Desempenho.
    pub desempenho: DesempenhoJogo,
    /// Log, do mais antigo para o mais novo.
    pub log: VecDeque<LinhaLog>,
}

/// Acompanhamento do jogo aberto.
pub struct JanelaJogo {
    retrato: Arc<Mutex<Retrato>>,
    fechar: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Cena pedida (vazia se o jogo foi aberto pelo Claude).
    pub cena: String,
}

impl JanelaJogo {
    /// Abre o jogo na cena dada, ou acompanha o que já está aberto (`cena` = `None`). `acordar` é
    /// chamado quando algo muda.
    pub fn nova(
        jogo: JogoDoProjeto,
        projeto: &Path,
        cena: Option<String>,
        acordar: impl Fn() + Send + 'static,
    ) -> Result<Self, String> {
        let retrato = Arc::new(Mutex::new(Retrato::default()));
        let fechar = Arc::new(AtomicBool::new(false));
        let (r2, f2) = (retrato.clone(), fechar.clone());
        let projeto = projeto.to_path_buf();
        let c2 = cena.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-janela-jogo".into())
            .spawn(move || {
                let fase = match acompanhar(&jogo, &projeto, c2, &r2, &f2, &acordar) {
                    Ok(()) => Fase::Fechada,
                    Err(e) => Fase::Falhou(e),
                };
                r2.lock().fase = fase;
                acordar();
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            retrato,
            fechar,
            thread: Some(thread),
            cena: cena.unwrap_or_default(),
        })
    }

    /// Cópia do que se sabe agora.
    pub fn retrato(&self) -> Retrato {
        self.retrato.lock().clone()
    }

    /// Ainda acompanha um jogo aberto.
    pub fn viva(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Pede para fechar, sem esperar.
    pub fn fechar(&self) {
        self.fechar.store(true, Ordering::SeqCst);
    }
}

impl Drop for JanelaJogo {
    fn drop(&mut self) {
        self.fechar();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn acompanhar(
    jogo: &JogoDoProjeto,
    projeto: &Path,
    cena: Option<String>,
    retrato: &Mutex<Retrato>,
    fechar: &AtomicBool,
    acordar: &dyn Fn(),
) -> Result<(), String> {
    if let Some(c) = cena {
        let op = OpcoesJogo {
            cena: (!c.is_empty()).then_some(c),
            discreto: true,
            ..OpcoesJogo::default()
        };
        let novo = match JogoAberto::abrir(projeto, &op, fechar) {
            Ok(j) => j,
            Err(_) if fechar.load(Ordering::SeqCst) => return Ok(()),
            Err(e) => return Err(e),
        };
        if let Some(antigo) = jogo.trocar(Some(Arc::new(novo))) {
            antigo.fechar();
        }
    }
    let mut visto = 0;
    while let Some(j) = jogo.atual() {
        if fechar.load(Ordering::SeqCst) {
            jogo.trocar(None);
            j.fechar();
            return Ok(());
        }
        match ler(&j, &mut visto, retrato) {
            Ok(()) => {}
            // fechar a janela derruba o canal um pouco antes do processo
            Err(_) if !vivo_em_breve(&j) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
        acordar();
        let passo = Duration::from_millis(50);
        let mut espera = Duration::ZERO;
        while espera < INTERVALO && !fechar.load(Ordering::SeqCst) {
            std::thread::sleep(passo);
            espera += passo;
        }
    }
    Ok(())
}

fn vivo_em_breve(j: &JogoAberto) -> bool {
    std::thread::sleep(Duration::from_millis(500));
    j.vivo()
}

fn ler(j: &JogoAberto, visto: &mut u64, retrato: &Mutex<Retrato>) -> Result<(), ErroControle> {
    let estado: EstadoJogo = j.pedir(Pedido::Estado, PRAZO_PEDIDO)?;
    let erros: ErrosJogo = j.pedir(Pedido::Erros, PRAZO_PEDIDO)?;
    // sem reiniciar: a janela de medida é de quem mede pelo MCP
    let desempenho: DesempenhoJogo =
        j.pedir(Pedido::Desempenho { reiniciar: false }, PRAZO_PEDIDO)?;
    let log: LogJogo = j.pedir(
        Pedido::Log {
            desde: *visto,
            nivel: "info".into(),
            limite: 200,
        },
        PRAZO_PEDIDO,
    )?;
    *visto = log.ultimo;
    let mut r = retrato.lock();
    r.fase = Fase::Aberta;
    r.estado = estado;
    r.erros = erros;
    r.desempenho = desempenho;
    r.log.extend(log.linhas);
    let sobra = r.log.len().saturating_sub(LINHAS);
    r.log.drain(..sobra);
    Ok(())
}

fn cor_do_nivel(nivel: &str) -> Color32 {
    match nivel.to_lowercase().as_str() {
        "error" => Color32::from_rgb(240, 110, 100),
        "warn" | "warning" => Color32::from_rgb(240, 190, 90),
        _ => Color32::from_gray(200),
    }
}

impl EditorApp {
    /// Pede a janela do jogo. Com mudanças por salvar, pergunta antes: o jogo lê do disco.
    pub(crate) fn pedir_janela_jogo(&mut self) {
        if self.dados.as_ref().is_some_and(|d| d.sujo) {
            self.ui.dialogos.salvar_e_jogar = true;
        } else {
            self.fila.push(Comando::JogarEmJanela);
        }
    }

    /// Abre a janela do jogo na cena atual.
    pub(crate) fn abrir_janela_jogo(&mut self, ctx: &egui::Context) -> Result<(), String> {
        let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
        let cena = self
            .dados
            .as_ref()
            .map(|d| d.cena_caminho.clone())
            .unwrap_or_default();
        if self.janela_jogo.as_ref().is_some_and(JanelaJogo::viva) {
            return Err("o jogo já está aberto em outra janela".into());
        }
        let (jogo, projeto) = (s.jogo.clone(), s.projeto.clone());
        let c = ctx.clone();
        self.janela_jogo = Some(JanelaJogo::nova(
            jogo,
            &projeto,
            Some(cena.clone()),
            move || c.request_repaint(),
        )?);
        self.modelo
            .m::<crate::ecs::Paineis>()
            .mostrar(crate::ecs::Aba::JanelaJogo);
        self.avisar(format!("abrindo o jogo em janela ({cena})"));
        Ok(())
    }

    /// Pergunta antes de abrir o jogo com a cena por salvar.
    pub(crate) fn dialogo_salvar_e_jogar(&mut self, ctx: &egui::Context) {
        if !self.ui.dialogos.salvar_e_jogar {
            return;
        }
        let mut fim = false;
        egui::Modal::new(egui::Id::unique("salvar-e-jogar")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("A cena tem mudanças por salvar");
            ui.label("A janela do jogo abre a cena que está no disco.");
            ui.horizontal(|ui| {
                if ui.button("Salvar e jogar").clicked() {
                    self.fila.push(Comando::SalvarCena(String::new()));
                    self.fila.push(Comando::JogarEmJanela);
                    fim = true;
                }
                if ui.button("Jogar a versão salva").clicked() {
                    self.fila.push(Comando::JogarEmJanela);
                    fim = true;
                }
                if ui.button("Cancelar").clicked() {
                    fim = true;
                }
            });
        });
        if fim {
            self.ui.dialogos.salvar_e_jogar = false;
        }
    }

    /// Painel da janela do jogo.
    pub(crate) fn painel_janela_jogo(&mut self, ui: &mut egui::Ui) {
        let mut viva = self.janela_jogo.as_ref().is_some_and(JanelaJogo::viva);
        // o Claude pode ter aberto o jogo pela ferramenta `jogo_abrir`
        if !viva
            && let Some(s) = &self.sessao
            && s.jogo.atual().is_some()
        {
            let c = ui.ctx().clone();
            let nova = JanelaJogo::nova(s.jogo.clone(), &s.projeto, None, move || {
                c.request_repaint()
            });
            match nova {
                Ok(j) => {
                    self.janela_jogo = Some(j);
                    viva = true;
                }
                Err(e) => self.avisar_erro(e),
            }
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!viva, egui::Button::new("Jogar em janela"))
                .clicked()
            {
                self.pedir_janela_jogo();
            }
            if ui
                .add_enabled(viva, egui::Button::new("Fechar o jogo"))
                .clicked()
            {
                self.fila.push(Comando::FecharJanelaJogo);
            }
        });
        let Some(j) = &self.janela_jogo else {
            ui.label("Abre o jogo como o jogador vê: menus, scripts C#, som, controles e saves.");
            return;
        };
        let r = j.retrato();
        match &r.fase {
            Fase::Abrindo => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("abrindo {}", j.cena));
                });
            }
            Fase::Aberta => {
                let (e, d) = (&r.estado, &r.desempenho);
                ui.label(format!(
                    "{} · {} · {:.0} s de jogo · telas: {}",
                    e.cena,
                    if e.carregando {
                        format!("carregando {:.0}%", e.carga * 100.0)
                    } else if e.pausado {
                        "pausado".into()
                    } else if e.resultado.is_empty() {
                        "jogando".into()
                    } else {
                        e.resultado.clone()
                    },
                    e.tempo,
                    if e.telas.is_empty() {
                        "nenhuma".into()
                    } else {
                        e.telas.join(", ")
                    }
                ));
                ui.label(format!(
                    "{:.0} fps · 99% dos quadros em {:.1} ms · passo p99 {:.1} ms · {}×{} · {} · {}",
                    d.fps, d.p99_ms, d.passo_p99_ms, e.janela.0, e.janela.1, e.qualidade, e.placa
                ));
            }
            Fase::Fechada => {
                ui.label("O jogo foi fechado.");
            }
            Fase::Falhou(m) => {
                ui.colored_label(cor_do_nivel("error"), m);
            }
        }
        if !r.erros.erros.is_empty() {
            ui.separator();
            ui.strong(format!("Erros e avisos ({})", r.erros.erros.len()));
            for e in &r.erros.erros {
                let lugar = if e.arquivo.is_empty() {
                    e.origem.clone()
                } else {
                    format!("{}({},{})", e.arquivo, e.linha, e.coluna)
                };
                ui.colored_label(
                    cor_do_nivel(&e.severidade),
                    format!("{lugar}: {} {}", e.codigo, e.mensagem),
                );
            }
        }
        if !r.log.is_empty() {
            ui.separator();
            for l in &r.log {
                ui.label(
                    egui::RichText::new(format!("{} {}: {}", l.nivel, l.alvo, l.texto))
                        .monospace()
                        .small()
                        .color(cor_do_nivel(&l.nivel)),
                );
            }
        }
    }
}
