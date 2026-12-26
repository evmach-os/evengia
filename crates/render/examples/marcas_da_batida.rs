//! Prova das batidas (docs/CONTRATO-SUPERFICIES.md §1): muro reto a 20, 50 e 100 km/h, poste a 50 e outro carro
//! a 60. Três ângulos de cada uma, e os números: velocidade logo depois, recuo, dano, peças e se ainda anda.
//!
//! `cargo run -p render --example marcas_da_batida -- <projeto> <cena> <saída>`
//! A cena tem um veículo `jogador` e os alvos `muro`, `poste` e `outro` (também veículo), todos com +Z livre.

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::{Quat, Vec3};
use render::{CameraPose, ExtractCache, ExtractOptions, Projection, Renderer, extract_scene};
use sim_core::Transform;
use std::path::PathBuf;
use world::ext::rigidos::RigidosExtension;
use world::{EntityKind, InputEvent};

type Erro = Box<dyn std::error::Error>;
const CARRO: &str = "jogador";

fn pose(e: &Engine, id: &str) -> Result<Transform, Erro> {
    let x = e.world().entity(id);
    Ok(x.ok_or_else(|| format!("a cena não tem '{id}'"))?.transform)
}

fn segundos(e: &mut Engine, s: f32) {
    let dt = e.world().sim.config.dt;
    e.step((s / dt).round() as u32);
}

fn por(e: &mut Engine, id: &str, onde: Vec3, giro: Quat) -> Result<(), Erro> {
    let t = Transform {
        translation: onde,
        rotation: giro,
        scale: Vec3::ONE,
    };
    e.teleportar(id, t)?;
    e.definir_velocidade(id, Vec3::ZERO)?;
    Ok(())
}

/// Recuo da frente em cm, em cinco pontos da largura (o maior entre para-choque e farol).
fn recuos(e: &Engine, id: &str) -> [f32; 5] {
    let medir = || {
        let w = e.world();
        let x = w.extension::<RigidosExtension>()?;
        let EntityKind::Modelo(d) = &w.defs.get(id)?.kind else {
            return None;
        };
        let (s, mapa) = (x.superficie(id)?, x.mapa_da_superficie(d)?);
        Some([-0.8f32, -0.4, 0.0, 0.4, 0.8].map(|x| {
            [0.3f32, 0.45, 0.6]
                .map(|y| s.deslocamento(&mapa, Vec3::new(x, y, -2.15)).z * 100.0)
                .into_iter()
                .fold(0.0, f32::max)
        }))
    };
    medir().unwrap_or_default()
}

fn na_chapa(e: &Engine, id: &str) -> f32 {
    let x = e.world().extension::<RigidosExtension>();
    x.and_then(|x| x.superficie(id)).map_or(0.0, |s| s.energia)
}

struct Camera {
    r: Renderer,
    cache: ExtractCache,
    saida: PathBuf,
}

impl Camera {
    fn fotos(&mut self, e: &Engine, id: &str, nome: &str) -> Result<(), Erro> {
        let t = pose(e, id)?;
        let alvo = t.transform_ponto(Vec3::new(0.0, 0.55, -0.9));
        for (lado, de) in [
            ("frente", Vec3::new(2.7, 0.9, -3.6)),
            ("lado", Vec3::new(4.2, 0.35, -0.6)),
            ("alto", Vec3::new(0.05, 5.2, -0.6)),
        ] {
            let cam =
                CameraPose::look_at(alvo + t.rotation * de, alvo, Vec3::Y, Projection::default());
            let opts = ExtractOptions {
                esperar: true,
                ..ExtractOptions::default()
            }
            .with_camera(&cam);
            // a primeira pede as pinturas trocadas; a segunda já as tem
            for _ in 0..2 {
                let cena = extract_scene(e.world(), &opts, &mut self.cache);
                let mut img = self.r.render_to_rgba(&cena, &cam, 1920, 1080)?;
                self.cache.recycle(cena);
                std::thread::sleep(std::time::Duration::from_millis(150));
                // onde ficava a ponta da frente antes de bater
                let (a, b) = match lado {
                    "lado" => (Vec3::new(1.0, 0.0, -2.19), Vec3::new(1.0, 1.1, -2.19)),
                    _ => (Vec3::new(-1.15, 0.4, -2.19), Vec3::new(1.15, 0.4, -2.19)),
                };
                if lado != "frente" {
                    linha(&mut img, &cam, t.transform_ponto(a), t.transform_ponto(b));
                }
                img.save(self.saida.join(format!("{nome}_{lado}.png")))?;
            }
        }
        Ok(())
    }
}

fn linha(img: &mut image::RgbaImage, cam: &CameraPose, a: Vec3, b: Vec3) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    let m = cam.view_projection(w / h);
    let na_tela = |p: Vec3| {
        let c = m * p.extend(1.0);
        let q = c.truncate() / c.w.max(1e-6);
        glam::Vec2::new((q.x + 1.0) * 0.5 * w, (1.0 - q.y) * 0.5 * h)
    };
    let (a, b) = (na_tela(a), na_tela(b));
    for k in 0..2000 {
        let p = a.lerp(b, k as f32 / 1999.0);
        for dx in -1..=1 {
            for dy in -1..=1 {
                let (x, y) = (p.x as i64 + dx, p.y as i64 + dy);
                if x >= 0 && y >= 0 && x < i64::from(img.width()) && y < i64::from(img.height()) {
                    img.put_pixel(x as u32, y as u32, image::Rgba([0, 255, 120, 255]));
                }
            }
        }
    }
}

