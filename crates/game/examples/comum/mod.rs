//! Utilidades compartilhadas pelos exemplos do crate `game` (impressão de eventos e passos).

#![allow(dead_code)]

use game::{GameRules, GameRuntime};
use world::{InputEvent, World, WorldEvent, WorldOptions};

/// Evento que vale mostrar (sem física, clima e ecos de entrada).
pub fn interessante(tipo: &str) -> bool {
    !(tipo.starts_with("physics.")
        || tipo.starts_with("climate.")
        || tipo == "input.action"
        || tipo == "scene.op"
        || tipo == "world.restored")
}

/// Linha legível de um evento.
pub fn descrever(e: &WorldEvent) -> String {
    let dados: Vec<String> = e.dados.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let seta = if e.alvo.is_empty() {
        e.origem.clone()
    } else {
        format!("{} → {}", e.origem, e.alvo)
    };
    format!(
        "  [passo {:>4} t={:>6.2}s] {:<20} {:<28} {}",
        e.passo,
        e.tempo_s,
        e.tipo,
        seta,
        dados.join(" ")
    )
}

/// Avança `n` passos guardando (e imprimindo, se pedido) os eventos interessantes.
pub fn passos(w: &mut World<GameRules>, n: u32, log: &mut Vec<WorldEvent>, imprimir: bool) {
    for _ in 0..n {
        let evs = w.step().to_vec();
        for e in evs {
            if interessante(&e.tipo) {
                if imprimir {
                    println!("{}", descrever(&e));
                }
                log.push(e);
            }
        }
    }
}

/// Aplica entradas no mundo.
pub fn aplicar(w: &mut World<GameRules>, entradas: &[InputEvent]) {
    for e in entradas {
        if let Err(err) = w.apply_input(e) {
            println!("  ! entrada recusada: {err}");
        }
    }
}

/// Opções de mundo com o runtime de jogo.
pub fn opcoes() -> WorldOptions<GameRules> {
    let mut o = WorldOptions::default();
    o.extensoes.push(GameRuntime::boxed());
    o
}

/// Posição de uma entidade (texto curto).
pub fn pos(w: &World<GameRules>, id: &str) -> String {
    match w.entity_position(id) {
        Some(p) => format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z),
        None => "(não existe)".into(),
    }
}
