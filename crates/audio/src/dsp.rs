//! Primitivas de processamento de sinal usadas pela síntese e pela mixagem.
//!
//! Tudo aqui é de tamanho fixo e não aloca: pode rodar dentro do callback de áudio. As fontes
//! de ruído saem de [`sim_core::DetRng`], então a mesma semente dá exatamente o mesmo som.

use sim_core::DetRng;
use std::f32::consts::{PI, TAU};

/// Tamanho do bloco interno de processamento, em quadros (128 quadros ≈ 2,7 ms a 48 kHz).
pub const BLOCO: usize = 128;

/// Converte decibéis em ganho linear.
pub fn db_para_ganho(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Converte ganho linear em decibéis (piso de -120 dB para silêncio).
pub fn ganho_para_db(ganho: f32) -> f32 {
    if ganho <= 1e-6 {
        -120.0
    } else {
        20.0 * ganho.log10()
    }
}

/// Ganhos (esquerdo, direito) de pan de potência constante; `pan` em [-1, 1] (-1 = esquerda).
/// No centro cada lado recebe ≈ 0,707, e a soma das potências é sempre 1.
pub fn pan_potencia_constante(pan: f32) -> (f32, f32) {
    let a = (pan.clamp(-1.0, 1.0) + 1.0) * PI * 0.25;
    (a.cos(), a.sin())
}

/// Curva de crossfade de potência constante: ganho de quem entra na posição `x` ∈ [0, 1].
/// Quem sai usa `curva_potencia_constante(1 - x)`; a soma das potências é constante.
pub fn curva_potencia_constante(x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * PI * 0.5).sin()
}

/// Coeficiente de suavização de um polo para a constante de tempo `tau_s` (por amostra).
pub fn coef_tempo(tau_s: f32, taxa: f32) -> f32 {
    if tau_s <= 0.0 {
        1.0
    } else {
        1.0 - (-1.0 / (tau_s * taxa)).exp()
    }
}

/// Fator multiplicativo por amostra de um decaimento exponencial com constante `tau_s`.
pub fn fator_decaimento(tau_s: f32, taxa: f32) -> f32 {
    if tau_s <= 0.0 {
        0.0
    } else {
        (-1.0 / (tau_s * taxa)).exp()
    }
}

/// Zera valores minúsculos (evita números desnormalizados, lentos na CPU).
#[inline]
pub fn sem_desnormal(x: f32) -> f32 {
    if x.abs() < 1e-18 { 0.0 } else { x }
}

/// Fonte de ruído determinística (semeada por [`DetRng`]).
#[derive(Clone, Debug)]
pub struct Ruido {
    rng: DetRng,
}

impl Ruido {
    /// Nova fonte a partir de uma semente.
    pub fn new(semente: u64) -> Self {
        Self {
            rng: DetRng::new(semente),
        }
    }

    /// Ruído branco uniforme em [-1, 1).
    #[inline]
    pub fn branco(&mut self) -> f32 {
        self.rng.next_f32() * 2.0 - 1.0
    }

    /// Uniforme em [0, 1).
    #[inline]
    pub fn uniforme(&mut self) -> f32 {
        self.rng.next_f32()
    }

    /// Uniforme em [lo, hi).
    #[inline]
    pub fn faixa(&mut self, lo: f32, hi: f32) -> f32 {
        self.rng.range_f32(lo, hi)
    }

    /// Uniforme em escala logarítmica entre `lo` e `hi` (ambos > 0); bom para frequências.
    pub fn faixa_log(&mut self, lo: f32, hi: f32) -> f32 {
        let (a, b) = (lo.max(1e-6).ln(), hi.max(1e-6).ln());
        (a + (b - a) * self.uniforme()).exp()
    }

    /// Semente derivada (para um subgerador independente).
    pub fn semente(&mut self) -> u64 {
        self.rng.next_u64()
    }
}

/// Ressonador de dois polos: um modo de vibração. A resposta a um impulso unitário é uma
/// senoide de amplitude 1 que decai 60 dB em `t60` segundos.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ressonador {
    a1: f32,
    a2: f32,
    g: f32,
    y1: f32,
    y2: f32,
}

impl Ressonador {
    /// Novo ressonador afinado.
    pub fn novo(freq: f32, t60: f32, taxa: f32) -> Self {
        let mut r = Self::default();
        r.sintonizar(freq, t60, taxa);
        r
    }

    /// Ajusta frequência (Hz) e tempo de decaimento de 60 dB (s), mantendo o estado.
    pub fn sintonizar(&mut self, freq: f32, t60: f32, taxa: f32) {
        let f = freq.clamp(1.0, taxa * 0.49);
        let r = (-6.907_755 / (t60.max(1e-4) * taxa)).exp();
        let w = TAU * f / taxa;
        self.a1 = 2.0 * r * w.cos();
        self.a2 = -r * r;
        self.g = w.sin();
    }

    /// Processa uma amostra de excitação.
    #[inline]
    pub fn processar(&mut self, x: f32) -> f32 {
        let y = self.g * x + self.a1 * self.y1 + self.a2 * self.y2;
        self.y2 = self.y1;
        self.y1 = y;
        y
    }

    /// Energia aproximada do estado interno (para saber se o modo já silenciou).
    pub fn energia(&self) -> f32 {
        self.y1.abs() + self.y2.abs()
    }

