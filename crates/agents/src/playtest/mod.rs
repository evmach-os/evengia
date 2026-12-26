//! Teste automático de fases (*playtest*): agentes jogam uma fase em modo headless, muitas
//! vezes em paralelo, e geram um relatório — se a fase pode ser vencida, onde os agentes
//! travam, quanto tempo levam, onde morrem ou ficam parados e quais caminhos usam.
//!
//! - **Agente jogador por objetivos** ([`Estrategia`]): lê os objetivos ativos, as condições, as
//!   interações, os gatilhos e os diálogos do `game`, escolhe metas (ir até um gatilho ou uma
//!   entidade, pegar item, interagir, falar e escolher a opção de diálogo que produz o que
//!   falta, evitar perigos), navega pelo `nav` com o [`nav::AgentProfile`] do teste e joga com
//!   as ações nomeadas `andar`, `pular` e `interagir`, as mesmas do jogador humano. Exploração
//!   com sorteio pela semente da partida e estratégias variadas (curioso, direto, cauteloso,
//!   aleatório, passivo e imprudente — este procura os perigos para provar as derrotas) para
//!   cobrir caminhos.
//! - **Execução paralela headless**: um pool `rayon` próprio (uma partida por vez em cada fio,
//!   mundos independentes clonados do estado inicial comum, ou montados da cena com a semente
//!   de cada partida); resultados em ordem fixa. Cada partida grava o seu replay `.evreplay`
//!   (com o estado inicial junto), salvo para as partidas problemáticas: abre no editor com
//!   `Engine::play_replay` e reproduz com o mesmo hash ([`verificar_replay`]).
//! - **Relatório** ([`RelatorioPlaytest`]): % de vitórias e derrotas, tempo até vencer (média,
//!   mediana, p90), causas de derrota, objetivos alcançados, onde trava (último objetivo
//!   ativo + posição), mapas de calor de mortes, de posições paradas e dos caminhos (grade 2D
//!   sobre o mundo + PNG com o chão navegável ao fundo), rotas mais usadas e as partidas
//!   problemáticas com o caminho do replay.
//! - **Análise estática combinada** ([`AnaliseEstatica`]): a análise lógica do `game`
//!   (`analyze_world`) mais a navegação: cada região, entidade e alvo de interação de que um
//!   objetivo precisa é conferido no campo de navegação a partir do início do jogador; o
//!   bloqueio aponta o objetivo exato, o motivo (item nunca dado, gatilho inalcançável, água
//!   funda, obstáculo...) e onde.
//!
//! - **No jogo de verdade** ([`real`]): um robô no `evengia-runtime`, para erros de C#, quedas,
//!   congelamentos e menus sem saída.
//!
//! Determinismo: a partida `i` usa a semente `semente_partida(seed, i)`; a mesma configuração
//! dá as mesmas partidas, com qualquer quantidade de fios.
//!
//! ```no_run
//! use agents::playtest::{PlaytestConfig, executar};
//! let mut cfg = PlaytestConfig::new("meu_projeto");
//! cfg.cena = Some("cenas/fase1.scene.ron".into());
//! cfg.partidas = 128;
//! let rel = executar(&cfg)?;
//! println!("{}", rel.texto());
//! # Ok::<(), agents::playtest::ErroPlaytest>(())
//! ```

mod agente;
mod calor;
mod conhecimento;
mod estatico;
mod mundo;
mod partida;
pub mod real;
mod relatorio;
pub mod roteiro;

pub use calor::{FundoNavegacao, Janela, MapaCalor, PontoQuente, TipoChao};
pub use estatico::{AlvoNavegacao, AnaliseEstatica, Bloqueio, OrigemBloqueio};
pub use partida::{FimPartida, Morte, ResultadoPartida, semente_partida};
pub use relatorio::{
    ArquivosRelatorio, Estatistica, PartidaProblematica, RelatorioPlaytest, ResumoEstrategia,
    ResumoObjetivo, Travamento, Veredito,
};

use game::GameRules;
use nav::AgentProfile;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use world::Scene;

/// Pasta padrão dos testes, relativa ao projeto.
pub const PASTA_PLAYTEST: &str = ".evengia/playtest";

/// Estratégia do agente.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Estrategia {
    /// Faz o que falta, mas também os opcionais, tenta opções de diálogo novas e explora.
    Curioso,
    /// Vai direto ao que falta pelo caminho mais curto; tenta em linha reta o que não tem
    /// caminho.
    Direto,
    /// Como o direto, mas evita volumes perigosos e água mais rasa; nunca tenta sem caminho.
    Cauteloso,
    /// Escolhe metas e opções ao acaso e explora bastante.
    Aleatorio,
    /// Não faz nada (só responde diálogos): mostra derrotas por tempo e perigos que vêm até o
    /// jogador.
    Passivo,
    /// Vai de propósito para os volumes perigosos (dano, morte, derrota), em linha reta: prova
    /// que as derrotas por perigo e por mortes acontecem. Sem perigos, joga como o direto.
    Imprudente,
}

