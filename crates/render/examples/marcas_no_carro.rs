//! Prova de docs/CONTRATO-SUPERFICIES.md num carro de verdade: atravessa a lama, passa na água, seca; e bate num
//! muro a 20, 50 e 100 km/h. Grava um print por etapa e imprime os números de cada uma.
//!
//! `cargo run -p render --example marcas_no_carro -- <projeto> <cena da lama> <cena da batida> <saída>`
//! As cenas têm um veículo `jogador`; a primeira, marcadores `lama`, `agua` e `seco`; a segunda, `muro`.

use api::hibrido::CanalSuperficie as Canal;
use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::{Quat, Vec3};
use render::{CameraPose, ExtractCache, ExtractOptions, Projection, Renderer, extract_scene};
use sim_core::Transform;
use std::path::{Path, PathBuf};
use world::InputEvent;

type Erro = Box<dyn std::error::Error>;
const CARRO: &str = "jogador";

struct Prova {
    e: Engine,
    r: Renderer,
    cache: ExtractCache,
    saida: PathBuf,
}

impl Prova {
    fn abrir(projeto: &str, cena: &str, saida: &Path) -> Result<Self, Erro> {
        let mut c = EngineConfig::new(projeto, EngineMode::Runtime).with_scene(cena);
        c.scripts = ScriptHostMode::Off;
        c.tocando = Some(false);
        c.recarga_a_quente = Some(false);
        Ok(Self {
            e: Engine::open(c).map_err(|e| e.to_string())?,
            r: Renderer::new_headless()?,
            cache: ExtractCache::default(),
            saida: saida.to_path_buf(),
        })
    }

    fn pose(&self, id: &str) -> Result<Transform, Erro> {
        let e = self.e.world().entity(id);
        Ok(e.ok_or_else(|| format!("a cena não tem '{id}'"))?.transform)
    }

    fn por(&mut self, onde: Vec3, frente: Quat) -> Result<(), Erro> {
        let t = Transform {
            translation: onde,
            rotation: frente,
            scale: Vec3::ONE,
        };
        self.e.teleportar(CARRO, t)?;
        self.e.definir_velocidade(CARRO, Vec3::ZERO)?;
        Ok(())
    }

    fn acelerar(&mut self, valor: f32) -> Result<(), Erro> {
        self.e.apply_input(InputEvent::Acao {
            entidade: CARRO.into(),
            acao: "acelerar".into(),
            valor,
            eixo: glam::Vec2::ZERO,
            params: Default::default(),
        })?;
        Ok(())
    }

    fn segundos(&mut self, s: f32) {
        let dt = self.e.world().sim.config.dt;
        self.e.step((s / dt).round() as u32);
    }

    /// Print de três quartos do carro, do lado e altura dados.
    fn print(&mut self, nome: &str, de: Vec3) -> Result<(), Erro> {
        let t = self.pose(CARRO)?;
        let alvo = t.translation + Vec3::Y * 0.6;
        let cam = CameraPose::look_at(alvo + t.rotation * de, alvo, Vec3::Y, Projection::default());
        // espera modelos e texturas chegarem
        let opts = ExtractOptions {
            esperar: true,
            ..ExtractOptions::default()
        };
        let cena = extract_scene(self.e.world(), &opts.with_camera(&cam), &mut self.cache);
        let img = self.r.render_to_rgba(&cena, &cam, 1920, 1080)?;
        self.cache.recycle(cena);
        img.save(self.saida.join(format!("{nome}.png")))?;
        let s = |c| self.e.sujeira(CARRO, c).unwrap_or(-1.0);
        println!(
            "{nome}: lama {:.3} molhado {:.3} poeira {:.3} dano {:.3} em {:.1} a {:.1} m/s",
            s(Canal::Lama),
            s(Canal::Molhado),
            s(Canal::Poeira),
            self.e.dano_de(CARRO, "").unwrap_or(-1.0),
            t.translation,
            self.e.velocidade(CARRO).unwrap_or_default().length(),
        );
        Ok(())
    }
}

