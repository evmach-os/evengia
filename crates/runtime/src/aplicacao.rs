//! Aplicação da janela: abre o jogo em segundo plano com a tela de carregamento, passa ao jogo
//! ([`crate::app::App`]) e atende o canal de controle do começo ao fim, inclusive durante o
//! carregamento, depois de um erro de abertura e com a janela minimizada.

use crate::abertura::Abertura;
use crate::app::App;
use crate::args::Args;
use crate::atendimento::{
    Atendimento, DestinoDeQuadros, EntradaQuadro, JogoControlado, PrintEmCurso,
};
use crate::carregamento::{self, Arte};
use crate::exportado::JogoExportado;
use crate::janela::{Ajuste, Passo, planejar};
use crate::placa::Escolha;
use crate::prints;
use egui::ViewportCommand;
use runtime::controle::{
    AcaoMenu, DesempenhoJogo, EstadoInterface, EstadoJogo, MedidaForaDaTela, Servidor,
};
use sim_core::gpu::Contexto;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// O que a janela recebe do `main`.
#[derive(Debug)]
pub struct Inicio {
    /// Linha de comando.
    pub args: Args,
    /// Jogo exportado.
    pub exportado: Option<JogoExportado>,
    /// Nome do jogo.
    pub nome: String,
    /// Placa escolhida.
    pub placa: Arc<Mutex<Escolha>>,
    /// Marcado quando o jogo não abriu.
    pub falhou: Arc<AtomicBool>,
}

enum Fase {
    Abrindo(Abertura),
    Jogo(Box<App>),
    Falhou(String),
}

/// Ver o módulo.
pub struct Aplicacao {
    fase: Fase,
    atendimento: Option<Atendimento>,
    inicio: Inicio,
    /// Contexto da janela, entregue também à simulação (`None` = só a tela de erro).
    gpu: Option<Arc<Contexto>>,
    quadro: u64,
    relogio: Instant,
    /// Tamanho exato da janela, até acertar.
    ajuste: Option<Ajuste>,
    /// Imagem e dicas da tela de carregamento, depois de lidas.
    arte: Option<Arte>,
}

impl std::fmt::Debug for Aplicacao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Aplicacao")
            .field("quadro", &self.quadro)
            .field("atendimento", &self.atendimento)
            .finish_non_exhaustive()
    }
}

/// A janela está minimizada ou coberta (o eframe só desenha se for pedido).
pub fn oculta(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().visible() == Some(false))
}

