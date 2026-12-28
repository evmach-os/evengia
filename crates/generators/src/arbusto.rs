//! Esqueletos dos arbustos: vários caules que saem do chão, sem tronco. Cada caule tem o seu número em
//! [`TreeSegment::limb`]. Na física eles formam uma touceira só, que se divide onde é cortada.

use crate::tree::{TreeParams, TreeSegment, TreeSkeleton, TreeSpecies};
use glam::Vec3;
use sim_core::DetRng;
use std::f32::consts::TAU;

/// Ângulo áureo, rad: folhas e galhos em volta de um eixo sem repetir a direção.
const AUREO: f32 = 2.399_963;

/// Um eixo que cresce: caule, galho ou fronde.
struct Eixo {
    pe: Vec3,
    dir: Vec3,
    comp: f32,
    raio: f32,
    /// Quanto do raio se perde até a ponta, 0..1.
    afina: f32,
    /// Quanto a direção vira para cima (+) ou cai (−) ao longo do comprimento.
    vira: f32,
    /// Desvio de um trecho para o outro.
    torto: f32,
    trechos: u32,
    ordem: u32,
    caule: u32,
}

struct Muda<'a> {
    g: DetRng,
    out: &'a mut TreeSkeleton,
    galhos: u32,
    max: usize,
    /// Modo 2D: tudo no plano XY.
    plano: bool,
}

impl Muda<'_> {
    fn no_plano(&self, d: Vec3) -> Vec3 {
        let d = if self.plano {
            Vec3::new(d.x, d.y, 0.0)
        } else {
            d
        };
        d.normalize_or(Vec3::Y)
    }

    /// Cresce o eixo e devolve o fim de cada trecho, com a direção e o raio ali.
    fn crescer(&mut self, e: &Eixo) -> Vec<(Vec3, Vec3, f32)> {
        let galho = self.galhos;
        self.galhos += 1;
        self.out.branch_count += usize::from(e.ordem > 0);
        let passo = e.comp / e.trechos as f32;
        let (mut p, mut d) = (e.pe, self.no_plano(e.dir));
        let raio = |t: f32| e.raio * (1.0 - e.afina * t);
        let mut fins = Vec::with_capacity(e.trechos as usize);
        for k in 0..e.trechos {
            if self.out.segments.len() >= self.max {
                break;
            }
            let acaso = Vec3::new(self.g.normal(), self.g.normal() * 0.5, self.g.normal());
            d = self.no_plano(d + Vec3::Y * (e.vira / e.trechos as f32) + acaso * e.torto);
            let mut b = p + d * passo;
            // a ponta que cai pousa no chão, não o atravessa
            b.y = b.y.max(0.02);
            let t = |k: u32| k as f32 / e.trechos as f32;
            self.out.segments.push(TreeSegment {
                a: p,
                b,
                ra: raio(t(k)),
                rb: raio(t(k + 1)),
                order: e.ordem,
                branch: galho,
                limb: e.caule,
            });
            fins.push((b, d, raio(t(k + 1))));
            p = b;
        }
        fins
    }

    /// Direção que se afasta de `d` por `abre` rad, girada `volta` em torno dele.
    fn ao_lado(&self, d: Vec3, abre: f32, volta: f32) -> Vec3 {
        let h = if d.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let u = d.cross(h).normalize_or(Vec3::X);
        let w = d.cross(u);
        self.no_plano(d * abre.cos() + (u * volta.cos() + w * volta.sin()) * abre.sin())
    }
}

/// Caule a `volta` rad em torno da touceira, saindo a `longe` m do meio e deitado `tomba` rad.
fn saida(volta: f32, longe: f32, tomba: f32) -> (Vec3, Vec3) {
    let r = Vec3::new(volta.cos(), 0.0, volta.sin());
    (r * longe, r * tomba.sin() + Vec3::Y * tomba.cos())
}

