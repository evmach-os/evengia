//! Síntese procedural determinística dos sons físicos.
//!
//! Cada gerador tem estado de tamanho fixo (nenhuma alocação) e roda dentro da thread de
//! áudio, bloco a bloco. A mesma semente produz exatamente as mesmas amostras.
//!
//! - Impacto: síntese modal (ressonadores de dois polos excitados por um pulso de contato
//!   cuja duração depende da dureza) + ruído de contato filtrado.
//! - Quebra: impacto forte + estalo + detritos (grãos ressonantes sorteados) + rasgo de ruído.
//! - Água: bolhas de Minnaert (senoides com frequência subindo) + ruído de respingo.
//! - Fogo: chiado contínuo + rugido grave + estalos por rajadas de ruído (processo de Poisson).
//! - Raspagem: ruído de atrito pelos modos do material, com trancos.
//! - Vento: ruído filtrado em banda com centro e intensidade modulados por rajadas.
//! - Passo: calcanhar + ponta (dois impactos curtos) + "crunch" granular em chão solto.

use crate::buffer::SampleBuffer;
use crate::dsp::{BLOCO, Ressonador, Ruido, Suave, Svf, UmPolo, fator_decaimento};
use crate::evento::CategoriaMaterial;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

const MAX_MODOS: usize = 6;
const MAX_GRAOS: usize = 4;
const MAX_BOLHAS: usize = 8;
const MAX_ESTALOS: usize = 3;

/// Ganho global do vento (o ruído em banda estreita tem pouca energia).
const GANHO_VENTO: f32 = 3.2;

#[derive(Clone, Copy)]
struct PerfilModal {
    f0: (f32, f32),
    razoes: [f32; MAX_MODOS],
    amps: [f32; MAX_MODOS],
    n: usize,
    t60: f32,
    queda_t60: f32,
    contato_ms: f32,
    ruido: f32,
    ruido_hz: f32,
    ruido_ms: f32,
}

fn perfil_modal(c: CategoriaMaterial) -> PerfilModal {
    use CategoriaMaterial as C;
    match c {
        // Barra livre: razões inarmônicas clássicas, decaimento longo.
        C::Metal => PerfilModal {
            f0: (380.0, 900.0),
            razoes: [1.0, 2.756, 5.404, 8.933, 13.344, 18.64],
            amps: [1.0, 0.7, 0.5, 0.35, 0.22, 0.12],
            n: 6,
            t60: 1.6,
            queda_t60: 0.25,
            contato_ms: 0.15,
            ruido: 0.15,
            ruido_hz: 5000.0,
            ruido_ms: 4.0,
        },
        C::Vidro => PerfilModal {
            f0: (1300.0, 2600.0),
            razoes: [1.0, 2.32, 4.25, 6.63, 9.38, 0.0],
            amps: [1.0, 0.6, 0.4, 0.25, 0.15, 0.0],
            n: 5,
            t60: 0.7,
            queda_t60: 0.4,
            contato_ms: 0.08,
            ruido: 0.1,
            ruido_hz: 7000.0,
            ruido_ms: 2.0,
        },
        C::Gelo => PerfilModal {
            f0: (900.0, 1800.0),
            razoes: [1.0, 2.13, 3.87, 5.71, 0.0, 0.0],
            amps: [1.0, 0.55, 0.35, 0.2, 0.0, 0.0],
            n: 4,
            t60: 0.3,
            queda_t60: 0.5,
            contato_ms: 0.12,
            ruido: 0.25,
            ruido_hz: 4500.0,
            ruido_ms: 4.0,
        },
        C::Pedra => PerfilModal {
            f0: (350.0, 800.0),
            razoes: [1.0, 1.58, 2.31, 3.18, 4.2, 0.0],
            amps: [1.0, 0.8, 0.6, 0.4, 0.25, 0.0],
            n: 5,
            t60: 0.09,
            queda_t60: 0.3,
            contato_ms: 0.35,
            ruido: 0.6,
            ruido_hz: 2500.0,
            ruido_ms: 8.0,
        },
        C::Madeira => PerfilModal {
            f0: (170.0, 420.0),
            razoes: [1.0, 2.57, 4.1, 6.3, 0.0, 0.0],
            amps: [1.0, 0.55, 0.3, 0.15, 0.0, 0.0],
            n: 4,
            t60: 0.14,
            queda_t60: 0.6,
            contato_ms: 0.6,
            ruido: 0.3,
            ruido_hz: 1800.0,
            ruido_ms: 6.0,
        },
        C::Carne => PerfilModal {
            f0: (70.0, 150.0),
            razoes: [1.0, 1.71, 2.64, 0.0, 0.0, 0.0],
            amps: [1.0, 0.45, 0.2, 0.0, 0.0, 0.0],
            n: 3,
            t60: 0.06,
            queda_t60: 0.4,
            contato_ms: 2.5,
            ruido: 0.22,
            ruido_hz: 450.0,
            ruido_ms: 18.0,
        },
        C::Terra => PerfilModal {
            f0: (55.0, 110.0),
            razoes: [1.0, 1.93, 0.0, 0.0, 0.0, 0.0],
            amps: [1.0, 0.4, 0.0, 0.0, 0.0, 0.0],
            n: 2,
            t60: 0.05,
            queda_t60: 0.3,
            contato_ms: 4.0,
            ruido: 0.6,
            ruido_hz: 650.0,
            ruido_ms: 45.0,
        },
        C::Tecido => PerfilModal {
            f0: (90.0, 160.0),
            razoes: [1.0, 2.2, 0.0, 0.0, 0.0, 0.0],
            amps: [0.6, 0.2, 0.0, 0.0, 0.0, 0.0],
            n: 2,
            t60: 0.03,
            queda_t60: 0.3,
            contato_ms: 5.0,
            ruido: 0.3,
            ruido_hz: 1600.0,
            ruido_ms: 35.0,
        },
        // Água não usa modos (vira respingo), mas o perfil existe para ser total.
        C::Agua => PerfilModal {
            f0: (200.0, 500.0),
            razoes: [1.0, 1.5, 0.0, 0.0, 0.0, 0.0],
            amps: [0.3, 0.1, 0.0, 0.0, 0.0, 0.0],
            n: 2,
            t60: 0.02,
            queda_t60: 0.3,
            contato_ms: 3.0,
            ruido: 0.8,
            ruido_hz: 1500.0,
            ruido_ms: 40.0,
        },
        C::Generico => PerfilModal {
            f0: (250.0, 600.0),
            razoes: [1.0, 2.1, 3.4, 4.9, 0.0, 0.0],
            amps: [1.0, 0.5, 0.3, 0.15, 0.0, 0.0],
            n: 4,
            t60: 0.12,
            queda_t60: 0.5,
            contato_ms: 0.5,
            ruido: 0.35,
            ruido_hz: 2200.0,
            ruido_ms: 6.0,
        },
    }
}

