//! Sons sintetizados por nome, sem arquivo: efeitos de jogo ([`gerar`]) e trilhas curtas em laço
//! ([`musica()`]).
//!
//! Tudo é determinístico: o mesmo nome, taxa e semente dão exatamente as mesmas amostras. Aqui se
//! aloca à vontade; gere fora da thread de áudio e guarde o buffer.
//!
//! Efeitos saem em mono (para receber posição no mundo), com pico de 0,8. Os contínuos
//! ([`continua`]: `motor`, `agua`, `fogo`, `vapor`) emendam o fim no começo sem estalo; para
//! tocá-los uma vez só, use rampas em [`crate::PedidoSom::entrada_s`] e
//! [`crate::PedidoSom::saida_s`].

mod musica;

pub use musica::{andamento, musica};

use crate::buffer::SampleBuffer;
use crate::dsp::{BLOCO, Ruido, Svf, UmPolo};
use crate::engine::hash_nome;
use crate::evento::{CategoriaMaterial as Mat, normalizar};
use crate::sintese::{Corrente, Fogo, Impacto, Passo, Quebra, Respingo};
use std::f32::consts::{FRAC_PI_2, TAU};

/// Taxas de amostragem aceitas pelas receitas, Hz.
const TAXAS: std::ops::RangeInclusive<u32> = 8_000..=384_000;
/// Pico dos efeitos prontos.
const PICO: f32 = 0.8;

const NOMES: &[&str] = &[
    "tiro",
    "tiro_pesado",
    "disparo_arco",
    "espada",
    "escudo",
    "esquiva",
    "turbo",
    "soco",
    "acerto",
    "ferido",
    "morte",
    "explosao",
    "recarga",
    "vazia",
    "coleta",
    "moeda",
    "porta",
    "botao",
    "alavanca",
    "confirmar",
    "cancelar",
    "erro",
    "vitoria",
    "derrota",
    "bipe",
    "largada",
    "pulo",
    "pouso",
    "agua",
    "fogo",
    "vapor",
    "construir",
    "comer",
    "beber",
    "motor",
];

/// Nomes de todas as receitas de efeito.
pub fn nomes() -> &'static [&'static str] {
    NOMES
}

/// Se a receita é um som contínuo, feito para tocar em laço.
pub fn continua(nome: &str) -> bool {
    matches!(
        normalizar(nome).as_str(),
        "motor" | "agua" | "fogo" | "vapor"
    )
}

