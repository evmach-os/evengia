//! Rosto: pesos de blendshapes por nome aplicados direto (sem física), expressões prontas com
//! transição suave, piscadas e sincronia labial a partir do texto em português.
//!
//! Os nomes dos blendshapes seguem o padrão ARKit (`jawOpen`, `mouthSmileLeft`,
//! `browInnerUp`...), que o MPFB e a maioria dos rigs faciais exportam.

use crate::geom::smoothstep;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::collections::BTreeMap;

/// Expressão facial pronta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Expression {
    /// Neutro.
    #[default]
    Neutral,
    /// Feliz.
    Happy,
    /// Triste.
    Sad,
    /// Raiva.
    Angry,
    /// Surpresa.
    Surprised,
    /// Medo.
    Afraid,
    /// Dor.
    Pain,
}

impl Expression {
    /// Todas as expressões.
    pub const ALL: [Expression; 7] = [
        Expression::Neutral,
        Expression::Happy,
        Expression::Sad,
        Expression::Angry,
        Expression::Surprised,
        Expression::Afraid,
        Expression::Pain,
    ];

    /// Nome em português.
    pub fn name(self) -> &'static str {
        match self {
            Expression::Neutral => "neutro",
            Expression::Happy => "feliz",
            Expression::Sad => "triste",
            Expression::Angry => "raiva",
            Expression::Surprised => "surpresa",
            Expression::Afraid => "medo",
            Expression::Pain => "dor",
        }
    }

    /// Expressão pelo nome em português (ou inglês).
    pub fn from_name(name: &str) -> Option<Self> {
        let n = name.trim().to_lowercase();
        Some(match n.as_str() {
            "neutro" | "neutral" => Expression::Neutral,
            "feliz" | "alegre" | "happy" => Expression::Happy,
            "triste" | "sad" => Expression::Sad,
            "raiva" | "bravo" | "angry" => Expression::Angry,
            "surpresa" | "surpreso" | "surprised" => Expression::Surprised,
            "medo" | "assustado" | "afraid" | "fear" => Expression::Afraid,
            "dor" | "pain" => Expression::Pain,
            _ => return None,
        })
    }

    /// Pesos de blendshape da expressão com intensidade 1.
    pub fn weights(self) -> &'static [(&'static str, f32)] {
        match self {
            Expression::Neutral => &[],
            Expression::Happy => &[
                ("mouthSmileLeft", 0.8),
                ("mouthSmileRight", 0.8),
                ("cheekSquintLeft", 0.45),
                ("cheekSquintRight", 0.45),
                ("eyeSquintLeft", 0.2),
                ("eyeSquintRight", 0.2),
                ("browOuterUpLeft", 0.1),
                ("browOuterUpRight", 0.1),
            ],
            Expression::Sad => &[
                ("mouthFrownLeft", 0.6),
                ("mouthFrownRight", 0.6),
                ("browInnerUp", 0.75),
                ("mouthPucker", 0.15),
                ("eyeLookDownLeft", 0.25),
                ("eyeLookDownRight", 0.25),
                ("mouthShrugLower", 0.3),
            ],
            Expression::Angry => &[
                ("browDownLeft", 0.9),
                ("browDownRight", 0.9),
                ("noseSneerLeft", 0.5),
                ("noseSneerRight", 0.5),
                ("mouthPressLeft", 0.4),
                ("mouthPressRight", 0.4),
                ("eyeSquintLeft", 0.35),
                ("eyeSquintRight", 0.35),
                ("jawForward", 0.2),
            ],
            Expression::Surprised => &[
                ("browInnerUp", 0.8),
                ("browOuterUpLeft", 0.85),
                ("browOuterUpRight", 0.85),
                ("eyeWideLeft", 0.8),
                ("eyeWideRight", 0.8),
                ("jawOpen", 0.4),
                ("mouthFunnel", 0.2),
            ],
            Expression::Afraid => &[
                ("browInnerUp", 0.9),
                ("browOuterUpLeft", 0.4),
                ("browOuterUpRight", 0.4),
                ("eyeWideLeft", 0.9),
                ("eyeWideRight", 0.9),
                ("mouthStretchLeft", 0.6),
                ("mouthStretchRight", 0.6),
                ("jawOpen", 0.2),
            ],
            Expression::Pain => &[
                ("browDownLeft", 0.6),
                ("browDownRight", 0.6),
                ("browInnerUp", 0.4),
                ("eyeSquintLeft", 0.9),
                ("eyeSquintRight", 0.9),
                ("eyeBlinkLeft", 0.4),
                ("eyeBlinkRight", 0.4),
                ("mouthStretchLeft", 0.5),
                ("mouthStretchRight", 0.5),
                ("noseSneerLeft", 0.6),
                ("noseSneerRight", 0.6),
                ("cheekSquintLeft", 0.5),
                ("cheekSquintRight", 0.5),
            ],
        }
    }
}