/// Cresce o arbusto de `params` com `alto` metros, em média: cada semente tem o seu porte.
pub(crate) fn crescer(out: &mut TreeSkeleton, params: &TreeParams, alto: f32) {
    let mut g = DetRng::new(params.seed ^ (0xA2B0_0570 + params.especie as u64 * 0x9E37_79B9));
    let alto = alto * g.range_f32(0.86, 1.12);
    let vico = params.vico.clamp(0.1, 1.0);
    let mut m = Muda {
        g,
        out,
        galhos: 0,
        max: params.max_segmentos.max(16),
        plano: params.plano_z.is_some(),
    };
    match params.especie {
        TreeSpecies::Samambaia => samambaia(&mut m, alto, vico),
        TreeSpecies::Azaleia => azaleia(&mut m, alto, vico),
        TreeSpecies::Lavanda => lavanda(&mut m, alto, vico),
        TreeSpecies::Cotoneaster => cotoneaster(&mut m, alto, vico),
        TreeSpecies::Buxo => buxo(&mut m, alto, vico),
        TreeSpecies::AlecrimDoCampo => alecrim(&mut m, alto, vico),
        TreeSpecies::Hibisco => hibisco(&mut m, alto, vico),
        TreeSpecies::Sabugueiro => sabugueiro(&mut m, alto, vico),
        TreeSpecies::Bambu => bambu(&mut m, alto, vico),
        _ => aveleira(&mut m, alto, vico),
    }
}

/// Coroa de frondes que sobem do rizoma e se dobram para fora: as novas em pé, as velhas quase deitadas.
fn samambaia(m: &mut Muda, alto: f32, vico: f32) {
    let n = (m.g.range_f32(25.0, 33.0) * (0.45 + 1.1 * vico).min(1.0)) as u32;
    let mut volta = m.g.range_f32(0.0, TAU);
    // um lado da touceira cresce mais: contra a parede, atrás da pedra
    let cheio = m.g.range_f32(0.0, TAU);
    for k in 0..n {
        volta += AUREO + m.g.range_f32(-0.35, 0.35);
        let velha = (k as f32 + 0.5) / n as f32;
        let lado = 1.0 + 0.16 * (volta - cheio).cos();
        let tomba = 0.12 + 0.7 * velha + m.g.range_f32(-0.12, 0.12);
        let (pe, dir) = saida(volta, m.g.range_f32(0.01, 0.06), tomba);
        let comp = alto * lado * m.g.range_f32(1.15, 1.55) * (0.85 + 0.25 * velha);
        let vira = -0.85 - 0.5 * velha + m.g.range_f32(-0.25, 0.25);
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio: 0.0032,
            afina: 0.8,
            vira,
            torto: 0.035,
            trechos: 6,
            ordem: 0,
            caule: k,
        });
        m.out
            .leaf_tips
            .extend(fins.iter().skip(1).step_by(2).map(|f| f.0));
    }
    // a viçosa fecha o miolo: frondes de várias idades, quanto mais novas mais curtas e em pé
    let novas = (46.0 * (2.0 * vico - 1.0).max(0.0)) as u32;
    for k in 0..novas {
        volta += AUREO + m.g.range_f32(-0.35, 0.35);
        let idade = m.g.next_f32();
        let (pe, dir) = saida(volta, m.g.range_f32(0.0, 0.05), 0.04 + 0.62 * idade);
        let vira = -0.3 - 0.6 * idade + m.g.range_f32(-0.15, 0.15);
        let comp = alto * (0.62 + 0.62 * idade) * m.g.range_f32(0.9, 1.1);
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio: 0.0032,
            afina: 0.8,
            vira,
            torto: 0.035,
            trechos: 6,
            ordem: 0,
            caule: n + k,
        });
        m.out
            .leaf_tips
            .extend(fins.iter().skip(1).step_by(2).map(|f| f.0));
    }
    for k in 0..(novas / 6).min(7) {
        broto_enrolado(m, alto, n + novas + k);
    }
}

