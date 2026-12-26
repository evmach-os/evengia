//! Custo do passo com tudo o que o jogo usa (regras, navegação, corpos, níveis de detalhe,
//! publicação do quadro) e quanto dele é solver.
//!
//! ```text
//! cargo run --release -p api --example perfil_passo -- exemplos/fase-3d [--passos 120] [--cpu]
//! cargo run --release -p api --example perfil_passo -- --construcao [--teto 0]
//! cargo run --release -p api --example perfil_passo -- --quadro exemplos/fase-3d
//! ```
//!
//! `--construcao`: pior passo enquanto o foco chega a uma casa grande guardada longe dele
//! (`--teto 0`: a casa inteira num passo só, sem fatias).
//! `--quadro`: com a simulação tocando, quanto um leitor a 1 kHz espera por `quadro()`.

mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use std::error::Error;
use std::path::Path;
use std::time::{Duration, Instant};

type R<T> = Result<T, Box<dyn Error>>;

fn config(projeto: &Path, cena: Option<String>) -> EngineConfig {
    let mut c = EngineConfig::new(projeto, EngineMode::Runtime);
    c.cena = cena;
    c.scripts = ScriptHostMode::Off;
    c.tocando = Some(false);
    c.recarga_a_quente = Some(false);
    c
}

fn resumo(rotulo: &str, v: &mut [f64]) {
    let (media, p50, p99) = comum::estatisticas(v);
    let max = v.last().copied().unwrap_or(0.0);
    println!("  {rotulo:<14} média {media:8.3}  p50 {p50:8.3}  p99 {p99:8.3}  pior {max:8.3} ms");
}

/// Um passo, para achar a causa dos demorados.
struct Marca {
    passo: u32,
    ms: f64,
    /// Solver, com a espera da placa.
    solver: f64,
    subpassos: u32,
    vivas: u32,
    /// Capacidade da lista de partículas: quando cresce, os buffers da placa são refeitos.
    slots: usize,
    restricoes: usize,
    /// Quem mais pede subpassos: raios/s, m/s, raio e material.
    rapida: (f32, f32, f32, String),
}

/// A que mais pede subpassos, com a conta do solver: raios/s, m/s, raio e quem é ela.
fn mais_rapida(w: &world::World<game::GameRules>) -> (f32, f32, f32, String) {
    let p = &w.sim.particles;
    // parte de corpo conta com raio de pelo menos 3 cm (`CFL_BODY_MIN_RADIUS`)
    let de_corpo = |k: usize| p.flags[k].contains(sim_core::ParticleFlags::NO_SELF_COLLIDE);
    let raio = |k: usize| p.radius[k].max(if de_corpo(k) { 0.03 } else { 1e-6 });
    let melhor = p
        .alive()
        .filter(|&i| p.inv_mass[i as usize] > 0.0)
        .map(|i| (p.vel[i as usize].length() / raio(i as usize), i as usize))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    melhor.map_or((0.0, 0.0, 0.0, String::new()), |(q, k)| {
        let c = &w.sim.constraints.distance;
        let ligacoes = (c.iter())
            .filter(|d| !d.broken && (d.a as usize == k || d.b as usize == k))
            .count();
        let x = p.pos[k];
        let quem = format!(
            "{}{}, {ligacoes} ligações, sobe {:.1} m/s, em ({:.1}, {:.1}, {:.1})",
            w.materiais.name(p.material[k]),
            if de_corpo(k) { " de corpo" } else { "" },
            p.vel[k].y,
            x.x,
            x.y,
            x.z
        );
        (q, p.vel[k].length(), p.radius[k], quem)
    })
}

