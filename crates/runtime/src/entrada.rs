//! Entrada do quadro: teclado e mouse (pelo egui/winit), controle (gilrs) e o roteiro de
//! automação viram um único [`RawInput`] por nome (o do `game::input`). Dele saem as ações
//! nomeadas do jogo e a navegação da interface ([`UiInput`]), de modo que teclado, mouse e
//! controle sirvam para as mesmas ações e o remapeamento valha em todo lugar.

use crate::atendimento::EntradaQuadro;
use crate::roteiro::TocadorRoteiro;
use game::input::{Binding, DirecaoEixo, normalizar};
use game::{ActionDef, ActionMap, RawInput, TipoAcao, ValorAcao};
use glam::Vec2;
use runtime::apertos::Apertos;
use std::collections::{BTreeMap, BTreeSet};
use ui::{Dispositivo, Ponteiro, UiInput};

/// Entradas físicas que começaram neste quadro (para o remapeamento e os atalhos).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Novas {
    /// Teclas apertadas agora.
    pub teclas: Vec<String>,
    /// Teclas soltas agora.
    pub teclas_soltas: Vec<String>,
    /// Botões do mouse apertados agora.
    pub mouse: Vec<String>,
    /// Botões do controle apertados agora.
    pub botoes: Vec<String>,
    /// Eixos do controle que passaram de 0,6 agora (nome, valor).
    pub eixos: Vec<(String, f32)>,
}

impl Novas {
    /// A tecla foi apertada neste quadro.
    pub fn tecla(&self, t: &str) -> bool {
        let n = normalizar(t);
        self.teclas.contains(&n)
    }

    /// O botão do controle foi apertado neste quadro.
    pub fn botao(&self, b: &str) -> bool {
        let n = normalizar(b);
        self.botoes.contains(&n)
    }
}

/// Entrada de um quadro.
#[derive(Clone, Debug, Default)]
pub struct QuadroEntrada {
    /// Estado bruto por nome.
    pub raw: RawInput,
    /// O que começou neste quadro.
    pub novas: Novas,
    /// Ponteiro (só quando o mouse se mexeu ou clicou neste quadro), em pixels da janela.
    pub ponteiro: Option<Ponteiro>,
    /// Dispositivo usado por último.
    pub dispositivo: Dispositivo,
    /// Shift apertado (Shift+Tab).
    pub shift: bool,
    /// Prints pedidos pelo roteiro.
    pub prints: Vec<String>,
}

/// Leitor de entrada (guarda o estado do quadro anterior e o controle conectado).
pub struct Entrada {
    gilrs: Option<gilrs::Gilrs>,
    controle: Option<gilrs::GamepadId>,
    anterior: RawInput,
    dispositivo: Dispositivo,
    ignorar_ponteiro_real: bool,
    janela_focada: bool,
    /// Botões do mouse que estavam apertados quando a janela perdeu o foco.
    mouse_perdidos: BTreeSet<String>,
    /// Quadros desde que a janela ganhou o foco. O clique que traz o foco chega com ele e é só para isso.
    quadros_com_foco: u32,
    /// O mesmo para teclas: a repetição automática de uma tecla presa não é aperto novo, só soltar conta.
    teclas_perdidas: BTreeSet<String>,
    /// O mesmo para botões e gatilhos do controle.
    controle_perdidos: BTreeSet<String>,
    teclas: Apertos,
    mouse: Apertos,
    botoes: Apertos,
}

impl std::fmt::Debug for Entrada {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Entrada")
            .field("gilrs", &self.gilrs.is_some())
            .field("controle", &self.controle)
            .field("dispositivo", &self.dispositivo)
            .finish()
    }
}

/// Botões do controle e os nomes deles nas ações.
pub const BOTOES: [(gilrs::Button, &str); 19] = [
    (gilrs::Button::South, "sul"),
    (gilrs::Button::East, "leste"),
    (gilrs::Button::West, "oeste"),
    (gilrs::Button::North, "norte"),
    (gilrs::Button::LeftTrigger, "lb"),
    (gilrs::Button::RightTrigger, "rb"),
    (gilrs::Button::LeftTrigger2, "lt"),
    (gilrs::Button::RightTrigger2, "rt"),
    (gilrs::Button::Select, "select"),
    (gilrs::Button::Start, "start"),
    (gilrs::Button::Mode, "guia"),
    (gilrs::Button::LeftThumb, "l3"),
    (gilrs::Button::RightThumb, "r3"),
    (gilrs::Button::DPadUp, "dpad_cima"),
    (gilrs::Button::DPadDown, "dpad_baixo"),
    (gilrs::Button::DPadLeft, "dpad_esquerda"),
    (gilrs::Button::DPadRight, "dpad_direita"),
    (gilrs::Button::C, "c"),
    (gilrs::Button::Z, "z"),
];

