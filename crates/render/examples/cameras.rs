//! Simula 5 s passando por todos os modos de câmera (livre, órbita, fixa, fixa olhando o alvo,
//! terceira pessoa, cabeça, trilho, 2D lateral e 2D superior) com transições suaves, imprime as
//! poses e grava um PNG por modo (e um no meio de uma transição perspectiva → ortográfica) em
//! `target/a-render/prints/`.
//!
//! `cargo run -p render --example cameras --release`

#[allow(dead_code)]
#[path = "comum/cena_teste.rs"]
mod cena_teste;

use glam::{Quat, Vec2, Vec3};
use render::{
    CameraPose, CameraRig, CameraSwitcher, CameraWorld, FlyInput, ParticleKind, Projection,
    QualityPreset, RenderParticle, RenderScene, Renderer,
};
use sim_core::Heightfield;
use std::time::Instant;
use world::camera::{CameraDef, CameraMode, CameraTransition, OrbitCenter, RailLook};

/// Mundo de exemplo: um personagem andando em círculo no terreno e um muro.
struct MundoExemplo {
    hf: Heightfield,
    t: f32,
    muro_min: Vec3,
    muro_max: Vec3,
}

const CENTRO_CAMINHO: Vec2 = Vec2::new(-2.0, 8.0);
const RAIO_CAMINHO: f32 = 4.0;

impl MundoExemplo {
    fn heroi(&self) -> (Vec3, Quat) {
        let a = self.t * 0.6;
        let x = CENTRO_CAMINHO.x + a.cos() * RAIO_CAMINHO;
        let z = CENTRO_CAMINHO.y + a.sin() * RAIO_CAMINHO;
        let y = self.hf.height_at(x, z);
        // frente = tangente do círculo (sentido anti-horário visto de cima)
        let frente = Vec3::new(-a.sin(), 0.0, a.cos());
        let yaw = (-frente.x).atan2(-frente.z);
        (Vec3::new(x, y, z), Quat::from_rotation_y(yaw))
    }

    fn raio_muro(&self, o: Vec3, d: Vec3) -> Option<f32> {
        // interseção raio × caixa (método das placas)
        let inv = Vec3::ONE / d;
        let t0 = (self.muro_min - o) * inv;
        let t1 = (self.muro_max - o) * inv;
        let tmin = t0.min(t1).max_element();
        let tmax = t0.max(t1).min_element();
        (tmax >= tmin.max(0.0)).then_some(tmin.max(0.0))
    }
}

impl CameraWorld for MundoExemplo {
    fn entity_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        (id == "heroi").then(|| self.heroi())
    }

    fn head_eye_pose(&self, id: &str) -> Option<(Vec3, Quat)> {
        if id != "heroi" {
            return None;
        }
        let (p, r) = self.heroi();
        // balanço da caminhada move a visão
        let passo = (self.t * 7.0).sin();
        let olho =
            p + Vec3::Y * (1.66 + passo.abs() * 0.035) + r * Vec3::new(passo * 0.02, 0.0, -0.12);
        let olhar =
            r * Quat::from_rotation_x(-0.18 + passo * 0.015) * Quat::from_rotation_z(passo * 0.02);
        Some((olho, olhar))
    }

    fn raycast(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        let mut best = self.raio_muro(origin, direction).filter(|t| *t <= max);
        // terreno: marcha em passos de 5 cm
        let mut t = 0.0;
        while t < max.min(best.unwrap_or(max)) {
            let p = origin + direction * t;
            if p.y < self.hf.height_at(p.x, p.z) {
                best = Some(best.map_or(t, |b: f32| b.min(t)));
                break;
            }
            t += 0.05;
        }
        best
    }
}

fn graus(v: f32) -> f32 {
    v.to_degrees()
}

fn descreve(p: &CameraPose) -> String {
    let f = p.forward();
    let proj = match p.projection {
        Projection::Perspectiva { fov, .. } => format!("persp fov {:.1}°", graus(fov)),
        Projection::Ortografica { meia_altura, .. } => format!("orto ½alt {meia_altura:.1} m"),
        Projection::Mista {
            fov,
            meia_altura,
            t,
            ..
        } => {
            format!(
                "mista t={t:.2} (fov {:.1}°, ½alt {meia_altura:.1})",
                graus(fov)
            )
        }
    };
    format!(
        "pos ({:6.2}, {:5.2}, {:6.2}) frente ({:5.2}, {:5.2}, {:5.2}) {proj}",
        p.position.x, p.position.y, p.position.z, f.x, f.y, f.z
    )
}

