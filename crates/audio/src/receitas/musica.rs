//! Trilhas curtas em laço, uma por estado musical, para projetos sem regras de música.
//!
//! As notas são somadas de forma circular (a cauda do fim cai no começo), então o laço não tem
//! emenda.

use crate::buffer::SampleBuffer;
use crate::dsp::{Ruido, Svf, pan_potencia_constante};
use crate::musica::EstadoMusica;
use std::f64::consts::TAU;

/// Pico das trilhas prontas.
const PICO: f32 = 0.6;

/// Andamento da trilha do estado: batidas por minuto e batidas por compasso (`None` para o
/// silêncio).
pub fn andamento(estado: EstadoMusica) -> Option<(f32, u32)> {
    match estado {
        EstadoMusica::Silencio | EstadoMusica::Menu => None,
        EstadoMusica::Exploracao => Some((84.0, 4)),
        EstadoMusica::Perigo => Some((96.0, 4)),
        EstadoMusica::Combate => Some((144.0, 4)),
        EstadoMusica::Vitoria => Some((116.0, 4)),
        EstadoMusica::Derrota => Some((66.0, 4)),
    }
}

/// Sintetiza a trilha do estado, em estéreo e com compassos inteiros para tocar em laço. `None`
/// para o silêncio ou para taxas fora de 8 a 384 kHz.
pub fn musica(estado: EstadoMusica, taxa: u32, semente: u64) -> Option<SampleBuffer> {
    let (bpm, batidas) = andamento(estado)?;
    if !super::TAXAS.contains(&taxa) {
        return None;
    }
    let compassos = if estado == EstadoMusica::Combate {
        8
    } else {
        4
    };
    let mut f = Faixa::nova(taxa, bpm, compassos * batidas, semente);
    match estado {
        EstadoMusica::Silencio | EstadoMusica::Menu => return None,
        EstadoMusica::Exploracao => exploracao(&mut f),
        EstadoMusica::Perigo => perigo(&mut f),
        EstadoMusica::Combate => combate(&mut f),
        EstadoMusica::Vitoria => vitoria(&mut f),
        EstadoMusica::Derrota => derrota(&mut f),
    }
    f.pronta(taxa)
}

/// Colchão largo, arpejo espaçado e baixo leve em Ré menor.
fn exploracao(f: &mut Faixa) {
    let acordes: [[f32; 4]; 4] = [
        [50.0, 57.0, 60.0, 65.0],
        [46.0, 58.0, 62.0, 65.0],
        [41.0, 57.0, 60.0, 67.0],
        [48.0, 55.0, 62.0, 64.0],
    ];
    for (c, ac) in acordes.iter().enumerate() {
        let b = c as f32 * 4.0;
        for (k, n) in ac.iter().enumerate() {
            f.nota(b, 4.2, *n, Timbre::Colchao, -0.5 + 0.33 * k as f32, 0.16);
        }
        f.nota(b, 2.5, ac[0] - 12.0, Timbre::Baixo, 0.0, 0.3);
        for k in 0..8 {
            // Nem toda colcheia toca: respira e varia com a semente.
            if k % 4 == 0 || f.ruido.uniforme() < 0.55 {
                let n = ac[1 + (f.ruido.uniforme() * 3.0) as usize % 3] + 12.0;
                let pan = f.ruido.faixa(-0.6, 0.6);
                f.nota(b + 0.5 * k as f32, 1.5, n, Timbre::Corda, pan, 0.2);
            }
        }
    }
    f.eco(0.75, 0.45, 0.4);
}

/// Pedal grave, segunda menor insistente e pulso de coração.
fn perigo(f: &mut Faixa) {
    for c in 0..4 {
        let b = c as f32 * 4.0;
        f.nota(b, 4.3, 38.0, Timbre::Colchao, 0.0, 0.3);
        f.nota(b, 4.3, 45.0, Timbre::Colchao, -0.4, 0.12);
        f.nota(b + 2.0, 2.2, 51.0, Timbre::Colchao, 0.4, 0.14);
        for k in 0..8 {
            let n = if k % 2 == 0 { 38.0 } else { 39.0 };
            f.nota(b + 0.5 * k as f32, 0.4, n, Timbre::Baixo, 0.0, 0.22);
        }
        for p in [0.0, 0.35, 2.0, 2.35] {
            f.bumbo(b + p, 0.45);
        }
        let quando = b + 1.0 + (f.ruido.uniforme() * 4.0).floor() * 0.5;
        let alta = [74.0, 75.0, 80.0][(f.ruido.uniforme() * 3.0) as usize % 3];
        f.nota(quando, 1.5, alta, Timbre::Corda, 0.5, 0.14);
    }
    f.eco(1.5, 0.5, 0.45);
}

