//! Gera as amostras sintéticas de `assets/audio/`: música procedural, falas por síntese de
//! formantes e sons de interface, mais o arquivo de regras `musica.rules.ron`.
//!
//! Tudo é sintetizado por código (nenhum som de terceiros) e de forma determinística.
//!
//! ```text
//! cargo run -p audio --example gerar_amostras [pasta_de_saida]
//! ```
//!
//! - `musica/`: exploracao, perigo, combate, vitoria, derrota (8–16 s, laço limpo: as notas e o
//!   reverb são renderizados de forma circular) e a camada `tambores` (sincronizada com combate).
//!   48 kHz, estéreo, 16 bits.
//! - `falas/`: três falas sintéticas (sílabas com formantes), 22,05 kHz mono 16 bits — testam a
//!   reamostragem na carga.
//! - `interface/`: `ui_clique` e `ui_confirmar`, 44,1 kHz mono 24 bits.

use audio::analise;
use audio::dsp::{Ruido, Svf, pan_potencia_constante};
use audio::{
    CamadaDef, EstadoDef, EstadoMusica, FaixaDef, FormatoWav, MusicRules, SampleBuffer,
    VERSAO_REGRAS_MUSICA,
};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};
use std::path::{Path, PathBuf};

const TAXA: u32 = 48_000;
const TF: f32 = TAXA as f32;
const TAXA_FALA: u32 = 22_050;
const TAXA_UI: u32 = 44_100;

