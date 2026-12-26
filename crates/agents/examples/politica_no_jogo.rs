//! Política treinada rodando dentro da engine: "políticas treinadas exportadas em ONNX e
//! executadas dentro da engine no jogo final".
//!
//! Copia `target/a-ai/politicas/criatura.onnx` (do exemplo `fase2_criatura`) para o projeto e
//! monta a cena da criatura com o controlador `ia:politicas/criatura.onnx` e mais sete criaturas
//! controladas pela mesma política (sem carne, para ficar leve). A [`PolicyExtension`] descobre as
//! entidades `ia:`, lê os sensores de todas a cada passo, roda a política em lote (CPU ou GPU) e
//! escreve as excitações. Confere: distância andada, determinismo (duas execuções na CPU e
//! snapshot/restauração) e a diferença GPU × CPU.
//!
//! `cargo run -p agents --release --example politica_no_jogo -- [segundos]`

use agents::envs::{CENA_CRIATURA, preparar_projeto, projeto_padrao};
use agents::politicas::{Inferencia, PolicyExtension};
use sim_core::{Transform, Vec3};
use std::path::PathBuf;
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

fn alvo() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/a-ai"))
}

fn montar(
    raiz: &std::path::Path,
    inferencia: Inferencia,
) -> Result<World, Box<dyn std::error::Error>> {
    let mut cena: Scene = Scene::load(&raiz.join(CENA_CRIATURA))?;
    let mut extras = Vec::new();
    for e in &mut cena.entidades {
        if let EntityKind::Corpo { def, controlador } = &mut e.kind {
            *controlador = Some("ia:politicas/criatura.onnx".into());
            if let Some(m) = def.as_map_mut() {
                m.insert("espacamento_carne".into(), Value::Float(0.08));
            }
            for k in 1..8 {
                let mut x = SceneEntity::new(&format!("criatura{k}"), e.kind.clone());
                if let EntityKind::Corpo { def, .. } = &mut x.kind
                    && let Some(m) = def.as_map_mut()
                {
                    m.insert("carne".into(), Value::Bool(false));
                }
                x.transform = Transform {
                    translation: Vec3::new(
                        -2.0 + 0.6 * (k % 4) as f32,
                        0.05,
                        -2.8 + 0.9 * (k / 4) as f32,
                    ),
                    ..Transform::default()
                };
                x.tags = e.tags.clone();
                extras.push(x);
            }
        }
    }
    cena.entidades.extend(extras);
    let mut opts = WorldOptions::for_project(raiz);
    opts.cena_caminho = Some(CENA_CRIATURA.into());
    opts.extensoes = vec![Box::new(
        PolicyExtension::new().with_inference(inferencia, 4),
    )];
    Ok(World::from_scene(cena, opts)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let segundos: u32 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(6);
    let raiz = preparar_projeto(&projeto_padrao())?;
    let origem = alvo().join("politicas").join("criatura.onnx");
    if !origem.is_file() {
        println!(
            "sem {} — rode antes o exemplo fase2_criatura",
            origem.display()
        );
        return Ok(());
    }
    std::fs::create_dir_all(raiz.join("politicas"))?;
    std::fs::copy(&origem, raiz.join("politicas").join("criatura.onnx"))?;

    let mut w = montar(&raiz, Inferencia::Cpu)?;
    let ext = w
        .extension::<PolicyExtension>()
        .ok_or("sem extensão de políticas")?;
    println!("políticas: {:?}", ext.controlled());
    let inicio: Vec<(String, Vec3)> = (0..8)
        .map(|k| {
            if k == 0 {
                "criatura".to_string()
            } else {
                format!("criatura{k}")
            }
        })
        .filter_map(|id| w.body_info(&id).map(|i| (id, i.centro_massa)))
        .collect();
    let passos = segundos * 60;
    let t = Instant::now();
    w.step_n(passos);
    let ms = t.elapsed().as_secs_f64() * 1000.0 / passos as f64;
    let mut linhas = Vec::new();
    for (id, p0) in &inicio {
        if let Some(i) = w.body_info(id) {
            linhas.push(format!("{id} {:+.2} m", (i.centro_massa - *p0).z));
        }
    }
    println!(
        "{segundos} s com 8 criaturas sob a política (CPU, {ms:.0} ms/passo do mundo): {}",
        linhas.join(", ")
    );
    let hash_cpu = w.state_hash();

    // determinismo: outra execução na CPU; e snapshot no meio + restauração
    let mut w2 = montar(&raiz, Inferencia::Cpu)?;
    w2.step_n(passos / 2);
    let snap = w2.snapshot("meio")?;
    w2.step_n(passos - passos / 2);
    let mut w3 = montar(&raiz, Inferencia::Cpu)?;
    w3.restore(&snap)?;
    w3.step_n(passos - passos / 2);
    println!(
        "determinismo: execução 1 {:016x}, execução 2 {:016x}, restaurada do meio {:016x} → {}",
        hash_cpu,
        w2.state_hash(),
        w3.state_hash(),
        if hash_cpu == w2.state_hash() && w2.state_hash() == w3.state_hash() {
            "iguais"
        } else {
            "DIFERENTES"
        }
    );

    // GPU (lote dos 8 corpos na mesma política)
    let mut g = montar(&raiz, Inferencia::Gpu)?;
    g.step_n(passos);
    let back = g
        .extension::<PolicyExtension>()
        .map(|e| e.backends())
        .unwrap_or_default();
    let dz = g
        .body_info("criatura")
        .zip(inicio.first())
        .map(|(i, (_, p0))| (i.centro_massa - *p0).z)
        .unwrap_or(0.0);
    println!(
        "GPU {back:?}: criatura andou {dz:+.2} m; hash {:016x} ({} da CPU — a GPU arredonda diferente, ~1e-7 por passo)",
        g.state_hash(),
        if g.state_hash() == hash_cpu {
            "igual ao"
        } else {
            "diferente"
        }
    );
    Ok(())
}
