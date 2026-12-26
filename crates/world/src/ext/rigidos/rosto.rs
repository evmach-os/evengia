//! Rosto dos modelos com formas de expressão: expressões por nome, fala e piscadas.
//!
//! O nome pode ser o de uma forma do modelo (`sorrir`, `visema_a`, `jawOpen`) ou o de uma expressão
//! (`feliz`, `raiva`...), que vira as formas equivalentes que o modelo tiver: as da engine ou as do ARKit.
//! O tempo da fala e das piscadas é o do crate `bodies`, o mesmo dos corpos articulados.

use bodies::{Expression, FaceState, Viseme};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use visual::{Modelo, PoseLocal};

/// Peso de uma forma a caminho do alvo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Peso {
    de: f32,
    para: f32,
    t: f32,
    duracao: f32,
}

impl Peso {
    fn agora(&self) -> f32 {
        if self.t >= self.duracao {
            return self.para;
        }
        let x = self.t / self.duracao;
        self.de + (self.para - self.de) * x * x * (3.0 - 2.0 * x)
    }
}

/// Rosto de uma entidade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Rosto {
    formas: BTreeMap<String, Peso>,
    /// Formas da última expressão com nome: outra expressão as desfaz.
    expressao: Vec<String>,
    tempo: FaceState,
}

fn tem(m: &Modelo, nome: &str) -> bool {
    m.malhas.iter().any(|x| x.forma(nome).is_some())
}

/// Formas da engine equivalentes a uma expressão.
fn da_engine(e: Expression) -> &'static [(&'static str, f32)] {
    match e {
        Expression::Neutral => &[],
        Expression::Happy => &[("sorrir", 1.0)],
        Expression::Sad => &[("triste", 1.0)],
        Expression::Angry => &[("bravo", 1.0)],
        Expression::Surprised => &[("surpreso", 1.0)],
        Expression::Afraid => &[("surpreso", 0.8), ("triste", 0.4)],
        Expression::Pain => &[
            ("bravo", 0.7),
            ("triste", 0.5),
            ("piscar.L", 0.4),
            ("piscar.R", 0.4),
        ],
    }
}

fn visema_da_engine(v: Viseme) -> &'static [(&'static str, f32)] {
    match v {
        Viseme::Sil => &[],
        Viseme::PP => &[("visema_m", 1.0)],
        Viseme::FF => &[("visema_f", 1.0)],
        Viseme::TH | Viseme::SS => &[("visema_s", 1.0)],
        Viseme::CH => &[("visema_s", 0.5), ("visema_u", 0.5)],
        Viseme::DD | Viseme::NN | Viseme::RR => &[("visema_l", 1.0)],
        Viseme::KK => &[("visema_e", 0.4)],
        Viseme::AA => &[("visema_a", 1.0)],
        Viseme::E => &[("visema_e", 1.0)],
        Viseme::I => &[("visema_i", 1.0)],
        Viseme::O => &[("visema_o", 1.0)],
        Viseme::U => &[("visema_u", 1.0)],
    }
}

impl Rosto {
    /// Rosto do modelo, se ele tiver formas. `semente` dá o ritmo das piscadas.
    pub(super) fn do_modelo(m: &Modelo, semente: u64) -> Option<Self> {
        let formas = m.malhas.iter().any(|x| !x.formas.is_empty());
        formas.then(|| Self {
            formas: BTreeMap::new(),
            expressao: Vec::new(),
            tempo: FaceState::new(semente),
        })
    }

    fn levar(&mut self, nome: &str, para: f32, duracao: f32) {
        let k = nome.to_lowercase();
        let de = self.formas.get(&k).map_or(0.0, Peso::agora);
        self.formas.insert(
            k,
            Peso {
                de,
                para,
                t: 0.0,
                duracao: duracao.max(0.0),
            },
        );
    }