/// Fronde que ainda não abriu: haste em pé que acaba em caracol. Tem mais trechos que uma fronde, e é por isso
/// que o desenho a reconhece.
fn broto_enrolado(m: &mut Muda, alto: f32, caule: u32) {
    let volta = m.g.range_f32(0.0, TAU);
    let (pe, dir) = saida(volta, m.g.range_f32(0.0, 0.04), m.g.range_f32(0.0, 0.22));
    let sobe = alto * m.g.range_f32(0.3, 0.75);
    let fora = m.no_plano(Vec3::new(volta.cos(), 0.0, volta.sin()) + Vec3::Y * 0.001);
    let galho = m.galhos;
    m.galhos += 1;
    let (mut p, mut giro) = (pe, 0.0f32);
    let raio = m.g.range_f32(0.0036, 0.0048);
    for k in 0..16u32 {
        if m.out.segments.len() >= m.max {
            return;
        }
        // seis trechos de haste, e o resto enrola cada vez mais apertado
        let passo = if k < 6 {
            sobe / 6.0
        } else {
            giro += 0.72;
            0.019 * (1.0 - 0.07 * (k - 6) as f32)
        };
        let d = dir * giro.cos() + fora * giro.sin();
        let b = p + d.normalize_or(Vec3::Y) * passo;
        let r = |k: u32| raio * (1.0 - 0.035 * k as f32);
        m.out.segments.push(TreeSegment {
            a: p,
            b,
            ra: r(k),
            rb: r(k + 1),
            order: 0,
            branch: galho,
            limb: caule,
        });
        p = b;
    }
}

/// Caules que se abrem em forquilhas até as pontas, onde ficam as folhas e as flores.
fn azaleia(m: &mut Muda, alto: f32, vico: f32) {
    let n = 9 + m.g.below(4);
    let mut volta = m.g.range_f32(0.0, TAU);
    for k in 0..n {
        volta += AUREO + m.g.range_f32(-0.4, 0.4);
        let fora = ((k as f32 + 0.5) / n as f32).sqrt();
        let tomba = 0.08 + 0.98 * fora + m.g.range_f32(-0.12, 0.12);
        let (pe, dir) = saida(volta, 0.03 + 0.07 * fora, tomba);
        // a altura varia de caule para caule: o alto do arbusto sai em ondas, não em bola
        let comp = alto * m.g.range_f32(0.2, 0.42);
        let raio = 0.011 * (alto / 1.2).sqrt();
        forquilha(m, (pe, dir), comp, raio, (0, k), vico, &AZALEIA);
    }
}

/// Como um caule se divide até as pontas.
struct Garfo {
    /// Ordem em que a divisão para: ali ficam as folhas.
    fim: u32,
    trechos: [u32; 6],
    /// Ângulo entre o galho e cada filho, rad.
    abre: (f32, f32),
    /// Comprimento do filho, fração do pai.
    encurta: (f32, f32),
    /// Chance de sair um terceiro filho.
    terceiro: f32,
    vira: f32,
    torto: f32,
}

const AZALEIA: Garfo = Garfo {
    fim: 4,
    trechos: [3, 2, 2, 1, 1, 1],
    abre: (0.32, 0.72),
    encurta: (0.52, 0.8),
    terceiro: 0.55,
    vira: 0.35,
    torto: 0.09,
};

