//! Entrada do jogo no viewport: teclado, mouse e controle viram um [`RawInput`] por nome e, dele,
//! a navegação da interface do jogo.

use game::input::normalizar;
use game::{RawInput, ValorAcao};
use glam::Vec2;
use runtime::apertos::Apertos;
use ui::{Dispositivo, Ponteiro, UiInput};

const BOTOES: [(gilrs::Button, &str); 15] = [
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
    (gilrs::Button::LeftThumb, "l3"),
    (gilrs::Button::DPadUp, "dpad_cima"),
    (gilrs::Button::DPadDown, "dpad_baixo"),
    (gilrs::Button::DPadLeft, "dpad_esquerda"),
    (gilrs::Button::DPadRight, "dpad_direita"),
];

const EIXOS: [(gilrs::Axis, &str); 4] = [
    (gilrs::Axis::LeftStickX, "lx"),
    (gilrs::Axis::LeftStickY, "ly"),
    (gilrs::Axis::RightStickX, "rx"),
    (gilrs::Axis::RightStickY, "ry"),
];

/// Leitor de entrada da partida.
pub struct Entrada {
    gilrs: Option<gilrs::Gilrs>,
    dispositivo: Dispositivo,
    teclas: Apertos,
    mouse: Apertos,
    botoes: Apertos,
}

/// Entrada de um quadro.
#[derive(Clone, Debug, Default)]
pub struct Quadro {
    /// Por nome.
    pub raw: RawInput,
    /// Ponteiro em pixels do viewport, se o mouse foi usado.
    pub ponteiro: Option<Ponteiro>,
    /// Tab apertado agora, com ou sem Shift.
    pub tab: Option<bool>,
}

impl Entrada {
    /// Leitor novo. Sem suporte a controle, segue com teclado e mouse.
    pub fn new() -> Self {
        Self {
            gilrs: gilrs::Gilrs::new()
                .inspect_err(|e| tracing::warn!("controle indisponível no viewport: {e}"))
                .ok(),
            dispositivo: Dispositivo::Teclado,
            teclas: Apertos::default(),
            mouse: Apertos::default(),
            botoes: Apertos::default(),
        }
    }

    /// Lê o quadro com o viewport em `rect`.
    pub fn ler(&mut self, ctx: &egui::Context, rect: egui::Rect) -> Quadro {
        let mut q = Quadro::default();
        ctx.input(|i| {
            if !i.focused {
                self.teclas.esquecer();
                self.mouse.esquecer();
            }
            let segurando = i.keys_down.iter().map(|k| normalizar(k.name())).collect();
            let mudancas = i.events.iter().filter_map(|ev| match ev {
                egui::Event::Key { key, pressed, .. } => Some((normalizar(key.name()), *pressed)),
                _ => None,
            });
            q.raw
                .teclas
                .extend(self.teclas.quadro(mudancas, &segurando).iter().cloned());
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = ev
                {
                    self.dispositivo = Dispositivo::Teclado;
                    if *key == egui::Key::Tab {
                        q.tab = Some(modifiers.shift);
                    }
                }
            }
            let m = i.modifiers;
            for (sim, nome) in [
                (m.shift, "shift_esq"),
                (m.ctrl || m.command, "ctrl_esq"),
                (m.alt, "alt_esq"),
            ] {
                if sim {
                    q.raw.pressionar(nome);
                }
            }
            // Ctrl+Shift+Alt+S é do painel de desempenho, e não um comando do jogo
            if m.shift && m.alt && (m.ctrl || m.command) {
                q.raw.teclas.remove("s");
            }
            let botoes = [
                (egui::PointerButton::Primary, "esquerdo"),
                (egui::PointerButton::Secondary, "direito"),
                (egui::PointerButton::Middle, "meio"),
            ];
            let segurando = botoes
                .iter()
                .filter(|(b, _)| i.pointer.button_down(*b))
                .map(|(_, nome)| nome.to_string())
                .collect();
            let mudancas = i.events.iter().filter_map(|ev| match ev {
                egui::Event::PointerButton {
                    button, pressed, ..
                } => {
                    let (_, nome) = botoes.iter().find(|(b, _)| b == button)?;
                    Some((nome.to_string(), *pressed))
                }
                _ => None,
            });
            q.raw
                .mouse_botoes
                .extend(self.mouse.quadro(mudancas, &segurando).iter().cloned());
            let d = i.pointer.motion().unwrap_or_else(|| i.pointer.delta());
            q.raw.mouse_delta = Vec2::new(d.x, -d.y);
            q.raw.roda = i.smooth_scroll_delta.y;
            let clicou = i.pointer.primary_released();
            if (d.length_sq() > 0.0 || clicou || i.pointer.any_pressed())
                && let Some(p) = i.pointer.latest_pos()
            {
                self.dispositivo = Dispositivo::Ponteiro;
                let ppp = i.pixels_per_point();
                q.ponteiro = Some(Ponteiro {
                    x: (p.x - rect.min.x) * ppp,
                    y: (p.y - rect.min.y) * ppp,
                    pressionado: i.pointer.primary_down(),
                    clicou,
                });
            }
        });
        self.ler_controle(&mut q.raw);
        q
    }

    fn ler_controle(&mut self, raw: &mut RawInput) {
        let Some(g) = &mut self.gilrs else {
            return;
        };
        let mut mudancas = Vec::new();
        while let Some(ev) = g.next_event() {
            match ev.event {
                gilrs::EventType::ButtonPressed(b, _) => mudancas.push((ev.id, b, true)),
                gilrs::EventType::ButtonReleased(b, _) => mudancas.push((ev.id, b, false)),
                _ => {}
            }
        }
        let Some((id, gp)) = g.gamepads().find(|(_, x)| x.is_connected()) else {
            return;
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
        let apertados = self.botoes.quadro(mudancas, &segurando);
        if !apertados.is_empty() {
            self.dispositivo = Dispositivo::Controle;
        }
        raw.controle_botoes.extend(apertados.iter().cloned());
        for (e, nome) in EIXOS {
            let v = gp.value(e);
            if v.abs() > 0.02 {
                raw.eixo(nome, v);
            }
            if v.abs() > 0.5 {
                self.dispositivo = Dispositivo::Controle;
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
    }

    /// Navegação da interface do jogo pelas ações de menu do mapa de controles; as que o projeto
    /// não define seguem as teclas de `padrao`.
    pub fn para_ui(
        &self,
        q: &Quadro,
        valores: &[ValorAcao],
        tem: impl Fn(&str) -> bool,
        padrao: &UiInput,
    ) -> UiInput {
        let apertou = |a: &str, padrao: bool| {
            if tem(a) {
                valores.iter().any(|v| v.acao == a && v.pressionou)
            } else {
                padrao
            }
        };
        let eixo = |n: &str| q.raw.controle_eixos.get(n).copied().unwrap_or(0.0);
        UiInput {
            cima: apertou("navegar_cima", padrao.cima),
            baixo: apertou("navegar_baixo", padrao.baixo),
            esquerda: apertou("navegar_esquerda", padrao.esquerda),
            direita: apertou("navegar_direita", padrao.direita),
            confirmar: apertou("confirmar", padrao.confirmar),
            voltar: apertou("voltar", padrao.voltar),
            proximo: q.tab == Some(false),
            anterior: q.tab == Some(true),
            // na interface, y cresce para baixo
            eixo: (eixo("lx"), -eixo("ly")),
            ponteiro: q.ponteiro,
            dispositivo: self.dispositivo,
        }
    }
}