const EIXOS: [(gilrs::Axis, &str); 4] = [
    (gilrs::Axis::LeftStickX, "lx"),
    (gilrs::Axis::LeftStickY, "ly"),
    (gilrs::Axis::RightStickX, "rx"),
    (gilrs::Axis::RightStickY, "ry"),
];

fn nome_botao_mouse(b: egui::PointerButton) -> &'static str {
    match b {
        egui::PointerButton::Primary => "esquerdo",
        egui::PointerButton::Secondary => "direito",
        egui::PointerButton::Middle => "meio",
        egui::PointerButton::Extra1 => "x1",
        egui::PointerButton::Extra2 => "x2",
    }
}

impl Entrada {
    /// Leitor novo. Sem controle (gilrs falhou), segue só com teclado e mouse.
    pub fn new(automatico: bool) -> Self {
        let gilrs = match gilrs::Gilrs::new() {
            Ok(g) => {
                for (_, gp) in g.gamepads() {
                    tracing::info!("controle conectado: {}", gp.name());
                }
                Some(g)
            }
            Err(e) => {
                tracing::warn!(
                    "controles indisponíveis (gilrs): {e}; seguindo com teclado e mouse"
                );
                None
            }
        };
        Self {
            gilrs,
            controle: None,
            anterior: RawInput::new(),
            dispositivo: Dispositivo::Teclado,
            ignorar_ponteiro_real: automatico,
            janela_focada: true,
            mouse_perdidos: BTreeSet::new(),
            quadros_com_foco: u32::MAX,
            teclas_perdidas: BTreeSet::new(),
            controle_perdidos: BTreeSet::new(),
            teclas: Apertos::default(),
            mouse: Apertos::default(),
            botoes: Apertos::default(),
        }
    }

    /// Há botão do controle apertado desde antes de a janela voltar ao foco.
    pub fn controle_perdido(&self) -> bool {
        !self.controle_perdidos.is_empty()
    }

    /// Dispositivo usado por último.
    pub fn dispositivo(&self) -> Dispositivo {
        self.dispositivo
    }

    /// A janela tem o foco do sistema.
    pub fn janela_focada(&self) -> bool {
        self.janela_focada
    }

