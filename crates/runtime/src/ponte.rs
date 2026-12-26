//! O que os scripts perguntam à janela ([`api::PonteJogo`]): entrada do jogador, teclas de cada
//! ação e telas. O quadro deixa aqui uma cópia; as chamadas só esperam a troca dela.

use crate::controles::Controles;
use crate::entrada::QuadroEntrada;
use api::proto;
use game::{RawInput, ValorAcao};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct Retrato {
    quadro: u64,
    raw: RawInput,
    valores: Vec<ValorAcao>,
    mapeamentos: proto::BindingList,
    abertas: Vec<String>,
    disponiveis: Vec<String>,
}

/// Ponte do runtime.
#[derive(Default)]
pub struct Ponte {
    retrato: Mutex<Retrato>,
}

impl std::fmt::Debug for Ponte {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ponte").finish_non_exhaustive()
    }
}

/// Ações e teclas do mapa.
fn mapeamentos(c: &Controles) -> proto::BindingList {
    proto::BindingList {
        bindings: c
            .mapa
            .actions()
            .into_iter()
            .map(|a| proto::Binding {
                bindings: a
                    .ligacoes
                    .iter()
                    .map(crate::controles::texto_binding)
                    .collect(),
                action: a.nome,
                description: a.descricao,
            })
            .collect(),
    }
}

impl Ponte {
    /// Ponte vazia.
    pub fn nova() -> Arc<Self> {
        Arc::default()
    }

    fn abrir(&self) -> MutexGuard<'_, Retrato> {
        self.retrato.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Entrada e telas do quadro.
    pub fn quadro(
        &self,
        numero: u64,
        q: &QuadroEntrada,
        valores: &[ValorAcao],
        abertas: Vec<String>,
    ) {
        let mut r = self.abrir();
        r.quadro = numero;
        r.raw.clone_from(&q.raw);
        r.valores.clear();
        r.valores.extend_from_slice(valores);
        r.abertas = abertas;
    }

    /// O mapa de ações ou as telas do projeto mudaram.
    pub fn configurar(&self, c: &Controles, disponiveis: Vec<String>) {
        let m = mapeamentos(c);
        let mut r = self.abrir();
        r.mapeamentos = m;
        r.disponiveis = disponiveis;
    }
}

impl api::PonteJogo for Ponte {
    fn entrada(&self, jogador: u32) -> Option<proto::InputState> {
        // um jogador por janela
        if jogador > 0 {
            return None;
        }
        let r = self.abrir();
        Some(proto::InputState {
            player: jogador,
            frame: r.quadro,
            keys: r.raw.teclas.iter().cloned().collect(),
            mouse_buttons: r.raw.mouse_botoes.iter().cloned().collect(),
            mouse_dx: r.raw.mouse_delta.x,
            mouse_dy: r.raw.mouse_delta.y,
            wheel: r.raw.roda,
            pad_buttons: r.raw.controle_botoes.iter().cloned().collect(),
            pad_axes: r
                .raw
                .controle_eixos
                .iter()
                .map(|(k, v)| (k.clone(), *v))
                .collect(),
            actions: r
                .valores
                .iter()
                .map(|v| {
                    let a = proto::ActionValue {
                        value: v.valor,
                        x: v.eixo.x,
                        y: v.eixo.y,
                        pressed: v.pressionou,
                        released: v.soltou,
                    };
                    (v.acao.clone(), a)
                })
                .collect(),
        })
    }

    fn mapeamentos(&self) -> proto::BindingList {
        self.abrir().mapeamentos.clone()
    }

    fn telas(&self) -> proto::UiScreens {
        let r = self.abrir();
        proto::UiScreens {
            open: r.abertas.clone(),
            available: r.disponiveis.clone(),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use api::PonteJogo as _;

    #[test]
    fn so_o_primeiro_jogador_existe() {
        let p = Ponte::nova();
        let q = QuadroEntrada {
            raw: RawInput::new().com_teclas(&["w"]),
            ..QuadroEntrada::default()
        };
        p.quadro(9, &q, &[], vec!["hud".into()]);
        let e = p.entrada(0).unwrap();
        assert_eq!((e.frame, e.keys), (9, vec!["w".to_string()]));
        assert!(p.entrada(1).is_none());
        assert_eq!(p.telas().open, ["hud"]);
    }
}
