//! Visão e audição na observação do agente (opcionais): a criatura na lama com a câmera da cabeça
//! (16 × 12 raios: profundidade e temperatura) e os 4 sons mais fortes (chuva batendo, passos).
//!
//! `cargo run -p agents --release --example sentidos_agente`

use agents::AgentEnv;
use agents::envs::{CorpoEnv, CorpoEnvConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut cfg = CorpoEnvConfig::criatura();
    cfg.espacamento_carne = Some(0.08);
    cfg.corpo.visao = Some(world::VisionConfig {
        largura: 16,
        altura: 12,
        ..world::VisionConfig::default()
    });
    cfg.corpo.audicao = Some(world::HearingConfig::default());
    let mut env = CorpoEnv::new(cfg.clone())?;
    let mut sem = cfg.clone();
    sem.corpo.visao = None;
    sem.corpo.audicao = None;
    let n_sem = CorpoEnv::new(sem)?.observation_spec().len();
    let spec = env.observation_spec().clone();
    println!(
        "observação: {} valores ({} sem os sentidos; visão 16×12×2 = 384, audição 4×4 = 16)",
        spec.len(),
        n_sem
    );
    let mut obs = vec![0.0; spec.len()];
    env.reset_into(0, &mut obs);
    let acao = vec![0.0; env.action_spec().len()];
    for _ in 0..45 {
        env.step_into(&acao, &mut obs);
    }
    // profundidade da câmera da cabeça em ASCII (perto = escuro)
    let i0 = spec
        .names
        .iter()
        .position(|n| n.starts_with("visao.profundidade"))
        .ok_or("sem visão")?;
    let tons = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];
    println!("profundidade (16×12, '@' = perto):");
    for y in 0..12 {
        let linha: String = (0..16)
            .map(|x| {
                let d = obs[i0 + y * 16 + x].clamp(0.0, 1.0);
                tons[((1.0 - d) * 9.0).round() as usize]
            })
            .collect();
        println!("  |{linha}|");
    }
    let s0 = spec
        .names
        .iter()
        .position(|n| n == "som0.nivel")
        .ok_or("sem audição")?;
    println!("sons mais fortes (nível/100, direção no referencial da cabeça):");
    for k in 0..4 {
        let b = s0 + 4 * k;
        println!(
            "  som{k}: nível {:.2}, direção ({:+.2}, {:+.2}, {:+.2})",
            obs[b],
            obs[b + 1],
            obs[b + 2],
            obs[b + 3]
        );
    }
    let sons =
        world::senses::entity_hearing(env.world(), "criatura", &world::HearingConfig::default())
            .unwrap_or_default();
    let mut tipos: Vec<String> = sons.iter().map(|s| s.tipo.clone()).collect();
    tipos.sort();
    tipos.dedup();
    println!("tipos de som ouvidos no último passo: {tipos:?}");
    Ok(())
}
