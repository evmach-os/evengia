//! Relógio do mundo: tempo simulado, hora do dia, dia do ano, ano e aceleração.
//!
//! O relógio anda `dt × aceleração` a cada passo da simulação: com aceleração 60, um segundo de
//! física equivale a um minuto do dia (o ciclo de temperatura e a luz andam mais rápido que a
//! física). Para eras, [`WorldClock::advance_world`] avança o tempo do mundo sem física.

use serde::{Deserialize, Serialize};

/// Estação do ano.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Estacao {
    /// Primavera.
    Primavera,
    /// Verão.
    Verao,
    /// Outono.
    Outono,
    /// Inverno.
    Inverno,
}

/// Relógio do mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldClock {
    /// Tempo do mundo decorrido desde a abertura da cena, s (já com aceleração).
    pub tempo_s: f64,
    /// Hora do dia na abertura, 0..24.
    pub hora_inicial: f64,
    /// Dia do ano na abertura, 0..dias_por_ano.
    pub dia_inicial: f64,
    /// Ano na abertura.
    pub ano_inicial: i64,
    /// Aceleração (tempo do mundo por tempo de simulação).
    pub aceleracao: f64,
    /// Dias por ano.
    pub dias_por_ano: f64,
    /// Latitude, graus (define o hemisfério das estações).
    pub latitude: f32,
}

impl Default for WorldClock {
    fn default() -> Self {
        Self {
            tempo_s: 0.0,
            hora_inicial: 8.0,
            dia_inicial: 80.0,
            ano_inicial: 0,
            aceleracao: 1.0,
            dias_por_ano: 365.0,
            latitude: 0.0,
        }
    }
}

impl WorldClock {
    /// Relógio a partir do ambiente da cena.
    pub fn from_ambiente(a: &crate::scene::Ambiente) -> Self {
        Self {
            tempo_s: 0.0,
            hora_inicial: a.hora_inicial as f64,
            dia_inicial: a.dia_do_ano as f64,
            ano_inicial: a.ano_inicial as i64,
            aceleracao: a.aceleracao_tempo,
            dias_por_ano: 365.0,
            latitude: a.latitude,
        }
    }

    /// Avança pelo tempo de simulação `dt` (aplica a aceleração).
    pub fn advance(&mut self, dt_sim: f64) {
        self.tempo_s += dt_sim * self.aceleracao;
    }

    /// Avança o tempo do mundo diretamente (eras, avanço rápido).
    pub fn advance_world(&mut self, dt_mundo: f64) {
        self.tempo_s += dt_mundo;
    }

    /// Dias decorridos desde o dia 0 do ano inicial, com fração.
    pub fn absolute_days(&self) -> f64 {
        self.dia_inicial + (self.hora_inicial + self.tempo_s / 3600.0) / 24.0
    }

    /// Hora do dia, 0..24.
    pub fn hour_of_day(&self) -> f64 {
        (self.hora_inicial + self.tempo_s / 3600.0).rem_euclid(24.0)
    }

    /// Dia do ano, 0..dias_por_ano, com fração.
    pub fn day_of_year(&self) -> f64 {
        self.absolute_days().rem_euclid(self.dias_por_ano)
    }

    /// Ano corrente.
    pub fn year(&self) -> i64 {
        self.ano_inicial + (self.absolute_days() / self.dias_por_ano).floor() as i64
    }

    /// Anos do mundo decorridos desde a abertura (eras).
    pub fn world_years(&self) -> f64 {
        self.tempo_s / (self.dias_por_ano * 86_400.0)
    }

    /// Estação corrente (invertida no hemisfério sul).
    pub fn season(&self) -> Estacao {
        // Hemisfério norte: primavera a partir do dia 79 (20/mar), verão 171, outono 265, inverno 355.
        let d = self.day_of_year() * 365.0 / self.dias_por_ano;
        let norte = if !(79.0..355.0).contains(&d) {
            Estacao::Inverno
        } else if d < 171.0 {
            Estacao::Primavera
        } else if d < 265.0 {
            Estacao::Verao
        } else {
            Estacao::Outono
        };
        if self.latitude >= 0.0 {
            norte
        } else {
            match norte {
                Estacao::Inverno => Estacao::Verao,
                Estacao::Primavera => Estacao::Outono,
                Estacao::Verao => Estacao::Inverno,
                Estacao::Outono => Estacao::Primavera,
            }
        }
    }

    /// Texto curto: `ano 3, dia 120, 14:35`.
    pub fn label(&self) -> String {
        let h = self.hour_of_day();
        let hh = h.floor() as u32;
        let mm = ((h - h.floor()) * 60.0).floor() as u32;
        format!(
            "ano {}, dia {}, {:02}:{:02}",
            self.year(),
            self.day_of_year().floor() as u32,
            hh,
            mm
        )
    }
}
