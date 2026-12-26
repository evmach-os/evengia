//! Partidas automáticas (`testes/*.partida.ron` de cada modelo de jogo): uma sequência de
//! intenções — ir, lutar, interagir, comprar, pilotar — que o tocador cumpre olhando o estado do
//! jogo a cada passo, em vez de teclas em quadros fixos. Assim ela continua valendo quando um
//! número da fase muda. As entradas são as mesmas ações e comandos do jogador.
//!
//! ```ron
//! (
//!     version: 1,
//!     cena: Some("cenas/fase1.scene.ron"),     // ausente = a inicial do projeto
//!     espera: Vitoria,
//!     limite_s: 300.0,
//!     passos: [
//!         Ir(entidade: Some("chave"), distancia: 1.0),
//!         Interagir(),
//!         Lutar(tag: "inimigo", distancia: 8.0, ate: "count_alive(\"inimigo\") == 0"),
//!         Comando(tipo: "jogo.fabricar", dados: {"receita": "tocha"}),
//!         Conferir(condicao: "has(\"jogador\", \"tocha\")"),
//!         Esperar(condicao: "objectives_done()"),
//!     ],
//! )
//! ```

use crate::sessao::Sessao;
use anyhow::{Context as _, anyhow, bail};
use game::Outcome;
use glam::{Vec2, Vec3};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use world::{InputEvent, Value, ValueMap};

/// Versão do formato.
pub const VERSAO_PARTIDA: u32 = 1;

fn trinta() -> f64 {
    30.0
}

fn um() -> f32 {
    1.0
}

fn uma() -> u32 {
    1
}

/// Fim esperado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Fim {
    /// A fase é vencida.
    Vitoria,
    /// A fase é perdida.
    Derrota,
}

/// Um passo da partida.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum Passo {
    /// Vai a uma entidade ou a um ponto pela navegação.
    Ir {
        /// Entidade de destino.
        #[serde(default)]
        entidade: Option<String>,
        /// Ponto de destino.
        #[serde(default)]
        ponto: Option<Vec3>,
        /// Distância de chegada, m.
        #[serde(default = "um")]
        distancia: f32,
        /// Tempo máximo, s.
        #[serde(default = "trinta")]
        limite_s: f64,
        /// Falhar não encerra o teste (caminho que um inimigo pode interromper).
        #[serde(default)]
        opcional: bool,
    },
    /// Anda em linha reta, sem navegação (plataforma, 2D).
    Andar {
        /// Destino.
        ponto: Vec3,
        /// Distância de chegada, m.
        #[serde(default = "um")]
        distancia: f32,
        /// Tempo máximo, s.
        #[serde(default = "trinta")]
        limite_s: f64,
    },
    /// Aperta e solta uma ação.
    Acao {
        /// Ação.
        nome: String,
        /// Valor.
        #[serde(default = "um")]
        valor: f32,
        /// Eixo.
        #[serde(default)]
        eixo: Vec2,
        /// Tempo apertada, s (0 = um passo).
        #[serde(default)]
        segundos: f64,
    },
    /// Interage com o que estiver mais perto, ou com uma interação e alvo dados.
    Interagir {
        /// Interação.
        #[serde(default)]
        id: Option<String>,
        /// Alvo.
        #[serde(default)]
        alvo: Option<String>,
    },
    /// Conduz o diálogo ativo.
    Conversar {
        /// Índice de cada escolha.
        #[serde(default)]
        escolhas: Vec<usize>,
    },
    /// Persegue e ataca a entidade viva mais próxima com a etiqueta até a condição valer.
    Lutar {
        /// Etiqueta dos inimigos.
        tag: String,
        /// Distância de ataque, m.
        distancia: f32,
        /// Condição de término.
        ate: String,
        /// Tempo máximo, s.
        #[serde(default = "trinta")]
        limite_s: f64,
    },
    /// Comando `jogo.*` do jogador (fabricar, comprar, construir, usar item...).
    Comando {
        /// Tipo.
        tipo: String,
        /// Alvo.
        #[serde(default)]
        alvo: String,
        /// Dados.
        #[serde(default)]
        dados: ValueMap,
        /// Quantas vezes.
        #[serde(default = "uma")]
        vezes: u32,
    },
    /// Liga o piloto automático do jogador numa corrida.
    Pilotar {
        /// Corrida.
        corrida: String,
        /// Habilidade, 0..1.
        habilidade: f32,
    },
    /// Espera uma condição.
    Esperar {
        /// Condição.
        condicao: String,
        /// Tempo máximo, s.
        #[serde(default = "trinta")]
        limite_s: f64,
    },
    /// Deixa passar um tempo.
    Rodar {
        /// Tempo, s.
        segundos: f64,
    },
    /// Falha se a condição for falsa.
    Conferir {
        /// Condição.
        condicao: String,
    },
}

