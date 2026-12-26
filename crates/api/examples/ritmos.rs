//! Ritmos desacoplados (simulação / entradas e salvamento / quadros):
//!
//! 1. a regra do governador: o menor passo cujo p99 cabe com folga (p99 60 ms → 75 ms);
//! 2. a histerese: sobe na hora quando o custo estoura, desce só depois de segundos de folga;
//! 3. a engine de verdade (thread de simulação do `EngineHandle`, um laço de "quadros" a 60 Hz
//!    enfileirando entradas e lendo o `alpha` da interpolação) numa cena leve e numa pesada,
//!    com o replay gravado: as trocas de passo ficam no replay como `InputEvent::Sistema` e a
//!    reprodução chega ao mesmo hash.
//!
//! ```text
//! cargo run -p api --example ritmos --release [-- --segundos 8] [--lado 2.0]
//! ```

mod comum;

use api::engine::{AutoSave, GovernorConfig, RateGovernor, Ritmo};
use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use std::error::Error;
use std::time::{Duration, Instant};
use world::{InputEvent, Replay, Value};

type R<T> = Result<T, Box<dyn Error>>;

fn cena(nome: &str, blocos: &[(&str, [f32; 3], [f32; 3], f32)]) -> String {
    let mut ents = String::from(
        r#"        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
"#,
    );
    for (k, (mat, pos, tam, raio)) in blocos.iter().enumerate() {
        ents.push_str(&format!(
            r#"        (
            id: "bloco{k}",
            transform: (translation: ({}, {}, {})),
            kind: Gerador(tipo: "bloco", params: {{"material": "{mat}", "tamanho": (x: {}, y: {}, z: {}), "raio": {raio}}}),
        ),
"#,
            pos[0], pos[1], pos[2], tam[0], tam[1], tam[2]
        ));
    }
    format!(
        r#"(
    version: 1,
    nome: "{nome}",
    dim: D3,
    seed: 5,
    sim: (
        dt: 0.016666668,
        substeps: 8,
        iterations: 1,
        gravity: (0.0, -9.81, 0.0),
        max_velocity: 40.0,
        thermal: false,
        bounds: Some((min: (-8.0, -2.0, -8.0), max: (8.0, 8.0, 8.0))),
        plane_z: 0.0,
        impact_threshold: 0.5,
    ),
    entidades: [
{ents}    ],
)
"#
    )
}

/// 1. Regra: custo constante (independe dos subpassos) → passo escolhido.
fn regra() -> R<()> {
    println!("== 1. regra do governador (folga 0,8: o p99 ocupa até 80% do passo) ==");
    let mut ok = true;
    for (p99, esperado) in [
        // com folga sobrando, o passo não desce de 1/60 s
        (1.0, world::ritmo::DT_GOVERNADO_MIN_MS),
        (12.0, world::ritmo::DT_GOVERNADO_MIN_MS),
        (20.0, 25.0),
        (26.0, 33.0),
        (35.0, 50.0),
        (60.0, 75.0),
        (90.0, 100.0),
    ] {
        let mut g = RateGovernor::default();
        for _ in 0..120 {
            g.observe(p99, 16);
        }
        let alvo = g.target_ms(1.0, &|_| 16);
        let livre = world::ritmo::preset_index(alvo).is_none();
        ok &= (alvo - esperado).abs() < 1e-3;
        println!(
            "  p99 {p99:>5.1} ms → passo {alvo:>5.1} ms{}",
            if livre { " (livre)" } else { "" }
        );
    }
    println!("  regra confere com o esperado: {ok}");
    if !ok {
        return Err("regra do governador não confere".into());
    }
    Ok(())
}

