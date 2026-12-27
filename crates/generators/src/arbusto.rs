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
        _ => aveleira(&mut m, alto, vico),
    }
}

/// Coroa de frondes que sobem do rizoma e se dobram para fora: as novas em pé, as velhas quase deitadas.
fn samambaia(m: &mut Muda, alto: f32, vico: f32) {
    let n = (m.g.range_f32(25.0, 33.0) * (0.45 + 0.55 * vico)) as u32;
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
        forquilha(m, (pe, dir), comp, raio, 0, k, vico);
    }
}

fn forquilha(
    m: &mut Muda,
    (pe, dir): (Vec3, Vec3),
    comp: f32,
    raio: f32,
    ordem: u32,
    caule: u32,
    vico: f32,
) {
    let fins = m.crescer(&Eixo {
        pe,
        dir,
        comp,
        raio,
        afina: if ordem >= 4 { 0.6 } else { 0.28 },
        vira: 0.35,
        torto: 0.09,
        trechos: [3, 2, 2, 1, 1][ordem.min(4) as usize],
        ordem,
        caule,
    });
    let Some(&(fim, d, _)) = fins.last() else {
        return;
    };
    if ordem >= 4 {
        m.out.leaf_tips.push(fim);
        return;
    }
    let filhos = 2 + u32::from(m.g.next_f32() < 0.55 * vico);
    let giro = m.g.range_f32(0.0, TAU);
    for k in 0..filhos {
        let abre = m.g.range_f32(0.32, 0.72);
        let volta = giro + k as f32 * TAU / filhos as f32 + m.g.range_f32(-0.3, 0.3);
        let d = m.ao_lado(d, abre, volta);
        let c = comp * m.g.range_f32(0.52, 0.8);
        forquilha(
            m,
            (fim, d),
            c,
            (raio * 0.72).max(0.0016),
            ordem + 1,
            caule,
            vico,
        );
    }
    // um raminho no meio do trecho fecha o miolo
    if ordem > 0 && fins.len() > 1 {
        let (p, d, _) = fins[0];
        let abre = m.g.range_f32(0.6, 1.0);
        let volta = m.g.range_f32(0.0, TAU);
        let d = m.ao_lado(d, abre, volta);
        forquilha(
            m,
            (p, d),
            comp * 0.45,
            (raio * 0.5).max(0.0016),
            4,
            caule,
            vico,
        );
    }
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

    const TODOS: [TreeSpecies; 3] = [
        TreeSpecies::Samambaia,
        TreeSpecies::Azaleia,
        TreeSpecies::Aveleira,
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
                assert!((60..6000).contains(&n), "{e:?} {seed}: {n} partículas");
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
