//! Eras com genoma: 100 anos de evolução de uma espécie ("lagarto") do mundo agregado.
//!
//! 1. Abre a cena `mundo_completo` (terreno, árvore, chuva) com seis lagartos de quatro patas
//!    (espécie `lagarto` na população agregada), dois em cada uma de três regiões, cada dupla
//!    com um pasto de grama solta ao lado (a biomassa da região, comida da população agregada:
//!    a população de uma região come só a biomassa dela), e os parâmetros da espécie no
//!    agregado.
//! 2. Cria a população genética (24 genomas em torno do lagarto da cena; política inicial = a
//!    política treinada da criatura, `target/a-ai/politicas/criatura.onnx`, se existir).
//! 3. A cada década: o clima da década é aplicado (pressão de seleção: a temperatura média
//!    anda `tendência` °C por década e as décadas 4 a 6 são secas, com 30% menos umidade —
//!    menos chuva, menos vegetação, menos comida); o mundo avança 10 anos pelo caminho das eras
//!    (clima, biomassa, população agregada); a população genética lê o agregado e faz seleção e
//!    reprodução (frio favorece gordura e tamanho; falta de comida favorece corpo pequeno e
//!    metabolismo baixo); `amostra` indivíduos sobem ao nível ativo (corpo gerado do genoma com
//!    `generate_from_genome`, na cena da criatura), andam, refinam a política com uma ES curta e
//!    o ganho vira cultura; grava um snapshot da era em `target/a-ai/eras/`.
//!
//! `cargo run -p agents --release --example eras_evolucao -- [décadas] [amostra] [a_cada]
//! [tendência]` (`amostra` indivíduos sobem ao nível ativo a cada `a_cada` décadas;
//! `tendência` em °C por década, padrão −1: esfria).

use agents::envs::{CorpoEnv, CorpoEnvConfig, preparar_projeto, projeto_padrao};
use agents::eras_mundo::PopulacaoGenetica;
use agents::{
    Activation, AgentEnv, EpisodeBuffers, EraConfig, EsConfig, GeneLimits, GeneRange, Mlp, refine,
    run_episode,
};
use sim_core::{DetRng, Transform, Vec3};
use std::path::PathBuf;
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

/// Ação da criatura de quatro patas no modo residual (3 globais + 3 por perna).
const ACAO_RESIDUAL: usize = 15;

fn pasta_saida() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-ai"))
}

fn arg<T: std::str::FromStr>(pos: usize, padrao: T) -> T {
    std::env::args()
        .nth(pos)
        .and_then(|a| a.parse().ok())
        .unwrap_or(padrao)
}

fn lagarto_def(seed: i64) -> Value {
    let mut m = world::ValueMap::new();
    m.insert("species".into(), Value::Text("Critter".into()));
    m.insert("height".into(), Value::Float(0.5));
    m.insert("mass".into(), Value::Float(10.0));
    let mut p = world::ValueMap::new();
    p.insert("legs".into(), Value::Float(4.0));
    m.insert("proportions".into(), Value::Map(p));
    m.insert("especie".into(), Value::Text("lagarto".into()));
    m.insert("seed".into(), Value::Int(seed));
    m.insert("carne".into(), Value::Bool(false));
    Value::Map(m)
}

/// Pasto: um tapete de grama solta (sem ligações, vira biomassa no agregado).
fn pasto_params() -> Value {
    let mut m = world::ValueMap::new();
    m.insert("material".into(), Value::Text("grama".into()));
    m.insert("tamanho".into(), Value::Vec3(Vec3::new(7.0, 0.3, 7.0)));
    m.insert("raio".into(), Value::Float(0.15));
    Value::Map(m)
}

/// Umidade base das décadas secas relativa à da cena (a chuva de fundo do agregado cai com o
/// quadrado: ~metade; a capacidade de biomassa e o crescimento dela caem junto).
const SECA: f32 = 0.7;

/// Clima de uma década (pressão de seleção): temperatura média e umidade base. A temperatura
/// anda `tendencia` °C por década a partir da da cena; as décadas 4 a 6 são secas.
fn clima_da_decada(t0: f32, u0: f32, d: u32, tendencia: f32) -> (f32, f32) {
    let t = t0 + tendencia * d.saturating_sub(1) as f32;
    let u = if (4..=6).contains(&d) { u0 * SECA } else { u0 };
    (t, u)
}