    /// Lê o quadro: teclado e mouse do egui, controle, roteiro e canal de controle (`injetada`,
    /// com o ponteiro em fração de `tamanho`, px). Enquanto o canal aperta entradas, o ponteiro
    /// real não conta.
    pub fn ler(
        &mut self,
        ctx: &egui::Context,
        mapa: Option<&ActionMap>,
        roteiro: Option<&TocadorRoteiro>,
        quadro: u64,
        injetada: Option<&EntradaQuadro>,
        tamanho: (u32, u32),
    ) -> QuadroEntrada {
        let mut raw = RawInput::new();
        let mut q = QuadroEntrada::default();
        let mut teclado = false;
        let mut mouse = false;
        // teclado e mouse
        ctx.input(|i| {
            self.janela_focada = i.focused;
            let chegou = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
            self.quadros_com_foco = match (i.focused, i.events.iter().any(chegou)) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => self.quadros_com_foco.saturating_add(1),
            };
            if !i.focused {
                self.teclas.esquecer();
                self.mouse.esquecer();
            }
            let segurando: BTreeSet<String> =
                i.keys_down.iter().map(|k| normalizar(k.name())).collect();
            // sem foco, nem o toque inteiro dentro de um quadro vale
            let eventos: &[egui::Event] = if i.focused { &i.events } else { &[] };
            let mut mudancas: Vec<(String, bool)> = eventos
                .iter()
                .filter_map(|ev| match ev {
                    egui::Event::Key { key, pressed, .. } => {
                        Some((normalizar(key.name()), *pressed))
                    }
                    _ => None,
                })
                .collect();
            mudancas.retain(|(t, apertou)| !apertou || !self.teclas_perdidas.contains(t));
            let segurando =
                sem_perdidos(&mut self.teclas_perdidas, segurando, &mudancas, i.focused);
            raw.teclas
                .extend(self.teclas.quadro(mudancas, &segurando).iter().cloned());
            teclado |= i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }));
            let m = i.modifiers;
            if m.shift {
                raw.pressionar("shift_esq");
            }
            if m.ctrl || m.command {
                raw.pressionar("ctrl_esq");
            }
            if m.alt {
                raw.pressionar("alt_esq");
            }
            q.shift = m.shift;
            let segurando = [
                egui::PointerButton::Primary,
                egui::PointerButton::Secondary,
                egui::PointerButton::Middle,
                egui::PointerButton::Extra1,
                egui::PointerButton::Extra2,
            ]
            .into_iter()
            .filter(|b| i.pointer.button_down(*b))
            .map(|b| nome_botao_mouse(b).to_string())
            .collect::<BTreeSet<_>>();
            let mut mudancas: Vec<(String, bool)> = eventos
                .iter()
                .filter_map(|ev| match ev {
                    egui::Event::PointerButton {
                        button, pressed, ..
                    } => Some((nome_botao_mouse(*button).to_string(), *pressed)),
                    _ => None,
                })
                .collect();
            if self.quadros_com_foco <= 2 {
                let apertos = mudancas.iter().filter(|m| m.1).map(|m| m.0.clone());
                self.mouse_perdidos.extend(apertos);
                mudancas.retain(|m| !m.1);
            }
            // o "soltou" de um botão apertado antes da troca de janela não é um clique
            let sobra = self.mouse_perdidos.contains("esquerdo");
            let segurando = sem_perdidos(&mut self.mouse_perdidos, segurando, &mudancas, i.focused);
            raw.mouse_botoes
                .extend(self.mouse.quadro(mudancas, &segurando).iter().cloned());
            if !self.ignorar_ponteiro_real && injetada.is_none() && i.focused {
                let delta = i.pointer.motion().unwrap_or_else(|| i.pointer.delta());
                // RawInput: +y = para cima
                raw.mouse_delta = glam::Vec2::new(delta.x, -delta.y);
                raw.roda = i.smooth_scroll_delta.y;
                let moveu = i.pointer.is_moving() && delta.length_sq() > 0.0;
                let clicou = i.pointer.primary_released() && !sobra;
                if moveu || clicou || i.pointer.any_pressed() {
                    mouse = true;
                    // o toque na tela avisa que o ponteiro sumiu no mesmo quadro em que solta
                    if let Some(p) = i.pointer.latest_pos().or(i.pointer.interact_pos()) {
                        let ppp = i.pixels_per_point();
                        let base = i.content_rect().min;
                        q.ponteiro = Some(Ponteiro {
                            x: (p.x - base.x) * ppp,
                            y: (p.y - base.y) * ppp,
                            pressionado: segurando.contains("esquerdo"),
                            clicou,
                        });
                    }
                }
            } else {
                // automação ou janela sem foco: mouse real não entra (não tira o foco do roteiro)
                raw.mouse_botoes.clear();
            }
        });
        // controle
        let mut real = RawInput::new();
        let mut controle = self.ler_controle(&mut real);
        if !self.janela_focada {
            self.botoes.esquecer();
            controle = false;
        }
        controle_da_janela(
            &mut self.controle_perdidos,
            &mut real,
            self.janela_focada,
            mapa,
        );
        raw.controle_botoes.extend(real.controle_botoes);
        raw.controle_eixos.extend(real.controle_eixos);
        // roteiro
        let mut controle_roteiro = false;
        if let Some(r) = roteiro {
            let ef = r.aplicar(quadro, &mut raw);
            teclado |= ef.teclado;
            mouse |= ef.mouse;
            controle_roteiro = ef.controle;
            for n in &ef.notas {
                tracing::info!("roteiro (quadro {quadro}): {n}");
            }
            q.prints = ef.prints;
            if raw.teclas.contains("shift_esq") || raw.teclas.contains("shift") {
                q.shift = true;
            }
        }
        if let Some(e) = injetada {
            let d = &e.dados;
            for t in &d.teclas {
                raw.pressionar(t);
            }
            raw.mouse_botoes
                .extend(d.mouse_botoes.iter().map(|b| normalizar(b)));
            raw.controle_botoes
                .extend(d.botoes.iter().map(|b| normalizar(b)));
            for (eixo, v) in &d.eixos {
                raw.eixo(eixo, *v);
            }
            if let Some((x, y)) = d.mouse {
                raw.mouse_delta += glam::Vec2::new(x, y);
            }
            raw.roda += d.roda;
            if let Some((x, y)) = d.ponteiro {
                q.ponteiro = Some(Ponteiro {
                    x: x * tamanho.0 as f32,
                    y: y * tamanho.1 as f32,
                    pressionado: raw.mouse_botoes.contains("esquerdo"),
                    clicou: e.clicou,
                });
            }
            teclado |= !d.teclas.is_empty();
            mouse |= d.mouse.is_some() || d.ponteiro.is_some() || d.roda != 0.0;
            controle_roteiro |= !d.botoes.is_empty() || d.eixos.values().any(|v| v.abs() > 0.02);
            q.shift |= ["shift", "shift_esq", "shift_dir"]
                .iter()
                .any(|s| raw.teclas.contains(*s));
        }
        // o que começou neste quadro
        let novas = novas(&self.anterior, &raw);
        if !novas.teclas.is_empty() {
            teclado = true;
        }
        if !novas.mouse.is_empty() {
            mouse = true;
        }
        let controle = controle || controle_roteiro || !novas.botoes.is_empty();
        self.dispositivo = if controle {
            Dispositivo::Controle
        } else if teclado {
            Dispositivo::Teclado
        } else if mouse {
            Dispositivo::Ponteiro
        } else {
            self.dispositivo
        };
        self.anterior = raw.clone();
        q.raw = raw;
        q.novas = novas;
        q.dispositivo = self.dispositivo;
        q
    }

    /// Lê o controle ativo (o último com atividade). Devolve se houve atividade.
    fn ler_controle(&mut self, raw: &mut RawInput) -> bool {
        let Some(g) = &mut self.gilrs else {
            return false;
        };
        let mut atividade = false;
        let mut mudancas = Vec::new();
        while let Some(ev) = g.next_event() {
            match ev.event {
                gilrs::EventType::Connected => {
                    tracing::info!("controle conectado: {}", g.gamepad(ev.id).name());
                }
                gilrs::EventType::Disconnected => {
                    tracing::info!("controle desconectado");
                    if self.controle == Some(ev.id) {
                        self.controle = None;
                    }
                }
                gilrs::EventType::ButtonPressed(b, _) => {
                    self.controle = Some(ev.id);
                    atividade = true;
                    mudancas.push((ev.id, b, true));
                }
                gilrs::EventType::ButtonReleased(b, _) => mudancas.push((ev.id, b, false)),
                gilrs::EventType::AxisChanged(_, v, _) if v.abs() > 0.5 => {
                    self.controle = Some(ev.id);
                    atividade = true;
                }
                _ => {}
            }
        }
        let id = self
            .controle
            .or_else(|| g.gamepads().next().map(|(id, _)| id));
        let Some(id) = id else {
            return false;
        };
        let Some(gp) = g.connected_gamepad(id) else {
            return false;
        };
        let segurando = BOTOES
            .iter()
            .filter(|(b, _)| gp.is_pressed(*b))
            .map(|(_, nome)| nome.to_string())
            .collect();
        let mudancas = mudancas.into_iter().filter_map(|(de, botao, apertou)| {
            let (_, nome) = BOTOES.iter().find(|(b, _)| de == id && *b == botao)?;
            Some((nome.to_string(), apertou))
        });
        raw.controle_botoes
            .extend(self.botoes.quadro(mudancas, &segurando).iter().cloned());
        for (e, nome) in EIXOS {
            let v = gp.value(e);
            if v.abs() > 0.02 {
                raw.eixo(nome, v);
            }
        }
        for (b, nome) in [
            (gilrs::Button::LeftTrigger2, "lt"),
            (gilrs::Button::RightTrigger2, "rt"),
        ] {
            let v = gp.button_data(b).map_or(0.0, |d| d.value());
            if v > 0.02 {
                raw.eixo(nome, v);
            }
        }
        atividade
    }
}

