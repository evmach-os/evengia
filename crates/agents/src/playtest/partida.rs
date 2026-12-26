//! Uma partida: mundo próprio (do estado inicial comum ou da cena com a semente da partida),
//! agente, gravação do replay e telemetria (trajeto, mortes, paradas, objetivos, rota).

use super::agente::Agente;
use super::mundo::{self, Base};
use super::{ErroPlaytest, Estrategia, PlaytestConfig, SalvarReplays};
use game::{GameRules, JogoNoMundo, Outcome, StatusObjetivo};
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, Dim, Vec3};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use world::{Replay, ReplayRecorder, Value, World};

/// Como a partida terminou.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FimPartida {
    /// Vitória (id da condição e motivo).
    Venceu {
        /// Condição de vitória.
        id: String,
        /// Motivo/título.
        motivo: String,
    },
    /// Derrota (id da condição e motivo).
    Perdeu {
        /// Condição de derrota.
        id: String,
        /// Motivo/título.
        motivo: String,
    },
    /// O tempo máximo do teste acabou sem resultado.
    TempoEsgotado,
    /// Cancelada antes do fim.
    Cancelada,
    /// Erro ao montar ou rodar a partida.
    Erro(String),
}

impl FimPartida {
    /// Texto curto (`venceu`, `perdeu`, `tempo esgotado`, `cancelada`, `erro`).
    pub fn nome(&self) -> &'static str {
        match self {
            FimPartida::Venceu { .. } => "venceu",
            FimPartida::Perdeu { .. } => "perdeu",
            FimPartida::TempoEsgotado => "tempo esgotado",
            FimPartida::Cancelada => "cancelada",
            FimPartida::Erro(_) => "erro",
        }
    }
}

/// Morte do jogador numa partida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Morte {
    /// Onde.
    pub posicao: Vec3,
    /// Quando, s.
    pub tempo_s: f64,
    /// Causa (`vida`, `mundo`...).
    pub causa: String,
}

/// Resultado de uma partida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultadoPartida {
    /// Índice da partida.
    pub indice: usize,
    /// Semente da partida.
    pub seed: u64,
    /// Estratégia do agente.
    pub estrategia: Estrategia,
    /// Como terminou.
    pub fim: FimPartida,
    /// Tempo de jogo, s.
    pub tempo_s: f64,
    /// Passos simulados.
    pub passos: u64,
    /// Objetivos concluídos e quando, s.
    pub objetivos: Vec<(String, f64)>,
    /// Objetivo obrigatório ativo no fim (onde travou, se não venceu).
    pub ultimo_objetivo: Option<String>,
    /// Meta do agente no fim (o que ele tentava quando a partida acabou).
    pub meta_final: Option<String>,
    /// Posição do jogador no fim.
    pub posicao_final: Vec3,
    /// Mortes.
    pub mortes: Vec<Morte>,
    /// Paradas: posição e segundos parado ali (só trechos de 2 s ou mais).
    pub paradas: Vec<(Vec3, f32)>,
    /// Trajeto (uma amostra a cada meio segundo).
    pub trajeto: Vec<Vec3>,
    /// Rota: interações, gatilhos e escolhas de diálogo, em ordem.
    pub rota: Vec<String>,
    /// Erros de jogo (`game.error`) vistos.
    pub erros_jogo: Vec<String>,
    /// Maior tempo seguido parado, s.
    pub parado_max_s: f64,
    /// Por que a partida é problemática (vazio = não é).
    pub problemas: Vec<String>,
    /// Replay gravado (relativo ao projeto quando está dentro dele).
    pub replay: Option<PathBuf>,
    /// Hash final do mundo (o mesmo que o replay confere).
    pub hash_final: u64,
    /// Tempo de parede gasto simulando o mundo, s (medida; não entra na partida).
    pub segundos_mundo: f64,
    /// Tempo de parede gasto nas decisões do agente, s (medida).
    pub segundos_agente: f64,
}

/// Semente da partida `i` a partir da semente do teste.
pub fn semente_partida(seed: u64, i: usize) -> u64 {
    DetRng::new(seed).fork(i as u64).next_u64()
}

fn relativo(raiz: &Path, p: &Path) -> PathBuf {
    match p.strip_prefix(raiz) {
        Ok(r) => PathBuf::from(r.to_string_lossy().replace('\\', "/")),
        Err(_) => p.to_path_buf(),
    }
}

/// Resultado vazio da partida `i` (cancelada antes de começar).
pub(crate) fn jogar_cancelada(base: &Base, cfg: &PlaytestConfig, i: usize) -> ResultadoPartida {
    ResultadoPartida {
        indice: i,
        seed: semente_partida(cfg.seed, i),
        estrategia: cfg.estrategias[i % cfg.estrategias.len().max(1)],
        fim: FimPartida::Cancelada,
        tempo_s: 0.0,
        passos: 0,
        objetivos: Vec::new(),
        ultimo_objetivo: None,
        meta_final: None,
        posicao_final: base.inicio,
        mortes: Vec::new(),
        paradas: Vec::new(),
        trajeto: Vec::new(),
        rota: Vec::new(),
        erros_jogo: Vec::new(),
        parado_max_s: 0.0,
        problemas: Vec::new(),
        replay: None,
        hash_final: 0,
        segundos_mundo: 0.0,
        segundos_agente: 0.0,
    }
}