fn main() {
    if let Err(e) = executar() {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}

fn executar() -> Result<(), audio::AudioError> {
    let pasta = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio"));
    println!("Gerando amostras em {}", pasta.display());

    // --- Música ---
    let faixas: Vec<(&str, f32, u32, u32, Faixa)> = vec![
        ("exploracao", 90.0, 4, 4, exploracao()),
        ("perigo", 100.0, 4, 4, perigo()),
        ("combate", 140.0, 8, 4, combate()),
        ("tambores", 140.0, 8, 4, tambores()),
        ("vitoria", 112.0, 4, 4, vitoria()),
        ("derrota", 72.0, 3, 4, derrota()),
    ];
    println!("\nMúsica (48 kHz, estéreo):");
    let mut defs = BTreeMap::new();
    for (nome, bpm, compassos, batidas, mut f) in faixas {
        f.normalizar(0.7);
        let buf = SampleBuffer::estereo_de_canais(TAXA, &f.l, &f.r)?;
        let rel = format!("musica/{nome}.wav");
        buf.salvar_wav(pasta.join(&rel), FormatoWav::Pcm16)?;
        let est = analise::medir(buf.dados());
        let emenda = f.salto_emenda(compassos);
        println!(
            "  {nome:<11} {bpm:>5.0} bpm  {compassos} compassos  {:>5.2} s  pico {:>6.2} dBFS  RMS {:>6.2} dBFS  salto na emenda {:.4} (nos outros compassos {:.4})",
            buf.duracao_s(),
            est.pico_db(),
            est.rms_db(),
            emenda.0,
            emenda.1
        );
        defs.insert(
            nome.to_string(),
            FaixaDef {
                arquivo: rel,
                bpm,
                batidas_por_compasso: batidas,
                repetir: true,
                volume: 1.0,
            },
        );
    }

    // --- Regras de música ---
    let mut estados = BTreeMap::new();
    let estado = |faixa: &str| EstadoDef {
        faixa: faixa.into(),
        camadas: vec![],
        volume: 1.0,
        crossfade_s: None,
        entrar_no_compasso: None,
    };
    estados.insert(EstadoMusica::Exploracao, estado("exploracao"));
    estados.insert(
        EstadoMusica::Perigo,
        EstadoDef {
            crossfade_s: Some(2.0),
            ..estado("perigo")
        },
    );
    estados.insert(
        EstadoMusica::Combate,
        EstadoDef {
            camadas: vec![CamadaDef {
                faixa: "tambores".into(),
                volume: 0.8,
            }],
            crossfade_s: Some(1.0),
            entrar_no_compasso: Some(true),
            ..estado("combate")
        },
    );
    estados.insert(
        EstadoMusica::Vitoria,
        EstadoDef {
            crossfade_s: Some(1.5),
            ..estado("vitoria")
        },
    );
    estados.insert(
        EstadoMusica::Derrota,
        EstadoDef {
            crossfade_s: Some(3.0),
            volume: 0.9,
            ..estado("derrota")
        },
    );
    let regras = MusicRules {
        version: VERSAO_REGRAS_MUSICA,
        crossfade_s: 2.5,
        entrar_no_compasso: false,
        faixas: defs,
        estados,
    };
    let texto = format!(
        "// Regras de música dinâmica da Evengia (formato v{VERSAO_REGRAS_MUSICA}).\n\
         // Gerado por `cargo run -p audio --example gerar_amostras`. Caminhos relativos a esta pasta.\n\
         // Estados: exploracao, perigo, combate, vitoria, derrota → faixa + camadas + transição.\n{}\n",
        regras.para_ron()?
    );
    let caminho_regras = pasta.join("musica.rules.ron");
    std::fs::write(&caminho_regras, texto).map_err(|fonte| audio::AudioError::Io {
        caminho: caminho_regras.clone(),
        fonte,
    })?;
    let relidas = MusicRules::carregar(&caminho_regras)?;
    println!(
        "\nRegras: {} ({} faixas, {} estados; releitura {})",
        caminho_regras.display(),
        relidas.faixas.len(),
        relidas.estados.len(),
        if relidas == regras {
            "idêntica"
        } else {
            "DIFERENTE"
        }
    );

    // --- Falas ---
    println!("\nFalas (22,05 kHz mono, síntese de formantes):");
    let falas = [
        (
            "ola_viajante",
            "o l 'a: _ v i a 'Z a~ t S i _ _ b e~ 'v i~ d u a 'v i: l a",
            110.0,
            1.0,
            false,
        ),
        (
            "cuidado",
            "k u i 'd a: d u _ _ u z 'l o b u z v o u 't a: r a~ u",
            205.0,
            1.17,
            true,
        ),
        (
            "vitoria",
            "k o~ s e 'g i~ m u s _ _ a v i 't O: r i a 'E: n 'O s a",
            150.0,
            1.1,
            true,
        ),
    ];
    for (nome, texto, f0, escala, exclamacao) in falas {
        let mut a = falar(
            texto,
            f0,
            escala,
            exclamacao,
            TAXA_FALA as f32,
            semente_de(nome),
        );
        normalizar_mono(&mut a, 0.8);
        let buf = SampleBuffer::mono(TAXA_FALA, a)?;
        buf.salvar_wav(pasta.join(format!("falas/{nome}.wav")), FormatoWav::Pcm16)?;
        let est = analise::medir(buf.dados());
        println!(
            "  {nome:<13} {:>4.2} s  f0 {f0:>3.0} Hz  pico {:>6.2} dBFS  RMS {:>6.2} dBFS",
            buf.duracao_s(),
            est.pico_db(),
            est.rms_db()
        );
    }

    // --- Interface ---
    println!("\nInterface (44,1 kHz mono, 24 bits):");
    let mut clique = ui_clique(TAXA_UI as f32);
    normalizar_mono(&mut clique, 0.6);
    let mut confirmar = ui_confirmar(TAXA_UI as f32);
    normalizar_mono(&mut confirmar, 0.6);
    for (nome, dados) in [("ui_clique", clique), ("ui_confirmar", confirmar)] {
        let buf = SampleBuffer::mono(TAXA_UI, dados)?;
        buf.salvar_wav(
            pasta.join(format!("interface/{nome}.wav")),
            FormatoWav::Pcm24,
        )?;
        let est = analise::medir(buf.dados());
        println!(
            "  {nome:<13} {:>5.3} s  pico {:>6.2} dBFS  RMS {:>6.2} dBFS",
            buf.duracao_s(),
            est.pico_db(),
            est.rms_db()
        );
    }
    verificar_carregador()?;
    println!("\nPronto.");
    Ok(())
}

/// Grava um tom de 440 Hz (amplitude 0,5) em cada formato de WAV suportado, relê com o
/// carregador do áudio e confere canais, erro de quantização e a reamostragem para 48 kHz.
fn verificar_carregador() -> Result<(), audio::AudioError> {
    let pasta = std::env::temp_dir().join("evengia-audio").join("formatos");
    std::fs::create_dir_all(&pasta).map_err(|fonte| audio::AudioError::Io {
        caminho: pasta.clone(),
        fonte,
    })?;
    println!("\nCarregador WAV (tom de 440 Hz a 0,5 gravado a 44,1 kHz e relido):");
    let mut cache = audio::BufferCache::new(TAXA);
    for (bits, float) in [
        (8u16, false),
        (16, false),
        (24, false),
        (32, false),
        (32, true),
    ] {
        for canais in [1u16, 2] {
            let caminho = pasta.join(format!(
                "tom_{bits}{}_{canais}c.wav",
                if float { "f" } else { "i" }
            ));
            let spec = hound::WavSpec {
                channels: canais,
                sample_rate: TAXA_UI,
                bits_per_sample: bits,
                sample_format: if float {
                    hound::SampleFormat::Float
                } else {
                    hound::SampleFormat::Int
                },
            };
            let erro = |fonte| audio::AudioError::GravarWav {
                caminho: caminho.clone(),
                fonte,
            };
            let original: Vec<f32> = (0..TAXA_UI as usize / 10)
                .map(|i| 0.5 * (TAU * 440.0 * i as f32 / TAXA_UI as f32).sin())
                .collect();
            let mut w = hound::WavWriter::create(&caminho, spec).map_err(erro)?;
            for &v in &original {
                for _ in 0..canais {
                    match (bits, float) {
                        (_, true) => w.write_sample(v),
                        (8, _) => w.write_sample((v * 127.0).round() as i8),
                        (16, _) => w.write_sample((v * 32_767.0).round() as i16),
                        (24, _) => w.write_sample((v as f64 * 8_388_607.0).round() as i32),
                        _ => w.write_sample((v as f64 * 2_147_483_647.0).round() as i32),
                    }
                    .map_err(erro)?;
                }
            }
            w.finalize().map_err(erro)?;
            let lido = SampleBuffer::carregar_wav(&caminho)?;
            let erro_max = original
                .iter()
                .enumerate()
                .map(|(i, v)| (lido.quadro(i).0 - v).abs())
                .fold(0.0f32, f32::max);
            let reamostrado = cache.carregar(&caminho)?;
            let rms = analise::medir(reamostrado.dados());
            println!(
                "  {bits:>2} bits {:<7} {canais} canal(is): erro máx {erro_max:.6}  → {} Hz, {} quadros, RMS {:.2} dBFS (esperado -9,03)",
                if float { "float" } else { "inteiro" },
                reamostrado.taxa(),
                reamostrado.quadros(),
                rms.rms_db()
            );
        }
    }
    println!(
        "  cache: {} buffers, {} KiB",
        cache.len(),
        cache.bytes() / 1024
    );
    Ok(())
}

fn semente_de(nome: &str) -> u64 {
    nome.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn midi(n: f32) -> f32 {
    440.0 * 2f32.powf((n - 69.0) / 12.0)
}

fn normalizar_mono(a: &mut [f32], alvo: f32) {
    let pico = a.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if pico > 0.0 {
        for s in a.iter_mut() {
            *s *= alvo / pico;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Faixa circular
// ---------------------------------------------------------------------------------------------

/// Faixa estéreo em laço: tudo que passa do fim volta ao começo (emenda perfeita).
struct Faixa {
    l: Vec<f32>,
    r: Vec<f32>,
    /// Segundos por batida.
    spb: f32,
    batidas_compasso: f32,
}

impl Faixa {
    fn nova(bpm: f32, compassos: u32, batidas: u32) -> Self {
        let spb = 60.0 / bpm;
        let n = (compassos as f32 * batidas as f32 * spb * TF).round() as usize;
        Self {
            l: vec![0.0; n],
            r: vec![0.0; n],
            spb,
            batidas_compasso: batidas as f32,
        }
    }

    /// Tempo (s) de um ponto em (compasso, batida), ambos a partir de 0.
    fn t(&self, compasso: f32, batida: f32) -> f32 {
        (compasso * self.batidas_compasso + batida) * self.spb
    }

    /// Duração (s) de `batidas` batidas.
    fn d(&self, batidas: f32) -> f32 {
        batidas * self.spb
    }

    fn por(&mut self, t_s: f32, som: &[f32], pan: f32, ganho: f32) {
        let (gl, gr) = pan_potencia_constante(pan);
        let n = self.l.len();
        let ini = (t_s * TF).round() as usize;
        for (i, s) in som.iter().enumerate() {
            let k = (ini + i) % n;
            self.l[k] += s * gl * ganho;
            self.r[k] += s * gr * ganho;
        }
    }

    fn normalizar(&mut self, alvo: f32) {
        let pico = self
            .l
            .iter()
            .chain(&self.r)
            .fold(0.0f32, |m, s| m.max(s.abs()));
        if pico > 0.0 {
            let g = alvo / pico;
            for s in self.l.iter_mut().chain(self.r.iter_mut()) {
                *s *= g;
            }
        }
    }

    /// (salto na emenda do laço, maior salto nos inícios dos outros compassos). A faixa é
    /// renderizada de forma circular, então a emenda é uma transição como outra qualquer: o
    /// salto nela é do mesmo tamanho do salto no início de qualquer compasso (onde caem as
    /// mesmas batidas), e não um estalo isolado.
    fn salto_emenda(&self, compassos: u32) -> (f32, f32) {
        let n = self.l.len();
        let salto = |i: usize| {
            let a = (i + n - 1) % n;
            (self.l[i] - self.l[a])
                .abs()
                .max((self.r[i] - self.r[a]).abs())
        };
        let outros = (1..compassos as usize)
            .map(|c| {
                let ini = c * n / compassos as usize;
                // Janela de ±2 amostras (arredondamento do início do compasso).
                (ini.saturating_sub(2)..(ini + 3).min(n))
                    .map(salto)
                    .fold(0.0f32, f32::max)
            })
            .fold(0.0f32, f32::max);
        (salto(0), outros)
    }

    /// Reverb de Schroeder aplicado de forma circular (duas voltas; usa a segunda).
    fn reverb(&mut self, mix: f32) {
        let n = self.l.len();
        let escala = TF / 44_100.0;
        let mut canais = [Reverb::novo(0, escala), Reverb::novo(23, escala)];
        let mut molhado = [vec![0.0f32; n], vec![0.0f32; n]];
        for volta in 0..2 {
            for (i, (a, b)) in self.l.iter().zip(&self.r).enumerate() {
                let x = (a + b) * 0.5 * 0.25;
                for (c, rv) in canais.iter_mut().enumerate() {
                    let y = rv.processar(x);
                    if volta == 1 {
                        molhado[c][i] = y;
                    }
                }
            }
        }
        let seco = 1.0 - 0.4 * mix;
        for (l, w) in self.l.iter_mut().zip(&molhado[0]) {
            *l = *l * seco + w * mix;
        }
        for (r, w) in self.r.iter_mut().zip(&molhado[1]) {
            *r = *r * seco + w * mix;
        }
    }
}

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    filt: f32,
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

struct Reverb {
    combs: Vec<Comb>,
    aps: Vec<Allpass>,
}

impl Reverb {
    fn novo(espalhamento: usize, escala: f32) -> Self {
        let combs = [1557, 1617, 1491, 1422, 1277, 1356]
            .iter()
            .map(|&d| Comb {
                buf: vec![0.0; ((d + espalhamento) as f32 * escala) as usize],
                idx: 0,
                filt: 0.0,
            })
            .collect();
        let aps = [556, 441, 225]
            .iter()
            .map(|&d| Allpass {
                buf: vec![0.0; ((d + espalhamento) as f32 * escala) as usize],
                idx: 0,
            })
            .collect();
        Self { combs, aps }
    }

    fn processar(&mut self, x: f32) -> f32 {
        let mut s = 0.0;
        for c in &mut self.combs {
            let y = c.buf[c.idx];
            c.filt = y * 0.7 + c.filt * 0.3;
            c.buf[c.idx] = x + c.filt * 0.82;
            c.idx = (c.idx + 1) % c.buf.len();
            s += y;
        }
        for a in &mut self.aps {
            let b = a.buf[a.idx];
            let y = -s + b;
            a.buf[a.idx] = s + b * 0.5;
            a.idx = (a.idx + 1) % a.buf.len();
            s = y;
        }
        s
    }
}

// ---------------------------------------------------------------------------------------------
// Instrumentos
// ---------------------------------------------------------------------------------------------

fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let x = t / dt;
        x + x - x * x - 1.0
    } else if t > 1.0 - dt {
        let x = (t - 1.0) / dt;
        x * x + x + x + 1.0
    } else {
        0.0
    }
}

/// Dente de serra com correção polyBLEP (sem aliasing grosseiro).
fn serra(fase: f32, dt: f32) -> f32 {
    2.0 * fase - 1.0 - poly_blep(fase, dt)
}

fn adsr(i: usize, n: usize, a: f32, d: f32, s: f32, r: f32) -> f32 {
    let t = i as f32 / TF;
    let dur = n as f32 / TF;
    let mut e = if t < a {
        t / a
    } else if t < a + d {
        1.0 - (1.0 - s) * (t - a) / d
    } else {
        s
    };
    let ini_rel = (dur - r).max(0.0);
    if t > ini_rel {
        e *= ((dur - t) / r.max(1e-4)).clamp(0.0, 1.0);
    }
    e
}

fn amostras(dur: f32) -> usize {
    (dur * TF) as usize
}

/// Corda dedilhada (Karplus-Strong).
fn pluck(freq: f32, dur: f32, brilho: f32, semente: u64) -> Vec<f32> {
    let mut rd = Ruido::new(semente);
    let periodo = ((TF / freq).round() as usize).max(2);
    let mut lp = Svf::novo(400.0 + 9000.0 * brilho, 0.7, TF);
    let mut buf: Vec<f32> = (0..periodo)
        .map(|_| lp.passa_baixa(rd.branco()) * 2.0)
        .collect();
    let n = amostras(dur);
    let fator = 0.01f32.powf(1.0 / (dur * freq).max(1.0)).max(0.95);
    let mut out = Vec::with_capacity(n);
    let mut idx = 0;
    for i in 0..n {
        let a = buf[idx];
        let b = buf[(idx + 1) % periodo];
        buf[idx] = 0.5 * (a + b) * fator;
        idx = (idx + 1) % periodo;
        out.push(a * adsr(i, n, 0.002, 0.0, 1.0, 0.02));
    }
    out
}

/// Pad de serras desafinadas com filtro passa-baixa lento.
fn pad(freqs: &[f32], dur: f32, corte: f32, semente: u64) -> Vec<f32> {
    let n = amostras(dur);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(corte, 0.8, TF);
    let desafinos = [-0.006f32, 0.0, 0.0065];
    let mut fases: Vec<f32> = (0..freqs.len() * 3).map(|_| rd.uniforme()).collect();
    let norm = 1.0 / (freqs.len() * 3) as f32;
    let mut out = vec![0.0; n];
    for (i, o) in out.iter_mut().enumerate() {
        let mut v = 0.0;
        for (k, &fr) in freqs.iter().enumerate() {
            for (j, d) in desafinos.iter().enumerate() {
                let dt = fr * (1.0 + d) / TF;
                let fa = &mut fases[k * 3 + j];
                v += serra(*fa, dt);
                *fa += dt;
                if *fa >= 1.0 {
                    *fa -= 1.0;
                }
            }
        }
        if i.is_multiple_of(32) {
            let lfo = 1.0 + 0.25 * (TAU * 0.2 * i as f32 / TF).sin();
            f.ajustar(corte * lfo, 0.8, TF);
        }
        *o = f.passa_baixa(v * norm) * adsr(i, n, 0.4, 0.3, 0.85, 0.6);
    }
    out
}

/// Baixo: serra + senoide com envelope de filtro.
fn baixo(freq: f32, dur: f32, corte: f32) -> Vec<f32> {
    let n = amostras(dur);
    let mut f = Svf::novo(corte, 1.2, TF);
    let mut fase = 0.0f32;
    let dt = freq / TF;
    let mut out = vec![0.0; n];
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f32 / TF;
        if i.is_multiple_of(16) {
            f.ajustar(corte * (1.0 + 3.0 * (-t / 0.05).exp()), 1.2, TF);
        }
        let v = serra(fase, dt) * 0.6 + (fase * TAU).sin() * 0.6;
        fase += dt;
        if fase >= 1.0 {
            fase -= 1.0;
        }
        *o = f.passa_baixa(v) * adsr(i, n, 0.005, 0.1, 0.7, 0.03);
    }
    out
}

/// Metais (fanfarra): serras com filtro que abre no ataque e vibrato.
fn metais(freq: f32, dur: f32, semente: u64) -> Vec<f32> {
    let n = amostras(dur);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(500.0, 0.9, TF);
    let desafinos = [-0.004f32, 0.0, 0.0045];
    let mut fases: Vec<f32> = (0..3).map(|_| rd.uniforme()).collect();
    let mut out = vec![0.0; n];
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f32 / TF;
        let vib = 1.0 + 0.004 * ((t - 0.2).max(0.0) * 5.5 * TAU).sin() * (t > 0.2) as u8 as f32;
        let mut v = 0.0;
        for (k, d) in desafinos.iter().enumerate() {
            let dt = freq * (1.0 + d) * vib / TF;
            v += serra(fases[k], dt);
            fases[k] += dt;
            if fases[k] >= 1.0 {
                fases[k] -= 1.0;
            }
        }
        if i.is_multiple_of(16) {
            let abre = (t / 0.06).min(1.0) * (0.75 + 0.25 * (-t / 0.2).exp());
            f.ajustar(300.0 + (2200.0 + 2.0 * freq) * abre, 0.9, TF);
        }
        *o = f.passa_baixa(v / 3.0) * adsr(i, n, 0.03, 0.15, 0.8, 0.08);
    }
    out
}

/// Sino por FM.
fn sino(freq: f32, dur: f32) -> Vec<f32> {
    let n = amostras(dur);
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            let indice = 3.5 * (-t / 0.3).exp() + 0.3;
            let m = (TAU * freq * 3.5 * t).sin();
            (TAU * freq * t + indice * m).sin()
                * (-t / (dur * 0.35)).exp()
                * (t / 0.002).min(1.0)
                * adsr(i, n, 0.0001, 0.0, 1.0, 0.02)
        })
        .collect()
}

