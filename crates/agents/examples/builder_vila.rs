//! Construção assistida por IA: o pedido "vila ribeirinha com ponte quebrada e uma missão de
//! resgate" vira um rascunho de fase sobre uma cena vazia de um projeto novo (modelo do
//! repositório, com os prefabs casa, ponte, acampamento, mercado e encontro_inimigos).
//!
//! Usa o motor-llm local se ele estiver aberto (`\\.\pipe\motor-llm` ou `127.0.0.1:47950`);
//! senão, o planejador local por regras — e diz qual. Imprime a lista de mudanças, aceita todas
//! menos uma, aplica na engine (autor `ai-builder`, um passo de desfazer por mudança), mostra
//! desfazer/refazer, salva a cena, valida (regras, navegação) e roda um teste automático curto
//! (6 partidas de até 60 s, com um agente imprudente que procura os perigos) que mostra vitória
//! e derrota alcançáveis.
//!
//! `cargo run -p agents --release --features construcao --example builder_vila [pedido]`

#[path = "playtest_comum/mod.rs"]
mod comum;

use agents::builder::{
    self, Agrupamento, Backend, ContextoProjeto, OpcoesValidacao, Selecao, construir,
};
use agents::llm::MotorLlmBloqueante;
use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use game::GameRules;
use sim_core::{Aabb, Dim, Vec3};
use std::time::{Duration, Instant};
use world::{Scene, SceneOp};

const PEDIDO: &str = "vila ribeirinha com ponte quebrada e uma missão de resgate";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pedido = std::env::args()
        .nth(1)
        .unwrap_or_else(|| PEDIDO.to_string());
    let dir = comum::pasta_saida().join("builder_exemplos").join("vila");
    comum::projeto_do_modelo(&dir, "vila ribeirinha")?;
    // Cena vazia (3D, 64 × 64 m) onde o rascunho é montado.
    let rel = "cenas/vila_ribeirinha.scene.ron";
    let mut base: Scene<GameRules> = Scene::new("Nova fase", Dim::D3);
    base.seed = 11;
    base.sim.bounds = Some(Aabb::new(
        Vec3::new(-32.0, -6.0, -32.0),
        Vec3::new(32.0, 24.0, 32.0),
    ));
    base.save(&dir.join(rel))?;
    let mut ecfg = EngineConfig::new(&dir, EngineMode::Editor).with_scene(rel);
    ecfg.scripts = ScriptHostMode::Off;
    let handle = EngineHandle::open(ecfg)?;
    println!("projeto {} — cena {rel}", dir.display());

    let motor = MotorLlmBloqueante::new()?;
    let disponivel = motor.disponivel();
    println!(
        "motor-llm: {}",
        if disponivel {
            format!("ABERTO em {}", motor.endereco().unwrap_or_default())
        } else {
            "fechado (usa o planejador local por regras)".to_string()
        }
    );
    let mut opcoes = builder::opcoes_padrao();
    opcoes.prazo = Duration::from_secs(180);
    let backend = Backend::Automatico {
        motor: Some(&motor),
        opcoes,
        tentativas: 2,
    };
    let ctx = ContextoProjeto::da_engine(&handle);
    println!(
        "contexto: {} prefabs ({}), {} materiais",
        ctx.prefabs.len(),
        ctx.prefabs
            .iter()
            .map(|p| p.nome.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        ctx.materiais.len()
    );
    let t0 = Instant::now();
    let mut rascunho = construir(&pedido, &ctx, &backend)?;
    println!(
        "\npedido: \"{pedido}\"\nrascunho do backend '{}' em {:.2} s: {}",
        rascunho.backend,
        t0.elapsed().as_secs_f64(),
        rascunho.resumo
    );
    for a in &rascunho.avisos {
        println!("  aviso: {a}");
    }

    // Aceita todas menos uma (a pintura das margens; se não houver, a última).
    rascunho.aceitar_todas();
    let recusada = rascunho
        .operacoes
        .iter()
        .position(|m| matches!(m.op, SceneOp::PintarMaterial { .. }))
        .unwrap_or(rascunho.operacoes.len() - 1);
    rascunho.recusar(recusada);
    println!("\nlista de mudanças ({}):", rascunho.operacoes.len());
    print!("{}", rascunho.lista());

    let hist0 = handle.with(|e| e.history().len());
    let r = builder::aplicar(
        &handle,
        &mut rascunho,
        &Selecao::Marcadas,
        Agrupamento::UmPorOperacao,
    )?;
    println!(
        "\naplicadas {} (descartada: {:?}, falhas: {:?}); {} passos de desfazer novos; {} entidades no mundo vivo",
        r.aplicadas.len(),
        r.descartadas,
        r.falhas,
        r.passos_desfazer,
        handle.with(|e| e.world().entities.len())
    );
    // Desfaz a última mudança e refaz: a cena é uma cena autoral comum.
    let antes = handle.with(|e| e.scene().clone());
    handle.with_mut(|e| e.undo())?;
    let desfeito = handle.with(|e| e.scene() != &antes);
    handle.with_mut(|e| e.redo())?;
    let refeito = handle.with(|e| e.scene() == &antes);
    let hist = handle.with(|e| e.history().clone());
    let por_ia = hist
        .entradas
        .iter()
        .skip(hist0)
        .filter(|h| h.autor == world::Author::AiBuilder)
        .count();
    println!(
        "desfazer muda a cena: {desfeito}; refazer volta igual: {refeito}; {por_ia} entradas do histórico com autor ai-builder"
    );
    let salvo = handle.with_mut(|e| e.save_scene(""))?;
    println!("cena salva em {salvo}");
    let reaberta: Scene<GameRules> = Scene::load(&dir.join(&salvo))?;
    println!(
        "reaberta do disco: {} entidades, {} objetivos, {} vitórias, {} derrotas",
        reaberta.entidades.len(),
        reaberta.game.objetivos.len(),
        reaberta.game.vitoria.len(),
        reaberta.game.derrota.len()
    );

    let t1 = Instant::now();
    let v = builder::validar(
        &handle,
        &OpcoesValidacao {
            partidas: 6,
            tempo_max_s: 60.0,
            seed: 3,
            threads: 0,
        },
    )?;
    println!(
        "\nvalidação ({:.1} s):\n{}",
        t1.elapsed().as_secs_f64(),
        v.texto()
    );
    if let Some(p) = &v.pasta {
        println!(
            "relatório do teste curto e mapas de calor em {}",
            p.display()
        );
    }
    handle.shutdown();
    if !v.ok {
        return Err("a fase gerada não passou na validação".into());
    }
    Ok(())
}
