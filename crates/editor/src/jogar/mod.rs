//! O jogo no viewport: ao tocar, a interface do jogo aparece por cima do mundo, o som toca e,
//! com o foco no viewport, teclado, mouse e controle vão para o jogo. Parar refaz o mundo da cena
//! autoral, sem perder edições.
//!
//! O que troca de cena (menu principal, próxima fase) e os saves ficam para a janela do jogo
//! ([`crate::janela_jogo`]): aqui a cena aberta é a que está sendo editada.

mod dados;
mod entrada;
mod mira;
mod ponte;
pub mod som;
mod telas;

use crate::app::EditorApp;
use crate::camera_editor::{EntradaCamera, FonteVista};
use crate::comandos::Comando;
use crate::ecs::EstadoVisual;
use api::acoes::{AoInteragir, ao_interagir, valor_da_acao};
use api::{EngineEvent, EngineHandle, EventSubscription, SubscribeOptions};
use dados::{DadosUi, EstadoJogo};
use entrada::{Entrada, Quadro};
use game::{ActionMap, GameRules, InputState, ValorAcao};
use glam::{Vec2, Vec3};
use render::{CameraPose, QualityPreset};
use som::Som;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use telas::Vitrines;
use ui::data::ComandoJogo;
use ui::{TipoTela, UiCommand, UiRuntime, Value};
use world::camera::CameraMode;
use world::quadro::QuadroMundo;
use world::{InputEvent, ValueMap};

/// Telas da engine para o que a pasta `ui/` do projeto não define. A ordem importa: quem abre
/// outra tela vem depois dela.
const TELAS_PADRAO: [(&str, &str); 7] = [
    (
        "opcoes",
        include_str!("../../../../templates/projeto/ui/opcoes.ui.ron"),
    ),
    (
        "inventario",
        include_str!("../../../../templates/projeto/ui/inventario.ui.ron"),
    ),
    (
        "hud",
        include_str!("../../../../templates/projeto/ui/hud.ui.ron"),
    ),
    (
        "dialogo",
        include_str!("../../../../templates/projeto/ui/dialogo.ui.ron"),
    ),
    (
        "vitoria",
        include_str!("../../../../templates/projeto/ui/vitoria.ui.ron"),
    ),
    (
        "derrota",
        include_str!("../../../../templates/projeto/ui/derrota.ui.ron"),
    ),
    (
        "pausa",
        include_str!("../../../../templates/projeto/ui/pausa.ui.ron"),
    ),
];
const TEMA_PADRAO: &str = include_str!("../../../../templates/projeto/ui/tema.ui.ron");

/// Fala com legenda.
#[derive(Clone, Debug)]
struct Fala {
    nome: String,
    texto: String,
    ate: f64,
}

/// O jogo tocando no viewport.
pub struct Partida {
    ui: UiRuntime,
    som: Som,
    entrada: Entrada,
    mapa: ActionMap,
    estado_input: InputState,
    enviados: BTreeMap<String, (f32, Vec2)>,
    /// Direção do olhar, e a última mandada para a engine.
    mira: Option<(f32, f32)>,
    mira_enviada: Option<(f32, f32)>,
    ponte: Arc<ponte::Ponte>,
    /// Receitas e loja, lidas só com uma tela aberta.
    vitrines: Vitrines,
    vitrines_em: Option<Instant>,
    /// Loja que o jogo abriu.
    loja: Option<String>,
    eventos: EventSubscription,
    /// Último estado lido.
    estado: EstadoJogo,
    extras: BTreeMap<String, Value>,
    /// Telas que ficam no fundo da pilha durante o jogo (HUD, diálogo).
    do_jogo: Vec<String>,
    ocultas: BTreeSet<String>,
    fala: Option<Fala>,
    pausada_pela_ui: bool,
    fonte_antes: FonteVista,
    cursor_preso: bool,
}

/// Jogo no viewport.
pub struct Jogar {
    /// Ao tocar, mostra a interface, toca o som e aceita entrada.
    pub completo: bool,
    /// O jogo, se estiver tocando.
    pub partida: Option<Partida>,
    /// Dá o foco ao viewport no próximo quadro.
    pub pedir_foco: bool,
    /// Onde está o botão "Abrir a primeira fase", quando a cena aberta é a do menu.
    pub botao_da_fase: Option<egui::Rect>,
}

impl Default for Jogar {
    fn default() -> Self {
        Self {
            completo: true,
            partida: None,
            pedir_foco: false,
            botao_da_fase: None,
        }
    }
}

/// Id do viewport no egui: é ele que recebe o foco do teclado.
pub fn id_viewport() -> egui::Id {
    egui::Id::unique("viewport-do-mundo")
}