/// Nível (amplitude de pico aproximada) para um impulso em N·s: logarítmico, como a audição.
pub(crate) fn nivel_impulso(impulso: f32) -> f32 {
    let li = (1.0 + impulso.max(0.0) * 10.0).log10();
    (0.12 + 0.26 * li).clamp(0.04, 1.0)
}

/// Impulso que soa com o nível pedido: o inverso de [`nivel_impulso`].
pub(crate) fn impulso_de_nivel(nivel: f32) -> f32 {
    (10f32.powf((nivel.clamp(0.12, 1.0) - 0.12) / 0.26) - 1.0) / 10.0
}

/// Impacto por síntese modal.
#[derive(Clone, Debug)]
pub(crate) struct Impacto {
    modos: [Ressonador; MAX_MODOS],
    amps: [f32; MAX_MODOS],
    n: usize,
    exc_n: usize,
    exc_ganho: f32,
    exc_passo: f32,
    t: usize,
    ruido: Ruido,
    filtro_ruido: Svf,
    /// Passa-baixa extra do ruído (escurece o contato; o passa-banda sozinho cai pouco).
    lp_ruido: UmPolo,
    env_ruido: f32,
    dec_ruido: f32,
    max: usize,
    nivel: f32,
}

impl Impacto {
    /// `escala_t60` encurta/alonga a ressonância; `ganho` multiplica o nível do impulso.
    pub(crate) fn novo(
        cat: CategoriaMaterial,
        impulso: f32,
        escala_t60: f32,
        ganho: f32,
        semente: u64,
        taxa: f32,
    ) -> Self {
        let p = perfil_modal(cat);
        let mut ruido = Ruido::new(semente);
        let li = (1.0 + impulso.max(0.0) * 10.0).log10();
        let nivel = nivel_impulso(impulso) * ganho;
        // Impulsos grandes costumam vir de objetos grandes: fundamental um pouco mais grave.
        let base = ruido.faixa_log(p.f0.0, p.f0.1) / (1.0 + 0.12 * li);
        let soma: f32 = p.amps[..p.n].iter().sum::<f32>().max(1e-6);
        let mut modos = [Ressonador::default(); MAX_MODOS];
        let mut amps = [0.0; MAX_MODOS];
        let mut t60_max = 0.0f32;
        for k in 0..p.n {
            let f = base * p.razoes[k] * (1.0 + 0.015 * ruido.branco());
            if f > taxa * 0.45 {
                continue;
            }
            let t60 = p.t60 * escala_t60 / (1.0 + p.queda_t60 * k as f32) * ruido.faixa(0.85, 1.15);
            modos[k].sintonizar(f, t60, taxa);
            amps[k] = p.amps[k] / soma * nivel;
            t60_max = t60_max.max(t60);
        }
        // Batidas fortes têm contato mais curto (mais agudos).
        let contato_s = p.contato_ms * 1e-3 / (1.0 + 0.35 * li);
        let exc_n = ((contato_s * taxa) as usize).max(1);
        let tau_ruido = p.ruido_ms * 1e-3;
        let centro_ruido = p.ruido_hz * ruido.faixa(0.8, 1.25);
        let filtro_ruido = Svf::novo(centro_ruido, 0.9, taxa);
        Self {
            lp_ruido: UmPolo::novo(centro_ruido * 1.5, taxa),
            modos,
            amps,
            n: p.n,
            exc_n,
            // Pulso meia-senoide com área 1: modos graves recebem amplitude ≈ 1.
            exc_ganho: PI / (2.0 * exc_n as f32),
            exc_passo: PI / exc_n as f32,
            t: 0,
            ruido,
            filtro_ruido,
            env_ruido: p.ruido * nivel,
            dec_ruido: fator_decaimento(tau_ruido, taxa),
            max: ((t60_max * 1.1 + tau_ruido * 8.0 + contato_s) * taxa) as usize + 1,
            nivel,
        }
    }

    /// Nível inicial estimado.
    pub(crate) fn nivel(&self) -> f32 {
        self.nivel
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        for s in out.iter_mut() {
            let exc = if self.t < self.exc_n {
                (self.exc_passo * (self.t as f32 + 0.5)).sin() * self.exc_ganho
            } else {
                0.0
            };
            let mut v = 0.0;
            for k in 0..self.n {
                v += self.amps[k] * self.modos[k].processar(exc);
            }
            if self.env_ruido > 1e-6 {
                let n = self.filtro_ruido.passa_banda(self.ruido.branco());
                v += self.lp_ruido.passa_baixa(n) * self.env_ruido * 1.6;
                self.env_ruido *= self.dec_ruido;
            }
            *s = v;
            self.t += 1;
        }
        for m in &mut self.modos[..self.n] {
            m.limpar_desnormais();
        }
        self.filtro_ruido.limpar_desnormais();
        self.lp_ruido.limpar_desnormais();
        if self.t >= self.max {
            return false;
        }
        if self.t > self.exc_n && self.env_ruido < 1e-5 {
            let e: f32 = self.modos[..self.n]
                .iter()
                .zip(&self.amps)
                .map(|(m, a)| m.energia() * a)
                .sum();
            if e < 1e-6 {
                return false;
            }
        }
        true
    }
}

#[derive(Clone, Copy, Debug)]
struct PerfilQuebra {
    graos_por_s: f32,
    tau_graos: f32,
    grao_hz: (f32, f32),
    grao_t60: (f32, f32),
    grao_nivel: f32,
    rasgo: f32,
    rasgo_s: f32,
    rasgo_hz: f32,
    estalo: f32,
}

fn perfil_quebra(c: CategoriaMaterial) -> PerfilQuebra {
    use CategoriaMaterial as C;
    let p = |graos_por_s,
             tau_graos,
             grao_hz,
             grao_t60,
             grao_nivel,
             rasgo,
             rasgo_s,
             rasgo_hz,
             estalo| PerfilQuebra {
        graos_por_s,
        tau_graos,
        grao_hz,
        grao_t60,
        grao_nivel,
        rasgo,
        rasgo_s,
        rasgo_hz,
        estalo,
    };
    match c {
        C::Vidro => p(
            140.0,
            0.35,
            (2500.0, 8000.0),
            (0.08, 0.35),
            0.35,
            0.1,
            0.04,
            6000.0,
            0.6,
        ),
        C::Gelo => p(
            90.0,
            0.3,
            (1500.0, 5000.0),
            (0.05, 0.2),
            0.3,
            0.15,
            0.06,
            4000.0,
            0.5,
        ),
        C::Madeira => p(
            45.0,
            0.18,
            (300.0, 1500.0),
            (0.02, 0.06),
            0.35,
            0.5,
            0.25,
            1500.0,
            0.8,
        ),
        C::Pedra => p(
            60.0,
            0.3,
            (500.0, 2500.0),
            (0.02, 0.05),
            0.4,
            0.4,
            0.2,
            1200.0,
            0.9,
        ),
        C::Metal => p(
            30.0,
            0.3,
            (800.0, 4000.0),
            (0.2, 0.8),
            0.3,
            0.15,
            0.12,
            3000.0,
            0.7,
        ),
        C::Carne => p(
            25.0,
            0.15,
            (150.0, 600.0),
            (0.01, 0.03),
            0.2,
            0.7,
            0.3,
            900.0,
            0.2,
        ),
        C::Terra => p(
            80.0,
            0.25,
            (200.0, 900.0),
            (0.01, 0.03),
            0.3,
            0.6,
            0.3,
            700.0,
            0.2,
        ),
        C::Tecido => p(
            0.0,
            0.1,
            (1000.0, 2000.0),
            (0.01, 0.02),
            0.0,
            0.8,
            0.35,
            2500.0,
            0.1,
        ),
        C::Agua => p(
            60.0,
            0.2,
            (400.0, 2000.0),
            (0.01, 0.03),
            0.2,
            0.5,
            0.2,
            1500.0,
            0.1,
        ),
        C::Generico => p(
            40.0,
            0.2,
            (400.0, 2000.0),
            (0.02, 0.08),
            0.3,
            0.4,
            0.2,
            1500.0,
            0.6,
        ),
    }
}

