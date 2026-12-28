//! Ramos, frondes, flores e frutos dos arbustos: três camadas por espécie (folha, outra folha e flor).

use super::{Folha, GALHO, Tela, smooth};
use glam::{Vec2, Vec3};
use sim_core::DetRng;
use std::f32::consts::{PI, TAU};

/// Camadas por espécie; a última é a de flor, que tem cor própria em vez da cor da folha.
pub(crate) const POR_ESPECIE: u32 = 3;
/// Quantas espécies têm desenho.
pub(crate) const ESPECIES: u32 = 10;

/// Largura da fronde da samambaia, fração do comprimento.
pub(crate) const LARGURA_DA_FRONDE: f32 = 0.36;

pub(super) fn desenho(k: u32) -> Tela {
    let mut g = DetRng::new(0xA2B0_0000 + u64::from(k));
    match (k / POR_ESPECIE, k % POR_ESPECIE) {
        (0, seca) => fronde(&mut g, seca == POR_ESPECIE - 1),
        (1, 2) => flores_da_azaleia(&mut g),
        (1, _) => ramo_da_azaleia(&mut g),
        (2, 2) => avelas(&mut g),
        (2, _) => ramo_da_aveleira(&mut g),
        (3, 2) => espiga_de_lavanda(&mut g),
        (3, _) => ramo_de_lavanda(&mut g),
        (4, 2) => frutos_do_cotoneaster(&mut g),
        (4, _) => ramo_miudo(&mut g, &COTONEASTER),
        (5, 2) => ramo_miudo(&mut g, &BUXO_NOVO),
        (5, _) => ramo_miudo(&mut g, &BUXO),
        (6, 2) => flores_do_alecrim(&mut g),
        (6, _) => ramo_miudo(&mut g, &ALECRIM),
        (7, 2) => petala_de_hibisco(&mut g),
        (7, _) => ramo_do_hibisco(&mut g),
        (8, 2) => flores_do_sabugueiro(&mut g),
        (8, _) => folha_do_sabugueiro(&mut g),
        (_, 2) => ramo_do_bambu(&mut g, true),
        _ => ramo_do_bambu(&mut g, false),
    }
}

/// Fronde inteira, do pé (embaixo) à ponta: pinas alternadas, cada uma recortada em lobos. A imagem é
/// esticada para os lados: um passo em x vale [`LARGURA_DA_FRONDE`] de um passo em y.
fn fronde(g: &mut DetRng, seca: bool) -> Tela {
    let mut t = Tela::nova();
    let na_folha = |p: Vec2| Vec2::new((p.x - 0.5) * LARGURA_DA_FRONDE, p.y);
    let n = 27;
    for k in 0..n {
        for lado in [-1.0f32, 1.0] {
            let meia_pina = if lado > 0.0 { 0.5 } else { 0.0 };
            let s = (k as f32 + 0.2 + meia_pina) / n as f32;
            let y = 0.13 + 0.85 * s;
            // cresce depressa, é mais larga no terço de baixo e afina até a ponta
            let porte = (0.5 + 1.9 * s).min(1.0) * (1.0 - s).powf(0.75) + 0.03;
            let comp = 0.5 * LARGURA_DA_FRONDE * porte * g.range_f32(0.9, 1.04);
            let pe = Vec2::new(0.0, y);
            let sobe = 0.22 + 0.5 * s + g.range_f32(-0.07, 0.07);
            let dir = Vec2::new(lado * sobe.cos(), sobe.sin());
            let normal = Vec2::new(-dir.y, dir.x);
            let cai = g.range_f32(-0.08, 0.12) * lado;
            let tom = g.range_f32(0.4, 0.58);
            let cor = Vec3::new(g.range_f32(0.9, 1.15), 1.0, g.range_f32(0.75, 1.05));
            // pinas que se perderam: nenhuma fronde velha é inteira
            if g.next_f32() < if seca { 0.16 } else { 0.025 } {
                continue;
            }
            let lobos = (comp / 0.0125).max(3.0);
            let folga = 0.03;
            let ponta = pe + dir * comp;
            let caixa = |q: Vec2| Vec2::new(q.x / LARGURA_DA_FRONDE + 0.5, q.y);
            let (lo, hi) = (pe.min(ponta), pe.max(ponta));
            t.pintar(
                caixa(lo - Vec2::splat(folga)),
                caixa(hi + Vec2::splat(folga)),
                |p| {
                    let r = na_folha(p) - pe;
                    let u = r.dot(dir) / comp;
                    if !(0.0..=1.0).contains(&u) {
                        return None;
                    }
                    let v = r.dot(normal) - cai * comp * u * u;
                    let corpo = 0.0135 * (1.0 - u).powf(0.55) * (0.72 + 0.28 * (u * 9.0).min(1.0));
                    let fase = u * lobos - v.abs() * 26.0;
                    let recorte = 0.68 + 0.32 * (fase * TAU).cos();
                    let nervo = 1.0 - smooth(0.0006, 0.0022, v.abs());
                    let dobra = if v * lado > 0.0 { 1.08 } else { 0.9 };
                    let sombra = 0.86 + 0.14 * recorte;
                    let c = cor * (tom * dobra * sombra * (1.0 + 0.3 * nervo));
                    let c = if seca {
                        Vec3::new(1.0, 0.62, 0.34) * (c.y * (0.8 + 0.4 * u))
                    } else {
                        c
                    };
                    Some((c, corpo * recorte - v.abs()))
                },
            );
        }
    }
    let raque = if seca {
        Vec3::new(0.5, 0.3, 0.17)
    } else {
        Vec3::new(1.0, 0.62, 0.55)
    };
    // esticada em x: larga na imagem, fina na folha
    t.risco(
        Vec2::new(0.5, 0.0),
        Vec2::new(0.5, 0.97),
        0.013,
        0.003,
        raque,
    );
    t
}