/// Visema (forma da boca), conjunto de 15 do padrão Oculus/Preston Blair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Viseme {
    /// Silêncio, boca fechada relaxada.
    #[default]
    Sil,
    /// p, b, m.
    PP,
    /// f, v.
    FF,
    /// th (empréstimos).
    TH,
    /// t, d.
    DD,
    /// k, g, c duro, q.
    KK,
    /// ch, x, j, g brando.
    CH,
    /// s, z, ç, c brando.
    SS,
    /// n, l, nh, lh.
    NN,
    /// r, rr.
    RR,
    /// a.
    AA,
    /// e.
    E,
    /// i.
    I,
    /// o.
    O,
    /// u.
    U,
}

impl Viseme {
    /// Nome curto (padrão Oculus).
    pub fn name(self) -> &'static str {
        match self {
            Viseme::Sil => "sil",
            Viseme::PP => "PP",
            Viseme::FF => "FF",
            Viseme::TH => "TH",
            Viseme::DD => "DD",
            Viseme::KK => "kk",
            Viseme::CH => "CH",
            Viseme::SS => "SS",
            Viseme::NN => "nn",
            Viseme::RR => "RR",
            Viseme::AA => "aa",
            Viseme::E => "E",
            Viseme::I => "ih",
            Viseme::O => "oh",
            Viseme::U => "ou",
        }
    }

    /// É vogal.
    pub fn is_vowel(self) -> bool {
        matches!(
            self,
            Viseme::AA | Viseme::E | Viseme::I | Viseme::O | Viseme::U
        )
    }

    /// Pesos de blendshape da boca para o visema.
    pub fn weights(self) -> &'static [(&'static str, f32)] {
        match self {
            Viseme::Sil => &[],
            Viseme::PP => &[
                ("mouthClose", 0.6),
                ("mouthPressLeft", 0.4),
                ("mouthPressRight", 0.4),
                ("jawOpen", 0.05),
            ],
            Viseme::FF => &[
                ("mouthRollLower", 0.6),
                ("mouthUpperUpLeft", 0.3),
                ("mouthUpperUpRight", 0.3),
                ("jawOpen", 0.1),
            ],
            Viseme::TH => &[("tongueOut", 0.4), ("jawOpen", 0.15)],
            Viseme::DD => &[("jawOpen", 0.2), ("mouthShrugUpper", 0.15)],
            Viseme::KK => &[
                ("jawOpen", 0.25),
                ("mouthStretchLeft", 0.1),
                ("mouthStretchRight", 0.1),
            ],
            Viseme::CH => &[
                ("mouthFunnel", 0.5),
                ("mouthPucker", 0.3),
                ("jawOpen", 0.15),
            ],
            Viseme::SS => &[
                ("mouthStretchLeft", 0.4),
                ("mouthStretchRight", 0.4),
                ("mouthSmileLeft", 0.15),
                ("mouthSmileRight", 0.15),
                ("jawOpen", 0.08),
            ],
            Viseme::NN => &[("jawOpen", 0.15), ("mouthClose", 0.1)],
            Viseme::RR => &[("mouthFunnel", 0.3), ("jawOpen", 0.2)],
            Viseme::AA => &[
                ("jawOpen", 0.7),
                ("mouthLowerDownLeft", 0.3),
                ("mouthLowerDownRight", 0.3),
            ],
            Viseme::E => &[
                ("jawOpen", 0.4),
                ("mouthStretchLeft", 0.4),
                ("mouthStretchRight", 0.4),
                ("mouthSmileLeft", 0.15),
                ("mouthSmileRight", 0.15),
            ],
            Viseme::I => &[
                ("jawOpen", 0.25),
                ("mouthStretchLeft", 0.3),
                ("mouthStretchRight", 0.3),
                ("mouthSmileLeft", 0.25),
                ("mouthSmileRight", 0.25),
            ],
            Viseme::O => &[("jawOpen", 0.5), ("mouthFunnel", 0.6)],
            Viseme::U => &[("jawOpen", 0.2), ("mouthPucker", 0.8), ("mouthFunnel", 0.3)],
        }
    }
}