    /// Zera o estado se ele ficou desnormalizado.
    pub fn limpar_desnormais(&mut self) {
        self.y1 = sem_desnormal(self.y1);
        self.y2 = sem_desnormal(self.y2);
    }

    /// Silencia o modo.
    pub fn zerar(&mut self) {
        self.y1 = 0.0;
        self.y2 = 0.0;
    }
}

/// Saídas simultâneas do filtro de estado variável.
#[derive(Clone, Copy, Debug, Default)]
pub struct SaidaSvf {
    /// Passa-baixa.
    pub passa_baixa: f32,
    /// Passa-banda com ganho 1 no centro.
    pub passa_banda: f32,
    /// Passa-alta.
    pub passa_alta: f32,
}

/// Filtro de estado variável (topologia TPT): estável para qualquer frequência e modulável.
#[derive(Clone, Copy, Debug, Default)]
pub struct Svf {
    a1: f32,
    a2: f32,
    a3: f32,
    k: f32,
    ic1: f32,
    ic2: f32,
}

impl Svf {
    /// Novo filtro com corte/centro `freq` (Hz) e fator de qualidade `q`.
    pub fn novo(freq: f32, q: f32, taxa: f32) -> Self {
        let mut f = Self::default();
        f.ajustar(freq, q, taxa);
        f
    }

    /// Ajusta frequência e Q mantendo o estado (sem estalos).
    pub fn ajustar(&mut self, freq: f32, q: f32, taxa: f32) {
        let fc = freq.clamp(5.0, taxa * 0.48);
        let g = (PI * fc / taxa).tan();
        self.k = 1.0 / q.max(0.05);
        self.a1 = 1.0 / (1.0 + g * (g + self.k));
        self.a2 = g * self.a1;
        self.a3 = g * self.a2;
    }

    /// Processa uma amostra e devolve as três saídas.
    #[inline]
    pub fn processar(&mut self, x: f32) -> SaidaSvf {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        SaidaSvf {
            passa_baixa: v2,
            passa_banda: self.k * v1,
            passa_alta: x - self.k * v1 - v2,
        }
    }

    /// Só a saída passa-baixa.
    #[inline]
    pub fn passa_baixa(&mut self, x: f32) -> f32 {
        self.processar(x).passa_baixa
    }

    /// Só a saída passa-banda (ganho 1 no centro).
    #[inline]
    pub fn passa_banda(&mut self, x: f32) -> f32 {
        self.processar(x).passa_banda
    }

    /// Só a saída passa-alta.
    #[inline]
    pub fn passa_alta(&mut self, x: f32) -> f32 {
        self.processar(x).passa_alta
    }

    /// Zera o estado se ficou desnormalizado.
    pub fn limpar_desnormais(&mut self) {
        self.ic1 = sem_desnormal(self.ic1);
        self.ic2 = sem_desnormal(self.ic2);
    }
}

/// Filtro de um polo (passa-baixa suave; passa-alta por diferença).
#[derive(Clone, Copy, Debug, Default)]
pub struct UmPolo {
    a: f32,
    y: f32,
}

impl UmPolo {
    /// Novo filtro com corte `freq` (Hz).
    pub fn novo(freq: f32, taxa: f32) -> Self {
        let mut f = Self::default();
        f.ajustar(freq, taxa);
        f
    }

    /// Ajusta o corte mantendo o estado.
    pub fn ajustar(&mut self, freq: f32, taxa: f32) {
        self.a = 1.0 - (-TAU * freq.clamp(1.0, taxa * 0.49) / taxa).exp();
    }

    /// Passa-baixa.
    #[inline]
    pub fn passa_baixa(&mut self, x: f32) -> f32 {
        self.y += self.a * (x - self.y);
        self.y
    }

    /// Passa-alta (entrada menos o passa-baixa).
    #[inline]
    pub fn passa_alta(&mut self, x: f32) -> f32 {
        x - self.passa_baixa(x)
    }

    /// Último valor de saída do passa-baixa.
    pub fn valor(&self) -> f32 {
        self.y
    }

    /// Força o estado (ex.: para começar já no valor-alvo).
    pub fn definir(&mut self, y: f32) {
        self.y = y;
    }

    /// Zera o estado se ficou desnormalizado.
    pub fn limpar_desnormais(&mut self) {
        self.y = sem_desnormal(self.y);
    }
}

/// Valor que segue um alvo com suavização exponencial (parâmetros sem degraus).
#[derive(Clone, Copy, Debug, Default)]
pub struct Suave {
    /// Valor atual.
    pub atual: f32,
    /// Valor-alvo.
    pub alvo: f32,
    coef: f32,
}

impl Suave {
    /// Novo valor suavizado com constante de tempo `tau_s`, começando em `inicial`.
    pub fn novo(inicial: f32, tau_s: f32, taxa: f32) -> Self {
        Self {
            atual: inicial,
            alvo: inicial,
            coef: coef_tempo(tau_s, taxa),
        }
    }

    /// Avança uma amostra e devolve o valor.
    #[inline]
    pub fn proximo(&mut self) -> f32 {
        self.atual += (self.alvo - self.atual) * self.coef;
        self.atual
    }

    /// Avança `n` amostras de uma vez (aproximação exata do decaimento exponencial).
    pub fn avancar(&mut self, n: usize) -> f32 {
        let fator = (1.0 - self.coef).powi(n as i32);
        self.atual = self.alvo + (self.atual - self.alvo) * fator;
        self.atual
    }
}
