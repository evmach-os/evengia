//! O passo de quem anda: onde cada pé está, quando sai do chão e quando pisa.
//!
//! O ciclo avança pela distância andada, no passo da simulação, e é um só: dele saem as formas que tocam as partículas
//! e o evento da pisada, de que se servem o som, a pegada e a animação. O pé apoiado fica parado no chão; o outro
//! levanta, passa pelo ar e desce até onde vai apoiar.

use crate::scene::PesDef;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::collider::Collider;

/// Altura de referência das medidas do corpo, m.
const ALTURA: f32 = 1.75;
// Os clipes `andar` e `correr` dos personagens prontos são desenhados com estes números (`PASSADA`, `ANDA`,
// `PASSADA_FAIXA` e `APOIO`): mudou aqui, refaça os clipes, senão o pé desliza.

/// Passada a [`ANDA`] m/s, em alturas (0,7 m), e quanto cresce com a velocidade.
const PASSADA: (f32, f32) = (0.4, 0.42);
const ANDA: f32 = 1.4;
/// Menor e maior passada, em alturas.
const PASSADA_FAIXA: (f32, f32) = (0.12, 0.8);
/// Fração do ciclo que o pé passa no chão, andando e correndo.
const APOIO: (f32, f32) = (0.62, 0.35);
/// `v² / (g × perna)` em que começa e termina a mudança de andar para correr.
const FROUDE: (f32, f32) = (0.35, 1.0);
/// Comprimento da perna, em alturas.
const PERNA: f32 = 0.53;
/// Quanto o pé levanta, em alturas, andando e correndo.
const LEVANTA: (f32, f32) = (0.07, 0.14);
// O voo do pé, andando e correndo. Correndo ele quase não encosta na água enquanto avança: sobe antes de sair do lugar
// e desce devagar.
/// Parte do voo, no começo e no fim, em que o pé não avança.
const ESPERA: (f32, f32) = (0.0, 0.16);
/// Parte do voo em que o pé sobe.
const SOBE: (f32, f32) = (0.3, 0.25);
/// Parte do voo em que o pé desce.
const DESCE: (f32, f32) = (0.3, 0.5);
/// Parte do avanço em que o pé ganha velocidade, e a mesma em que a perde.
const RAMPA: (f32, f32) = (0.5, 0.25);
/// Ciclo de quem só acerta os pés no lugar, s.
const ACERTA_S: f32 = 0.7;
/// Pé parado mais longe do lugar que isto dá um passo para acertar, em alturas.
const FORA: f32 = 0.09;
/// Abaixo disto está parado, m/s.
const PARADO: f32 = 0.1;
/// Salto que não é passo, m por passo da simulação.
const SALTO: f32 = 2.0;
/// Altura do joelho, em alturas: dali para cima quem toca é o corpo.
pub(super) const JOELHO: f32 = 0.28;

/// Medidas dos pés de um personagem.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Medidas {
    pub altura: f32,
    /// Comprimento e largura da sola, m.
    pub sola: (f32, f32),
    /// Do meio do corpo até o pé, m.
    pub abre: f32,
    /// Quatro patas: metade da distância entre as da frente e as de trás, m (0 = dois pés).
    pub patas: f32,
    /// Passada fixa, m.
    pub passada: Option<f32>,
}

impl Medidas {
    /// As de `d`, e as de uma pessoa com esta altura no que ele não diz. `passada` da cena, se houver, vale mais.
    pub fn da_cena(altura: f32, d: Option<&PesDef>, passada: f32) -> Self {
        let mut m = Self::de(altura);
        if let Some(d) = d {
            m.sola = d.sola.map_or(m.sola, |(c, l)| (c.max(0.02), l.max(0.02)));
            m.abre = d.abertura.unwrap_or(m.abre).max(0.0);
            m.patas = d.patas.max(0.0);
            m.passada = d.passada;
        }
        if passada > 0.0 {
            m.passada = Some(passada);
        }
        m
    }

    /// As de uma pessoa com esta altura.
    pub fn de(altura: f32) -> Self {
        let k = altura / ALTURA;
        Self {
            altura,
            sola: (0.28 * k, 0.11 * k),
            abre: 0.1 * k,
            patas: 0.0,
            passada: None,
        }
    }

