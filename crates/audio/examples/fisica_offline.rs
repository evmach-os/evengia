//! Sons físicos renderizados offline: impactos de todos os materiais, quebras, respingos,
//! correnteza, fogo que cresce e apaga, vento com rajadas, passos em chãos diferentes, uma
//! rajada de estresse com 300 impactos simultâneos e eventos convertidos de `SimEvent`.
//!
//! Imprime pico e RMS por canal e por trecho, confirma que o pico da saída fica ≤ 1,0 (sem
//! clipping, mesmo no estresse), confere o determinismo (duas renderizações idênticas bit a
//! bit) e grava o WAV.
//!
//! ```text
//! cargo run -p audio --example fisica_offline
//! ```
//!
//! O WAV vai para `$EVENGIA_AUDIO_SAIDA` ou, sem a variável, para `<temp>/evengia-audio/`.

use audio::{
    AudioEngine, AudioEvent, CategoriaMaterial, ConfigAudio, ConversorEventos, FonteId, Listener,
    OrigemVento, analise, salvar_wav,
};
use glam::Vec3;
use sim_core::{DistanceKind, MaterialId, SimEvent};
use std::path::PathBuf;
use std::time::Instant;

const DURACAO: f32 = 14.0;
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

/// Roteiro de eventos (tempo em s, evento).
fn roteiro() -> Vec<(f32, AudioEvent)> {
    let mut r = Vec::new();
    // Impactos de cada categoria, alternando esquerda/direita.
    for (k, cat) in CategoriaMaterial::TODAS.iter().enumerate() {
        let lado = if k.is_multiple_of(2) { -3.0 } else { 3.0 };
        r.push((
            0.2 + k as f32 * 0.3,
            AudioEvent::Impacto {
                pos: Vec3::new(lado, 0.0, -2.0),
                impulso: 0.5 + k as f32 * 0.3,
                categoria: *cat,
            },
        ));
    }
    // Quebras.
    for (k, cat) in [
        CategoriaMaterial::Vidro,
        CategoriaMaterial::Madeira,
        CategoriaMaterial::Pedra,
        CategoriaMaterial::Tecido,
    ]
    .iter()
    .enumerate()
    {
        r.push((
            3.3 + k as f32 * 0.35,
            AudioEvent::Quebra {
                pos: Vec3::new(-2.0 + k as f32 * 1.5, 0.5, -3.0),
                categoria: *cat,
            },
        ));
    }
    // Respingos e correnteza.
    for (t, v) in [(4.7, 2.0), (5.0, 6.0)] {
        r.push((
            t,
            AudioEvent::Respingo {
                pos: Vec3::new(2.0, 0.0, -1.5),
                velocidade: v,
            },
        ));
    }
    r.push((
        5.0,
        AudioEvent::AguaCorrente {
            fonte: FonteId(10),
            pos: Vec3::new(5.0, 0.0, -6.0),
            vazao: 0.2,
        },
    ));
    r.push((
        11.5,
        AudioEvent::AguaCorrente {
            fonte: FonteId(10),
            pos: Vec3::new(5.0, 0.0, -6.0),
            vazao: 0.0,
        },
    ));
    // Fogo: começa fraco, cresce até 1 e apaga.
    let pos_fogo = Vec3::new(-2.5, 0.0, -3.0);
    r.push((
        5.5,
        AudioEvent::FogoInicio {
            fonte: FonteId(1),
            pos: pos_fogo,
            intensidade: 0.2,
        },
    ));
    for k in 0..=12 {
        r.push((
            6.0 + k as f32 * 0.25,
            AudioEvent::FogoIntensidade {
                fonte: FonteId(1),
                pos: pos_fogo,
                intensidade: 0.2 + 0.8 * k as f32 / 12.0,
            },
        ));
    }
    r.push((10.5, AudioEvent::FogoFim { fonte: FonteId(1) }));
    // Vento global com rajadas.
    for (t, v) in [(0.0, 3.0), (6.0, 10.0), (9.0, 18.0), (11.0, 0.0)] {
        r.push((
            t,
            AudioEvent::Vento {
                velocidade: v,
                rajadas: 0.6,
                origem: OrigemVento::Global,
            },
        ));
    }
    // Passos atravessando da esquerda para a direita: terra, pedra, madeira, água.
    let mut t = 1.0;
    let mut k = 0usize;
    while t < 12.5 {
        let cat = match (t / 3.2) as usize {
            0 => CategoriaMaterial::Terra,
            1 => CategoriaMaterial::Pedra,
            2 => CategoriaMaterial::Madeira,
            _ => CategoriaMaterial::Agua,
        };
        let x = -4.0 + 8.0 * (t - 1.0) / 11.5;
        let lado = if k.is_multiple_of(2) { -0.15 } else { 0.15 };
        r.push((
            t,
            AudioEvent::Passo {
                pos: Vec3::new(x + lado, -1.6, -1.0),
                categoria: cat,
                intensidade: 0.5,
            },
        ));
        t += 0.5;
        k += 1;
    }
    // Estresse: 300 impactos fortes ao mesmo tempo, perto do ouvinte.
    let cats = [
        CategoriaMaterial::Metal,
        CategoriaMaterial::Pedra,
        CategoriaMaterial::Vidro,
    ];
    for i in 0..300 {
        let ang = i as f32 * 0.37;
        r.push((
            8.0 + (i % 10) as f32 * 0.002,
            AudioEvent::Impacto {
                pos: Vec3::new(ang.cos() * 1.5, 0.0, ang.sin() * 1.5),
                impulso: 20.0 + (i % 7) as f32 * 10.0,
                categoria: cats[i % 3],
            },
        ));
    }
    r.push((
        8.5,
        AudioEvent::Interface {
            nome: "confirmar".into(),
        },
    ));
    r.sort_by(|a, b| a.0.total_cmp(&b.0));
    r
}

