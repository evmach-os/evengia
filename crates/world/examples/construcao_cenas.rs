//! Construções de peças reais nas cenas do modelo de projeto: monta `cenas/inicial.scene.ron`
//! com uma casa de pedra com chaminé (prefab `casa`), `cenas/inicial_2d.scene.ron` (ponte de madeira
//! quebrada no 2D, prefab `ponte`) e uma vila com os prefabs `mercado` (barracas + armazém) e
//! `acampamento` (tendas, lenha), roda 10 s de cada e confere que as construções ficam de pé:
//! topo, partículas que desceram mais de 15 cm e ligações de ligante rompidas, por segundo.
//!
//! `cargo run -p world --example construcao_cenas --release [-- inicial|2d|vila]`

use sim_core::{Dim, DistanceKind, SimEvent};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;
use world::{EntityKind, Project, Scene, SceneEntity, Value, World, WorldOptions};

/// Partículas das entidades de construção (ids terminados em `construcao`, `barraca_*`,
/// `tenda_*` e `lenha`) com a altura inicial de cada uma.
fn construcoes(w: &World) -> BTreeMap<String, Vec<(u32, f32)>> {
    let mut m = BTreeMap::new();
    for (id, e) in &w.entities {
        let ultimo = id.rsplit('/').next().unwrap_or(id);
        let eh = ultimo == "construcao"
            || ultimo.starts_with("barraca_")
            || ultimo.starts_with("tenda_")
            || ultimo == "lenha";
        if eh && !e.particulas.is_empty() {
            let v = e
                .particulas
                .iter()
                .map(|&i| (i, w.sim.particles.pos[i as usize].y))
                .collect();
            m.insert(id.clone(), v);
        }
    }
    m
}

fn rodar(mut w: World, segundos: u32) {
    let alvo = construcoes(&w);
    println!(
        "  {} partículas no mundo, {} entidades, subpassos {}, iterações {}",
        w.sim.particles.alive_count(),
        w.entities.len(),
        w.sim.config.substeps,
        w.sim.config.iterations
    );
    for d in &w.diagnosticos {
        println!("  diagnóstico: {d}");
    }
    for (id, ps) in &alvo {
        let topo = ps.iter().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        println!("  {id}: {} partículas, topo {topo:.2} m", ps.len());
    }
    let mut quebras = 0usize;
    let t0 = Instant::now();
    let mut passos = 0u64;
    for s in 1..=segundos {
        for _ in 0..60 {
            let ev = w.step();
            quebras += ev
                .iter()
                .filter(|e| {
                    matches!(
                        e.fisica,
                        Some(SimEvent::Break {
                            kind: DistanceKind::Ligante(_),
                            ..
                        })
                    )
                })
                .count();
            passos += 1;
        }
        let mut linha = Vec::new();
        for (id, ps) in &alvo {
            let p = &w.sim.particles;
            let mut topo = f32::NEG_INFINITY;
            let mut desceram = 0;
            for &(i, y0) in ps {
                if !p.is_alive(i) {
                    continue;
                }
                let y = p.pos[i as usize].y;
                topo = topo.max(y);
                if y < y0 - 0.15 {
                    desceram += 1;
                }
            }
            let curto = id.split('/').next_back().unwrap_or(id);
            let dono = id.split('/').next().unwrap_or(id);
            linha.push(format!("{dono}/{curto} topo {topo:.2} desceram {desceram}"));
        }
        println!(
            "  t = {s:2} s ({:.0} ms/passo, ligações rompidas {quebras}): {}",
            t0.elapsed().as_secs_f64() * 1000.0 / passos as f64,
            linha.join("; ")
        );
    }
}

