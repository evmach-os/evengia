//! Tremor das rodas de um carro numa pista de verdade: em cada trecho entre dois marcadores `mapa_*`, põe o
//! carro do jogador na velocidade pedida e mede quanto a suspensão publicada muda de um passo para o outro.
//!
//! `cargo run --release -p api --example rodas_do_carro -- <projeto> <cena>`

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use glam::{Quat, Vec3};
use std::error::Error;
use world::ext::rigidos::RigidosExtension;
use world::{EntityKind, InputEvent};

fn main() -> Result<(), Box<dyn Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [projeto, cena] = &a[..] else {
        return Err("uso: rodas_do_carro <projeto> <cena>".into());
    };
    let mut c = EngineConfig::new(projeto, EngineMode::Runtime).with_scene(cena);
    c.scripts = ScriptHostMode::Off;
    c.tocando = Some(false);
    c.recarga_a_quente = Some(false);
    let h = EngineHandle::open(c)?;
    h.with_mut(|e| -> Result<(), Box<dyn Error>> {
        let carro = e
            .world()
            .defs
            .values()
            .find(|d| {
                d.tags.iter().any(|t| t == "jogador")
                    && matches!(&d.kind, EntityKind::Modelo(m) if m.veiculo.is_some())
            })
            .map(|d| d.id.clone())
            .ok_or("a cena não tem carro com a etiqueta 'jogador'")?;
        let mut pontos: Vec<(u32, Vec3)> = e
            .world()
            .entities
            .values()
            .filter_map(|x| {
                let k = x.id.strip_prefix("mapa_")?.parse().ok()?;
                Some((k, x.transform.translation))
            })
            .collect();
        pontos.sort_by_key(|p| p.0);
        println!("{carro}: {} pontos da pista", pontos.len());
        for kmh in [40.0f32, 80.0, 126.0, 180.0] {
            let v = kmh / 3.6;
            let (mut saltos, mut picos) = (Vec::new(), Vec::new());
            for w in pontos.windows(2) {
                let d = Vec3::new(w[1].1.x - w[0].1.x, 0.0, w[1].1.z - w[0].1.z).normalize();
                let t = sim_core::Transform {
                    translation: w[0].1 + Vec3::Y * 0.05,
                    rotation: Quat::from_rotation_y((-d.x).atan2(-d.z)),
                    ..Default::default()
                };
                e.teleportar(&carro, t)?;
                // assenta parado, depois ganha a velocidade
                for _ in 0..40 {
                    e.step_once();
                }
                let subida = (w[1].1.y - w[0].1.y) / (w[1].1 - w[0].1).length();
                e.definir_velocidade(&carro, d * v + Vec3::Y * subida * v)?;
                let mut antes: Vec<Vec<f32>> = Vec::new();
                for k in 0..45 {
                    e.apply_input(InputEvent::action(&carro, "acelerar", 0.3))?;
                    e.step_once();
                    let x = e.world().extension::<RigidosExtension>();
                    let Some(r) = x.and_then(|x| x.veiculo(&carro)) else {
                        return Err("o carro sumiu".into());
                    };
                    let agora: Vec<f32> = r.rodas.iter().map(|r| r.comprimento * 1000.0).collect();
                    if k > 15
                        && let [.., a, b] = &antes[..]
                    {
                        for i in 0..agora.len() {
                            saltos.push((agora[i] - b[i]).abs());
                            let volta = (b[i] - a[i]) * (b[i] - agora[i]) > 0.0;
                            picos.push(if volta {
                                (b[i] - a[i]).abs().min((b[i] - agora[i]).abs())
                            } else {
                                0.0
                            });
                        }
                    }
                    antes.push(agora);
                }
            }
            let p = |v: &mut Vec<f32>, q: f32| {
                v.sort_by(f32::total_cmp);
                v[((v.len() - 1) as f32 * q) as usize]
            };
            println!(
                "{kmh:5.0} km/h  variação p50 {:5.2}  p99 {:6.2}  máx {:6.2} mm | pico de um passo p99 \
                 {:6.2}  máx {:6.2} mm",
                p(&mut saltos, 0.5),
                p(&mut saltos, 0.99),
                p(&mut saltos, 1.0),
                p(&mut picos, 0.99),
                p(&mut picos, 1.0)
            );
        }
        Ok(())
    })
}