/// Joga a partida `i` (ver o módulo).
pub(crate) fn jogar(
    base: &Base,
    cfg: &PlaytestConfig,
    i: usize,
    cancelar: &AtomicBool,
    forcar_replay: bool,
) -> (ResultadoPartida, Option<Replay>) {
    let mut r = jogar_cancelada(base, cfg, i);
    r.fim = FimPartida::TempoEsgotado;
    let (seed, estrategia) = (r.seed, r.estrategia);
    let mundo = if cfg.variar_seed_mundo {
        mundo::montar_mundo(&base.raiz, base.cena.clone(), &base.cena_rel, Some(seed)).map(
            |mut w| {
                w.step_n(cfg.passos_aquecimento);
                w
            },
        )
    } else {
        mundo::mundo_do_snapshot(base)
    };
    let mut w = match mundo {
        Ok(w) => w,
        Err(e) => {
            r.fim = FimPartida::Erro(e.to_string());
            r.problemas.push(format!("erro ao montar o mundo: {e}"));
            return (r, None);
        }
    };
    match rodar(
        base,
        cfg,
        &mut w,
        &mut r,
        estrategia,
        seed,
        cancelar,
        forcar_replay,
    ) {
        Ok(rep) => (r, rep),
        Err(e) => {
            r.fim = FimPartida::Erro(e.to_string());
            r.problemas.push(format!("erro: {e}"));
            (r, None)
        }
    }
}

/// Grava o replay de uma partida na pasta dada e anota o caminho (relativo ao projeto quando
/// cabe) no resultado.
pub(crate) fn salvar_replay(
    base: &Base,
    pasta: &Path,
    r: &mut ResultadoPartida,
    replay: &Replay,
) -> Result<(), ErroPlaytest> {
    let arquivo = pasta.join(format!(
        "partida_{:03}_{}.evreplay",
        r.indice,
        r.estrategia.nome()
    ));
    replay
        .save(&arquivo)
        .map_err(|e| ErroPlaytest::Io(format!("{}: {e}", arquivo.display())))?;
    r.replay = Some(relativo(&base.raiz, &arquivo));
    Ok(())
}

