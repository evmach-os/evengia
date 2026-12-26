//! Medição do custo de cada fase de [`World::step`](crate::World::step): clima, `before_step`
//! e `on_step` de cada extensão, as fases do `Sim::step` (pelo `Sim::step_observed`), eventos e
//! limpeza. Ligue com [`World::set_profiling`](crate::World::set_profiling); o relógio fica só
//! aqui (o resultado da simulação não muda com a medição ligada).

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Instant;

static MARCADOR: OnceLock<fn(&'static str)> = OnceLock::new();

/// Quem quer saber quando cada trecho de [`World::step`](crate::World::step) termina (o vigia da `api`), uma vez por
/// processo. Só mede: não muda a simulação.
pub fn definir_marcador(f: fn(&'static str)) {
    let _ = MARCADOR.set(f);
}

/// Fim de um trecho do passo.
pub(crate) fn marcar(trecho: &'static str) {
    if let Some(f) = MARCADOR.get() {
        f(trecho);
    }
}

/// Tempo acumulado por fase.
#[derive(Clone, Debug, Default)]
pub struct StepProfile {
    /// Passos medidos.
    pub passos: u64,
    /// Fases na ordem em que apareceram pela primeira vez.
    ordem: Vec<String>,
    /// Milissegundos acumulados por fase.
    total_ms: BTreeMap<String, f64>,
}

impl StepProfile {
    /// Perfil vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Soma `ms` à fase.
    pub fn add(&mut self, fase: &str, ms: f64) {
        match self.total_ms.get_mut(fase) {
            Some(t) => *t += ms,
            None => {
                self.ordem.push(fase.to_string());
                self.total_ms.insert(fase.to_string(), ms);
            }
        }
    }

    /// Soma o tempo desde `t` à fase e reinicia `t`.
    pub fn lap(&mut self, t: &mut Instant, fase: &str) {
        let agora = Instant::now();
        self.add(fase, (agora - *t).as_secs_f64() * 1000.0);
        *t = agora;
    }

    /// Fases (na ordem de aparição) com o tempo médio por passo, ms.
    pub fn means(&self) -> Vec<(String, f64)> {
        let n = self.passos.max(1) as f64;
        self.ordem
            .iter()
            .map(|f| (f.clone(), self.total_ms.get(f).copied().unwrap_or(0.0) / n))
            .collect()
    }

    /// Tempo médio de uma fase, ms por passo.
    pub fn mean_ms(&self, fase: &str) -> f64 {
        self.total_ms.get(fase).copied().unwrap_or(0.0) / self.passos.max(1) as f64
    }

    /// Soma das médias das fases cujo nome começa com o prefixo, ms por passo.
    pub fn mean_prefix_ms(&self, prefixo: &str) -> f64 {
        self.total_ms
            .iter()
            .filter(|(k, _)| k.starts_with(prefixo))
            .map(|(_, v)| *v)
            .sum::<f64>()
            / self.passos.max(1) as f64
    }

    /// Tempo médio total por passo, ms.
    pub fn total_mean_ms(&self) -> f64 {
        self.total_ms.values().sum::<f64>() / self.passos.max(1) as f64
    }

    /// Zera.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Tabela legível (fase, ms/passo, % do total).
    pub fn report(&self) -> String {
        let total = self.total_mean_ms().max(1e-12);
        let mut s = format!(
            "{} passos, {:.2} ms/passo ({:.1} passos/s)\n",
            self.passos,
            total,
            1000.0 / total
        );
        for (f, ms) in self.means() {
            s.push_str(&format!(
                "  {f:<34} {ms:>9.3} ms {:>6.1}%\n",
                100.0 * ms / total
            ));
        }
        s
    }
}