/// Sintetiza o efeito `nome` (com ou sem acento e maiúsculas) na `taxa` dada, em Hz. `None` se a
/// receita não existe ou a taxa fica fora de 8 a 384 kHz.
pub fn gerar(nome: &str, taxa: u32, semente: u64) -> Option<SampleBuffer> {
    let nome = normalizar(nome);
    if !TAXAS.contains(&taxa) || !NOMES.contains(&nome.as_str()) {
        return None;
    }
    let mut t = Tela::nova(taxa, semente ^ hash_nome(&nome));
    match nome.as_str() {
        "tiro" => {
            t.chiado(
                0.0,
                0.03,
                Filtro::Alta,
                (1800.0, 900.0),
                0.9,
                Env(0.0003, 0.006),
            );
            t.chiado(
                0.0,
                0.25,
                Filtro::Baixa,
                (5200.0, 500.0),
                1.0,
                Env(0.0005, 0.045),
            );
            t.tom(0.0, 0.16, (170.0, 48.0), Onda::Seno, 0.9, Env(0.001, 0.05));
            t.chiado(
                0.02,
                0.45,
                Filtro::Banda,
                (900.0, 300.0),
                0.25,
                Env(0.02, 0.12),
            );
            t.saturar(2.2);
        }
        "tiro_pesado" => {
            t.chiado(
                0.0,
                0.04,
                Filtro::Alta,
                (1400.0, 600.0),
                0.8,
                Env(0.0003, 0.01),
            );
            t.chiado(
                0.0,
                0.6,
                Filtro::Baixa,
                (3800.0, 180.0),
                1.2,
                Env(0.0008, 0.1),
            );
            t.tom(0.0, 0.4, (120.0, 32.0), Onda::Seno, 1.2, Env(0.002, 0.13));
            t.chiado(
                0.04,
                0.95,
                Filtro::Banda,
                (500.0, 160.0),
                0.4,
                Env(0.04, 0.26),
            );
            t.saturar(2.8);
        }
        "disparo_arco" => {
            t.tom(
                0.0,
                0.32,
                (196.0, 172.0),
                Onda::Triangulo,
                0.7,
                Env(0.001, 0.07),
            );
            t.tom(
                0.0,
                0.2,
                (591.0, 520.0),
                Onda::Seno,
                0.25,
                Env(0.001, 0.035),
            );
            t.impacto(0.0, Mat::Madeira, 0.6, 0.6, 0.5);
            t.chiado(
                0.02,
                0.24,
                Filtro::Banda,
                (900.0, 2600.0),
                0.5,
                Env(0.03, 0.07),
            );
        }
        "espada" => {
            t.chiado(
                0.0,
                0.26,
                Filtro::Banda,
                (700.0, 3800.0),
                0.9,
                Env(0.08, 0.06),
            );
            t.impacto(0.09, Mat::Metal, 0.4, 0.35, 0.4);
        }
        "escudo" => {
            t.impacto(0.0, Mat::Metal, 2.5, 1.0, 1.0);
            t.impacto(0.004, Mat::Generico, 2.0, 0.7, 0.6);
        }
        "esquiva" => {
            t.chiado(
                0.0,
                0.28,
                Filtro::Banda,
                (350.0, 1500.0),
                0.8,
                Env(0.07, 0.08),
            );
        }
        "turbo" => {
            t.chiado(
                0.0,
                0.9,
                Filtro::Banda,
                (300.0, 4200.0),
                0.9,
                Env(0.12, 0.35),
            );
        }
        "soco" => {
            t.chiado(
                0.0,
                0.07,
                Filtro::Banda,
                (500.0, 1400.0),
                0.3,
                Env(0.04, 0.02),
            );
            t.impacto(0.05, Mat::Carne, 6.0, 1.2, 1.0);
            t.tom(
                0.05,
                0.16,
                (130.0, 52.0),
                Onda::Seno,
                0.8,
                Env(0.002, 0.045),
            );
            t.saturar(1.6);
        }
        "acerto" => {
            t.impacto(0.0, Mat::Carne, 4.0, 1.0, 1.0);
            t.impacto(0.0, Mat::Generico, 1.5, 0.4, 0.6);
            t.chiado(
                0.0,
                0.06,
                Filtro::Alta,
                (2500.0, 1500.0),
                0.3,
                Env(0.0005, 0.012),
            );
        }
        "ferido" => {
            t.voz(
                0.0,
                0.3,
                (215.0, 135.0),
                &[(720.0, 1.0), (1250.0, 0.6), (2600.0, 0.25)],
                1.0,
            );
        }
        "morte" => {
            t.voz(
                0.0,
                0.85,
                (190.0, 72.0),
                &[(650.0, 1.0), (1080.0, 0.55), (2400.0, 0.2)],
                1.0,
            );
            t.impacto(0.75, Mat::Terra, 9.0, 1.4, 1.0);
        }
        "explosao" => {
            t.chiado(
                0.0,
                0.05,
                Filtro::Alta,
                (1200.0, 500.0),
                0.7,
                Env(0.0005, 0.015),
            );
            t.chiado(
                0.0,
                1.9,
                Filtro::Baixa,
                (3500.0, 110.0),
                1.5,
                Env(0.002, 0.42),
            );
            t.tom(0.0, 1.0, (95.0, 26.0), Onda::Seno, 1.3, Env(0.004, 0.3));
            let (s, taxa) = (t.ruido.semente(), t.taxa);
            let mut q = Quebra::novo(Mat::Pedra, s, taxa);
            t.gerador(0.12, 0.35, 1.8, |b| q.render(b));
            t.saturar(3.0);
        }
        "recarga" => {
            t.impacto(0.0, Mat::Metal, 0.5, 0.06, 0.7);
            t.chiado(
                0.06,
                0.16,
                Filtro::Banda,
                (1800.0, 3200.0),
                0.2,
                Env(0.03, 0.06),
            );
            t.impacto(0.24, Mat::Metal, 0.9, 0.07, 0.8);
            t.impacto(0.26, Mat::Madeira, 0.8, 0.5, 0.5);
            t.impacto(0.52, Mat::Metal, 1.6, 0.09, 1.0);
            t.impacto(0.58, Mat::Metal, 1.0, 0.05, 0.7);
        }
        "vazia" => {
            t.impacto(0.0, Mat::Metal, 0.3, 0.04, 1.0);
            t.impacto(0.035, Mat::Metal, 0.15, 0.03, 0.5);
        }
        "coleta" => {
            t.sino(0.0, 0.25, 880.0, 0.7);
            t.sino(0.07, 0.4, 1318.5, 0.9);
        }
        "moeda" => {
            t.tom(
                0.0,
                0.08,
                (987.8, 987.8),
                Onda::Quadrada,
                0.5,
                Env(0.002, 0.2),
            );
            t.tom(
                0.08,
                0.42,
                (1318.5, 1318.5),
                Onda::Quadrada,
                0.5,
                Env(0.002, 0.12),
            );
            t.sino(0.08, 0.4, 2637.0, 0.3);
        }
        "porta" => {
            // Rangido: atrito que gruda e solta, com o tom subindo e descendo.
            let f = t.ruido.faixa(0.9, 1.1);
            t.voz(
                0.0,
                0.28,
                (62.0 * f, 118.0 * f),
                &[(900.0, 1.0), (1900.0, 0.8)],
                0.5,
            );
            t.voz(
                0.26,
                0.3,
                (112.0 * f, 70.0 * f),
                &[(820.0, 1.0), (1700.0, 0.8)],
                0.45,
            );
            t.impacto(0.6, Mat::Madeira, 9.0, 1.3, 1.0);
            t.impacto(0.63, Mat::Metal, 0.4, 0.05, 0.4);
        }
        "botao" => {
            t.impacto(0.0, Mat::Generico, 0.4, 0.25, 0.8);
            t.tom(
                0.005,
                0.05,
                (1250.0, 1150.0),
                Onda::Seno,
                0.3,
                Env(0.002, 0.015),
            );
            t.impacto(0.07, Mat::Generico, 0.15, 0.2, 0.4);
        }
        "alavanca" => {
            for k in 0..4 {
                t.impacto(0.05 * k as f32, Mat::Metal, 0.2, 0.03, 0.4);
            }
            t.impacto(0.24, Mat::Metal, 3.0, 0.15, 1.0);
            t.impacto(0.24, Mat::Madeira, 4.0, 1.0, 0.8);
        }
        "confirmar" => {
            t.sino(0.0, 0.16, 659.3, 0.8);
            t.sino(0.08, 0.3, 987.8, 0.9);
        }
        "cancelar" => {
            t.sino(0.0, 0.16, 659.3, 0.8);
            t.sino(0.08, 0.28, 440.0, 0.9);
        }
        "erro" => {
            t.tom(
                0.0,
                0.13,
                (208.0, 208.0),
                Onda::Quadrada,
                0.6,
                Env(0.004, 0.3),
            );
            t.tom(
                0.17,
                0.2,
                (165.0, 165.0),
                Onda::Quadrada,
                0.6,
                Env(0.004, 0.3),
            );
        }
        "vitoria" => {
            for (k, f) in [523.3, 659.3, 784.0].into_iter().enumerate() {
                t.metais(0.13 * k as f32, 0.16, f, 0.6);
            }
            for f in [523.3, 659.3, 784.0, 1046.5] {
                t.metais(0.39, 1.0, f, 0.45);
            }
            t.sino(0.39, 1.2, 2093.0, 0.2);
        }
        "derrota" => {
            for (k, f) in [392.0, 370.0, 349.2].into_iter().enumerate() {
                t.metais(0.28 * k as f32, 0.3, f, 0.6);
            }
            for f in [164.8, 246.9, 329.6] {
                t.metais(0.84, 1.1, f, 0.5);
            }
        }
        "bipe" => t.tom(0.0, 0.14, (880.0, 880.0), Onda::Seno, 1.0, Env(0.004, 1.0)),
        "largada" => {
            t.tom(0.0, 0.7, (1760.0, 1760.0), Onda::Seno, 1.0, Env(0.004, 0.6));
            t.tom(
                0.0,
                0.7,
                (880.0, 880.0),
                Onda::Quadrada,
                0.35,
                Env(0.004, 0.6),
            );
        }
        "pulo" => {
            t.tom(
                0.0,
                0.2,
                (240.0, 560.0),
                Onda::Triangulo,
                0.6,
                Env(0.01, 0.09),
            );
            t.chiado(
                0.0,
                0.18,
                Filtro::Banda,
                (600.0, 1700.0),
                0.4,
                Env(0.03, 0.05),
            );
        }
        "pouso" => {
            let (s, taxa) = (t.ruido.semente(), t.taxa);
            let mut p = Passo::novo(Mat::Terra, 1.0, s, taxa);
            t.gerador(0.0, 1.0, 0.6, |b| p.render(b));
            t.tom(0.0, 0.15, (105.0, 48.0), Onda::Seno, 0.7, Env(0.002, 0.04));
        }
        "construir" => {
            for (k, forca) in [4.0, 5.0, 7.0].into_iter().enumerate() {
                let ini = 0.24 * k as f32;
                t.impacto(ini, Mat::Madeira, forca, 1.0, 1.0);
                t.impacto(ini, Mat::Metal, 0.5, 0.05, 0.45);
            }
        }
        "comer" => {
            for k in 0..3 {
                let ini = 0.23 * k as f32;
                t.mordida(ini, 0.13);
                t.impacto(ini + 0.1, Mat::Carne, 0.5, 0.8, 0.35);
            }
        }
        "beber" => {
            for k in 0..3 {
                let ini = 0.3 * k as f32;
                let f = t.ruido.faixa(0.9, 1.1);
                t.tom(
                    ini,
                    0.12,
                    (230.0 * f, 560.0 * f),
                    Onda::Seno,
                    0.9,
                    Env(0.015, 0.05),
                );
                t.chiado(
                    ini,
                    0.14,
                    Filtro::Baixa,
                    (500.0, 1100.0),
                    0.25,
                    Env(0.03, 0.05),
                );
            }
            let (s, taxa) = (t.ruido.semente(), t.taxa);
            let mut r = Respingo::novo(0.6, 0.6, s, taxa);
            t.gerador(0.05, 0.4, 0.8, |b| r.render(b));
        }
        "agua" => {
            let s = t.ruido.semente();
            let mut g = Corrente::novo(0.7, s, t.taxa);
            t.laco(3.0, 2.5, |b| {
                g.render(b);
            });
        }
        "fogo" => {
            let s = t.ruido.semente();
            let mut g = Fogo::novo(0.7, s, t.taxa);
            t.laco(4.0, 2.5, |b| {
                g.render(b);
            });
        }
        "vapor" => {
            let taxa = t.taxa;
            let mut r = Ruido::new(t.ruido.semente());
            let mut banda = Svf::novo(5200.0, 0.7, taxa);
            let mut corpo = Svf::novo(1500.0, 0.8, taxa);
            let mut tremor = UmPolo::novo(6.0, taxa);
            t.laco(2.0, 0.5, |b| {
                for s in b.iter_mut() {
                    let g = 1.0 + 4.0 * tremor.passa_baixa(r.branco());
                    let x = r.branco();
                    *s = (banda.passa_banda(x) + 0.35 * corpo.passa_banda(x)) * g;
                }
            });
        }
        "motor" => t.motor(),
        _ => return None,
    }
    t.pronta()
}

