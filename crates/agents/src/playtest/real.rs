//! Teste automático no jogo de verdade (o `evengia-runtime`): um robô aperta teclas, mexe o mouse e
//! passa pelos menus, procurando o que o teste headless não vê — erro de C#, jogo que fecha, tela
//! que congela, menu sem saída.
//!
//! Não prova que a fase pode ser vencida (isso é do roteiro e do teste headless). As entradas saem
//! só da semente; o jogo segue o relógio, então a partida pode variar.

use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::sync::atomic::{AtomicBool, Ordering};

/// Entradas apertadas juntas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Aperto {
    /// Teclas.
    pub teclas: Vec<String>,
    /// Botões do mouse.
    pub mouse_botoes: Vec<String>,
    /// Movimento do mouse por quadro, px.
    pub mouse: Option<[f32; 2]>,
    /// Quadros apertado.
    pub quadros: u32,
}

/// Situação do jogo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SituacaoReal {
    /// Quadros desenhados.
    pub quadro: u64,
    /// `vitoria`, `derrota` ou vazio.
    pub resultado: String,
    /// Telas abertas.
    pub telas: Vec<String>,
    /// Pausado.
    pub pausado: bool,
    /// Carregando.
    pub carregando: bool,
}

/// Quem comanda o jogo aberto. As chamadas bloqueiam; erro quer dizer que o jogo não respondeu.
pub trait JogoReal {
    /// Abre o jogo do começo, fechando o que estiver aberto.
    fn abrir(&mut self) -> Result<(), String>;
    /// Fecha.
    fn fechar(&mut self);
    /// Aperta entradas em ordem.
    fn apertar(&mut self, passos: &[Aperto]) -> Result<SituacaoReal, String>;
    /// Navega a interface (`cima`, `baixo`, `confirmar`, `voltar`).
    fn menu(&mut self, acao: &str) -> Result<(), String>;
    /// Erros de C#, da engine e do runtime até agora.
    fn erros(&mut self) -> Result<Vec<String>, String>;
}

/// Opções do robô.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfigRobo {
    /// Partidas.
    pub partidas: u32,
    /// Rodadas de entradas por partida (cerca de um segundo cada).
    pub rodadas: u32,
    /// Semente.
    pub semente: u64,
}

impl Default for ConfigRobo {
    fn default() -> Self {
        Self {
            partidas: 3,
            rodadas: 60,
            semente: 1,
        }
    }
}

/// Como uma partida do robô acabou.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FimReal {
    /// Jogou até o fim do tempo.
    Tempo,
    /// Venceu.
    Vitoria,
    /// Perdeu.
    Derrota,
    /// Apareceu erro.
    Erro,
    /// Parou de desenhar.
    Congelou,
    /// Fechou ou parou de responder.
    Caiu,
    /// Interrompida.
    Cancelada,
}

/// Uma partida do robô.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartidaReal {
    /// Semente das entradas.
    pub semente: u64,
    /// Fim.
    pub fim: FimReal,
    /// Rodadas jogadas.
    pub rodadas: u32,
    /// Detalhe: os erros ou a última resposta.
    pub detalhes: Vec<String>,
    /// Últimas entradas antes do problema.
    pub entradas: Vec<String>,
}

impl PartidaReal {
    /// Sem defeito.
    pub fn ok(&self) -> bool {
        matches!(
            self.fim,
            FimReal::Tempo | FimReal::Vitoria | FimReal::Derrota
        )
    }
}

/// Relatório do robô.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RelatorioReal {
    /// Partidas.
    pub partidas: Vec<PartidaReal>,
}

impl RelatorioReal {
    /// Jogou e nada quebrou.
    pub fn ok(&self) -> bool {
        !self.partidas.is_empty() && self.partidas.iter().all(PartidaReal::ok)
    }