/// Visema com tempo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisemeKey {
    /// Início, s.
    pub time: f32,
    /// Duração, s.
    pub duration: f32,
    /// Visema.
    pub viseme: Viseme,
    /// Intensidade (0 a 1; vogais tônicas mais fortes).
    pub weight: f32,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    viseme: Viseme,
    length: f32,
    weight: f32,
}

fn base_letter(c: char) -> (char, bool, bool) {
    // (letra sem acento, acentuada, nasal)
    match c {
        'á' | 'à' | 'â' => ('a', true, false),
        'ã' => ('a', true, true),
        'é' | 'ê' => ('e', true, false),
        'í' | 'î' => ('i', true, false),
        'ó' | 'ô' => ('o', true, false),
        'õ' => ('o', true, true),
        'ú' | 'û' | 'ü' => ('u', true, false),
        'ç' => ('ç', false, false),
        _ => (c, false, false),
    }
}

fn is_vowel_char(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

fn word_tokens(word: &[char], out: &mut Vec<Token>) {
    let letters: Vec<(char, bool, bool)> = word.iter().map(|&c| base_letter(c)).collect();
    let n = letters.len();
    let mut i = 0;
    let vowel = |v: Viseme, stressed: bool, nasal: bool| Token {
        viseme: v,
        length: if stressed { 1.3 } else { 1.0 } + if nasal { 0.3 } else { 0.0 },
        weight: if stressed { 1.0 } else { 0.85 },
    };
    let cons = |v: Viseme, length: f32| Token {
        viseme: v,
        length,
        weight: 0.9,
    };
    while i < n {
        let (c, acc, nasal) = letters[i];
        let next = letters.get(i + 1).map(|l| l.0);
        let next2 = letters.get(i + 2).map(|l| l.0);
        let at_end = |k: usize| k >= n || (k + 1 == n && letters[k].0 == 's');
        match c {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' => {
                let mut v = match c {
                    'a' => Viseme::AA,
                    'e' => Viseme::E,
                    'i' | 'y' => Viseme::I,
                    'o' => Viseme::O,
                    _ => Viseme::U,
                };
                // redução das átonas finais no português do Brasil: -e → i, -o → u
                if !acc && n > 2 && at_end(i + 1) {
                    if c == 'e' {
                        v = Viseme::I;
                    } else if c == 'o' {
                        v = Viseme::U;
                    }
                }
                // vogal nasal: m/n seguido de consoante ou fim de palavra
                let mut nas = nasal;
                if matches!(next, Some('m') | Some('n'))
                    && next2.is_none_or(|x| !is_vowel_char(x) && x != 'h')
                {
                    nas = true;
                }
                out.push(vowel(v, acc, nas));
                if nas && matches!(next, Some('m') | Some('n')) {
                    i += 1;
                }
            }
            'c' => {
                if next == Some('h') {
                    out.push(cons(Viseme::CH, 0.7));
                    i += 1;
                } else if matches!(next, Some('e') | Some('i')) {
                    out.push(cons(Viseme::SS, 0.6));
                } else {
                    out.push(cons(Viseme::KK, 0.45));
                }
            }
            'q' => {
                out.push(cons(Viseme::KK, 0.45));
                if next == Some('u') {
                    if matches!(next2, Some('e') | Some('i')) {
                        i += 1; // u mudo
                    } else {
                        out.push(cons(Viseme::U, 0.4));
                        i += 1;
                    }
                }
            }
            'g' => {
                if matches!(next, Some('e') | Some('i')) {
                    out.push(cons(Viseme::CH, 0.6));
                } else {
                    out.push(cons(Viseme::KK, 0.45));
                    if next == Some('u') && matches!(next2, Some('e') | Some('i')) {
                        i += 1;
                    }
                }
            }
            'l' => {
                if next == Some('h') {
                    out.push(cons(Viseme::I, 0.5));
                    i += 1;
                } else if at_end(i + 1) || next.is_some_and(|x| !is_vowel_char(x)) {
                    // l final vira semivogal "u" no português do Brasil
                    out.push(cons(Viseme::U, 0.45));
                } else {
                    out.push(cons(Viseme::NN, 0.5));
                }
            }
            'n' => {
                if next == Some('h') {
                    out.push(cons(Viseme::NN, 0.6));
                    i += 1;
                } else {
                    out.push(cons(Viseme::NN, 0.5));
                }
            }
            'm' => out.push(cons(Viseme::PP, 0.5)),
            'p' | 'b' => out.push(cons(Viseme::PP, 0.45)),
            'f' | 'v' => out.push(cons(Viseme::FF, 0.6)),
            't' => {
                if next == Some('h') {
                    out.push(cons(Viseme::TH, 0.5));
                    i += 1;
                } else {
                    out.push(cons(Viseme::DD, 0.45));
                }
            }
            'd' => out.push(cons(Viseme::DD, 0.45)),
            'k' => out.push(cons(Viseme::KK, 0.45)),
            'r' => {
                if next == Some('r') {
                    i += 1;
                }
                out.push(cons(Viseme::RR, 0.5));
            }
            's' => {
                if next == Some('s') {
                    i += 1;
                }
                out.push(cons(Viseme::SS, 0.6));
            }
            'z' | 'ç' => out.push(cons(Viseme::SS, 0.6)),
            'x' | 'j' => out.push(cons(Viseme::CH, 0.65)),
            'w' => out.push(cons(Viseme::U, 0.45)),
            'h' => {} // mudo
            _ => {}
        }
        i += 1;
    }
}