fn completar_telas(rt: &mut UiRuntime) {
    let faltam: Vec<_> = TELAS_PADRAO
        .iter()
        .filter(|(id, _)| rt.tela(id).is_none())
        .collect();
    if faltam.is_empty() {
        return;
    }
    // o `_` põe os padrões antes dos arquivos do projeto, que prevalecem
    let tema = [("_padrao/tema.ui.ron".to_string(), TEMA_PADRAO)];
    let telas = faltam
        .iter()
        .map(|(id, t)| (format!("_padrao/{id}.ui.ron"), *t));
    for (nome, texto) in tema.into_iter().chain(telas) {
        if let Err(d) = rt.carregar_texto(&nome, texto) {
            tracing::warn!(
                "interface padrão {nome}: {}",
                d.first().map(|x| x.to_string()).unwrap_or_default()
            );
        }
    }
}

fn telas_do_jogo(rt: &UiRuntime) -> Vec<String> {
    let mut v: Vec<(u8, String)> = rt
        .telas()
        .into_iter()
        .filter_map(|id| {
            let t = rt.tela(&id)?;
            match t.tipo {
                TipoTela::Hud => Some((0, id)),
                TipoTela::Sobreposicao if !t.pausa_jogo => Some((1, id)),
                _ => None,
            }
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, id)| id).collect()
}

/// Eixo da tela para o eixo do mundo, com a câmera girada `rot`.
fn relativo_a_camera(rot: glam::Quat, eixo: Vec2) -> Vec2 {
    let f = rot * Vec3::NEG_Z;
    let frente = Vec2::new(f.x, f.z).normalize_or_zero();
    if frente == Vec2::ZERO {
        return eixo;
    }
    let direita = Vec2::new(-frente.y, frente.x);
    let m = direita * eixo.x + frente * eixo.y;
    Vec2::new(m.x, -m.y)
}

impl Partida {
    /// Estado do jogo, do último quadro publicado.
    pub fn ler(&mut self, h: &EngineHandle, regras: &GameRules) {
        self.estado = EstadoJogo::ler(&h.quadro().atual, regras);
    }

    /// O mundo foi refeito.
    fn reiniciar(&mut self) {
        self.som.reiniciar();
        self.eventos.drain();
        self.enviados.clear();
        self.mira = None;
        self.mira_enviada = None;
        self.estado_input.reset();
        self.ocultas.clear();
        self.vitrines = Vitrines::default();
        self.vitrines_em = None;
        self.loja = None;
        self.fala = None;
        self.pausada_pela_ui = false;
        self.empilhar(self.do_jogo.clone());
    }

    fn empilhar(&mut self, ids: Vec<String>) {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        if let Err(e) = self.ui.substituir_pilha(&ids) {
            tracing::warn!("telas do jogo: {e}");
        }
    }

    fn abrir_uma_de(&mut self, ids: &[&str]) -> bool {
        let achada = ids.iter().find(|i| self.ui.tela(i).is_some());
        match achada {
            Some(i) if !self.ui.pilha().iter().any(|x| x == i) => match self.ui.abrir(i) {
                Ok(()) => {
                    self.som.interface("confirmar");
                    true
                }
                Err(e) => {
                    tracing::warn!("tela '{i}': {e}");
                    false
                }
            },
            _ => false,
        }
    }

    /// As telas do jogo ficam no fundo da pilha, menos as escondidas por `ui.hide`.
    fn garantir_telas(&mut self) {
        let base: Vec<String> = self
            .do_jogo
            .iter()
            .filter(|t| !self.ocultas.contains(*t))
            .cloned()
            .collect();
        let pilha = self.ui.pilha();
        if pilha.starts_with(&base) {
            return;
        }
        let acima = pilha.into_iter().filter(|t| !self.do_jogo.contains(t));
        let nova = base.iter().cloned().chain(acima).collect();
        self.empilhar(nova);
    }

    /// Tela com foco no topo: `None`, a do jogo (diálogo) ou um menu.
    fn topo(&self, tamanho: (u32, u32), q: QualityPreset) -> Topo {
        let lay = self.ui.layout(tamanho, &self.dados(tamanho, q));
        lay.telas
            .iter()
            .rev()
            .find(|t| match t.tipo {
                TipoTela::Menu | TipoTela::Modal => true,
                TipoTela::Sobreposicao => !t.focaveis.is_empty(),
                TipoTela::Hud => false,
            })
            .map_or(Topo::Mundo, |t| {
                if self.do_jogo.contains(&t.id) {
                    Topo::Dialogo
                } else {
                    Topo::Menu
                }
            })
    }

