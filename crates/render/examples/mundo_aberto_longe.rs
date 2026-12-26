//! Mundo aberto ao longe: o que fica fora da área ativa aparece no desenho e a chegada numa vila
//! não engasga.
//!
//! Abre uma cópia do projeto `exemplos/mundo-aberto` sem janela (scripts desligados), leva o
//! viajante para 220 m a leste da `vila_0` e cavalga de volta até a borda da vila a 25 m/s
//! (comando `api.mover` a cada passo), medindo o tempo de parede de cada passo e o da fase
//! `on_step:lod` (onde as construções das regiões que sobem de nível são montadas). Depois tira
//! prints da vila de perto (anel reduzido com casas congeladas, o resto adormecido), de longe e
//! muito longe, da `vila_1` (a 1,6 km, nunca construída) e, depois de o viajante se afastar de
//! novo, da vila com as casas agregadas e em disco. Mostra as medidas das malhas de cada print.
//!
//! ```text
//! cargo run -p render --example mundo_aberto_longe --release -- [--saida <pasta>] [--velocidade 25] [--sem-fora] [--so-prints]
//! ```
//!
//! `--sem-fora` desliga [`ExtractOptions::outside_active_area`] (o desenho de antes: só o `Sim`
//! principal e o terreno); `--so-prints` para depois dos prints da ida (sem a volta).

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::Vec3;
use render::{CameraPose, ExtractCache, ExtractOptions, Projection, Renderer, extract_scene};
use std::path::{Path, PathBuf};
use std::time::Instant;
use world::{SceneGame, World, WorldExtension};

/// Liga a medição por fase do passo ao montar o mundo.
struct Perfil;

impl<G: SceneGame> WorldExtension<G> for Perfil {
    fn name(&self) -> &str {
        ""
    }

    fn on_build(&mut self, world: &mut World<G>) -> world::WorldResult<()> {
        world.set_profiling(true);
        Ok(())
    }
}

fn arg(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == nome)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn copiar(de: &Path, para: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de)? {
        let e = e?;
        let nome = e.file_name();
        if nome == ".evengia" {
            continue;
        }
        let alvo = para.join(&nome);
        if e.file_type()?.is_dir() {
            copiar(&e.path(), &alvo)?;
        } else {
            std::fs::copy(e.path(), &alvo)?;
        }
    }
    Ok(())
}

/// Tempo acumulado de uma fase do perfil, ms.
fn acumulado<G: SceneGame>(w: &World<G>, fase: &str) -> f64 {
    w.profile()
        .map_or(0.0, |p| p.mean_ms(fase) * p.passos as f64)
}

/// Medidas de um passo.
#[derive(Clone, Copy, Default)]
struct Passo {
    k: usize,
    parede_ms: f64,
    lod_ms: f64,
    assets_ms: f64,
    acordadas: i64,
    particulas: usize,
    x: f32,
}

/// Tempo acumulado de cada fase do perfil, ms.
fn fases<G: SceneGame>(w: &World<G>) -> Vec<(String, f64)> {
    w.profile().map_or(Vec::new(), |p| {
        p.means()
            .into_iter()
            .map(|(f, m)| (f, m * p.passos as f64))
            .collect()
    })
}