/// Ponta de galho com um buquê de folhas pequenas, lisas e brilhantes.
fn ramo_da_azaleia(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.06, 0.06);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.62);
    t.risco(haste(0.0), haste(1.0), 0.008, 0.005, GALHO);
    let garfo = haste(0.45) + Vec2::new(0.2 * curva.signum(), 0.2);
    t.risco(haste(0.45), garfo, 0.006, 0.004, GALHO);
    let mut folhas = Vec::new();
    for (pe, quantas, deita) in [(haste(1.0), 8, 0.0), (garfo, 6, -0.5 * curva.signum())] {
        for k in 0..quantas {
            // as de trás primeiro, abertas; as do meio por cima, em pé
            let abre =
                1.75 * (1.0 - k as f32 / quantas as f32) * if k % 2 == 0 { 1.0 } else { -1.0 };
            folhas.push((pe, abre + deita + g.range_f32(-0.15, 0.15)));
        }
    }
    for k in 0..4 {
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        folhas.push((haste(0.3 + 0.16 * k as f32), lado * g.range_f32(0.8, 1.2)));
    }
    for (pe, abre) in folhas {
        let f = Folha {
            pe,
            dir: Vec2::from_angle(abre).rotate(Vec2::Y),
            comp: g.range_f32(0.2, 0.31),
            arco: g.range_f32(-0.2, 0.2),
            nervuras: 6.0,
            cor: Vec3::new(g.range_f32(0.85, 1.2), 1.0, g.range_f32(0.75, 1.1)),
            tom: g.range_f32(0.34, 0.64),
        };
        t.folha(&f, |t, _| {
            let corpo = 0.2 * (t.powf(1.15) * PI).sin().max(0.0).powf(0.75);
            corpo.max(if t < 0.12 { 0.014 } else { 0.0 })
        });
    }
    t
}