    fn dados(&self, tamanho: (u32, u32), qualidade: QualityPreset) -> DadosUi<'_> {
        DadosUi {
            jogo: &self.estado,
            mapa: &self.mapa,
            extras: &self.extras,
            vitrines: &self.vitrines,
            som: &self.som,
            qualidade,
            tamanho,
        }
    }

    fn numero(&self, nome: &str, padrao: f32) -> f32 {
        self.extras
            .get(nome)
            .and_then(Value::as_f32)
            .filter(|v| v.is_finite())
            .unwrap_or(padrao)
    }

    /// Giro da câmera, graus: o mouse vale por quadro; alavanca e teclas, por segundo.
    fn olhar(&self, q: &Quadro, dt: f32) -> Vec2 {
        let Some(def) = self.mapa.action("olhar") else {
            return Vec2::ZERO;
        };
        let mapa = ActionMap::from_actions("", vec![def]);
        let avaliar = |raw: &game::RawInput| {
            InputState::new()
                .update(&mapa, raw, "*")
                .first()
                .map_or(Vec2::ZERO, |v| v.eixo)
        };
        let so_mouse = game::RawInput {
            mouse_delta: q.raw.mouse_delta,
            ..Default::default()
        };
        let sem_mouse = game::RawInput {
            mouse_delta: Vec2::ZERO,
            ..q.raw.clone()
        };
        let sens = self.numero("sensibilidade", 1.0).clamp(0.05, 10.0);
        let mut g = (avaliar(&so_mouse) * 2.0 + avaliar(&sem_mouse) * 150.0 * dt) * sens;
        if self.extras.get("inverter_y").is_some_and(Value::truthy) {
            g.y = -g.y;
        }
        g
    }

    /// Para onde o jogador olha: a câmera que o segue ou, em primeira pessoa, a soma do giro (a
    /// câmera segue a cabeça, que chega um pouco depois). `None` = a câmera não é a dele.
    fn atualizar_mira(&mut self, giro: Vec2, vale: bool, frente: Vec3) {
        let da_camera = || mira::angulos(frente);
        self.mira = match &self.estado.camera {
            _ if !vale || self.estado.dim_2d => None,
            Some(CameraMode::Head { .. }) => {
                let (yaw, pitch) = self.mira.unwrap_or_else(da_camera);
                Some((
                    mira::volta(yaw + giro.x),
                    (pitch - giro.y).clamp(-89.0, 89.0),
                ))
            }
            Some(CameraMode::ThirdPerson { .. } | CameraMode::Orbit { .. }) => Some(da_camera()),
            _ => None,
        };
        if self.mira.is_none() {
            self.mira_enviada = None;
        }
    }

    /// Ações do contexto `jogo` que mudaram, para a fila da engine. `frente` = para onde a câmera
    /// olha.
    fn acoes(
        &mut self,
        valores: &[ValorAcao],
        bloqueia: bool,
        giro: Vec2,
        pose: &CameraPose,
        frente: Vec3,
        q: &QuadroMundo,
    ) -> Vec<InputEvent> {
        let Some(j) = self.estado.jogador.clone() else {
            return Vec::new();
        };
        self.atualizar_mira(giro, !bloqueia, frente);
        let acao = |acao: &str, valor, eixo, params| InputEvent::Acao {
            entidade: j.clone(),
            acao: acao.to_string(),
            valor,
            eixo,
            params,
        };
        let mut fora = Vec::new();
        if let Some(m) = self.mira
            && mira::mudou(self.mira_enviada, m)
        {
            self.mira_enviada = Some(m);
            let params = ValueMap::from([
                ("yaw".to_string(), Value::Float(m.0.into())),
                ("pitch".to_string(), Value::Float(m.1.into())),
            ]);
            fora.push(acao("olhar", 1.0, giro, params));
        }
        let gira = !self.estado.dim_2d
            && !self.estado.com_corpo
            && matches!(
                self.estado.camera,
                Some(
                    CameraMode::ThirdPerson { .. }
                        | CameraMode::Orbit { .. }
                        | CameraMode::FixedLookAt { .. }
                        | CameraMode::Free { .. }
                )
            );
        let (mut andar, mut freio) = (Vec2::ZERO, 0.0);
        for v in valores {
            if self
                .mapa
                .action(&v.acao)
                .is_none_or(|a| a.contexto != "jogo")
            {
                continue;
            }
            let (mut valor, mut eixo) = if bloqueia {
                (0.0, Vec2::ZERO)
            } else {
                (valor_da_acao(&v.acao, v.valor), v.eixo)
            };
            if v.acao == "interagir" && self.estado.dialogo.is_some() {
                valor = 0.0;
            }
            let mut params = ValueMap::new();
            match (v.acao.as_str(), self.mira) {
                // foi à parte, com a direção da câmera
                ("olhar", Some(_)) => continue,
                ("andar", _) => {
                    andar = eixo;
                    if gira && eixo != Vec2::ZERO {
                        eixo = relativo_a_camera(pose.rotation, eixo);
                    }
                }
                ("pular", _) => freio = valor,
                ("interagir", _) if valor >= 0.5 => {
                    if let AoInteragir::Acao(p) = ao_interagir(None, self.estado.interacao.as_ref())
                    {
                        params = p;
                    }
                }
                ("atacar", Some((yaw, pitch))) => {
                    let dir = mira::direcao(yaw, pitch);
                    // adiantada até o jogador, para não acertar o que está entre ele e a câmera
                    let ate = q
                        .posicao(&j)
                        .map_or(0.0, |p| (p - pose.position).dot(dir).max(0.0));
                    params.insert("direcao".into(), Value::Vec3(dir));
                    params.insert("origem".into(), Value::Vec3(pose.position + dir * ate));
                }
                _ => {}
            }
            if self.mudou(&v.acao, valor, eixo) {
                fora.push(acao(&v.acao, valor, eixo, params));
            }
        }
        // sem ações próprias no projeto, `andar` e `pular` guiam o veículo
        let veiculo = q
            .entidades
            .get(&j)
            .and_then(|e| e.modelo.as_ref())
            .is_some_and(|m| m.veiculo.is_some());
        if veiculo {
            for (nome, valor) in [
                ("acelerar", andar.y),
                ("virar", andar.x),
                ("freio_mao", freio),
            ] {
                if self.mapa.action(nome).is_none() && self.mudou(nome, valor, Vec2::ZERO) {
                    fora.push(acao(nome, valor, Vec2::ZERO, ValueMap::new()));
                }
            }
        }
        fora
    }

    /// O valor é diferente do último mandado; se for, guarda.
    fn mudou(&mut self, acao: &str, valor: f32, eixo: Vec2) -> bool {
        let antes = self.enviados.get(acao).copied().unwrap_or_default();
        let sim = (antes.0 - valor).abs() > 1e-4 || (antes.1 - eixo).length() > 1e-4;
        if sim {
            self.enviados.insert(acao.to_string(), (valor, eixo));
        }
        sim
    }
}

