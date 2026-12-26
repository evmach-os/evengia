//! Teste automático de fases impossíveis: duas variantes da fase de exemplo do `game`.
//!
//! 1. **Porta sem interação**: a interação "abrir_porta" foi apagada; nada conclui o objetivo
//!    `abrir_porta`. A análise estática acusa o objetivo bloqueado (regras) e a dependência
//!    (`sair`); nas partidas ninguém vence e todos travam com `abrir_porta` ativo.
//! 2. **Chave atrás de água funda**: a chave fica numa ilha cercada por um fosso de 1,6 m de
//!    água; entrar na água funda mata. As regras estão certas, mas a navegação mostra que o
//!    alvo da interação `pegar_chave` é inalcançável e aponta onde (a margem do fosso) e por quê
//!    (água funda para quem não nada). Nas partidas, quem tenta em linha reta morre no fosso
//!    (mapa de calor das mortes) e o cauteloso fica rodando (mapa das paradas).
//!
//! Nas duas, o limite de tempo da fase cai para 60 s (teste mais curto). Cada variante roda 128
//! partidas em paralelo; as problemáticas gravam replay, e um deles é
//! reaberto numa engine nova e reproduzido com o hash idêntico.
//!
//! `cargo run -p agents --release --features construcao --example playtest_impossivel [partidas] [porta|ilha|ambas]`

#[path = "playtest_comum/mod.rs"]
mod comum;

use agents::playtest::{self, OrigemBloqueio, PlaytestConfig, Veredito, verificar_replay};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let partidas: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(128);
    let dir = comum::pasta_saida()
        .join("playtest_exemplos")
        .join("vila_impossivel");
    comum::projeto_vila(&dir)?;
    let quais = std::env::args().nth(2).unwrap_or_else(|| "ambas".into());
    let mut variantes = Vec::new();
    if quais != "ilha" {
        variantes.push((
            "porta sem interação",
            comum::variante_porta_sem_interacao(&dir)?,
        ));
    }
    if quais != "porta" {
        variantes.push((
            "chave atrás de água funda",
            comum::variante_chave_na_ilha(&dir)?,
        ));
    }
    let mut falhas = Vec::new();
    for (nome, cena) in variantes {
        println!("\n==================== {nome} ({cena}) ====================");
        let mut cfg = PlaytestConfig::new(&dir);
        cfg.cena = Some(cena.clone());
        cfg.partidas = partidas;
        cfg.tempo_max_s = 70.0;
        cfg.seed = 99;
        let t0 = Instant::now();
        let rel = playtest::executar(&cfg)?;
        println!("{}", rel.texto());
        println!(
            "tempo total: {:.1} s ({:.1} partidas/s, {} fios)",
            t0.elapsed().as_secs_f64(),
            rel.partidas_por_s(),
            rayon::current_num_threads()
        );
        println!("onde está o bloqueio:");
        for b in &rel.bloqueios {
            println!(
                "  [{}] {} → {}{}",
                b.origem.nome(),
                b.objetivo,
                b.motivo,
                b.onde
                    .map(|p| format!(" (em {:.1}, {:.1}, {:.1})", p.x, p.y, p.z))
                    .unwrap_or_default()
            );
        }
        if let Some(r) = rel.problematicas.iter().find_map(|p| p.replay.clone()) {
            let v = verificar_replay(&dir, &r)?;
            println!(
                "replay de uma partida problemática ({}) reaberto: {} passos, hash {:016x} = {:016x}? {}",
                v.caminho.display(),
                v.passos,
                v.hash_gravado,
                v.hash_obtido,
                if v.identico { "IDÊNTICO" } else { "DIVERGIU" }
            );
            if !v.identico {
                falhas.push(format!("{nome}: replay divergiu"));
            }
        }
        let detectou = rel.veredito == Veredito::Impossivel && rel.vitorias == 0;
        let origem_esperada = if cena.contains("porta") {
            OrigemBloqueio::Logica
        } else {
            OrigemBloqueio::Navegacao
        };
        let apontou = rel
            .bloqueios
            .iter()
            .any(|b| b.origem == origem_esperada && b.onde.is_some());
        println!(
            "detectou fase impossível: {} | apontou o bloqueio ({}) com posição: {}",
            if detectou { "SIM" } else { "NÃO" },
            origem_esperada.nome(),
            if apontou { "SIM" } else { "NÃO" }
        );
        if !detectou || !apontou {
            falhas.push(format!("{nome}: não detectou/apontou o bloqueio"));
        }
    }
    if !falhas.is_empty() {
        return Err(falhas.join("; ").into());
    }
    Ok(())
}