/// Converte um texto em português em visemas com tempo, distribuindo `duration_s` segundos a
/// partir de `start_s` pelos sons (vogais mais longas, tônicas e nasais mais ainda, pausas na
/// pontuação). Regras: dígrafos `ch`, `lh`, `nh`, `rr`, `ss`, `qu`/`gu`; `c`/`g` brandos antes
/// de `e`/`i`; `h` mudo; nasalização por `m`/`n` em fim de sílaba; `-e`/`-o` átonos finais
/// viram `i`/`u`; `l` em fim de sílaba vira `u`.
pub fn visemes_from_text(text: &str, start_s: f32, duration_s: f32) -> Vec<VisemeKey> {
    let mut tokens: Vec<Token> = Vec::new();
    let mut word: Vec<char> = Vec::new();
    let flush = |word: &mut Vec<char>, tokens: &mut Vec<Token>| {
        if !word.is_empty() {
            word_tokens(word, tokens);
            word.clear();
        }
    };
    for ch in text.chars() {
        let c = ch.to_lowercase().next().unwrap_or(ch);
        if c.is_alphabetic() {
            word.push(c);
            continue;
        }
        flush(&mut word, &mut tokens);
        let pause = match c {
            ',' | ';' | ':' => 1.0,
            '.' | '!' | '?' => 1.6,
            '\n' => 1.0,
            _ => 0.0,
        };
        if pause > 0.0 && !tokens.is_empty() {
            tokens.push(Token {
                viseme: Viseme::Sil,
                length: pause,
                weight: 0.0,
            });
        }
    }
    flush(&mut word, &mut tokens);
    while tokens.last().is_some_and(|t| t.viseme == Viseme::Sil) {
        tokens.pop();
    }
    // funde consoantes repetidas
    let mut merged: Vec<Token> = Vec::with_capacity(tokens.len());
    for t in tokens {
        if let Some(last) = merged.last_mut()
            && last.viseme == t.viseme
            && !t.viseme.is_vowel()
        {
            last.length += t.length * 0.5;
            continue;
        }
        merged.push(t);
    }
    let total: f32 = merged.iter().map(|t| t.length).sum();
    if total <= 0.0 || duration_s <= 0.0 {
        return Vec::new();
    }
    let k = duration_s / total;
    let mut t = start_s;
    merged
        .into_iter()
        .map(|tok| {
            let d = tok.length * k;
            let key = VisemeKey {
                time: t,
                duration: d,
                viseme: tok.viseme,
                weight: tok.weight,
            };
            t += d;
            key
        })
        .collect()
}