/// Quebra: impacto forte + estalo + detritos + rasgo.
#[derive(Clone, Debug)]
pub(crate) struct Quebra {
    base: Impacto,
    base_vivo: bool,
    graos: [Ressonador; MAX_GRAOS],
    prox: usize,
    p: PerfilQuebra,
    prob: f32,
    dec_prob: f32,
    estalo_n: usize,
    filtro_estalo: Svf,
    filtro_rasgo: Svf,
    ataque_rasgo: usize,
    env_rasgo: f32,
    dec_rasgo: f32,
    gate: f32,
    gate_cont: usize,
    ruido: Ruido,
    taxa: f32,
    t: usize,
    max: usize,
}

impl Quebra {
    pub(crate) fn novo(cat: CategoriaMaterial, semente: u64, taxa: f32) -> Self {
        let p = perfil_quebra(cat);
        let mut ruido = Ruido::new(semente);
        let base = Impacto::novo(cat, 2.0, 0.6, 0.8, ruido.semente(), taxa);
        let dur_graos = p.tau_graos * 5.0 + p.grao_t60.1;
        let max_s = (dur_graos.max(p.rasgo_s * 4.0) + 0.1).min(2.5);
        Self {
            base,
            base_vivo: true,
            graos: [Ressonador::default(); MAX_GRAOS],
            prox: 0,
            p,
            prob: p.graos_por_s / taxa,
            dec_prob: fator_decaimento(p.tau_graos, taxa),
            estalo_n: ((0.003 * taxa) as usize).max(1),
            filtro_estalo: Svf::novo(2000.0, 0.7, taxa),
            filtro_rasgo: Svf::novo(p.rasgo_hz, 1.2, taxa),
            ataque_rasgo: ((0.004 * taxa) as usize).max(1),
            env_rasgo: 1.0,
            dec_rasgo: fator_decaimento(p.rasgo_s / 3.0, taxa),
            gate: 1.0,
            gate_cont: 1,
            ruido,
            taxa,
            t: 0,
            max: (max_s * taxa) as usize,
        }
    }

    pub(crate) fn nivel(&self) -> f32 {
        self.base.nivel().max(self.p.estalo * 0.6)
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        if self.base_vivo {
            self.base_vivo = self.base.render(out);
        } else {
            out.fill(0.0);
        }
        for s in out.iter_mut() {
            let mut v = *s;
            if self.t < self.estalo_n {
                let e = 1.0 - self.t as f32 / self.estalo_n as f32;
                v += self.filtro_estalo.passa_alta(self.ruido.branco()) * self.p.estalo * e;
            }
            let mut disparo = usize::MAX;
            let mut amp = 0.0;
            if self.prob > 1e-7 {
                if self.ruido.uniforme() < self.prob {
                    disparo = self.prox;
                    self.prox = (self.prox + 1) % MAX_GRAOS;
                    let f = self.ruido.faixa_log(self.p.grao_hz.0, self.p.grao_hz.1);
                    let t60 = self.ruido.faixa(self.p.grao_t60.0, self.p.grao_t60.1);
                    self.graos[disparo].sintonizar(f, t60, self.taxa);
                    let u = self.ruido.uniforme();
                    amp = self.p.grao_nivel * (0.25 + 0.75 * u * u);
                }
                self.prob *= self.dec_prob;
            }
            for (k, g) in self.graos.iter_mut().enumerate() {
                v += g.processar(if k == disparo { amp } else { 0.0 });
            }
            if self.p.rasgo > 0.0 {
                let env = if self.t < self.ataque_rasgo {
                    self.t as f32 / self.ataque_rasgo as f32
                } else {
                    self.env_rasgo *= self.dec_rasgo;
                    self.env_rasgo
                };
                self.gate_cont -= 1;
                if self.gate_cont == 0 {
                    let u = self.ruido.uniforme();
                    self.gate = u * u;
                    self.gate_cont = (self.ruido.faixa(0.0007, 0.003) * self.taxa) as usize + 1;
                }
                v += self.filtro_rasgo.passa_banda(self.ruido.branco())
                    * env
                    * self.gate
                    * self.p.rasgo;
            }
            *s = v;
            self.t += 1;
        }
        for g in &mut self.graos {
            g.limpar_desnormais();
        }
        self.filtro_rasgo.limpar_desnormais();
        self.filtro_estalo.limpar_desnormais();
        self.t < self.max
    }
}

/// Bolha de Minnaert: senoide cuja frequência sobe enquanto ela decai.
#[derive(Clone, Copy, Debug, Default)]
struct Bolha {
    fase: f32,
    freq: f32,
    subida: f32,
    amp: f32,
    dec: f32,
}

impl Bolha {
    fn iniciar(&mut self, ruido: &mut Ruido, faixa: (f32, f32), nivel: f32, taxa: f32) {
        let f0 = ruido.faixa_log(faixa.0, faixa.1);
        let tau = 0.003 + 5.0 / f0;
        self.fase = 0.0;
        self.freq = f0;
        self.dec = fator_decaimento(tau, taxa);
        let k = 0.8 * ruido.faixa(0.5, 1.5);
        self.subida = k * f0 / (tau * taxa);
        self.amp = nivel * ruido.faixa(0.3, 1.0);
    }

    #[inline]
    fn processar(&mut self, taxa_inv: f32) -> f32 {
        if self.amp < 1e-5 {
            return 0.0;
        }
        let s = (self.fase * TAU).sin() * self.amp;
        self.fase += self.freq * taxa_inv;
        if self.fase >= 1.0 {
            self.fase -= 1.0;
        }
        self.freq = (self.freq + self.subida).min(0.45 / taxa_inv);
        self.amp *= self.dec;
        s
    }