/// Bateria cheia, baixo em semicolcheias e ataques de metais em Mi menor.
fn combate(f: &mut Faixa) {
    let raizes = [40.0, 40.0, 43.0, 45.0, 40.0, 40.0, 48.0, 47.0];
    for (c, raiz) in raizes.into_iter().enumerate() {
        let b = c as f32 * 4.0;
        for k in 0..8 {
            let t = b + 0.5 * k as f32;
            let salto = [0.0, 0.0, 12.0, 0.0, 7.0, 0.0, 12.0, 10.0][k];
            f.nota(t, 0.45, raiz - 12.0 + salto, Timbre::Baixo, 0.0, 0.42);
            f.chimbal(t, if k % 2 == 0 { 0.10 } else { 0.16 });
        }
        for p in [0.0, 1.5, 2.0, 3.25] {
            f.bumbo(b + p, 0.8);
        }
        f.caixa(b + 1.0, 0.5);
        f.caixa(b + 3.0, 0.5);
        if c % 4 == 3 {
            // Virada no fim de cada frase.
            for k in 0..4 {
                f.caixa(b + 3.0 + 0.25 * k as f32, 0.25 + 0.08 * k as f32);
            }
        }
        for (p, dur) in [(0.0, 0.6), (2.5, 0.4)] {
            for (n, pan) in [(12.0, -0.4), (19.0, 0.4), (24.0, 0.0)] {
                f.nota(b + p, dur, raiz + n, Timbre::Metal, pan, 0.16);
            }
        }
    }
    f.eco(0.75, 0.25, 0.2);
}

/// Fanfarra em Dó maior.
fn vitoria(f: &mut Faixa) {
    let acordes: [[f32; 3]; 4] = [
        [60.0, 64.0, 67.0],
        [60.0, 65.0, 69.0],
        [59.0, 62.0, 67.0],
        [60.0, 64.0, 67.0],
    ];
    let melodia: [&[(f32, f32, f32)]; 4] = [
        &[
            (0.0, 0.5, 72.0),
            (0.5, 0.5, 76.0),
            (1.0, 1.0, 79.0),
            (2.5, 1.2, 76.0),
        ],
        &[(0.0, 1.0, 77.0), (1.0, 1.0, 81.0), (2.0, 1.8, 84.0)],
        &[
            (0.0, 0.5, 83.0),
            (0.5, 0.5, 81.0),
            (1.0, 1.0, 79.0),
            (2.5, 1.2, 74.0),
        ],
        &[(0.0, 2.5, 79.0), (3.0, 0.9, 72.0)],
    ];
    for (c, (ac, mel)) in acordes.iter().zip(melodia).enumerate() {
        let b = c as f32 * 4.0;
        for (n, pan) in ac.iter().zip([-0.5, 0.0, 0.5]) {
            f.nota(b, 3.6, *n, Timbre::Metal, pan, 0.14);
            f.nota(b, 4.0, *n, Timbre::Colchao, -pan, 0.12);
        }
        f.nota(b, 1.8, ac[0] - 24.0, Timbre::Baixo, 0.0, 0.35);
        f.nota(b + 2.0, 1.8, ac[0] - 24.0, Timbre::Baixo, 0.0, 0.3);
        for (t, dur, n) in mel {
            f.nota(b + t, *dur, *n, Timbre::Metal, 0.1, 0.24);
            f.nota(b + t, *dur, *n + 12.0, Timbre::Corda, -0.2, 0.12);
        }
        f.bumbo(b, 0.6);
        f.bumbo(b + 2.0, 0.5);
        f.caixa(b + 1.0, 0.25);
        f.caixa(b + 3.0, 0.25);
    }
    f.eco(0.5, 0.35, 0.3);
}

/// Descida lenta em Dó menor.
fn derrota(f: &mut Faixa) {
    let acordes: [[f32; 3]; 4] = [
        [48.0, 55.0, 63.0],
        [44.0, 56.0, 60.0],
        [41.0, 56.0, 60.0],
        [43.0, 55.0, 59.0],
    ];
    let melodia = [(75.0, 74.0), (72.0, 68.0), (68.0, 65.0), (67.0, 62.0)];
    for (c, (ac, (m1, m2))) in acordes.iter().zip(melodia).enumerate() {
        let b = c as f32 * 4.0;
        for (n, pan) in ac.iter().zip([0.0, -0.4, 0.4]) {
            f.nota(b, 4.4, *n, Timbre::Colchao, pan, 0.2);
        }
        f.nota(b, 3.5, ac[0] - 12.0, Timbre::Baixo, 0.0, 0.28);
        f.nota(b, 2.0, m1, Timbre::Corda, 0.2, 0.26);
        f.nota(b + 2.0, 2.0, m2, Timbre::Corda, -0.2, 0.22);
    }
    f.eco(1.0, 0.5, 0.45);
}

