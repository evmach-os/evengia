//! Os trabalhos de cada tipo de experimento (rodam no fio de fundo do gerenciador).

use super::{ConfigEras, ConfigEs, ConfigNeuro, ErroExperimento, Relator, TipoExperimento};
use crate::env::mean_return;
use crate::envs;
use crate::es::EvolutionStrategy;
use crate::neuro::Population;
use crate::playtest::{self, Controle, PlaytestConfig, ResultadoPartida};
use crate::policy::{Activation, Mlp};
use serde_json::json;
use sim_core::DetRng;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Confere a configuração antes de abrir o fio.
pub(super) fn validar(tipo: &TipoExperimento, projeto: &Path) -> Result<(), ErroExperimento> {
    let amb = |nome: &str| {
        if envs::registered().iter().any(|n| n == nome) {
            Ok(())
        } else {
            Err(ErroExperimento::Config(format!(
                "ambiente '{nome}' não registrado (há: {})",
                envs::registered().join(", ")
            )))
        }
    };
    match tipo {
        TipoExperimento::Neuroevolucao(c) => {
            amb(&c.ambiente)?;
            if c.geracoes == 0 {
                return Err(ErroExperimento::Config("0 gerações".into()));
            }
        }
        TipoExperimento::Estrategia(c) => {
            amb(&c.ambiente)?;
            if c.iteracoes == 0 {
                return Err(ErroExperimento::Config("0 iterações".into()));
            }
        }
        TipoExperimento::Playtest(c) => {
            if c.partidas == 0 {
                return Err(ErroExperimento::Config("0 partidas".into()));
            }
            if !c.projeto.as_os_str().is_empty() && c.projeto != projeto {
                tracing::info!(
                    "experimento de playtest num projeto diferente do gerenciador: {}",
                    c.projeto.display()
                );
            }
        }
        TipoExperimento::Eras(c) => {
            if !(c.anos_por_bloco.is_finite() && c.anos_por_bloco > 0.0) || c.blocos == 0 {
                return Err(ErroExperimento::Config(
                    "eras precisam de anos por bloco > 0 e ao menos 1 bloco".into(),
                ));
            }
        }
    }
    Ok(())
}

/// Roda o trabalho e devolve o resumo (vai para `resultado.json`).
pub(super) fn rodar(
    tipo: &TipoExperimento,
    projeto: &Path,
    r: &Relator,
) -> Result<serde_json::Value, String> {
    match tipo {
        TipoExperimento::Neuroevolucao(c) => neuro(c, r),
        TipoExperimento::Estrategia(c) => es(c, r),
        TipoExperimento::Playtest(c) => teste(c, projeto, r),
        TipoExperimento::Eras(c) => eras(c, projeto, r),
    }
}

fn modelo(
    ambiente: &str,
    params: &envs::EnvParams,
    ocultas: &[usize],
    seed: u64,
) -> Result<Mlp, String> {
    let env = envs::make(ambiente, params).map_err(|e| e.to_string())?;
    let entradas = env.observation_spec().names.len();
    let saidas = env.action_spec().names.len();
    let mut rng = DetRng::new(seed);
    Mlp::with_hidden(
        entradas,
        ocultas,
        saidas,
        Activation::Tanh,
        Activation::Tanh,
        &mut rng,
    )
    .map_err(|e| e.to_string())
}

fn aptidao(ambiente: &str, params: &envs::EnvParams, episodios: u32, mlp: &Mlp, seed: u64) -> f32 {
    match envs::make(ambiente, params) {
        Ok(mut env) => mean_return(env.as_mut(), mlp, seed, episodios),
        Err(_) => f32::NEG_INFINITY,
    }
}