#[derive(Clone, Copy)]
enum Onda {
    Seno,
    Triangulo,
    /// Quadrada de cantos arredondados (menos serrilhado nos agudos).
    Quadrada,
}

#[derive(Clone, Copy)]
enum Filtro {
    Baixa,
    Banda,
    Alta,
}

/// Envelope: ataque linear e queda exponencial, em segundos (ataque, constante de queda).
#[derive(Clone, Copy)]
struct Env(f32, f32);

impl Env {
    /// Valor no instante `t` de um trecho de `dur` segundos (4 ms finais em rampa).
    fn em(self, t: f32, dur: f32) -> f32 {
        let sobe = (t / self.0.max(1e-5)).min(1.0);
        let desce = (-(t - self.0).max(0.0) / self.1.max(1e-5)).exp();
        let fim = ((dur - t) / 0.004).clamp(0.0, 1.0);
        sobe * desce * fim
    }
}

/// Som em construção: camadas somadas em qualquer ponto do tempo.
struct Tela {
    taxa: f32,
    taxa_hz: u32,
    dados: Vec<f32>,
    ruido: Ruido,
    /// Emendado em laço: sem rampas nas pontas.
    em_laco: bool,
}

impl Tela {
    fn nova(taxa: u32, semente: u64) -> Self {
        Self {
            taxa: taxa as f32,
            taxa_hz: taxa,
            dados: Vec::new(),
            ruido: Ruido::new(semente),
            em_laco: false,
        }
    }