    /// Leva uma forma ou expressão ao peso em `transicao` segundos. `false` = o modelo não tem nada que
    /// corresponda ao nome.
    pub(super) fn definir(&mut self, m: &Modelo, nome: &str, peso: f32, transicao: f32) -> bool {
        // uma expressão desfaz a anterior, mesmo com o nome de uma forma (`triste`)
        let Some(e) = Expression::from_name(nome) else {
            return self.definir_forma(m, nome, peso, transicao);
        };
        let mut novas: Vec<(&str, f32)> = Vec::new();
        for lista in [da_engine(e), e.weights()] {
            novas = lista.iter().filter(|(n, _)| tem(m, n)).copied().collect();
            if !novas.is_empty() {
                break;
            }
        }
        if novas.is_empty() && e != Expression::Neutral {
            return self.definir_forma(m, nome, peso, transicao);
        }
        for velha in std::mem::take(&mut self.expressao) {
            if !novas.iter().any(|(n, _)| n.eq_ignore_ascii_case(&velha)) {
                self.levar(&velha, 0.0, transicao);
            }
        }
        for (n, p) in novas {
            self.levar(n, (p * peso).clamp(-1.0, 1.0), transicao);
            self.expressao.push(n.to_string());
        }
        true
    }

    fn definir_forma(&mut self, m: &Modelo, nome: &str, peso: f32, transicao: f32) -> bool {
        if !tem(m, nome) {
            return false;
        }
        self.levar(nome, peso.clamp(-1.0, 1.0), transicao);
        self.expressao.retain(|x| !x.eq_ignore_ascii_case(nome));
        true
    }

    /// Mexe a boca com o texto, a partir de agora.
    pub(super) fn falar(&mut self, texto: &str, duracao: f32) {
        let t = self.tempo.time;
        self.tempo.speak(texto, t, duracao);
    }

    pub(super) fn avancar(&mut self, dt: f32) {
        self.tempo.update(dt);
        for p in self.formas.values_mut() {
            p.t = (p.t + dt).min(p.duracao);
        }
        self.formas.retain(|_, p| p.para != 0.0 || p.t < p.duracao);
    }

    /// Soma o rosto aos pesos da pose (o clipe pode já ter animado alguns).
    pub(super) fn aplicar(&self, m: &Modelo, pose: &mut PoseLocal) {
        let mut pesos: BTreeMap<String, f32> = self
            .formas
            .iter()
            .map(|(n, p)| (n.clone(), p.agora()))
            .collect();
        let mut por = |n: &str, v: f32| {
            let e = pesos.entry(n.to_lowercase()).or_insert(0.0);
            // o maior vale: fala sobre sorriso não passa do limite da forma
            if v.abs() > e.abs() {
                *e = v;
            }
        };
        for (n, v) in self.tempo.weights() {
            por(n, *v);
        }
        for (arkit, nosso) in [("eyeBlinkLeft", "piscar.L"), ("eyeBlinkRight", "piscar.R")] {
            if let Some(v) = self.tempo.weights().get(arkit) {
                por(nosso, *v);
            }
        }
        let t = self.tempo.time;
        let mut boca: BTreeMap<&str, f32> = BTreeMap::new();
        for k in &self.tempo.visemes {
            // sobe e desce em até 50 ms, por cima do vizinho
            let b = 0.05f32.min(0.5 * k.duration).max(1e-3);
            let (sobe, desce) = (t - k.time + b, k.time + k.duration + b - t);
            let v = (sobe.min(desce) / (2.0 * b)).clamp(0.0, 1.0) * k.weight;
            if v > 0.0 {
                for (n, p) in visema_da_engine(k.viseme) {
                    *boca.entry(n).or_default() += p * v;
                }
            }
        }
        for (n, v) in boca {
            por(n, v.min(1.0));
        }
        for (no, saida) in m.nos.iter().zip(&mut pose.pesos) {
            let Some(malha) = no.malha.and_then(|k| m.malhas.get(k as usize)) else {
                continue;
            };
            for (f, w) in malha.formas.iter().zip(saida) {
                if let Some(v) = pesos.get(&f.nome.to_lowercase())
                    && v.abs() > w.abs()
                {
                    *w = *v;
                }
            }
        }
    }
}
