//! Ferramenta de autoria: mede quanto um corpo da cena anda com a ação `andar` (marcha dos
//! músculos) ou com a navegação (`andar_ate`), para escolher a configuração da simulação de uma
//! fase com jogador de corpo simulado.
//!
//! `cargo run -p exemplos-verif --release --example teste_marcha -- <projeto> <entidade> [segundos] [substeps] [iteracoes] [--nav x z]`

use api::ActionInput;
use exemplos_verif::sessao::Sessao;
use glam::{Vec2, Vec3};
use world::{Value, ValueMap};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let projeto = a.first().ok_or_else(|| {
        anyhow::anyhow!("uso: teste_marcha <projeto> <entidade> [s] [substeps] [iter]")
    })?;
    let ent = a.get(1).cloned().unwrap_or_else(|| "jogador".into());
    let segundos: f64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let substeps: Option<u32> = a.get(3).and_then(|s| s.parse().ok());
    let iter: Option<u32> = a.get(4).and_then(|s| s.parse().ok());
    let nav = a.iter().position(|x| x == "--nav").and_then(|i| {
        let x: f32 = a.get(i + 1)?.parse().ok()?;
        let z: f32 = a.get(i + 2)?.parse().ok()?;
        Some((x, z))
    });
    // Ajusta a cena na cópia de trabalho, se pedido.
    let raiz = std::path::Path::new(projeto);
    let proj = world::Project::open(raiz)?.0;
    let rel = proj.manifesto.cena_inicial.clone();
    if substeps.is_some() || iter.is_some() {
        let arq = proj.resolve(&rel)?;
        let mut cena: world::Scene<game::GameRules> = world::Scene::load(&arq)?;
        if let Some(s) = substeps {
            cena.sim.substeps = s;
        }
        if let Some(i) = iter {
            cena.sim.iterations = i;
        }
        cena.save(&arq)?;
    }
    let mut s = Sessao::abrir(raiz, None)?;
    s.imprimir = false;
    let p0 = s.pos(&ent).unwrap_or(Vec3::NAN);
    println!("início {ent} em ({:.2}, {:.2}, {:.2})", p0.x, p0.y, p0.z);
    match nav {
        Some((x, z)) => {
            let mut params = ValueMap::new();
            params.insert("destino".into(), Value::Vec3(Vec3::new(x, p0.y, z)));
            params.insert("distancia".into(), Value::Float(0.5));
            let _ = s.engine.send_action(ActionInput {
                entidade: ent.clone(),
                acao: "andar_ate".into(),
                valor: 1.0,
                eixo: Vec2::ZERO,
                params,
            });
        }
        None => s.acao(&ent, "andar", 1.0, Vec2::new(0.0, 1.0)),
    }
    let mut t = 0.0;
    while t < segundos {
        s.rodar(1.0);
        t += 1.0;
        let p = s.pos(&ent).unwrap_or(Vec3::NAN);
        let info = s.engine.inspect_body(&ent).ok();
        println!(
            "t={:>4.1}s pos ({:>6.2}, {:>5.2}, {:>6.2}) andou {:>5.2} m | centro de massa y {:.2} | controle {} | {:.1} passos/s | eventos: {}",
            s.tempo(),
            p.x,
            p.y,
            p.z,
            Vec2::new(p.x - p0.x, p.z - p0.z).length(),
            info.as_ref().map_or(f32::NAN, |i| i.centro_massa.y),
            info.as_ref().map_or("-".into(), |i| i.controle.clone()),
            s.vazao(),
            s.contagem
                .iter()
                .filter(|(k, _)| k.starts_with("body.") || k.starts_with("nav."))
                .map(|(k, n)| format!("{k}×{n}"))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    Ok(())
}
