//! Critério de pronto da v1.0: "um humano importado do MPFB com músculos do OpenSim, andando por
//! controlador treinado".
//!
//! O corpo vem de `{"osim": humano_corpo.osim, "mhm": humano.mhm}` (altura, massa e carne do
//! humano do MPFB; esqueleto e 14 músculos de Thelen do OpenSim: pelve, pernas e tronco do
//! gait2392 2D). A política (rede de 32 neurônios) modula um CPG de duas pernas: fase 1 (um terço
//! das gerações) só a modulação em malha aberta; fase 2 a rede inteira, com realimentação. A ajuda
//! externa (só na orientação da pelve, sem empurrar o centro de massa) começa em 1 e, na fase 2,
//! cai 0,2 cada vez que o melhor indivíduo anda a meta sem cair (currículo). O modelo do OpenSim é sagital (sem abdução
//! do quadril), então sem nenhuma ajuda ele não tem como se equilibrar de lado: o relatório diz
//! quanto de ajuda restou.
//!
//! `cargo run -p agents --release --example humano_anda -- [gerações] [segundos] [--retomar]`
//!
//! Saídas em `target/a-ai/politicas/`: `humano.onnx`, `humano_checkpoint.json` (população + nível
//! de ajuda, retomável com `--retomar`).

use agents::envs::{CorpoEnv, CorpoEnvConfig};
use agents::{
    Activation, AgentEnv, Mlp, MlpShape, MutationConfig, Population, PopulationConfig, Selection,
};
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::path::PathBuf;
use std::time::Instant;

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

