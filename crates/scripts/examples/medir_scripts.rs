//! Medida dos scripts C#: ida e volta de uma chamada simples e atraso entre o fim do passo e o
//! `OnTick`. O mesmo script e os mesmos números valem para qualquer modo do host.
//!
//! ```text
//! dotnet build scripting/Evengia.Scripting.sln
//! cargo run -p scripts --release --example medir_scripts -- [segundos]
//! ```

#[path = "../../api/examples/comum/mod.rs"]
mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, GrpcServer, ServerConfig};
use game::GameRules;
use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use world::{World, WorldExtension};

const DT: f32 = 1.0 / 120.0;

const SCRIPT: &str = r#"
using System.Diagnostics;
using System.Globalization;
using System.IO;
using Evengia.Sdk;

[Script("medida")]
public sealed class Medida : GameScript
{
    private readonly List<string> _linhas = new(100000);

    public override void OnTick(ScriptContext ctx, float dt)
    {
        var agora = (DateTime.UtcNow - DateTime.UnixEpoch).Ticks * 100;
        var t = Stopwatch.GetTimestamp();
        _ = ctx.Vars.Get("medida_eco", 0L);
        var ns = Stopwatch.GetElapsedTime(t).Ticks * 100;
        _linhas.Add(string.Create(CultureInfo.InvariantCulture, $"{ctx.Step};{agora};{ns}"));
    }

    public override void OnStop(ScriptContext ctx) =>
        File.WriteAllLines(Environment.GetEnvironmentVariable("EVENGIA_MEDIDA")!, _linhas);
}
"#;

/// Guarda a hora em que cada passo terminou.
struct FimDoPasso(Arc<Mutex<BTreeMap<u64, u128>>>);

impl WorldExtension<GameRules> for FimDoPasso {
    fn name(&self) -> &str {
        "medida"
    }

    fn on_step(&mut self, world: &mut World<GameRules>) {
        let agora = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        if let Ok(mut m) = self.0.lock() {
            m.entry(world.sim.step_index).or_insert(agora);
        }
    }
}

fn resumo(nome: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        println!("{nome}: sem amostras");
        return;
    }
    v.sort_by(f64::total_cmp);
    let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!(
        "{nome}: p50 {:.4} ms | p99 {:.4} ms | máx {:.4} ms ({} amostras)",
        p(0.5),
        p(0.99),
        p(1.0),
        v.len()
    );
}

fn main() -> Result<(), Box<dyn Error>> {
    api::init_tracing();
    scripts::registrar();
    let segundos: u64 = std::env::args().nth(1).map_or(Ok(40), |s| s.parse())?;
    let projeto = comum::ProjetoTemporario::novo("medida")?;
    std::fs::write(projeto.raiz().join("scripts").join("Medida.cs"), SCRIPT)?;
    let saida = projeto.raiz().join("medida.csv");
    // SAFETY: ainda não há outra thread neste processo além da de log.
    unsafe { std::env::set_var("EVENGIA_MEDIDA", &saida) };

    let passos = Arc::new(Mutex::new(BTreeMap::new()));
    let mut cfg = EngineConfig::new(projeto.raiz(), EngineMode::Runtime)
        .with_scene("cenas/inicial.scene.ron")
        .with_extension(Box::new(FimDoPasso(passos.clone())));
    cfg.ritmo = Some(api::engine::Ritmo::Fixo(DT));
    let handle = EngineHandle::open(cfg)?;
    let mut servidor = GrpcServer::start(handle.clone(), ServerConfig::with_port(0))?;
    let t0 = Instant::now();
    while handle.with(|e| e.script_status().scripts.is_empty()) {
        if t0.elapsed() > Duration::from_secs(120) {
            return Err("o script não carregou em 120 s".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!("script no ar em {:.1} s", t0.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_secs(segundos));
    servidor.stop();
    handle.shutdown();

    let passos = passos.lock().map_err(|_| "medida perdida")?;
    let (mut volta, mut atraso, mut intervalo) = (Vec::new(), Vec::new(), Vec::new());
    let (mut primeiro, mut ultimo, mut anterior) = (None, 0u64, None);
    for l in std::fs::read_to_string(&saida)?.lines() {
        let c: Vec<&str> = l.split(';').collect();
        let [passo, hora, ns] = c[..] else { continue };
        let (passo, hora): (u64, u128) = (passo.parse()?, hora.parse()?);
        // a primeira chamada paga a conexão e a compilação do .NET
        if primeiro.is_some() {
            volta.push(ns.parse::<f64>()? / 1e6);
            if let Some(fim) = passos.get(&passo) {
                atraso.push((hora as f64 - *fim as f64) / 1e6);
            }
            if let Some(a) = anterior {
                intervalo.push((hora - a) as f64 / 1e6);
            }
        }
        primeiro.get_or_insert(passo);
        ultimo = passo;
        anterior = Some(hora);
    }
    resumo("ida e volta de Vars.Get", volta);
    resumo("fim do passo até o OnTick", atraso);
    resumo("intervalo entre OnTick (alvo 8,3 ms)", intervalo.clone());
    println!(
        "passos no período: {} | ticks entregues: {}",
        ultimo - primeiro.unwrap_or(ultimo),
        intervalo.len()
    );
    Ok(())
}