/// Os passos mais demorados e quanto do tempo o número de subpassos explica.
fn picos(marcas: &mut [Marca]) {
    let mut por: std::collections::BTreeMap<u32, Vec<f64>> = Default::default();
    for m in marcas.iter() {
        por.entry(m.subpassos.div_ceil(4) * 4)
            .or_default()
            .push(m.solver);
    }
    println!("  solver por faixa de subpassos (até): passos, mediana, pior, ms por subpasso");
    for (n, mut v) in por {
        let quantos = v.len();
        let (_, p50, _) = comum::estatisticas(&mut v);
        let pior = v.last().copied().unwrap_or(0.0);
        println!(
            "    {n:>3}: {quantos:>4}  {p50:>7.1}  {pior:>7.1}  {:>5.2}",
            p50 / f64::from(n)
        );
    }
    marcas.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    println!("  passos mais demorados:");
    for m in marcas.iter().take(15) {
        println!(
            "    passo {:>4}: {:>6.1} ms, solver {:>6.1}, {:>2} subpassos, {} vivas em {} lugares, {} restrições; \
             mais rápida {:.0} raios/s ({:.1} m/s, raio {:.3}, {})",
            m.passo,
            m.ms,
            m.solver,
            m.subpassos,
            m.vivas,
            m.slots,
            m.restricoes,
            m.rapida.0,
            m.rapida.1,
            m.rapida.2,
            m.rapida.3
        );
    }
}

fn cena(projeto: &Path, passos: u32) -> R<()> {
    let h = EngineHandle::open(config(projeto, comum::opcao("--cena")))?;
    h.with_mut(|e| {
        if comum::tem("--cpu") {
            e.definir_motor(sim_core::Motor::Cpu);
        }
        for _ in 0..30 {
            e.step_once();
        }
        let mut solver: Vec<[f64; 4]> = Vec::new();
        let (mut parede, mut fora) = (Vec::new(), Vec::new());
        let mut fases: std::collections::BTreeMap<String, f64> = Default::default();
        let mut maximos: std::collections::BTreeMap<String, f64> = Default::default();
        let mut avaliadas = 0;
        let mut pior: (f64, Vec<(String, f64)>) = (0.0, Vec::new());
        let mut avulso = world::quadro::Publicador::new();
        let mut marcas: Vec<Marca> = Vec::new();
        for passo in 0..passos {
            // o passo escolhe os subpassos pelas velocidades com que começa
            let rapida = mais_rapida(e.world());
            let t = Instant::now();
            avulso.publicar(e.world(), Default::default(), None);
            *fases.entry("(só o quadro do mundo)".into()).or_default() +=
                t.elapsed().as_secs_f64() * 1000.0 / passos as f64;
            let c = avulso.custo();
            for (n, ms) in [
                ("(quadro: conferir)", c.conferir_ms),
                ("(quadro: conferir entidades)", c.entidades_ms),
                ("(quadro: conferir guardadas)", c.fora_ms),
                ("(quadro: copiar)", c.copiar_ms),
                ("(quadro: extensões)", c.extensoes_ms),
            ] {
                *fases.entry(n.into()).or_default() += ms / passos as f64;
            }
            e.medir_fases(true);
            let t = Instant::now();
            e.step_once();
            let total = t.elapsed().as_secs_f64() * 1000.0;
            let m = e.world().sim.metrics();
            solver.push([
                f64::from(m.particles - m.sleeping.min(m.particles)),
                f64::from(m.substeps),
                f64::from(m.contacts),
                f64::from(m.grid_builds),
            ]);
            if let Some(p) = e.world().profile() {
                parede.push(total);
                let w = e.world();
                marcas.push(Marca {
                    passo,
                    ms: total,
                    solver: p.mean_prefix_ms("sim:"),
                    subpassos: m.substeps,
                    vivas: m.particles,
                    slots: w.sim.particles.len(),
                    restricoes: w.sim.constraints.count(),
                    rapida,
                });
                if let Some(m) = e.world().materials_extension() {
                    let c = m.engine().custo();
                    for (n, ms) in [
                        ("(transições: triagem, por passada)", c.triagem_ms),
                        ("(transições: regras, por passada)", c.regras_ms),
                        ("(transições: ligantes, por passada)", c.ligantes_ms),
                    ] {
                        let v = maximos.entry(n.into()).or_default();
                        *v = v.max(ms);
                        *fases.entry(n.into()).or_default() += ms / passos as f64;
                    }
                    avaliadas = avaliadas.max(m.engine().avaliadas());
                }
                let f = (total - p.mean_prefix_ms("sim:")).max(0.0);
                fora.push(f);
                if f > pior.0 {
                    let mut v = p.means();
                    v.retain(|(n, _)| !n.starts_with("sim:"));
                    v.push(("engine".into(), (total - p.total_mean_ms()).max(0.0)));
                    v.sort_by(|a, b| b.1.total_cmp(&a.1));
                    v.truncate(5);
                    pior = (f, v);
                }
                *fases.entry("engine (publicar, voltar)".into()).or_default() +=
                    (total - p.total_mean_ms()).max(0.0) / passos as f64;
                for (n, ms) in p.means() {
                    let m = maximos.entry(n.clone()).or_default();
                    *m = m.max(ms);
                    *fases.entry(n).or_default() += ms / passos as f64;
                }
            }
        }
        let w = e.world();
        println!(
            "{}: {} partículas, {} entidades, {:?}, passo de {:.1} ms, {} subpassos",
            projeto.display(),
            w.sim.particles.alive_count(),
            w.entities.len(),
            w.sim.motor.motor,
            e.dt() * 1000.0,
            w.sim.config.substeps
        );
        resumo("passo", &mut parede);
        resumo("fora do solver", &mut fora);
        picos(&mut marcas);
        let maiores: Vec<_> = pior.1.iter().map(|(n, x)| format!("{n} {x:.1}")).collect();
        for (k, nome) in ["acordadas", "subpassos", "contatos", "grades"]
            .iter()
            .enumerate()
        {
            let mut v: Vec<f64> = solver.iter().map(|s| s[k]).collect();
            let (media, p50, p99) = comum::estatisticas(&mut v);
            println!("  {nome:<14} média {media:8.1}  p50 {p50:8.1}  p99 {p99:8.1}");
        }
        println!("  transições: até {avaliadas} partículas avaliadas numa passada");
        println!("  pior fora do solver: {}", maiores.join(", "));
        println!(
            "  solver: {} iterações, {} de colisão; dormindo {}, restrições {}, colisores {}",
            w.sim.config.iterations,
            w.sim.config.collision_iterations,
            w.sim.total_dormindo(),
            w.sim.constraints.count(),
            w.sim.colliders.len()
        );
        let mut f: Vec<_> = fases.into_iter().collect();
        f.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (n, ms) in f.iter().take(22).filter(|x| x.1 > 0.02) {
            let pior = maximos
                .get(n)
                .map_or(String::new(), |m| format!("   pior {m:8.3}"));
            println!("    {n:<30} {ms:8.3} ms{pior}");
        }
    });
    Ok(())
}

