//! Teste automático de uma fase vencível: a fase de exemplo do `game` (vila do portão: falar
//! com o velho, pegar a chave, abrir a porta, sair) num projeto criado do modelo. 128 partidas
//! em paralelo, headless, com as quatro estratégias; imprime o relatório (vitória/derrota,
//! tempos, objetivos, onde trava, rotas, análise estática), grava os PNGs dos mapas de calor e
//! confere: (1) a mesma semente dá a mesma partida; (2) o replay de uma partida reabre numa
//! engine nova (como o editor faz) e reproduz com o hash idêntico.
//!
//! `cargo run -p agents --release --features construcao --example playtest_fase [partidas]`

#[path = "playtest_comum/mod.rs"]
mod comum;

use agents::playtest::{
    self, FimPartida, PlaytestConfig, SalvarReplays, Veredito, jogar_uma, verificar_replay,
};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let partidas: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(128);
    let dir = comum::pasta_saida().join("playtest_exemplos").join("vila");
    comum::projeto_vila(&dir)?;
    println!("projeto: {}", dir.display());

    let mut cfg = PlaytestConfig::new(&dir);
    cfg.cena = Some("cenas/fase_vila.scene.ron".into());
    cfg.partidas = partidas;
    cfg.tempo_max_s = 90.0;
    cfg.seed = 2026;
    cfg.salvar_replays = SalvarReplays::Problematicas;
    let t0 = Instant::now();
    let rel = playtest::executar(&cfg)?;
    let total = t0.elapsed().as_secs_f64();
    println!("\n{}", rel.texto());
    println!(
        "tempo total: {total:.1} s para {} partidas ({:.1} partidas/s, {} fios)",
        rel.jogadas,
        rel.jogadas as f64 / total.max(1e-9),
        rayon::current_num_threads()
    );

    // Mesma semente, mesma partida: refaz a partida 5 sozinha e compara com a do lote.
    let i = 5.min(partidas - 1);
    let sozinha = jogar_uma(&cfg, i)?;
    let no_lote = &rel.resultados[i];
    let igual = sozinha.hash_final == no_lote.hash_final
        && sozinha.passos == no_lote.passos
        && sozinha.fim == no_lote.fim;
    println!(
        "\npartida {i} refeita sozinha: {} em {:.2} s, hash {:016x} — {} da partida do lote ({:016x})",
        sozinha.fim.nome(),
        sozinha.tempo_s,
        sozinha.hash_final,
        if igual { "IGUAL" } else { "DIFERENTE" },
        no_lote.hash_final
    );

    // Replay: o de uma partida problemática, ou o da partida refeita acima.
    let replay = rel
        .problematicas
        .iter()
        .find_map(|p| p.replay.clone())
        .or(sozinha.replay.clone())
        .ok_or("nenhum replay gravado")?;
    let v = verificar_replay(&dir, &replay)?;
    println!(
        "replay {} reaberto numa engine nova: {} passos, {} hashes conferidos, hash gravado {:016x}, obtido {:016x} → {} ({:.2} s)",
        v.caminho.display(),
        v.passos,
        v.verificacoes,
        v.hash_gravado,
        v.hash_obtido,
        if v.identico { "IDÊNTICO" } else { "DIVERGIU" },
        v.segundos
    );
    if let Some(d) = &v.divergencia {
        println!("  divergência: {d}");
    }

    let venceu = rel
        .resultados
        .iter()
        .filter(|r| matches!(r.fim, FimPartida::Venceu { .. }))
        .count();
    if rel.veredito != Veredito::Vencivel || venceu == 0 {
        return Err("a fase vencível não foi vencida".into());
    }
    if !igual || !v.identico {
        return Err("determinismo ou replay falharam".into());
    }
    Ok(())
}