/// O que está no topo da pilha de telas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Topo {
    /// Só o HUD: a entrada é do jogo.
    Mundo,
    /// Caixa de diálogo.
    Dialogo,
    /// Menu do jogo.
    Menu,
}

impl EditorApp {
    /// Começa a tocar. Com o jogo completo ligado, sobe interface, som e entrada.
    pub(crate) fn tocar(&mut self) -> Result<(), String> {
        let s = self.sessao.as_ref().ok_or("nenhum projeto aberto")?;
        let h = s.handle.clone();
        if self.jogar.completo && self.jogar.partida.is_none() {
            let raiz = s.projeto.clone();
            let canal = s.fisica.clone();
            let mut rt = UiRuntime::new();
            let pasta = raiz.join("ui");
            if pasta.is_dir() {
                if let Err(e) = rt.carregar_pasta(&pasta) {
                    self.avisar_erro(format!("interface do jogo: {e}"));
                }
                for d in rt.diagnosticos().into_iter().filter(|d| d.is_error()) {
                    self.avisar_erro(format!("interface do jogo: {d}"));
                }
            }
            completar_telas(&mut rt);
            let mut mapa = ActionMap::load_project(&raiz).unwrap_or_else(|e| {
                self.avisar_erro(format!("controles do projeto: {e}; usando os padrão"));
                ActionMap::padrao()
            });
            if let Some(p) = ActionMap::player_path(&mapa.projeto)
                && p.is_file()
                && let Err(e) = mapa.load_player(Some(&p))
            {
                tracing::warn!("controles do jogador: {e}");
            }
            let cena = h.painel().cena.clone();
            if let Some(fase) = self.fase_se_menu() {
                self.avisar(format!(
                    "Esta cena é só o fundo do menu, sem protagonista. Para jogar aqui, abra a primeira fase ({fase})"
                ));
            } else if ninguem_e_o_jogador(&cena) {
                self.avisar(
                    "Nenhum personagem está marcado como jogador, e o teclado não move ninguém: \
                     selecione o personagem e acrescente a etiqueta jogador no Inspetor"
                        .into(),
                );
            }
            let extras = &cena.game.acoes_extras;
            for e in mapa.set_phase_actions(extras) {
                self.avisar_erro(format!("ações da fase: {e}"));
            }
            let som = Som::novo(canal, &raiz, &cena.game);
            let eventos = h.subscribe(SubscribeOptions {
                prefixos: ["ui.", "game.", "scene.", "dialog.", "objective."]
                    .map(str::to_string)
                    .to_vec(),
                tick_a_cada: 0,
                cliente: "editor".into(),
            });
            let mut p = Partida {
                do_jogo: telas_do_jogo(&rt),
                ui: rt,
                som,
                entrada: Entrada::new(),
                mapa,
                estado_input: InputState::new(),
                enviados: BTreeMap::new(),
                mira: None,
                mira_enviada: None,
                ponte: Arc::default(),
                vitrines: Vitrines::default(),
                vitrines_em: None,
                loja: None,
                eventos,
                estado: EstadoJogo::default(),
                extras: BTreeMap::from([
                    ("legendas".into(), Value::Bool(true)),
                    ("inverter_y".into(), Value::Bool(false)),
                    ("sensibilidade".into(), Value::Float(1.0)),
                    ("tem_save".into(), Value::Bool(false)),
                    ("jogando".into(), Value::Bool(true)),
                ]),
                ocultas: BTreeSet::new(),
                fala: None,
                pausada_pela_ui: false,
                fonte_antes: self.camera.fonte.clone(),
                cursor_preso: false,
            };
            h.definir_ponte(Some(p.ponte.clone()));
            p.ler(&h, &cena.game);
            let tem_camera = p.estado.camera.is_some();
            p.empilhar(p.do_jogo.clone());
            let musica = p.estado.musica.clone();
            p.som.musica(&musica);
            self.jogar.partida = Some(p);
            self.jogar.pedir_foco = true;
            if tem_camera {
                let d = self.camera.duracao_transicao;
                self.camera.trocar_fonte(FonteVista::Ativa, d);
            }
        }
        h.with_mut(|e| e.play());
        Ok(())
    }