/// Estado do rosto: expressão com transição, piscadas e boca dirigida pelos visemas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceState {
    /// Expressão atual (alvo da transição).
    pub expression: Expression,
    /// Intensidade da expressão.
    pub intensity: f32,
    /// Tempo do rosto, s (avança em `update`).
    pub time: f32,
    /// Visemas da fala atual.
    pub visemes: Vec<VisemeKey>,
    /// Pisca sozinho.
    pub auto_blink: bool,
    /// Tempo de transição entre visemas vizinhos (coarticulação), s.
    pub coarticulation: f32,
    from: BTreeMap<String, f32>,
    to: BTreeMap<String, f32>,
    transition: f32,
    progress: f32,
    expr: BTreeMap<String, f32>,
    mouth: BTreeMap<String, f32>,
    blink_next: f32,
    blink_start: f32,
    rng: DetRng,
    weights: BTreeMap<String, f32>,
}

fn weight_map(e: Expression, intensity: f32) -> BTreeMap<String, f32> {
    e.weights()
        .iter()
        .map(|&(n, w)| (n.to_string(), (w * intensity).clamp(0.0, 1.0)))
        .collect()
}

impl FaceState {
    /// Rosto neutro; `seed` define o ritmo das piscadas.
    pub fn new(seed: u64) -> Self {
        let mut rng = DetRng::new(seed ^ 0xFACE_0000_0000_0001);
        let first = rng.range_f32(1.5, 4.0);
        Self {
            expression: Expression::Neutral,
            intensity: 1.0,
            time: 0.0,
            visemes: Vec::new(),
            auto_blink: true,
            coarticulation: 0.05,
            from: BTreeMap::new(),
            to: BTreeMap::new(),
            transition: 0.0,
            progress: 1.0,
            expr: BTreeMap::new(),
            mouth: BTreeMap::new(),
            blink_next: first,
            blink_start: f32::NEG_INFINITY,
            rng,
            weights: BTreeMap::new(),
        }
    }

    /// Troca a expressão com transição suave de `transition_s` segundos.
    pub fn set_expression(&mut self, e: Expression, intensity: f32, transition_s: f32) {
        self.from = self.expr.clone();
        self.to = weight_map(e, intensity.clamp(0.0, 1.0));
        self.expression = e;
        self.intensity = intensity.clamp(0.0, 1.0);
        self.transition = transition_s.max(0.0);
        self.progress = if transition_s <= 0.0 { 1.0 } else { 0.0 };
        self.evaluate_expression();
        self.compose();
    }

    /// Define os visemas da fala.
    pub fn set_visemes(&mut self, keys: Vec<VisemeKey>) {
        self.visemes = keys;
    }

    /// Gera os visemas do texto e começa a falar em `start_s` (tempo do rosto).
    pub fn speak(&mut self, text: &str, start_s: f32, duration_s: f32) {
        self.visemes = visemes_from_text(text, start_s, duration_s);
    }