/// Cordas em tremolo.
fn cordas(freqs: &[f32], dur: f32, tremolo_hz: f32, semente: u64) -> Vec<f32> {
    let n = amostras(dur);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(2200.0, 0.7, TF);
    let mut fases: Vec<f32> = (0..freqs.len() * 2).map(|_| rd.uniforme()).collect();
    let norm = 1.0 / (freqs.len() * 2) as f32;
    let mut out = vec![0.0; n];
    for (i, o) in out.iter_mut().enumerate() {
        let t = i as f32 / TF;
        let mut v = 0.0;
        for (k, &fr) in freqs.iter().enumerate() {
            for j in 0..2 {
                let dt = fr * (1.0 + 0.004 * (j as f32 - 0.5)) / TF;
                let fa = &mut fases[k * 2 + j];
                v += serra(*fa, dt);
                *fa += dt;
                if *fa >= 1.0 {
                    *fa -= 1.0;
                }
            }
        }
        let trem = 0.65 + 0.35 * (TAU * tremolo_hz * t).sin();
        *o = f.passa_baixa(v * norm) * trem * adsr(i, n, 0.08, 0.1, 0.9, 0.15);
    }
    out
}

fn bumbo(semente: u64) -> Vec<f32> {
    let n = amostras(0.4);
    let mut rd = Ruido::new(semente);
    let mut fase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            let f = 48.0 + 110.0 * (-t / 0.035).exp();
            fase += f / TF;
            (fase * TAU).sin() * (-t / 0.16).exp() + rd.branco() * (-t / 0.002).exp() * 0.3
        })
        .collect()
}