    /// Fecha a interface e o som do jogo e devolve a câmera do editor. Não mexe no mundo.
    pub(crate) fn encerrar_partida(&mut self) {
        if let Some(p) = self.jogar.partida.take() {
            if let Some(s) = &self.sessao {
                s.handle.definir_ponte(None);
                s.handle.definir_audio(None);
            }
            self.camera.trocar_fonte(p.fonte_antes.clone(), 0.0);
            self.vp.soltar_cursor = p.cursor_preso;
        }
    }

    /// Para o jogo: o mundo volta ao estado da cena.
    pub(crate) fn parar_jogo(&mut self) -> Result<(), String> {
        let h = self
            .sessao
            .as_ref()
            .ok_or("nenhum projeto aberto")?
            .handle
            .clone();
        h.with_mut(|e| {
            e.pause();
            e.load_scene("").map(|_| ())
        })
        .map_err(|e| e.to_string())?;
        self.encerrar_partida();
        self.depois_de_trocar_mundo();
        self.avisar("parado: o mundo voltou ao estado da cena".into());
        Ok(())
    }

    /// O mundo da partida foi refeito (reiniciar).
    pub(crate) fn partida_reiniciada(&mut self) {
        if let Some(p) = &mut self.jogar.partida {
            p.reiniciar();
        }
    }

    /// O viewport está com o teclado e o mouse do jogo.
    pub(crate) fn jogo_com_foco(&self, ctx: &egui::Context) -> bool {
        self.jogar.partida.is_some() && ctx.memory(|m| m.has_focus(id_viewport()))
    }