/// Arquivo de partida.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Partida {
    /// Versão do formato.
    pub version: u32,
    /// Cena (ausente = a inicial do projeto).
    #[serde(default)]
    pub cena: Option<String>,
    /// Fim esperado.
    pub espera: Fim,
    /// Tempo simulado máximo, s.
    pub limite_s: f64,
    /// Passos.
    pub passos: Vec<Passo>,
}

impl Partida {
    /// Lê de texto RON.
    pub fn de_texto(texto: &str) -> anyhow::Result<Self> {
        let p: Partida = world::format::ron_options()
            .from_str(texto)
            .map_err(|e| anyhow!("partida inválida: {e}"))?;
        if p.version != VERSAO_PARTIDA {
            bail!("versão {} de partida não suportada", p.version);
        }
        for c in p.condicoes() {
            game::compile(c).map_err(|e| anyhow!("condição '{c}': {e}"))?;
        }
        Ok(p)
    }

    /// Lê de um arquivo.
    pub fn carregar(caminho: &Path) -> anyhow::Result<Self> {
        let texto = std::fs::read_to_string(caminho)
            .with_context(|| format!("lendo {}", caminho.display()))?;
        Self::de_texto(&texto).with_context(|| caminho.display().to_string())
    }

    fn condicoes(&self) -> Vec<&str> {
        self.passos
            .iter()
            .filter_map(|p| match p {
                Passo::Lutar { ate: c, .. }
                | Passo::Esperar { condicao: c, .. }
                | Passo::Conferir { condicao: c } => Some(c.as_str()),
                _ => None,
            })
            .collect()
    }
}

/// Partidas de um projeto, em ordem de nome.
pub fn partidas_do_projeto(raiz: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(raiz.join("testes")) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".partida.ron"))
        .collect();
    v.sort();
    v
}

fn jogando(s: &Sessao) -> bool {
    s.engine.outcome().jogando() && !s.cancelada()
}

fn jogador(s: &Sessao) -> anyhow::Result<String> {
    game::regiao::jogador_id(s.engine.world()).ok_or_else(|| anyhow!("a cena não tem jogador"))
}

fn aplicar(s: &mut Sessao, e: InputEvent) -> anyhow::Result<()> {
    s.engine.apply_input(e).map_err(|e| anyhow!("{e}"))
}

/// Entidade viva mais próxima do jogador com a etiqueta.
fn mais_perto(s: &Sessao, eu: Vec3, tag: &str) -> Option<(String, Vec3)> {
    let w = s.engine.world();
    w.entities
        .values()
        .filter(|e| e.vivo && e.tags.iter().any(|t| t == tag))
        .filter_map(|e| w.entity_position(&e.id).map(|p| (e.id.clone(), p)))
        .min_by(|a, b| a.1.distance(eu).total_cmp(&b.1.distance(eu)))
}