fn caixa(semente: u64) -> Vec<f32> {
    let n = amostras(0.25);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(1800.0, 0.6, TF);
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            f.passa_banda(rd.branco()) * (-t / 0.07).exp() * 1.4
                + (TAU * 190.0 * t).sin() * (-t / 0.05).exp() * 0.5
        })
        .collect()
}

fn chimbal(semente: u64, aberto: bool) -> Vec<f32> {
    let (dur, tau) = if aberto { (0.35, 0.12) } else { (0.08, 0.022) };
    let n = amostras(dur);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(7000.0, 0.7, TF);
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            f.passa_alta(rd.branco()) * (-t / tau).exp() * 0.5
        })
        .collect()
}

fn tom(freq: f32, semente: u64) -> Vec<f32> {
    let n = amostras(0.5);
    let mut rd = Ruido::new(semente);
    let mut fase = 0.0f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            fase += freq * (1.0 + 0.5 * (-t / 0.04).exp()) / TF;
            (fase * TAU).sin() * (-t / 0.22).exp() + rd.branco() * (-t / 0.01).exp() * 0.2
        })
        .collect()
}

fn shaker(semente: u64) -> Vec<f32> {
    let n = amostras(0.12);
    let mut rd = Ruido::new(semente);
    let mut f = Svf::novo(6500.0, 1.0, TF);
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            f.passa_banda(rd.branco()) * (t / 0.015).min(1.0) * (-t / 0.04).exp()
        })
        .collect()
}

