//! A cena de teste em cada visualização de depuração (temperatura, umidade, tensão, vento,
//! nível de detalhe). Grava um PNG por visualização em `target/a-render/prints/`.
//!
//! `cargo run -p render --example debug_views --release`

#[allow(dead_code)]
#[path = "comum/cena_teste.rs"]
mod cena_teste;

use glam::Vec3;
use render::{CameraPose, DebugView, Projection, QualityPreset, Renderer};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut cena, _hf) = cena_teste::cena_teste();
    cena.environment = cena_teste::meio_dia();
    let mut renderer = Renderer::new_headless()?;
    renderer.set_quality(QualityPreset::Medio);
    let pasta = cena_teste::pasta_prints();
    let padrao = cena_teste::camera_padrao();
    // de perto para ver as restrições dentro das pedras
    let perto = CameraPose::look_at(
        Vec3::new(3.0, 4.5, 9.0),
        Vec3::new(-4.0, 0.5, 0.5),
        Vec3::Y,
        Projection::Perspectiva {
            fov: 55f32.to_radians(),
            near: 0.05,
            far: 400.0,
        },
    );
    for view in DebugView::ALL {
        renderer.set_debug_view(view);
        let camera = if view == DebugView::Tensao {
            &perto
        } else {
            &padrao
        };
        let t = Instant::now();
        let png = renderer.render_to_png(&cena, camera, 1280, 720)?;
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let st = renderer.last_stats();
        let caminho = pasta.join(format!("depuracao_{}.png", view.nome()));
        std::fs::write(&caminho, &png)?;
        println!(
            "{:<12} {ms:7.1} ms | linhas {} | opacas {} | gás {} | água (tri) {}",
            view.nome(),
            st.lines,
            st.opaque_particles,
            st.gas_particles,
            st.water_triangles
        );
    }
    println!("prints em {}", pasta.display());
    Ok(())
}