    /// Texto para pessoas e para o agente.
    pub fn texto(&self) -> String {
        self.partidas
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut t = format!(
                    "partida {} (semente {}): {:?} depois de {} rodadas",
                    i + 1,
                    p.semente,
                    p.fim,
                    p.rodadas
                );
                if !p.ok() {
                    for d in &p.detalhes {
                        t.push_str(&format!("\n  - {d}"));
                    }
                    t.push_str(&format!("\n  entradas: {}", p.entradas.join(" → ")));
                }
                t
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Rodadas seguidas sem quadro novo que contam como congelado.
const PARADAS: u32 = 3;
/// Entradas guardadas para o relatório.
const ULTIMAS: usize = 6;

fn sortear(rng: &mut DetRng) -> Aperto {
    const DIRECOES: [&str; 4] = ["w", "a", "s", "d"];
    const ACOES: [&str; 5] = ["espaco", "e", "r", "shift_esq", "f"];
    let mut a = Aperto {
        quadros: 20 + rng.below(50),
        ..Default::default()
    };
    if rng.below(10) < 8 {
        a.teclas
            .push(DIRECOES[rng.below(DIRECOES.len() as u32) as usize].into());
    }
    if rng.below(10) < 4 {
        a.teclas
            .push(ACOES[rng.below(ACOES.len() as u32) as usize].into());
    }
    if rng.below(10) < 4 {
        a.mouse = Some([rng.range_f32(-12.0, 12.0), rng.range_f32(-4.0, 4.0)]);
    }
    if rng.below(10) < 3 {
        a.mouse_botoes.push("esquerdo".into());
    }
    a
}

fn partida(
    jogo: &mut dyn JogoReal,
    cfg: &ConfigRobo,
    semente: u64,
    cancelar: &AtomicBool,
) -> PartidaReal {
    let mut p = PartidaReal {
        semente,
        fim: FimReal::Tempo,
        rodadas: 0,
        detalhes: Vec::new(),
        entradas: Vec::new(),
    };
    let caiu = |mut p: PartidaReal, e: String| {
        p.fim = FimReal::Caiu;
        p.detalhes.push(e);
        p
    };
    if let Err(e) = jogo.abrir() {
        return caiu(p, e);
    }
    let mut rng = DetRng::new(semente);
    let mut menu = false;
    let (mut quadro, mut paradas) = (None, 0);
    while p.rodadas < cfg.rodadas {
        if cancelar.load(Ordering::SeqCst) {
            p.fim = FimReal::Cancelada;
            return p;
        }
        p.rodadas += 1;
        if menu {
            let acao = ["confirmar", "baixo", "cima", "confirmar", "voltar"][rng.below(5) as usize];
            p.entradas.push(format!("menu {acao}"));
            if let Err(e) = jogo.menu(acao) {
                return caiu(p, e);
            }
        }
        let a = sortear(&mut rng);
        p.entradas.push(format!(
            "{} {}q",
            [a.teclas.join("+"), a.mouse_botoes.join("+")]
                .iter()
                .filter(|t| !t.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join("+"),
            a.quadros
        ));
        let excesso = p.entradas.len().saturating_sub(ULTIMAS);
        p.entradas.drain(..excesso);
        let s = match jogo.apertar(&[a]) {
            Ok(s) => s,
            Err(e) => return caiu(p, e),
        };
        paradas = if quadro == Some(s.quadro) {
            paradas + 1
        } else {
            0
        };
        quadro = Some(s.quadro);
        match jogo.erros() {
            Ok(e) if e.is_empty() => {}
            Ok(e) => {
                p.fim = FimReal::Erro;
                p.detalhes = e;
                return p;
            }
            Err(e) => return caiu(p, e),
        }
        if paradas >= PARADAS {
            p.fim = FimReal::Congelou;
            p.detalhes
                .push(format!("nenhum quadro novo depois do {}", s.quadro));
            return p;
        }
        match s.resultado.as_str() {
            "vitoria" => {
                p.fim = FimReal::Vitoria;
                return p;
            }
            "derrota" => {
                p.fim = FimReal::Derrota;
                return p;
            }
            _ => {}
        }
        menu = s.pausado || !s.telas.is_empty();
    }
    p
}

/// Joga as partidas, uma por vez, e fecha o jogo.
pub fn robo(jogo: &mut dyn JogoReal, cfg: &ConfigRobo, cancelar: &AtomicBool) -> RelatorioReal {
    let mut r = RelatorioReal::default();
    for i in 0..cfg.partidas {
        let p = partida(
            jogo,
            cfg,
            super::semente_partida(cfg.semente, i as usize),
            cancelar,
        );
        let parar = p.fim == FimReal::Cancelada;
        r.partidas.push(p);
        if parar {
            break;
        }
    }
    jogo.fechar();
    r
}

#[cfg(test)]
mod testes {
    use super::*;

    #[derive(Default)]
    struct Falso {
        quadro: u64,
        congela_em: Option<u64>,
        erro_em: Option<u64>,
        vence_em: Option<u64>,
        apertos: Vec<Aperto>,
        fechado: bool,
    }

    impl JogoReal for Falso {
        fn abrir(&mut self) -> Result<(), String> {
            self.quadro = 0;
            Ok(())
        }
        fn fechar(&mut self) {
            self.fechado = true;
        }
        fn apertar(&mut self, passos: &[Aperto]) -> Result<SituacaoReal, String> {
            self.apertos.extend_from_slice(passos);
            if self.congela_em.is_none_or(|c| self.quadro < c) {
                self.quadro += 1;
            }
            Ok(SituacaoReal {
                quadro: self.quadro,
                resultado: if self.vence_em == Some(self.quadro) {
                    "vitoria".into()
                } else {
                    String::new()
                },
                ..Default::default()
            })
        }
        fn menu(&mut self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn erros(&mut self) -> Result<Vec<String>, String> {
            Ok(if self.erro_em == Some(self.quadro) {
                vec!["scripts/a.cs:3: NullReferenceException".into()]
            } else {
                Vec::new()
            })
        }
    }

    fn jogar(f: &mut Falso) -> RelatorioReal {
        let cfg = ConfigRobo {
            partidas: 1,
            rodadas: 20,
            semente: 9,
        };
        robo(f, &cfg, &AtomicBool::new(false))
    }

    #[test]
    fn acha_congelamento_erro_e_vitoria() {
        let mut f = Falso {
            congela_em: Some(5),
            ..Default::default()
        };
        let r = jogar(&mut f);
        assert_eq!(r.partidas[0].fim, FimReal::Congelou);
        assert!(!r.ok() && f.fechado);

        let mut f = Falso {
            erro_em: Some(4),
            ..Default::default()
        };
        let r = jogar(&mut f);
        assert_eq!(r.partidas[0].fim, FimReal::Erro);
        assert!(r.texto().contains("NullReference"));

        let mut f = Falso {
            vence_em: Some(3),
            ..Default::default()
        };
        assert!(jogar(&mut f).ok());
        assert!(!RelatorioReal::default().ok());
    }

    #[test]
    fn mesma_semente_mesmas_entradas() {
        let (mut a, mut b) = (Falso::default(), Falso::default());
        jogar(&mut a);
        jogar(&mut b);
        assert_eq!(a.apertos, b.apertos);
    }
}