fn forquilha(
    m: &mut Muda,
    (pe, dir): (Vec3, Vec3),
    comp: f32,
    raio: f32,
    (ordem, caule): (u32, u32),
    vico: f32,
    f: &Garfo,
) {
    let fins = m.crescer(&Eixo {
        pe,
        dir,
        comp,
        raio,
        afina: if ordem >= f.fim { 0.6 } else { 0.28 },
        vira: f.vira,
        torto: f.torto,
        trechos: f.trechos[ordem.min(5) as usize],
        ordem,
        caule,
    });
    let Some(&(fim, d, _)) = fins.last() else {
        return;
    };
    if ordem >= f.fim {
        m.out.leaf_tips.push(fim);
        return;
    }
    let filhos = 2 + u32::from(m.g.next_f32() < f.terceiro * vico);
    let giro = m.g.range_f32(0.0, TAU);
    for k in 0..filhos {
        let abre = m.g.range_f32(f.abre.0, f.abre.1);
        let volta = giro + k as f32 * TAU / filhos as f32 + m.g.range_f32(-0.3, 0.3);
        let d = m.ao_lado(d, abre, volta);
        let c = comp * m.g.range_f32(f.encurta.0, f.encurta.1);
        let r = (raio * 0.72).max(0.0016);
        forquilha(m, (fim, d), c, r, (ordem + 1, caule), vico, f);
    }
    // um raminho no meio do trecho fecha o miolo
    if ordem > 0 && fins.len() > 1 {
        let (p, d, _) = fins[0];
        let abre = m.g.range_f32(0.6, 1.0);
        let volta = m.g.range_f32(0.0, TAU);
        let d = m.ao_lado(d, abre, volta);
        let r = (raio * 0.5).max(0.0016);
        forquilha(m, (p, d), comp * 0.45, r, (f.fim, caule), vico, f);
    }
}

/// Caules em volta da cepa: `n` deles, dos do meio, em pé, aos de fora, deitados até `deita` rad.
fn touceira(
    m: &mut Muda,
    n: u32,
    longe: f32,
    deita: f32,
    mut caule: impl FnMut(&mut Muda, u32, f32, (Vec3, Vec3)),
) {
    let mut volta = m.g.range_f32(0.0, TAU);
    for k in 0..n {
        volta += AUREO + m.g.range_f32(-0.45, 0.45);
        let fora = ((k as f32 + 0.5) / n as f32).sqrt();
        let tomba = 0.05 + deita * fora + m.g.range_f32(-0.09, 0.09);
        let onde = saida(volta, longe * (0.2 + 0.8 * fora), tomba);
        caule(m, k, fora, onde);
    }
}

/// Almofada de hastes finas: embaixo as folhas, em cima o pedúnculo nu com a espiga.
fn lavanda(m: &mut Muda, alto: f32, vico: f32) {
    let n = (m.g.range_f32(96.0, 118.0) * (0.4 + 0.6 * vico)) as u32;
    touceira(m, n, 0.09, 1.0, |m, k, fora, (pe, dir)| {
        // um terço são ramos novos, só de folha
        let comp = alto
            * if k % 3 == 2 {
                m.g.range_f32(0.4, 0.62)
            } else {
                m.g.range_f32(0.8, 1.12) * (1.0 + 0.12 * fora)
            };
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio: 0.0016,
            afina: 0.35,
            vira: 0.75 * fora,
            torto: 0.035,
            trechos: if k % 3 == 2 { 3 } else { 5 },
            ordem: 0,
            caule: k,
        });
        m.out
            .leaf_tips
            .extend(fins.iter().skip(1).step_by(2).map(|f| f.0));
    });
}

/// Rasteiro: varas que se arqueiam para fora e deitam, com raminhos dos dois lados, como espinha de peixe.
fn cotoneaster(m: &mut Muda, alto: f32, vico: f32) {
    let n = 11 + m.g.below(5);
    touceira(m, n, 0.06, 1.2, |m, k, fora, (pe, dir)| {
        let comp = alto * m.g.range_f32(1.2, 2.1) * (0.65 + 0.4 * fora);
        let fins = m.crescer(&Eixo {
            pe,
            dir: dir + Vec3::Y * 0.1,
            comp,
            raio: 0.0052,
            afina: 0.7,
            vira: -0.6 * fora,
            torto: 0.05,
            trechos: 9,
            ordem: 0,
            caule: k,
        });
        espinha(m, &fins, comp * 0.34, 1, k, vico);
    });
}

