//! Dinâmica do master: compressor suave seguido de limitador com antecipação (look-ahead).
//!
//! O limitador garante que a saída nunca passe do teto (padrão -1 dBFS): o ganho necessário de
//! cada amostra entra numa janela de mínimo com o mesmo tamanho do atraso, e a média móvel
//! dessa janela forma uma rampa que chega ao ganho certo exatamente quando o pico sai do atraso.
//! Uma trava final (`clamp`) cobre erros de arredondamento e valores inválidos (NaN/inf viram 0).

use crate::dsp::{coef_tempo, db_para_ganho, ganho_para_db};

/// Maior janela de antecipação suportada, em amostras.
const LOOK_MAX: usize = 256;

/// Parâmetros da dinâmica do master.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConfigMaster {
    /// Limiar do compressor, dBFS.
    pub limiar_db: f32,
    /// Razão do compressor (3 = 3:1).
    pub razao: f32,
    /// Largura do joelho suave, dB.
    pub joelho_db: f32,
    /// Ataque do compressor, s.
    pub ataque_s: f32,
    /// Liberação do compressor, s.
    pub liberacao_s: f32,
    /// Teto do limitador, dBFS (≤ 0).
    pub teto_db: f32,
    /// Antecipação do limitador, s (≤ ~5 ms).
    pub antecipacao_s: f32,
    /// Liberação do limitador, s.
    pub liberacao_limitador_s: f32,
}

impl Default for ConfigMaster {
    fn default() -> Self {
        Self {
            limiar_db: -10.0,
            razao: 3.0,
            joelho_db: 6.0,
            ataque_s: 0.005,
            liberacao_s: 0.15,
            teto_db: -1.0,
            antecipacao_s: 0.0015,
            liberacao_limitador_s: 0.08,
        }
    }
}

/// Estado da dinâmica do master.
pub(crate) struct Master {
    cfg: ConfigMaster,
    coef_ataque: f32,
    coef_liberacao: f32,
    reducao_db: f32,
    teto: f32,
    look: usize,
    atraso_l: [f32; LOOK_MAX],
    atraso_r: [f32; LOOK_MAX],
    requerido: [f32; LOOK_MAX],
    caixa: [f32; LOOK_MAX],
    idx: usize,
    hr: f32,
    soma: f64,
    coef_lib_lim: f32,
    contador_recalculo: u32,
    /// Menor ganho total aplicado (compressor × limitador) desde a última leitura.
    pub(crate) ganho_min: f32,
}

impl Master {
    pub(crate) fn novo(cfg: ConfigMaster, taxa: f32) -> Self {
        let look = ((cfg.antecipacao_s * taxa) as usize).clamp(2, LOOK_MAX);
        Self {
            cfg,
            coef_ataque: coef_tempo(cfg.ataque_s, taxa),
            coef_liberacao: coef_tempo(cfg.liberacao_s, taxa),
            reducao_db: 0.0,
            teto: db_para_ganho(cfg.teto_db.min(0.0)),
            look,
            atraso_l: [0.0; LOOK_MAX],
            atraso_r: [0.0; LOOK_MAX],
            requerido: [1.0; LOOK_MAX],
            caixa: [1.0; LOOK_MAX],
            idx: 0,
            hr: 1.0,
            soma: look as f64,
            coef_lib_lim: coef_tempo(cfg.liberacao_limitador_s, taxa),
            contador_recalculo: 0,
            ganho_min: 1.0,
        }
    }

    /// Teto linear do limitador.
    pub(crate) fn teto(&self) -> f32 {
        self.teto
    }

    /// Redução de ganho do compressor (dB ≥ 0) para um nível de entrada (dBFS).
    fn curva_compressor(&self, x: f32) -> f32 {
        let (t, w, r) = (
            self.cfg.limiar_db,
            self.cfg.joelho_db.max(0.0),
            self.cfg.razao.max(1.0),
        );
        let y = if 2.0 * (x - t) < -w {
            x
        } else if w > 0.0 && 2.0 * (x - t).abs() <= w {
            let d = x - t + w / 2.0;
            x + (1.0 / r - 1.0) * d * d / (2.0 * w)
        } else {
            t + (x - t) / r
        };
        (x - y).max(0.0)
    }

    /// Processa um quadro estéreo.
    #[inline]
    pub(crate) fn processar(&mut self, l: f32, r: f32) -> (f32, f32) {
        let l = if l.is_finite() { l } else { 0.0 };
        let r = if r.is_finite() { r } else { 0.0 };
        // Compressor com detecção de pico ligada nos dois canais.
        let nivel_db = ganho_para_db(l.abs().max(r.abs()));
        let alvo = self.curva_compressor(nivel_db);
        let coef = if alvo > self.reducao_db {
            self.coef_ataque
        } else {
            self.coef_liberacao
        };
        self.reducao_db += (alvo - self.reducao_db) * coef;
        let gc = db_para_ganho(-self.reducao_db);
        let (cl, cr) = (l * gc, r * gc);

        // Limitador com antecipação.
        let pico = cl.abs().max(cr.abs());
        let req = if pico > self.teto {
            self.teto / pico
        } else {
            1.0
        };
        let i = self.idx;
        self.atraso_l[i] = cl;
        self.atraso_r[i] = cr;
        self.requerido[i] = req;
        let mut h = 1.0f32;
        for k in 0..self.look {
            h = h.min(self.requerido[(i + LOOK_MAX - k) % LOOK_MAX]);
        }
        self.hr = if h < self.hr {
            h
        } else {
            self.hr + (h - self.hr) * self.coef_lib_lim
        };
        let antigo = self.caixa[(i + LOOK_MAX - self.look) % LOOK_MAX];
        self.caixa[i] = self.hr;
        self.soma += self.hr as f64 - antigo as f64;
        self.contador_recalculo += 1;
        if self.contador_recalculo >= 4096 {
            // Recalcula a soma do zero para não acumular erro.
            self.contador_recalculo = 0;
            self.soma = (0..self.look)
                .map(|k| self.caixa[(i + LOOK_MAX - k) % LOOK_MAX] as f64)
                .sum();
        }
        let gl = (self.soma / self.look as f64) as f32;
        let saida = (i + LOOK_MAX - (self.look - 1)) % LOOK_MAX;
        let ol = self.atraso_l[saida] * gl;
        let or = self.atraso_r[saida] * gl;
        self.idx = (i + 1) % LOOK_MAX;
        self.ganho_min = self.ganho_min.min(gl * gc);
        (
            ol.clamp(-self.teto, self.teto),
            or.clamp(-self.teto, self.teto),
        )
    }
}