/// 2. Histerese num relógio sintético: custo 6 ms → 40 ms → 6 ms.
fn histerese() -> R<()> {
    println!(
        "== 2. histerese (relógio sintético; custo 6 ms, estoura para 40 ms, volta a 6 ms) =="
    );
    let mut g = RateGovernor::new(GovernorConfig::default());
    let t0 = Instant::now();
    let mut t = Duration::ZERO;
    let mut dt = 16.667f32;
    let subpassos = |_: f32| 8u32;
    while t < Duration::from_secs(30) {
        let s = t.as_secs_f64();
        let custo = if (10.0..14.0).contains(&s) { 40.0 } else { 6.0 };
        g.observe(custo, 8);
        t += Duration::from_secs_f64(dt as f64 / 1000.0);
        if let Some(novo) = g.decide(t0 + t, dt, 1.0, &subpassos) {
            println!(
                "  t = {:>5.2} s: custo {custo:>4.1} ms, passo {dt:>6.2} → {novo:>5.1} ms ({})",
                t.as_secs_f64(),
                if novo > dt {
                    "subiu pela sequência"
                } else {
                    "voltou com folga"
                }
            );
            dt = novo;
        }
    }
    println!("  trocas: {}", g.changes());
    Ok(())
}

struct Rodada {
    passos: u64,
    trocas_gravadas: Vec<(u64, f32)>,
    hash: u64,
    replay_ok: bool,
    hash_replay: u64,
}