fn timpano(freq: f32, semente: u64) -> Vec<f32> {
    let n = amostras(1.2);
    let mut rd = Ruido::new(semente);
    (0..n)
        .map(|i| {
            let t = i as f32 / TF;
            let f = freq * (1.0 - 0.02 * (1.0 - (-t / 0.3).exp()));
            let v = (TAU * f * t).sin()
                + 0.5 * (TAU * 1.5 * f * t).sin()
                + 0.25 * (TAU * 1.99 * f * t).sin();
            v * (-t / 0.5).exp() * (t / 0.003).min(1.0) + rd.branco() * (-t / 0.01).exp() * 0.2
        })
        .collect()
}

/// Acorde a partir da fundamental (MIDI) e intervalos.
fn acorde(raiz: f32, intervalos: &[f32]) -> Vec<f32> {
    intervalos.iter().map(|i| midi(raiz + i)).collect()
}

const MAIOR: [f32; 3] = [0.0, 4.0, 7.0];
const MENOR: [f32; 3] = [0.0, 3.0, 7.0];

// ---------------------------------------------------------------------------------------------
// Composições
// ---------------------------------------------------------------------------------------------

/// Exploração: Ré maior, 90 bpm — pad, arpejo dedilhado, baixo, shaker, sinos.
fn exploracao() -> Faixa {
    let mut f = Faixa::nova(90.0, 4, 4);
    let progressao = [(50.0, MAIOR), (47.0, MENOR), (43.0, MAIOR), (45.0, MAIOR)]; // D Bm G A
    let mut s = 1u64;
    for (c, (raiz, tipo)) in progressao.iter().enumerate() {
        let c = c as f32;
        let notas = acorde(raiz + 12.0, tipo);
        let p = pad(&notas, f.d(4.2), 1300.0, s);
        f.por(f.t(c, 0.0), &p, 0.0, 0.22);
        let tons = [
            raiz + 12.0,
            raiz + 12.0 + tipo[1],
            raiz + 12.0 + tipo[2],
            raiz + 24.0,
        ];
        let padrao = [0usize, 1, 2, 3, 2, 1, 2, 3];
        for (k, &idx) in padrao.iter().enumerate() {
            s += 1;
            let nota = pluck(midi(tons[idx]), f.d(1.5), 0.45, s);
            let pan = if k.is_multiple_of(2) { -0.35 } else { 0.35 };
            f.por(f.t(c, k as f32 * 0.5), &nota, pan, 0.28);
        }
        for b in [0.0, 2.0] {
            let bx = baixo(midi(raiz - 12.0), f.d(1.9), 220.0);
            f.por(f.t(c, b), &bx, 0.0, 0.32);
        }
        for k in 0..8 {
            s += 1;
            f.por(f.t(c, k as f32 * 0.5 + 0.25), &shaker(s), 0.5, 0.06);
        }
    }
    for (c, b, nota) in [
        (0.0, 2.0, 78.0),
        (1.0, 2.5, 74.0),
        (2.0, 2.0, 71.0),
        (3.0, 1.0, 73.0),
    ] {
        f.por(f.t(c, b), &sino(midi(nota), 1.6), -0.2, 0.09);
    }
    f.reverb(0.3);
    f
}

/// Perigo: Lá menor, 100 bpm — drone, ostinato de baixo, cordas em tremolo, batimento.
fn perigo() -> Faixa {
    let mut f = Faixa::nova(100.0, 4, 4);
    let total = f.l.len() as f32 / TF;
    let drone = baixo(midi(33.0), total, 160.0);
    f.por(0.0, &drone, 0.0, 0.18);
    let progressao = [(45.0, MENOR), (41.0, MAIOR), (38.0, MENOR), (40.0, MAIOR)]; // Am F Dm E
    let mut s = 100u64;
    for (c, (raiz, tipo)) in progressao.iter().enumerate() {
        let c = c as f32;
        for k in 0..8usize {
            let acento = if k.is_multiple_of(3) { 0.34 } else { 0.22 };
            let bx = baixo(midi(raiz - 12.0), f.d(0.45), 300.0);
            f.por(f.t(c, k as f32 * 0.5), &bx, 0.0, acento);
        }
        let cd = cordas(&acorde(raiz + 24.0, tipo), f.d(4.1), 6.0, s);
        f.por(f.t(c, 0.0), &cd, 0.25, 0.14);
        s += 1;
        let b1 = bumbo(s);
        f.por(f.t(c, 0.0), &b1, 0.0, 0.5);
        f.por(f.t(c, 0.3), &b1, 0.0, 0.35);
        if c as usize % 2 == 1 {
            s += 1;
            let dis = pluck(midi(82.0), f.d(2.0), 0.7, s);
            f.por(f.t(c, 3.0), &dis, -0.5, 0.14);
        }
    }
    f.reverb(0.35);
    f
}