/// Eventos de `sim_core` convertidos pelo agregador (materiais 1 = pedra, 2 = madeira,
/// 3 = água, 4 = metal).
fn eventos_convertidos(imprimir: bool) -> Vec<AudioEvent> {
    let categoria = |m: MaterialId| match m.0 {
        1 => CategoriaMaterial::Pedra,
        2 => CategoriaMaterial::Madeira,
        3 => CategoriaMaterial::Agua,
        4 => CategoriaMaterial::Metal,
        _ => CategoriaMaterial::Generico,
    };
    let mut sim = Vec::new();
    // 40 partículas de pedra batendo no chão de metal na mesma região: vira um só impacto.
    for i in 0..40 {
        sim.push(SimEvent::Impact {
            pos: Vec3::new(1.0 + i as f32 * 0.01, 0.0, -2.0),
            impulse: 0.05,
            material: MaterialId(1),
            other: MaterialId(4),
        });
    }
    sim.push(SimEvent::Break {
        pos: Vec3::new(-1.0, 1.0, -2.0),
        a: 0,
        b: 1,
        kind: DistanceKind::Structural,
        material: MaterialId(2),
    });
    sim.push(SimEvent::Splash {
        pos: Vec3::new(0.0, 0.0, -2.0),
        speed: 4.0,
        material: MaterialId(3),
    });
    let mut saida = Vec::new();
    let mut conv = ConversorEventos::new();
    conv.converter(&sim, categoria, &mut saida);
    if imprimir {
        println!(
            "  {} eventos de SimEvent → {} eventos sonoros após agregação",
            sim.len(),
            saida.len()
        );
    }
    saida
}

/// Trecho do roteiro medido separadamente (termina em `fim`, s).
struct Trecho {
    nome: &'static str,
    fim: f32,
}