/// Flores abertas de cinco pétalas onduladas, vistas de frente, com pintas na garganta e estames.
fn flores_da_azaleia(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let gira = g.range_f32(0.0, TAU);
    for k in 0..3 {
        let centro = Vec2::splat(0.5) + Vec2::from_angle(gira + k as f32 * TAU / 3.0) * 0.2;
        let raio = g.range_f32(0.26, 0.29);
        let volta = g.range_f32(0.0, TAU);
        let claro = g.range_f32(0.82, 1.0);
        for p in 0..5 {
            let f = Folha {
                pe: centro,
                dir: Vec2::from_angle(volta + p as f32 * TAU / 5.0 + g.range_f32(-0.08, 0.08)),
                comp: raio * g.range_f32(0.92, 1.05),
                arco: g.range_f32(-0.1, 0.1),
                nervuras: 3.0,
                cor: Vec3::new(1.0, g.range_f32(0.82, 1.0), g.range_f32(0.88, 1.0)),
                tom: claro * g.range_f32(0.5, 0.68),
            };
            let fase = g.range_f32(0.0, TAU);
            t.folha(&f, move |t, lado| {
                let corpo = 0.36 * (t.powf(0.8) * PI).sin().max(0.0).powf(0.55) * (0.45 + 0.75 * t);
                corpo * (1.0 + 0.09 * (t * 17.0 + fase + lado).sin())
            });
        }
        // a pétala de cima tem as pintas escuras
        for _ in 0..16 {
            let q = Vec2::from_angle(volta + g.range_f32(-0.35, 0.35))
                * (raio * g.range_f32(0.18, 0.55));
            t.risco(
                centro + q,
                centro + q,
                0.0045,
                0.0045,
                Vec3::new(0.42, 0.1, 0.2),
            );
        }
        t.risco(centro, centro, 0.024, 0.024, Vec3::new(0.4, 0.14, 0.24));
        for _ in 0..7 {
            let q = Vec2::from_angle(volta + PI + g.range_f32(-0.9, 0.9))
                * (raio * g.range_f32(0.4, 0.62));
            t.risco(
                centro,
                centro + q,
                0.0035,
                0.0025,
                Vec3::new(0.9, 0.6, 0.72),
            );
            t.risco(
                centro + q,
                centro + q,
                0.008,
                0.008,
                Vec3::new(0.5, 0.3, 0.2),
            );
        }
    }
    t
}

/// Raminho em ziguezague com folhas largas, quase redondas, de bico curto e borda serrilhada.
fn ramo_da_aveleira(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let zig = 0.022 * if g.next_f32() < 0.5 { 1.0 } else { -1.0 };
    let no = |k: i32| {
        let lado = if k % 2 == 0 { zig } else { -zig };
        Vec2::new(0.5 + lado, 0.01 + 0.145 * k as f32)
    };
    for k in 0..5 {
        t.risco(no(k), no(k + 1), 0.0065, 0.0045, GALHO);
    }
    for k in 1..=5 {
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 } * zig.signum();
        let abre = if k == 5 {
            g.range_f32(-0.25, 0.25)
        } else {
            -lado * g.range_f32(0.8, 1.2)
        };
        let f = Folha {
            pe: no(k),
            dir: Vec2::from_angle(abre).rotate(Vec2::Y),
            // a do pé e a da ponta são menores
            comp: [0.2, 0.31, 0.35, 0.34, 0.26][k as usize - 1] * g.range_f32(0.9, 1.08),
            arco: g.range_f32(-0.14, 0.14),
            nervuras: 7.0,
            cor: Vec3::new(g.range_f32(0.9, 1.2), 1.0, g.range_f32(0.7, 1.0)),
            tom: g.range_f32(0.38, 0.6),
        };
        t.folha(&f, |t, _| {
            if t < 0.13 {
                return 0.016;
            }
            let u = (t - 0.13) / 0.87;
            // mais larga além do meio, coração no pé
            let corpo = 0.43 * (u * 6.0).min(1.0).sqrt() * (1.0 - u.powf(2.6)).max(0.0).powf(0.8);
            let bico = 0.05 * (1.0 - u);
            (corpo * (0.9 + 0.09 * (u * 6.0).fract() + 0.06 * (u * 24.0).fract())).max(bico)
        });
    }
    t
}