    fn quantos(&self) -> usize {
        if self.patas > 0.0 { 4 } else { 2 }
    }

    /// Defasagem, para a frente e para o lado (−1 esquerdo, 1 direito) de cada pé.
    fn pe(&self, k: usize) -> (f32, f32, f32) {
        // de quatro: traseira esquerda, dianteira esquerda, traseira direita, dianteira direita
        const PATAS: [(f32, f32, f32); 4] = [
            (0.0, -1.0, -1.0),
            (0.25, 1.0, -1.0),
            (0.5, -1.0, 1.0),
            (0.75, 1.0, 1.0),
        ];
        if self.patas > 0.0 {
            let (f, a, l) = PATAS[k];
            (f, a * self.patas, l * self.abre)
        } else if k == 0 {
            (0.0, 0.0, -self.abre)
        } else {
            (0.5, 0.0, self.abre)
        }
    }

    /// Passada nesta velocidade, m.
    pub fn passada(&self, v: f32) -> f32 {
        let livre = || {
            let ref_ = ANDA * (self.altura / ALTURA).sqrt();
            let l = PASSADA.0 * (v / ref_).max(0.0).powf(PASSADA.1);
            self.altura * l.clamp(PASSADA_FAIXA.0, PASSADA_FAIXA.1)
        };
        self.passada.filter(|p| *p > 0.0).unwrap_or_else(livre)
    }

    /// Se a esta velocidade o corpo já trota. `trotando` dá folga para não ficar trocando na divisa.
    pub fn trota(&self, v: f32, trotando: bool) -> bool {
        let fr = (FROUDE.0 + FROUDE.1) * 0.5;
        let divisa = (fr * 9.81 * PERNA * self.altura).sqrt();
        v > divisa * if trotando { 0.95 } else { 1.05 }
    }

    /// 0 andando, 1 correndo.
    fn corre(&self, v: f32) -> f32 {
        let fr = v * v / (9.81 * PERNA * self.altura);
        ((fr - FROUDE.0) / (FROUDE.1 - FROUDE.0)).clamp(0.0, 1.0)
    }
}

/// O corpo neste passo.
#[derive(Clone, Copy, Debug)]
pub(super) struct Corpo {
    /// Meio dos pés.
    pub pos: Vec3,
    /// Velocidade própria, sem a do chão que se move, m/s.
    pub vel: Vec3,
    /// Do chão em que pisa.
    pub chao: Vec3,
    /// Para onde a frente aponta, na horizontal.
    pub frente: Vec3,
    /// Normal do chão.
    pub normal: Vec3,
    pub no_chao: bool,
    /// Visto de lado: os dois pés no mesmo plano.
    pub plano: bool,
}

impl Corpo {
    fn rumo(&self) -> Vec3 {
        let v = self.vel.with_y(0.0);
        if v.length() > PARADO {
            v.normalize()
        } else {
            self.frente
        }
    }
}

/// Um pé.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Pe {
    /// Meio da sola, no chão se está apoiado.
    pub pos: Vec3,
    /// No último passo.
    pub vel: Vec3,
    /// De onde saiu, e em que parte do voo: quem começa a andar no meio do ciclo não salta até lá.
    de: Vec3,
    desde: f32,
    no_ar: bool,
}

/// O que um pé fez ao pisar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pisada {
    pub pe: usize,
    pub direito: bool,
    pub pos: Vec3,
    /// Para onde o corpo ia; parado, para onde a frente aponta.
    pub rumo: Vec3,
    /// Velocidade do corpo em direção ao chão se caiu; senão, a de andar.
    pub vel: f32,
}

/// Estado do ciclo de um personagem.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Ciclo {
    /// 0..1: um ciclo tem duas passadas.
    pub fase: f32,
    /// Ciclos por segundo, sem os trancos de um passo para o outro.
    pub ritmo: f32,
    pub pes: Vec<Pe>,
    corpo: Vec3,
    voando: bool,
    caindo: f32,
}

/// Lugar de repouso de um pé, na altura do chão em volta do corpo.
fn lugar(c: &Corpo, para_frente: f32, para_o_lado: f32) -> Vec3 {
    let lado = if c.plano {
        Vec3::ZERO
    } else {
        c.frente.cross(Vec3::Y)
    };
    no_chao(c, c.pos + c.frente * para_frente + lado * para_o_lado)
}

