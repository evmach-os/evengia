//! Observa uma pasta de projeto temporária, altera um asset e mostra o evento e a
//! reimportação.
//!
//! `cargo run -p import --example watcher`

use import::{AssetDatabase, ChangeKind};
use std::time::{Duration, Instant};

const BOLA: &str = r#"(
    versao: 1,
    nome: "bola",
    forma: Esfera(raio: RAIO),
    espacamento: 0.05,
    material: Unico("pedra"),
)"#;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proj = std::env::temp_dir().join(format!("evengia_watch_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&proj);
    std::fs::create_dir_all(proj.join("formas"))?;
    let file = proj.join("formas/bola.sdf.ron");
    std::fs::write(&file, BOLA.replace("RAIO", "0.30"))?;

    let db = AssetDatabase::open(&proj)?;
    let first = db.load_info("formas/bola.sdf.ron")?;
    println!(
        "Carregado `{}` ({:?}): {} partículas",
        first.path,
        first.origin,
        first.asset.particle_count()
    );

    let watcher = db.watch(Duration::from_millis(150))?;
    std::thread::sleep(Duration::from_millis(300));

    let t0 = Instant::now();
    std::fs::write(&file, BOLA.replace("RAIO", "0.45"))?;
    println!("Arquivo alterado (raio 0,30 → 0,45 m)");
    let ev = watcher
        .recv_timeout(Duration::from_secs(5))
        .ok_or("nenhum evento em 5 s")?;
    println!(
        "Evento: {:?} `{}` após {:.0} ms (debounce 150 ms)",
        ev.kind,
        ev.path.display(),
        t0.elapsed().as_secs_f64() * 1e3
    );
    for (path, result) in db.reload_changed(&ev) {
        let asset = result?;
        println!(
            "Recarregado `{path}`: {} partículas",
            asset.particle_count()
        );
    }
    let again = db.load_info("formas/bola.sdf.ron")?;
    println!("Nova carga vem da {:?}", again.origin);

    // arquivo novo e remoção
    let novo = proj.join("formas/caixa.sdf.ron");
    std::fs::write(
        &novo,
        BOLA.replace("Esfera(raio: RAIO)", "Caixa(meias: (0.2, 0.2, 0.2))"),
    )?;
    if let Some(ev) = watcher.recv_timeout(Duration::from_secs(5)) {
        println!("Evento: {:?} `{}`", ev.kind, ev.path.display());
        let caixa = db.load(&ev.path)?;
        println!("  importado: {} partículas", caixa.particle_count());
    }
    std::fs::remove_file(&file)?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        let Some(ev) = watcher.recv_timeout(Duration::from_millis(200)) else {
            continue;
        };
        println!("Evento: {:?} `{}`", ev.kind, ev.path.display());
        if ev.kind == ChangeKind::Removido {
            db.reload_changed(&ev);
            println!(
                "  ainda carregado na memória: {}",
                db.is_loaded("formas/bola.sdf.ron")
            );
            break;
        }
    }
    // mudança no cache não gera evento
    let extra = watcher.drain();
    println!(
        "Eventos restantes (cache em .evengia é ignorado): {}",
        extra.len()
    );
    drop(watcher);
    std::fs::remove_dir_all(&proj)?;
    Ok(())
}