/// Avelãs em cachos de três, cada uma no seu capuz de franja.
fn avelas(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let topo = Vec2::new(0.5, 0.03);
    for (x, y) in [(-0.17, 0.4), (0.18, 0.44), (0.01, 0.62)] {
        let c = topo + Vec2::new(x, y);
        t.risco(topo, c, 0.012, 0.016, Vec3::new(0.5, 0.52, 0.24));
        let fora = (c - topo).normalize_or(Vec2::Y);
        for k in 0..11 {
            let abre = (k as f32 / 10.0 - 0.5) * 2.5 + g.range_f32(-0.1, 0.1);
            let f = Folha {
                pe: c - fora * 0.1,
                dir: Vec2::from_angle(abre).rotate(fora),
                comp: g.range_f32(0.22, 0.31),
                arco: 0.0,
                nervuras: 3.0,
                cor: Vec3::new(0.62, 0.86, 0.34),
                tom: g.range_f32(0.55, 0.8),
            };
            t.folha(&f, |t, _| 0.17 * (1.0 - t).powf(0.6) * (0.4 + t).min(1.0));
        }
        let r = 0.105;
        let m = c + fora * 0.05;
        t.pintar(m - Vec2::splat(r), m + Vec2::splat(r), |p| {
            let q = p - m;
            let (u, v) = (
                q.dot(fora) / r,
                q.dot(Vec2::new(-fora.y, fora.x)) / (r * 0.86),
            );
            let d = (u * u + v * v).sqrt();
            let luz = 1.05 - 0.5 * d * d + 0.07 * (v * 21.0).sin();
            let bico = smooth(0.6, 1.0, u);
            Some((
                Vec3::new(0.66, 0.36, 0.16) * (luz + 0.35 * bico),
                (1.0 - d) * r,
            ))
        });
    }
    t
}

/// Ramo ereto de folhas estreitas aos pares, cinzentas.
fn ramo_de_lavanda(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.05, 0.05);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.72);
    t.risco(
        haste(0.0),
        haste(1.0),
        0.008,
        0.005,
        Vec3::new(0.62, 0.62, 0.6),
    );
    for k in 0..19 {
        let s = k as f32 / 18.0;
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let f = Folha {
            pe: haste(0.06 + 0.94 * s),
            dir: Vec2::from_angle(lado * g.range_f32(0.28, 0.75) * (1.15 - 0.75 * s))
                .rotate(Vec2::Y),
            comp: g.range_f32(0.27, 0.42) * (1.0 - 0.3 * s),
            arco: g.range_f32(-0.25, 0.25),
            nervuras: 1.0,
            cor: Vec3::new(g.range_f32(0.92, 1.1), 1.0, g.range_f32(0.88, 1.12)),
            tom: g.range_f32(0.36, 0.66),
        };
        t.folha(&f, |t, _| {
            0.052 * (t * PI).sin().max(0.0).powf(0.45).max(0.25)
        });
    }
    t
}

/// Espiga: andares de flores miúdas em volta da haste, um deles solto mais embaixo.
fn espiga_de_lavanda(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    // esticada: um passo em x vale um terço de um passo em y
    t.risco(
        Vec2::new(0.5, 0.0),
        Vec2::new(0.5, 0.95),
        0.03,
        0.02,
        Vec3::new(0.36, 0.42, 0.24),
    );
    for andar in 0..9 {
        let y = if andar == 0 {
            0.1
        } else {
            0.2 + 0.09 * andar as f32
        };
        let larg = 0.36 * (1.0 - (andar as f32 / 11.0).powi(3));
        for k in 0..13 {
            let x = (k as f32 / 12.0 - 0.5) * 2.0;
            let pe = Vec2::new(0.5 + x * larg * 0.55, y + g.range_f32(-0.012, 0.012));
            let alto = g.range_f32(0.05, 0.085);
            let ponta = pe + Vec2::new(x * larg * 0.6 + g.range_f32(-0.05, 0.05), alto);
            // cálice escuro, flor clara na boca
            let calice = Vec3::new(0.42, 0.3, 0.6) * g.range_f32(0.7, 1.05);
            t.risco(pe, ponta, 0.026, 0.03, calice);
            if g.next_f32() < 0.62 {
                let flor = Vec3::new(0.72, 0.6, 1.0) * g.range_f32(0.75, 1.0);
                t.risco(ponta, ponta + Vec2::new(0.0, 0.008), 0.034, 0.03, flor);
            }
        }
    }
    t
}

/// Ramo de muitas folhas miúdas.
struct Miudo {
    /// Folhas por haste.
    folhas: u32,
    comp: (f32, f32),
    /// Meia largura da folha, fração do comprimento.
    larg: f32,
    abre: (f32, f32),
    /// Aos pares, uma de frente para a outra.
    pares: bool,
    /// Hastes de cada lado.
    lados: u32,
    /// Quanto a ponta da folha é redonda, 0..1.
    redonda: f32,
    /// Folha grossa, de beirada escura e com este brilho, 0..1; `None` = fina e lisa.
    brilho: Option<f32>,
    tom: (f32, f32),
}