/// Raminhos alternados no plano do galho, mais curtos perto da ponta; os maiores têm os seus.
fn espinha(m: &mut Muda, eixo: &[(Vec3, Vec3, f32)], comp: f32, ordem: u32, caule: u32, vico: f32) {
    let n = eixo.len();
    for (k, &(p, d, r)) in eixo.iter().enumerate().take(n - 1) {
        let t = k as f32 / n as f32;
        for lado in [-1.0f32, 1.0] {
            if m.g.next_f32() > 0.55 + 0.4 * vico {
                continue;
            }
            let fora = d.cross(Vec3::Y).normalize_or(Vec3::X) * lado;
            let sobe = Vec3::Y * m.g.range_f32(-0.05, 0.4);
            let dir = d * m.g.range_f32(0.4, 0.75) + fora + sobe;
            let c = comp * (1.1 - 0.7 * t) * m.g.range_f32(0.65, 1.2);
            let trechos = if ordem == 1 { 3 } else { 1 };
            let fins = m.crescer(&Eixo {
                pe: p,
                dir,
                comp: c,
                raio: (r * 0.55).max(0.0014),
                afina: 0.6,
                vira: 0.15,
                torto: 0.07,
                trechos,
                ordem,
                caule,
            });
            m.out.leaf_tips.extend(fins.last().map(|f| f.0));
            if ordem == 1 {
                espinha(m, &fins, c * 0.4, 2, caule, vico);
            }
        }
    }
    m.out.leaf_tips.extend(eixo.last().map(|f| f.0));
}

/// Fechado e arredondado, mas em gomos: cada caule faz o seu, com a altura dele.
fn buxo(m: &mut Muda, alto: f32, vico: f32) {
    let f = Garfo {
        fim: 5,
        trechos: [2, 2, 1, 1, 1, 1],
        abre: (0.3, 0.68),
        encurta: (0.55, 0.82),
        terceiro: 0.5,
        vira: 0.3,
        torto: 0.08,
    };
    let n = 14 + m.g.below(5);
    touceira(m, n, 0.12, 1.12, |m, k, fora, onde| {
        let comp = alto * m.g.range_f32(0.16, 0.32) * (1.05 - 0.12 * fora);
        let raio = 0.011 * alto.sqrt();
        forquilha(m, onde, comp, raio, (0, k), vico, &f);
    });
}

/// Seco, de campo: varas em pé que se dividem em vassoura, com pouca folha.
fn alecrim(m: &mut Muda, alto: f32, vico: f32) {
    let f = Garfo {
        fim: 4,
        trechos: [4, 3, 3, 2, 2, 1],
        abre: (0.16, 0.46),
        encurta: (0.5, 0.82),
        terceiro: 0.35,
        vira: 0.42,
        torto: 0.08,
    };
    let n = 8 + m.g.below(5);
    touceira(m, n, 0.08, 0.62, |m, k, _, onde| {
        let comp = alto * m.g.range_f32(0.24, 0.42);
        let raio = 0.0085 * (alto / 1.5).sqrt();
        forquilha(m, onde, comp, raio, (0, k), vico, &f);
    });
}

/// Em vaso: poucos caules que sobem abrindo e se dividem em cima.
fn hibisco(m: &mut Muda, alto: f32, vico: f32) {
    let f = Garfo {
        fim: 4,
        trechos: [4, 3, 2, 2, 2, 1],
        abre: (0.26, 0.62),
        encurta: (0.5, 0.78),
        terceiro: 0.45,
        vira: 0.25,
        torto: 0.08,
    };
    let n = 6 + m.g.below(3);
    touceira(m, n, 0.12, 0.6, |m, k, _, onde| {
        let comp = alto * m.g.range_f32(0.27, 0.44);
        let raio = 0.0165 * (alto / 2.3).sqrt() * m.g.range_f32(0.75, 1.1);
        forquilha(m, onde, comp, raio, (0, k), vico, &f);
    });
}

