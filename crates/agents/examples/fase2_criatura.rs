//! Entrega da Fase 2: "a criatura aprendendo a andar em terreno que vira lama com chuva".
//!
//! 1. Monta um pool de mundos da cena `criatura_lama` (chuva e lama ligadas), um por fio, no
//!    perfil de treino (carne do corpo mais espaçada, ~3× mais barata no sim-core atual) e mede a
//!    vazão (passos por segundo somados).
//! 2. Treina a política (rede 32 neurônios) com a neuroevolução nativa: cada indivíduo é um
//!    episódio de `segundos_treino` restaurado do snapshot base, em paralelo. No modo `residual`
//!    (padrão) a ação corrige o controlador de marcha feito à mão (`bodies::GaitController`:
//!    trote por cinemática inversa; ação zero = ele mesmo): velocidade, frequência e altura do
//!    passo e somas aos alvos das articulações de cada perna. Fase 1 (metade das gerações): só a
//!    correção em malha aberta (os vieses da saída); fase 2: a rede inteira, com mutação pequena,
//!    a partir da melhor da fase 1. Imprime a curva por geração e grava checkpoints retomáveis
//!    (`--retomar`) e a melhor política em ONNX.
//! 3. Avalia na cena completa (a carne fina da cena), lado a lado: a política treinada e o
//!    controlador de marcha feito à mão (ação zero), por `segundos_avaliacao`; mostra a lama
//!    aumentando com a chuva e grava o replay da melhor criatura.
//!
//! `cargo run -p agents --release --example fase2_criatura -- [gerações] [residual|cpg|musculos]
//!  [segundos_treino] [segundos_avaliacao] [--retomar] [--so-avaliar] [--so-aberta]
//!  [--perfil-completo] [--solo-cena]` (`--perfil-completo` treina na carne fina da cena;
//!  `--so-aberta` pula a fase 2; `--solo-cena` usa o solo da cena, de grãos de 0,2 m numa camada
//!  de 0,4 m em que a criatura afunda até a barriga — o padrão troca por grãos de 0,1 m numa
//!  camada de 0,1 m, ver `CorpoEnvConfig::solo`).
//!
//! Saídas: `exemplos/criatura/politicas/criatura.onnx` (a política que o projeto de exemplo usa) e,
//! em `target/a-ai/politicas/`, `criatura_checkpoint_*.json` e `criatura_melhor.evreplay`.

use agents::corpo::ModoAcao;
use agents::envs::{CorpoEnv, CorpoEnvConfig};
use agents::{
    Activation, AgentEnv, EpisodeBuffers, Mlp, MlpShape, MutationConfig, Population,
    PopulationConfig, Selection, run_episode,
};
use sim_core::DetRng;
use std::path::PathBuf;
use std::time::Instant;
use world::{BodyControl, ReplayRecorder};

fn pasta_saida() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-ai"))
        .join("politicas")
}

fn arg<T: std::str::FromStr>(pos: usize, padrao: T) -> T {
    std::env::args()
        .filter(|a| !a.starts_with("--"))
        .nth(pos)
        .and_then(|a| a.parse().ok())
        .unwrap_or(padrao)
}

fn flag(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

/// A política com os vieses de saída dados; `realimentacao = false` zera os pesos da última
/// camada (saída constante: o CPG em malha aberta).
fn com_vies(base: &Mlp, vies: &[f32], realimentacao: bool) -> Mlp {
    let mut m = base.clone();
    let ad = m.outputs();
    let ultima = m.layers().last().map_or(0, |l| l.inputs * l.outputs);
    let n = m.num_params();
    let p = m.params_mut();
    if !realimentacao {
        p[n - ad - ultima..n - ad].iter_mut().for_each(|w| *w = 0.0);
    }
    for (b, v) in p[n - ad..].iter_mut().zip(vies) {
        *b = *v;
    }
    m
}

/// Política inicial: saída quase zero (no modo CPG = trote padrão do bodies).
fn politica_inicial(obs: usize, act: usize) -> Result<Mlp, Box<dyn std::error::Error>> {
    let mut rng = DetRng::new(2026);
    let mut m = Mlp::with_hidden(
        obs,
        &[32],
        act,
        Activation::Tanh,
        Activation::Tanh,
        &mut rng,
    )?;
    let n = m.num_params();
    let saida = act * 32 + act;
    for p in &mut m.params_mut()[n - saida..] {
        *p *= 0.1;
    }
    Ok(m)
}

/// Uma geração avaliando os indivíduos sem nota em lotes do tamanho do pool (`EnvPool::evaluate`:
/// com mais episódios simultâneos que mundos, o rayon aninha episódios e trava). `mapa` monta a
/// política de cada indivíduo (na fase 1, a rede com os vieses do indivíduo). Os episódios do
/// modo residual não dependem do `seed`.
fn evoluir(
    pop: &mut Population,
    pool: &agents::pool::EnvPool<CorpoEnv>,
    mapa: impl Fn(&Mlp) -> Mlp,
) -> agents::GenerationStats {
    let pend: Vec<Mlp> = pop
        .individuals()
        .iter()
        .filter(|i| i.fitness.is_none())
        .map(|i| i.mlp.clone())
        .collect();
    let politicas: Vec<Mlp> = pend.iter().map(&mapa).collect();
    let rets = pool.evaluate(&politicas, pop.eval_seed(pop.generation()));
    let notas: Vec<(Vec<f32>, f32)> = pend
        .iter()
        .zip(rets)
        .map(|(m, r)| (m.params().to_vec(), r))
        .collect();
    pop.evolve(|m: &Mlp, _| {
        notas
            .iter()
            .find(|(p, _)| p.as_slice() == m.params())
            .map_or(f32::NEG_INFINITY, |x| x.1)
    })
}

/// Pasta das políticas do projeto de exemplo da criatura.
fn pasta_exemplo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../exemplos/criatura/politicas")
}