const COTONEASTER: Miudo = Miudo {
    folhas: 20,
    comp: (0.1, 0.145),
    larg: 0.36,
    abre: (0.75, 1.25),
    pares: false,
    lados: 2,
    redonda: 0.8,
    brilho: None,
    tom: (0.36, 0.68),
};

const BUXO: Miudo = Miudo {
    folhas: 15,
    comp: (0.2, 0.25),
    larg: 0.31,
    abre: (0.65, 1.05),
    pares: true,
    lados: 1,
    redonda: 0.9,
    brilho: Some(0.75),
    tom: (0.298, 0.615),
};

const BUXO_NOVO: Miudo = Miudo {
    folhas: 11,
    comp: (0.2, 0.26),
    larg: 0.29,
    abre: (0.4, 0.8),
    pares: true,
    lados: 0,
    redonda: 0.9,
    brilho: Some(0.5),
    tom: (0.55, 0.85),
};

const ALECRIM: Miudo = Miudo {
    folhas: 17,
    comp: (0.13, 0.22),
    larg: 0.105,
    abre: (0.35, 0.85),
    pares: false,
    lados: 2,
    redonda: 0.0,
    brilho: None,
    tom: (0.36, 0.72),
};

/// Folha pequena e grossa: a beirada escura a separa da vizinha, a nervura é um vinco claro e metade dela pega o
/// brilho do céu.
fn folha_miuda(t: &mut Tela, f: &Folha, r: &Miudo, brilho_max: f32) {
    let lado = Vec2::new(-f.dir.y, f.dir.x);
    let ponta = f.pe + f.dir * f.comp;
    let folga = Vec2::splat(f.comp * 0.45);
    let expoente = 0.75 - 0.35 * r.redonda;
    t.pintar(f.pe.min(ponta) - folga, f.pe.max(ponta) + folga, |p| {
        let q = p - f.pe;
        let u = q.dot(f.dir) / f.comp;
        let v = q.dot(lado) / f.comp - f.arco * u * (1.0 - u);
        if !(0.0..=1.0).contains(&u) {
            return None;
        }
        // cabinho e lâmina
        let corpo = ((u - 0.07) / 0.93).max(0.0).powf(1.0 + 0.2 * r.redonda);
        let meia = (r.larg * (corpo * PI).sin().max(0.0).powf(expoente)).max(if u < 0.12 {
            0.022
        } else {
            0.0
        });
        let dentro = (meia - v.abs()) / r.larg;
        let beirada = 1.0 - smooth(0.02, 0.24, dentro);
        let nervo = 1.0 - smooth(0.012, 0.045, v.abs());
        let dobra = if v > 0.0 { 1.12 } else { 0.86 };
        let brilho =
            (1.0 - smooth(
                0.1,
                0.62,
                ((v / r.larg - 0.42).powi(2) * 3.0 + (u - 0.52).powi(2) * 5.0).sqrt(),
            )) * brilho_max;
        let tom = f.tom * (dobra + 0.3 * nervo) * (1.0 - 0.58 * beirada);
        Some((
            f.cor * tom + Vec3::new(0.24, 0.24, 0.3) * brilho,
            (meia - v.abs()) * f.comp * 0.9,
        ))
    });
}