/// Moita de beira de mata: varas arqueadas em várias alturas, com galhos desde baixo.
fn sabugueiro(m: &mut Muda, alto: f32, vico: f32) {
    let n = 12 + m.g.below(5);
    touceira(m, n, 0.32, 0.72, |m, k, fora, (pe, dir)| {
        // metade são mais baixas: a moita fecha até perto do chão
        let porte = if k % 2 == 0 {
            m.g.range_f32(0.85, 1.12)
        } else {
            m.g.range_f32(0.45, 0.75)
        };
        let comp = alto * porte;
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio: 0.0075 * alto * porte.sqrt(),
            afina: 0.75,
            vira: -0.5 * fora,
            torto: 0.06,
            trechos: 8,
            ordem: 0,
            caule: k,
        });
        let mut gira = m.g.range_f32(0.0, TAU);
        for (n, &(p, d, r)) in fins.iter().enumerate() {
            let t = (n + 1) as f32 / 8.0;
            if t < 0.2 || m.g.next_f32() > 0.65 + 0.35 * vico {
                continue;
            }
            for _ in 0..2 {
                // galhos aos pares, em cruz com os de baixo
                gira += TAU / 4.0 + m.g.range_f32(-0.4, 0.4);
                let abre = m.g.range_f32(0.7, 1.05);
                let dir = m.ao_lado(d, abre, gira);
                let c = alto * m.g.range_f32(0.14, 0.27) * (1.2 - 0.6 * t);
                galho_de_aveleira(m, (p, dir), c, r * 0.55, k);
            }
        }
        m.out.leaf_tips.extend(fins.last().map(|f| f.0));
    });
}

/// Colmos em pé, juntos, que se curvam na ponta; dos nós de cima saem leques de ramos finos.
fn bambu(m: &mut Muda, alto: f32, vico: f32) {
    let n = (m.g.range_f32(19.0, 27.0) * (0.5 + 0.5 * vico)) as u32;
    touceira(m, n, 0.36, 0.2, |m, k, fora, (pe, dir)| {
        let porte = m.g.range_f32(0.55, 1.1);
        let nos = 11 + (4.0 * porte) as u32;
        let raio = 0.0125 * porte.sqrt() * m.g.range_f32(0.8, 1.1);
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp: alto * porte,
            raio,
            afina: 0.7,
            vira: -0.28 - 0.35 * fora,
            torto: 0.018,
            trechos: nos,
            ordem: 0,
            caule: k,
        });
        let mut gira = m.g.range_f32(0.0, TAU);
        for (j, &(p, d, r)) in fins.iter().enumerate() {
            let t = (j + 1) as f32 / nos as f32;
            if t < 0.32 + 0.12 * fora || m.g.next_f32() > 0.6 + 0.35 * vico {
                continue;
            }
            // cada nó brota do lado oposto ao do nó de baixo
            gira += TAU / 2.0 + m.g.range_f32(-0.5, 0.5);
            for q in 0..2 + m.g.below(2) {
                let abre = m.g.range_f32(0.55, 0.95);
                let dir = m.ao_lado(d, abre, gira + (q as f32 - 1.0) * 0.6);
                let comp = alto * m.g.range_f32(0.1, 0.2) * (1.2 - 0.5 * t);
                let ramo = m.crescer(&Eixo {
                    pe: p,
                    dir,
                    comp,
                    raio: (r * 0.35).clamp(0.0016, 0.004),
                    afina: 0.6,
                    vira: -0.5,
                    torto: 0.06,
                    trechos: 3,
                    ordem: 1,
                    caule: k,
                });
                m.out.leaf_tips.extend(ramo.iter().skip(1).map(|f| f.0));
            }
        }
        m.out.leaf_tips.extend(fins.last().map(|f| f.0));
    });
}