fn renderizar(imprimir: bool) -> Result<Vec<f32>, audio::AudioError> {
    let mut motor = AudioEngine::novo(ConfigAudio::offline(48_000));
    motor.definir_ouvinte(Listener::olhando_para(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, -1.0),
    ))?;
    let eventos = roteiro();
    let convertidos = eventos_convertidos(imprimir);
    let trechos = [
        Trecho {
            nome: "impactos",
            fim: 3.2,
        },
        Trecho {
            nome: "quebras",
            fim: 4.6,
        },
        Trecho {
            nome: "água",
            fim: 5.5,
        },
        Trecho {
            nome: "fogo+vento",
            fim: 8.0,
        },
        Trecho {
            nome: "ESTRESSE",
            fim: 9.0,
        },
        Trecho {
            nome: "fogo forte",
            fim: 10.5,
        },
        Trecho {
            nome: "final",
            fim: 12.0,
        },
        Trecho {
            nome: "SimEvent",
            fim: DURACAO,
        },
    ];
    if imprimir {
        println!(
            "\n  trecho         efeitos pico     efeitos RMS   pré pico saída pico  redução  vozes roubadas  descart."
        );
    }
    let mut amostras = Vec::new();
    let mut prox = 0;
    let mut trecho = 0;
    let mut t = 0.0f32;
    let mut convertidos_enviados = false;
    let mut max_vozes = 0;
    motor.zerar_niveis();
    while t < DURACAO - 1e-6 {
        while prox < eventos.len() && eventos[prox].0 <= t + 1e-6 {
            motor.emitir(eventos[prox].1.clone())?;
            prox += 1;
        }
        if !convertidos_enviados && t >= 12.0 {
            motor.emitir_varios(convertidos.clone())?;
            convertidos_enviados = true;
        }
        amostras.extend(motor.renderizar(PASSO)?);
        t += PASSO;
        max_vozes = max_vozes.max(motor.niveis().vozes_ativas);
        if trecho < trechos.len() && t >= trechos[trecho].fim - 1e-4 {
            let n = motor.niveis();
            if imprimir {
                println!(
                    "  {:<11} {:>9.3} ({:>5.1}) {:>9.4} ({:>5.1}) {:>10.3} {:>10.3} {:>6.1}dB {:>6} {:>8} {:>9}",
                    trechos[trecho].nome,
                    n.efeitos.pico,
                    n.efeitos.pico_db(),
                    n.efeitos.rms,
                    n.efeitos.rms_db(),
                    n.master_pre.pico,
                    n.master.pico,
                    n.reducao_db,
                    max_vozes,
                    n.vozes_roubadas,
                    n.descartados
                );
            }
            motor.zerar_niveis();
            max_vozes = 0;
            trecho += 1;
        }
    }
    Ok(amostras)
}

/// Assinatura de sons isolados: pico, duração até -40 dB do pico e frequência média estimada
/// por cruzamentos de zero (aproxima o "brilho" do timbre).
fn assinaturas() -> Result<(), audio::AudioError> {
    let medir =
        |evento: AudioEvent, segundos: f32| -> Result<(f32, f32, f32, f32), audio::AudioError> {
            let mut m = AudioEngine::novo(ConfigAudio::offline(48_000));
            m.emitir(evento)?;
            let a = m.renderizar(segundos)?;
            let l: Vec<f32> = a.iter().step_by(2).copied().collect();
            let est = analise::medir(&l);
            let limite = est.pico * 0.01;
            let fim = l.iter().rposition(|s| s.abs() > limite).unwrap_or(0).max(1);
            let cruzamentos = l[..fim]
                .windows(2)
                .filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0))
                .count();
            let dur = fim as f32 / 48_000.0;
            Ok((est.pico, dur, cruzamentos as f32 / dur / 2.0, est.rms))
        };
    println!("\nAssinatura por material (impacto de 1 N·s a 2 m, à frente):");
    println!("  material     pico duração -40dB  freq. média");
    for cat in CategoriaMaterial::TODAS {
        let (pico, dur, freq, _) = medir(
            AudioEvent::Impacto {
                pos: Vec3::new(0.0, 0.0, -2.0),
                impulso: 1.0,
                categoria: cat,
            },
            2.5,
        )?;
        println!(
            "  {:<9} {pico:>7.3} {:>11.0} ms {freq:>9.0} Hz",
            cat.nome(),
            dur * 1000.0
        );
    }
    println!("  Impulso × nível (metal a 2 m):");
    for imp in [0.01f32, 0.1, 1.0, 10.0, 100.0] {
        let (pico, _, _, _) = medir(
            AudioEvent::Impacto {
                pos: Vec3::new(0.0, 0.0, -2.0),
                impulso: imp,
                categoria: CategoriaMaterial::Metal,
            },
            2.0,
        )?;
        println!(
            "    {imp:>6} N·s → pico {pico:.3} ({:.1} dBFS)",
            audio::dsp::ganho_para_db(pico)
        );
    }
    println!("  Contínuos (RMS em 3 s):");
    for v in [5.0f32, 10.0, 20.0] {
        let (_, _, _, rms) = medir(
            AudioEvent::Vento {
                velocidade: v,
                rajadas: 0.5,
                origem: OrigemVento::Global,
            },
            3.0,
        )?;
        println!(
            "    vento {v:>4} m/s → RMS {:.1} dBFS",
            audio::dsp::ganho_para_db(rms)
        );
    }
    for i in [0.2f32, 0.6, 1.0] {
        let (_, _, _, rms) = medir(
            AudioEvent::FogoInicio {
                fonte: FonteId(1),
                pos: Vec3::new(0.0, 0.0, -2.0),
                intensidade: i,
            },
            3.0,
        )?;
        println!(
            "    fogo intensidade {i:.1} → RMS {:.1} dBFS",
            audio::dsp::ganho_para_db(rms)
        );
    }
    for q in [0.02f32, 0.2, 2.0] {
        let (_, _, _, rms) = medir(
            AudioEvent::AguaCorrente {
                fonte: FonteId(2),
                pos: Vec3::new(0.0, 0.0, -2.0),
                vazao: q,
            },
            3.0,
        )?;
        println!(
            "    correnteza {q:>4} m³/s → RMS {:.1} dBFS",
            audio::dsp::ganho_para_db(rms)
        );
    }
    println!("  Espacialização (impacto de metal de 1 N·s):");
    for (rotulo, pos, oclusao) in [
        ("à esquerda, 2 m", Vec3::new(-2.0, 0.0, 0.0), 0.0f32),
        ("à direita, 2 m", Vec3::new(2.0, 0.0, 0.0), 0.0),
        ("à frente, 2 m", Vec3::new(0.0, 0.0, -2.0), 0.0),
        ("à frente, 20 m", Vec3::new(0.0, 0.0, -20.0), 0.0),
        ("à frente, 2 m, ocluído", Vec3::new(0.0, 0.0, -2.0), 1.0),
    ] {
        let mut m = AudioEngine::novo(ConfigAudio::offline(48_000));
        m.definir_oclusao(Some(Box::new(move |_, _| oclusao)));
        m.emitir(AudioEvent::Impacto {
            pos,
            impulso: 1.0,
            categoria: CategoriaMaterial::Metal,
        })?;
        let a = m.renderizar(1.5)?;
        let (l, r) = (
            analise::medir_canal(&a, 2, 0),
            analise::medir_canal(&a, 2, 1),
        );
        let (quadros, _) = a.as_chunks::<2>();
        let mono: Vec<f32> = quadros.iter().map(|q| q[0] + q[1]).collect();
        let cruz = mono
            .windows(2)
            .filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0))
            .count();
        println!(
            "    {rotulo:<24} E {:>6.1} dB  D {:>6.1} dB  freq. média {:>5.0} Hz",
            l.rms_db(),
            r.rms_db(),
            cruz as f32 / 1.5 / 2.0
        );
    }
    Ok(())
}