#[derive(Clone, Copy)]
enum Timbre {
    /// Som sustentado e largo, de ataque lento.
    Colchao,
    /// Grave com ataque marcado.
    Baixo,
    /// Corda pinçada.
    Corda,
    /// Metais sustentados.
    Metal,
}

impl Timbre {
    /// Ataque, constante de queda da fundamental, soltura (s) e número de harmônicos.
    fn perfil(self) -> (f32, f32, f32, u32) {
        match self {
            Timbre::Colchao => (0.5, f32::INFINITY, 0.9, 4),
            Timbre::Baixo => (0.008, 0.6, 0.06, 5),
            Timbre::Corda => (0.003, 0.55, 0.25, 6),
            Timbre::Metal => (0.035, 1.6, 0.12, 8),
        }
    }

    fn harmonico(self, h: u32) -> f32 {
        let h = h as f32;
        match self {
            Timbre::Colchao => 1.0 / (h * h),
            Timbre::Metal => 1.0 / h,
            Timbre::Baixo | Timbre::Corda => 1.0 / h.powf(1.4),
        }
    }
}

struct Faixa {
    taxa: f32,
    /// Segundos por batida.
    spb: f32,
    l: Vec<f32>,
    r: Vec<f32>,
    ruido: Ruido,
}

impl Faixa {
    fn nova(taxa: u32, bpm: f32, batidas: u32, semente: u64) -> Self {
        let spb = 60.0 / bpm;
        let n = (batidas as f64 * 60.0 / bpm as f64 * taxa as f64).round() as usize;
        Self {
            taxa: taxa as f32,
            spb,
            l: vec![0.0; n],
            r: vec![0.0; n],
            ruido: Ruido::new(semente),
        }
    }

    /// Soma `som(i)` para `i` em `0..quadros` a partir da batida, dando a volta no fim.
    fn somar(&mut self, batida: f32, quadros: usize, pan: f32, mut som: impl FnMut(usize) -> f32) {
        let (gl, gr) = pan_potencia_constante(pan);
        let n = self.l.len();
        let mut k = (batida * self.spb * self.taxa) as usize % n;
        for i in 0..quadros {
            let v = som(i);
            self.l[k] += v * gl;
            self.r[k] += v * gr;
            k += 1;
            if k == n {
                k = 0;
            }
        }
    }

    /// Nota MIDI (69 = Lá 440 Hz) de `dur` batidas.
    fn nota(&mut self, batida: f32, dur: f32, midi: f32, timbre: Timbre, pan: f32, ganho: f32) {
        let f0 = 440.0 * 2f64.powf((midi as f64 - 69.0) / 12.0);
        let (ataque, queda, soltura, harmonicos) = timbre.perfil();
        let taxa = self.taxa;
        let sustenta = dur * self.spb;
        let quadros = ((sustenta + soltura) * taxa) as usize;
        // Duas vozes levemente desafinadas dão largura ao colchão.
        let desafino: &[f64] = match timbre {
            Timbre::Colchao => &[0.997, 1.003],
            _ => &[1.0],
        };
        for (v, d) in desafino.iter().enumerate() {
            let pan = if desafino.len() > 1 {
                (pan + if v == 0 { -0.35 } else { 0.35 }).clamp(-1.0, 1.0)
            } else {
                pan
            };
            for h in 1..=harmonicos {
                let f = f0 * d * h as f64;
                if f > 0.45 * taxa as f64 {
                    break;
                }
                let g = ganho * timbre.harmonico(h) / desafino.len() as f32;
                let tau = queda / h as f32;
                let mut osc = Oscilador::novo(f, taxa as f64);
                self.somar(batida, quadros, pan, |i| {
                    let t = i as f32 / taxa;
                    let sobe = (t / ataque).min(1.0);
                    let solta = ((sustenta + soltura - t) / soltura).clamp(0.0, 1.0);
                    osc.proximo() * g * sobe * (-t / tau).exp() * solta * solta
                });
            }
        }
    }

    fn bumbo(&mut self, batida: f32, ganho: f32) {
        let taxa = self.taxa;
        let mut fase = 0.0f32;
        self.somar(batida, (0.3 * taxa) as usize, 0.0, |i| {
            let t = i as f32 / taxa;
            fase = (fase + (46.0 + 90.0 * (-t / 0.03).exp()) / taxa).fract();
            let env = (t / 0.002).min(1.0) * (-t / 0.09).exp() * ((0.3 - t) / 0.05).min(1.0);
            (fase * std::f32::consts::TAU).sin() * env * ganho
        });
    }

