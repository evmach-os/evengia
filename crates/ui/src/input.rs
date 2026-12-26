//! Entrada abstrata da UI: direções, confirmar, voltar, tabulação, analógico e ponteiro
//! opcional. O jogo traduz teclado (setas/Tab/Enter/Esc) e controle (D-pad/analógico/A/B) para
//! [`UiInput`]; os atalhos [`UiInput::tecla`] e [`UiInput::botao`] fazem isso para um evento.

use serde::{Deserialize, Serialize};

/// Ponteiro (mouse ou toque).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ponteiro {
    /// Posição X, pixels.
    pub x: f32,
    /// Posição Y, pixels.
    pub y: f32,
    /// Botão principal pressionado agora.
    pub pressionado: bool,
    /// Soltou o botão principal neste quadro (clique).
    pub clicou: bool,
}

/// Dispositivo da última entrada (para mostrar o binding certo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Dispositivo {
    /// Teclado.
    #[default]
    Teclado,
    /// Controle.
    Controle,
    /// Mouse ou toque.
    Ponteiro,
}

/// Entrada de um quadro. Os booleanos são "apertou neste quadro" (borda de subida).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UiInput {
    /// Seta para cima / D-pad cima.
    pub cima: bool,
    /// Seta para baixo / D-pad baixo.
    pub baixo: bool,
    /// Seta para a esquerda / D-pad esquerda.
    pub esquerda: bool,
    /// Seta para a direita / D-pad direita.
    pub direita: bool,
    /// Tab (próximo na ordem do documento).
    pub proximo: bool,
    /// Shift+Tab (anterior).
    pub anterior: bool,
    /// Enter / Espaço / botão A.
    pub confirmar: bool,
    /// Esc / Backspace / botão B.
    pub voltar: bool,
    /// Analógico (−1..1, y para baixo); a UI gera repetições com atraso.
    pub eixo: (f32, f32),
    /// Ponteiro, se houver.
    pub ponteiro: Option<Ponteiro>,
    /// Dispositivo da entrada.
    pub dispositivo: Dispositivo,
}

/// Teclas usadas pela UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TeclaUi {
    /// Seta para cima.
    Cima,
    /// Seta para baixo.
    Baixo,
    /// Seta para a esquerda.
    Esquerda,
    /// Seta para a direita.
    Direita,
    /// Tab.
    Tab,
    /// Shift+Tab.
    ShiftTab,
    /// Enter.
    Enter,
    /// Espaço.
    Espaco,
    /// Esc.
    Esc,
}

/// Botões de controle usados pela UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BotaoControle {
    /// D-pad cima.
    DPadCima,
    /// D-pad baixo.
    DPadBaixo,
    /// D-pad esquerda.
    DPadEsquerda,
    /// D-pad direita.
    DPadDireita,
    /// Botão A (confirmar).
    A,
    /// Botão B (voltar).
    B,
    /// LB (anterior).
    Lb,
    /// RB (próximo).
    Rb,
}

impl UiInput {
    /// Nenhuma entrada.
    pub fn nada() -> Self {
        Self::default()
    }

    /// Uma tecla apertada.
    pub fn tecla(t: TeclaUi) -> Self {
        let mut i = Self {
            dispositivo: Dispositivo::Teclado,
            ..Self::default()
        };
        match t {
            TeclaUi::Cima => i.cima = true,
            TeclaUi::Baixo => i.baixo = true,
            TeclaUi::Esquerda => i.esquerda = true,
            TeclaUi::Direita => i.direita = true,
            TeclaUi::Tab => i.proximo = true,
            TeclaUi::ShiftTab => i.anterior = true,
            TeclaUi::Enter | TeclaUi::Espaco => i.confirmar = true,
            TeclaUi::Esc => i.voltar = true,
        }
        i
    }

    /// Um botão de controle apertado.
    pub fn botao(b: BotaoControle) -> Self {
        let mut i = Self {
            dispositivo: Dispositivo::Controle,
            ..Self::default()
        };
        match b {
            BotaoControle::DPadCima => i.cima = true,
            BotaoControle::DPadBaixo => i.baixo = true,
            BotaoControle::DPadEsquerda => i.esquerda = true,
            BotaoControle::DPadDireita => i.direita = true,
            BotaoControle::A => i.confirmar = true,
            BotaoControle::B => i.voltar = true,
            BotaoControle::Lb => i.anterior = true,
            BotaoControle::Rb => i.proximo = true,
        }
        i
    }

    /// Analógico inclinado (x, y), y positivo para baixo.
    pub fn analogico(x: f32, y: f32) -> Self {
        Self {
            eixo: (x, y),
            dispositivo: Dispositivo::Controle,
            ..Self::default()
        }
    }

    /// Ponteiro na posição, com clique opcional.
    pub fn ponteiro(x: f32, y: f32, clicou: bool) -> Self {
        Self {
            ponteiro: Some(Ponteiro {
                x,
                y,
                pressionado: false,
                clicou,
            }),
            dispositivo: Dispositivo::Ponteiro,
            ..Self::default()
        }
    }

    /// Junta duas entradas do mesmo quadro.
    pub fn com(mut self, o: UiInput) -> Self {
        self.cima |= o.cima;
        self.baixo |= o.baixo;
        self.esquerda |= o.esquerda;
        self.direita |= o.direita;
        self.proximo |= o.proximo;
        self.anterior |= o.anterior;
        self.confirmar |= o.confirmar;
        self.voltar |= o.voltar;
        if o.eixo != (0.0, 0.0) {
            self.eixo = o.eixo;
        }
        if o.ponteiro.is_some() {
            self.ponteiro = o.ponteiro;
        }
        self
    }
}