/// Checkpoint: população e nível de ajuda do currículo.
#[derive(Serialize, Deserialize)]
struct Checkpoint {
    ajuda: f32,
    populacao: String,
    historico: Vec<(u32, f32, f32, f32)>,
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

/// Um episódio com a política: (distância, caiu, passos do pé no chão, ms por passo).
fn avaliar(env: &mut CorpoEnv, p: &Mlp) -> (f32, bool, usize, f64) {
    let mut obs = vec![0.0; env.observation_spec().len()];
    env.reset_into(0, &mut obs);
    let ad = env.action_spec().len();
    let (mut unit, mut acao) = (vec![0.0; ad], vec![0.0; ad]);
    let mut s = agents::Scratch::default();
    let mut pisadas = 0;
    let t = Instant::now();
    let mut n = 0;
    loop {
        p.forward(&obs, &mut unit, &mut s);
        env.action_spec().from_unit(&unit, &mut acao);
        let r = env.step_into(&acao, &mut obs);
        n += 1;
        pisadas += env
            .world()
            .events
            .iter()
            .filter(|e| e.tipo == "body.step" && e.origem == "humano")
            .count();
        if r.done() {
            return (
                env.distance(),
                r.terminated,
                pisadas,
                t.elapsed().as_secs_f64() * 1000.0 / n as f64,
            );
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let geracoes: u32 = arg(1, 40);
    let segundos: f32 = arg(2, 10.0);
    let meta = 3.0f32;
    let saida = pasta_saida();
    std::fs::create_dir_all(&saida)?;
    let caminho_ckpt = saida.join("humano_checkpoint.json");
    let onnx = saida.join("humano.onnx");
    let fios = rayon::current_num_threads();

    let mut cfg = CorpoEnvConfig::humano();
    cfg.segundos = segundos;
    let t = Instant::now();
    let pool = CorpoEnv::pool(cfg.clone(), fios)?;
    let (od, ad, info) = pool.with_env(0, |e| {
        let w = e.world();
        let i = w.body_info("humano");
        (
            e.observation_spec().len(),
            e.action_spec().len(),
            i.map(|i| {
                format!(
                    "{} ({}), {} ossos, {} músculos [{}], {:.1} kg",
                    i.nome,
                    i.especie,
                    i.ossos.len(),
                    i.musculos.len(),
                    i.musculos.join(", "),
                    i.massa
                )
            })
            .unwrap_or_default(),
        )
    });
    println!(
        "pool: {} mundos em {:.1} s; humano: {info}\nobservação {od}, ação {ad} (CPG de 2 pernas)",
        pool.len(),
        t.elapsed().as_secs_f64()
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
    let (mut ajuda, mut pop, mut historico) = match std::fs::read_to_string(&caminho_ckpt) {
        Ok(txt) if std::env::args().any(|a| a == "--retomar") => {
            let c: Checkpoint = serde_json::from_str(&txt)?;
            println!(
                "retomando: ajuda {:.1}, geração {}",
                c.ajuda,
                c.historico.len()
            );
            (c.ajuda, Population::from_json(&c.populacao)?, c.historico)
        }
        _ => {
            let mut rng = DetRng::new(17);
            let mut base =
                Mlp::with_hidden(od, &[32], ad, Activation::Tanh, Activation::Tanh, &mut rng)?;
            let n = base.num_params();
            for p in &mut base.params_mut()[n - (32 * ad + ad)..] {
                *p *= 0.1;
            }
            // fase 1: o CPG em malha aberta (os vieses da saída), com a ajuda inteira
            pool.for_each(|e| e.set_assist(1.0));
            let n_aberto = (geracoes / 3).max(1);
            let zero = Mlp::zeros(MlpShape::new(&[1, ad], &[Activation::Linear])?);
            let mut p1 = Population::from_mlps(config(0.25), vec![zero], 7)?;
            println!(
                "\nfase 1: {n_aberto} gerações só da modulação do CPG em malha aberta ({ad} valores), ajuda 1,0"
            );
            for _ in 0..n_aberto {
                let t = Instant::now();
                let s = p1.evolve(|px: &Mlp, seed| {
                    pool.episode_return(&com_vies(&base, &px.params()[ad..], false), seed)
                });
                println!(
                    "  aberta {:3} | melhor {:7.2} ({:+5.2} m) | média {:7.2} | {:5.1} s",
                    s.generation,
                    s.best,
                    s.best / cfg.peso_avanco,
                    s.mean,
                    t.elapsed().as_secs_f64()
                );
            }
            let vies = p1
                .champion()
                .map(|c| c.mlp.params()[ad..].to_vec())
                .unwrap_or_else(|| vec![0.0; ad]);
            let inicio = com_vies(&base, &vies, true);
            (
                1.0,
                Population::from_mlps(config(0.03), vec![inicio], 11)?,
                Vec::new(),
            )
        }
    };
    pool.for_each(|e| e.set_assist(ajuda));

    println!(
        "\ntreino: população {}, episódios de {segundos} s; meta {meta} m sem cair (aí a ajuda cai 0,2)",
        pop.config().size
    );
    println!("geração | ajuda | melhor (≈ m) | média   | s/geração");
    let t_total = Instant::now();
    for _ in pop.generation()..geracoes {
        let t = Instant::now();
        let s = pop.evolve(|m: &Mlp, seed| pool.episode_return(m, seed));
        println!(
            "{:7} | {:5.1} | {:6.2} ({:+5.2}) | {:7.2} | {:6.1}",
            s.generation,
            ajuda,
            s.best,
            s.best / cfg.peso_avanco,
            s.mean,
            t.elapsed().as_secs_f64()
        );
        historico.push((s.generation, ajuda, s.best, s.mean));
        // currículo: a elite anda a meta sem cair → menos ajuda
        let elite = pop.individuals()[0].mlp.clone();
        let (d, caiu, _, _) = pool.with_env(0, |e| avaliar(e, &elite));
        if !caiu && d >= meta && ajuda > 0.0 {
            ajuda = (ajuda - 0.2).max(0.0);
            pool.for_each(|e| e.set_assist(ajuda));
            println!("        elite andou {d:.2} m sem cair → ajuda agora {ajuda:.1}");
        }
        let c = Checkpoint {
            ajuda,
            populacao: pop.to_json()?,
            historico: historico.clone(),
        };
        std::fs::write(&caminho_ckpt, serde_json::to_string(&c)?)?;
    }
    println!("treino: {:.1} min", t_total.elapsed().as_secs_f64() / 60.0);

    // a melhor política no nível de ajuda final e sem ajuda nenhuma
    let elite = pop.individuals()[0].mlp.clone();
    let mut corpo = cfg.corpo.clone();
    corpo.ajuda = ajuda;
    agents::politicas::save_policy(&onnx, &elite, &corpo)?;
    println!(
        "\npolítica gravada em {} (ajuda {:.1})",
        onnx.display(),
        ajuda
    );
    for a in [ajuda, 0.0] {
        let (d, caiu, pisadas, ms) = pool.with_env(0, |e| {
            e.set_assist(a);
            avaliar(e, &elite)
        });
        println!(
            "avaliação {segundos} s com ajuda {a:.1}: andou {d:+.2} m ({:.2} m/s), {pisadas} pisadas, {}; {ms:.1} ms/passo",
            d / segundos,
            if caiu { "CAIU" } else { "sem cair" }
        );
    }
    Ok(())
}
