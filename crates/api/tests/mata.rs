//! Personagens atravessam uma mata fechada: os troncos entram na navegação à medida que eles andam, e ninguém
//! passa por dentro de um.

#[path = "../examples/comum/mod.rs"]
mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use comum::ProjetoTemporario;
use glam::{Vec2, Vec3};
use sim_core::Collider;
use world::ext::mata::e_tronco;
use world::{InputEvent, Value, ValueMap};

const CENA: &str = r#"(version: 2, nome: "mata", dim: D3, seed: 1,
    sim: (dt: 0.016666668, substeps: 4, gravity: (0.0, -9.81, 0.0),
          bounds: Some((min: (-48.0, -2.0, -24.0), max: (48.0, 20.0, 24.0)))),
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (id: "mata", kind: Gerador(tipo: "mata", params: {"seed": 5, "tamanho": [60.0, 48.0],
            "densidade": 390.0, "clareiras": 0.0, "formas": 1, "mudas": 0.0,
            "especies": [{"especie": "Carvalho", "idades": [14.0]}]})),
        (id: "a0", transform: (translation: (-36.0, 0.05, -8.0)),
         kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3, velocidade: 4.0))))),
        (id: "a1", transform: (translation: (-36.0, 0.05, 0.0)),
         kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3, velocidade: 4.0))))),
        (id: "a2", transform: (translation: (-36.0, 0.05, 8.0)),
         kind: Modelo((caminho: "forma:capsula", personagem: Some((altura: 1.75, raio: 0.3, velocidade: 4.0))))),
    ])"#;

#[test]
fn personagens_atravessam_a_mata_sem_entrar_em_tronco() {
    let p = ProjetoTemporario::novo("mata").expect("projeto");
    std::fs::write(p.raiz().join("cenas/mata.scene.ron"), CENA).expect("cena");
    let mut c = EngineConfig::new(p.raiz(), EngineMode::Editor).with_scene("cenas/mata.scene.ron");
    c.scripts = ScriptHostMode::Off;
    c.recarga_a_quente = Some(false);
    let h = EngineHandle::open(c).expect("engine");
    h.with_mut(|e| {
        e.step(30);
        let destino = |k: usize| Vec3::new(36.0, 0.0, 8.0 * k as f32 - 8.0);
        for k in 0..3 {
            let mut params = ValueMap::new();
            params.insert("destino".into(), Value::Vec3(destino(k)));
            e.apply_input(InputEvent::Acao {
                entidade: format!("a{k}"),
                acao: "andar_ate".into(),
                valor: 1.0,
                eixo: Vec2::ZERO,
                params,
            })
            .expect("ação");
        }
        let mut chegou = [None; 3];
        let (mut vistos, mut menor) = (0, f32::INFINITY);
        for passo in 0..40 * 60 {
            e.step(1);
            let w = e.world();
            let m = w.extension::<world::ext::mata::MataExtension>().expect("mata");
            let troncos: Vec<(Vec2, f32)> = (w.sim.colliders.iter())
                .filter(|c| e_tronco(m.matas(), &c.shape))
                .filter_map(|c| match &c.shape {
                    Collider::Capsule { a, radius, .. } => Some((Vec2::new(a.x, a.z), *radius)),
                    _ => None,
                })
                .collect();
            vistos = vistos.max(troncos.len());
            for (k, chegou) in chegou.iter_mut().enumerate() {
                let q = w.entity_position(&format!("a{k}")).expect("posição");
                let q2 = Vec2::new(q.x, q.z);
                for (t, r) in &troncos {
                    menor = menor.min(t.distance(q2) - r - 0.3);
                }
                if q2.distance(Vec2::new(destino(k).x, destino(k).z)) < 1.0 {
                    chegou.get_or_insert(passo);
                }
            }
        }
        println!("chegaram em {chegou:?} passos; até {vistos} troncos com corpo; menor folga {menor:.2} m");
        assert!(vistos > 20, "a mata não tem troncos: {vistos}");
        assert!(chegou.iter().all(Option::is_some), "ficou no caminho: {chegou:?}");
        // o tronco é inclinado: a folga é medida no pé
        assert!(menor > -0.1, "entrou {menor} m num tronco");
    });
    h.shutdown();
}