fn ramo_miudo(g: &mut DetRng, r: &Miudo) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.06, 0.06);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.82);
    let mut hastes = vec![(haste(0.0), haste(1.0), r.folhas)];
    for k in 0..r.lados * 2 {
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let a = haste(0.16 + 0.17 * k as f32);
        let comp = g.range_f32(0.24, 0.34) * (1.1 - 0.17 * k as f32);
        let dir = Vec2::from_angle(-lado * g.range_f32(0.6, 0.85)).rotate(Vec2::Y);
        hastes.push((a, a + dir * comp, r.folhas / 2));
    }
    for &(a, b, _) in &hastes {
        t.risco(a, b, 0.0065, 0.0035, GALHO);
    }
    for &(a, b, n) in &hastes {
        let eixo = (b - a).normalize_or(Vec2::Y);
        for k in 0..=n {
            // aos pares, duas seguidas saem do mesmo nó
            let no = if r.pares { k / 2 * 2 } else { k };
            let s = (no as f32 + 0.8) / (n as f32 + 0.8);
            let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
            let abre = if k == n {
                g.range_f32(-0.2, 0.2)
            } else {
                lado * g.range_f32(r.abre.0, r.abre.1)
            };
            let f = Folha {
                pe: a + (b - a) * s,
                dir: Vec2::from_angle(abre).rotate(eixo),
                comp: g.range_f32(r.comp.0, r.comp.1) * (1.0 - 0.25 * s),
                arco: g.range_f32(-0.2, 0.2),
                nervuras: 4.0,
                cor: Vec3::new(g.range_f32(0.88, 1.18), 1.0, g.range_f32(0.78, 1.1)),
                tom: g.range_f32(r.tom.0, r.tom.1),
            };
            if let Some(brilho) = r.brilho {
                folha_miuda(&mut t, &f, r, brilho);
                continue;
            }
            let expoente = 0.75 - 0.35 * r.redonda;
            t.folha(&f, |t, _| {
                let corpo = r.larg
                    * (t.powf(1.0 + 0.25 * r.redonda) * PI)
                        .sin()
                        .max(0.0)
                        .powf(expoente);
                corpo.max(if t < 0.1 { 0.02 } else { 0.0 })
            });
        }
    }
    t
}

/// Frutos vermelhos, redondos, com o brilho e o umbigo escuro, em cabinhos curtos.
fn frutos_do_cotoneaster(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    for k in 0..7 {
        let a = k as f32 * 2.4 + g.range_f32(-0.3, 0.3);
        let c = Vec2::splat(0.5) + Vec2::from_angle(a) * (0.1 + 0.045 * k as f32);
        t.risco(
            Vec2::new(0.5, 0.45),
            c,
            0.01,
            0.01,
            Vec3::new(0.3, 0.16, 0.1),
        );
        let r = g.range_f32(0.1, 0.125);
        let luz = c + Vec2::new(-0.32, 0.36) * r;
        t.pintar(c - Vec2::splat(r), c + Vec2::splat(r), |p| {
            let d = (p - c).length() / r;
            let brilho = 1.0 - smooth(0.0, 0.34, (p - luz).length() / r);
            let umbigo = 1.0 - smooth(0.1, 0.2, (p - c - Vec2::new(0.25, -0.3) * r).length() / r);
            let cor = Vec3::new(0.9, 0.1, 0.06) * (1.05 - 0.55 * d * d);
            let cor = cor.lerp(Vec3::new(0.16, 0.05, 0.04), umbigo * 0.8);
            Some((cor + Vec3::splat(0.35 * brilho), (1.0 - d) * r))
        });
    }
    t
}

/// Capítulos miúdos, brancos e palha, espalhados na ponta do ramo.
fn flores_do_alecrim(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    for k in 0..26 {
        let s = k as f32 / 25.0;
        let pe = Vec2::new(0.5, 0.05 + 0.72 * s);
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let c = pe
            + Vec2::new(
                lado * g.range_f32(0.06, 0.3) * (1.15 - 0.7 * s),
                g.range_f32(0.06, 0.18),
            );
        t.risco(pe, c, 0.006, 0.004, Vec3::new(0.34, 0.32, 0.2));
        let palha = g.next_f32();
        let cor = Vec3::new(0.92, 0.88, 0.74).lerp(Vec3::new(0.62, 0.5, 0.3), palha * 0.6);
        for _ in 0..7 {
            let d = Vec2::from_angle(g.range_f32(0.2, 2.94)) * g.range_f32(0.018, 0.034);
            t.risco(c, c + d, 0.008, 0.004, cor * g.range_f32(0.8, 1.05));
        }
        t.risco(
            c - Vec2::new(0.0, 0.012),
            c,
            0.013,
            0.012,
            Vec3::new(0.42, 0.44, 0.22),
        );
    }
    t.risco(
        Vec2::new(0.5, 0.0),
        Vec2::new(0.5, 0.8),
        0.008,
        0.005,
        Vec3::new(0.36, 0.34, 0.22),
    );
    t
}