fn lutar(
    s: &mut Sessao,
    tag: &str,
    distancia: f32,
    ate: &str,
    limite_s: f64,
) -> anyhow::Result<()> {
    let fim = s.tempo() + limite_s;
    let mut ordem = 0.0;
    let mut andando = false;
    while jogando(s) && !s.cond(ate) {
        if s.tempo() > fim {
            bail!("a luta não terminou em {limite_s} s ({ate})");
        }
        let eu = jogador(s)?;
        let Some(p) = s.pos(&eu) else {
            bail!("o jogador sumiu");
        };
        let Some((alvo, q)) = mais_perto(s, p, tag) else {
            s.passo();
            continue;
        };
        if q.distance(p) > distancia {
            if s.tempo() >= ordem {
                ordem = s.tempo() + 0.5;
                andando = true;
                let mut params = ValueMap::new();
                params.insert("destino".into(), Value::Vec3(q));
                params.insert("distancia".into(), Value::Float(f64::from(distancia) * 0.8));
                aplicar(
                    s,
                    InputEvent::Acao {
                        entidade: eu.clone(),
                        acao: "andar_ate".into(),
                        valor: 1.0,
                        eixo: Vec2::ZERO,
                        params,
                    },
                )?;
            }
        } else {
            if andando {
                andando = false;
                let params = [("parar".to_string(), Value::Bool(true))].into();
                aplicar(
                    s,
                    InputEvent::Acao {
                        entidade: eu.clone(),
                        acao: "andar_ate".into(),
                        valor: 1.0,
                        eixo: Vec2::ZERO,
                        params,
                    },
                )?;
            }
            aplicar(s, game::comandos::atacar(&eu, &alvo))?;
        }
        s.passo();
    }
    Ok(())
}

fn dar(s: &mut Sessao, p: &Passo) -> anyhow::Result<()> {
    let eu = jogador(s)?;
    match p {
        Passo::Ir {
            entidade,
            ponto,
            distancia,
            limite_s,
            opcional,
        } => {
            let destino = match (entidade, ponto) {
                (Some(e), _) => s
                    .pos(e)
                    .ok_or_else(|| anyhow!("a entidade '{e}' não está no mundo"))?,
                (None, Some(p)) => *p,
                (None, None) => bail!("'Ir' sem entidade nem ponto"),
            };
            let chegou = s.navegar_ate(&eu, destino, *distancia, *limite_s)?;
            if !chegou && !opcional && jogando(s) {
                bail!("não chegou a {destino} (parou em {:?})", s.pos(&eu));
            }
        }
        Passo::Andar {
            ponto,
            distancia,
            limite_s,
        } => {
            if !s.andar_ate(&eu, *ponto, *distancia, *limite_s)? && jogando(s) {
                bail!("não andou até {ponto} (parou em {:?})", s.pos(&eu));
            }
        }
        Passo::Acao {
            nome,
            valor,
            eixo,
            segundos,
        } => {
            s.acao(&eu, nome, *valor, *eixo);
            s.passo();
            if *segundos > 0.0 {
                s.rodar(*segundos);
            }
            s.acao(&eu, nome, 0.0, Vec2::ZERO);
            s.passo();
        }
        Passo::Interagir { id: None, .. } => {
            if s.interagir(&eu).is_none() {
                bail!("nada para interagir em {:?}", s.pos(&eu));
            }
        }
        Passo::Interagir { id: Some(id), alvo } => {
            s.engine
                .interact(&eu, id, alvo.as_deref())
                .map_err(|e| anyhow!("interação '{id}': {e}"))?;
            s.passo();
        }
        Passo::Conversar { escolhas } => {
            s.conduzir_dialogo(escolhas, 60.0);
        }
        Passo::Lutar {
            tag,
            distancia,
            ate,
            limite_s,
        } => lutar(s, tag, *distancia, ate, *limite_s)?,
        Passo::Comando {
            tipo,
            alvo,
            dados,
            vezes,
        } => {
            for _ in 0..*vezes {
                let e = InputEvent::Jogo {
                    tipo: tipo.clone(),
                    origem: eu.clone(),
                    alvo: alvo.clone(),
                    dados: dados.clone(),
                };
                aplicar(s, e)?;
                s.passo();
            }
        }
        Passo::Pilotar {
            corrida,
            habilidade,
        } => {
            aplicar(s, game::comandos::piloto(corrida, &eu, Some(*habilidade)))?;
            s.passo();
        }
        Passo::Esperar { condicao, limite_s } => {
            let fim = s.tempo() + limite_s;
            while jogando(s) && !s.cond(condicao) {
                if s.tempo() > fim {
                    bail!("'{condicao}' não aconteceu em {limite_s} s");
                }
                s.passo();
            }
        }
        Passo::Rodar { segundos } => s.rodar(*segundos),
        Passo::Conferir { condicao } => {
            if !s.cond(condicao) {
                bail!("'{condicao}' é falso (objetivos: {})", s.objetivos());
            }
        }
    }
    Ok(())
}

