//! Onde foi o tempo de um trabalho de fundo que demorou (salvar, carregar): uma linha no log, só quando passa do limite.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

/// Até aqui, a demora não vai para o log.
const LIMITE: Duration = Duration::from_secs(1);

/// Cronômetro por partes.
pub struct Etapas {
    ultima: Instant,
    partes: Vec<(&'static str, Duration)>,
}

impl Etapas {
    /// Começa a contar em `inicio`.
    pub fn desde(inicio: Instant) -> Self {
        Self {
            ultima: inicio,
            partes: Vec::new(),
        }
    }

    /// Começa a contar agora.
    pub fn agora() -> Self {
        Self::desde(Instant::now())
    }

    /// A parte `nome` acabou.
    pub fn fim(&mut self, nome: &'static str) {
        self.fim_em(nome, Instant::now());
    }

    fn fim_em(&mut self, nome: &'static str, agora: Instant) {
        self.partes.push((nome, agora - self.ultima));
        self.ultima = agora;
    }

    fn texto(&self) -> Option<String> {
        let total: Duration = self.partes.iter().map(|p| p.1).sum();
        if total < LIMITE {
            return None;
        }
        let mut s = format!("{:.1} s (", total.as_secs_f64());
        for (i, (nome, t)) in self.partes.iter().enumerate() {
            let virgula = if i == 0 { "" } else { ", " };
            let _ = write!(s, "{virgula}{nome} {:.2}", t.as_secs_f64());
        }
        s.push(')');
        Some(s)
    }

    /// Avisa no log se o total passou do limite.
    pub fn avisar(&self, trabalho: &str) {
        if let Some(t) = self.texto() {
            tracing::warn!("{trabalho} levou {t}");
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_a_demora_vai_para_o_log_e_diz_a_parte() {
        let t = Instant::now();
        let mut e = Etapas::desde(t);
        e.fim_em("ler", t + Duration::from_millis(300));
        assert_eq!(e.texto(), None);
        e.fim_em("montar", t + Duration::from_millis(1500));
        assert_eq!(e.texto().as_deref(), Some("1.5 s (ler 0.30, montar 1.20)"));
    }
}