fn passo(eng: &mut Engine, k: usize) -> Passo {
    let (lod0, as0) = (
        acumulado(eng.world(), "on_step:lod"),
        acumulado(eng.world(), "on_step:assets"),
    );
    let antes = fases(eng.world());
    let t = Instant::now();
    eng.step_once();
    let parede_ms = t.elapsed().as_secs_f64() * 1000.0;
    let w = eng.world();
    if parede_ms > 150.0 {
        // passo lento: as fases que mais pesaram
        let mut d: Vec<(String, f64)> = fases(w)
            .into_iter()
            .map(|(f, ms)| {
                let a = antes.iter().find(|(g, _)| *g == f).map_or(0.0, |x| x.1);
                (f, ms - a)
            })
            .collect();
        d.sort_by(|a, b| b.1.total_cmp(&a.1));
        let top: Vec<String> = d
            .iter()
            .take(3)
            .map(|(f, ms)| format!("{f} {ms:.0}"))
            .collect();
        // quem está no `Sim` principal
        let mut ents: Vec<(usize, &String)> = w
            .entities
            .iter()
            .filter(|(_, e)| e.particulas.len() > 1000)
            .map(|(id, e)| (e.particulas.len(), id))
            .collect();
        ents.sort_by(|a, b| b.cmp(a));
        let ents: Vec<String> = ents
            .iter()
            .take(3)
            .map(|(n, id)| format!("{id} ({n})"))
            .collect();
        println!(
            "    passo #{k} lento ({parede_ms:.0} ms): {}; no Sim: {}",
            top.join(", "),
            ents.join(", ")
        );
    }
    let acordadas = w
        .events
        .iter()
        .filter(|e| e.tipo == "lod.wake")
        .filter_map(|e| match e.dados.get("entidades") {
            Some(world::Value::Int(n)) => Some(*n),
            _ => None,
        })
        .sum();
    Passo {
        k,
        parede_ms,
        lod_ms: acumulado(w, "on_step:lod") - lod0,
        assets_ms: acumulado(w, "on_step:assets") - as0,
        acordadas,
        particulas: w.sim.particles.alive_count(),
        x: w.entity_position("viajante").map_or(0.0, |p| p.x),
    }
}

fn resumo(nome: &str, v: &[Passo]) {
    if v.is_empty() {
        return;
    }
    let n = v.len() as f64;
    let media = v.iter().map(|p| p.parede_ms).sum::<f64>() / n;
    let media_lod = v.iter().map(|p| p.lod_ms).sum::<f64>() / n;
    let pior = v
        .iter()
        .copied()
        .max_by(|a, b| a.parede_ms.total_cmp(&b.parede_ms))
        .unwrap_or_default();
    let pior_lod = v
        .iter()
        .copied()
        .max_by(|a, b| a.lod_ms.total_cmp(&b.lod_ms))
        .unwrap_or_default();
    let acima = |ms: f64| v.iter().filter(|p| p.parede_ms > ms).count();
    let acordadas: i64 = v.iter().map(|p| p.acordadas).sum();
    println!(
        "  {nome}: {} passos, média {media:.0} ms (lod {media_lod:.1} ms); pior passo {:.0} ms (#{}, lod {:.0} ms, {} acordadas); pior lod {:.0} ms (#{}); passos > 100 ms: {}, > 200 ms: {}; {acordadas} entidades acordadas",
        v.len(),
        pior.parede_ms,
        pior.k,
        pior.lod_ms,
        pior.acordadas,
        pior_lod.lod_ms,
        pior_lod.k,
        acima(100.0),
        acima(200.0),
    );
    let mut ordem: Vec<&Passo> = v.iter().collect();
    ordem.sort_by(|a, b| b.lod_ms.total_cmp(&a.lod_ms));
    let top: Vec<String> = ordem
        .iter()
        .take(6)
        .map(|p| {
            format!(
                "#{} {:.0}/{:.0}/{:.0} ms ({} acord., {} part., x {:.0})",
                p.k, p.parede_ms, p.lod_ms, p.assets_ms, p.acordadas, p.particulas, p.x
            )
        })
        .collect();
    println!(
        "    maiores fases lod (parede/lod/assets): {}",
        top.join(", ")
    );
}

fn mover(eng: &mut Engine, p: Vec3) {
    let y = eng.world().ground_height(p.x, p.z).unwrap_or(p.y) + 1.5;
    let t = sim_core::Transform::from_translation(Vec3::new(p.x, y, p.z));
    if let Err(e) = eng.apply_input(api::ext::comando_mover("viajante", &t)) {
        eprintln!("mover: {e}");
    }
}