fn executar() -> Result<(), audio::AudioError> {
    println!("Sons físicos offline: {DURACAO} s a 48 kHz, ouvinte na origem olhando para -Z");
    let inicio = Instant::now();
    let a = renderizar(true)?;
    let gasto = inicio.elapsed().as_secs_f32();
    let b = renderizar(false)?;

    let l = analise::medir_canal(&a, 2, 0);
    let r = analise::medir_canal(&a, 2, 1);
    let tudo = analise::medir(&a);
    println!("\nSaída final:");
    println!(
        "  esquerdo: pico {:.4} ({:.2} dBFS)  RMS {:.4} ({:.2} dBFS)",
        l.pico,
        l.pico_db(),
        l.rms,
        l.rms_db()
    );
    println!(
        "  direito:  pico {:.4} ({:.2} dBFS)  RMS {:.4} ({:.2} dBFS)",
        r.pico,
        r.pico_db(),
        r.rms,
        r.rms_db()
    );
    let sem_clip = tudo.pico <= 1.0 && a.iter().all(|s| s.is_finite());
    println!(
        "  pico ≤ 1,0 (sem clipping): {}  (pico {:.4}, teto do limitador -1 dBFS = 0,8913)",
        if sem_clip { "SIM" } else { "NÃO" },
        tudo.pico
    );
    let (ha, hb) = (analise::hash_amostras(&a), analise::hash_amostras(&b));
    println!(
        "  determinismo: hash {ha:016x} vs {hb:016x} → {}",
        if ha == hb { "idênticos" } else { "DIFERENTES" }
    );
    println!(
        "  velocidade: {:.1} s de áudio em {:.2} s ({:.0}× tempo real)",
        DURACAO,
        gasto,
        DURACAO / gasto.max(1e-6)
    );
    assinaturas()?;
    let caminho = pasta_saida().join("fisica_offline.wav");
    salvar_wav(&caminho, 48_000, 2, &a, audio::FormatoWav::Float32)?;
    println!("  WAV: {}", caminho.display());
    if !sem_clip || ha != hb {
        std::process::exit(2);
    }
    Ok(())
}