/// Combate: Mi menor, 140 bpm, 8 compassos — bateria, baixo em colcheias, metais, cordas.
fn combate() -> Faixa {
    let mut f = Faixa::nova(140.0, 8, 4);
    let progressao = [
        (40.0, MENOR),
        (36.0, MAIOR),
        (38.0, MAIOR),
        (35.0, MAIOR),
        (40.0, MENOR),
        (36.0, MAIOR),
        (38.0, MAIOR),
        (35.0, MAIOR),
    ]; // Em C D B
    let mut s = 200u64;
    for (c, (raiz, tipo)) in progressao.iter().enumerate() {
        let c = c as f32;
        for b in [0.0, 1.5, 2.0] {
            s += 1;
            f.por(f.t(c, b), &bumbo(s), 0.0, 0.55);
        }
        for b in [1.0, 3.0] {
            s += 1;
            f.por(f.t(c, b), &caixa(s), 0.1, 0.4);
        }
        for k in 0..8 {
            s += 1;
            let aberto = k == 7;
            f.por(f.t(c, k as f32 * 0.5), &chimbal(s, aberto), -0.3, 0.22);
        }
        for k in 0..8 {
            let oitava = if k % 2 == 1 { 12.0 } else { 0.0 };
            let bx = baixo(midi(raiz - 12.0 + oitava), f.d(0.45), 400.0);
            f.por(f.t(c, k as f32 * 0.5), &bx, 0.0, 0.3);
        }
        for (b, dur) in [(0.0, 0.4), (1.5, 0.3)] {
            for n in acorde(raiz + 12.0, tipo) {
                s += 1;
                let m = metais(n, f.d(dur), s);
                f.por(f.t(c, b), &m, 0.2, 0.13);
            }
        }
        let cd = cordas(&acorde(raiz + 24.0, tipo), f.d(4.0), 9.0, s);
        f.por(f.t(c, 0.0), &cd, -0.25, 0.08);
    }
    f.reverb(0.18);
    f
}

/// Camada de tambores para o combate (mesmo andamento e tamanho).
fn tambores() -> Faixa {
    let mut f = Faixa::nova(140.0, 8, 4);
    let mut s = 300u64;
    for c in 0..8 {
        let cf = c as f32;
        for (b, freq, pan) in [
            (0.0, 90.0, -0.2),
            (1.5, 130.0, 0.1),
            (2.75, 180.0, 0.3),
            (3.5, 130.0, 0.1),
        ] {
            s += 1;
            f.por(f.t(cf, b), &tom(freq, s), pan, 0.45);
        }
        if c % 4 == 3 {
            for k in 0..8 {
                s += 1;
                let freq = 200.0 - k as f32 * 14.0;
                f.por(
                    f.t(cf, 2.0 + k as f32 * 0.25),
                    &tom(freq, s),
                    -0.4 + 0.1 * k as f32,
                    0.35,
                );
            }
        }
    }
    f.reverb(0.2);
    f
}

/// Vitória: Dó maior, 112 bpm — fanfarra de metais, tímpanos, sinos e pad.
fn vitoria() -> Faixa {
    let mut f = Faixa::nova(112.0, 4, 4);
    let progressao = [(48.0, MAIOR), (53.0, MAIOR), (55.0, MAIOR), (48.0, MAIOR)]; // C F G C
    let mut s = 400u64;
    for (c, (raiz, tipo)) in progressao.iter().enumerate() {
        let cf = c as f32;
        let p = pad(&acorde(raiz + 12.0, tipo), f.d(4.2), 1600.0, s);
        f.por(f.t(cf, 0.0), &p, 0.0, 0.14);
        s += 1;
        f.por(f.t(cf, 0.0), &timpano(midi(raiz - 12.0), s), 0.0, 0.4);
        s += 1;
        f.por(f.t(cf, 2.0), &timpano(midi(raiz - 17.0), s), 0.0, 0.3);
        for (k, n) in acorde(raiz + 24.0, tipo).iter().enumerate() {
            f.por(f.t(cf, k as f32 + 1.0), &sino(*n, 1.2), 0.4, 0.07);
        }
    }
    let melodia: [(f32, f32, f32, f32); 15] = [
        (0.0, 0.0, 67.0, 0.5),
        (0.0, 0.5, 72.0, 0.5),
        (0.0, 1.0, 76.0, 1.0),
        (0.0, 2.0, 79.0, 1.5),
        (0.0, 3.5, 76.0, 0.5),
        (1.0, 0.0, 77.0, 1.0),
        (1.0, 1.0, 81.0, 1.0),
        (1.0, 2.0, 84.0, 2.0),
        (2.0, 0.0, 79.0, 0.5),
        (2.0, 0.5, 77.0, 0.5),
        (2.0, 1.0, 76.0, 0.5),
        (2.0, 1.5, 74.0, 0.5),
        (2.0, 2.0, 71.0, 1.0),
        (2.0, 3.0, 74.0, 1.0),
        (3.0, 0.0, 72.0, 3.0),
    ];
    for (c, b, nota, dur) in melodia {
        s += 1;
        let m = metais(midi(nota), f.d(dur * 0.95), s);
        f.por(f.t(c, b), &m, -0.15, 0.3);
    }
    f.reverb(0.3);
    f
}

/// Derrota: Dó menor, 72 bpm, 3 compassos — pad escuro e notas graves descendo.
fn derrota() -> Faixa {
    let mut f = Faixa::nova(72.0, 3, 4);
    let progressao = [(48.0, MENOR), (44.0, MAIOR), (43.0, MAIOR)]; // Cm Ab G
    let mut s = 500u64;
    for (c, (raiz, tipo)) in progressao.iter().enumerate() {
        let cf = c as f32;
        let p = pad(&acorde(*raiz, tipo), f.d(4.3), 800.0, s);
        f.por(f.t(cf, 0.0), &p, 0.0, 0.3);
        s += 1;
        let grave = pluck(midi(raiz - 12.0), f.d(4.0), 0.2, s);
        f.por(f.t(cf, 0.0), &grave, 0.0, 0.35);
    }
    for (c, b, nota) in [
        (0.0, 0.0, 67.0),
        (0.0, 2.0, 63.0),
        (1.0, 0.0, 60.0),
        (1.0, 2.0, 56.0),
        (2.0, 0.0, 59.0),
        (2.0, 2.0, 55.0),
    ] {
        s += 1;
        let n = pluck(midi(nota), f.d(2.5), 0.3, s);
        f.por(f.t(c, b), &n, 0.2, 0.3);
    }
    f.reverb(0.4);
    f
}

