//! Árvore cortada: a madeira que caiu num chão plano para, em vez de andar sozinha.

use glam::Vec3;
use sim_core::{Dim, Motor};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

const DT: f32 = 1.0 / 60.0;
const CORTE: f32 = 1.2;

fn mundo(especie: &str, motor: Motor) -> World {
    let gerador = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let mut c = Scene::new("madeira", Dim::D3);
    (c.sim.dt, c.sim.substeps) = (DT, 4);
    c.ambiente.vento.velocidade = 0.0;
    c.ambiente.vento.rajada = 0.0;
    let arvore = Value::map_from([
        ("especie", Value::from(especie)),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(21)),
        ("espacamento", Value::Float(0.1)),
        ("folhas_por_ponta", Value::Int(1)),
        ("umidade", Value::Float(0.1)),
    ]);
    c.entidades = vec![
        gerador("chao", "plano", Value::map_from([("material", "terra")])),
        gerador("arvore", "arvore", arvore),
    ];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(motor);
    w
}

fn rodar(w: &mut World, s: f32) {
    for _ in 0..(s / DT) as u32 {
        w.step();
    }
}

/// Sem o atrito no corpo inteiro ela andava de 3 a 4 m em 10 s, sem perder energia. O que resta, quando resta, são
/// milímetros por segundo: uma folha presa entre galhos que balança não deixa a árvore dormir.
#[test]
fn madeira_caida_para() {
    let mut motores = vec![Motor::Cpu];
    if sim_core::gpu::enable_shared(true).is_ok() {
        motores.push(Motor::Gpu);
    }
    let mut ruins = Vec::new();
    for motor in motores {
        for especie in ["Carvalho", "Pinheiro"] {
            let mut w = mundo(especie, motor);
            rodar(&mut w, 0.5);
            let folha = w.materiais.id("folha");
            let p = &w.sim.particles;
            let madeira: Vec<usize> = (w.entities["arvore"].particulas.iter())
                .filter(|&&i| p.is_alive(i) && p.material[i as usize] != folha)
                .map(|&i| i as usize)
                .collect();
            let y = |i: usize| w.sim.particles.pos[i].y;
            let alto = madeira.iter().map(|&i| y(i)).fold(0.0, f32::max);
            let ligas: Vec<usize> = (w.sim.constraints.distance.iter().enumerate())
                .filter(|(_, d)| (y(d.a as usize) - CORTE) * (y(d.b as usize) - CORTE) <= 0.0)
                .map(|(k, _)| k)
                .collect();
            assert!(w.sim.break_distances(&ligas) > 0);
            // o empurrão de quem derruba
            for &i in &madeira {
                let h = w.sim.particles.pos[i].y;
                if h > CORTE {
                    w.sim.particles.vel[i].x += 1.5 * h / alto;
                }
            }
            rodar(&mut w, 30.0);
            let antes: Vec<Vec3> = madeira.iter().map(|&i| w.sim.particles.pos[i]).collect();
            rodar(&mut w, 10.0);
            let p = &w.sim.particles;
            let andou = (madeira.iter().zip(&antes))
                .map(|(&i, x)| p.pos[i].distance(*x))
                .fold(0.0, f32::max);
            let acordadas = madeira
                .iter()
                .filter(|&&i| p.inv_mass[i] > 0.0 && !w.sim.dormindo(i as u32))
                .count();
            println!(
                "{motor:?} {especie}: dos 30 aos 40 s a madeira anda até {andou:.4} m; {acordadas} de {} acordadas",
                madeira.len()
            );
            if andou > 0.05 {
                ruins.push(format!("{motor:?} {especie}: {andou}"));
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}