/// `p` levado ao plano do chão em que o corpo está.
fn no_chao(c: &Corpo, p: Vec3) -> Vec3 {
    let n = if c.normal.y > 0.3 { c.normal } else { Vec3::Y };
    let d = p - c.pos;
    p.with_y(c.pos.y - (n.x * d.x + n.z * d.z) / n.y)
}

/// Os pés de um personagem no estado do mundo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Passo {
    pub ciclo: Ciclo,
    /// Velocidade, em volta do corpo, e giro de cada forma do personagem, na ordem delas; vazio = todas vão com o corpo.
    pub velocidades: Vec<(Vec3, Vec3)>,
}

impl Ciclo {
    /// Avança um passo da simulação e diz quem pisou.
    pub fn avancar(&mut self, m: &Medidas, c: &Corpo, dt: f32) -> Vec<Pisada> {
        let n = m.quantos();
        let casa = |k: usize| {
            let (_, a, l) = m.pe(k);
            lugar(c, a, l)
        };
        if self.pes.len() != n || self.corpo.distance(c.pos) > SALTO {
            *self = Self {
                pes: (0..n)
                    .map(|k| Pe {
                        pos: casa(k),
                        ..Pe::default()
                    })
                    .collect(),
                corpo: c.pos,
                voando: !c.no_chao,
                ..Self::default()
            };
            return Vec::new();
        }
        let antes: Vec<Vec3> = self.pes.iter().map(|p| p.pos).collect();
        // a plataforma leva os pés sem que eles andem
        for p in &mut self.pes {
            p.pos += c.chao * dt;
            p.de += c.chao * dt;
        }
        let andou = (c.pos - self.corpo - c.chao * dt).with_y(0.0);
        self.corpo = c.pos;
        let mut pisadas = Vec::new();
        if !c.no_chao {
            // no ar os pés vão com o corpo
            self.voando = true;
            self.caindo = self.caindo.max(-c.vel.y);
            for (k, p) in self.pes.iter_mut().enumerate() {
                p.pos += (casa(k) - p.pos) * (1.0 - (-12.0 * dt).exp()) + c.vel * dt * 0.5;
                p.pos.y = c.pos.y;
                p.no_ar = true;
                p.de = p.pos;
            }
        } else if self.voando {
            // caiu: batem todos juntos
            for (k, p) in self.pes.iter_mut().enumerate() {
                p.pos = no_chao(c, p.pos);
                p.no_ar = false;
                pisadas.push(Pisada {
                    pe: k,
                    direito: m.pe(k).2 > 0.0,
                    pos: p.pos,
                    rumo: c.rumo(),
                    vel: self.caindo,
                });
            }
            (self.voando, self.caindo, self.fase) = (false, 0.0, 0.0);
        } else {
            self.andar(m, c, andou, dt, &mut pisadas);
        }
        for (p, a) in self.pes.iter_mut().zip(antes) {
            p.vel = (p.pos - a) / dt.max(1e-6);
        }
        pisadas
    }