fn cena_com_heroi(base: &RenderScene, mundo: &MundoExemplo, esconder_cabeca: bool) -> RenderScene {
    let mut cena = base.clone();
    let (p, r) = mundo.heroi();
    let cor = [0.55, 0.06, 0.04, 1.0];
    let pele = [0.75, 0.45, 0.3, 1.0];
    let raio = 0.05;
    // corpo em cápsula de partículas (pernas, tronco) e cabeça
    let mut y = raio;
    while y < 1.45 {
        let largura = if y < 0.8 { 0.12 } else { 0.2 };
        let mut ang = 0.0f32;
        while ang < std::f32::consts::TAU {
            let local = Vec3::new(ang.cos() * largura, y, ang.sin() * largura * 0.6);
            cena.particles.push(RenderParticle::new(
                p + r * local,
                raio,
                cor,
                ParticleKind::Solido,
            ));
            ang += 0.5;
        }
        y += 0.09;
    }
    if !esconder_cabeca {
        for i in 0..60 {
            let a = i as f32 * 2.399_963;
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / 60.0;
            let rr = (1.0 - z * z).sqrt();
            let local = Vec3::new(rr * a.cos(), z, rr * a.sin()) * 0.11 + Vec3::Y * 1.62;
            cena.particles.push(RenderParticle::new(
                p + r * local,
                0.04,
                pele,
                ParticleKind::Solido,
            ));
        }
    }
    // muro (obstáculo da câmera de terceira pessoa)
    let passo = 0.16;
    let mut x = mundo.muro_min.x;
    while x <= mundo.muro_max.x {
        let mut y = mundo.muro_min.y;
        while y <= mundo.muro_max.y {
            let mut z = mundo.muro_min.z;
            while z <= mundo.muro_max.z {
                cena.particles.push(RenderParticle::new(
                    Vec3::new(x, y, z),
                    0.08,
                    [0.35, 0.3, 0.26, 1.0],
                    ParticleKind::Solido,
                ));
                z += passo;
            }
            y += passo;
        }
        x += passo;
    }
    cena
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut base, hf) = cena_teste::cena_teste();
    base.environment = cena_teste::meio_dia();
    // muro atrás do herói enquanto a câmera de terceira pessoa está ativa (colisão do braço)
    let muro_x = 1.6;
    let chao_muro = hf.height_at(muro_x, 12.0);
    let mut mundo = MundoExemplo {
        hf,
        t: 0.0,
        muro_min: Vec3::new(muro_x - 0.25, chao_muro - 0.5, 10.6),
        muro_max: Vec3::new(muro_x + 0.25, chao_muro + 2.8, 13.6),
    };
    let lago = Vec3::new(cena_teste::LAGO.0.x, 0.0, cena_teste::LAGO.0.y);
    let def = |id: &str, mode: CameraMode| CameraDef {
        id: id.into(),
        name: id.into(),
        mode,
        fov_deg: 60.0,
        near: 0.05,
        far: 800.0,
    };
    let cameras = vec![
        def(
            "livre",
            CameraMode::Free {
                position: Vec3::new(18.0, 9.0, 20.0),
                yaw: 40.0,
                pitch: -18.0,
            },
        ),
        def(
            "orbita",
            CameraMode::Orbit {
                center: OrbitCenter::Point(lago),
                radius: 20.0,
                height: 9.0,
                speed_deg_s: 25.0,
            },
        ),
        def(
            "fixa",
            CameraMode::Fixed {
                position: Vec3::new(-20.0, 6.0, 14.0),
                rotation: render::look_rotation(lago - Vec3::new(-20.0, 6.0, 14.0), Vec3::Y),
            },
        ),
        def(
            "fixa_alvo",
            CameraMode::FixedLookAt {
                position: Vec3::new(9.0, 4.0, 16.0),
                target: "heroi".into(),
            },
        ),
        def(
            "terceira",
            CameraMode::ThirdPerson {
                target: "heroi".into(),
                distance: 4.5,
                height: 1.6,
                min_distance: 0.6,
                spring: 8.0,
                yaw: 0.0,
                pitch: -15.0,
            },
        ),
        def(
            "cabeca",
            CameraMode::Head {
                entity: "heroi".into(),
            },
        ),
        def(
            "trilho",
            CameraMode::Rail {
                points: vec![
                    Vec3::new(-15.0, 5.0, 15.0),
                    Vec3::new(0.0, 3.0, 18.0),
                    Vec3::new(14.0, 5.0, 10.0),
                    Vec3::new(12.0, 8.0, -12.0),
                    Vec3::new(-12.0, 7.0, -10.0),
                ],
                look: RailLook::Entity("heroi".into()),
                duration_s: 6.0,
                looped: true,
            },
        ),
        // 2D lateral num mundo 3D: os planos próximo e distante cortam uma fatia de 6 m em
        // volta do plano do personagem (a câmera fica 30 m à frente dele)
        CameraDef {
            near: 27.0,
            far: 33.0,
            ..def(
                "lateral_2d",
                CameraMode::Side2D {
                    target: "heroi".into(),
                    half_height: 4.0,
                    bounds: Some((Vec2::new(-30.0, 0.0), Vec2::new(30.0, 10.0))),
                },
            )
        },
        def(
            "superior_2d",
            CameraMode::Top2D {
                target: "heroi".into(),
                half_height: 14.0,
                bounds: Some((Vec2::new(-25.0, -25.0), Vec2::new(25.0, 25.0))),
            },
        ),
    ];

    let mut renderer = Renderer::new_headless()?;
    renderer.set_quality(QualityPreset::Medio);
    let pasta = cena_teste::pasta_prints();
    let mut rig = CameraRig::new();
    let mut troca = CameraSwitcher::new(cameras[0].id.clone());
    let dt = 1.0 / 60.0;
    let quadros = 300; // 5 s
    let por_camera = quadros / cameras.len();
    let transicao = CameraTransition::Smooth { duration_s: 0.3 };
    let mut ativa = 0usize;
    println!(
        "{} câmeras, {} quadros por câmera, transição suave de 0,3 s",
        cameras.len(),
        por_camera
    );
    let t_total = Instant::now();
    let mut ms_render = 0.0;
    for q in 0..quadros {
        mundo.t = q as f32 * dt;
        let alvo = (q / por_camera).min(cameras.len() - 1);
        if alvo != ativa {
            ativa = alvo;
            troca.switch_to(cameras[ativa].id.clone(), transicao);
            println!("t={:5.2}s  troca para '{}'", mundo.t, cameras[ativa].id);
        }
        // a câmera livre voa para frente e gira devagar enquanto está ativa
        if cameras[ativa].id == "livre" {
            let input = FlyInput {
                movement: Vec3::new(0.0, 0.0, 1.0),
                look: glam::Vec2::new(0.4, 0.0),
                speed: 6.0,
                boost: false,
            };
            rig.fly(&cameras[ativa], &input, dt);
        }
        let pose = troca.update(&mut rig, &cameras, &mundo, dt);
        let fim_do_modo = q % por_camera == por_camera - 1;
        let meio_transicao = cameras[ativa].id == "lateral_2d" && q % por_camera == 8;
        if q % 10 == 0 || fim_do_modo {
            println!(
                "t={:5.2}s  [{:<11}] {}{}",
                mundo.t,
                troca.active(),
                descreve(&pose),
                if troca.in_transition() {
                    format!("  (transição {:.0}%)", troca.progress() * 100.0)
                } else {
                    String::new()
                }
            );
        }
        if fim_do_modo || meio_transicao {
            let id = troca.active().to_string();
            let cena = cena_com_heroi(&base, &mundo, id == "cabeca");
            let t = Instant::now();
            let png = renderer.render_to_png(&cena, &pose, 960, 540)?;
            ms_render += t.elapsed().as_secs_f64() * 1000.0;
            let nome = if meio_transicao {
                "camera_transicao_persp_orto.png".to_string()
            } else {
                format!("camera_{id}.png")
            };
            std::fs::write(pasta.join(&nome), &png)?;
            println!(
                "           print {nome} ({:.1} ms)",
                t.elapsed().as_secs_f64() * 1000.0
            );
            if id == "terceira" {
                let (h, _) = mundo.heroi();
                println!(
                    "           braço de mola: {:.2} m do pivô (desejado 4,50 m; o muro em x={muro_x:.1} encurta)",
                    pose.position.distance(h + Vec3::Y * 1.6)
                );
            }
        }
    }
    println!(
        "simulação de 5 s em {:.0} ms (prints: {:.0} ms); prints em {}",
        t_total.elapsed().as_secs_f64() * 1000.0,
        ms_render,
        pasta.display()
    );
    Ok(())
}