    fn viva(&self) -> bool {
        self.amp >= 1e-5
    }
}

/// Respingo: ruído de impacto na água + bolhas.
#[derive(Clone, Debug)]
pub(crate) struct Respingo {
    ruido: Ruido,
    filtro: Svf,
    env: f32,
    dec_env: f32,
    ataque_n: usize,
    bolhas: [Bolha; MAX_BOLHAS],
    prox: usize,
    prob: f32,
    dec_prob: f32,
    faixa: (f32, f32),
    nivel: f32,
    taxa: f32,
    t: usize,
    max: usize,
}

impl Respingo {
    pub(crate) fn novo(velocidade: f32, escala: f32, semente: u64, taxa: f32) -> Self {
        let v = velocidade.clamp(0.0, 30.0);
        let nivel = (0.1 + 0.3 * (1.0 + v).log10()).clamp(0.05, 1.0) * escala;
        let corte = (1500.0 + 900.0 * v).min(9000.0);
        Self {
            ruido: Ruido::new(semente),
            filtro: Svf::novo(corte, 0.7, taxa),
            env: 1.0,
            dec_env: fator_decaimento(0.035 + 0.015 * v.min(6.0), taxa),
            ataque_n: ((0.002 * taxa) as usize).max(1),
            bolhas: [Bolha::default(); MAX_BOLHAS],
            prox: 0,
            prob: (25.0 + 25.0 * v) / taxa,
            dec_prob: fator_decaimento(0.12 + 0.03 * v, taxa),
            faixa: (350.0, 2400.0),
            nivel,
            taxa,
            t: 0,
            max: ((0.5 + 0.08 * v).min(2.0) * taxa) as usize,
        }
    }

    pub(crate) fn nivel(&self) -> f32 {
        self.nivel
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        let taxa_inv = 1.0 / self.taxa;
        for s in out.iter_mut() {
            let ataque = (self.t as f32 / self.ataque_n as f32).min(1.0);
            let mut v = 0.0;
            if self.env > 1e-5 {
                v += self.filtro.passa_baixa(self.ruido.branco()) * self.env * self.nivel * ataque;
                self.env *= self.dec_env;
            }
            if self.prob > 1e-7 {
                if self.ruido.uniforme() < self.prob {
                    let k = self.prox;
                    self.prox = (self.prox + 1) % MAX_BOLHAS;
                    self.bolhas[k].iniciar(
                        &mut self.ruido,
                        self.faixa,
                        self.nivel * 0.6,
                        self.taxa,
                    );
                }
                self.prob *= self.dec_prob;
            }
            for b in &mut self.bolhas {
                v += b.processar(taxa_inv);
            }
            *s = v;
            self.t += 1;
        }
        self.filtro.limpar_desnormais();
        self.t < self.max || self.bolhas.iter().any(Bolha::viva)
    }
}

/// Água corrente contínua: bolhas a uma taxa proporcional à vazão + ruído grave e chiado.
#[derive(Clone, Debug)]
pub(crate) struct Corrente {
    ruido: Ruido,
    bolhas: [Bolha; MAX_BOLHAS],
    prox: usize,
    intensidade: Suave,
    grave: Svf,
    agudo: Svf,
    taxa: f32,
    liberando: bool,
}

impl Corrente {
    pub(crate) fn novo(intensidade: f32, semente: u64, taxa: f32) -> Self {
        let mut i = Suave::novo(0.0, 0.4, taxa);
        i.alvo = intensidade.clamp(0.0, 1.0);
        Self {
            ruido: Ruido::new(semente),
            bolhas: [Bolha::default(); MAX_BOLHAS],
            prox: 0,
            intensidade: i,
            grave: Svf::novo(500.0, 0.7, taxa),
            agudo: Svf::novo(2500.0, 0.8, taxa),
            taxa,
            liberando: false,
        }
    }

    pub(crate) fn definir(&mut self, intensidade: f32) {
        if !self.liberando {
            self.intensidade.alvo = intensidade.clamp(0.0, 1.0);
        }
    }

    pub(crate) fn liberar(&mut self) {
        self.liberando = true;
        self.intensidade.alvo = 0.0;
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        let taxa_inv = 1.0 / self.taxa;
        for s in out.iter_mut() {
            let i = self.intensidade.proximo();
            let prob = (10.0 + 220.0 * i) * taxa_inv;
            if i > 1e-3 && self.ruido.uniforme() < prob {
                let k = self.prox;
                self.prox = (self.prox + 1) % MAX_BOLHAS;
                self.bolhas[k].iniciar(
                    &mut self.ruido,
                    (300.0, 1800.0),
                    0.22 * (0.4 + 0.6 * i),
                    self.taxa,
                );
            }
            let mut v = 0.0;
            for b in &mut self.bolhas {
                v += b.processar(taxa_inv);
            }
            v += self.grave.passa_baixa(self.ruido.branco()) * 1.4 * i;
            v += self.agudo.passa_banda(self.ruido.branco()) * 0.06 * i;
            *s = v;
        }
        self.grave.limpar_desnormais();
        self.agudo.limpar_desnormais();
        !(self.liberando && self.intensidade.atual < 1e-4 && !self.bolhas.iter().any(Bolha::viva))
    }
}

/// Raspagem contínua: ruído de atrito passando pelos modos do material, com trancos de agarra e solta
/// tão mais juntos quanto mais forte.
#[derive(Clone, Debug)]
pub(crate) struct Raspagem {
    ruido: Ruido,
    intensidade: Suave,
    modos: [Svf; 3],
    amps: [f32; 3],
    chiado: Svf,
    tranco: Suave,
    cont: usize,
    taxa: f32,
    liberando: bool,
}

impl Raspagem {
    pub(crate) fn novo(c: CategoriaMaterial, intensidade: f32, semente: u64, taxa: f32) -> Self {
        let p = perfil_modal(c);
        let f0 = (p.f0.0 * p.f0.1).sqrt();
        // quem ressoa muito (metal, vidro) canta; o resto só chia
        let q = 2.0 + 8.0 * p.t60.min(1.0);
        let teto = taxa * 0.4;
        let mut i = Suave::novo(0.0, 0.05, taxa);
        i.alvo = intensidade.clamp(0.0, 1.0);
        Self {
            ruido: Ruido::new(semente),
            intensidade: i,
            modos: std::array::from_fn(|k| {
                Svf::novo((f0 * p.razoes[k].max(1.0)).min(teto), q, taxa)
            }),
            amps: std::array::from_fn(|k| p.amps[k]),
            chiado: Svf::novo(p.ruido_hz.min(teto), 0.8, taxa),
            tranco: Suave::novo(0.6, 0.004, taxa),
            cont: 0,
            taxa,
            liberando: false,
        }
    }

