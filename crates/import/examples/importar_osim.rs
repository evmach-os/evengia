//! Lê `assets/samples/perna2d.osim` (OpenSim 4) e mostra corpos, juntas, músculos e o
//! `BodyDef` convertido para a engine.
//!
//! `cargo run -p import --example importar_osim`

use bodies::JointKind;
use import::{OsimOptions, load_osim, muscle_path_length};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/perna2d.osim");
    let model = load_osim(&path)?;
    println!(
        "Modelo `{}`: {} corpos ({:.2} kg), {} juntas, {} músculos, gravidade {:?}",
        model.name,
        model.bodies.len(),
        model.total_mass(),
        model.joints.len(),
        model.muscles.len(),
        model.gravity
    );
    for b in &model.bodies {
        println!(
            "  corpo {:<8} {:6.3} kg, CM ({:6.3}, {:6.3}, {:6.3})",
            b.name, b.mass, b.mass_center.x, b.mass_center.y, b.mass_center.z
        );
    }
    for j in &model.joints {
        let coords: Vec<String> = j
            .coordinates
            .iter()
            .map(|c| {
                if c.translational {
                    format!(
                        "{} [{:.2} m, {:.2} m] padrão {:.2} m",
                        c.name, c.range.0, c.range.1, c.default_value
                    )
                } else {
                    format!(
                        "{} [{:.0}°, {:.0}°]",
                        c.name,
                        c.range.0.to_degrees(),
                        c.range.1.to_degrees()
                    )
                }
            })
            .collect();
        println!(
            "  junta {:<14} {:<12} {} → {}  {}",
            j.name,
            j.kind,
            j.parent.body,
            j.child.body,
            coords.join(", ")
        );
    }
    for w in &model.warnings {
        println!("  aviso: {w}");
    }

    let def = model.to_body_def(&OsimOptions::default())?;
    println!(
        "BodyDef `{}`: {} ossos, {} juntas, {} músculos; altura {:.3} m, massa {:.2} kg",
        def.name,
        def.bones.len(),
        def.joints.len(),
        def.muscles.len(),
        def.params.height,
        def.params.mass
    );
    for b in &def.bones {
        println!(
            "  osso {:<8} pai {:<8} head ({:6.3},{:6.3},{:6.3}) tail ({:6.3},{:6.3},{:6.3}) comp. {:.3} m, raio {:.3} m, {:.2} kg",
            b.name,
            b.parent.map(|p| def.bones[p].name.as_str()).unwrap_or("-"),
            b.head.x,
            b.head.y,
            b.head.z,
            b.tail.x,
            b.tail.y,
            b.tail.z,
            (b.tail - b.head).length(),
            b.radius,
            b.mass
        );
    }
    for j in &def.joints {
        let kind = match &j.kind {
            JointKind::Hinge { axis, min, max } => format!(
                "dobradiça eixo ({:.2},{:.2},{:.2}) de {:.0}° a {:.0}°",
                axis.x,
                axis.y,
                axis.z,
                min.to_degrees(),
                max.to_degrees()
            ),
            JointKind::Ball { cone } => format!("esférica cone {:.0}°", cone.to_degrees()),
            JointKind::Fixed => "solda".to_string(),
        };
        println!(
            "  junta {:<8} {} → {}: {kind}",
            j.name, def.bones[j.parent].name, def.bones[j.child].name
        );
    }
    println!(
        "  músculo        origem → inserção    Fmax(N)  l_ót(m)  l_tendão(m)  penação  caminho(m)  caminho/(l_ót+l_t)"
    );
    for m in &def.muscles {
        let len = muscle_path_length(m);
        println!(
            "  {:<14} {:<7}→ {:<9} {:7.0}  {:7.4}  {:11.4}  {:6.1}°  {:9.3}  {:6.2}",
            m.name,
            def.bones[m.origin.bone].name,
            def.bones[m.insertion.bone].name,
            m.max_isometric_force,
            m.optimal_fiber_length,
            m.tendon_slack_length,
            m.pennation.to_degrees(),
            len,
            len / (m.optimal_fiber_length + m.tendon_slack_length)
        );
    }
    Ok(())
}
