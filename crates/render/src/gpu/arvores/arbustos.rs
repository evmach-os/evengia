//! Ramos, frondes, flores e frutos dos arbustos: três camadas por espécie (folha, outra folha e flor).

use super::{Folha, GALHO, Tela, smooth};
use glam::{Vec2, Vec3};
use sim_core::DetRng;
use std::f32::consts::{PI, TAU};

/// Camadas por espécie; a última é a de flor, que tem cor própria em vez da cor da folha.
pub(crate) const POR_ESPECIE: u32 = 3;
/// Quantas espécies têm desenho.
pub(crate) const ESPECIES: u32 = 3;

/// Largura da fronde da samambaia, fração do comprimento.
pub(crate) const LARGURA_DA_FRONDE: f32 = 0.36;

pub(super) fn desenho(k: u32) -> Tela {
    let mut g = DetRng::new(0xA2B0_0000 + u64::from(k));
    match (k / POR_ESPECIE, k % POR_ESPECIE) {
        (0, seca) => fronde(&mut g, seca == POR_ESPECIE - 1),
        (1, 2) => flores_da_azaleia(&mut g),
        (1, _) => ramo_da_azaleia(&mut g),
        (_, 2) => avelas(&mut g),
        _ => ramo_da_aveleira(&mut g),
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