    fn caixa(&mut self, batida: f32, ganho: f32) {
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut banda = Svf::novo(2100.0, 0.6, taxa);
        let mut corpo = Oscilador::novo(190.0, taxa as f64);
        self.somar(batida, (0.22 * taxa) as usize, 0.0, |i| {
            let t = i as f32 / taxa;
            let env = (t / 0.001).min(1.0) * ((0.22 - t) / 0.04).min(1.0);
            let ruido = banda.passa_banda(r.branco()) * (-t / 0.055).exp();
            (ruido + 0.5 * corpo.proximo() * (-t / 0.03).exp()) * env * ganho
        });
    }

    fn chimbal(&mut self, batida: f32, ganho: f32) {
        let taxa = self.taxa;
        let mut r = Ruido::new(self.ruido.semente());
        let mut alta = Svf::novo(7000.0, 0.7, taxa);
        self.somar(batida, (0.08 * taxa) as usize, 0.25, |i| {
            let t = i as f32 / taxa;
            let env = (-t / 0.018).exp() * ((0.08 - t) / 0.02).min(1.0);
            alta.passa_alta(r.branco()) * env * ganho
        });
    }

    /// Eco circular que alterna os lados: atraso em batidas, realimentação e ganho.
    fn eco(&mut self, atraso: f32, realimentacao: f32, ganho: f32) {
        let n = self.l.len();
        let d = (atraso * self.spb * self.taxa) as usize;
        let (seco_l, seco_r) = (self.l.clone(), self.r.clone());
        let mut g = ganho;
        for k in 1..=6 {
            let (a, b) = if k % 2 == 1 {
                (&seco_r, &seco_l)
            } else {
                (&seco_l, &seco_r)
            };
            let desloca = d * k % n;
            for i in 0..n {
                let j = (i + desloca) % n;
                self.l[j] += a[i] * g;
                self.r[j] += b[i] * g;
            }
            g *= realimentacao;
        }
    }

    fn pronta(mut self, taxa: u32) -> Option<SampleBuffer> {
        let pico = self
            .l
            .iter()
            .chain(&self.r)
            .fold(0.0f32, |m, s| m.max(s.abs()));
        let g = PICO / pico.max(1e-9);
        for s in self.l.iter_mut().chain(self.r.iter_mut()) {
            *s *= g;
        }
        SampleBuffer::estereo_de_canais(taxa, &self.l, &self.r).ok()
    }
}

/// Seno por rotação (sem chamar `sin` a cada amostra).
struct Oscilador {
    s: f64,
    c: f64,
    ds: f64,
    dc: f64,
}

impl Oscilador {
    fn novo(freq: f64, taxa: f64) -> Self {
        let (ds, dc) = (TAU * freq / taxa).sin_cos();
        Self {
            s: 0.0,
            c: 1.0,
            ds,
            dc,
        }
    }

    #[inline]
    fn proximo(&mut self) -> f32 {
        let v = self.s;
        let c = self.c * self.dc - self.s * self.ds;
        self.s = self.s * self.dc + self.c * self.ds;
        self.c = c;
        v as f32
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::analise::medir;

    const TAXA: u32 = 8_000;

    #[test]
    fn trilhas_tem_compassos_inteiros_e_emendam() {
        for estado in EstadoMusica::COM_MUSICA {
            let b = musica(estado, TAXA, 5).expect("trilha");
            assert_eq!(b.canais(), 2);
            assert_eq!(b, musica(estado, TAXA, 5).expect("trilha"));
            let e = medir(b.dados());
            assert!((e.pico - PICO).abs() < 1e-3 && e.rms > 0.02, "{estado:?}");

            let (bpm, batidas) = andamento(estado).expect("andamento");
            let compassos = b.duracao_s() * bpm / 60.0 / batidas as f32;
            assert!((compassos - compassos.round()).abs() < 1e-2, "{estado:?}");

            let d = b.dados();
            let normal = d.windows(3).fold(0.0f32, |m, p| m.max((p[0] - p[2]).abs()));
            let emenda = (d[0] - d[d.len() - 2]).abs();
            assert!(emenda <= normal, "{estado:?}: emenda {emenda}");
        }
    }

    #[test]
    fn silencio_nao_tem_trilha() {
        assert!(musica(EstadoMusica::Silencio, TAXA, 1).is_none());
        assert!(andamento(EstadoMusica::Silencio).is_none());
    }
}