    /// Fim da fala atual, s.
    pub fn speech_end(&self) -> f32 {
        self.visemes
            .last()
            .map(|k| k.time + k.duration)
            .unwrap_or(0.0)
    }

    fn evaluate_expression(&mut self) {
        let x = if self.transition <= 0.0 {
            1.0
        } else {
            smoothstep(self.progress)
        };
        let mut e = BTreeMap::new();
        for name in self.from.keys().chain(self.to.keys()) {
            let a = self.from.get(name).copied().unwrap_or(0.0);
            let b = self.to.get(name).copied().unwrap_or(0.0);
            let v = a + (b - a) * x;
            if v > 1e-4 {
                e.insert(name.clone(), v);
            }
        }
        self.expr = e;
    }

    /// Avança `dt` segundos: transição da expressão, piscadas e boca no tempo atual.
    pub fn update(&mut self, dt: f32) {
        self.time += dt.max(0.0);
        if self.progress < 1.0 {
            self.progress = (self.progress + dt / self.transition.max(1e-4)).min(1.0);
        }
        self.evaluate_expression();
        if self.auto_blink && self.time >= self.blink_next {
            self.blink_start = self.time;
            self.blink_next = self.time + self.rng.range_f32(2.0, 6.0);
        }
        let t = self.time;
        self.apply_visemes(t);
    }

    /// Calcula a boca no tempo `t` (s) a partir dos visemas, com coarticulação entre vizinhos,
    /// e recompõe os pesos finais (expressão + boca + piscada).
    pub fn apply_visemes(&mut self, t: f32) {
        let mut mouth: BTreeMap<String, f32> = BTreeMap::new();
        let blend = self.coarticulation.max(1e-3);
        let start = self
            .visemes
            .partition_point(|k| k.time + k.duration + blend < t);
        for k in &self.visemes[start..] {
            if k.time - blend > t {
                break;
            }
            let b = blend.min(0.5 * k.duration.max(1e-3));
            let rise = smoothstep((t - (k.time - b)) / (2.0 * b));
            let fall = 1.0 - smoothstep((t - (k.time + k.duration - b)) / (2.0 * b));
            let env = rise.min(fall) * k.weight;
            if env <= 0.0 {
                continue;
            }
            for &(n, w) in k.viseme.weights() {
                *mouth.entry(n.to_string()).or_insert(0.0) += w * env;
            }
        }
        self.mouth = mouth;
        self.compose();
    }

    fn compose(&mut self) {
        let mut w = self.expr.clone();
        for (n, &m) in &self.mouth {
            let e = w.entry(n.clone()).or_insert(0.0);
            *e = if n == "jawOpen" {
                e.max(m)
            } else {
                (*e * 0.6 + m).min(1.0)
            };
        }
        let bt = self.time - self.blink_start;
        if (0.0..0.16).contains(&bt) {
            let x = 1.0 - (bt / 0.08 - 1.0).abs();
            for n in ["eyeBlinkLeft", "eyeBlinkRight"] {
                let e = w.entry(n.to_string()).or_insert(0.0);
                *e = e.max(x);
            }
        }
        w.retain(|_, v| {
            *v = v.clamp(0.0, 1.0);
            *v > 1e-4
        });
        self.weights = w;
    }

    /// Pesos finais por blendshape (só os não nulos).
    pub fn weights(&self) -> &BTreeMap<String, f32> {
        &self.weights
    }

    /// Peso de um blendshape (0 se ausente).
    pub fn weight(&self, name: &str) -> f32 {
        self.weights.get(name).copied().unwrap_or(0.0)
    }

    /// Visema dominante no tempo `t`.
    pub fn viseme_at(&self, t: f32) -> Viseme {
        self.visemes
            .iter()
            .find(|k| t >= k.time && t < k.time + k.duration)
            .map(|k| k.viseme)
            .unwrap_or(Viseme::Sil)
    }
}