/// Casa de uns 20 mil pontos a 70 m do foco, que vai até ela em 4 s.
fn construcao() -> R<()> {
    let p = comum::ProjetoTemporario::novo("construcao")?;
    let casa = r#"(
    version: 2, nome: "casa", dim: D3, seed: 5,
    sim: (dt: 0.016666668, substeps: 4, iterations: 1, gravity: (0.0, -9.81, 0.0), max_velocity: 40.0,
        thermal: true, bounds: Some((min: (-20.0, -2.0, -20.0), max: (120.0, 20.0, 20.0))), plane_z: 0.0,
        impact_threshold: 0.5),
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (id: "guia", tags: ["jogador"], transform: (translation: (0.0, 0.0, 6.0)), kind: Marcador(tipo: "spawn")),
        (id: "casa", transform: (translation: (75.0, 2.0, 0.0)), kind: Sdf(material: "pedra", forma: {
            "tipo": "caixa", "meia": (x: 2.0, y: 2.0, z: 2.0), "rigido": true, "raio_particula": 0.07})),
    ],
)"#;
    std::fs::write(p.raiz().join("cenas/casa.scene.ron"), casa)?;
    if let Some(teto) = comum::opcao("--teto").and_then(|v| v.parse::<i64>().ok()) {
        let (mut pr, _) = world::Project::open(p.raiz())?;
        pr.manifesto.configuracoes.insert(
            "lod".into(),
            world::Value::map_from([("teto_entrada", world::Value::Int(teto))]),
        );
        pr.save_manifest()?;
    }
    let h = EngineHandle::open(config(p.raiz(), Some("cenas/casa.scene.ron".into())))?;
    let foco = |e: &mut api::Engine, x: f32| {
        let t = sim_core::Transform {
            translation: glam::Vec3::new(x, 0.0, 6.0),
            ..Default::default()
        };
        e.api_command(api::ext::comando_mover("guia", &t))
    };
    h.with_mut(|e| -> R<()> {
        foco(e, 0.0)?;
        for _ in 0..30 {
            e.step_once();
        }
        let vivas = |e: &api::Engine| e.world().sim.particles.alive_count();
        let (mut parede, mut passos_entrada, mut antes) = (Vec::new(), 0, vivas(e));
        let mut maior_fatia = 0;
        let mut pior = (0.0, 0, String::new());
        for k in 0..300u32 {
            foco(e, 70.0 * (k as f32 / 240.0).min(1.0))?;
            e.medir_fases(true);
            let t = Instant::now();
            e.step_once();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            parede.push(ms);
            let agora = vivas(e);
            maior_fatia = maior_fatia.max(agora.saturating_sub(antes));
            passos_entrada += u32::from(agora > antes);
            antes = agora;
            if ms > pior.0 {
                let mut f = e.world().profile().map(|p| p.means()).unwrap_or_default();
                f.sort_by(|a, b| b.1.total_cmp(&a.1));
                let maiores: Vec<_> = f
                    .iter()
                    .take(3)
                    .map(|(n, x)| format!("{n} {x:.1}"))
                    .collect();
                pior = (ms, k, maiores.join(", "));
            }
        }
        println!(
            "construção: {antes} partículas no fim, entraram em {passos_entrada} passos, maior fatia {maior_fatia}, na fila {}",
            e.world().entradas_pendentes()
        );
        resumo("passo", &mut parede);
        println!("  pior: passo {} ({:.1} ms): {}", pior.1, pior.0, pior.2);
        Ok(())
    })
}