trait Ponto {
    fn transform_ponto(&self, p: Vec3) -> Vec3;
}

impl Ponto for Transform {
    fn transform_ponto(&self, p: Vec3) -> Vec3 {
        self.matrix().transform_point3(p)
    }
}

fn main() -> Result<(), Erro> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [projeto, cena, saida] = &a[..] else {
        return Err("uso: marcas_da_batida <projeto> <cena> <saída>".into());
    };
    let saida = PathBuf::from(saida);
    std::fs::create_dir_all(&saida)?;
    let mut foto = Camera {
        r: Renderer::new_headless()?,
        cache: ExtractCache::default(),
        saida,
    };
    for (caso, kmh) in [
        ("muro", 20.0f32),
        ("muro", 50.0),
        ("muro", 100.0),
        ("quina", 50.0),
        ("poste", 50.0),
        ("outro", 60.0),
    ] {
        let mut c = EngineConfig::new(projeto, EngineMode::Runtime).with_scene(cena);
        c.scripts = ScriptHostMode::Off;
        c.tocando = Some(false);
        c.recarga_a_quente = Some(false);
        let mut e = Engine::open(c).map_err(|e| e.to_string())?;
        segundos(&mut e, 1.0);
        let nome = format!("{caso}_{kmh:.0}");
        // de quina: o canto do muro no meio do carro
        let (alvo, dx) = if caso == "quina" {
            ("muro", 5.0)
        } else {
            (caso, 0.0)
        };
        if nome == "muro_20" {
            foto.fotos(&e, CARRO, "antes")?;
        }
        let v = kmh / 3.6;
        let q = pose(&e, alvo)?.translation;
        let y = pose(&e, CARRO)?.translation.y;
        por(
            &mut e,
            CARRO,
            Vec3::new(q.x + dx, y, q.z + 5.5 + v * 0.25),
            Quat::IDENTITY,
        )?;
        segundos(&mut e, 0.1);
        e.definir_velocidade(CARRO, Vec3::NEG_Z * v)?;
        // até bater: o passo em que mais freou
        let dt = e.world().sim.config.dt;
        let (mut antes, mut depois) = (v, v);
        for _ in 0..(1.2 / dt) as u32 {
            e.step(1);
            let agora = e.velocidade(CARRO)?.length();
            if antes - agora > 0.25 * v {
                depois = agora;
                break;
            }
            antes = agora;
        }
        segundos(&mut e, 1.0);
        let soltas: Vec<&String> = e
            .world()
            .entities
            .keys()
            .filter(|k| k.contains('~'))
            .collect();
        let dano = |id: &str| e.dano_de(id, "").unwrap_or(-1.0);
        println!(
            "{nome}: chegou a {antes:.1} m/s, saiu a {depois:.1}; dano {:.3}, do outro {:.3}; soltas {soltas:?}",
            dano(CARRO),
            dano(alvo)
        );
        foto.fotos(&e, CARRO, &format!("{nome}_no_lugar"))?;
        // longe do obstáculo, para se ver a frente
        let livre = Vec3::new(q.x + 9.0, y + 0.05, q.z + 14.0);
        por(&mut e, CARRO, livre, Quat::IDENTITY)?;
        segundos(&mut e, 1.5);
        foto.fotos(&e, CARRO, &nome)?;
        let r = recuos(&e, CARRO);
        println!(
            "{nome}: recuo em cm {:.0} {:.0} {:.0} {:.0} {:.0}; energia do carro {:.0} kJ, na chapa {:.0} kJ",
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            0.5 * 1.150 * antes * antes,
            na_chapa(&e, CARRO) / 1000.0
        );
        if alvo == "outro" {
            // longe do primeiro e já assentado
            let y = pose(&e, CARRO)?.translation.y;
            por(
                &mut e,
                alvo,
                livre + Vec3::new(-6.0, y - livre.y + 0.05, 0.0),
                Quat::IDENTITY,
            )?;
            segundos(&mut e, 2.0);
            let r = recuos(&e, alvo);
            println!(
                "outro_60_atingido: recuo em cm {:.0} {:.0} {:.0} {:.0} {:.0}",
                r[0], r[1], r[2], r[3], r[4]
            );
            foto.fotos(&e, alvo, "outro_60_atingido")?;
        }
        let de = pose(&e, CARRO)?.translation;
        e.apply_input(InputEvent::Acao {
            entidade: CARRO.into(),
            acao: "acelerar".into(),
            valor: 1.0,
            eixo: glam::Vec2::ZERO,
            params: Default::default(),
        })?;
        segundos(&mut e, 2.0);
        let d = pose(&e, CARRO)?.translation - de;
        println!(
            "{nome}: arrancou {:.1} m em 2 s, desvio lateral {:.2} m",
            -d.z, d.x
        );
    }
    Ok(())
}
