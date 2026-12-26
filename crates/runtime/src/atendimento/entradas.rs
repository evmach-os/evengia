//! Entradas pedidas pelo canal de controle, quadro a quadro.

use game::input::normalizar;
use runtime::controle::EntradaJogo;
use std::collections::VecDeque;

/// O que está apertado num quadro.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntradaQuadro {
    /// Teclas, botões, eixos, mouse e ponteiro (a duração não conta).
    pub dados: EntradaJogo,
    /// O botão esquerdo foi solto neste quadro (o clique da interface).
    pub clicou: bool,
}

const TECLAS: [&str; 39] = [
    "espaco",
    "enter",
    "esc",
    "tab",
    "retrocesso",
    "shift",
    "shift_esq",
    "shift_dir",
    "ctrl",
    "ctrl_esq",
    "ctrl_dir",
    "alt",
    "alt_esq",
    "alt_dir",
    "seta_cima",
    "seta_baixo",
    "seta_esquerda",
    "seta_direita",
    "insert",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
    "minus",
    "plus",
    "equals",
    "comma",
    "period",
    "slash",
    "backslash",
    "semicolon",
    "colon",
    "quote",
    "backtick",
    "pipe",
    "questionmark",
    "openbracket",
    "closebracket",
];
const MOUSE: [&str; 5] = ["esquerdo", "direito", "meio", "x1", "x2"];
const EIXOS: [&str; 6] = ["lx", "ly", "rx", "ry", "lt", "rt"];

fn tecla_existe(n: &str) -> bool {
    let mut c = n.chars();
    let uma = c.next().is_some() && c.next().is_none();
    let f = n
        .strip_prefix('f')
        .and_then(|x| x.parse::<u8>().ok())
        .is_some_and(|x| (1..=35).contains(&x));
    uma || f || TECLAS.contains(&n)
}

fn conferir(e: &EntradaJogo) -> Result<(), String> {
    e.validar()?;
    let ver = |nomes: &mut dyn Iterator<Item = &String>, o_que: &str, ok: &dyn Fn(&str) -> bool| {
        for n in nomes {
            if !ok(&normalizar(n)) {
                return Err(format!("{o_que} '{n}' não existe"));
            }
        }
        Ok(())
    };
    ver(&mut e.teclas.iter(), "a tecla", &tecla_existe)?;
    ver(&mut e.mouse_botoes.iter(), "o botão do mouse", &|n| {
        MOUSE.contains(&n)
    })?;
    ver(&mut e.botoes.iter(), "o botão do controle", &|n| {
        crate::entrada::BOTOES.iter().any(|(_, b)| *b == n)
    })?;
    ver(&mut e.eixos.keys(), "o eixo do controle", &|n| {
        EIXOS.contains(&n)
    })
}

/// Toca passos de entrada em sequência. No fim solta tudo por um quadro, para o último botão
/// ser visto como solto.
#[derive(Clone, Debug)]
pub struct TocadorEntradas {
    passos: VecDeque<EntradaJogo>,
    contador: u32,
    esquerdo: bool,
    ponteiro: Option<(f32, f32)>,
    solto: bool,
}

impl TocadorEntradas {
    /// Confere os passos (limites e nomes) e prepara a sequência.
    pub fn new(passos: &[EntradaJogo]) -> Result<Self, String> {
        if passos.is_empty() {
            return Err("nenhum passo de entrada".into());
        }
        for (i, p) in passos.iter().enumerate() {
            conferir(p).map_err(|m| format!("entrada {i}: {m}"))?;
        }
        Ok(Self {
            passos: passos.iter().cloned().collect(),
            contador: 0,
            esquerdo: false,
            ponteiro: None,
            solto: false,
        })
    }

    /// Entradas do próximo quadro; `None` = acabou.
    pub fn proximo(&mut self) -> Option<EntradaQuadro> {
        loop {
            let Some(p) = self.passos.front() else {
                if self.solto {
                    return None;
                }
                self.solto = true;
                return Some(self.montar(EntradaJogo::default()));
            };
            let (quadros, pausa) = (p.quadros, p.pausa);
            self.contador += 1;
            if self.contador <= quadros {
                let dados = p.clone();
                return Some(self.montar(dados));
            }
            if self.contador <= quadros + pausa {
                return Some(self.montar(EntradaJogo::default()));
            }
            self.passos.pop_front();
            self.contador = 0;
        }
    }

    fn montar(&mut self, mut dados: EntradaJogo) -> EntradaQuadro {
        let esquerdo = dados
            .mouse_botoes
            .iter()
            .any(|b| normalizar(b) == "esquerdo");
        let clicou = self.esquerdo && !esquerdo;
        self.ponteiro = dados.ponteiro.or(self.ponteiro);
        if esquerdo || clicou {
            dados.ponteiro = self.ponteiro;
        }
        self.esquerdo = esquerdo;
        EntradaQuadro { dados, clicou }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn tecla(t: &str, quadros: u32, pausa: u32) -> EntradaJogo {
        EntradaJogo {
            teclas: vec![t.into()],
            quadros,
            pausa,
            ..EntradaJogo::default()
        }
    }

    #[test]
    fn aperta_pausa_e_solta() {
        let mut t = TocadorEntradas::new(&[tecla("w", 2, 1), tecla("enter", 1, 0)]).unwrap();
        let mut v = Vec::new();
        while let Some(e) = t.proximo() {
            v.push(e.dados.teclas.first().cloned().unwrap_or_default());
        }
        assert_eq!(v, ["w", "w", "", "enter", ""]);
    }

    #[test]
    fn o_clique_sai_ao_soltar_no_mesmo_ponto() {
        let e = EntradaJogo {
            mouse_botoes: vec!["mouse_left".into()],
            ponteiro: Some((0.5, 0.25)),
            ..EntradaJogo::default()
        };
        let mut t = TocadorEntradas::new(&[e]).unwrap();
        assert!(!t.proximo().unwrap().clicou);
        let s = t.proximo().unwrap();
        assert!(s.clicou && s.dados.ponteiro == Some((0.5, 0.25)));
        assert!(t.proximo().is_none());
    }

    #[test]
    fn nome_errado_e_recusado() {
        for ok in ["w", "Espaço", "F5", "ArrowUp", "7"] {
            assert!(TocadorEntradas::new(&[tecla(ok, 1, 0)]).is_ok(), "{ok}");
        }
        for ruim in ["pulo", "", "f99"] {
            assert!(
                TocadorEntradas::new(&[tecla(ruim, 1, 0)]).is_err(),
                "{ruim}"
            );
        }
        assert!(TocadorEntradas::new(&[]).is_err());
    }
}