impl Estrategia {
    /// Nome estável.
    pub fn nome(self) -> &'static str {
        match self {
            Estrategia::Curioso => "curioso",
            Estrategia::Direto => "direto",
            Estrategia::Cauteloso => "cauteloso",
            Estrategia::Aleatorio => "aleatorio",
            Estrategia::Passivo => "passivo",
            Estrategia::Imprudente => "imprudente",
        }
    }

    /// As quatro que jogam (padrão do teste).
    pub fn padrao() -> Vec<Estrategia> {
        vec![
            Estrategia::Curioso,
            Estrategia::Direto,
            Estrategia::Cauteloso,
            Estrategia::Aleatorio,
        ]
    }
}

/// Quais replays gravar em disco (todas as partidas gravam em memória).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SalvarReplays {
    /// Nenhum.
    Nenhum,
    /// Só os das partidas problemáticas (derrota, tempo esgotado, morte, parada longa, erro,
    /// vitória lenta demais). As partidas guardam o replay na memória até o relatório.
    #[default]
    Problematicas,
    /// Todos.
    Todas,
}

/// Configuração do teste.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaytestConfig {
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Cena, relativa ao projeto (`None` = a inicial do manifesto).
    pub cena: Option<String>,
    /// Cena em memória (no lugar do arquivo; o caminho `cena` continua sendo o nome dela).
    #[serde(skip)]
    pub cena_em_memoria: Option<Scene<GameRules>>,
    /// Partidas (o critério da fase pede ao menos 100).
    pub partidas: usize,
    /// Tempo máximo de jogo por partida, s.
    pub tempo_max_s: f64,
    /// Estratégias, em rodízio pelas partidas.
    pub estrategias: Vec<Estrategia>,
    /// Semente do teste (a de cada partida deriva dela).
    pub seed: u64,
    /// Semente do mundo no estado inicial comum (`None` = a da cena).
    pub seed_mundo: Option<u64>,
    /// Cada partida monta o mundo da cena com a própria semente (cobre o que o prefab sorteia;
    /// mais lento) em vez de clonar o estado inicial comum.
    pub variar_seed_mundo: bool,
    /// Passos simulados antes do estado inicial (assentar a cena).
    pub passos_aquecimento: u32,
    /// Perfil de navegação do jogador.
    pub perfil: AgentProfile,
    /// Jogador (`None` = o da cena).
    pub jogador: Option<String>,
    /// Passos entre decisões do agente.
    pub passos_por_decisao: u32,
    /// Lado da célula dos mapas de calor, m.
    pub celula_calor: f32,
    /// Parada seguida a partir da qual a partida é problemática, s.
    pub parado_minimo_s: f64,
    /// Replays gravados em disco.
    pub salvar_replays: SalvarReplays,
    /// Passos entre hashes de verificação dos replays.
    pub intervalo_verificacao: u32,
    /// Pasta de saída (`None` = `<projeto>/.evengia/playtest/<cena>-<semente>`).
    pub pasta_saida: Option<PathBuf>,
    /// Fios (0 = todos os núcleos).
    pub threads: usize,
    /// Grava os PNGs dos mapas de calor.
    pub gerar_png: bool,
}

impl Default for PlaytestConfig {
    fn default() -> Self {
        Self {
            projeto: PathBuf::new(),
            cena: None,
            cena_em_memoria: None,
            partidas: 128,
            tempo_max_s: 120.0,
            estrategias: Estrategia::padrao(),
            seed: 1,
            seed_mundo: None,
            variar_seed_mundo: false,
            passos_aquecimento: 0,
            perfil: AgentProfile::humano(),
            jogador: None,
            passos_por_decisao: 6,
            celula_calor: 1.0,
            parado_minimo_s: 8.0,
            salvar_replays: SalvarReplays::Problematicas,
            intervalo_verificacao: 30,
            pasta_saida: None,
            threads: 0,
            gerar_png: true,
        }
    }
}

impl PlaytestConfig {
    /// Configuração padrão para o projeto (cena inicial, 128 partidas de até 120 s).
    pub fn new(projeto: impl Into<PathBuf>) -> Self {
        Self {
            projeto: projeto.into(),
            ..Self::default()
        }
    }

    fn validar(&self) -> Result<(), ErroPlaytest> {
        if self.partidas == 0 {
            return Err(ErroPlaytest::Config("pelo menos 1 partida".into()));
        }
        if !(self.tempo_max_s.is_finite() && self.tempo_max_s > 0.0) {
            return Err(ErroPlaytest::Config(format!(
                "tempo máximo inválido: {}",
                self.tempo_max_s
            )));
        }
        if self.estrategias.is_empty() {
            return Err(ErroPlaytest::Config("nenhuma estratégia".into()));
        }
        Ok(())
    }