    pub(crate) fn definir(&mut self, intensidade: f32) {
        if !self.liberando {
            self.intensidade.alvo = intensidade.clamp(0.0, 1.0);
        }
    }

    pub(crate) fn liberar(&mut self) {
        self.liberando = true;
        self.intensidade.alvo = 0.0;
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        for s in out.iter_mut() {
            let i = self.intensidade.proximo();
            if self.cont == 0 {
                self.tranco.alvo = 0.25 + 0.75 * self.ruido.uniforme();
                let espera = 0.03 - 0.022 * i;
                self.cont = (espera * (0.5 + self.ruido.uniforme()) * self.taxa) as usize + 1;
            }
            self.cont -= 1;
            let x = self.ruido.branco() * self.tranco.proximo();
            let mut v = self.chiado.passa_banda(x) * 0.35;
            for (m, a) in self.modos.iter_mut().zip(self.amps) {
                v += m.passa_banda(x) * a * 0.3;
            }
            *s = v * i;
        }
        self.chiado.limpar_desnormais();
        for m in &mut self.modos {
            m.limpar_desnormais();
        }
        !(self.liberando && self.intensidade.atual < 1e-4)
    }
}

/// Fogo contínuo: chiado, rugido e estalos.
#[derive(Clone, Debug)]
pub(crate) struct Fogo {
    ruido: Ruido,
    intensidade: Suave,
    chiado: Svf,
    rugido: Svf,
    flicker: Suave,
    flicker_cont: usize,
    estalos: [Ressonador; MAX_ESTALOS],
    prox: usize,
    taxa: f32,
    liberando: bool,
}

impl Fogo {
    pub(crate) fn novo(intensidade: f32, semente: u64, taxa: f32) -> Self {
        let mut i = Suave::novo(0.0, 0.35, taxa);
        i.alvo = intensidade.clamp(0.0, 1.0);
        Self {
            ruido: Ruido::new(semente),
            intensidade: i,
            chiado: Svf::novo(3000.0, 0.6, taxa),
            rugido: Svf::novo(160.0, 0.7, taxa),
            flicker: Suave::novo(0.8, 0.06, taxa),
            flicker_cont: 1,
            estalos: [Ressonador::default(); MAX_ESTALOS],
            prox: 0,
            taxa,
            liberando: false,
        }
    }

    pub(crate) fn definir(&mut self, intensidade: f32) {
        if !self.liberando {
            self.intensidade.alvo = intensidade.clamp(0.0, 1.0);
        }
    }

    pub(crate) fn liberar(&mut self) {
        self.liberando = true;
        self.intensidade.alvo = 0.0;
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        // Intensidade constante no bloco (2,7 ms): a suavização de 350 ms já evita degraus.
        let i = self.intensidade.avancar(out.len());
        let i_rugido = i * i.sqrt();
        let i_estalo = i.sqrt();
        let prob = (3.0 + 40.0 * i) / self.taxa;
        for s in out.iter_mut() {
            self.flicker_cont -= 1;
            if self.flicker_cont == 0 {
                self.flicker.alvo = 0.55 + 0.45 * self.ruido.uniforme();
                self.flicker_cont = (self.ruido.faixa(0.05, 0.15) * self.taxa) as usize + 1;
            }
            let fl = self.flicker.proximo();
            let mut v = self.chiado.passa_banda(self.ruido.branco()) * 0.10 * i * fl;
            v += self.rugido.passa_baixa(self.ruido.branco()) * 1.6 * i_rugido * fl;
            let mut disparo = usize::MAX;
            let mut amp = 0.0;
            if i > 1e-3 && self.ruido.uniforme() < prob {
                disparo = self.prox;
                self.prox = (self.prox + 1) % MAX_ESTALOS;
                let u = self.ruido.uniforme();
                if self.ruido.uniforme() < 0.12 {
                    // "Pop": estalo mais grave e mais longo.
                    let f = self.ruido.faixa_log(350.0, 1200.0);
                    self.estalos[disparo].sintonizar(f, 0.03, self.taxa);
                    amp = 0.6 * i_estalo * (0.3 + 0.7 * u);
                } else {
                    let f = self.ruido.faixa_log(1200.0, 6500.0);
                    let t60 = self.ruido.faixa(0.004, 0.02);
                    self.estalos[disparo].sintonizar(f, t60, self.taxa);
                    amp = 0.9 * i_estalo * (u * u * u) + 0.05 * i_estalo;
                }
            }
            for (k, e) in self.estalos.iter_mut().enumerate() {
                v += e.processar(if k == disparo { amp } else { 0.0 });
            }
            *s = v;
        }
        for e in &mut self.estalos {
            e.limpar_desnormais();
        }
        self.chiado.limpar_desnormais();
        self.rugido.limpar_desnormais();
        let energia: f32 = self.estalos.iter().map(Ressonador::energia).sum();
        !(self.liberando && self.intensidade.atual < 1e-4 && energia < 1e-5)
    }
}

/// Vento: ruído em banda com centro, largura e intensidade modulados por rajadas.
#[derive(Clone, Debug)]
pub(crate) struct Vento {
    estereo: bool,
    ruido_l: Ruido,
    ruido_r: Ruido,
    bp_l: Svf,
    bp_r: Svf,
    lp_l: Svf,
    lp_r: Svf,
    velocidade: Suave,
    rajadas: f32,
    rajada: Suave,
    rajada_cont: usize,
    taxa: f32,
    liberando: bool,
}

/// Amostras entre recálculos dos filtros do vento.
const PASSO_VENTO: usize = 32;

impl Vento {
    pub(crate) fn novo(
        estereo: bool,
        velocidade: f32,
        rajadas: f32,
        semente: u64,
        taxa: f32,
    ) -> Self {
        let mut r = Ruido::new(semente);
        let mut v = Suave::novo(0.0, 1.2, taxa);
        v.alvo = velocidade.max(0.0);
        Self {
            estereo,
            ruido_l: Ruido::new(r.semente()),
            ruido_r: Ruido::new(r.semente()),
            bp_l: Svf::novo(300.0, 1.0, taxa),
            bp_r: Svf::novo(320.0, 1.0, taxa),
            lp_l: Svf::novo(70.0, 0.7, taxa),
            lp_r: Svf::novo(70.0, 0.7, taxa),
            velocidade: v,
            rajadas: rajadas.clamp(0.0, 1.0),
            rajada: Suave::novo(1.0, 0.7, taxa),
            rajada_cont: 1,
            taxa,
            liberando: false,
        }
    }

    pub(crate) fn definir(&mut self, velocidade: f32, rajadas: f32) {
        self.liberando = false;
        self.velocidade.alvo = velocidade.max(0.0);
        self.rajadas = rajadas.clamp(0.0, 1.0);
    }

    pub(crate) fn liberar(&mut self) {
        self.liberando = true;
        self.velocidade.alvo = 0.0;
    }