/// 3. Engine de verdade com o laço de quadros.
fn rodar(
    raiz: &std::path::Path,
    arquivo: &str,
    rotulo: &str,
    segundos: f64,
    salvar: bool,
) -> R<Rodada> {
    println!("== 3. engine: cena {rotulo} ({arquivo}), {segundos:.0} s de tempo real ==");
    let mut cfg = EngineConfig::new(raiz, EngineMode::Runtime).with_scene(arquivo);
    cfg.scripts = ScriptHostMode::Off;
    cfg.navegacao = None;
    cfg.tocando = Some(false);
    cfg.ritmo = Some(Ritmo::Adaptativo);
    if salvar {
        cfg.salvamento_automatico = Some(AutoSave {
            intervalo_s: 2.0,
            nome: "auto".into(),
            manter: 2,
        });
    }
    let h = EngineHandle::open(cfg)?;
    let (n, dt0) = h.with(|e| (e.world().sim.particles.alive_count(), e.dt() * 1000.0));
    println!("  {n} partículas, passo inicial {dt0:.2} ms (o da cena)");
    let replay = format!("ritmos_{rotulo}.evreplay");
    let caminho = h.with_mut(|e| e.start_replay_recording(&replay))?;
    h.with_mut(|e| e.play());

    let quadro = Duration::from_secs_f64(1.0 / 60.0);
    let inicio = Instant::now();
    let mut proximo_relatorio = 1.0;
    let mut k: i64 = 0;
    let (mut a_min, mut a_max, mut a_soma) = (1.0f32, 0.0f32, 0.0f64);
    while inicio.elapsed().as_secs_f64() < segundos {
        let t_quadro = Instant::now();
        // o "quadro": amostra os controles e enfileira (sem esperar o passo em andamento)
        h.queue_input(InputEvent::Variavel {
            nome: "quadro".into(),
            valor: Some(Value::Int(k)),
        });
        k += 1;
        let a = h.interpolation_alpha();
        a_min = a_min.min(a);
        a_max = a_max.max(a);
        a_soma += a as f64;
        let s = inicio.elapsed().as_secs_f64();
        if s >= proximo_relatorio {
            proximo_relatorio += 1.0;
            let m = h.rhythm_metrics();
            println!(
                "  t {s:>4.1} s | passo {:>5.1} ms{} | {:>3} subpassos | custo p50 {:>6.2} p99 {:>6.2} ms | carga {:>4.2} | {:>5.0} passos/s | entrada {:>5.1} ms (máx {:>5.1}) | alvo {}",
                m.dt_ms,
                if m.is_free() { " livre" } else { "      " },
                m.subpassos,
                m.custo_p50_ms,
                m.custo_p99_ms,
                m.carga,
                m.passos_por_s,
                m.latencia_entrada_ms,
                m.latencia_entrada_max_ms,
                m.alvo_ms.map_or("-".into(), |x| format!("{x:.1} ms")),
            );
        }
        if let Some(resto) = quadro.checked_sub(t_quadro.elapsed()) {
            std::thread::sleep(resto);
        }
    }
    let (info, metricas) = h.with_mut(|e| {
        e.pause();
        (e.stop_replay_recording(), e.rhythm_metrics())
    });
    let info = info?;
    println!(
        "  alpha dos quadros: mín {a_min:.2}, médio {:.2}, máx {a_max:.2} ({k} quadros)",
        a_soma / k.max(1) as f64
    );
    if let Some(s) = &metricas.salvamento {
        println!(
            "  salvamento automático: {} gravados, {} pulados, cópia {:.2} ms na simulação, compressão+gravação {:.1} ms na thread própria, {} bytes ({})",
            s.salvos,
            s.pulados,
            s.captura_ms,
            s.gravacao_ms,
            s.bytes,
            s.ultimo_caminho
                .as_ref()
                .and_then(|p| p.file_name())
                .map_or("-".into(), |f| f.to_string_lossy().into_owned())
        );
    }
    let gravado = Replay::load(&caminho)?;
    let trocas: Vec<(u64, f32)> = gravado
        .dados
        .entradas
        .iter()
        .filter_map(|(p, e)| match e {
            InputEvent::Sistema { dt_ms } => Some((*p, *dt_ms)),
            _ => None,
        })
        .collect();
    let entradas = gravado.dados.entradas.len();
    println!(
        "  replay: {} passos, {entradas} entradas gravadas, {} trocas de passo: {}",
        info.passos,
        trocas.len(),
        trocas
            .iter()
            .map(|(p, d)| format!("passo {p} → {d:.1} ms"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let t = Instant::now();
    let saida = h.with_mut(|e| e.play_replay(&replay))?;
    println!(
        "  reprodução: {} passos em {:.2} s, hash {:016x} vs gravado {:016x} — idêntico: {}",
        saida.relatorio.passos,
        t.elapsed().as_secs_f64(),
        saida.relatorio.hash_final,
        info.hash_final,
        saida.relatorio.ok() && saida.relatorio.hash_final == info.hash_final
    );
    h.shutdown();
    Ok(Rodada {
        passos: info.passos,
        trocas_gravadas: trocas,
        hash: info.hash_final,
        replay_ok: saida.relatorio.ok(),
        hash_replay: saida.relatorio.hash_final,
    })
}

fn main() -> R<()> {
    let segundos: f64 = comum::opcao("--segundos")
        .and_then(|s| s.parse().ok())
        .unwrap_or(8.0);
    let lado: f32 = comum::opcao("--lado")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2.0);
    regra()?;
    histerese()?;

    let projeto = comum::ProjetoTemporario::novo("ritmos")?;
    let raiz = projeto.raiz().to_path_buf();
    std::fs::write(
        raiz.join("cenas/leve.scene.ron"),
        cena("Leve", &[("areia", [0.0, 0.3, 0.0], [0.5, 0.3, 0.5], 0.05)]),
    )?;
    std::fs::write(
        raiz.join("cenas/pesada.scene.ron"),
        cena(
            "Pesada",
            &[
                ("areia", [0.0, 0.7, 0.0], [lado, 1.2, lado], 0.05),
                ("agua", [0.0, 2.2, 0.0], [lado * 0.5, 1.0, lado * 0.5], 0.05),
            ],
        ),
    )?;
    let leve = rodar(&raiz, "cenas/leve.scene.ron", "leve", segundos, false)?;
    let pesada = rodar(&raiz, "cenas/pesada.scene.ron", "pesada", segundos, true)?;
    println!("== resumo ==");
    for (nome, r) in [("leve", &leve), ("pesada", &pesada)] {
        let ultimo = r.trocas_gravadas.last().map_or(16.667, |x| x.1);
        println!(
            "  {nome}: {} passos, {} trocas gravadas, passo final {ultimo:.1} ms, replay idêntico: {} ({:016x} = {:016x})",
            r.passos,
            r.trocas_gravadas.len(),
            r.replay_ok && r.hash == r.hash_replay,
            r.hash,
            r.hash_replay
        );
    }
    let ok = leve.replay_ok
        && pesada.replay_ok
        && leve.hash == leve.hash_replay
        && pesada.hash == pesada.hash_replay;
    if !ok {
        return Err("reprodução divergiu".into());
    }
    Ok(())
}