    /// Entrada, telas e eventos do jogo neste quadro. Devolve o giro para a câmera do jogo.
    pub(crate) fn quadro_do_jogo(
        &mut self,
        ctx: &egui::Context,
        rect: egui::Rect,
        tamanho: (u32, u32),
    ) -> EntradaCamera {
        let mut cam = EntradaCamera {
            do_jogo: true,
            ..Default::default()
        };
        if std::mem::take(&mut self.jogar.pedir_foco) {
            ctx.memory_mut(|m| m.request_focus(id_viewport()));
        }
        let Some(mut p) = self.jogar.partida.take() else {
            return cam;
        };
        let mut foco = ctx.memory(|m| m.has_focus(id_viewport()));
        if foco {
            // Tab, setas e Esc são do jogo, não da navegação do editor
            ctx.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id_viewport(),
                    egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    },
                );
            });
            if ctx.input(|i| i.modifiers.shift && i.key_pressed(egui::Key::Escape)) {
                ctx.memory_mut(|m| m.surrender_focus(id_viewport()));
                foco = false;
            }
        }
        let qualidade = self.modelo.r::<EstadoVisual>().qualidade;
        let q = if foco {
            p.entrada.ler(ctx, rect)
        } else {
            Quadro::default()
        };
        let valores = p.estado_input.update(&p.mapa, &q.raw, "*");
        let antes = p.topo(tamanho, qualidade);
        if foco {
            let padrao = ui::egui_backend::entrada(ctx, rect);
            let mut entrada =
                p.entrada
                    .para_ui(&q, &valores, |a| p.mapa.action(a).is_some(), &padrao);
            if antes == Topo::Dialogo {
                // na caixa de diálogo, voltar é a pausa do jogo
                entrada.voltar = false;
            }
            let cmds = {
                // a pilha muda enquanto os dados são lidos: tira a interface por um instante
                let mut rt = std::mem::take(&mut p.ui);
                let c = rt.update(&entrada, self.dt, tamanho, &p.dados(tamanho, qualidade));
                p.ui = rt;
                c
            };
            for c in cmds {
                self.comando_da_ui(&mut p, c);
            }
        }
        let topo = p.topo(tamanho, qualidade);
        if topo != Topo::Mundo
            && p.vitrines_em
                .is_none_or(|t| t.elapsed() > Duration::from_millis(250))
            && let (Some(s), Some(j)) = (&self.sessao, &p.estado.jogador)
            && let Some(v) = crate::leitura::tentar(&s.handle, |e| {
                Vitrines::ler(e.world(), j, p.loja.as_deref())
            })
        {
            p.vitrines = v;
            p.vitrines_em = Some(Instant::now());
        }
        let livre = foco && antes == Topo::Mundo && topo == Topo::Mundo;
        if livre {
            cam.olhar = p.olhar(&q, self.dt);
        }
        let pose = self.vp.pose.unwrap_or_default();
        if let Some(s) = &self.sessao {
            let par = s.handle.quadro();
            // na terceira pessoa, vale o giro da câmera, não a pose ainda em transição
            let frente = Some(&self.camera)
                .filter(|c| c.fonte == FonteVista::Ativa)
                .and_then(|c| c.olhar_da_orbita(par.atual.cameras.ativa.as_deref()?))
                .unwrap_or_else(|| pose.forward());
            for e in p.acoes(&valores, !livre, cam.olhar, &pose, frente, &par.atual) {
                s.handle.queue_input(e);
            }
        }
        p.ponte.atualizar(&p, &q, &valores, self.quadros);
        if foco && antes != Topo::Menu && topo != Topo::Menu {
            for v in valores.iter().filter(|v| v.pressionou) {
                match v.acao.as_str() {
                    "pausa" => {
                        p.abrir_uma_de(&["pausa", "pause"]);
                    }
                    "inventario" => {
                        p.abrir_uma_de(&["inventario", "inventory"]);
                    }
                    // a ação já foi para a simulação com o alvo da tela; no diálogo, a tecla passa a fala
                    "interagir" => {
                        if let (Some(d), Some(s)) = (&p.estado.dialogo, &self.sessao)
                            && let AoInteragir::Comando(c) = ao_interagir(Some(d), None)
                        {
                            s.handle.queue_input(c);
                        }
                    }
                    _ => {}
                }
            }
        }
        for ev in p.eventos.drain() {
            self.evento_do_jogo(&mut p, &ev);
        }
        p.garantir_telas();
        self.pausa_da_ui(&mut p);
        self.prender_cursor(ctx, &mut p, rect, livre);
        self.jogar.partida = Some(p);
        cam
    }

    /// Prende o mouse no viewport enquanto ele gira a câmera do jogo.
    fn prender_cursor(&self, ctx: &egui::Context, p: &mut Partida, rect: egui::Rect, sim: bool) {
        // roteiros não mexem no mouse de verdade
        let sim = sim && self.roteiro.is_none() && ctx.input(|i| i.focused);
        if sim != p.cursor_preso {
            p.cursor_preso = sim;
            prender(ctx, sim);
        }
        let fora = ctx
            .input(|i| i.pointer.latest_pos())
            .is_some_and(|x| !rect.shrink(8.0).contains(x));
        if sim && fora {
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorPosition(rect.center()));
        }
    }

    fn pausa_da_ui(&mut self, p: &mut Partida) {
        let deve = p.ui.pausa_jogo();
        let Some(s) = &self.sessao else {
            return;
        };
        if deve != p.pausada_pela_ui {
            p.pausada_pela_ui = deve;
            s.handle.with_mut(|e| {
                if deve {
                    e.pause();
                } else {
                    e.play();
                }
            });
        }
        let tocando = self.dados.as_ref().is_some_and(|d| d.tocando);
        let tempo = p.estado.tempo_s;
        p.som.pausar(deve || !tocando, tempo);
    }

    /// Primeira fase do jogo, se a cena aberta é só o fundo do menu.
    pub(crate) fn fase_se_menu(&self) -> Option<String> {
        let m = self.sessao.as_ref()?.menu.as_ref()?;
        (self.dados.as_ref()?.cena_caminho.replace('\\', "/") == m.cena).then(|| m.fase.clone())
    }

    /// Faixa sobre o viewport que diz que a cena é a do menu.
    pub(crate) fn faixa_do_menu(&mut self, ui: &mut egui::Ui) {
        self.jogar.botao_da_fase = None;
        let Some(fase) = self.fase_se_menu() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                egui::Color32::from_rgb(240, 190, 90),
                "Esta cena é só o fundo do menu do jogo: não tem protagonista.",
            );
            let botao = ui.button("Abrir a primeira fase").on_hover_text(&fase);
            self.jogar.botao_da_fase = Some(botao.rect);
            if botao.clicked() {
                self.fila.push(Comando::AbrirCena(fase));
            }
        });
    }

    fn so_na_janela(&mut self, o_que: &str) {
        self.avisar(format!(
            "{o_que} só funciona na janela do jogo (botão \"Jogar em janela\")"
        ));
    }

    fn comando_da_ui(&mut self, p: &mut Partida, c: UiCommand) {
        let Some(h) = self.sessao.as_ref().map(|s| s.handle.clone()) else {
            return;
        };
        let jogador = p.estado.jogador.clone().unwrap_or_default();
        let mut som = "confirmar";
        let r = match c {
            UiCommand::Jogo(c) => return self.pedido_ao_jogo(p, c),
            UiCommand::AbrirTela(_) | UiCommand::Continuar => Ok(()),
            UiCommand::FecharTela | UiCommand::Voltar | UiCommand::CancelarRemapeamento => {
                som = "cancelar";
                Ok(())
            }
            UiCommand::IniciarJogo(_) => {
                self.fila.push(Comando::Reiniciar);
                Ok(())
            }
            UiCommand::Sair => {
                self.fila.push(Comando::PararJogo);
                Ok(())
            }
            UiCommand::DefinirVariavel { nome, valor } => {
                som = "clique";
                if p.estado.vars.contains_key(&nome) {
                    h.with_mut(|e| e.set_var(&nome, Some(valor)))
                } else {
                    p.extras.insert(nome, valor);
                    Ok(())
                }
            }
            UiCommand::EmitirEvento { tipo, dados } => {
                if self.evento_de_fluxo(p, &tipo) {
                    Ok(())
                } else {
                    let mapa = match dados {
                        Value::Map(m) => m,
                        outro => ValueMap::from([("valor".to_string(), outro)]),
                    };
                    h.with_mut(|e| e.fire_event(&tipo, &jogador, "interface", mapa))
                }
            }
            UiCommand::Remapear { .. } => {
                self.so_na_janela("trocar os controles");
                Ok(())
            }
            UiCommand::DefinirVolume { canal, valor } => {
                som = "clique";
                p.som.definir_volume(dados::canal(canal), valor);
                Ok(())
            }
            UiCommand::DefinirQualidade(q) => {
                som = "clique";
                if let Some(q) = QualityPreset::por_nome(&q) {
                    self.modelo.m::<EstadoVisual>().qualidade = q;
                }
                Ok(())
            }
            UiCommand::EscolherOpcaoDialogo(i) => {
                let opcao = p
                    .estado
                    .dialogo
                    .as_ref()
                    .and_then(|d| d.opcoes.get(i))
                    .map(|o| o.indice);
                h.with_mut(|e| match opcao {
                    Some(x) => e.choose(x),
                    None => e.advance_dialog(),
                })
            }
            UiCommand::UsarItem(item) => {
                let d = ValueMap::from([
                    ("item".to_string(), Value::Text(item.clone())),
                    ("entidade".to_string(), Value::Text(jogador.clone())),
                ]);
                h.with_mut(|e| e.fire_event("usar_item", &jogador, &item, d))
            }
        };
        match r {
            Ok(()) => p.som.interface(som),
            Err(e) => self.avisar_erro(format!("interface do jogo: {e}")),
        }
    }

    /// Pedidos das telas às regras do jogo. Opções, fases e saves seguem pelo comando equivalente.
    fn pedido_ao_jogo(&mut self, p: &mut Partida, c: ComandoJogo) {
        use game::comandos;
        let (Some(j), Some(s)) = (p.estado.jogador.clone(), &self.sessao) else {
            return self.comando_da_ui(p, c.equivalente());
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
                let f = self.vp.pose.unwrap_or_default().forward();
                comandos::construir(&j, c, None, (-f.x).atan2(-f.z).to_degrees())
            }
            ComandoJogo::EmpunharArma(a) => comandos::equipar(&j, a),
            _ => return self.comando_da_ui(p, c.equivalente()),
        };
        p.vitrines_em = None;
        match s.handle.with_mut(|e| e.game_input(entrada)) {
            Ok(_) => p.som.interface("confirmar"),
            Err(e) => {
                p.som.interface("erro");
                self.avisar_erro(format!("jogo: {e}"));
            }
        }
    }

    /// Eventos de interface que comandam o fluxo do jogo, não o mundo.
    fn evento_de_fluxo(&mut self, p: &mut Partida, tipo: &str) -> bool {
        match game::input::normalizar(tipo).as_str() {
            "ir_menu_principal" | "menu_principal" | "voltar_ao_menu" => {
                self.so_na_janela("o menu principal");
            }
            "proxima_fase" => self.so_na_janela("passar de fase"),
            "carregar_save" | "carregar_jogo" | "continuar_jogo" | "salvar_jogo" | "salvar" => {
                self.so_na_janela("salvar e carregar");
            }
            "restaurar_controles" => self.so_na_janela("trocar os controles"),
            "recarregar_checkpoint" | "tentar_de_novo" | "voltar_checkpoint"
                if p.estado.checkpoint =>
            {
                let r = self
                    .sessao
                    .as_ref()
                    .map(|s| s.handle.with_mut(|e| e.respawn()));
                match r {
                    Some(Ok(_)) => {
                        p.som.parar_falas();
                        p.empilhar(p.do_jogo.clone());
                    }
                    Some(Err(e)) => self.avisar_erro(format!("checkpoint: {e}")),
                    None => {}
                }
            }
            "reiniciar_fase" | "recarregar_checkpoint" | "tentar_de_novo" | "voltar_checkpoint" => {
                self.fila.push(Comando::Reiniciar);
            }
            "sair" | "sair_do_jogo" => self.fila.push(Comando::PararJogo),
            _ => return false,
        }
        true
    }

    fn evento_do_jogo(&mut self, p: &mut Partida, ev: &EngineEvent) {
        let texto = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match ev.tipo.as_str() {
            "ui.show" => {
                let t = texto("tela");
                p.ocultas.remove(&t);
                if let Some(l) = ev.get("loja").and_then(Value::as_str) {
                    p.loja = Some(l.to_string());
                    p.vitrines_em = None;
                }
                if let Err(e) = p.ui.abrir(&t) {
                    self.avisar_erro(format!("tela '{t}': {e}"));
                }
            }
            "ui.hide" => {
                let t = texto("tela");
                let nova = p.ui.pilha().into_iter().filter(|x| *x != t).collect();
                p.empilhar(nova);
                p.ocultas.insert(t);
            }
            "game.won" | "game.lost" => {
                let t = texto("tela");
                let ids: &[&str] = if ev.tipo == "game.won" {
                    &["vitoria", "victory"]
                } else {
                    &["derrota", "defeat", "game_over"]
                };
                if t.is_empty() || !p.abrir_uma_de(&[t.as_str()]) {
                    p.abrir_uma_de(ids);
                }
            }
            "scene.load" => self.so_na_janela(&format!("ir para a cena '{}'", texto("cena"))),
            "dialog.line" => {
                let fala = Some(texto("text"))
                    .filter(|t| !t.is_empty())
                    .unwrap_or_else(|| texto("texto"));
                let duracao = ev
                    .get("duration_s")
                    .and_then(Value::as_f64)
                    .filter(|d| *d > 0.0)
                    .unwrap_or(2.0 + fala.chars().count() as f64 * 0.06);
                let quem = self
                    .dados
                    .as_ref()
                    .and_then(|d| d.vivas.get(&ev.origem).cloned());
                p.fala = Some(Fala {
                    nome: quem
                        .map(|q| q.nome)
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| ev.origem.clone()),
                    texto: fala,
                    ate: ev.tempo_s + duracao,
                });
            }
            "dialog.end" => {
                p.fala = None;
            }
            "objective.done" => self.avisar(format!("objetivo concluído: {}", texto("titulo"))),
            _ => {}
        }
    }

    /// Interface do jogo por cima do mundo, legenda e som na câmera.
    pub(crate) fn desenhar_jogo(
        &mut self,
        painter: &egui::Painter,
        ctx: &egui::Context,
        rect: egui::Rect,
        tamanho: (u32, u32),
    ) {
        let foco = self.jogo_com_foco(ctx);
        let qualidade = self.modelo.r::<EstadoVisual>().qualidade;
        let ppp = ctx.pixels_per_point();
        let Some(p) = &mut self.jogar.partida else {
            return;
        };
        let lista = p.ui.desenhar(tamanho, &p.dados(tamanho, qualidade));
        ui::egui_backend::pintar(&lista, painter, rect.min, ppp, p.ui.pasta());
        let tempo = p.estado.tempo_s;
        let legendas = p.extras.get("legendas").is_none_or(Value::truthy);
        if let Some(f) = p.fala.as_ref().filter(|f| legendas && tempo <= f.ate)
            && p.estado.dialogo.is_none()
        {
            let g = painter.layout(
                format!("{}: {}", f.nome, f.texto),
                egui::FontId::proportional(18.0),
                egui::Color32::WHITE,
                rect.width() * 0.7,
            );
            let pos = egui::pos2(
                rect.center().x - g.size().x / 2.0,
                rect.max.y - g.size().y - 60.0,
            );
            painter.rect_filled(
                egui::Rect::from_min_size(pos, g.size()).expand(8.0),
                4.0,
                egui::Color32::from_black_alpha(180),
            );
            painter.galley(pos, g, egui::Color32::WHITE);
        }
        painter.text(
            rect.right_bottom() - egui::vec2(8.0, 6.0),
            egui::Align2::RIGHT_BOTTOM,
            if foco {
                "Shift+Esc solta o teclado e o mouse"
            } else {
                "clique no viewport para jogar"
            },
            egui::FontId::proportional(11.0),
            egui::Color32::from_white_alpha(150),
        );
        if let (Some(pose), Some(q)) = (self.vp.pose, &self.vp.mostrado) {
            p.som
                .quadro(q, audio::Listener::new(pose.position, pose.rotation));
        }
        if let Some(s) = &self.sessao
            && let Some(e) = p.som.escuta_mudou()
        {
            s.handle.definir_audio(e);
        }
    }
}