// ---------------------------------------------------------------------------------------------
// Falas por síntese de formantes
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
enum Som {
    Vogal([f32; 3]),
    Nasal([f32; 3]),
    Liquida([f32; 3]),
    Tap,
    Fricativa {
        centro: f32,
        q: f32,
        sonora: bool,
        nivel: f32,
    },
    Plosiva {
        estouro: f32,
        sonora: bool,
    },
    Pausa,
}

fn fonema(s: &str) -> Option<Som> {
    use Som::*;
    Some(match s {
        "a" => Vogal([750.0, 1300.0, 2500.0]),
        "e" => Vogal([420.0, 2000.0, 2650.0]),
        "E" => Vogal([600.0, 1800.0, 2550.0]),
        "i" => Vogal([290.0, 2250.0, 2950.0]),
        "o" => Vogal([440.0, 880.0, 2500.0]),
        "O" => Vogal([600.0, 1000.0, 2500.0]),
        "u" => Vogal([320.0, 800.0, 2400.0]),
        "a~" => Vogal([650.0, 1250.0, 2500.0]),
        "e~" => Vogal([400.0, 1900.0, 2600.0]),
        "i~" => Vogal([280.0, 2200.0, 2900.0]),
        "o~" => Vogal([420.0, 850.0, 2500.0]),
        "u~" => Vogal([310.0, 780.0, 2400.0]),
        "m" => Nasal([250.0, 1100.0, 2300.0]),
        "n" => Nasal([250.0, 1600.0, 2600.0]),
        "l" => Liquida([360.0, 1100.0, 2600.0]),
        "r" => Tap,
        "s" => Fricativa {
            centro: 6000.0,
            q: 2.0,
            sonora: false,
            nivel: 0.35,
        },
        "z" => Fricativa {
            centro: 6000.0,
            q: 2.0,
            sonora: true,
            nivel: 0.25,
        },
        "f" => Fricativa {
            centro: 4500.0,
            q: 0.8,
            sonora: false,
            nivel: 0.15,
        },
        "v" => Fricativa {
            centro: 4000.0,
            q: 0.8,
            sonora: true,
            nivel: 0.12,
        },
        "S" => Fricativa {
            centro: 3000.0,
            q: 1.5,
            sonora: false,
            nivel: 0.35,
        },
        "Z" => Fricativa {
            centro: 2800.0,
            q: 1.5,
            sonora: true,
            nivel: 0.25,
        },
        "h" => Fricativa {
            centro: 1500.0,
            q: 0.7,
            sonora: false,
            nivel: 0.12,
        },
        "p" => Plosiva {
            estouro: 900.0,
            sonora: false,
        },
        "t" => Plosiva {
            estouro: 4000.0,
            sonora: false,
        },
        "k" => Plosiva {
            estouro: 2200.0,
            sonora: false,
        },
        "b" => Plosiva {
            estouro: 900.0,
            sonora: true,
        },
        "d" => Plosiva {
            estouro: 3500.0,
            sonora: true,
        },
        "g" => Plosiva {
            estouro: 2000.0,
            sonora: true,
        },
        "_" => Pausa,
        _ => return None,
    })
}

struct Segmento {
    som: Som,
    n: usize,
    tonico: bool,
}

/// Ressonador de Klatt (ganho 1 em 0 Hz, pico na frequência do formante).
#[derive(Default, Clone, Copy)]
struct Klatt {
    a: f32,
    b: f32,
    c: f32,
    y1: f32,
    y2: f32,
}

impl Klatt {
    fn ajustar(&mut self, f: f32, banda: f32, taxa: f32) {
        let t = 1.0 / taxa;
        self.c = -(-2.0 * PI * banda * t).exp();
        self.b = 2.0 * (-PI * banda * t).exp() * (2.0 * PI * f.min(taxa * 0.45) * t).cos();
        self.a = 1.0 - self.b - self.c;
    }

    fn processar(&mut self, x: f32) -> f32 {
        let y = self.a * x + self.b * self.y1 + self.c * self.y2;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }
}

/// Fluxo glotal de Rosenberg (abertura 40%, fechamento 16% do período).
fn rosenberg(fase: f32) -> f32 {
    const TP: f32 = 0.4;
    const TN: f32 = 0.16;
    if fase < TP {
        0.5 * (1.0 - (PI * fase / TP).cos())
    } else if fase < TP + TN {
        (PI * (fase - TP) / (2.0 * TN)).cos()
    } else {
        0.0
    }
}