    /// Pasta de saída efetiva.
    pub fn pasta(&self) -> PathBuf {
        match &self.pasta_saida {
            Some(p) => p.clone(),
            None => {
                let nome = self
                    .cena
                    .as_deref()
                    .map(|c| {
                        Path::new(c)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(c)
                            .trim_end_matches(".scene.ron")
                            .to_string()
                    })
                    .unwrap_or_else(|| "cena_inicial".into());
                PASTA_PLAYTEST
                    .split('/')
                    .fold(self.projeto.clone(), |p, c| p.join(c))
                    .join(format!("{nome}-{}", self.seed))
            }
        }
    }
}

/// Erros do teste.
#[derive(Debug, thiserror::Error)]
pub enum ErroPlaytest {
    /// Configuração inválida.
    #[error("configuração do teste inválida: {0}")]
    Config(String),
    /// Projeto ou cena.
    #[error("projeto/cena: {0}")]
    Projeto(String),
    /// Montagem ou passo do mundo.
    #[error("mundo: {0}")]
    Mundo(String),
    /// Sem jogador.
    #[error("jogador: {0}")]
    Jogador(String),
    /// Campo de navegação.
    #[error("navegação: {0}")]
    Navegacao(String),
    /// Arquivos.
    #[error("arquivo: {0}")]
    Io(String),
    /// Engine da `api` (reprodução de replay).
    #[error("engine: {0}")]
    Engine(String),
}

/// Acompanhamento e cancelamento de um teste em andamento.
#[derive(Clone, Default)]
pub struct Controle {
    /// Pedido de cancelamento (as partidas em curso param na próxima decisão).
    pub cancelar: Arc<AtomicBool>,
    /// Partidas terminadas.
    pub feitas: Arc<AtomicUsize>,
    /// Chamado ao fim de cada partida (de qualquer fio).
    pub ao_terminar: Option<Arc<dyn Fn(&ResultadoPartida) + Send + Sync>>,
}

impl std::fmt::Debug for Controle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Controle")
            .field("cancelar", &self.cancelar.load(Ordering::Relaxed))
            .field("feitas", &self.feitas.load(Ordering::Relaxed))
            .finish()
    }
}

/// Roda o teste (ver o módulo).
pub fn executar(cfg: &PlaytestConfig) -> Result<RelatorioPlaytest, ErroPlaytest> {
    executar_com(cfg, &Controle::default())
}

fn pool(threads: usize) -> Result<rayon::ThreadPool, ErroPlaytest> {
    let n = if threads == 0 {
        // O pool global do rayon respeita RAYON_NUM_THREADS.
        rayon::current_num_threads()
    } else {
        threads
    };
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(|i| format!("evengia-playtest-{i}"))
        .build()
        .map_err(|e| ErroPlaytest::Config(format!("pool de fios: {e}")))
}

/// Roda o teste com acompanhamento e cancelamento.
pub fn executar_com(
    cfg: &PlaytestConfig,
    ctl: &Controle,
) -> Result<RelatorioPlaytest, ErroPlaytest> {
    cfg.validar()?;
    let t0 = Instant::now();
    let base = mundo::preparar(cfg)?;
    let pasta = cfg.pasta();
    let replays = pasta.join("replays");
    std::fs::create_dir_all(&replays)
        .map_err(|e| ErroPlaytest::Io(format!("{}: {e}", replays.display())))?;
    tracing::info!(
        "playtest: {} partidas de '{}' ({} fios), análise estática: vitória {}",
        cfg.partidas,
        base.cena_rel,
        if cfg.threads == 0 {
            "todos os".to_string()
        } else {
            cfg.threads.to_string()
        },
        if base.analise.vitoria_alcancavel {
            "alcançável"
        } else {
            "INALCANÇÁVEL"
        }
    );
    let p = pool(cfg.threads)?;
    let partidas: Vec<(ResultadoPartida, Option<world::Replay>)> = p.install(|| {
        (0..cfg.partidas)
            .into_par_iter()
            .map(|i| {
                if ctl.cancelar.load(Ordering::Relaxed) {
                    return (partida::jogar_cancelada(&base, cfg, i), None);
                }
                let (r, rep) = partida::jogar(&base, cfg, i, &ctl.cancelar, false);
                ctl.feitas.fetch_add(1, Ordering::Relaxed);
                if let Some(f) = &ctl.ao_terminar {
                    f(&r);
                }
                (r, rep)
            })
            .collect()
    });
    let (resultados, gravados): (Vec<ResultadoPartida>, Vec<Option<world::Replay>>) =
        partidas.into_iter().unzip();
    let mut rel = relatorio::montar(cfg, &base, resultados, t0.elapsed().as_secs_f64(), &pasta);
    // Replays em disco: os das partidas problemáticas (ou todos, conforme a configuração).
    let problematicas: std::collections::BTreeSet<usize> =
        rel.problematicas.iter().map(|p| p.indice).collect();
    for (k, rep) in gravados.iter().enumerate() {
        let Some(rep) = rep else {
            continue;
        };
        let salvar = match cfg.salvar_replays {
            SalvarReplays::Nenhum => false,
            SalvarReplays::Problematicas => problematicas.contains(&k),
            SalvarReplays::Todas => true,
        };
        if salvar && let Some(r) = rel.resultados.get_mut(k) {
            partida::salvar_replay(&base, &replays, r, rep)?;
            let caminho = r.replay.clone();
            if let Some(p) = rel.problematicas.iter_mut().find(|p| p.indice == k) {
                p.replay = caminho;
            }
        }
    }
    rel.arquivos.replays = Some(replays);
    rel.salvar(&base, cfg.gerar_png)?;
    rel.duracao_s = t0.elapsed().as_secs_f64();
    Ok(rel)
}

