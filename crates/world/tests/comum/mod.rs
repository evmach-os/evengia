//! Cenas pequenas para os testes do mundo.

#![allow(dead_code)]

use glam::Vec3;
use sim_core::{Aabb, Dim, Motor};
use std::path::{Path, PathBuf};
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

/// Chão, um monte de terra solto no ar e uma caixa de madeira.
pub fn cena() -> Scene {
    let mut c: Scene = Scene::new("teste", Dim::D3);
    c.seed = 11;
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-8.0, -1.0, -8.0),
        Vec3::new(8.0, 12.0, 8.0),
    ));
    c.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    c.entidades
        .push(bloco("monte", "terra", 1.2).at(Vec3::new(0.0, 1.0, 0.0)));
    c
}

/// Bloco de partículas de lado `l`.
pub fn bloco(id: &str, material: &str, l: f32) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: "bloco".into(),
            params: Value::map_from([
                ("material", Value::from(material)),
                ("tamanho", Value::Vec3(Vec3::splat(l))),
                ("raio", Value::from(0.1)),
            ]),
        },
    )
}

/// Mundo na CPU (o motor não é medido: o teste não depende da máquina).
pub fn mundo(c: Scene) -> World {
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

/// Pasta temporária apagada no fim.
pub struct Pasta(pub PathBuf);

impl Pasta {
    pub fn nova(nome: &str) -> Self {
        let p = std::env::temp_dir().join(format!("evengia-mundo-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("pasta temporária");
        Self(p)
    }

    pub fn caminho(&self) -> &Path {
        &self.0
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