impl Aplicacao {
    /// Começa a abrir o jogo.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        inicio: Inicio,
        controle: Option<Servidor>,
    ) -> anyhow::Result<Self> {
        let ajuste = inicio.args.area_pedida().map(Ajuste::new);
        let render = cc
            .wgpu_render_state
            .clone()
            .ok_or_else(|| anyhow::anyhow!("o eframe não criou o contexto wgpu"))?;
        // antes de abrir a cena: a simulação usa este mesmo dispositivo
        let gpu = render::contexto_da_janela(
            &render.instance,
            &render.adapter,
            &render.device,
            &render.queue,
        );
        Ok(Self {
            fase: Fase::Abrindo(Abertura::comecar(
                inicio.args.clone(),
                inicio.exportado.clone(),
                gpu.clone(),
            )),
            gpu: Some(gpu),
            atendimento: controle.map(Atendimento::new),
            inicio,
            quadro: 0,
            relogio: Instant::now(),
            ajuste,
            arte: None,
        })
    }

    /// Só a tela de erro (o manifesto do jogo exportado não serve).
    pub fn com_erro(inicio: Inicio, erro: String) -> Self {
        tracing::error!("{erro}");
        inicio.falhou.store(true, Ordering::SeqCst);
        let ajuste = inicio.args.area_pedida().map(Ajuste::new);
        Self {
            fase: Fase::Falhou(erro),
            atendimento: None,
            gpu: None,
            inicio,
            quadro: 0,
            relogio: Instant::now(),
            ajuste,
            arte: None,
        }
    }

    fn falhar(&mut self, erro: String, ctx: &egui::Context) {
        tracing::error!("{erro}");
        self.inicio.falhou.store(true, Ordering::SeqCst);
        // execução automática: ninguém vai ler a tela
        let a = &self.inicio.args;
        if self.atendimento.is_none() && (a.frames.is_some() || a.entrada.is_some()) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.fase = Fase::Falhou(erro);
    }

    /// Deixa a área de desenho com o tamanho pedido em `--janela`, em pixels.
    fn acertar_janela(&mut self, frame: &eframe::Frame) {
        let (Some(a), Some(w)) = (&mut self.ajuste, frame.winit_window()) else {
            return;
        };
        let mut area = w.inner_size();
        match a.quadro((area.width, area.height)) {
            Passo::Esperar => {}
            Passo::Pronta => self.ajuste = None,
            Passo::Desistir => {
                tracing::warn!(
                    "--janela {}x{}: o sistema deixou a área em {}x{}",
                    a.area.0,
                    a.area.1,
                    area.width,
                    area.height
                );
                self.ajuste = None;
            }
            Passo::Pedir => {
                let (pedida, fora) = (a.area, w.outer_size());
                let monitor = w.current_monitor().or_else(|| w.primary_monitor());
                let plano = monitor.as_ref().map(|m| {
                    let moldura = if w.is_decorated() {
                        (
                            fora.width.saturating_sub(area.width),
                            fora.height.saturating_sub(area.height),
                        )
                    } else {
                        (0, 0)
                    };
                    planejar(pedida, (m.size().width, m.size().height), moldura)
                });
                if let Some(p) = plano {
                    if p.sem_moldura && w.is_decorated() {
                        tracing::info!("--janela: a área pedida não cabe com moldura; abrindo sem");
                        w.set_decorations(false);
                    }
                    if p.maior_que_o_monitor {
                        tracing::warn!("--janela: a área pedida é maior que o monitor");
                    }
                }
                (area.width, area.height) = pedida;
                let _ = w.request_inner_size(area);
                if let (Some(p), Some(m)) = (plano, monitor) {
                    let mut canto = m.position();
                    canto.x += p.canto.0;
                    canto.y += p.canto.1;
                    w.set_outer_position(canto);
                }
            }
        }
    }

    fn conferir_abertura(&mut self, ctx: &egui::Context) {
        let Fase::Abrindo(a) = &self.fase else {
            return;
        };
        let Some(r) = a.resultado() else {
            return;
        };
        let app = r.and_then(|aberto| {
            let gpu = self.gpu.as_ref().ok_or("sem contexto de vídeo")?;
            tracing::info!("jogo aberto em {:.1} s", a.segundos());
            let arte = self
                .arte
                .take()
                .unwrap_or_else(|| Arte::nova(ctx, &a.andamento().arte));
            let coberta = (arte, a.inicio());
            App::new(gpu, &self.inicio, aberto, ctx, coberta).map_err(|e| format!("{e:#}"))
        });
        match app {
            Ok(app) => self.fase = Fase::Jogo(Box::new(app)),
            Err(e) => self.falhar(e, ctx),
        }
    }
}

/// O jogo antes de existir, para o canal de controle.
struct SemJogo<'a> {
    quadro: u64,
    agora: f64,
    /// Fração e etapa, ou o erro.
    situacao: Result<(f32, String), String>,
    placa: String,
    ctx: &'a egui::Context,
}