fn neuro(c: &ConfigNeuro, r: &Relator) -> Result<serde_json::Value, String> {
    let m = modelo(&c.ambiente, &c.params, &c.ocultas, c.seed)?;
    let mut pop = Population::new(c.populacao.clone(), &m, c.seed).map_err(|e| e.to_string())?;
    let art = r.artefatos();
    let t0 = Instant::now();
    let (amb, params, ep) = (c.ambiente.clone(), c.params.clone(), c.episodios.max(1));
    let f = move |mlp: &Mlp, seed: u64| aptidao(&amb, &params, ep, mlp, seed);
    let mut feitas = 0;
    for g in 0..c.geracoes {
        if r.cancelado() {
            break;
        }
        let s = pop.evolve(&f);
        feitas = g + 1;
        r.metrica(serde_json::to_value(&s).unwrap_or_default());
        r.progresso(
            feitas as u64,
            c.geracoes as u64,
            &format!(
                "geração {}: melhor {:.2}, média {:.2}",
                s.generation, s.best, s.mean
            ),
        );
        if c.checkpoint_a_cada > 0 && feitas.is_multiple_of(c.checkpoint_a_cada) {
            pop.save_checkpoint(&art.join("checkpoint.json"))
                .map_err(|e| e.to_string())?;
        }
    }
    pop.save_checkpoint(&art.join("checkpoint.json"))
        .map_err(|e| e.to_string())?;
    let mut resumo = json!({
        "ambiente": c.ambiente,
        "geracoes": feitas,
        "segundos": t0.elapsed().as_secs_f64(),
        "hash_estado": format!("{:016x}", pop.state_hash()),
        "checkpoint": art.join("checkpoint.json"),
    });
    if let Some(h) = pop.history().last() {
        resumo["ultima_geracao"] = serde_json::to_value(h).unwrap_or_default();
    }
    if let Some(ch) = pop.champion() {
        let arq = art.join("campeao.onnx");
        crate::onnx::save(&ch.mlp, &arq).map_err(|e| e.to_string())?;
        resumo["campeao"] = json!({"aptidao": ch.fitness, "geracao": ch.generation, "onnx": arq});
    }
    if let Some(elite) = pop.individuals().first() {
        let arq = art.join("elite.onnx");
        crate::onnx::save(&elite.mlp, &arq).map_err(|e| e.to_string())?;
        resumo["elite_onnx"] = json!(arq);
    }
    Ok(resumo)
}

fn es(c: &ConfigEs, r: &Relator) -> Result<serde_json::Value, String> {
    let m = modelo(&c.ambiente, &c.params, &c.ocultas, c.seed)?;
    let mut es = EvolutionStrategy::new(c.es.clone(), &m, c.seed);
    let art = r.artefatos();
    let t0 = Instant::now();
    let (amb, params, ep) = (c.ambiente.clone(), c.params.clone(), c.episodios.max(1));
    let f = move |mlp: &Mlp, seed: u64| aptidao(&amb, &params, ep, mlp, seed);
    let mut feitas = 0;
    for i in 0..c.iteracoes {
        if r.cancelado() {
            break;
        }
        let s = es.step(&f);
        feitas = i + 1;
        r.metrica(serde_json::to_value(&s).unwrap_or_default());
        r.progresso(
            feitas as u64,
            c.iteracoes as u64,
            &format!(
                "iteração {}: média {:.2}, melhor {:.2}",
                s.iteration, s.mean, s.best
            ),
        );
    }
    let centro = es.policy();
    let arq = art.join("politica.onnx");
    crate::onnx::save(&centro, &arq).map_err(|e| e.to_string())?;
    let mut resumo = json!({
        "ambiente": c.ambiente,
        "iteracoes": feitas,
        "segundos": t0.elapsed().as_secs_f64(),
        "politica_onnx": arq,
    });
    if let Some(h) = es.history().last() {
        resumo["ultima_iteracao"] = serde_json::to_value(h).unwrap_or_default();
    }
    if let Some((melhor, nota)) = es.best() {
        let arq = art.join("melhor.onnx");
        crate::onnx::save(&melhor, &arq).map_err(|e| e.to_string())?;
        resumo["melhor"] = json!({"aptidao": nota, "onnx": arq});
    }
    Ok(resumo)
}