/// Muitas varas de uma cepa só, as de fora arqueadas, com galhos dos lados e rebentos retos no pé.
fn aveleira(m: &mut Muda, alto: f32, vico: f32) {
    let n = 8 + m.g.below(5);
    let mut volta = m.g.range_f32(0.0, TAU);
    for k in 0..n {
        volta += AUREO + m.g.range_f32(-0.45, 0.45);
        let fora = ((k as f32 + 0.5) / n as f32).sqrt();
        let tomba = 0.05 + 0.42 * fora + m.g.range_f32(-0.08, 0.08);
        let (pe, dir) = saida(volta, 0.04 + 0.2 * fora, tomba);
        let comp = alto * m.g.range_f32(0.78, 1.1);
        let raio = 0.0085 * alto * m.g.range_f32(0.65, 1.1);
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio,
            afina: 0.8,
            vira: -0.42 * fora,
            torto: 0.05,
            trechos: 9,
            ordem: 0,
            caule: k,
        });
        let mut gira = m.g.range_f32(0.0, TAU);
        for (n, &(p, d, r)) in fins.iter().enumerate().skip(1) {
            let t = (n + 1) as f32 / fins.len() as f32;
            // embaixo a sombra derruba os galhos: a cepa fica à vista
            if t < 0.3 || m.g.next_f32() > 0.6 + 0.4 * vico {
                continue;
            }
            for _ in 0..1 + m.g.below(2) {
                gira += AUREO;
                let abre = m.g.range_f32(0.65, 1.05);
                let dir = m.ao_lado(d, abre, gira);
                let comp = alto * m.g.range_f32(0.16, 0.3) * (1.25 - 0.7 * t);
                galho_de_aveleira(m, (p, dir), comp, r * 0.55, k);
            }
        }
        m.out.leaf_tips.extend(fins.last().map(|f| f.0));
    }
    for k in 0..2 + m.g.below(4) {
        let volta = m.g.range_f32(0.0, TAU);
        let (pe, dir) = saida(volta, m.g.range_f32(0.12, 0.3), m.g.range_f32(0.02, 0.2));
        let comp = alto * m.g.range_f32(0.18, 0.4);
        let fins = m.crescer(&Eixo {
            pe,
            dir,
            comp,
            raio: 0.0055,
            afina: 0.8,
            vira: 0.1,
            torto: 0.03,
            trechos: 4,
            ordem: 0,
            caule: n + k,
        });
        m.out
            .leaf_tips
            .extend(fins.iter().skip(1).step_by(2).map(|f| f.0));
    }
}

fn galho_de_aveleira(m: &mut Muda, (pe, dir): (Vec3, Vec3), comp: f32, raio: f32, caule: u32) {
    let fins = m.crescer(&Eixo {
        pe,
        dir,
        comp,
        raio: raio.max(0.0035),
        afina: 0.8,
        vira: 0.3,
        torto: 0.08,
        trechos: 4,
        ordem: 1,
        caule,
    });
    let mut lado = if m.g.next_f32() < 0.5 { 1.0 } else { -1.0 };
    for &(p, d, r) in fins.iter().take(3) {
        lado = -lado;
        // os ramos saem no plano do galho, de um lado e do outro
        let fora = d.cross(Vec3::Y).normalize_or(Vec3::X) * lado;
        let dir = d * 0.7 + fora * m.g.range_f32(0.6, 1.0) + Vec3::Y * m.g.range_f32(-0.1, 0.35);
        let comp = comp * m.g.range_f32(0.3, 0.5);
        let ramo = m.crescer(&Eixo {
            pe: p,
            dir,
            comp,
            raio: (r * 0.7).max(0.0025),
            afina: 0.8,
            vira: 0.1,
            torto: 0.08,
            trechos: 2,
            ordem: 2,
            caule,
        });
        m.out.leaf_tips.extend(ramo.last().map(|f| f.0));
    }
    m.out.leaf_tips.extend(fins.last().map(|f| f.0));
}