impl JogoControlado for SemJogo<'_> {
    fn agora(&self) -> f64 {
        self.agora
    }
    fn quadro(&self) -> u64 {
        self.quadro
    }
    fn pronto(&self) -> Result<(), String> {
        Err(match &self.situacao {
            Ok((f, e)) => format!(
                "o jogo ainda está carregando ({:.0}%: {e}); espere `carregando` ficar falso",
                f * 100.0
            ),
            Err(e) => format!("o jogo não abriu: {e}"),
        })
    }
    fn estado(&self) -> EstadoJogo {
        EstadoJogo {
            quadro: self.quadro,
            carregando: self.situacao.is_ok(),
            carga: self.situacao.as_ref().map_or(0.0, |s| s.0),
            erro: self.situacao.as_ref().err().cloned().unwrap_or_default(),
            janela: crate::app::tamanho_px(self.ctx),
            placa: self.placa.clone(),
            ..EstadoJogo::default()
        }
    }
    fn interface(&self) -> EstadoInterface {
        EstadoInterface::default()
    }
    fn apertar(&mut self, _e: EntradaQuadro) {}
    fn menu(&mut self, _a: &AcaoMenu) -> Result<(), String> {
        self.pronto()
    }
    fn pedir_print(&mut self) -> PrintEmCurso {
        prints::pedir_para_controle(self.ctx, self.quadro)
    }
    fn pedir_quadro(&mut self, destino: DestinoDeQuadros) {
        prints::pedir_quadro(self.ctx, self.quadro, destino);
    }
    fn fora_da_tela(&mut self, _quadros: u32) -> Result<MedidaForaDaTela, String> {
        Err("o jogo ainda não abriu".into())
    }
    fn desempenho(&mut self, _reiniciar: bool) -> DesempenhoJogo {
        DesempenhoJogo::default()
    }
    fn scripts(&self) -> api::ScriptStatus {
        api::ScriptStatus::default()
    }
    fn linhas_log(&self) -> Vec<api::LogLine> {
        api::LogBuffer::global().lines(usize::MAX, api::LogLevel::Trace)
    }
    fn leitura(&self) -> u64 {
        0
    }
    fn condicao(&self, _texto: &str) -> Option<Result<bool, String>> {
        None
    }
    fn tem_regra_de_vitoria(&self) -> bool {
        false
    }
    fn conferir_acao(&self, _nome: &str) -> Result<(), String> {
        self.pronto()
    }
    fn fechar(&mut self) {
        self.ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

impl eframe::App for Aplicacao {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // com o canal aberto, o jogo segue desenhando mesmo minimizado: sem isto os pedidos
        // esperariam alguém restaurar a janela
        if self.atendimento.is_some() && oculta(ctx) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.quadro += 1;
        self.acertar_janela(frame);
        self.conferir_abertura(&ctx);
        if let Fase::Jogo(app) = &mut self.fase {
            app.desenhar(ui, frame, self.atendimento.as_mut());
            return;
        }
        let situacao = match &self.fase {
            Fase::Abrindo(a) => {
                let x = a.andamento();
                if self.arte.is_none() && x.fracao > 0.15 {
                    self.arte = Some(Arte::nova(&ctx, &x.arte));
                }
                carregamento::desenhar(
                    ui.painter(),
                    self.arte.as_ref().unwrap_or(&Arte::default()),
                    &carregamento::Andamento {
                        nome: &self.inicio.nome,
                        // o resto da barra é a imagem da fase
                        fracao: x.fracao * 0.7,
                        etapa: &x.etapa,
                        segundos: a.segundos() as f32,
                        opacidade: 1.0,
                        texto: true,
                    },
                );
                Ok((x.fracao * 0.7, x.etapa))
            }
            Fase::Falhou(e) => {
                carregamento::desenhar_erro(ui, &self.inicio.nome, e);
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                Err(e.clone())
            }
            Fase::Jogo(_) => return,
        };
        if let Some(a) = &mut self.atendimento {
            a.quadro(&mut SemJogo {
                quadro: self.quadro,
                agora: self.relogio.elapsed().as_secs_f64(),
                situacao,
                placa: self
                    .inicio
                    .placa
                    .lock()
                    .map(|p| p.em_uso.clone())
                    .unwrap_or_default(),
                ctx: &ctx,
            });
        }
        ctx.request_repaint();
    }

    fn on_exit(&mut self) {
        // primeiro o canal: quem espera recebe a resposta antes do encerramento
        self.atendimento = None;
        match &mut self.fase {
            Fase::Abrindo(a) => a.cancelar(),
            Fase::Jogo(app) => app.finalizar(),
            Fase::Falhou(_) => {}
        }
    }
}
