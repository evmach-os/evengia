//! Da tecla do jogador ao comando da simulação. Só a simulação executa regra: a janela do jogo e o
//! viewport do editor escolhem o alvo que mostram na tela e o mandam junto com a ação, uma vez por
//! aperto. É o mesmo caminho do replay, da partida gravada e da IA.

use game::{DialogView, InteractionView, comandos};
use world::{InputEvent, Value, ValueMap};

/// O que o aperto de "interagir" vira.
#[derive(Clone, Debug, PartialEq)]
pub enum AoInteragir {
    /// Um diálogo espera a escolha do jogador: a tecla não faz nada.
    Nada,
    /// Um comando no lugar da ação (a fala seguinte do diálogo).
    Comando(InputEvent),
    /// A própria ação, com estes parâmetros: a interação e o alvo que o jogador vê na tela. Vazio = não
    /// há nada ao alcance.
    Acao(ValueMap),
}

/// Melhor interação para o jogador: disponível, maior prioridade, mais perto. É a que a tela mostra.
pub fn melhor_interacao(lista: &[InteractionView]) -> Option<&InteractionView> {
    lista.iter().filter(|i| i.disponivel).min_by(|a, b| {
        b.prioridade
            .cmp(&a.prioridade)
            .then(a.distancia.total_cmp(&b.distancia))
    })
}

/// Traduz um aperto de "interagir", pelo diálogo e pelas interações do último quadro publicado.
pub fn ao_interagir(dialogo: Option<&DialogView>, alvo: Option<&InteractionView>) -> AoInteragir {
    match (dialogo, alvo) {
        (Some(d), _) if d.aguardando_escolha => AoInteragir::Nada,
        (Some(_), _) => AoInteragir::Comando(comandos::avancar_dialogo()),
        (None, Some(i)) => AoInteragir::Acao(ValueMap::from([
            ("interacao".to_string(), Value::Text(i.id.clone())),
            ("alvo".to_string(), Value::Text(i.alvo.clone())),
            ("da_tela".to_string(), Value::Bool(true)),
        ])),
        (None, None) => AoInteragir::Acao(ValueMap::new()),
    }
}

/// Valor de uma ação do jogador como a simulação deve receber. Os comandos valem a cada mensagem com
/// metade ou mais: um gatilho analógico do controle, que passa por vários valores, daria um comando por
/// valor. Para eles, só apertado ou solto.
pub fn valor_da_acao(acao: &str, valor: f32) -> f32 {
    match acao {
        "interagir" | "atacar" | "recarregar" | "trocar_arma" | "voltar_a_pista" => {
            if valor.abs() >= 0.5 {
                valor.signum()
            } else {
                0.0
            }
        }
        _ => valor,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn interacao(id: &str, prioridade: i32, distancia: f32, disponivel: bool) -> InteractionView {
        InteractionView {
            id: id.into(),
            tipo: "usar".into(),
            rotulo: String::new(),
            alvo: format!("alvo_{id}"),
            distancia,
            disponivel,
            motivo: None,
            prioridade,
        }
    }

    #[test]
    fn vai_o_alvo_da_tela() {
        let l = [
            interacao("longe", 0, 2.0, true),
            interacao("perto", 0, 1.0, true),
            interacao("trancada", 5, 0.5, false),
        ];
        let AoInteragir::Acao(p) = ao_interagir(None, melhor_interacao(&l)) else {
            panic!()
        };
        assert_eq!(p["interacao"], Value::Text("perto".into()));
        assert_eq!(p["alvo"], Value::Text("alvo_perto".into()));
        assert_eq!(ao_interagir(None, None), AoInteragir::Acao(ValueMap::new()));
    }

    #[test]
    fn gatilho_analogico_da_um_comando_so() {
        let v: Vec<f32> = [0.1, 0.4, 0.6, 0.8, 1.0, 0.7, 0.2]
            .map(|x| valor_da_acao("atacar", x))
            .into();
        assert_eq!(v, [0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0]);
        assert_eq!(valor_da_acao("trocar_arma", -0.9), -1.0);
        assert_eq!(valor_da_acao("acelerar", 0.3), 0.3);
    }
}