#[cfg(test)]
mod testes {
    use crate::tree::{TreeParams, TreeSpecies, generate_tree};
    use std::collections::BTreeSet;

    const TODOS: [TreeSpecies; 10] = [
        TreeSpecies::Samambaia,
        TreeSpecies::Azaleia,
        TreeSpecies::Aveleira,
        TreeSpecies::Lavanda,
        TreeSpecies::Cotoneaster,
        TreeSpecies::Buxo,
        TreeSpecies::AlecrimDoCampo,
        TreeSpecies::Hibisco,
        TreeSpecies::Sabugueiro,
        TreeSpecies::Bambu,
    ];

    fn de(especie: TreeSpecies, seed: u64) -> TreeParams {
        TreeParams {
            especie,
            seed,
            ..TreeParams::default()
        }
    }

    #[test]
    fn cada_semente_tem_a_sua_forma_e_sempre_a_mesma() {
        for e in TODOS {
            let a = generate_tree(&de(e, 1)).expect("arbusto");
            let b = generate_tree(&de(e, 1)).expect("arbusto");
            assert_eq!(a, b, "{e:?}");
            let c = generate_tree(&de(e, 2)).expect("arbusto");
            assert_ne!(a.skeleton, c.skeleton, "{e:?}");
        }
    }

    /// Nenhuma partícula nasce solta: a primeira ventania a levaria.
    #[test]
    fn tudo_chega_ao_chao_pelas_ligacoes() {
        for e in TODOS {
            for seed in [1, 2, 3, 12, 26] {
                let a = generate_tree(&de(e, seed)).expect("arbusto").asset;
                let mut firme = vec![false; a.particles.len()];
                a.anchors.iter().for_each(|&k| firme[k as usize] = true);
                let mut mudou = true;
                while mudou {
                    mudou = false;
                    for l in &a.links {
                        let (x, y) = (l.a as usize, l.b as usize);
                        if firme[x] != firme[y] {
                            (firme[x], firme[y]) = (true, true);
                            mudou = true;
                        }
                    }
                }
                let soltas = firme.iter().filter(|f| !**f).count();
                assert_eq!(soltas, 0, "{e:?}, semente {seed}");
            }
        }
    }

    /// Muitos caules do chão, presos no pé, com o porte da idade.
    #[test]
    fn muitos_caules_saem_do_chao() {
        for e in TODOS {
            for seed in 1..6 {
                let t = generate_tree(&de(e, seed)).expect("arbusto");
                let caules: BTreeSet<u32> = (t.skeleton.segments.iter())
                    .filter(|s| s.order == 0 && s.a.y < 0.02)
                    .map(|s| s.limb)
                    .collect();
                assert!(caules.len() >= 6, "{e:?} {seed}: {} caules", caules.len());
                assert_eq!(t.asset.shape_groups.len(), 1, "{e:?} {seed}");
                let n = t.asset.particles.len();
                assert!((60..9000).contains(&n), "{e:?} {seed}: {n} partículas");
                assert!(t.asset.anchors.len() >= 3, "{e:?} {seed}");
                let alto = t.skeleton.height();
                let alvo = t.skeleton.target_height;
                assert!(
                    (0.6 * alvo..1.6 * alvo).contains(&alto),
                    "{e:?} {seed}: {alto} m, esperados uns {alvo}"
                );
            }
        }
    }

    #[test]
    fn menos_vico_menos_galho() {
        let n = |vico| {
            let p = TreeParams {
                vico,
                ..de(TreeSpecies::Aveleira, 3)
            };
            generate_tree(&p).expect("arbusto").skeleton.segments.len()
        };
        assert!(n(0.2) < n(1.0));
    }
}