/// Sintetiza uma frase. Tokens separados por espaço; `'` marca a sílaba tônica, `:` alonga.
fn falar(texto: &str, f0: f32, escala: f32, exclamacao: bool, taxa: f32, semente: u64) -> Vec<f32> {
    let ms = |m: f32| (m * 1e-3 * taxa) as usize;
    let mut segs = Vec::new();
    for tok in texto.split_whitespace() {
        let tonico = tok.starts_with('\'');
        let longo = tok.ends_with(':');
        let nome = tok.trim_start_matches('\'').trim_end_matches(':');
        let Some(som) = fonema(nome) else {
            continue;
        };
        let base = match som {
            Som::Vogal(_) => 95.0,
            Som::Nasal(_) => 70.0,
            Som::Liquida(_) => 60.0,
            Som::Tap => 30.0,
            Som::Fricativa { .. } => 90.0,
            Som::Plosiva { .. } => 75.0,
            Som::Pausa => 170.0,
        };
        let mut d = base;
        if tonico {
            d *= 1.7;
        }
        if longo {
            d *= 1.5;
        }
        segs.push(Segmento {
            som,
            n: ms(d),
            tonico,
        });
    }
    let total: usize = segs.iter().map(|s| s.n).sum::<usize>() + ms(60.0);
    let mut out = Vec::with_capacity(total);
    let mut rd = Ruido::new(semente);
    let mut formantes = [Klatt::default(); 4];
    let mut f_atual = [500.0f32, 1500.0, 2500.0];
    let mut f_alvo = f_atual;
    let mut amp_voz = 0.0f32;
    let mut amp_ruido = 0.0f32;
    let mut filtro_ruido = Svf::novo(3000.0, 1.0, taxa);
    let mut nasal_lp = 0.0f32;
    let mut fase = 0.0f32;
    let mut g_ant = 0.0f32;
    let mut jitter = 0.0f32;
    let mut tonico_env = 0.0f32;
    let c_form = 1.0 - (-1.0 / (0.018 * taxa)).exp();
    let c_voz = 1.0 - (-1.0 / (0.006 * taxa)).exp();
    let c_ruido = 1.0 - (-1.0 / (0.003 * taxa)).exp();
    let c_ton = 1.0 - (-1.0 / (0.05 * taxa)).exp();
    let bandas = [
        80.0 * escala.sqrt(),
        100.0 * escala.sqrt(),
        140.0 * escala.sqrt(),
        250.0,
    ];
    let mut i_global = 0usize;
    let mut seg_iter = segs.iter().peekable();
    while let Some(seg) = seg_iter.next() {
        let prox_vogal = seg_iter.peek().and_then(|p| match p.som {
            Som::Vogal(f) => Some(f),
            _ => None,
        });
        for k in 0..seg.n {
            let local = k as f32 / seg.n as f32;
            let (alvo_voz, alvo_ruido, centro_ruido, q_ruido, nasal) = match seg.som {
                Som::Vogal(f) => {
                    f_alvo = f;
                    (1.0, 0.0, 3000.0, 1.0, false)
                }
                Som::Nasal(f) => {
                    f_alvo = f;
                    (0.55, 0.0, 3000.0, 1.0, true)
                }
                Som::Liquida(f) => {
                    f_alvo = f;
                    (0.7, 0.0, 3000.0, 1.0, false)
                }
                Som::Tap => {
                    if let Some(f) = prox_vogal {
                        f_alvo = f;
                    }
                    (0.25, 0.0, 3000.0, 1.0, false)
                }
                Som::Fricativa {
                    centro,
                    q,
                    sonora,
                    nivel,
                } => (if sonora { 0.35 } else { 0.0 }, nivel, centro, q, false),
                Som::Plosiva { estouro, sonora } => {
                    if let Some(f) = prox_vogal {
                        f_alvo = f;
                    }
                    if local < 0.72 {
                        (if sonora { 0.15 } else { 0.0 }, 0.0, estouro, 1.0, false)
                    } else {
                        (0.0, 0.55, estouro, 1.2, false)
                    }
                }
                Som::Pausa => (0.0, 0.0, 3000.0, 1.0, false),
            };
            for (a, b) in f_atual.iter_mut().zip(f_alvo) {
                *a += (b * escala - *a) * c_form;
            }
            amp_voz += (alvo_voz - amp_voz) * c_voz;
            amp_ruido += (alvo_ruido - amp_ruido) * c_ruido;
            tonico_env += ((if seg.tonico { 1.0 } else { 0.0 }) - tonico_env) * c_ton;
            if i_global.is_multiple_of(16) {
                for (j, kl) in formantes.iter_mut().take(3).enumerate() {
                    kl.ajustar(f_atual[j], bandas[j], taxa);
                }
                formantes[3].ajustar(3500.0 * escala, bandas[3], taxa);
                filtro_ruido.ajustar(centro_ruido, q_ruido, taxa);
                jitter += (rd.branco() * 0.01 - jitter) * 0.2;
            }
            // Entonação: declinação, acento nas tônicas, exclamação mais aguda no começo.
            let progresso = i_global as f32 / total as f32;
            let mut contorno = 1.12 - 0.25 * progresso + 0.14 * tonico_env;
            if exclamacao {
                contorno += 0.18 * (1.0 - progresso);
            }
            let f0_atual = f0 * contorno * (1.0 + jitter);
            fase += f0_atual / taxa;
            if fase >= 1.0 {
                fase -= 1.0;
            }
            let g = rosenberg(fase);
            let dg = (g - g_ant) * (taxa / f0_atual) * 0.15;
            g_ant = g;
            let aspiracao = rd.branco() * 0.04;
            let mut v = (dg + aspiracao) * amp_voz;
            for kl in formantes.iter_mut() {
                v = kl.processar(v);
            }
            if nasal {
                nasal_lp += (v - nasal_lp) * 0.15;
                v = nasal_lp;
            } else {
                nasal_lp = v;
            }
            let r = filtro_ruido.passa_banda(rd.branco()) * amp_ruido;
            out.push(v * 0.6 + r);
            i_global += 1;
        }
    }
    out.extend(std::iter::repeat_n(0.0, ms(60.0)));
    // Fade nas bordas.
    let borda = ms(8.0).min(out.len() / 2);
    for i in 0..borda {
        let g = i as f32 / borda as f32;
        out[i] *= g;
        let n = out.len();
        out[n - 1 - i] *= g;
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Interface
// ---------------------------------------------------------------------------------------------

fn ui_clique(taxa: f32) -> Vec<f32> {
    let n = (0.035 * taxa) as usize;
    let mut rd = Ruido::new(7);
    (0..n)
        .map(|i| {
            let t = i as f32 / taxa;
            (TAU * 2200.0 * t).sin() * (-t / 0.006).exp() + rd.branco() * (-t / 0.0008).exp() * 0.4
        })
        .collect()
}

fn ui_confirmar(taxa: f32) -> Vec<f32> {
    let n = (0.28 * taxa) as usize;
    let nota = |t: f32, f: f32| {
        if t < 0.0 {
            return 0.0;
        }
        let m = (TAU * f * 2.0 * t).sin() * 1.5 * (-t / 0.05).exp();
        (TAU * f * t + m).sin() * (-t / 0.09).exp() * (t / 0.002).min(1.0)
    };
    (0..n)
        .map(|i| {
            let t = i as f32 / taxa;
            let fim = ((0.28 - t) / 0.01).clamp(0.0, 1.0);
            (nota(t, midi(88.0)) + nota(t - 0.08, midi(95.0))) * 0.5 * fim
        })
        .collect()
}