/// Folhas ovadas, brilhantes, de dentes grossos, alternadas.
fn ramo_do_hibisco(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.07, 0.07);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.66);
    t.risco(haste(0.0), haste(1.0), 0.0085, 0.005, GALHO);
    for k in 0..7 {
        let s = 0.12 + 0.88 * k as f32 / 6.0;
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let abre = if k == 6 {
            g.range_f32(-0.2, 0.2)
        } else {
            lado * g.range_f32(0.75, 1.2)
        };
        let pe = haste(s);
        let dir = Vec2::from_angle(abre).rotate(Vec2::Y);
        // cabinho
        let base = pe + dir * 0.05;
        t.risco(pe, base, 0.005, 0.005, Vec3::new(0.7, 0.62, 0.5));
        let f = Folha {
            pe: base,
            dir,
            comp: g.range_f32(0.27, 0.36) * (1.05 - 0.35 * s),
            arco: g.range_f32(-0.2, 0.2),
            nervuras: 5.0,
            cor: Vec3::new(g.range_f32(0.85, 1.12), 1.0, g.range_f32(0.75, 1.05)),
            tom: g.range_f32(0.36, 0.66),
        };
        t.folha(&f, |t, _| {
            let corpo = 0.33 * (t * 6.0).min(1.0).sqrt() * (1.0 - t.powf(1.5)).max(0.0).powf(0.95);
            let dente = if t > 0.35 {
                0.12 * (t * 9.0).fract()
            } else {
                0.0
            };
            corpo * (0.94 + dente)
        });
    }
    t
}

/// Parte da imagem do hibisco que é a pétala; o resto é a coluna de estames.
pub(crate) const PETALA: f32 = 0.75;

/// À esquerda uma pétala, do pé escuro à beirada ondulada; à direita a coluna comprida com o pólen.
fn petala_de_hibisco(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let meio = PETALA * 0.5;
    let fase = g.range_f32(0.0, TAU);
    t.pintar(Vec2::ZERO, Vec2::new(PETALA, 1.0), |p| {
        let (x, y) = ((p.x - meio) / meio, p.y);
        let onda = 0.018 * (x * 6.0 + fase).sin() + 0.007 * (x * 15.0).sin();
        let topo = 0.96 - 0.34 * x.abs().powf(2.6) + onda;
        let larg = 0.13 + 0.83 * smooth(0.0, 0.62, y).powf(0.85);
        let d = ((larg - x.abs()) * meio).min(topo - y);
        // nervuras em leque desde o pé
        let leque = x / larg.max(0.1);
        let nervo =
            (1.0 - smooth(0.0, 0.2, (leque * 5.5 - (leque * 5.5).round()).abs())) * (0.4 + 0.6 * y);
        let garganta = 1.0 - smooth(0.06, 0.34, y + 0.08 * (leque * 9.0).sin());
        let luz = 0.62 + 0.24 * y + 0.05 * (leque * 23.0).sin() - 0.07 * nervo;
        let cor = Vec3::new(1.0, 0.94, 0.94) * luz;
        Some((cor.lerp(Vec3::new(0.42, 0.06, 0.16), garganta * 0.85), d))
    });
    let c = (1.0 + PETALA) * 0.5;
    t.risco(
        Vec2::new(c, 0.0),
        Vec2::new(c, 0.9),
        0.02,
        0.013,
        Vec3::new(0.95, 0.42, 0.46),
    );
    for k in 0..46 {
        let y = 0.42 + 0.5 * k as f32 / 46.0;
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let q = Vec2::new(
            c + lado * g.range_f32(0.03, 0.085),
            y + g.range_f32(0.0, 0.03),
        );
        t.risco(Vec2::new(c, y), q, 0.004, 0.003, Vec3::new(0.95, 0.6, 0.5));
        t.risco(
            q,
            q,
            0.011,
            0.011,
            Vec3::new(1.0, 0.78, 0.24) * g.range_f32(0.8, 1.0),
        );
    }
    t
}