/// Um indivíduo no nível ativo: anda com a política herdada (3 s), refina com ES curta e anda de
/// novo. Devolve (distância antes, distância depois, política refinada, ganho).
fn nivel_ativo(
    corpo: &bodies::BodyParams,
    politica: &Mlp,
    seed: u64,
) -> Result<(f32, f32, Mlp, f32), Box<dyn std::error::Error>> {
    let def = bodies::generate_from_genome(corpo, seed);
    let mut cfg = CorpoEnvConfig::criatura();
    cfg.def_corpo = Some(Value::from_serialize(&def)?);
    cfg.espacamento_carne = Some(0.08);
    // solo fino e raso (como no treino da Fase 2): no solo da cena a criatura afunda
    cfg.solo = Some((0.1, 0.1));
    cfg.segundos = 2.0;
    let pool = CorpoEnv::pool(cfg, 6)?;
    let (od, ad) = pool.with_env(0, |e| (e.observation_spec().len(), e.action_spec().len()));
    if od != politica.inputs() || ad != politica.outputs() {
        return Err(format!(
            "corpo gerado com observação {od}/ação {ad}, política {}/{}",
            politica.inputs(),
            politica.outputs()
        )
        .into());
    }
    let anda = |p: &Mlp| {
        pool.with_env(0, |e| {
            let mut b = EpisodeBuffers::default();
            run_episode(e, p, 1, None, &mut b);
            e.distance()
        })
    };
    let antes = anda(politica);
    let es = EsConfig {
        pairs: 3,
        sigma: 0.05,
        learning_rate: 0.05,
        eval_center: false,
        ..EsConfig::default()
    };
    let r = refine(politica, &es, 2, seed, |m: &Mlp, s| {
        pool.episode_return(m, s)
    });
    let depois = anda(&r.policy);
    Ok((antes, depois, r.policy.clone(), r.gain()))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let decadas: u32 = arg(1, 10);
    let amostra: usize = arg(2, 1);
    let a_cada: u32 = arg::<u32>(3, 3).max(1);
    let tendencia: f32 = arg(4, -1.0);
    let raiz = preparar_projeto(&projeto_padrao())?;
    let saida = pasta_saida().join("eras");
    std::fs::create_dir_all(&saida)?;

    // mundo: cena completa + seis lagartos (população agregada da espécie) em três regiões de
    // 16 m (x de −24 a 24, z de −24 a −8), longe das bordas delas, cada dupla com um pasto
    let mut cena: Scene = Scene::load(&raiz.join("cenas/mundo_completo.scene.ron"))?;
    for k in 0..6i64 {
        let mut e = SceneEntity::new(
            &format!("lagarto{k}"),
            EntityKind::Corpo {
                def: lagarto_def(k),
                controlador: Some("marcha".into()),
            },
        )
        .named("Lagarto");
        e.transform = Transform {
            translation: Vec3::new(-20.0 + 8.0 * k as f32, 0.5, -12.0),
            ..Transform::default()
        };
        e.tags = vec!["no_chao".into()];
        cena.entidades.push(e);
    }
    for k in 0..3 {
        let mut e = SceneEntity::new(
            &format!("pasto{k}"),
            EntityKind::Gerador {
                tipo: "bloco".into(),
                params: pasto_params(),
            },
        )
        .named("Pasto");
        e.transform = Transform {
            translation: Vec3::new(-16.0 + 16.0 * k as f32, 0.3, -19.0),
            ..Transform::default()
        };
        e.tags = vec!["no_chao".into()];
        cena.entidades.push(e);
    }
    let mut opts = WorldOptions::for_project(&raiz);
    opts.cena_caminho = Some("cenas/mundo_completo.scene.ron".into());
    opts.lod.especies.insert(
        "lagarto".into(),
        sim_lod::world::SpeciesParams {
            growth_per_year: 0.5,
            food_kg_per_year: 30.0,
            biomass_per_individual: 400.0,
            mass_per_individual: 10.0,
            specific_heat: 3500.0,
            body_temperature: 30.0,
        },
    );
    let t = Instant::now();
    let mut mundo: World = World::from_scene(cena, opts)?;
    mundo.step_n(10);
    println!(
        "mundo aberto em {:.1} s: {} partículas, {} entidades",
        t.elapsed().as_secs_f64(),
        mundo.sim.particles.alive_count(),
        mundo.entities.len()
    );

    // política inicial: a treinada da criatura, se houver
    // a política treinada pela Fase 2 (modo residual sobre a marcha à mão), se houver
    let exemplo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../exemplos/criatura/politicas/criatura.onnx");
    let onnx = if exemplo.is_file() {
        exemplo
    } else {
        pasta_saida().join("politicas").join("criatura.onnx")
    };
    let politica = match agents::politicas::load_policy(&onnx)
        .ok()
        .filter(|(m, _)| m.outputs() == ACAO_RESIDUAL)
    {
        Some((m, _)) => {
            println!(
                "política inicial: {} ({} parâmetros)",
                onnx.display(),
                m.num_params()
            );
            m
        }
        None => {
            println!(
                "política inicial: correção residual pequena sobre a marcha à mão (rode o exemplo fase2_criatura antes para herdar a treinada)"
            );
            let mut m = Mlp::with_hidden(
                92,
                &[32],
                ACAO_RESIDUAL,
                Activation::Tanh,
                Activation::Tanh,
                &mut DetRng::new(3),
            )?;
            // saída quase zero: começa no controlador à mão
            let n = m.num_params();
            let saida = ACAO_RESIDUAL * 32 + ACAO_RESIDUAL;
            for p in &mut m.params_mut()[n - saida..] {
                *p *= 0.1;
            }
            m
        }
    };
    let corpo = bodies::BodyParams {
        species: bodies::Species::Critter,
        height: 0.5,
        mass: 10.0,
        proportions: [("legs".to_string(), 4.0)].into_iter().collect(),
        ..bodies::BodyParams::default()
    };
    let config = EraConfig {
        mortality: 0.3,
        limits: GeneLimits {
            height: GeneRange::new(1.4, 2.8),
            body_sigma: 0.06,
            ..GeneLimits::default()
        },
        task: "andar".into(),
        imitation_rate: 0.6,
        ..EraConfig::default()
    };
    let mut pop = PopulacaoGenetica::new("lagarto", &corpo, &["legs"], &politica, 24, config, 2026);
    pop.onde = Vec3::new(0.0, 1.0, -16.0);
    let (t0, u0) = (
        mundo.climate.base.temperatura_media,
        mundo.climate.base.umidade_base,
    );
    println!(
        "clima: {t0:.1} °C de média, {tendencia:+.1} °C por década; décadas 4 a 6 secas (umidade {u0:.2} → {:.2})",
        u0 * SECA
    );

    println!(
        "\n{:>4} | {:>8} {:>9} {:>6} | {:>3} {:>5} {:>3} | {:>7} | {:>6} {:>5} {:>5} {:>5} | {:>6} | {:>6} | nível ativo (andou antes → depois, ganho)",
        "ano",
        "agregado",
        "biomassa",
        "T °C",
        "rep",
        "m/n",
        "imi",
        "aptid.",
        "altura",
        "força",
        "gord.",
        "metab",
        "traços",
        "s"
    );
    let relogio = Instant::now();
    for d in 1..=decadas {
        let t = Instant::now();
        let (temp, umid) = clima_da_decada(t0, u0, d, tendencia);
        mundo.climate.base.temperatura_media = temp;
        mundo.climate.base.umidade_base = umid;
        let reg = pop.avancar(&mut mundo, 10.0);
        // indivíduos ao nível ativo: andam, aprendem, viram cultura
        let mut ativo = Vec::new();
        let k_amostra = if d % a_cada == 0 { amostra } else { 0 };
        for (k, id) in pop.amostra(k_amostra).into_iter().enumerate() {
            let (Some(c), Some(p)) = (pop.corpo(id), pop.politica(id)) else {
                continue;
            };
            match nivel_ativo(&c, &p, (d as u64) * 100 + k as u64) {
                Ok((antes, depois, aprendida, ganho)) => {
                    pop.registrar_aprendizado(id, depois, Some((&aprendida, ganho)));
                    ativo.push(format!(
                        "#{id} {:.2} m → {:.2} m ({ganho:+.2})",
                        antes, depois
                    ));
                }
                Err(e) => ativo.push(format!("#{id}: {e}")),
            }
        }
        let a = &reg.ambiente;
        println!(
            "{:>4.0} | {:>8.1} {:>9.0} {:>6.1} | {:>3} {:>2}/{:<2} {:>3} | {:>7.3} | {:>5.2}m {:>5.2} {:>5.2} {:>5.2} | {:>6} | {:>6.1} | {}",
            a.ano,
            a.populacao,
            a.biomassa_kg,
            a.temperatura,
            reg.representativos,
            reg.mortes,
            reg.nascimentos,
            reg.imitacoes,
            reg.aptidao_media,
            reg.altura_m,
            reg.genes[1],
            reg.genes[2],
            reg.genes[3],
            pop.cultura.traits().len(),
            t.elapsed().as_secs_f64(),
            ativo.join("; ")
        );
        if d == 1 {
            println!("       (fonte do ambiente: {})", a.fonte);
        }
        let snap = mundo.snapshot(&format!("era_{:03}", a.ano.round() as i64))?;
        std::fs::write(
            saida.join(format!("era_{:03}.evsnap", a.ano.round() as i64)),
            snap.to_bytes()?,
        )?;
    }
    std::fs::write(
        saida.join("populacao_genetica.json"),
        serde_json::to_string(&pop)?,
    )?;
    let h = &pop.historico;
    if let (Some(i), Some(f)) = (h.first(), h.last()) {
        let (pmin, pmax) = h.iter().fold((f64::INFINITY, 0.0f64), |(a, b), r| {
            (a.min(r.ambiente.populacao), b.max(r.ambiente.populacao))
        });
        println!(
            "\n{} décadas em {:.1} min: {:.1}→{:.1} °C, agregado {:.1}→{:.1} lagartos (mín. {:.1}, máx. {:.1}); genes médios altura {:.2}→{:.2} m, força {:.2}→{:.2}, gordura {:.2}→{:.2}, metabolismo {:.2}→{:.2}; {} traços culturais; snapshots e população em {}",
            h.len(),
            relogio.elapsed().as_secs_f64() / 60.0,
            i.ambiente.temperatura,
            f.ambiente.temperatura,
            i.ambiente.populacao,
            f.ambiente.populacao,
            pmin,
            pmax,
            i.altura_m,
            f.altura_m,
            i.genes[1],
            f.genes[1],
            i.genes[2],
            f.genes[2],
            i.genes[3],
            f.genes[3],
            pop.cultura.traits().len(),
            saida.display()
        );
    }
    Ok(())
}