    /// Trecho de `dur` segundos a partir de `ini`, alongando o som se preciso.
    fn trecho(&mut self, ini: f32, dur: f32) -> std::ops::Range<usize> {
        let a = (ini * self.taxa) as usize;
        let b = a + ((dur * self.taxa) as usize).max(1);
        if self.dados.len() < b {
            self.dados.resize(b, 0.0);
        }
        a..b
    }

    /// Oscilador com a frequência deslizando de `f.0` a `f.1`.
    fn tom(&mut self, ini: f32, dur: f32, f: (f32, f32), onda: Onda, ganho: f32, env: Env) {
        let faixa = self.trecho(ini, dur);
        let n = faixa.len() as f32;
        let passo = (f.1 / f.0).powf(1.0 / n);
        let (mut freq, mut fase) = (f.0, 0.0f32);
        let taxa = self.taxa;
        for (i, s) in self.dados[faixa].iter_mut().enumerate() {
            let seno = (fase * TAU).sin();
            let v = match onda {
                Onda::Seno => seno,
                Onda::Triangulo => seno.asin() / FRAC_PI_2,
                Onda::Quadrada => (3.0 * seno).tanh(),
            };
            *s += v * ganho * env.em(i as f32 / taxa, dur);
            fase = (fase + freq.min(0.45 * taxa) / taxa).fract();
            freq *= passo;
        }
    }