    fn andar(&mut self, m: &Medidas, c: &Corpo, andou: Vec3, dt: f32, pisadas: &mut Vec<Pisada>) {
        let v = c.vel.with_y(0.0).length();
        let anda = v > PARADO;
        let corre = m.corre(v);
        let mistura = |(a, b): (f32, f32)| a + (b - a) * corre;
        let apoio = if anda { mistura(APOIO) } else { APOIO.0 };
        let l = if anda { m.passada(v) } else { 0.0 };
        let rumo = if anda {
            c.vel.with_y(0.0) / v
        } else {
            Vec3::ZERO
        };
        let casa = |k: usize| {
            let (_, a, l) = m.pe(k);
            lugar(c, a, l)
        };
        // parado, só mexe os pés que ficaram fora do lugar
        let torto = self
            .pes
            .iter()
            .enumerate()
            .any(|(k, p)| p.no_ar || p.pos.distance(casa(k)) > FORA * m.altura);
        let df = if anda {
            andou.length() / (2.0 * l)
        } else if torto {
            dt / ACERTA_S
        } else {
            self.ritmo = 0.0;
            return;
        };
        let ritmo = df / dt.max(1e-6);
        self.ritmo = if self.ritmo > 0.0 {
            self.ritmo + (ritmo - self.ritmo) * (1.0 - (-8.0 * dt).exp())
        } else {
            ritmo
        };
        // no máximo meia passada por vez: nenhuma pisada se perde
        self.fase = (self.fase + df.min(0.24)).rem_euclid(1.0);
        for k in 0..self.pes.len() {
            let (atraso, _, lado) = m.pe(k);
            let f = (self.fase + atraso).rem_euclid(1.0);
            let destino = no_chao(c, casa(k) + rumo * ((1.0 - f) * 2.0 * l + apoio * l));
            let p = &mut self.pes[k];
            if f < apoio {
                if p.no_ar {
                    p.no_ar = false;
                    // pisa onde chegou, sem dar salto
                    p.pos = no_chao(c, p.pos);
                    pisadas.push(Pisada {
                        pe: k,
                        direito: lado > 0.0,
                        pos: p.pos,
                        rumo: c.rumo(),
                        vel: v,
                    });
                }
                continue;
            }
            let u = (f - apoio) / (1.0 - apoio);
            if !p.no_ar {
                p.no_ar = true;
                p.de = p.pos;
                p.desde = u;
            }
            let u = ((u - p.desde) / (1.0 - p.desde).max(1e-3)).clamp(0.0, 1.0);
            // sai e chega parado; sobe antes de avançar e desce no lugar, para não arrastar o que está no chão
            let d = mistura(ESPERA);
            let q = ((u - d) / (1.0 - 2.0 * d)).clamp(0.0, 1.0);
            let r = mistura(RAMPA);
            // acelera e freia em rampas suaves de `r` do voo, com velocidade constante no meio
            let rampa = |q: f32| {
                let t = (q / r).min(1.0);
                (r * (t * t * t - 0.5 * t * t * t * t) + (q - r).max(0.0)) / (1.0 - r)
            };
            let s = if q < 0.5 {
                rampa(q)
            } else {
                1.0 - rampa(1.0 - q)
            };
            let sobe = (u / mistura(SOBE)).min((1.0 - u) / mistura(DESCE)).min(1.0);
            let alto = mistura(LEVANTA) * m.altura * sobe * sobe * (3.0 - 2.0 * sobe);
            p.pos = no_chao(c, p.de.lerp(destino, s)) + Vec3::Y * alto;
        }
    }