fn lod(eng: &Engine) -> String {
    let w = eng.world();
    let m = w.lod_metrics().unwrap_or_default();
    let l = w.lod_extension();
    format!(
        "{} partículas no Sim; regiões {} ativas/{} reduzidas/{} agregadas/{} em disco; {} partículas reduzidas, {} congeladas; {} entidades adormecidas",
        w.sim.particles.alive_count(),
        m.ativas,
        m.reduzidas,
        m.agregadas,
        m.em_disco,
        m.particulas_reduzidas,
        l.map_or(0, |l| l.frozen_particles()),
        l.map_or(0, |l| l.dormant_entities().len()),
    )
}

fn print(
    renderer: &mut Renderer,
    eng: &Engine,
    cache: &mut ExtractCache,
    olho: Vec3,
    alvo: Vec3,
    fov_graus: f32,
    saida: &Path,
    nome: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let pose = CameraPose::look_at(
        olho,
        alvo,
        Vec3::Y,
        Projection::Perspectiva {
            fov: fov_graus.to_radians(),
            near: 0.1,
            far: 6000.0,
        },
    );
    let mut opts = ExtractOptions::default().with_camera(&pose);
    opts.outside_active_area = !std::env::args().any(|a| a == "--sem-fora");
    let t = Instant::now();
    let cena = extract_scene(eng.world(), &opts, cache);
    let primeira = t.elapsed().as_secs_f64() * 1000.0;
    cache.recycle(cena);
    let t = Instant::now();
    let cena = extract_scene(eng.world(), &opts, cache);
    let segunda = t.elapsed().as_secs_f64() * 1000.0;
    let m = cache.mesh_stats();
    let png = renderer.render_to_png(&cena, &pose, 1280, 720)?;
    std::fs::write(saida.join(format!("{nome}.png")), &png)?;
    println!(
        "  {nome}.png: extração {primeira:.0} ms (primeira) / {segunda:.1} ms; {} partículas ({} das reduzidas), {} triângulos; peças {} (fora do orçamento {}); fora do Sim: {} entidades ({} completas, {} impostores, {} sem orçamento, {:.1} ms)",
        cena.particles.len(),
        cache.stats().reduced_particles,
        m.triangles,
        m.pieces,
        m.pieces_over_budget,
        m.outside_entities,
        m.outside_full,
        m.outside_impostors,
        m.outside_over_budget,
        m.outside_ms,
    );
    cache.recycle(cena);
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raiz_engine = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let saida = arg("--saida")
        .map(PathBuf::from)
        .unwrap_or_else(|| raiz_engine.join("target/mundo-aberto-longe"));
    let velocidade: f32 = arg("--velocidade")
        .and_then(|v| v.parse().ok())
        .unwrap_or(25.0);
    let projeto = saida.join("projeto");
    let _ = std::fs::remove_dir_all(&projeto);
    copiar(&raiz_engine.join("exemplos/mundo-aberto"), &projeto)?;

    let mut cfg = EngineConfig::new(&projeto, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    cfg.extensoes = vec![Box::new(Perfil)];
    let t0 = Instant::now();
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    println!(
        "aberto em {:.1} s: {}",
        t0.elapsed().as_secs_f64(),
        lod(&eng)
    );
    let achar = |eng: &Engine, fim: &str| {
        let w = eng.world();
        w.entities
            .keys()
            .find(|id| id.ends_with(fim))
            .and_then(|id| w.entity_position(id))
    };
    let vila0 = achar(&eng, ".vila_0").ok_or("sem vila_0")?;
    let vila1 = achar(&eng, ".vila_1").ok_or("sem vila_1")?;
    let dt = eng.world().sim.config.dt;
    let passo_m = velocidade * dt;

    // 1. o viajante vai para 220 m a leste da vila e o mundo se acomoda
    let mut k = 0usize;
    let mut longe = Vec::new();
    mover(&mut eng, vila0 + Vec3::new(220.0, 0.0, 0.0));
    for _ in 0..30 {
        k += 1;
        longe.push(passo(&mut eng, k));
    }
    println!("viajante a 220 m da vila: {}", lod(&eng));
    resumo("acomodação longe da vila", &longe);

    // 2. cavalga até a borda leste da vila (x = vila + 40 m)
    let mut ida = Vec::new();
    let mut x = 220.0f32;
    while x > 40.0 {
        x = (x - passo_m).max(40.0);
        mover(&mut eng, vila0 + Vec3::new(x, 0.0, 0.0));
        k += 1;
        ida.push(passo(&mut eng, k));
    }
    for _ in 0..30 {
        k += 1;
        ida.push(passo(&mut eng, k));
    }
    println!("na borda da vila: {}", lod(&eng));
    resumo(
        &format!("chegada na vila a {velocidade:.0} m/s (220 → 40 m)"),
        &ida,
    );

    // 3. prints
    std::fs::create_dir_all(&saida)?;
    let mut renderer = Renderer::new_headless()?;
    let mut cache = ExtractCache::new();
    let viajante = eng.world().entity_position("viajante").unwrap_or(vila0);
    print(
        &mut renderer,
        &eng,
        &mut cache,
        viajante + Vec3::new(8.0, 9.0, 18.0),
        vila0 + Vec3::new(4.0, 1.0, 2.0),
        55.0,
        &saida,
        "1_vila_perto",
    )?;
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila0 + Vec3::new(-25.0, 22.0, 70.0),
        vila0 + Vec3::new(5.0, 0.0, 0.0),
        55.0,
        &saida,
        "2_vila_inteira_70m",
    )?;
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila0 + Vec3::new(230.0, 70.0, 180.0),
        vila0 + Vec3::new(0.0, 2.0, 0.0),
        14.0,
        &saida,
        "3_vila_ao_longe_300m",
    )?;
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila0 + Vec3::new(700.0, 220.0, 450.0),
        vila0 + Vec3::new(0.0, 2.0, 0.0),
        6.0,
        &saida,
        "4_vila_muito_longe_850m",
    )?;
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila1 + Vec3::new(70.0, 30.0, 55.0),
        vila1 + Vec3::new(5.0, 0.0, 2.0),
        55.0,
        &saida,
        "5_vila1_adormecida",
    )?;

    if std::env::args().any(|a| a == "--so-prints") {
        println!("prints em {}", saida.display());
        drop(eng);
        let _ = std::fs::remove_dir_all(&projeto);
        return Ok(());
    }

    // 4. o viajante se afasta de novo: as casas descem para agregado e vão para o disco
    let mut volta = Vec::new();
    let mut x = 40.0f32;
    while x < 260.0 {
        x = (x + passo_m).min(260.0);
        mover(&mut eng, vila0 + Vec3::new(x, 0.0, 0.0));
        k += 1;
        volta.push(passo(&mut eng, k));
    }
    for _ in 0..40 {
        k += 1;
        volta.push(passo(&mut eng, k));
    }
    println!("viajante a 260 m da vila de novo: {}", lod(&eng));
    resumo("saída da vila", &volta);
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila0 + Vec3::new(-25.0, 22.0, 70.0),
        vila0 + Vec3::new(5.0, 0.0, 0.0),
        55.0,
        &saida,
        "6_vila_em_disco_70m",
    )?;
    print(
        &mut renderer,
        &eng,
        &mut cache,
        vila0 + Vec3::new(230.0, 70.0, 180.0),
        vila0 + Vec3::new(0.0, 2.0, 0.0),
        14.0,
        &saida,
        "7_vila_em_disco_300m",
    )?;
    println!("prints em {}", saida.display());
    drop(eng);
    let _ = std::fs::remove_dir_all(&projeto);
    Ok(())
}