    /// Ruído filtrado com o corte (ou centro) deslizando de `f.0` a `f.1`.
    fn chiado(&mut self, ini: f32, dur: f32, tipo: Filtro, f: (f32, f32), ganho: f32, env: Env) {
        let faixa = self.trecho(ini, dur);
        let n = faixa.len() as f32;
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut filtro = Svf::novo(f.0, 0.9, taxa);
        for (i, s) in self.dados[faixa].iter_mut().enumerate() {
            if i % 16 == 0 {
                filtro.ajustar(f.0 * (f.1 / f.0).powf(i as f32 / n), 0.9, taxa);
            }
            let x = filtro.processar(r.branco());
            let v = match tipo {
                Filtro::Baixa => x.passa_baixa,
                Filtro::Banda => x.passa_banda,
                Filtro::Alta => x.passa_alta,
            };
            *s += v * ganho * env.em(i as f32 / taxa, dur);
        }
    }

    /// Soma a saída de um gerador de bloco até ele acabar (no máximo `max_s` segundos).
    fn gerador(&mut self, ini: f32, ganho: f32, max_s: f32, mut g: impl FnMut(&mut [f32]) -> bool) {
        let inicio = (ini * self.taxa) as usize;
        let max = (max_s * self.taxa) as usize;
        let rampa = (0.01 * self.taxa).max(1.0);
        let mut bloco = [0.0f32; BLOCO];
        let mut feito = 0;
        while feito < max {
            let n = BLOCO.min(max - feito);
            let vivo = g(&mut bloco[..n]);
            let a = inicio + feito;
            if self.dados.len() < a + n {
                self.dados.resize(a + n, 0.0);
            }
            for (i, (s, v)) in self.dados[a..a + n].iter_mut().zip(&bloco).enumerate() {
                let fim = ((max - feito - i) as f32 / rampa).min(1.0);
                *s += v * ganho * fim;
            }
            feito += n;
            if !vivo {
                break;
            }
        }
    }

    fn impacto(&mut self, ini: f32, cat: Mat, impulso: f32, escala_t60: f32, ganho: f32) {
        let s = self.ruido.semente();
        let mut g = Impacto::novo(cat, impulso, escala_t60, 1.0, s, self.taxa);
        self.gerador(ini, ganho, 2.0, |b| g.render(b));
    }