/// Suja e amassa, grava, fecha, abre de novo e confere que voltou igual.
fn guardar_e_reabrir(p: &mut Prova, projeto: &str, cena: &str, de: Vec3) -> Result<(), Erro> {
    let t = p.pose(CARRO)?;
    let bico = t.matrix().transform_point3(Vec3::new(0.4, 0.55, -1.9));
    p.e.amassar(CARRO, bico, t.rotation * Vec3::Z, 60_000.0)?;
    p.segundos(0.2);
    p.print("save_antes", de)?;
    let numeros = |p: &Prova| -> Result<[f32; 6], Erro> {
        let x = p.pose(CARRO)?.translation;
        let s = |c| p.e.sujeira(CARRO, c).unwrap_or(-1.0);
        let dano = p.e.dano_de(CARRO, "").unwrap_or(-1.0);
        Ok([x.x, x.y, x.z, s(Canal::Lama), s(Canal::Molhado), dano])
    };
    let antes = numeros(p)?;
    p.e.save_snapshot("prova_sujo_e_amassado")?;
    let saida = p.saida.clone();
    let mut q = Prova::abrir(projeto, cena, &saida)?;
    q.e.load_snapshot("prova_sujo_e_amassado")?;
    let depois = numeros(&q)?;
    q.print("save_depois", de)?;
    let igual = antes == depois;
    println!(
        "save: {} antes {antes:?} depois {depois:?}",
        if igual { "IGUAL" } else { "DIFERENTE" }
    );
    // o primeiro segundo depois de abrir: sem cair nem saltar
    q.segundos(1.0);
    let andou = q.pose(CARRO)?.translation - Vec3::new(depois[0], depois[1], depois[2]);
    println!("save: no primeiro segundo o carro parado andou {andou:.3} m");
    Ok(())
}

fn main() -> Result<(), Erro> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [projeto, lama, batida, saida] = &a[..] else {
        return Err(
            "uso: marcas_no_carro <projeto> <cena da lama> <cena da batida> <saída>".into(),
        );
    };
    let saida = PathBuf::from(saida);
    std::fs::create_dir_all(&saida)?;
    // o mesmo ângulo em todas: frente, lado e uma roda
    let frente = Vec3::new(2.9, 1.0, -3.9);
    let lado = frente;
    let tras = Vec3::new(3.4, 0.9, 3.4);

    let mut p = Prova::abrir(projeto, lama, &saida)?;
    p.segundos(1.0);
    p.print("1_limpo", lado)?;
    let z = p.pose("lama")?.translation.z;
    p.acelerar(0.45)?;
    for _ in 0..200 {
        p.segundos(0.05);
        if p.pose(CARRO)?.translation.z < z {
            break;
        }
    }
    p.print("2_na_lama", lado)?;
    p.segundos(1.2);
    p.acelerar(0.0)?;
    p.segundos(1.5);
    p.print("3_enlameado", lado)?;
    p.print("3_enlameado_tras", tras)?;
    // câmera andando em volta e para longe: a mancha não pode piscar nem escorregar
    for k in 0..24 {
        let f = k as f32 / 23.0;
        let ang = 0.6 + f * 0.5;
        let d = 4.6 + 14.0 * f * f;
        let de = Vec3::new(ang.sin() * d, 1.0 + f, -ang.cos() * d);
        p.print(&format!("camera_{k:02}"), de)?;
    }
    guardar_e_reabrir(&mut p, projeto, lama, frente)?;
    let agua = p.pose("agua")?;
    p.por(agua.translation, agua.rotation)?;
    p.segundos(1.0);
    p.print("4_na_agua", lado)?;
    p.segundos(9.0);
    let seco = p.pose("seco")?;
    p.por(seco.translation, seco.rotation)?;
    p.segundos(0.7);
    p.print("5_lavado", lado)?;
    p.segundos(150.0);
    p.print("6_seco", lado)?;

    for kmh in [20.0f32, 50.0, 100.0] {
        let mut p = Prova::abrir(projeto, batida, &saida)?;
        p.segundos(1.0);
        if kmh == 20.0 {
            p.print("batida_0_antes", frente)?;
        }
        let muro = p.pose("muro")?.translation;
        let v = kmh / 3.6;
        let de = Vec3::new(muro.x, p.pose(CARRO)?.translation.y, muro.z + 4.0 + v * 0.3);
        p.por(de, Quat::IDENTITY)?;
        p.e.definir_velocidade(CARRO, Vec3::NEG_Z * v)?;
        p.segundos(1.5);
        // sai de ré da frente do muro, para o print pegar o bico
        let t = p.pose(CARRO)?;
        p.por(t.translation + Vec3::new(0.0, 0.3, 9.0), Quat::IDENTITY)?;
        p.segundos(1.0);
        p.print(&format!("batida_{kmh:.0}"), frente)?;
        // ainda anda
        let antes = p.pose(CARRO)?.translation;
        p.acelerar(-0.6)?;
        p.segundos(2.0);
        let andou = p.pose(CARRO)?.translation.distance(antes);
        println!("batida_{kmh:.0}: andou {andou:.1} m em 2 s depois de bater");
    }
    Ok(())
}