    pub(crate) fn estereo(&self) -> bool {
        self.estereo
    }

    /// Nível aproximado para uma velocidade.
    pub(crate) fn nivel_para(velocidade: f32) -> f32 {
        ((velocidade / 20.0).max(0.0).powf(1.5)).min(1.3) * 0.5
    }

    pub(crate) fn render(&mut self, l: &mut [f32], r: &mut [f32]) -> bool {
        let n = l.len();
        let mut i = 0;
        while i < n {
            let fim = (i + PASSO_VENTO).min(n);
            let passos = fim - i;
            let vel = self.velocidade.avancar(passos);
            if self.rajada_cont <= passos {
                let u = self.ruido_l.uniforme();
                self.rajada.alvo = (1.0 + self.rajadas * (u * 2.0 - 1.0) * 0.9).max(0.1);
                self.rajada_cont = (self.ruido_l.faixa(0.4, 2.0) * self.taxa) as usize + 1;
            } else {
                self.rajada_cont -= passos;
            }
            let raj = self.rajada.avancar(passos);
            let efetivo = vel * raj;
            let amp = Self::nivel_para(efetivo) * GANHO_VENTO;
            let centro = 140.0 + 26.0 * efetivo;
            let q = (0.7 + 0.05 * efetivo).min(3.5);
            self.bp_l.ajustar(centro, q, self.taxa);
            self.bp_r.ajustar(centro * 1.09, q, self.taxa);
            for k in i..fim {
                let a = self.ruido_l.branco();
                let b = self.ruido_l.branco();
                l[k] = self.bp_l.passa_banda(a) * amp + self.lp_l.passa_baixa(b) * amp * 1.5;
                if self.estereo {
                    let c = self.ruido_r.branco();
                    let d = self.ruido_r.branco();
                    r[k] = self.bp_r.passa_banda(c) * amp + self.lp_r.passa_baixa(d) * amp * 1.5;
                }
            }
            i = fim;
        }
        self.bp_l.limpar_desnormais();
        self.bp_r.limpar_desnormais();
        self.lp_l.limpar_desnormais();
        self.lp_r.limpar_desnormais();
        !(self.liberando && self.velocidade.atual < 0.05)
    }
}

/// Corpo sonoro do passo: dois impactos (calcanhar e ponta) ou um pequeno respingo.
#[derive(Clone, Debug)]
enum CorpoPasso {
    Modal {
        calcanhar: Impacto,
        ponta: Impacto,
        atraso: usize,
        calc_vivo: bool,
        ponta_viva: bool,
    },
    Agua(Respingo),
}

/// Passo de personagem.
#[derive(Clone, Debug)]
pub(crate) struct Passo {
    corpo: CorpoPasso,
    crunch: f32,
    crunch_env: f32,
    crunch_dec: f32,
    gate: f32,
    gate_cont: usize,
    filtro: Svf,
    ruido: Ruido,
    taxa: f32,
    t: usize,
    nivel: f32,
}

impl Passo {
    pub(crate) fn novo(cat: CategoriaMaterial, intensidade: f32, semente: u64, taxa: f32) -> Self {
        let mut ruido = Ruido::new(semente);
        let i = intensidade.clamp(0.0, 1.0);
        let (corpo, nivel) = if cat == CategoriaMaterial::Agua {
            let r = Respingo::novo(1.2 + 1.5 * i, 0.5, ruido.semente(), taxa);
            let n = r.nivel();
            (CorpoPasso::Agua(r), n)
        } else {
            let calcanhar = Impacto::novo(cat, 0.5 + 3.0 * i, 0.6, 0.7, ruido.semente(), taxa);
            let ponta = Impacto::novo(cat, 0.2 + i, 0.5, 0.45, ruido.semente(), taxa);
            let n = calcanhar.nivel();
            let atraso = ((0.045 + 0.04 * ruido.uniforme()) * taxa) as usize;
            (
                CorpoPasso::Modal {
                    calcanhar,
                    ponta,
                    atraso,
                    calc_vivo: true,
                    ponta_viva: true,
                },
                n,
            )
        };
        let crunch = match cat {
            CategoriaMaterial::Terra => 0.45,
            CategoriaMaterial::Gelo => 0.35,
            CategoriaMaterial::Tecido => 0.12,
            CategoriaMaterial::Carne => 0.05,
            _ => 0.04,
        } * (0.4 + 0.6 * i);
        Self {
            corpo,
            crunch,
            crunch_env: 1.0,
            crunch_dec: fator_decaimento(0.03, taxa),
            gate: 0.0,
            gate_cont: 1,
            filtro: Svf::novo(2200.0, 0.8, taxa),
            ruido,
            taxa,
            t: 0,
            nivel,
        }
    }

    pub(crate) fn nivel(&self) -> f32 {
        self.nivel
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        let n = out.len();
        let vivo_corpo = match &mut self.corpo {
            CorpoPasso::Agua(r) => r.render(out),
            CorpoPasso::Modal {
                calcanhar,
                ponta,
                atraso,
                calc_vivo,
                ponta_viva,
            } => {
                if *calc_vivo {
                    *calc_vivo = calcanhar.render(out);
                } else {
                    out.fill(0.0);
                }
                if *ponta_viva {
                    let mut tmp = [0.0f32; BLOCO];
                    let inicio = (*atraso).saturating_sub(self.t).min(n);
                    if inicio < n {
                        *ponta_viva = ponta.render(&mut tmp[..n - inicio]);
                        for (o, v) in out[inicio..].iter_mut().zip(&tmp[..n - inicio]) {
                            *o += *v;
                        }
                    }
                }
                *calc_vivo || *ponta_viva
            }
        };
        let mut crunch_vivo = false;
        if self.crunch > 0.0 && self.crunch_env > 1e-4 {
            crunch_vivo = true;
            for s in out.iter_mut() {
                self.gate_cont -= 1;
                if self.gate_cont == 0 {
                    let u = self.ruido.uniforme();
                    self.gate = if u < 0.45 { self.ruido.uniforme() } else { 0.0 };
                    self.gate_cont = (self.ruido.faixa(0.001, 0.004) * self.taxa) as usize + 1;
                }
                *s += self.filtro.passa_banda(self.ruido.branco())
                    * self.crunch
                    * self.crunch_env
                    * self.gate;
                self.crunch_env *= self.crunch_dec;
            }
            self.filtro.limpar_desnormais();
        }
        self.t += n;
        vivo_corpo || crunch_vivo
    }
}

/// Bipe sintetizado de interface (usado quando não há som registrado com o nome).
#[derive(Clone, Debug)]
pub(crate) struct Bip {
    notas: [(f32, usize, usize); 3],
    n: usize,
    quadrada: bool,
    fase: f32,
    taxa: f32,
    t: usize,
    max: usize,
}