/// Só a análise estática combinada (regras + navegação), sem jogar partidas.
pub fn analisar_cena(cfg: &PlaytestConfig) -> Result<AnaliseEstatica, ErroPlaytest> {
    Ok(mundo::preparar(cfg)?.analise)
}

/// Joga uma partida só (a `indice` do teste, com a mesma semente), gravando o replay em disco.
/// Serve para reabrir uma partida do relatório ou investigar uma estratégia.
pub fn jogar_uma(cfg: &PlaytestConfig, indice: usize) -> Result<ResultadoPartida, ErroPlaytest> {
    cfg.validar()?;
    let base = mundo::preparar(cfg)?;
    let replays = cfg.pasta().join("replays");
    std::fs::create_dir_all(&replays)
        .map_err(|e| ErroPlaytest::Io(format!("{}: {e}", replays.display())))?;
    let (mut r, rep) = partida::jogar(&base, cfg, indice, &AtomicBool::new(false), true);
    if let Some(rep) = rep {
        partida::salvar_replay(&base, &replays, &mut r, &rep)?;
    }
    Ok(r)
}

/// Resultado de reabrir um replay numa engine nova.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerificacaoReplay {
    /// Replay.
    pub caminho: PathBuf,
    /// Cena do replay.
    pub cena: String,
    /// Passos reproduzidos.
    pub passos: u64,
    /// Hashes intermediários conferidos.
    pub verificacoes: u32,
    /// Hash final gravado.
    pub hash_gravado: u64,
    /// Hash final obtido.
    pub hash_obtido: u64,
    /// Reprodução idêntica.
    pub identico: bool,
    /// Divergência (texto), se houve.
    pub divergencia: Option<String>,
    /// Tempo de parede da reprodução, s.
    pub segundos: f64,
}

/// Reabre um replay (caminho relativo ao projeto) numa [`api::Engine`] headless nova, como o
/// editor faz, reproduz e confere o hash final.
pub fn verificar_replay(projeto: &Path, replay: &Path) -> Result<VerificacaoReplay, ErroPlaytest> {
    let abs = if replay.is_absolute() {
        replay.to_path_buf()
    } else {
        projeto.join(replay)
    };
    let gravado = world::Replay::load(&abs)
        .map_err(|e| ErroPlaytest::Io(format!("{}: {e}", abs.display())))?;
    let cena = gravado.cabecalho.cena_caminho.clone();
    let mut ecfg = api::EngineConfig::new(projeto, api::EngineMode::Headless);
    ecfg.scripts = api::ScriptHostMode::Off;
    if !cena.is_empty() {
        ecfg.cena = Some(cena.clone());
    }
    let mut e = api::Engine::open(ecfg).map_err(|e| ErroPlaytest::Engine(e.to_string()))?;
    let rel = replay.to_string_lossy().replace('\\', "/");
    let t0 = Instant::now();
    let out = e
        .play_replay(&rel)
        .map_err(|x| ErroPlaytest::Engine(x.to_string()))?;
    let segundos = t0.elapsed().as_secs_f64();
    e.close();
    Ok(VerificacaoReplay {
        caminho: out.info.caminho,
        cena,
        passos: out.relatorio.passos,
        verificacoes: out.relatorio.verificacoes,
        hash_gravado: gravado.cabecalho.hash_final,
        hash_obtido: out.relatorio.hash_final,
        identico: out.relatorio.ok() && out.relatorio.hash_final == gravado.cabecalho.hash_final,
        divergencia: (!out.relatorio.ok()).then(|| out.relatorio.resumo()),
        segundos,
    })
}