/// Prende e esconde o cursor, ou solta.
pub fn prender(ctx: &egui::Context, sim: bool) {
    ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if sim {
        egui::CursorGrab::Confined
    } else {
        egui::CursorGrab::None
    }));
    ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!sim));
}

/// A cena tem personagens, mas nenhum é comandado pelo teclado.
fn ninguem_e_o_jogador(cena: &world::Scene<game::GameRules>) -> bool {
    let personagem = |k: &world::EntityKind| match k {
        world::EntityKind::Modelo(m) => m.personagem.is_some(),
        world::EntityKind::Sprite(s) => s.personagem.is_some(),
        _ => false,
    };
    cena.game.jogador.is_none()
        && cena.entidades.iter().any(|e| personagem(&e.kind))
        && !cena
            .entidades
            .iter()
            .any(|e| e.tags.iter().any(|t| t == "jogador"))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn telas_padrao_carregam_e_o_hud_fica_no_fundo() {
        let mut rt = UiRuntime::new();
        completar_telas(&mut rt);
        for (id, _) in TELAS_PADRAO {
            assert!(rt.tela(id).is_some(), "falta a tela '{id}'");
        }
        assert_eq!(telas_do_jogo(&rt).first().map(String::as_str), Some("hud"));
    }

    #[test]
    fn andar_segue_a_camera() {
        // câmera olhando para -Z: frente continua frente
        let e = relativo_a_camera(glam::Quat::IDENTITY, Vec2::Y);
        assert!((e - Vec2::Y).length() < 1e-5, "{e}");
        // câmera virada 90° para a esquerda (-X): frente vira -X
        let e = relativo_a_camera(
            glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec2::Y,
        );
        assert!((e - Vec2::NEG_X).length() < 1e-5, "{e}");
    }
}