impl Bip {
    pub(crate) fn novo(nome_hash: u64, tipo: TipoBip, taxa: f32) -> Self {
        let s = |seg: f32| (seg * taxa) as usize;
        let (notas, n, quadrada): ([(f32, usize, usize); 3], usize, bool) = match tipo {
            TipoBip::Clique => ([(1800.0, 0, s(0.025)), (0.0, 0, 0), (0.0, 0, 0)], 1, false),
            TipoBip::Confirmar => (
                [(880.0, 0, s(0.07)), (1320.0, s(0.07), s(0.14)), (0.0, 0, 0)],
                2,
                false,
            ),
            TipoBip::Cancelar => (
                [(660.0, 0, s(0.07)), (440.0, s(0.07), s(0.14)), (0.0, 0, 0)],
                2,
                false,
            ),
            TipoBip::Erro => (
                [(220.0, 0, s(0.12)), (0.0, 0, 0), (207.0, s(0.15), s(0.2))],
                3,
                true,
            ),
            TipoBip::Abrir => (
                [
                    (600.0, 0, s(0.05)),
                    (900.0, s(0.05), s(0.05)),
                    (1200.0, s(0.1), s(0.08)),
                ],
                3,
                false,
            ),
            TipoBip::Generico => {
                let f = 600.0 + (nome_hash % 1000) as f32;
                ([(f, 0, s(0.06)), (0.0, 0, 0), (0.0, 0, 0)], 1, false)
            }
        };
        let max = notas[..n].iter().map(|(_, i, d)| i + d).max().unwrap_or(0) + 1;
        Self {
            notas,
            n,
            quadrada,
            fase: 0.0,
            taxa,
            t: 0,
            max,
        }
    }

    pub(crate) fn render(&mut self, out: &mut [f32]) -> bool {
        let ataque = (0.003 * self.taxa).max(1.0);
        for s in out.iter_mut() {
            let mut v = 0.0;
            for &(f, inicio, dur) in &self.notas[..self.n] {
                if f <= 0.0 || self.t < inicio || self.t >= inicio + dur {
                    continue;
                }
                let local = (self.t - inicio) as f32;
                let resto = 1.0 - local / dur as f32;
                let env = (local / ataque).min(1.0) * resto * resto;
                self.fase += f / self.taxa;
                if self.fase >= 1.0 {
                    self.fase -= 1.0;
                }
                let onda = (self.fase * TAU).sin();
                let onda = if self.quadrada {
                    (onda * 3.0).clamp(-1.0, 1.0) * 0.6
                } else {
                    onda
                };
                v += onda * env * 0.35;
            }
            *s = v;
            self.t += 1;
        }
        self.t < self.max
    }
}

/// Família de bipe de interface, deduzida do nome do som.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipoBip {
    Clique,
    Confirmar,
    Cancelar,
    Erro,
    Abrir,
    Generico,
}

impl TipoBip {
    pub(crate) fn de_nome(nome: &str) -> Self {
        let n = nome.to_lowercase();
        if n.contains("clique") || n.contains("click") || n.contains("hover") || n.contains("foco")
        {
            TipoBip::Clique
        } else if n.contains("confirm") || n.contains("ok") || n.contains("aceitar") {
            TipoBip::Confirmar
        } else if n.contains("cancel") || n.contains("voltar") || n.contains("fechar") {
            TipoBip::Cancelar
        } else if n.contains("erro") || n.contains("negado") || n.contains("error") {
            TipoBip::Erro
        } else if n.contains("abrir") || n.contains("menu") || n.contains("open") {
            TipoBip::Abrir
        } else {
            TipoBip::Generico
        }
    }
}

/// Tocador de um buffer pré-carregado (música, fala, som de interface).
#[derive(Clone, Debug)]
pub(crate) struct TocadorAmostra {
    pub(crate) buffer: Arc<SampleBuffer>,
    pos: usize,
    repetir: bool,
    pub(crate) ganho: f32,
    terminou: bool,
}

impl TocadorAmostra {
    pub(crate) fn novo(buffer: Arc<SampleBuffer>, repetir: bool, ganho: f32) -> Self {
        let terminou = buffer.quadros() == 0;
        Self {
            buffer,
            pos: 0,
            repetir,
            ganho,
            terminou,
        }
    }

    /// Próximo quadro (esquerdo, direito) já com o ganho do tocador.
    #[inline]
    pub(crate) fn proximo(&mut self) -> (f32, f32) {
        if self.terminou {
            return (0.0, 0.0);
        }
        let (l, r) = self.buffer.quadro(self.pos);
        self.pos += 1;
        if self.pos >= self.buffer.quadros() {
            if self.repetir {
                self.pos = 0;
            } else {
                self.terminou = true;
            }
        }
        (l * self.ganho, r * self.ganho)
    }

    pub(crate) fn terminou(&self) -> bool {
        self.terminou
    }

    pub(crate) fn estereo(&self) -> bool {
        self.buffer.canais() == 2
    }

    pub(crate) fn render(&mut self, l: &mut [f32], r: &mut [f32]) -> bool {
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            let (x, y) = self.proximo();
            *a = x;
            *b = y;
        }
        !self.terminou
    }
}

/// Tocador de efeito por amostra: tom (velocidade de leitura com interpolação cúbica), laço,
/// rampas de entrada e saída e parada com fade.
#[derive(Clone, Debug)]
pub(crate) struct TocadorSom {
    buffer: Arc<SampleBuffer>,
    pos: f64,
    passo: f64,
    repetir: bool,
    /// Soma os canais (fonte com posição no mundo).
    mono: bool,
    env: f32,
    d_env: f32,
    /// Rampa antes do fim natural, em quadros de saída (0 = sem rampa).
    saida: f32,
    terminou: bool,
}