/// Entradas que começaram entre `antes` e `agora`.
pub fn novas(antes: &RawInput, agora: &RawInput) -> Novas {
    let dif = |a: &BTreeSet<String>, b: &BTreeSet<String>| -> Vec<String> {
        a.difference(b).cloned().collect()
    };
    let eixos = agora
        .controle_eixos
        .iter()
        .filter(|(k, v)| {
            let a = antes.controle_eixos.get(*k).copied().unwrap_or(0.0);
            v.abs() > 0.6 && a.abs() <= 0.6
        })
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    Novas {
        teclas: dif(&agora.teclas, &antes.teclas),
        teclas_soltas: dif(&antes.teclas, &agora.teclas),
        mouse: dif(&agora.mouse_botoes, &antes.mouse_botoes),
        botoes: dif(&agora.controle_botoes, &antes.controle_botoes),
        eixos,
    }
}

/// Direção de um eixo 2D pelo nome da ação (`andar_frente` → `andar`, frente), para qualquer
/// ação 2D do mapa.
fn direcao_de(mapa: &ActionMap, nome: &str) -> Option<(ActionDef, DirecaoEixo)> {
    let (base, sufixo) = nome.rsplit_once('_')?;
    let d = DirecaoEixo::do_sufixo(sufixo)?;
    let a = mapa.action(base).filter(|a| a.tipo == TipoAcao::Eixo2D)?;
    Some((a, d))
}

fn vetor(d: DirecaoEixo) -> Vec2 {
    match d {
        DirecaoEixo::Frente => Vec2::Y,
        DirecaoEixo::Tras => Vec2::NEG_Y,
        DirecaoEixo::Esquerda => Vec2::NEG_X,
        DirecaoEixo::Direita => Vec2::X,
    }
}