/// Um episódio longo com relatório a cada 2 s; grava replay se pedido. Sem política: no modo
/// residual, a ação zero (o controlador de marcha à mão, pelo mesmo caminho da política); nos
/// outros modos, o controle `marcha` da extensão de corpos.
fn avaliar(
    env: &mut CorpoEnv,
    politica: Option<&Mlp>,
    rotulo: &str,
    replay: Option<&std::path::Path>,
) -> Result<(f32, bool, String), Box<dyn std::error::Error>> {
    let mut obs = vec![0.0; env.observation_spec().len()];
    env.reset_into(0, &mut obs);
    let residual = env.config().corpo.modo == ModoAcao::Residual;
    if politica.is_none() && !residual {
        let entidade = env.config().entidade.clone();
        env.world_mut().set_body_control(
            &entidade,
            BodyControl::Marcha {
                padrao: bodies::GaitPattern::Auto,
                velocidade: 1.0,
            },
        );
    }
    let mut gravador = match replay {
        Some(_) => Some(ReplayRecorder::start(env.world(), true, 60)?),
        None => None,
    };
    let ad = env.action_spec().len();
    let mut unit = vec![0.0; ad];
    let mut acao = vec![0.0; ad];
    let mut scratch = agents::Scratch::default();
    let passos = env.max_steps();
    let por_2s = (2.0 / env.world().sim.config.dt).round() as u32;
    let mut linhas = String::new();
    let t = Instant::now();
    let mut caiu = false;
    for k in 1..=passos {
        if politica.is_some() || residual {
            match politica {
                Some(p) => {
                    p.forward(&obs, &mut unit, &mut scratch);
                    env.action_spec().from_unit(&unit, &mut acao);
                }
                None => {
                    unit.iter_mut().for_each(|u| *u = 0.0);
                    env.action_spec().from_unit(&unit, &mut acao);
                }
            }
            let passo = env.world().sim.step_index;
            let ev = env.apply_action(&acao)?;
            if let Some(g) = gravador.as_mut() {
                g.record(passo, ev);
            }
            let r = env.advance(&mut obs);
            caiu |= r.terminated;
        } else {
            env.world_mut().step();
        }
        if let Some(g) = gravador.as_mut() {
            g.after_step(env.world());
        }
        if k % por_2s == 0 || k == passos {
            let w = env.world();
            linhas += &format!(
                "  [{rotulo}] t {:5.1} s | andou {:+6.2} m (lateral {:+5.2}) | lama {:4} | terra {:4} | água {:3} | chuva {:5.1} mm | {:.0} ms/passo\n",
                w.sim.time,
                env.distance(),
                env.lateral(),
                env.count_material("lama"),
                env.count_material("terra"),
                env.count_material("agua"),
                w.climate.stats.chuva_mm,
                t.elapsed().as_secs_f64() * 1000.0 / k as f64
            );
        }
    }
    if let (Some(g), Some(caminho)) = (gravador, replay) {
        let r = g.finish(env.world());
        let bytes = r.save(caminho)?;
        linhas += &format!(
            "  [{rotulo}] replay gravado em {} ({} passos, {} bytes, {} entradas)\n",
            caminho.display(),
            r.cabecalho.passos,
            bytes,
            r.dados.entradas.len()
        );
    }
    Ok((env.distance(), caiu, linhas))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let geracoes: u32 = arg(1, 30);
    let modo = std::env::args()
        .filter(|a| !a.starts_with("--"))
        .nth(2)
        .and_then(|m| ModoAcao::from_nome(&m))
        .unwrap_or(ModoAcao::Residual);
    let seg_treino: f32 = arg(3, 6.0);
    let seg_avaliacao: f32 = arg(4, 18.0);
    let fios = rayon::current_num_threads();
    let saida = pasta_saida();
    std::fs::create_dir_all(&saida)?;
    std::fs::create_dir_all(pasta_exemplo())?;
    let onnx = pasta_exemplo().join("criatura.onnx");
    let checkpoint = saida.join(format!("criatura_checkpoint_{}.json", modo.nome()));

    // solo: o da cena (grãos de 0,2 m numa camada de 0,4 m, em que a criatura de 0,5 m afunda até
    // a barriga) ou, por padrão, grãos de 0,1 m numa camada de 0,1 m (mesmo número de partículas)
    let solo = if flag("--solo-cena") {
        None
    } else {
        Some((0.1, 0.1))
    };
    let mut treino = CorpoEnvConfig::criatura();
    treino.solo = solo;
    if !flag("--perfil-completo") {
        treino.espacamento_carne = Some(0.08);
    }
    treino.segundos = seg_treino;
    treino.corpo.modo = modo;

    let t = Instant::now();
    let pool = CorpoEnv::pool(treino.clone(), fios)?;
    let (od, ad) = pool.with_env(0, |e| (e.observation_spec().len(), e.action_spec().len()));
    println!(
        "pool: {} mundos da cena criatura_lama ({}) em {:.1} s; observação {od}, ação {ad} ({})",
        pool.len(),
        if treino.espacamento_carne.is_some() {
            "perfil de treino: carne a 0,08 m"
        } else {
            "perfil completo: carne da cena"
        },
        t.elapsed().as_secs_f64(),
        modo.nome()
    );

    let base = politica_inicial(od, ad)?;

    // vazão do pool: um episódio da política inicial em cada mundo
    let t = Instant::now();
    let rets = pool.evaluate(&vec![base.clone(); pool.len()], 1);
    let parede = t.elapsed().as_secs_f64();
    let passos_ep = (seg_treino / (1.0 / 60.0)).round() as f64;
    println!(
        "vazão: {} episódios de {seg_treino} s em {parede:.1} s → {:.0} passos/s somados ({:.1}× o tempo real), {:.0} ms por passo de mundo; retorno da política inicial {:.2}",
        pool.len(),
        passos_ep * pool.len() as f64 / parede,
        passos_ep * pool.len() as f64 / parede / 60.0,
        parede * 1000.0 / passos_ep,
        rets[0]
    );

    let config = |sigma: f32| PopulationConfig {
        size: fios.max(8),
        elitism: 2,
        selection: Selection::Truncation { fraction: 0.25 },
        mutation: MutationConfig {
            sigma,
            rate: 1.0,
            adaptive: false,
            ..MutationConfig::default()
        },
        ..PopulationConfig::default()
    };
    let linha = |fase: &str, s: &agents::GenerationStats, seg: f64| {
        println!(
            "{fase:>9} {:4} | {:7.2} ({:+5.2}) | {:7.2} | {:7.2} | {:6.1}",
            s.generation,
            s.best,
            s.best / treino.peso_avanco,
            s.mean,
            s.median,
            seg
        );
    };
    let n_aberto = (geracoes / 2).clamp(1, geracoes.max(1));
    let ck_aberto = saida.join(format!("criatura_checkpoint_aberto_{}.json", modo.nome()));
    let mut melhor: Option<(Mlp, f32)> = None;
    if !flag("--so-avaliar") {
        println!(
            "\ntreino: população {}, episódios de {seg_treino} s (recompensa ≈ 10 × metros − energia − queda)\n\
             fase 1 ({n_aberto} gerações): só a modulação do CPG em malha aberta ({ad} valores)\n\
             fase 2 ({} gerações): a rede inteira (realimentação dos sensores), mutação pequena",
            fios.max(8),
            geracoes - n_aberto
        );
        println!("     fase ger. | melhor  (≈ m) | média   | mediana | s/geração");
        let retomar2 = flag("--retomar") && checkpoint.is_file() && !flag("--so-aberta");
        let vies = if retomar2 {
            None
        } else {
            let mut p1 = if flag("--retomar") && ck_aberto.is_file() {
                Population::load_checkpoint(&ck_aberto)?
            } else {
                let zero = Mlp::zeros(MlpShape::new(&[1, ad], &[Activation::Linear])?);
                Population::from_mlps(config(0.25), vec![zero], 7)?
            };
            for _ in p1.generation()..n_aberto {
                let t = Instant::now();
                let s = evoluir(&mut p1, &pool, |px: &Mlp| {
                    com_vies(&base, &px.params()[ad..], false)
                });
                linha("aberta", &s, t.elapsed().as_secs_f64());
                p1.save_checkpoint(&ck_aberto)?;
                if let Some(c) = p1.champion() {
                    let m = com_vies(&base, &c.mlp.params()[ad..], false);
                    agents::politicas::save_policy(&onnx, &m, &treino.corpo)?;
                }
            }
            p1.champion()
                .map(|c| (c.mlp.params()[ad..].to_vec(), c.fitness))
        };
        let mut pop = if retomar2 {
            let p = Population::load_checkpoint(&checkpoint)?;
            println!("retomando a fase 2 na geração {}", p.generation());
            p
        } else {
            let (v, f) = vies.clone().unwrap_or((vec![0.0; ad], f32::NEG_INFINITY));
            melhor = Some((com_vies(&base, &v, false), f));
            Population::from_mlps(config(0.03), vec![com_vies(&base, &v, true)], 9)?
        };
        let fim2 = if flag("--so-aberta") {
            pop.generation()
        } else {
            geracoes.saturating_sub(n_aberto)
        };
        for _ in pop.generation()..fim2 {
            let t = Instant::now();
            let s = evoluir(&mut pop, &pool, |m: &Mlp| m.clone());
            linha("feedback", &s, t.elapsed().as_secs_f64());
            pop.save_checkpoint(&checkpoint)?;
            if let Some(c) = pop.champion() {
                agents::politicas::save_policy(&onnx, &c.mlp, &treino.corpo)?;
            }
        }
        if let Some(c) = pop.champion()
            && melhor.as_ref().is_none_or(|m| c.fitness >= m.1)
        {
            melhor = Some((c.mlp.clone(), c.fitness));
        }
    }
    let campeao = match melhor {
        Some((m, f)) => {
            println!(
                "melhor política: retorno {f:.2} (≈ {:+.2} m em {seg_treino} s)",
                f / treino.peso_avanco
            );
            m
        }
        None => agents::politicas::load_policy(&onnx)?.0,
    };
    agents::politicas::save_policy(&onnx, &campeao, &treino.corpo)?;
    println!("\npolítica gravada em {}", onnx.display());

    // Avaliação na cena completa: política × controlador à mão (em paralelo), e a política no
    // perfil de treino.
    println!(
        "\navaliação por {seg_avaliacao} s (chuva e lama ligadas; cena completa = carne fina da cena):"
    );
    let mut completo = CorpoEnvConfig::criatura();
    completo.solo = solo;
    completo.segundos = seg_avaliacao;
    completo.corpo.modo = modo;
    let mut perfil_treino = treino.clone();
    perfil_treino.segundos = seg_avaliacao;
    let replay = saida.join("criatura_melhor.evreplay");
    let tarefas: Vec<(&str, CorpoEnvConfig, bool)> = vec![
        ("política, cena completa", completo.clone(), true),
        ("à mão, cena completa", completo, false),
        ("política, perfil de treino", perfil_treino, true),
    ];
    let resultados: Vec<Result<(f32, bool, String), String>> = {
        use rayon::prelude::*;
        tarefas
            .par_iter()
            .map(|(rotulo, cfg, usa)| {
                let mut env = CorpoEnv::new(cfg.clone()).map_err(|e| e.to_string())?;
                let rp = (*usa && rotulo.contains("completa")).then_some(replay.as_path());
                avaliar(&mut env, usa.then_some(&campeao), rotulo, rp).map_err(|e| e.to_string())
            })
            .collect()
    };
    let mut resumo = Vec::new();
    for ((rotulo, _, _), r) in tarefas.iter().zip(resultados) {
        let (d, caiu, linhas) = r?;
        print!("{linhas}");
        resumo.push(format!(
            "{rotulo}: {d:+.2} m{}",
            if caiu { " (caiu)" } else { "" }
        ));
    }
    println!("\nresumo: {}", resumo.join(" | "));

    // determinismo: o mesmo episódio de treino duas vezes no mesmo ambiente
    let (a, b) = pool.with_env(0, |e| {
        let mut buf = EpisodeBuffers::default();
        let a = run_episode(e, &campeao, 5, Some(60), &mut buf).total_reward;
        let b = run_episode(e, &campeao, 5, Some(60), &mut buf).total_reward;
        (a, b)
    });
    println!(
        "determinismo (60 passos duas vezes, mesmo mundo): {a:.6} e {b:.6} → {}",
        if a == b { "idênticos" } else { "DIFERENTES" }
    );
    Ok(())
}