fn quadro(projeto: &Path) -> R<()> {
    let h = EngineHandle::open(config(projeto, comum::opcao("--cena")))?;
    h.with_mut(|e| e.play());
    let inicio = Instant::now();
    let mut espera = Vec::new();
    let mut trava = Vec::new();
    let mut ultimo = h.quadro().atual.numero;
    let mut novos = 0;
    while inicio.elapsed() < Duration::from_secs(10) {
        let t = Instant::now();
        let q = h.quadro();
        let _ = std::hint::black_box((q.alpha(), h.painel()));
        espera.push(t.elapsed().as_secs_f64() * 1000.0);
        novos += u32::from(q.atual.numero != ultimo);
        ultimo = q.atual.numero;
        drop(q);
        if espera.len().is_multiple_of(50) {
            let t = Instant::now();
            h.with(|e| std::hint::black_box(e.dt()));
            trava.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("{}: {novos} quadros novos em 10 s", projeto.display());
    resumo("quadro()", &mut espera);
    resumo("with() (antes)", &mut trava);
    h.shutdown();
    Ok(())
}

fn main() -> R<()> {
    let passos = comum::opcao("--passos")
        .and_then(|v| v.parse().ok())
        .unwrap_or(120);
    let projeto = std::env::args()
        .skip(1)
        .find(|a| Path::new(a).is_dir())
        .unwrap_or_else(|| "exemplos/fase-3d".into());
    if comum::tem("--construcao") {
        construcao()
    } else if comum::tem("--quadro") {
        quadro(Path::new(&projeto))
    } else {
        cena(Path::new(&projeto), passos)
    }
}
