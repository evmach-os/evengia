//! Prints headless da cena de teste (terreno, ~100 mil partículas de areia, cascalho e pedra,
//! lago reconstruído por superfície, corpo mole reconstruído, fumaça, vapor e névoa) ao
//! meio-dia e ao entardecer nos três presets, mais noite e chuva no preset médio. Grava PNGs em
//! `target/a-render/prints/` e mede o tempo de cada print.
//!
//! `cargo run -p render --example print_headless --release [-- --largura 1280 --altura 720]`

#[allow(dead_code)]
#[path = "comum/cena_teste.rs"]
mod cena_teste;

use render::{QualityPreset, Renderer};
use std::time::Instant;

fn arg(nome: &str, padrao: u32) -> u32 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == nome)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(padrao)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let largura = arg("--largura", 1280);
    let altura = arg("--altura", 720);
    let t0 = Instant::now();
    let (mut cena, _hf) = cena_teste::cena_teste();
    let por_tipo = |k: render::ParticleKind| cena.particles.iter().filter(|p| p.kind == k).count();
    println!(
        "cena montada em {:.0} ms: {} partículas (sólidas {}, granulares {}, líquidas {}, gás {})",
        t0.elapsed().as_secs_f64() * 1000.0,
        cena.particles.len(),
        por_tipo(render::ParticleKind::Solido),
        por_tipo(render::ParticleKind::Granular),
        por_tipo(render::ParticleKind::Liquido),
        por_tipo(render::ParticleKind::Gas),
    );

    let t1 = Instant::now();
    let mut renderer = Renderer::new_headless()?;
    if let Some(info) = renderer.adapter_info() {
        println!(
            "GPU: {} ({:?}) — renderer criado em {:.0} ms",
            info.name,
            info.backend,
            t1.elapsed().as_secs_f64() * 1000.0
        );
    }
    let camera = cena_teste::camera_padrao();
    let pasta = cena_teste::pasta_prints();

    let mut casos: Vec<(String, QualityPreset, render::Environment)> = Vec::new();
    for preset in QualityPreset::ALL {
        casos.push((
            format!("meio_dia_{}", preset.nome()),
            preset,
            cena_teste::meio_dia(),
        ));
        casos.push((
            format!("entardecer_{}", preset.nome()),
            preset,
            cena_teste::entardecer(),
        ));
    }
    casos.push((
        "noite_medio".into(),
        QualityPreset::Medio,
        cena_teste::noite(),
    ));
    casos.push((
        "chuva_medio".into(),
        QualityPreset::Medio,
        cena_teste::chuva(),
    ));

    for (nome, preset, env) in casos {
        cena.environment = env;
        renderer.set_quality(preset);
        let t = Instant::now();
        let img = renderer.render_to_rgba(&cena, &camera, largura, altura)?;
        let ms_render = t.elapsed().as_secs_f64() * 1000.0;
        let png = render::encode_png(&img)?;
        let ms_total = t.elapsed().as_secs_f64() * 1000.0;
        let st = *renderer.last_stats();
        let caminho = pasta.join(format!("{nome}.png"));
        std::fs::write(&caminho, &png)?;
        println!(
            "{nome:<20} {ms_render:7.1} ms imagem | {ms_total:7.1} ms com PNG | cpu {:.1} ms (superfície {:.1} ms{}, {} tri, {} blocos) | gpu+leitura {:.1} ms | opacas {} gás {} água {} chuva {}",
            st.cpu_ms,
            st.surface_ms,
            if st.surface_cached { ", cache" } else { "" },
            st.water_triangles,
            st.surface_blocks,
            st.readback_ms,
            st.opaque_particles,
            st.gas_particles,
            st.liquid_particles,
            st.rain_streaks,
        );
    }
    // Um segundo print igual mede o caso típico (recursos e superfície já prontos).
    cena.environment = cena_teste::meio_dia();
    renderer.set_quality(QualityPreset::Alto);
    let t = Instant::now();
    let png = renderer.render_to_png(&cena, &camera, largura, altura)?;
    println!(
        "repetição (alto, meio-dia): {:.1} ms até o PNG ({} KiB)",
        t.elapsed().as_secs_f64() * 1000.0,
        png.len() / 1024
    );
    println!("prints em {}", pasta.display());
    Ok(())
}