/// Joga uma partida do começo ao fim. Erro = um passo falhou ou o fim não foi o esperado.
pub fn jogar(raiz: &Path, partida: &Partida) -> anyhow::Result<Sessao> {
    jogar_ate(raiz, partida, None)
}

/// Joga a partida e devolve por onde o jogador passou: um ponto a cada quarto de segundo de jogo.
pub fn jogar_trilha(raiz: &Path, partida: &Partida) -> anyhow::Result<Vec<Vec3>> {
    let mut s = Sessao::abrir(raiz, partida.cena.as_deref())?;
    s.trilha = Some(Vec::new());
    jogar_na(s, partida).map(|s| s.trilha.unwrap_or_default())
}

/// Como [`jogar`], com um sinal para interromper no meio.
pub fn jogar_ate(
    raiz: &Path,
    partida: &Partida,
    parar: Option<Arc<AtomicBool>>,
) -> anyhow::Result<Sessao> {
    let mut s = Sessao::abrir(raiz, partida.cena.as_deref())?;
    s.parar = parar;
    jogar_na(s, partida)
}

fn jogar_na(mut s: Sessao, partida: &Partida) -> anyhow::Result<Sessao> {
    s.imprimir = false;
    s.passo();
    for (i, p) in partida.passos.iter().enumerate() {
        if !jogando(&s) {
            break;
        }
        if s.tempo() > partida.limite_s {
            bail!(
                "o limite de {} s acabou no passo {}",
                partida.limite_s,
                i + 1
            );
        }
        dar(&mut s, p)
            .with_context(|| format!("passo {} ({p:?}), t = {:.1} s", i + 1, s.tempo()))?;
    }
    while jogando(&s) && s.tempo() < partida.limite_s {
        s.passo();
    }
    if s.cancelada() {
        bail!("interrompida");
    }
    let certo = matches!(
        (s.engine.outcome(), partida.espera),
        (Outcome::Venceu(_), Fim::Vitoria) | (Outcome::Perdeu(_), Fim::Derrota)
    );
    if !certo {
        bail!(
            "esperava {:?}, terminou em {} (objetivos: {})",
            partida.espera,
            s.resultado(),
            s.objetivos()
        );
    }
    Ok(s)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_todos_os_passos_e_recusa_condicao_errada() {
        let p = Partida::de_texto(
            r#"(version: 1, espera: Vitoria, limite_s: 10.0, passos: [
                Ir(entidade: Some("a")), Andar(ponto: (1.0, 0.0, 0.0)),
                Acao(nome: "pular"), Interagir(), Conversar(escolhas: [1]),
                Lutar(tag: "x", distancia: 2.0, ate: "time() > 1"),
                Comando(tipo: "jogo.fabricar", dados: {"receita": "tocha"}),
                Pilotar(corrida: "gp", habilidade: 1.0),
                Esperar(condicao: "true"), Rodar(segundos: 1.0), Conferir(condicao: "true"),
            ])"#,
        )
        .expect("partida");
        assert_eq!(p.passos.len(), 11);
        let ruim = r#"(version: 1, espera: Derrota, limite_s: 1.0,
            passos: [Conferir(condicao: "nada(")])"#;
        assert!(Partida::de_texto(ruim).is_err());
    }
}
