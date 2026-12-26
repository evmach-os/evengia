//! Clima: 24 horas simuladas com aceleração do relógio (1 s de física = 48 min do dia). Mostra o
//! ciclo de temperatura do ar, uma nuvem chovendo (partículas de água criadas no ar), a água
//! parada evaporando e devolvendo umidade ao ar, a superfície de um monte de terra acompanhando a
//! temperatura do ar, uma nascente e um vento regional.
//!
//! `cargo run -p world --example clima`

use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim, Phase};
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, SourceDef, Value, World, WorldOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut c: Scene = Scene::new("Um dia de verão", Dim::D3);
    c.seed = 11;
    c.sim.dt = 1.0 / 30.0;
    c.sim.substeps = 2;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-12.0, -1.0, -12.0),
        Vec3::new(12.0, 20.0, 12.0),
    ));
    let a = &mut c.ambiente;
    a.hora_inicial = 0.0;
    a.dia_do_ano = 15.0;
    a.latitude = -23.5;
    a.temperatura_media = 22.0;
    a.amplitude_diaria = 7.0;
    a.amplitude_sazonal = 5.0;
    a.umidade_base = 0.6;
    a.aceleracao_tempo = 2880.0;
    a.grade_clima.celula = 8.0;
    a.grade_clima.passo = 0.5;
    a.grade_clima.velocidade_parada = 0.3;
    // Evaporação acelerada para caber num exemplo curto (o padrão é ~14 h de vida a 25 °C).
    a.grade_clima.taxa_evaporacao = 2e-4;
    a.grade_clima.tau_superficie = 1800.0;

    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades.push(
        SceneEntity::new(
            "monte",
            EntityKind::Gerador {
                tipo: "bloco".into(),
                params: Value::map_from([
                    ("material", Value::from("terra")),
                    ("tamanho", Value::Vec3(Vec3::new(3.0, 0.6, 3.0))),
                    ("raio", Value::from(0.1)),
                    ("temperatura", Value::from(5.0)),
                ]),
            },
        )
        .at(Vec3::new(-6.0, 0.3, -6.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "nuvem",
            EntityKind::Fonte(SourceDef::Nuvem {
                umidade: 1.0,
                altitude: 15.0,
                area: Vec2::new(5.0, 5.0),
                taxa: 400.0,
                deriva: false,
            }),
        )
        .at(Vec3::new(3.0, 0.0, 3.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "nascente",
            EntityKind::Fonte(SourceDef::Nascente {
                taxa: 0.05,
                material: "agua".into(),
                velocidade: Vec3::new(0.0, 0.5, 0.0),
            }),
        )
        .at(Vec3::new(8.0, 0.2, -8.0)),
    );
    c.entidades.push(
        SceneEntity::new(
            "vento_encosta",
            EntityKind::Fonte(SourceDef::Vento {
                direcao: Vec3::new(-1.0, 0.0, 0.0),
                velocidade: 5.0,
                rajada: 1.5,
                area: Some(Vec3::new(4.0, 10.0, 4.0)),
            }),
        )
        .at(Vec3::new(8.0, 0.0, 8.0)),
    );

    let mut w = World::from_scene(c, WorldOptions::default())?;
    let agua = w.material_id("agua");
    let centro = Vec3::new(0.0, 1.0, 0.0);
    println!(
        "grade do clima: {}×{} células de {} m; aceleração {}× (1 s de física = {} min)",
        w.climate.nx,
        w.climate.nz,
        w.climate.cell_size(),
        w.clock.aceleracao,
        w.clock.aceleracao / 60.0
    );
    println!(
        "{:>5} {:>7} {:>5} {:>6} {:>8} {:>7} {:>7} {:>6} {:>8} {:>9}",
        "hora", "ar °C", "UR", "nuvem", "chuva", "gotas", "evapor.", "água", "monte °C", "vento"
    );
    let monte = w.entity_particles("monte");
    let t0 = Instant::now();
    let passos_por_hora = (3600.0 / (w.sim.config.dt as f64 * w.clock.aceleracao)).round() as u32;
    let mut eventos = Vec::new();
    let mut max_t = f32::MIN;
    let mut min_t = f32::MAX;
    for h in 0..=24 {
        if h > 0 {
            for _ in 0..passos_por_hora {
                w.step();
                for e in &w.events {
                    if e.tipo.starts_with("climate.") {
                        eventos.push(format!("{} às {}", e.tipo, w.clock.label()));
                    }
                }
            }
        }
        let s = w.climate_at(centro);
        max_t = max_t.max(s.temperatura);
        min_t = min_t.min(s.temperatura);
        let viva_agua = w
            .sim
            .particles
            .alive()
            .filter(|&i| w.sim.particles.material[i as usize] == agua)
            .count();
        let superficie: Vec<f32> = monte
            .iter()
            .filter(|&&i| {
                w.sim.particles.is_alive(i) && w.sim.particles.phase[i as usize] == Phase::Solid
            })
            .map(|&i| w.sim.particles.temperature[i as usize])
            .collect();
        let topo = superficie.iter().copied().fold(f32::MIN, f32::max);
        if h % 2 == 0 {
            let nuvem = w.climate.nuvens.first().map_or(0.0, |n| n.humidity());
            println!(
                "{:>5} {:>7.1} {:>5.2} {:>6.2} {:>5.0}mm/h {:>7} {:>7} {:>6} {:>8.1} {:>8.1}",
                format!("{:02}:00", w.clock.hour_of_day().round() as u32 % 24),
                s.temperatura,
                s.umidade_relativa,
                nuvem,
                w.climate.nuvens.first().map_or(0.0, |n| n.rain_rate()),
                w.climate.stats.gotas_criadas,
                w.climate.stats.evaporadas,
                viva_agua,
                topo,
                w.climate.global_wind().length()
            );
        }
    }
    println!(
        "\n24 h em {:.1} s de relógio de parede ({} passos); ar entre {min_t:.1} e {max_t:.1} °C",
        t0.elapsed().as_secs_f64(),
        w.sim.step_index
    );
    let st = w.climate.stats;
    println!(
        "gotas de chuva {}, nascente {}, evaporadas {} ({:.1} kg devolvidos ao ar), chuva média {:.1} mm",
        st.gotas_criadas, st.nascente_criadas, st.evaporadas, st.massa_evaporada_kg, st.chuva_mm
    );
    for e in &eventos {
        println!("evento: {e}");
    }
    let regiao = Aabb::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(12.0, 20.0, 12.0));
    let media = w.climate.region_average(&regiao);
    println!(
        "consulta por região (para o sim-lod): {:.1} °C, UR {:.2}, {:.1} mm/h, vento {:.1} m/s, {:.1} hPa",
        media.temperatura,
        media.umidade_relativa,
        media.precipitacao,
        media.vento.length(),
        media.pressao
    );
    println!(
        "campos de vento na simulação: {}; vento global {:.2?}",
        w.sim.force_fields.len(),
        w.sim.config.wind
    );
    if st.gotas_criadas == 0 || st.evaporadas == 0 || max_t - min_t < 5.0 {
        return Err("o clima não se comportou como esperado".into());
    }
    Ok(())
}