    /// Fonte pulsante (voz, rangido) por formantes `(Hz, ganho)`.
    fn voz(&mut self, ini: f32, dur: f32, f: (f32, f32), formantes: &[(f32, f32)], ganho: f32) {
        let faixa = self.trecho(ini, dur);
        let n = faixa.len() as f32;
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut filtros: Vec<(Svf, f32)> = formantes
            .iter()
            .map(|(f, g)| (Svf::novo(*f, 5.0, taxa), *g))
            .collect();
        let (mut fase, mut tremor) = (0.0f32, UmPolo::novo(18.0, taxa));
        for (i, s) in self.dados[faixa].iter_mut().enumerate() {
            let x = i as f32 / n;
            let freq = f.0 * (f.1 / f.0).powf(x) * (1.0 + 1.5 * tremor.passa_baixa(r.branco()));
            fase = (fase + freq.clamp(1.0, 0.2 * taxa) / taxa).fract();
            // Pulso glotal: dente de serra suavizado por um seno, mais um pouco de sopro.
            let fonte = (1.0 - 2.0 * fase) * (fase * 40.0).min(1.0) + 0.12 * r.branco();
            let env = (x / 0.12).min(1.0) * ((1.0 - x) / 0.4).min(1.0);
            let v: f32 = filtros
                .iter_mut()
                .map(|(filtro, g)| filtro.passa_banda(fonte) * *g)
                .sum();
            *s += v * env * ganho;
        }
    }

    /// Nota limpa com parciais que somem antes da fundamental.
    fn sino(&mut self, ini: f32, dur: f32, f: f32, ganho: f32) {
        for (m, g) in [(1.0, 0.75), (2.0, 0.2), (3.01, 0.08)] {
            let env = Env(0.002, 0.3 * dur / m);
            self.tom(ini, dur, (f * m, f * m), Onda::Seno, g * ganho, env);
        }
    }

    /// Nota sustentada de metais.
    fn metais(&mut self, ini: f32, dur: f32, f: f32, ganho: f32) {
        for m in 1..=6 {
            let fm = f * m as f32;
            let env = Env(0.012 + 0.006 * m as f32, dur * 0.9 / (m as f32).sqrt());
            self.tom(ini, dur, (fm, fm), Onda::Seno, 0.5 * ganho / m as f32, env);
        }
    }

    /// Mordida: ruído picotado.
    fn mordida(&mut self, ini: f32, dur: f32) {
        let faixa = self.trecho(ini, dur);
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut filtro = Svf::novo(1900.0, 0.9, taxa);
        let mut suave = UmPolo::novo(1200.0, taxa);
        let (mut porta, mut resta) = (0.0, 0usize);
        for (i, s) in self.dados[faixa].iter_mut().enumerate() {
            if resta == 0 {
                porta = if r.uniforme() < 0.5 {
                    r.uniforme()
                } else {
                    0.0
                };
                resta = (r.faixa(0.002, 0.009) * taxa) as usize + 1;
            }
            resta -= 1;
            let g = suave.passa_baixa(porta);
            *s += filtro.passa_banda(r.branco()) * g * Env(0.006, 0.07).em(i as f32 / taxa, dur);
        }
    }

    /// Som contínuo: descarta o aquecimento e emenda o fim no começo por crossfade.
    fn laco(&mut self, dur: f32, aquecer: f32, mut g: impl FnMut(&mut [f32])) {
        let n = (dur * self.taxa) as usize;
        let cruza = (0.25 * self.taxa) as usize;
        let descarte = (aquecer * self.taxa) as usize;
        let mut bruto = vec![0.0f32; descarte + n + cruza];
        for b in bruto.chunks_mut(BLOCO) {
            g(b);
        }
        self.dados = emendar(&bruto[descarte..], n);
        self.em_laco = true;
    }

    /// Motor a combustão em regime: harmônicos da queima com ciclos inteiros no laço, mais ruído
    /// de admissão pulsando junto.
    fn motor(&mut self) {
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut filtro = Svf::novo(700.0, 0.8, taxa);
        self.laco(2.0, 0.2, |b| {
            for s in b.iter_mut() {
                *s = filtro.passa_baixa(r.branco()) * 0.5;
            }
        });
        let n = self.dados.len() as u64;
        // Ciclos por laço de 2 s: queima a 44 Hz e a meia ordem (22 Hz) que dá o "ronco".
        const QUEIMA: u64 = 88;
        let mut parciais: Vec<(u64, f32, f32)> = Vec::new();
        for h in 1..=18u64 {
            let meia_ordem = h % 2 == 1;
            let ciclos = QUEIMA / 2 * h;
            if ciclos as f32 / 2.0 > 0.45 * taxa {
                break;
            }
            let g = if meia_ordem { 0.35 } else { 1.0 } / (0.5 * h as f32).max(0.7).powf(0.85);
            parciais.push((ciclos, g, self.ruido.uniforme()));
        }
        let fase = |i: usize, ciclos: u64| (i as u64 * ciclos % n) as f32 / n as f32;
        for (i, s) in self.dados.iter_mut().enumerate() {
            let pulso = 0.6 + 0.4 * (fase(i, QUEIMA) * TAU).cos();
            let tons: f32 = parciais
                .iter()
                .map(|(c, g, f0)| ((fase(i, *c) + f0) * TAU).sin() * g)
                .sum();
            *s = (0.45 * tons).tanh() + *s * pulso;
        }
    }