/// Folha composta: cinco a sete folíolos serrilhados, aos pares e um na ponta.
fn folha_do_sabugueiro(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.06, 0.06);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.62);
    t.risco(
        haste(0.0),
        haste(1.0),
        0.0075,
        0.004,
        Vec3::new(0.75, 0.62, 0.5),
    );
    let mut foliolos = Vec::new();
    for par in 0..3 {
        for lado in [-1.0f32, 1.0] {
            let s = 0.3 + 0.27 * par as f32;
            let abre = -lado * (1.12 - 0.12 * par as f32 + g.range_f32(-0.1, 0.1));
            foliolos.push((s, abre, [0.27, 0.34, 0.33][par] * g.range_f32(0.9, 1.08)));
        }
    }
    foliolos.push((1.0, g.range_f32(-0.12, 0.12), 0.36));
    for (s, abre, comp) in foliolos {
        let f = Folha {
            pe: haste(s),
            dir: Vec2::from_angle(abre).rotate(Vec2::Y),
            comp,
            arco: g.range_f32(-0.18, 0.18),
            nervuras: 7.0,
            cor: Vec3::new(g.range_f32(0.88, 1.12), 1.0, g.range_f32(0.75, 1.05)),
            tom: g.range_f32(0.38, 0.64),
        };
        t.folha(&f, |t, _| {
            if t < 0.05 {
                return 0.015;
            }
            let u = (t - 0.05) / 0.95;
            let corpo = 0.225 * (u * 4.0).min(1.0).sqrt() * (1.0 - u.powf(1.7)).max(0.0).powf(0.95);
            corpo * (0.92 + 0.12 * (u * 15.0).fract())
        });
    }
    t
}

/// Prato de flores miúdas cor de creme, vistas de cima, em raios que saem do meio.
fn flores_do_sabugueiro(g: &mut DetRng) -> Tela {
    let mut t = Tela::nova();
    let meio = Vec2::splat(0.5);
    let verde = Vec3::new(0.38, 0.5, 0.2);
    let mut flores = Vec::new();
    for k in 0..190 {
        let a = k as f32 * 2.399_963;
        let beirada = 1.0 + 0.1 * (a * 5.0).sin() + g.range_f32(-0.05, 0.05);
        let r = 0.42 * ((k as f32 + 0.5) / 190.0).sqrt() * beirada;
        flores.push(meio + Vec2::from_angle(a) * r);
    }
    for q in flores.iter().step_by(5) {
        t.risco(meio, *q, 0.006, 0.003, verde);
    }
    for q in &flores {
        let tom = g.range_f32(0.72, 1.0);
        let gira = g.range_f32(0.0, TAU);
        for p in 0..5 {
            let d = Vec2::from_angle(gira + p as f32 * TAU / 5.0) * 0.015;
            t.risco(
                *q + d,
                *q + d * 1.3,
                0.0092,
                0.0085,
                Vec3::new(1.0, 0.97, 0.82) * tom,
            );
        }
        t.risco(*q, *q, 0.006, 0.006, Vec3::new(0.85, 0.76, 0.34) * tom);
    }
    t
}

/// Leque de folhas de lança na ponta de um raminho; `seca` = cor de palha.
fn ramo_do_bambu(g: &mut DetRng, seca: bool) -> Tela {
    let mut t = Tela::nova();
    let curva = g.range_f32(-0.06, 0.06);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.5);
    let cabo = if seca {
        Vec3::new(0.6, 0.5, 0.3)
    } else {
        Vec3::new(0.95, 0.75, 0.6)
    };
    t.risco(haste(0.0), haste(1.0), 0.006, 0.004, cabo);
    for k in 0..8 {
        let s = 0.2 + 0.8 * k as f32 / 7.0;
        let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
        let abre = if k == 7 {
            g.range_f32(-0.12, 0.12)
        } else {
            lado * g.range_f32(0.45, 1.05)
        };
        let f = Folha {
            pe: haste(s),
            dir: Vec2::from_angle(abre).rotate(Vec2::Y),
            comp: g.range_f32(0.36, 0.48),
            arco: g.range_f32(-0.3, 0.3),
            nervuras: 1.0,
            cor: if seca {
                Vec3::new(0.95, 0.78, 0.42)
            } else {
                Vec3::new(g.range_f32(0.88, 1.15), 1.0, g.range_f32(0.7, 1.0))
            },
            tom: g.range_f32(0.42, 0.72),
        };
        t.folha(&f, |t, _| {
            if t < 0.03 {
                return 0.01;
            }
            0.085 * (t * 6.0).min(1.0).sqrt() * (1.0 - t.powf(2.2)).max(0.0)
        });
    }
    t
}