/// Soma das direções pedidas para `base` (`olhar_direita`, `olhar_cima`...).
pub fn direcao_pedida(acoes: &BTreeMap<String, f32>, base: &str) -> Vec2 {
    acoes
        .iter()
        .filter_map(|(n, x)| {
            let (b, s) = n.rsplit_once('_')?;
            (b == base).then(|| DirecaoEixo::do_sufixo(s).map(|d| vetor(d) * *x))?
        })
        .sum::<Vec2>()
        .clamp_length_max(1.0)
}

/// A ação nomeada existe e se diz com um número só.
pub fn conferir_acao(mapa: &ActionMap, nome: &str) -> Result<(), String> {
    match mapa.action(nome) {
        Some(a) if a.tipo != TipoAcao::Eixo2D => Ok(()),
        Some(a) => {
            let partes = DirecaoEixo::TODAS.map(|d| format!("{}_{}", a.nome, d.sufixo()));
            Err(format!(
                "a ação '{nome}' tem duas direções: use {}",
                partes.join(", ")
            ))
        }
        None if direcao_de(mapa, nome).is_some() => Ok(()),
        None => Err(format!(
            "a ação '{nome}' não existe; há: {}",
            mapa.actions()
                .iter()
                .map(|a| a.nome.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

/// Soma aos valores do quadro as ações pedidas pelo nome, sem passar pelas teclas. `ativas` =
/// ações ativas no quadro anterior com esta soma (daí saem o apertar e o soltar); fica vazia
/// quando não há mais o que somar.
pub fn somar_acoes(
    mapa: &ActionMap,
    acoes: &BTreeMap<String, f32>,
    valores: &mut [ValorAcao],
    ativas: &mut Option<BTreeSet<String>>,
) {
    if acoes.is_empty() && ativas.is_none() {
        return;
    }
    let antes = ativas.take().unwrap_or_else(|| {
        // primeiro quadro com ações: antes dele valiam só as entradas reais
        valores
            .iter()
            .filter(|v| (v.ativo && !v.pressionou) || v.soltou)
            .map(|v| v.acao.clone())
            .collect()
    });
    for (nome, x) in acoes {
        let (acao, eixo) = match direcao_de(mapa, nome) {
            // uma ação do mapa com o mesmo nome vale mais que a parte de eixo
            Some((a, d)) if !valores.iter().any(|v| v.acao == *nome) => (a.nome, vetor(d) * *x),
            _ => (nome.clone(), Vec2::ZERO),
        };
        let Some(v) = valores.iter_mut().find(|v| v.acao == acao) else {
            continue;
        };
        if v.tipo == TipoAcao::Eixo2D {
            v.eixo = (v.eixo + eixo).clamp_length_max(1.0);
            v.valor = v.eixo.length();
        } else {
            v.valor = (v.valor + x).clamp(-1.0, 1.0);
        }
    }
    for v in valores.iter_mut() {
        v.ativo = v.valor.abs() > 1e-4;
        let estava = antes.contains(&v.acao);
        v.pressionou = v.ativo && !estava;
        v.soltou = !v.ativo && estava;
    }
    if !acoes.is_empty() {
        *ativas = Some(
            valores
                .iter()
                .filter(|v| v.ativo)
                .map(|v| v.acao.clone())
                .collect(),
        );
    }
}

/// Papéis da navegação da interface e as ações de menu que os disparam (as do mapa de
/// controles, remapeáveis); sem a ação no mapa, valem as teclas e botões padrão.
const PAPEIS: [(&str, &[&str], &[&str]); 6] = [
    ("navegar_cima", &["seta_cima"], &["dpad_cima"]),
    ("navegar_baixo", &["seta_baixo"], &["dpad_baixo"]),
    ("navegar_esquerda", &["seta_esquerda"], &["dpad_esquerda"]),
    ("navegar_direita", &["seta_direita"], &["dpad_direita"]),
    ("confirmar", &["enter", "espaco"], &["sul"]),
    ("voltar", &["esc", "retrocesso"], &["leste"]),
];

/// Navegação da interface a partir das ações de menu do quadro (ou das teclas padrão).
pub fn ui_input(
    q: &QuadroEntrada,
    valores: &[ValorAcao],
    tem_acao: impl Fn(&str) -> bool,
) -> UiInput {
    let mut u = UiInput {
        dispositivo: q.dispositivo,
        ..UiInput::default()
    };
    for (acao, teclas, botoes) in PAPEIS {
        let apertou = if tem_acao(acao) {
            valores.iter().any(|v| v.acao == acao && v.pressionou)
        } else {
            teclas.iter().any(|t| q.novas.tecla(t)) || botoes.iter().any(|b| q.novas.botao(b))
        };
        if !apertou {
            continue;
        }
        match acao {
            "navegar_cima" => u.cima = true,
            "navegar_baixo" => u.baixo = true,
            "navegar_esquerda" => u.esquerda = true,
            "navegar_direita" => u.direita = true,
            "confirmar" => u.confirmar = true,
            _ => u.voltar = true,
        }
    }
    if q.novas.tecla("tab") {
        if q.shift {
            u.anterior = true;
        } else {
            u.proximo = true;
        }
    }
    if q.novas.botao("lb") {
        u.anterior = true;
    }
    if q.novas.botao("rb") {
        u.proximo = true;
    }
    let lx = q.raw.controle_eixos.get("lx").copied().unwrap_or(0.0);
    let ly = q.raw.controle_eixos.get("ly").copied().unwrap_or(0.0);
    // UiInput: y positivo = para baixo; alavanca: y positivo = para cima
    u.eixo = (lx, -ly);
    u.ponteiro = q.ponteiro;
    u
}

/// Botões que valem como apertados. O egui solta as teclas quando a janela perde o foco, mas não os botões
/// do mouse, e o "soltou" feito em outra janela pode não chegar: o que estava apertado na troca só volta a
/// valer com um aperto novo.
fn sem_perdidos(
    perdidos: &mut BTreeSet<String>,
    segurando: BTreeSet<String>,
    mudancas: &[(String, bool)],
    focada: bool,
) -> BTreeSet<String> {
    if !focada {
        *perdidos = segurando;
        return BTreeSet::new();
    }
    perdidos.retain(|b| segurando.contains(b) && !mudancas.iter().any(|(m, _)| m == b));
    segurando.difference(perdidos).cloned().collect()
}

/// Controle de verdade: sem o foco da janela não vale nada (o canal de controle e os roteiros entram depois
/// daqui e não dependem do foco). Na volta, o que seguiu apertado só vale se serve a uma ação contínua do jogo,
/// como guiar; gesto pede um aperto novo. Com menu aberto (`mapa` ausente), todo botão pede: o do freio de mão
/// também confirma. As alavancas valem sempre.
fn controle_da_janela(
    perdidos: &mut BTreeSet<String>,
    real: &mut RawInput,
    focada: bool,
    mapa: Option<&ActionMap>,
) {
    let gatilho = |n: &str| matches!(n, "lt" | "rt");
    let apertados: BTreeSet<String> = real
        .controle_botoes
        .iter()
        .chain(real.controle_eixos.keys().filter(|n| gatilho(n)))
        .cloned()
        .collect();
    if !focada {
        *perdidos = apertados;
        *real = RawInput::new();
        return;
    }
    perdidos.retain(|n| apertados.contains(n));
    if perdidos.is_empty() {
        return;
    }
    for a in mapa.map(ActionMap::actions).unwrap_or_default() {
        if a.tipo != TipoAcao::Eixo2D && !runtime::acoes::continua(&a.nome) {
            continue;
        }
        for l in &a.ligacoes {
            if let Binding::BotaoControle { botao: n } | Binding::EixoControle { eixo: n, .. } = l {
                perdidos.remove(n);
            }
        }
    }
    real.controle_botoes.retain(|n| !perdidos.contains(n));
    real.controle_eixos.retain(|n, _| !perdidos.contains(n));
}

#[cfg(test)]
mod testes {
    use super::*;
    use game::InputState;

    /// Um quadro do egui com os eventos dados: o que o jogo vê de teclas e de botões do mouse.
    fn ler_quadro(
        e: &mut Entrada,
        ctx: &egui::Context,
        focused: bool,
        events: Vec<egui::Event>,
    ) -> (bool, bool) {
        ctx.begin_pass(egui::RawInput {
            focused,
            events,
            ..Default::default()
        });
        let q = e.ler(ctx, Some(&ActionMap::padrao()), None, 0, None, (100, 100));
        ctx.end_pass().textures_delta.clear();
        (q.raw.teclas.contains("w"), !q.raw.mouse_botoes.is_empty())
    }

    #[test]
    fn controle_para_sem_foco_e_gesto_pede_aperto_novo() {
        let acao = |nome: &str, l: Vec<Binding>| ActionDef::new(nome, TipoAcao::Botao, "", l);
        let gatilho = |n: &str| Binding::EixoControle {
            eixo: n.into(),
            escala: 1.0,
            zona_morta: 0.15,
            invertido: false,
        };
        let mapa = ActionMap::from_actions(
            "",
            vec![
                acao("atacar", vec![gatilho("rt")]),
                acao("mirar", vec![gatilho("lt")]),
                acao("correr", vec![Binding::botao("l3")]),
                acao("interagir", vec![Binding::botao("oeste")]),
            ],
        );
        let tudo = || {
            let mut r = RawInput::new();
            r.eixo("ly", 1.0);
            r.eixo("rt", 1.0);
            r.eixo("lt", 1.0);
            r.controle_botoes.extend(["l3", "oeste"].map(String::from));
            r
        };
        let mut perdidos = BTreeSet::new();
        let mut ver = |mut r: RawInput, focada, menu: bool| {
            controle_da_janela(&mut perdidos, &mut r, focada, (!menu).then_some(&mapa));
            let mut v: Vec<String> = r.controle_botoes.into_iter().collect();
            v.extend(r.controle_eixos.into_keys());
            v.join(" ")
        };
        assert_eq!(ver(tudo(), true, false), "l3 oeste lt ly rt");
        assert_eq!(ver(tudo(), false, false), "");
        // voltou com tudo apertado: anda, corre e mira; não atira nem usa
        assert_eq!(ver(tudo(), true, false), "l3 lt ly");
        assert_eq!(ver(tudo(), true, false), "l3 lt ly");
        // soltou e apertou de novo
        assert_eq!(ver(RawInput::new(), true, false), "");
        assert_eq!(ver(tudo(), true, false), "l3 oeste lt ly rt");
        // com menu aberto nem o que corre ou mira vale; ao fechar, volta a valer
        assert_eq!(ver(tudo(), false, true), "");
        assert_eq!(ver(tudo(), true, true), "ly");
        assert_eq!(ver(tudo(), true, false), "l3 lt ly");
    }

    #[test]
    fn canal_de_controle_vale_sem_foco() {
        let (mut e, ctx) = (Entrada::new(false), egui::Context::default());
        ctx.begin_pass(egui::RawInput {
            focused: false,
            events: vec![egui::Event::WindowFocused(false)],
            ..Default::default()
        });
        let mut injetada = EntradaQuadro::default();
        injetada.dados.teclas.push("w".into());
        injetada.dados.botoes.push("sul".into());
        injetada.dados.eixos.insert("rt".into(), 1.0);
        let q = e.ler(
            &ctx,
            Some(&ActionMap::padrao()),
            None,
            0,
            Some(&injetada),
            (100, 100),
        );
        ctx.end_pass().textures_delta.clear();
        assert!(q.raw.teclas.contains("w") && q.raw.controle_botoes.contains("sul"));
        assert_eq!(q.raw.controle_eixos.get("rt"), Some(&1.0));
    }

    #[test]
    fn clique_inteiro_sem_foco_nao_vale() {
        let (mut e, ctx) = (Entrada::new(false), egui::Context::default());
        let pos = egui::pos2(5.0, 5.0);
        let botao = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut clique = |focused| {
            ctx.begin_pass(egui::RawInput {
                focused,
                events: vec![egui::Event::PointerMoved(pos), botao(true), botao(false)],
                ..Default::default()
            });
            let q = e.ler(&ctx, None, None, 0, None, (100, 100));
            ctx.end_pass().textures_delta.clear();
            let clicou = q.ponteiro.is_some_and(|p| p.clicou);
            (!q.raw.mouse_botoes.is_empty(), clicou)
        };
        assert_eq!(clique(false), (false, false));
        // o que traz o foco também não; o seguinte, sim
        assert_eq!(clique(true), (false, false));
        clique(true);
        assert_eq!(clique(true), (true, true));
    }

    /// O clique que traz o foco, segurado: não atira enquanto durar nem confirma ao soltar.
    #[test]
    fn clique_que_traz_o_foco_nao_atira_nem_confirma() {
        let (mut e, ctx) = (Entrada::new(false), egui::Context::default());
        let pos = egui::pos2(5.0, 5.0);
        let mut q = |focused, botoes: &[bool]| {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend(botoes.iter().map(|p| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: *p,
                modifiers: egui::Modifiers::NONE,
            }));
            ctx.begin_pass(egui::RawInput {
                focused,
                events,
                ..Default::default()
            });
            let q = e.ler(&ctx, None, None, 0, None, (100, 100));
            ctx.end_pass().textures_delta.clear();
            let p = q.ponteiro.unwrap_or_default();
            (!q.raw.mouse_botoes.is_empty(), p.pressionado || p.clicou)
        };
        q(false, &[]);
        assert_eq!(q(true, &[true]), (false, false));
        for _ in 0..30 {
            assert_eq!(q(true, &[]), (false, false));
        }
        assert_eq!(q(true, &[false]), (false, false));
        assert_eq!(q(true, &[true]), (true, true));
        assert!(q(true, &[false]).1, "soltar um clique novo confirma");
    }

    /// Enter preso ao voltar para a janela, com a repetição automática: o menu só confirma num aperto novo.
    #[test]
    fn tecla_presa_ao_voltar_o_foco_nao_confirma() {
        let (mut e, ctx) = (Entrada::new(false), egui::Context::default());
        let mut q = |focused, pressed: &[bool]| {
            let events = pressed.iter().map(|p| egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: *p,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            ctx.begin_pass(egui::RawInput {
                focused,
                events: events.collect(),
                ..Default::default()
            });
            let q = e.ler(&ctx, None, None, 0, None, (100, 100));
            ctx.end_pass().textures_delta.clear();
            q.raw.teclas.contains("enter")
        };
        assert!(!q(false, &[true]));
        assert!(!q(false, &[false, true]));
        assert!(!q(true, &[]));
        assert!(!q(true, &[true]));
        assert!(!q(true, &[false]));
        assert!(q(true, &[true]));
    }

    #[test]
    fn trocar_de_janela_solta_teclas_e_mouse() {
        let tecla = |pressed| egui::Event::Key {
            key: egui::Key::W,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let botao = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(5.0, 5.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (mut e, ctx) = (Entrada::new(false), egui::Context::default());
        let mut q = |f, ev| ler_quadro(&mut e, &ctx, f, ev);
        assert_eq!(q(true, vec![tecla(true), botao(true)]), (true, true));
        assert_eq!(q(true, vec![]), (true, true));
        // saiu com tudo apertado, e o "soltou" ficou na outra janela
        let saiu = vec![egui::Event::WindowFocused(false)];
        assert_eq!(q(false, saiu), (false, false));
        assert_eq!(q(false, vec![]), (false, false));
        let voltou = vec![egui::Event::WindowFocused(true)];
        assert_eq!(q(true, voltou), (false, false));
        assert_eq!(q(true, vec![]), (false, false));
        // o "soltou" que chega depois não é clique na interface
        ctx.begin_pass(egui::RawInput {
            focused: true,
            events: vec![botao(false)],
            ..Default::default()
        });
        let l = e.ler(&ctx, None, None, 0, None, (100, 100));
        ctx.end_pass().textures_delta.clear();
        assert!(l.ponteiro.is_none_or(|p| !p.clicou && !p.pressionado));
        let mut q = |f, ev| ler_quadro(&mut e, &ctx, f, ev);
        // um aperto novo vale
        assert_eq!(q(true, vec![tecla(true), botao(true)]), (true, true));
        assert_eq!(q(true, vec![]), (true, true));
        assert_eq!(q(true, vec![tecla(false), botao(false)]), (false, false));
    }

    fn quadro(
        mapa: &ActionMap,
        st: &mut InputState,
        ativas: &mut Option<BTreeSet<String>>,
        teclas: &[&str],
        acoes: &[(&str, f32)],
        ver: &str,
    ) -> ValorAcao {
        let acoes = acoes.iter().map(|(n, v)| (n.to_string(), *v)).collect();
        let mut v = st.update(mapa, &RawInput::new().com_teclas(teclas), "*");
        somar_acoes(mapa, &acoes, &mut v, ativas);
        v.into_iter().find(|v| v.acao == ver).unwrap()
    }

    #[test]
    fn acao_pelo_nome_aperta_segura_e_solta() {
        let mapa = ActionMap::padrao();
        let (mut st, mut at) = (InputState::new(), None);
        let mut q = |a: &[(&str, f32)]| quadro(&mapa, &mut st, &mut at, &[], a, "pular");
        let v = q(&[("pular", 1.0)]);
        assert!(v.pressionou && v.valor == 1.0);
        let v = q(&[("pular", 1.0)]);
        assert!(v.ativo && !v.pressionou);
        let v = q(&[]);
        assert!(v.soltou && !v.ativo);
        assert!(!q(&[]).soltou);
    }

    #[test]
    fn soma_com_a_tecla_real_sem_apertar_de_novo() {
        let mapa = ActionMap::padrao();
        let (mut st, mut at) = (InputState::new(), None);
        let espaco = &["espaco"][..];
        assert!(quadro(&mapa, &mut st, &mut at, espaco, &[], "pular").pressionou);
        let a = &[("pular", 1.0)][..];
        assert!(!quadro(&mapa, &mut st, &mut at, espaco, a, "pular").pressionou);
    }

    #[test]
    fn direcoes_de_um_eixo() {
        let mapa = ActionMap::padrao();
        let (mut st, mut at) = (InputState::new(), None);
        let a = &[("andar_frente", 0.5)][..];
        let v = quadro(&mapa, &mut st, &mut at, &[], a, "andar");
        assert_eq!(v.eixo, Vec2::new(0.0, 0.5));
        assert!(conferir_acao(&mapa, "andar_frente").is_ok());
        assert!(
            conferir_acao(&mapa, "andar")
                .unwrap_err()
                .contains("andar_frente")
        );
        assert!(conferir_acao(&mapa, "voar_alto").is_err());
    }
}