    fn pico(&self) -> f32 {
        self.dados.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    /// Satura suavemente (mais corpo no mesmo pico).
    fn saturar(&mut self, forca: f32) {
        let pico = self.pico().max(1e-9);
        for s in &mut self.dados {
            *s = (*s / pico * forca).tanh();
        }
    }

    /// Tira o nível contínuo, amacia as pontas (fora dos laços) e normaliza.
    fn pronta(mut self) -> Option<SampleBuffer> {
        if !self.em_laco {
            let mut grave = UmPolo::novo(18.0, self.taxa);
            for s in &mut self.dados {
                *s = grave.passa_alta(*s);
            }
            let n = self.dados.len();
            let fim = ((0.005 * self.taxa) as usize).clamp(1, n.max(1));
            for (k, s) in self.dados.iter_mut().rev().take(fim).enumerate() {
                *s *= k as f32 / fim as f32;
            }
        }
        let ganho = PICO / self.pico().max(1e-9);
        for s in &mut self.dados {
            *s *= ganho;
        }
        SampleBuffer::mono(self.taxa_hz, self.dados).ok()
    }
}

/// Laço de `n` amostras a partir de um sinal um pouco maior: o excesso (que continua o fim) cruza
/// em potência constante com o começo.
fn emendar(bruto: &[f32], n: usize) -> Vec<f32> {
    let cruza = bruto.len().saturating_sub(n).min(n);
    let mut v = bruto[..n].to_vec();
    for i in 0..cruza {
        let a = i as f32 / cruza as f32 * FRAC_PI_2;
        v[i] = bruto[n + i] * a.cos() + bruto[i] * a.sin();
    }
    v
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::analise::medir;

    const TAXA: u32 = 22_050;

    #[test]
    fn todas_as_receitas_soam_e_sao_deterministicas() {
        for nome in nomes() {
            let a = gerar(nome, TAXA, 1).expect(nome);
            let e = medir(a.dados());
            assert!(a.dados().iter().all(|s| s.is_finite()), "{nome}");
            assert!((e.pico - PICO).abs() < 1e-3, "{nome}: pico {}", e.pico);
            assert!(e.rms > 0.01, "{nome}: RMS {}", e.rms);
            assert!((0.03..6.0).contains(&a.duracao_s()), "{nome}");
            assert_eq!(a, gerar(nome, TAXA, 1).expect(nome), "{nome}");
        }
    }

    #[test]
    fn semente_muda_os_sons_com_ruido() {
        assert_ne!(gerar("tiro", TAXA, 1), gerar("tiro", TAXA, 2));
    }

    #[test]
    fn nome_ou_taxa_invalidos() {
        assert!(gerar("nao_existe", TAXA, 1).is_none());
        assert!(gerar("tiro", 0, 1).is_none());
        assert_eq!(gerar(" Explosão ", TAXA, 1), gerar("explosao", TAXA, 1));
    }

    #[test]
    fn continuos_emendam_e_os_demais_terminam_em_silencio() {
        for nome in nomes() {
            let b = gerar(nome, 48_000, 3).expect(nome);
            let d = b.dados();
            let fim = d[d.len() - 1];
            if continua(nome) {
                // O salto na emenda não passa do maior salto normal do próprio som.
                let normal = d.windows(2).fold(0.0f32, |m, p| m.max((p[0] - p[1]).abs()));
                assert!((fim - d[0]).abs() <= normal, "{nome}: emenda");
            } else {
                assert!(fim.abs() < 0.01, "{nome}: termina em {fim}");
                assert!(d[0].abs() < 0.3, "{nome}: começa em {}", d[0]);
            }
        }
    }
}
