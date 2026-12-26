//! Falas sintéticas por síntese de formantes (a mesma técnica de
//! `crates/audio/examples/gerar_amostras.rs`): nenhuma voz gravada, tudo gerado por código e de
//! forma determinística pela semente.
//!
//! O texto é uma sequência de fonemas separados por espaço (notação própria, aproximada do
//! português do Brasil): vogais `a e E i o O u` e nasais `a~ e~ i~ o~ u~`; consoantes
//! `m n l r s z f v S Z h p t k b d g` (`S` = "ch", `Z` = "j", `h` = "r" forte); `_` é pausa.
//! `'` antes do fonema marca a sílaba tônica e `:` depois alonga.

use audio::dsp::{Ruido, Svf};
use std::f32::consts::PI;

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
pub fn falar(
    texto: &str,
    f0: f32,
    escala: f32,
    exclamacao: bool,
    taxa: f32,
    semente: u64,
) -> Vec<f32> {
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

/// Fonemas desconhecidos de um texto (para avisar erros de digitação na transcrição).
pub fn fonemas_desconhecidos(texto: &str) -> Vec<String> {
    texto
        .split_whitespace()
        .map(|t| t.trim_start_matches('\'').trim_end_matches(':'))
        .filter(|t| fonema(t).is_none())
        .map(str::to_string)
        .collect()
}

/// Semente estável a partir de um nome (FNV-1a).
pub fn semente_de(nome: &str) -> u64 {
    nome.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100_0000_01b3)
    })
}

/// Normaliza o pico para `alvo` (0..1).
pub fn normalizar(a: &mut [f32], alvo: f32) {
    let pico = a.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if pico > 0.0 {
        for s in a.iter_mut() {
            *s *= alvo / pico;
        }
    }
}