fn rodar(
    base: &Base,
    cfg: &PlaytestConfig,
    w: &mut World<GameRules>,
    r: &mut ResultadoPartida,
    estrategia: Estrategia,
    seed: u64,
    cancelar: &AtomicBool,
    forcar_replay: bool,
) -> Result<Option<Replay>, ErroPlaytest> {
    let j = base.jogador.clone();
    let dt = w.sim.config.dt as f64;
    let passos_max = (cfg.tempo_max_s / dt).ceil().max(1.0) as u64;
    let por_decisao = cfg.passos_por_decisao.max(1) as u64;
    let mut rec = ReplayRecorder::start(w, true, cfg.intervalo_verificacao.max(1))
        .map_err(|e| ErroPlaytest::Mundo(e.to_string()))?;
    let mut agente = Agente::new(
        base,
        estrategia,
        seed ^ 0x6167_656e_7465,
        dt * por_decisao as f64,
    );
    let passo0 = w.sim.step_index;
    let mut passo_max_visto = passo0;
    let mut feitos: u64 = 0;
    let mut ultima_pos = w.entity_position(&j).unwrap_or(base.inicio);
    let mut ref_parada = ultima_pos;
    let mut parado_s = 0.0f64;
    let mut prox_amostra = 0.0f64;
    let mut prox_parada = 1.0f64;
    let mut erros = std::collections::BTreeSet::new();
    let dim = base.dim;
    let plano = |a: Vec3, b: Vec3| {
        if dim == Dim::D3 {
            ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
        } else {
            ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
        }
    };
    let fechar_parada = |r: &mut ResultadoPartida, p: Vec3, s: f64| {
        if s >= 2.0 {
            r.paradas.push((p, s as f32));
        }
        if s > r.parado_max_s {
            r.parado_max_s = s;
        }
    };
    while feitos < passos_max {
        if cancelar.load(Ordering::Relaxed) {
            r.fim = FimPartida::Cancelada;
            break;
        }
        let t = feitos as f64 * dt;
        if feitos.is_multiple_of(por_decisao) {
            let t_ag = Instant::now();
            let entradas = agente.decidir(w, t);
            r.segundos_agente += t_ag.elapsed().as_secs_f64();
            for e in entradas {
                let passo = w.sim.step_index;
                match w.apply_input(&e) {
                    Ok(()) => rec.record(passo, e),
                    Err(x) => {
                        erros.insert(format!("entrada recusada: {x}"));
                    }
                }
            }
        }
        let t_mundo = Instant::now();
        w.step();
        r.segundos_mundo += t_mundo.elapsed().as_secs_f64();
        feitos += 1;
        rec.after_step(w);
        passo_max_visto = passo_max_visto.max(w.sim.step_index);
        agente.observar(&w.events);
        let t = feitos as f64 * dt;
        let pos = w.entity_position(&j).unwrap_or(ultima_pos);
        for ev in &w.events {
            match ev.tipo.as_str() {
                "entity.died" if ev.origem == j => {
                    r.mortes.push(Morte {
                        posicao: ultima_pos,
                        tempo_s: t,
                        causa: ev
                            .dados
                            .get("causa")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    });
                    agente.morreu();
                }
                "objective.done" => r.objetivos.push((ev.origem.clone(), t)),
                "interaction" if ev.origem == j => {
                    let id = ev
                        .dados
                        .get("interacao")
                        .and_then(Value::as_str)
                        .unwrap_or(&ev.alvo)
                        .to_string();
                    r.rota.push(id);
                }
                "trigger.enter" if ev.alvo == j => {
                    let g = format!("→{}", ev.origem);
                    if r.rota.last() != Some(&g) {
                        r.rota.push(g);
                    }
                }
                "dialog.choice" => {
                    let txt = ev
                        .dados
                        .get("texto")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    r.rota.push(format!("\"{txt}\""));
                }
                "game.error" => {
                    let m = ev
                        .dados
                        .get("mensagem")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    erros.insert(format!("{}: {m}", ev.origem));
                }
                _ => {}
            }
        }
        if t >= prox_amostra {
            r.trajeto.push(pos);
            prox_amostra += 0.5;
        }
        if t >= prox_parada {
            prox_parada += 1.0;
            let vivo = w.entities.get(&j).is_some_and(|e| e.vivo);
            let conversando = w.dialog().is_some();
            if vivo
                && !conversando
                && estrategia != Estrategia::Passivo
                && plano(pos, ref_parada) < 0.2
            {
                parado_s += 1.0;
            } else {
                fechar_parada(r, ref_parada, parado_s);
                parado_s = 0.0;
                ref_parada = pos;
            }
        }
        ultima_pos = pos;
        match w.outcome() {
            Outcome::Jogando => {}
            Outcome::Venceu(f) => {
                r.fim = FimPartida::Venceu {
                    id: f.id,
                    motivo: f.motivo,
                };
                break;
            }
            Outcome::Perdeu(f) => {
                r.fim = FimPartida::Perdeu {
                    id: f.id,
                    motivo: f.motivo,
                };
                break;
            }
        }
    }
    fechar_parada(r, ref_parada, parado_s);
    // Se o mundo voltou no tempo dentro de um passo e a partida acabou num passo já visto, o
    // replay pararia cedo demais: completa com passos sem entrada até passar do maior passo.
    let mut extra = 0;
    while w.sim.step_index <= passo_max_visto
        && w.sim.step_index != passo0 + feitos
        && extra < 100_000
    {
        w.step();
        rec.after_step(w);
        extra += 1;
    }
    r.tempo_s = feitos as f64 * dt;
    r.passos = feitos;
    r.posicao_final = ultima_pos;
    r.erros_jogo = erros.into_iter().collect();
    let objs = w.objectives();
    r.ultimo_objetivo = objs
        .iter()
        .find(|o| !o.opcional && o.status == StatusObjetivo::Active)
        .or_else(|| objs.iter().find(|o| o.status == StatusObjetivo::Active))
        .map(|o| o.id.clone());
    r.hash_final = w.state_hash();
    r.meta_final = agente.meta_atual();
    // Problemas.
    match &r.fim {
        FimPartida::Perdeu { id, motivo } => r.problemas.push(format!("perdeu: {motivo} ({id})")),
        FimPartida::TempoEsgotado => r.problemas.push(format!(
            "tempo esgotado ({:.0} s) com '{}' ativo",
            cfg.tempo_max_s,
            r.ultimo_objetivo.as_deref().unwrap_or("nenhum objetivo")
        )),
        _ => {}
    }
    if !r.mortes.is_empty() {
        r.problemas
            .push(format!("morreu {} vez(es)", r.mortes.len()));
    }
    if r.parado_max_s >= cfg.parado_minimo_s {
        r.problemas.push(format!(
            "ficou {:.0} s parado no mesmo lugar",
            r.parado_max_s
        ));
    }
    if !r.erros_jogo.is_empty() {
        r.problemas
            .push(format!("{} erro(s) de jogo", r.erros_jogo.len()));
    }
    // O replay fica na memória: quem chama decide o que gravar (as problemáticas só se sabem
    // depois de todas as partidas, como as vitórias lentas demais).
    let guardar = forcar_replay || cfg.salvar_replays != SalvarReplays::Nenhum;
    if guardar && r.fim != FimPartida::Cancelada {
        return Ok(Some(rec.finish(w)));
    }
    Ok(None)
}