    /// Sola e canela de cada pé em volta de `c.pos`, com a velocidade e o giro que as trouxeram até aqui.
    pub fn formas(&self, m: &Medidas, c: &Corpo) -> Vec<(Collider, (Vec3, Vec3))> {
        let r = m.sola.1 * 0.5;
        let meia = (m.sola.0 * 0.5 - r).max(0.0);
        let joelho = JOELHO * m.altura;
        let mut v = Vec::with_capacity(self.pes.len() * 2);
        for (k, p) in self.pes.iter().enumerate() {
            let (_, a, l) = m.pe(k);
            let pe = p.pos - c.pos + Vec3::Y * r;
            v.push((
                Collider::Capsule {
                    a: pe - c.frente * meia,
                    b: pe + c.frente * meia,
                    radius: r,
                },
                (p.vel, Vec3::ZERO),
            ));
            // a canela liga o tornozelo ao corpo, um pouco para dentro dele
            let quadril = lugar(c, a, l) - c.pos + Vec3::Y * (PERNA * m.altura);
            let sobe = (joelho * 1.2 - pe.y) / (quadril.y - pe.y).max(0.01);
            let sobe = sobe.clamp(0.0, 1.0);
            let b = pe.lerp(quadril, sobe);
            // embaixo ela vai com o pé e em cima com o corpo
            let (d, dv) = (b - pe, (c.vel + c.chao - p.vel) * sobe);
            let giro = d.cross(dv) / d.length_squared().max(1e-6);
            v.push((
                Collider::Capsule {
                    a: pe,
                    b,
                    radius: r * 0.9,
                },
                (p.vel - giro.cross(pe), giro),
            ));
        }
        v
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    fn corpo(pos: Vec3, vel: Vec3) -> Corpo {
        Corpo {
            pos,
            vel,
            chao: Vec3::ZERO,
            frente: Vec3::X,
            normal: Vec3::Y,
            no_chao: true,
            plano: false,
        }
    }

    /// Anda `n` passos a `v` e devolve as pisadas e as posições de cada pé.
    fn andar(m: &Medidas, v: f32, n: usize) -> (Vec<Pisada>, Vec<Vec<Pe>>) {
        let mut c = Ciclo::default();
        let (mut p, mut pisadas, mut hist) = (Vec3::ZERO, Vec::new(), Vec::new());
        c.avancar(m, &corpo(p, Vec3::ZERO), DT);
        for _ in 0..n {
            p.x += v * DT;
            pisadas.extend(c.avancar(m, &corpo(p, Vec3::X * v), DT));
            hist.push(c.pes.clone());
        }
        (pisadas, hist)
    }

    #[test]
    fn pisadas_alternam_a_uma_passada_umas_das_outras() {
        let m = Medidas::de(1.75);
        for (v, l) in [(1.4, 0.70), (4.0, 1.09), (6.0, 1.29)] {
            assert!((m.passada(v) - l).abs() < 0.02, "{v}: {}", m.passada(v));
            let (p, _) = andar(&m, v, 600);
            assert!(
                p.len() as f32 > 600.0 * DT * v / l - 3.0,
                "{v}: {}",
                p.len()
            );
            for w in p[4..].windows(2) {
                assert_ne!(w[0].pe, w[1].pe, "a {v} m/s");
                let d = w[1].pos.x - w[0].pos.x;
                // o passo da simulação arredonda o instante
                assert!((d - l).abs() < 0.03 + 2.0 * v * DT, "a {v} m/s: {d} de {l}");
            }
        }
    }

    #[test]
    fn pe_apoiado_nao_escorrega_e_o_outro_nao_enterra() {
        let m = Medidas::de(1.75);
        for v in [0.5, 1.4, 3.0, 7.0] {
            let (_, h) = andar(&m, v, 600);
            for w in h.windows(2) {
                for (a, b) in w[0].iter().zip(&w[1]) {
                    assert!(b.pos.y >= -1e-4, "a {v}: enterra {}", b.pos.y);
                    if !a.no_ar && !b.no_ar {
                        assert_eq!(a.pos, b.pos, "a {v}: escorrega");
                    }
                    // nem salta: a passagem do pé chega a umas quatro vezes a velocidade do corpo
                    assert!(b.vel.length() < 6.5 * v + 1.0, "a {v}: {}", b.vel.length());
                }
            }
        }
    }

    #[test]
    fn chega_ao_chao_devagar() {
        let m = Medidas::de(1.75);
        for v in [1.4, 6.0] {
            let (_, h) = andar(&m, v, 600);
            let mut pior = 0.0f32;
            for w in h.windows(2) {
                for (a, b) in w[0].iter().zip(&w[1]) {
                    if a.no_ar && !b.no_ar {
                        pior = pior.max(-b.vel.y);
                    }
                }
            }
            assert!(pior < v, "a {v} m/s o pé bate a {pior}");
        }
    }

    /// Abaixo de 10 cm, a altura de uma poça, o pé avança pouco: não varre o que está no chão.
    #[test]
    fn pe_sobe_antes_de_avancar() {
        let m = Medidas::de(1.75);
        for v in [1.4, 4.0, 6.0] {
            let (_, h) = andar(&m, v, 600);
            let (mut baixo, mut voos) = (0.0f32, 0);
            for w in h.windows(2) {
                for (a, b) in w[0].iter().zip(&w[1]) {
                    voos += usize::from(!a.no_ar && b.no_ar);
                    if b.no_ar && a.pos.y.min(b.pos.y) < 0.1 {
                        baixo += b.pos.x - a.pos.x;
                    }
                }
            }
            let por_voo = baixo / voos as f32;
            assert!(
                por_voo < 0.35 * m.passada(v),
                "a {v} m/s o pé avança {por_voo} m rente ao chão"
            );
        }
    }

    #[test]
    fn parado_junta_os_pes_e_para() {
        let m = Medidas::de(1.75);
        let mut c = Ciclo::default();
        let mut p = Vec3::ZERO;
        c.avancar(&m, &corpo(p, Vec3::ZERO), DT);
        for _ in 0..70 {
            p.x += 1.4 * DT;
            c.avancar(&m, &corpo(p, Vec3::X * 1.4), DT);
        }
        for _ in 0..180 {
            c.avancar(&m, &corpo(p, Vec3::ZERO), DT);
        }
        let quieto = c.clone();
        assert!(
            c.pes.iter().all(|q| !q.no_ar && q.pos.distance(p) < 0.3),
            "{c:?}"
        );
        c.avancar(&m, &corpo(p, Vec3::ZERO), DT);
        assert_eq!(
            c.pes.iter().map(|q| q.pos).collect::<Vec<_>>(),
            quieto.pes.iter().map(|q| q.pos).collect::<Vec<_>>()
        );
    }

    #[test]
    fn quem_cai_bate_os_dois_pes_juntos() {
        let m = Medidas::de(1.75);
        let mut c = Ciclo::default();
        c.avancar(&m, &corpo(Vec3::ZERO, Vec3::ZERO), DT);
        for k in 1..30 {
            let ar = Corpo {
                no_chao: false,
                ..corpo(Vec3::Y * 0.5, Vec3::NEG_Y * k as f32 * 0.1)
            };
            assert!(c.avancar(&m, &ar, DT).is_empty());
        }
        let p = c.avancar(&m, &corpo(Vec3::ZERO, Vec3::ZERO), DT);
        assert_eq!(p.len(), 2);
        assert!(
            p.iter()
                .all(|p| (p.vel - 2.9).abs() < 1e-3 && p.pos.y == 0.0)
        );
    }

    #[test]
    fn save_no_meio_da_passada_continua_igual() {
        let m = Medidas::de(1.2);
        let mut a = Ciclo::default();
        let mut p = Vec3::ZERO;
        for k in 0..200 {
            p.x += 2.0 * DT;
            if k == 77 {
                a = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
            }
            a.avancar(&m, &corpo(p, Vec3::X * 2.0), DT);
        }
        let mut b = Ciclo::default();
        let mut p = Vec3::ZERO;
        for _ in 0..200 {
            p.x += 2.0 * DT;
            b.avancar(&m, &corpo(p, Vec3::X * 2.0), DT);
        }
        assert_eq!(a, b);
    }

    #[test]
    fn quatro_patas_pisam_uma_de_cada_vez() {
        let m = Medidas {
            patas: 0.45,
            ..Medidas::de(1.0)
        };
        let (p, h) = andar(&m, 1.0, 900);
        assert!(h[0].len() == 4 && p.len() > 30);
        for w in p[8..].windows(4) {
            let mut quem: Vec<usize> = w.iter().map(|p| p.pe).collect();
            quem.sort_unstable();
            assert_eq!(quem, [0, 1, 2, 3]);
        }
    }

    #[test]
    fn trota_a_partir_de_uma_velocidade_e_nao_oscila_na_divisa() {
        let m = Medidas::de(1.75);
        assert!(!m.trota(1.4, true) && m.trota(3.0, false));
        assert!(!m.trota(2.48, false) && m.trota(2.48, true));
    }

    #[test]
    fn passada_da_cena_manda() {
        let m = Medidas {
            passada: Some(0.5),
            ..Medidas::de(1.75)
        };
        let (p, _) = andar(&m, 2.0, 600);
        assert!((38..=41).contains(&p.len()), "{}", p.len());
    }

    #[test]
    fn plataforma_leva_os_pes_sem_andar() {
        let m = Medidas::de(1.75);
        let mut c = Ciclo::default();
        let v = Vec3::new(3.0, 0.5, 0.0);
        let mut p = Vec3::ZERO;
        c.avancar(&m, &corpo(p, Vec3::ZERO), DT);
        for _ in 0..120 {
            p += v * DT;
            let x = Corpo {
                chao: v,
                ..corpo(p, Vec3::ZERO)
            };
            assert!(c.avancar(&m, &x, DT).is_empty());
            for q in &c.pes {
                assert!(
                    (q.vel - v).length() < 1e-2 && q.pos.distance(p) < 0.11,
                    "{q:?}"
                );
            }
        }
    }
}
