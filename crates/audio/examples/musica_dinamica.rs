//! Música dinâmica offline: exploração → perigo → combate (no próximo compasso) → vitória →
//! silêncio, com as regras de `assets/audio/musica.rules.ron`.
//!
//! Durante cada transição imprime, a cada 100 ms, o ganho de crossfade de cada estado e o
//! nível do canal de música, e mede a maior variação de ganho em 10 ms — mostrando que a troca
//! é uma rampa de potência constante, sem corte seco.
//!
//! ```text
//! cargo run -p audio --example gerar_amostras   # uma vez, gera os WAVs e as regras
//! cargo run -p audio --example musica_dinamica
//! ```

use audio::{
    AudioEngine, Canal, ConfigAudio, EstadoMusica, analise, dsp::ganho_para_db, salvar_wav,
};
use std::path::{Path, PathBuf};

const PASSO: f32 = 0.01;

fn main() {
    if let Err(e) = executar() {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}

fn pasta_saida() -> PathBuf {
    std::env::var_os("EVENGIA_AUDIO_SAIDA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("evengia-audio"))
}

/// Uma medição a cada 10 ms.
struct Amostra {
    t: f32,
    decks: [(EstadoMusica, f32); 4],
    rms_musica: f32,
}

fn ganho_de(a: &Amostra, e: EstadoMusica) -> f32 {
    a.decks
        .iter()
        .filter(|(s, _)| *s == e)
        .fold(0.0, |acc, (_, g)| acc + *g)
}

fn executar() -> Result<(), audio::AudioError> {
    let regras = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio/musica.rules.ron");
    if !regras.exists() {
        eprintln!(
            "faltam as amostras: rode antes `cargo run -p audio --example gerar_amostras` ({})",
            regras.display()
        );
        std::process::exit(1);
    }
    let mut motor = AudioEngine::novo(ConfigAudio::offline(48_000));
    motor.definir_volume(Canal::Musica, 1.0);
    motor.musica().carregar_regras(&regras)?;
    println!("Regras: {}", regras.display());

    // (tempo, estado)
    let roteiro = [
        (0.0, EstadoMusica::Exploracao),
        (6.0, EstadoMusica::Perigo),
        (12.0, EstadoMusica::Combate),
        (20.0, EstadoMusica::Vitoria),
        (27.0, EstadoMusica::Silencio),
    ];
    let duracao = 30.0;
    let mut medidas: Vec<Amostra> = Vec::new();
    let mut audio_total = Vec::new();
    let mut prox = 0;
    let mut t = 0.0f32;
    while t < duracao - 1e-6 {
        while prox < roteiro.len() && roteiro[prox].0 <= t + 1e-6 {
            let (_, e) = roteiro[prox];
            if e == EstadoMusica::Silencio {
                motor.musica().parar(2.0)?;
            } else {
                motor.musica().set_state(e)?;
            }
            prox += 1;
        }
        motor.zerar_niveis();
        audio_total.extend(motor.renderizar(PASSO)?);
        t += PASSO;
        let n = motor.niveis();
        medidas.push(Amostra {
            t,
            decks: n.decks_musica,
            rms_musica: n.musica.rms,
        });
    }

    // Transições: (pedido, de, para).
    let transicoes = [
        (6.0, EstadoMusica::Exploracao, EstadoMusica::Perigo),
        (12.0, EstadoMusica::Perigo, EstadoMusica::Combate),
        (20.0, EstadoMusica::Combate, EstadoMusica::Vitoria),
        (27.0, EstadoMusica::Vitoria, EstadoMusica::Silencio),
    ];
    let cfg = motor.musica().regras().cloned();
    for (pedido, de, para) in transicoes {
        let crossfade = cfg
            .as_ref()
            .and_then(|r| {
                r.estados
                    .get(&para)
                    .and_then(|e| e.crossfade_s)
                    .or(Some(r.crossfade_s))
            })
            .unwrap_or(2.0);
        let crossfade = if para == EstadoMusica::Silencio {
            2.0
        } else {
            crossfade
        };
        let no_compasso = para != EstadoMusica::Silencio
            && cfg
                .as_ref()
                .map(|r| {
                    r.estados
                        .get(&para)
                        .and_then(|e| e.entrar_no_compasso)
                        .unwrap_or(r.entrar_no_compasso)
                })
                .unwrap_or(false);
        println!(
            "\n=== {} → {} (pedido em {pedido:.2} s, crossfade {crossfade:.1} s) ===",
            de.nome(),
            para.nome()
        );
        // Quando a entrada começou de fato (primeira medida com o novo estado soando, ou o
        // antigo começando a cair).
        let comeco = medidas
            .iter()
            .find(|a| {
                a.t >= pedido
                    && if para == EstadoMusica::Silencio {
                        ganho_de(a, de) < 0.999
                    } else {
                        ganho_de(a, para) > 0.0
                    }
            })
            .map(|a| a.t - PASSO)
            .unwrap_or(pedido);
        if no_compasso {
            let compasso = cfg
                .as_ref()
                .and_then(|r| r.estados.get(&de).and_then(|e| r.faixas.get(&e.faixa)))
                .map(|f| 60.0 / f.bpm * f.batidas_por_compasso as f32)
                .unwrap_or(0.0);
            println!(
                "  entra no próximo compasso de {} (compasso de {compasso:.2} s): começou em {comeco:.2} s, {:.2} s depois do pedido",
                de.nome(),
                comeco - pedido
            );
        }
        println!(
            "   t (s)  {:>8}  {:>8}  soma potência   música dBFS",
            de.nome(),
            para.nome()
        );
        let fim = comeco + crossfade + 0.4;
        let mut maior_passo = 0.0f32;
        let mut ant: Option<(f32, f32)> = None;
        for (i, a) in medidas
            .iter()
            .enumerate()
            .filter(|(_, a)| a.t > comeco - 0.3 && a.t <= fim)
        {
            let (gd, gp) = (ganho_de(a, de), ganho_de(a, para));
            if let Some((ad, ap)) = ant {
                maior_passo = maior_passo.max((gd - ad).abs()).max((gp - ap).abs());
            }
            ant = Some((gd, gp));
            if i.is_multiple_of(10) {
                // RMS em janela de 100 ms (suaviza as batidas).
                let ini = i.saturating_sub(9);
                let pot: f32 = medidas[ini..=i]
                    .iter()
                    .map(|m| m.rms_musica.powi(2))
                    .sum::<f32>()
                    / (i + 1 - ini) as f32;
                println!(
                    "  {:>6.2}  {:>8.3}  {:>8.3}  {:>12.3}  {:>12.1}",
                    a.t,
                    gd,
                    gp,
                    gd * gd + gp * gp,
                    ganho_para_db(pot.sqrt())
                );
            }
        }
        println!(
            "  maior variação de ganho em 10 ms: {maior_passo:.4} (corte seco seria 1,0; rampa de {crossfade:.1} s dá ≈ {:.4})",
            PASSO / crossfade * std::f32::consts::FRAC_PI_2
        );
    }

    let est = analise::medir(&audio_total);
    println!(
        "\nSaída: pico {:.4} ({:.2} dBFS), RMS {:.2} dBFS — sem clipping: {}",
        est.pico,
        est.pico_db(),
        est.rms_db(),
        if est.pico <= 1.0 { "SIM" } else { "NÃO" }
    );
    let caminho = pasta_saida().join("musica_dinamica.wav");
    salvar_wav(
        &caminho,
        48_000,
        2,
        &audio_total,
        audio::FormatoWav::Float32,
    )?;
    println!("WAV: {}", caminho.display());
    Ok(())
}