/// Interpolação cúbica de Hermite entre `b` e `c`.
#[inline]
fn hermite(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

impl TocadorSom {
    /// `entrada` e `saida` são rampas em quadros de saída.
    pub(crate) fn novo(
        buffer: Arc<SampleBuffer>,
        tom: f32,
        repetir: bool,
        mono: bool,
        entrada: f32,
        saida: f32,
    ) -> Self {
        let terminou = buffer.quadros() == 0;
        let mut t = Self {
            buffer,
            pos: 0.0,
            passo: 1.0,
            repetir,
            mono,
            env: if entrada >= 1.0 { 0.0 } else { 1.0 },
            d_env: if entrada >= 1.0 { 1.0 / entrada } else { 0.0 },
            saida: if repetir { 0.0 } else { saida.max(0.0) },
            terminou,
        };
        t.definir_tom(tom);
        t
    }

    pub(crate) fn definir_tom(&mut self, tom: f32) {
        self.passo = if tom.is_finite() {
            tom.clamp(0.05, 16.0) as f64
        } else {
            1.0
        };
    }

    /// Some em `quadros` quadros de saída (não alonga uma parada já em curso).
    pub(crate) fn parar(&mut self, quadros: f32) {
        let d = -1.0 / quadros.max(1.0);
        if self.d_env >= 0.0 || d < self.d_env {
            self.d_env = d;
        }
    }

    pub(crate) fn estereo(&self) -> bool {
        !self.mono && self.buffer.canais() == 2
    }

    #[inline]
    fn quadro(&self, i: i64) -> (f32, f32) {
        let n = self.buffer.quadros() as i64;
        let i = if self.repetir {
            i.rem_euclid(n)
        } else if i < 0 || i >= n {
            return (0.0, 0.0);
        } else {
            i
        };
        self.buffer.quadro(i as usize)
    }

    pub(crate) fn render(&mut self, l: &mut [f32], r: &mut [f32]) -> bool {
        let n = self.buffer.quadros() as f64;
        for (a, b) in l.iter_mut().zip(r.iter_mut()) {
            if self.terminou {
                *a = 0.0;
                *b = 0.0;
                continue;
            }
            let i = self.pos.floor();
            let t = (self.pos - i) as f32;
            let i = i as i64;
            let (mut x, mut y) = if t == 0.0 {
                self.quadro(i)
            } else {
                let (p, q, s, u) = (
                    self.quadro(i - 1),
                    self.quadro(i),
                    self.quadro(i + 1),
                    self.quadro(i + 2),
                );
                (
                    hermite(p.0, q.0, s.0, u.0, t),
                    hermite(p.1, q.1, s.1, u.1, t),
                )
            };
            if self.mono {
                x = 0.5 * (x + y);
                y = x;
            }
            let mut g = self.env;
            if self.saida >= 1.0 {
                g *= (((n - self.pos) / self.passo) as f32 / self.saida).min(1.0);
            }
            *a = x * g;
            *b = y * g;
            self.env = (self.env + self.d_env).clamp(0.0, 1.0);
            if self.d_env > 0.0 && self.env >= 1.0 {
                self.d_env = 0.0;
            }
            self.pos += self.passo;
            if self.pos >= n {
                if self.repetir {
                    self.pos %= n;
                } else {
                    self.terminou = true;
                }
            }
            if self.d_env < 0.0 && self.env <= 0.0 {
                self.terminou = true;
            }
        }
        !self.terminou
    }
}

/// Gerador de uma voz do mixer.
#[derive(Clone, Debug)]
pub(crate) enum Gerador {
    Impacto(Impacto),
    Quebra(Quebra),
    Respingo(Respingo),
    Passo(Passo),
    Fogo(Fogo),
    Corrente(Corrente),
    Raspagem(Raspagem),
    Vento(Vento),
    Bip(Bip),
    Amostra(TocadorAmostra),
    Som(TocadorSom),
}

impl Gerador {
    /// Buffer que o gerador segura, para devolvê-lo à thread principal.
    pub(crate) fn em_buffer(self) -> Option<Arc<SampleBuffer>> {
        match self {
            Gerador::Amostra(t) => Some(t.buffer),
            Gerador::Som(t) => Some(t.buffer),
            _ => None,
        }
    }

    /// Se o gerador produz estéreo próprio (sem pan).
    pub(crate) fn estereo(&self) -> bool {
        match self {
            Gerador::Vento(v) => v.estereo(),
            Gerador::Amostra(t) => t.estereo(),
            Gerador::Som(t) => t.estereo(),
            _ => false,
        }
    }

    /// Gera um bloco. Mono escreve só em `l`; estéreo escreve em `l` e `r`. Devolve se ainda
    /// há som por vir.
    pub(crate) fn render(&mut self, l: &mut [f32], r: &mut [f32]) -> bool {
        match self {
            Gerador::Impacto(g) => g.render(l),
            Gerador::Quebra(g) => g.render(l),
            Gerador::Respingo(g) => g.render(l),
            Gerador::Passo(g) => g.render(l),
            Gerador::Fogo(g) => g.render(l),
            Gerador::Corrente(g) => g.render(l),
            Gerador::Raspagem(g) => g.render(l),
            Gerador::Vento(g) => g.render(l, r),
            Gerador::Bip(g) => g.render(l),
            // Mono repete a amostra nos dois lados; o mixer usa só `l` e aplica o pan.
            Gerador::Amostra(t) => t.render(l, r),
            Gerador::Som(t) => t.render(l, r),
        }
    }

    /// Atualiza parâmetros de fontes contínuas (intensidade 0..1; vento usa m/s e rajadas).
    pub(crate) fn definir(&mut self, intensidade: f32, rajadas: f32) {
        match self {
            Gerador::Fogo(g) => g.definir(intensidade),
            Gerador::Corrente(g) => g.definir(intensidade),
            Gerador::Raspagem(g) => g.definir(intensidade),
            Gerador::Vento(g) => g.definir(intensidade, rajadas),
            _ => {}
        }
    }

    /// Começa a encerrar uma fonte contínua (o som some suavemente).
    pub(crate) fn liberar(&mut self) {
        match self {
            Gerador::Fogo(g) => g.liberar(),
            Gerador::Corrente(g) => g.liberar(),
            Gerador::Raspagem(g) => g.liberar(),
            Gerador::Vento(g) => g.liberar(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn rampa(n: usize) -> Arc<SampleBuffer> {
        let d = (0..n).map(|i| i as f32 / n as f32).collect();
        Arc::new(SampleBuffer::mono(48_000, d).expect("buffer"))
    }

    fn tocar(t: &mut TocadorSom, n: usize) -> (Vec<f32>, bool) {
        let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
        let vivo = t.render(&mut l, &mut r);
        (l, vivo)
    }

    #[test]
    fn tom_um_copia_o_buffer() {
        let b = rampa(100);
        let mut t = TocadorSom::novo(b.clone(), 1.0, false, false, 0.0, 0.0);
        let (l, vivo) = tocar(&mut t, 120);
        assert_eq!(&l[..100], b.dados());
        assert!(l[100..].iter().all(|s| *s == 0.0));
        assert!(!vivo);
    }

    #[test]
    fn tom_dois_termina_na_metade_do_tempo() {
        let mut t = TocadorSom::novo(rampa(100), 2.0, false, false, 0.0, 0.0);
        assert!(tocar(&mut t, 49).1);
        assert!(!tocar(&mut t, 1).1);
    }

    #[test]
    fn laco_continua_ate_parar_com_fade() {
        let d = vec![1.0; 64];
        let b = Arc::new(SampleBuffer::mono(48_000, d).expect("buffer"));
        let mut t = TocadorSom::novo(b, 1.3, true, false, 0.0, 0.0);
        let (l, vivo) = tocar(&mut t, 1000);
        assert!(vivo && l.iter().all(|s| (s - 1.0).abs() < 1e-5));
        t.parar(100.0);
        let (l, vivo) = tocar(&mut t, 200);
        assert!(!vivo);
        assert!(l.windows(2).all(|p| (p[0] - p[1]).abs() < 0.02));
    }
}
