//! O que os scripts perguntam à janela do jogo (`api::PonteJogo`), respondido pelo viewport com o
//! que valeu no último quadro.

use super::Partida;
use super::entrada::Quadro;
use api::PonteJogo;
use api::proto::{ActionValue, Binding, BindingList, InputState, UiScreens};
use game::ValorAcao;
use parking_lot::Mutex;

/// Ponte do jogo no viewport.
#[derive(Default)]
pub struct Ponte {
    estado: Mutex<(InputState, BindingList, UiScreens)>,
}

impl Ponte {
    /// Guarda o quadro atual.
    pub(super) fn atualizar(&self, p: &Partida, q: &Quadro, valores: &[ValorAcao], quadro: u64) {
        let entrada = InputState {
            player: 0,
            frame: quadro,
            keys: q.raw.teclas.iter().cloned().collect(),
            mouse_buttons: q.raw.mouse_botoes.iter().cloned().collect(),
            mouse_dx: q.raw.mouse_delta.x,
            mouse_dy: q.raw.mouse_delta.y,
            wheel: q.raw.roda,
            pad_buttons: q.raw.controle_botoes.iter().cloned().collect(),
            pad_axes: q
                .raw
                .controle_eixos
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            actions: valores
                .iter()
                .map(|v| {
                    (
                        v.acao.clone(),
                        ActionValue {
                            value: v.valor,
                            x: v.eixo.x,
                            y: v.eixo.y,
                            pressed: v.pressionou,
                            released: v.soltou,
                        },
                    )
                })
                .collect(),
        };
        let telas = UiScreens {
            open: p.ui.pilha(),
            available: p.ui.telas(),
        };
        let mut e = self.estado.lock();
        if e.1.bindings.is_empty() {
            e.1.bindings = p
                .mapa
                .actions()
                .into_iter()
                .map(|a| Binding {
                    bindings: a.ligacoes.iter().map(|b| b.descricao()).collect(),
                    action: a.nome,
                    description: a.descricao,
                })
                .collect();
        }
        e.0 = entrada;
        e.2 = telas;
    }
}

impl PonteJogo for Ponte {
    fn entrada(&self, jogador: u32) -> Option<InputState> {
        (jogador == 0).then(|| self.estado.lock().0.clone())
    }

    fn mapeamentos(&self) -> BindingList {
        self.estado.lock().1.clone()
    }

    fn telas(&self) -> UiScreens {
        self.estado.lock().2.clone()
    }
}