fn teste(c: &PlaytestConfig, projeto: &Path, r: &Relator) -> Result<serde_json::Value, String> {
    let mut cfg = c.clone();
    if cfg.projeto.as_os_str().is_empty() {
        cfg.projeto = projeto.to_path_buf();
    }
    cfg.pasta_saida = Some(r.artefatos().join("playtest"));
    let total = cfg.partidas as u64;
    let rel = r.clone();
    let feitas = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let feitas2 = feitas.clone();
    let ctl = Controle {
        cancelar: r.sinal(),
        feitas: feitas.clone(),
        ao_terminar: Some(Arc::new(move |p: &ResultadoPartida| {
            let n = feitas2.load(Ordering::Relaxed) as u64;
            rel.metrica(json!({
                "partida": p.indice,
                "estrategia": p.estrategia.nome(),
                "fim": p.fim.nome(),
                "tempo_s": p.tempo_s,
                "mortes": p.mortes.len(),
                "objetivos": p.objetivos.len(),
            }));
            rel.progresso(
                n,
                total,
                &format!("partida {} terminou: {}", p.indice, p.fim.nome()),
            );
        })),
    };
    let relat = playtest::executar_com(&cfg, &ctl).map_err(|e| e.to_string())?;
    Ok(json!({
        "cena": relat.cena,
        "partidas": relat.partidas,
        "jogadas": relat.jogadas,
        "cancelado": relat.cancelado,
        "veredito": relat.veredito,
        "venceu_pct": relat.venceu_pct,
        "perdeu_pct": relat.perdeu_pct,
        "tempo_esgotado_pct": relat.tempo_esgotado_pct,
        "tempo_vitoria": relat.tempo_vitoria,
        "causas_derrota": relat.causas_derrota,
        "bloqueios": relat.bloqueios,
        "travamentos": relat.travamentos,
        "problematicas": relat.problematicas.len(),
        "arquivos": relat.arquivos,
        "segundos": relat.duracao_s,
    }))
}

fn eras(c: &ConfigEras, projeto: &Path, r: &Relator) -> Result<serde_json::Value, String> {
    let mut ecfg = api::EngineConfig::new(projeto, api::EngineMode::Headless);
    ecfg.scripts = api::ScriptHostMode::Off;
    ecfg.cena = c.cena.clone();
    ecfg.seed = c.seed;
    let mut e = api::Engine::open(ecfg).map_err(|x| x.to_string())?;
    let id = r
        .artefatos()
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("exp")
        .to_string();
    let art = r.artefatos();
    let t0 = Instant::now();
    let mut feitos = 0u32;
    let mut snapshots = Vec::new();
    for k in 0..c.blocos {
        if r.cancelado() {
            break;
        }
        let ultimo = k + 1 == c.blocos;
        let gravar = ultimo || (c.snapshot_a_cada > 0 && (k + 1).is_multiple_of(c.snapshot_a_cada));
        let nome = format!("{id}-era-{:03}", k + 1);
        let out = e
            .fast_forward(c.anos_por_bloco, gravar.then_some(nome.as_str()))
            .map_err(|x| x.to_string())?;
        feitos = k + 1;
        let mut snap = serde_json::Value::Null;
        if let Some(p) = &out.snapshot {
            let destino = art.join(format!("{nome}.evsnap"));
            if std::fs::copy(p, &destino).is_ok() {
                snapshots.push(destino.clone());
                snap = json!(destino);
            }
        }
        r.metrica(json!({
            "bloco": k + 1,
            "anos": out.relatorio.anos,
            "ano_final": out.relatorio.ano_final,
            "relogio": out.relatorio.relogio,
            "blocos_internos": out.relatorio.blocos,
            "passos_fisica": out.relatorio.passos_fisica,
            "segundos_parede": out.segundos_parede,
            "hash": format!("{:016x}", out.estado.hash),
            "snapshot": snap,
        }));
        r.progresso(
            feitos as u64,
            c.blocos as u64,
            &format!(
                "bloco {}: ano {} ({})",
                k + 1,
                out.relatorio.ano_final,
                out.relatorio.relogio
            ),
        );
    }
    let estado = e.state();
    e.close();
    Ok(json!({
        "blocos": feitos,
        "anos": feitos as f64 * c.anos_por_bloco,
        "anos_mundo": estado.anos_mundo,
        "hash_final": format!("{:016x}", estado.hash),
        "snapshots": snapshots,
        "segundos": t0.elapsed().as_secs_f64(),
    }))
}
