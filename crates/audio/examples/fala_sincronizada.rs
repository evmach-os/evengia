//! Falas sincronizadas com a linha do tempo, tocando junto com música e efeitos (offline).
//!
//! Roteiro (linha do tempo em s):
//! - 0,0: música de exploração, fogo crepitando e vento leve.
//! - 2,0: fala "ola" (narrador, centralizada) desde o início.
//! - 6,0: fala "cuidado" espacializada à direita do ouvinte.
//! - 9,5: fala "vitoria" ressincronizada: a linha do tempo diz que ela começou em 8,7 s, então
//!   toca a partir de 0,8 s dentro da fala.
//! - 12,0: fala "ola" de novo, com início atrasado em 0,5 s (`inicio_s` negativo).
//!
//! A cada 250 ms imprime o nível da música, o duck aplicado, o nível das vozes, a posição de
//! cada fala (`position_s`) com o erro em relação à linha do tempo, e a amplitude para a
//! sincronia labial.
//!
//! ```text
//! cargo run -p audio --example gerar_amostras   # uma vez
//! cargo run -p audio --example fala_sincronizada
//! ```

use audio::dsp::ganho_para_db;
use audio::{
    AudioEngine, AudioEvent, Canal, ConfigAudio, EstadoMusica, FonteId, Listener, OrigemVento,
    analise, salvar_wav,
};
use glam::Vec3;
use std::path::{Path, PathBuf};

const PASSO: f32 = 0.01;
const PASSOS_POR_S: usize = 100;

/// Índice do passo de 10 ms em que cai o instante `t` (s).
fn passo_de(t: f32) -> usize {
    (t as f64 * PASSOS_POR_S as f64).round() as usize
}
const DURACAO: f32 = 16.0;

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

/// Fala no roteiro: id, arquivo, momento do pedido, posição inicial dentro da fala, posição
/// no mundo.
struct Pedido {
    id: &'static str,
    arquivo: &'static str,
    t: f32,
    inicio_s: f32,
    pos: Option<Vec3>,
}

/// Resultado de uma renderização: amostras e, a cada 10 ms, (nível da música, duck).
struct Render {
    amostras: Vec<f32>,
    musica: Vec<(f32, f32)>,
    maior_erro_ms: f32,
}

fn pedidos() -> [Pedido; 4] {
    [
        Pedido {
            id: "ola",
            arquivo: "falas/ola_viajante.wav",
            t: 2.0,
            inicio_s: 0.0,
            pos: None,
        },
        Pedido {
            id: "cuidado",
            arquivo: "falas/cuidado.wav",
            t: 6.0,
            inicio_s: 0.0,
            pos: Some(Vec3::new(3.0, 0.0, -1.0)),
        },
        Pedido {
            id: "vitoria",
            arquivo: "falas/vitoria.wav",
            t: 9.5,
            inicio_s: 0.8,
            pos: None,
        },
        Pedido {
            id: "ola2",
            arquivo: "falas/ola_viajante.wav",
            t: 12.0,
            inicio_s: -0.5,
            pos: None,
        },
    ]
}