/// Mapa peça → partículas no estado da entidade: poses das peças, e o mesmo depois de tirar as
/// partículas do `Sim` e devolvê-las com índices novos e embaralhados (como os níveis de
/// detalhe fazem): o mapa é religado pela última posição de cada ponto.
fn teste_pecas(w: &mut World, id: &str) {
    let Some(pecas) = w.entity_pieces(id) else {
        println!("  {id}: sem peças");
        return;
    };
    let n = pecas.len();
    let pontos: usize = pecas.iter().map(|p| p.particulas.len()).sum();
    let antes = w.entity_piece_poses(id);
    println!(
        "  {id}: {n} peças, {pontos} pontos; poses: {} (ex.: {:?} {} em ({:.2}, {:.2}, {:.2}))",
        antes.len(),
        antes.first().map(|p| p.tipo),
        antes.first().map(|p| p.material.as_str()).unwrap_or(""),
        antes.first().map_or(0.0, |p| p.centro.x),
        antes.first().map_or(0.0, |p| p.centro.y),
        antes.first().map_or(0.0, |p| p.centro.z)
    );
    // tira e devolve as partículas da entidade com índices novos
    let mut ids = w
        .entity(id)
        .map(|e| e.particulas.clone())
        .unwrap_or_default();
    ids.sort_unstable();
    let set = sim_lod::PreservedSet::capture(&w.sim, &w.materiais, &ids);
    w.sim.despawn_particles(&ids);
    // ocupa parte dos índices livres com partículas soltas longe dali (embaralha a ordem)
    let mut soltas = Vec::new();
    for k in 0..(ids.len() / 3) {
        soltas.push(w.sim.spawn_particle(sim_core::ParticleDesc {
            pos: glam::Vec3::new(30.0 + (k % 50) as f32 * 0.2, 20.0, (k / 50) as f32 * 0.2),
            radius: 0.05,
            ..sim_core::ParticleDesc::default()
        }));
    }
    let novos = set.restore(&mut w.sim, &w.materiais);
    w.sim.despawn_particles(&soltas);
    w.refresh_entity_particles();
    w.step();
    let depois = w.entity_piece_poses(id);
    let mut desvio = 0.0f32;
    for (a, b) in antes.iter().zip(&depois) {
        desvio = desvio.max((a.centro - b.centro).length());
    }
    let mudaram = ids.iter().zip(&novos).filter(|(a, b)| a != b).count();
    println!(
        "  depois de tirar e devolver {} partículas ({} com índice novo): {} poses, maior desvio \
         de centro {:.4} m, peças inteiras {}",
        ids.len(),
        mudaram,
        depois.len(),
        desvio,
        depois.iter().filter(|p| p.inteira >= 1.0).count()
    );
}

fn prefab(id: &str, caminho: &str, params: &[(&str, Value)], x: f32, z: f32) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Prefab {
            caminho: caminho.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            overrides: BTreeMap::new(),
        },
    )
    .at(glam::Vec3::new(x, 0.0, z))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    let modelo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-exemplo-construcao-cenas");
    let _ = std::fs::remove_dir_all(&pasta);
    Project::create_from_template(&pasta, "Construções", &modelo)?;
    if arg.is_empty() || arg == "inicial" {
        println!("\n== cenas/inicial.scene.ron (casa de pedra com chaminé) ==");
        let t = Instant::now();
        let arquivo = pasta.join("cenas/inicial.scene.ron");
        let mut cena: Scene = Scene::load(&arquivo)?;
        cena.entidades.push(prefab(
            "casa1",
            "prefabs/casa.prefab.ron",
            &[
                ("material", Value::from("pedra")),
                ("com_chamine", Value::Bool(true)),
            ],
            -7.0,
            -5.0,
        ));
        cena.save(&arquivo)?;
        let mut w: World = World::from_project_scene(&pasta, "cenas/inicial.scene.ron", vec![])?;
        println!("  montada em {:.2} s", t.elapsed().as_secs_f64());
        teste_pecas(&mut w, "casa1/construcao");
        rodar(w, 10);
    }
    if arg.is_empty() || arg == "2d" {
        println!("\n== cenas/inicial_2d.scene.ron (ponte de madeira quebrada, 2D) ==");
        let w: World = World::from_project_scene(&pasta, "cenas/inicial_2d.scene.ron", vec![])?;
        rodar(w, 10);
    }
    if arg.is_empty() || arg == "vila" {
        println!("\n== vila: mercado (barracas + armazém de tijolo) e acampamento ==");
        let mut cena: Scene = Scene::new("Vila", Dim::D3);
        cena.seed = 5;
        cena.entidades.push(SceneEntity::new(
            "chao",
            EntityKind::Gerador {
                tipo: "plano".into(),
                params: Value::from_ron(r#"{"material": "terra"}"#)?,
            },
        ));
        cena.entidades.push(prefab(
            "mercado",
            "prefabs/mercado.prefab.ron",
            &[
                ("barracas", Value::Int(3)),
                ("material", Value::from("tijolo")),
            ],
            0.0,
            0.0,
        ));
        cena.entidades.push(prefab(
            "acampamento",
            "prefabs/acampamento.prefab.ron",
            &[("tendas", Value::Int(2)), ("acesa", Value::Bool(false))],
            0.0,
            -12.0,
        ));
        let w = World::from_scene(cena, WorldOptions::for_project(&pasta))?;
        rodar(w, 10);
    }
    Ok(())
}
