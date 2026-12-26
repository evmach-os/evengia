//! Materiais biológicos padrão dos corpos (osso, pele, gordura, músculo, cartilagem).
//!
//! A biblioteca de materiais do projeto (`assets/materials/`) tem precedência: estas definições
//! só entram no registro quando o nome ainda não existe, para que um corpo funcione mesmo numa
//! cena sem a biblioteca carregada.

use materials::{MaterialDef, MaterialRegistry, VisualDef};
use sim_core::MaterialParams;

/// Nomes dos materiais biológicos padrão.
pub const BODY_MATERIALS: [&str; 5] = ["osso", "pele", "gordura", "musculo", "cartilagem"];

fn def(
    name: &str,
    display: &str,
    sound: &str,
    physics: MaterialParams,
    color: [f32; 3],
) -> MaterialDef {
    MaterialDef {
        version: materials::MATERIAL_FORMAT_VERSION,
        name: name.into(),
        display_name: display.into(),
        sound: sound.into(),
        physics,
        visual: VisualDef {
            color,
            wet_color: [color[0] * 0.8, color[1] * 0.8, color[2] * 0.8],
            burnt_color: [0.1, 0.06, 0.04],
            frozen_color: [0.8, 0.85, 0.9],
            roughness: 0.6,
            emissive: 0.0,
            opacity: 1.0,
        },
        ..MaterialDef::default()
    }
}

/// Definições padrão dos materiais biológicos.
pub fn body_materials() -> Vec<MaterialDef> {
    let base = MaterialParams::default();
    vec![
        def(
            "osso",
            "Osso",
            "osso",
            MaterialParams {
                density: 1900.0,
                stiffness: 1.0,
                friction: 0.6,
                restitution: 0.2,
                thermal_conductivity: 0.32,
                specific_heat: 1300.0,
                melting_point: f32::INFINITY,
                tear_resistance: 0.02,
                ..base
            },
            [0.9, 0.87, 0.78],
        ),
        def(
            "pele",
            "Pele",
            "carne",
            MaterialParams {
                density: 1100.0,
                stiffness: 0.35,
                friction: 0.9,
                restitution: 0.05,
                thermal_conductivity: 0.37,
                specific_heat: 3400.0,
                ignition_point: 420.0,
                heat_value: 1.5e7,
                water_absorption: 0.15,
                tear_resistance: 0.8,
                ..base
            },
            [0.86, 0.67, 0.55],
        ),
        def(
            "gordura",
            "Gordura",
            "carne",
            MaterialParams {
                density: 900.0,
                stiffness: 0.12,
                friction: 0.6,
                restitution: 0.02,
                thermal_conductivity: 0.21,
                specific_heat: 2350.0,
                ignition_point: 380.0,
                heat_value: 3.8e7,
                tear_resistance: 0.6,
                ..base
            },
            [0.96, 0.88, 0.6],
        ),
        def(
            "musculo",
            "Músculo",
            "carne",
            MaterialParams {
                density: 1060.0,
                stiffness: 0.3,
                friction: 0.7,
                restitution: 0.03,
                thermal_conductivity: 0.49,
                specific_heat: 3420.0,
                ignition_point: 450.0,
                heat_value: 1.2e7,
                water_absorption: 0.05,
                tear_resistance: 0.5,
                ..base
            },
            [0.62, 0.15, 0.14],
        ),
        def(
            "cartilagem",
            "Cartilagem",
            "carne",
            MaterialParams {
                density: 1100.0,
                stiffness: 0.7,
                friction: 0.2,
                restitution: 0.3,
                thermal_conductivity: 0.4,
                specific_heat: 3500.0,
                tear_resistance: 0.3,
                ..base
            },
            [0.85, 0.88, 0.9],
        ),
    ]
}

/// Acrescenta ao registro os materiais biológicos que ainda não existem e devolve quantos
/// foram acrescentados. Materiais de mesmo nome já registrados não são tocados.
pub fn ensure_body_materials(registry: &mut MaterialRegistry) -> usize {
    let mut added = 0;
    for d in body_materials() {
        if registry.try_id(&d.name).is_none() {
            registry.insert(d);
            added += 1;
        }
    }
    added
}