fn renderizar(assets: &Path, duck_db: f32, imprimir: bool) -> Result<Render, audio::AudioError> {
    let mut motor = AudioEngine::novo(ConfigAudio::offline(48_000));
    motor.definir_ouvinte(Listener::default())?;
    motor.definir_volume(Canal::Musica, 0.8);
    motor
        .musica()
        .carregar_regras(assets.join("musica.rules.ron"))?;
    motor.musica().set_state(EstadoMusica::Exploracao)?;
    motor.vozes().definir_duck_db(duck_db)?;
    motor.emitir(AudioEvent::FogoInicio {
        fonte: FonteId(1),
        pos: Vec3::new(-3.0, 0.0, -4.0),
        intensidade: 0.5,
    })?;
    motor.emitir(AudioEvent::Vento {
        velocidade: 6.0,
        rajadas: 0.5,
        origem: OrigemVento::Global,
    })?;
    let pedidos = pedidos();
    if imprimir {
        for p in &pedidos {
            let d = motor.carregar_wav(assets.join(p.arquivo))?;
            println!(
                "fala {:<8} {:<24} {:.2} s (WAV em 22,05 kHz → reamostrada para {} Hz)",
                p.id,
                p.arquivo,
                d.duracao_s(),
                motor.taxa()
            );
        }
        println!(
            "\n t (s) │ música dB   duck │  vozes dB │ posição das falas (erro vs linha do tempo)   │ boca"
        );
    }
    let mut r = Render {
        amostras: Vec::new(),
        musica: Vec::new(),
        maior_erro_ms: 0.0,
    };
    let passos = (DURACAO / PASSO).round() as usize;
    let mut prox = 0;
    motor.zerar_niveis();
    for passo_n in 0..passos {
        // Pedidos agendados por índice inteiro de passo (sem erro de ponto flutuante).
        while prox < pedidos.len() && passo_de(pedidos[prox].t) <= passo_n {
            let p = &pedidos[prox];
            let caminho = assets.join(p.arquivo);
            match p.pos {
                Some(pos) => {
                    motor
                        .vozes()
                        .play_line_em(p.id, caminho.as_path(), p.inicio_s, pos)?
                }
                None => motor
                    .vozes()
                    .play_line(p.id, caminho.as_path(), p.inicio_s)?,
            }
            prox += 1;
        }
        motor.zerar_niveis();
        r.amostras.extend(motor.renderizar(PASSO)?);
        let t = (passo_n + 1) as f64 / PASSOS_POR_S as f64;
        let n = motor.niveis();
        r.musica.push((n.musica.rms, n.duck));
        // Sincronia: posição publicada pela thread de áudio vs posição esperada.
        let mut linhas = String::new();
        let mut boca = String::new();
        for p in &pedidos {
            if let Some(pos) = motor.vozes_ref().position_s(p.id) {
                let decorrido = (passo_n + 1 - passo_de(p.t)) as f64 / PASSOS_POR_S as f64;
                let esperado = decorrido + p.inicio_s as f64;
                let erro_ms = ((pos as f64 - esperado) * 1000.0) as f32;
                r.maior_erro_ms = r.maior_erro_ms.max(erro_ms.abs());
                linhas.push_str(&format!("{}={:+.2}s({:+.2}ms) ", p.id, pos, erro_ms));
                let a = motor.vozes_ref().amplitude(p.id);
                let barras = ((a * 40.0).min(10.0)) as usize;
                boca.push_str(&format!("{:<10}", "▮".repeat(barras)));
            }
        }
        if imprimir && (passo_n + 1).is_multiple_of(25) {
            println!(
                " {:>5.2} │ {:>9.1} {:>6.3} │ {:>9.1} │ {:<44} │ {}",
                t,
                n.musica.rms_db(),
                n.duck,
                n.vozes.rms_db(),
                linhas,
                boca
            );
        }
    }
    Ok(r)
}

fn executar() -> Result<(), audio::AudioError> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio");
    if !assets.join("musica.rules.ron").exists() {
        eprintln!(
            "faltam as amostras: rode antes `cargo run -p audio --example gerar_amostras` ({})",
            assets.display()
        );
        std::process::exit(1);
    }
    let com = renderizar(&assets, -10.0, true)?;
    // Mesma cena sem duck: a diferença no canal de música durante as falas é o duck real.
    let sem = renderizar(&assets, 0.0, false)?;
    let (mut p_com, mut p_sem, mut n) = (0.0f64, 0.0f64, 0usize);
    let mut duck_min = 1.0f32;
    for ((rms_c, duck), (rms_s, _)) in com.musica.iter().zip(&sem.musica) {
        duck_min = duck_min.min(*duck);
        if *duck < 0.33 {
            p_com += (*rms_c as f64).powi(2);
            p_sem += (*rms_s as f64).powi(2);
            n += 1;
        }
    }
    let reducao = 10.0 * (p_com / p_sem.max(1e-20)).log10();
    println!(
        "\nDuck: configurado -10,0 dB; ganho mínimo aplicado {duck_min:.3} ({:.1} dB)",
        ganho_para_db(duck_min)
    );
    println!(
        "      música durante as falas: {:.1} dB em relação à mesma cena sem duck ({} janelas de 10 ms)",
        reducao, n
    );
    println!(
        "Sincronia: maior erro entre position_s e a linha do tempo = {:.3} ms",
        com.maior_erro_ms
    );
    let est = analise::medir(&com.amostras);
    println!(
        "Saída: pico {:.4} ({:.2} dBFS) — sem clipping: {}",
        est.pico,
        est.pico_db(),
        if est.pico <= 1.0 { "SIM" } else { "NÃO" }
    );
    let caminho = pasta_saida().join("fala_sincronizada.wav");
    salvar_wav(
        &caminho,
        48_000,
        2,
        &com.amostras,
        audio::FormatoWav::Float32,
    )?;
    println!("WAV: {}", caminho.display());
    Ok(())
}
