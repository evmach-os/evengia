//! Copa dos arbustos: tiras curvas (fronde, ramo de folhas, flor), cada uma com um ou mais cartões de mesmo pé
//! e mesma ordem de saída, para a tira encolher e crescer inteira.

use super::{Galho, Jeito, Massa, TreeParams, TreeSpecies, Vec3, perpendicular, quanto_balanca};
use crate::gpu::arvores::{CAMADA_ARBUSTOS, arbustos};
use crate::scene::{Juntas, VisualMesh, VisualMeshKind, VisualVertex};
use sim_core::DetRng;
use std::f32::consts::TAU;
use std::sync::Arc;

/// Quanto o caule entra no chão, m: na ladeira o pé não fica no ar.
const ENTERRA: f32 = 0.1;

pub(super) fn jeito(e: TreeSpecies) -> Jeito {
    let v = Vec3::new;
    let (casca, folha) = match e {
        TreeSpecies::Samambaia => ([v(1.6, 4.2, 1.6); 3], v(1.15, 0.62, 0.9)),
        TreeSpecies::Azaleia => (
            [v(2.6, 3.2, 4.0), v(2.4, 3.0, 3.6), v(1.9, 2.8, 2.6)],
            v(1.0, 0.42, 1.0),
        ),
        _ => (
            [v(2.0, 2.7, 3.5), v(1.7, 2.2, 2.7), v(1.3, 1.6, 1.7)],
            v(1.95, 0.62, 1.1),
        ),
    };
    Jeito {
        // casca lisa, com riscos
        camada: 2,
        pe: 0.0,
        casca,
        folha,
        cartao: 0.0,
        arco: 0.04,
    }
}

/// Quantos trechos do eixo têm haste desenhada: na samambaia, só o pé, porque a fronde já traz a dela.
pub(super) fn trechos_com_haste(e: TreeSpecies, trechos: usize) -> usize {
    if e == TreeSpecies::Samambaia {
        trechos.min(1)
    } else {
        trechos
    }
}

/// Leva o pé dos caules para baixo da terra, só no desenho.
pub(super) fn enterrar(galhos: &mut [Galho]) {
    for b in galhos.iter_mut().filter(|b| b.ordem == 0) {
        let d = (b.pontos[1] - b.pontos[0]).normalize_or(Vec3::Y);
        b.pontos[0] -= (d + Vec3::Y).normalize_or(Vec3::Y) * ENTERRA;
    }
}

/// Cartão de quatro cantos, do pé (0 e 1) para a ponta (2 e 3).
struct Pedaco {
    cantos: [Vec3; 4],
    normais: [Vec3; 4],
    /// Altura na textura, embaixo e em cima.
    v: [f32; 2],
    folha: u32,
}

/// O que sai junto quando a copa rareia.
pub(super) struct Tira {
    pe: Vec3,
    pedacos: Vec<Pedaco>,
    camada: u32,
    /// Textura ao contrário: o mesmo desenho rende dois.
    espelho: bool,
    tom: Vec3,
    ordem: f32,
    balanca: f32,
}

struct Copa<'a, F> {
    g: &'a mut DetRng,
    dona: F,
    chao: f32,
    alto: f32,
    /// Primeira camada da espécie.
    camada: u32,
    tiras: Vec<Tira>,
}

impl<F: Fn(Vec3) -> Option<u32>> Copa<'_, F> {
    /// Tira pelos `pontos`, com a largura de cada um; `cara` é para onde a face olha.
    fn tira(&mut self, pontos: &[(Vec3, f32)], cara: Vec3, camada: u32, tom: Vec3) {
        let pe = pontos[0].0;
        let n = pontos.len() - 1;
        let eixo = |k: usize| {
            let (a, b) = (pontos[k.saturating_sub(1)].0, pontos[(k + 1).min(n)].0);
            (b - a).normalize_or(Vec3::Y)
        };
        let lado = |k: usize| eixo(k).cross(cara).normalize_or(perpendicular(eixo(k)));
        let mut pedacos = Vec::with_capacity(n);
        for k in 0..n {
            let ((a, la), (b, lb)) = (pontos[k], pontos[k + 1]);
            let Some(folha) = (self.dona)((a + b) * 0.5) else {
                return;
            };
            let (sa, sb) = (lado(k), lado(k + 1));
            let (na, nb) = (sa.cross(eixo(k)), sb.cross(eixo(k + 1)));
            // a normal abre para as beiradas: a luz corre de um lado ao outro, como numa folha côncava
            let abre = 0.45;
            pedacos.push(Pedaco {
                cantos: [
                    a - sa * (la * 0.5),
                    a + sa * (la * 0.5),
                    b + sb * (lb * 0.5),
                    b - sb * (lb * 0.5),
                ],
                normais: [
                    na - sa * abre,
                    na + sa * abre,
                    nb + sb * abre,
                    nb - sb * abre,
                ]
                .map(|v| v.normalize_or(Vec3::Y)),
                v: [k as f32 / n as f32, (k + 1) as f32 / n as f32],
                folha,
            });
        }
        self.tiras.push(Tira {
            pe,
            pedacos,
            camada: self.camada + camada,
            espelho: self.g.next_f32() < 0.5,
            tom,
            ordem: 0.0,
            balanca: quanto_balanca(pe.y - self.chao, self.alto),
        });
    }

    fn tom(&mut self, luz: f32) -> Vec3 {
        let g = &mut *self.g;
        let seco = g.next_f32().powi(7);
        Vec3::new(
            g.range_f32(0.85, 1.18) + 0.6 * seco,
            g.range_f32(0.92, 1.08),
            g.range_f32(0.82, 1.12),
        ) * (luz * g.range_f32(0.86, 1.12))
    }

    /// Ramo que sai de `pe` e verga com o próprio peso.
    fn ramo(&mut self, pe: Vec3, dir: Vec3, comp: f32, larg: f32, cai: f32, camada: u32, luz: f32) {
        let mut p = pe;
        let mut d = dir.normalize_or(Vec3::Y);
        let mut pontos = vec![(p, larg)];
        for _ in 0..2 {
            p += d * (comp * 0.5);
            pontos.push((p, larg));
            d = (d - Vec3::Y * cai).normalize_or(d);
        }
        // a folha se deita para a luz, uma mais, outra menos
        let g = &mut *self.g;
        let cara = Vec3::Y * 0.75 + Vec3::new(g.normal(), g.normal(), g.normal()) * 0.5;
        let tom = self.tom(luz);
        self.tira(&pontos, cara, camada, tom);
    }

    /// Cartão deitado de frente para `cara`, de lado `lado`, com o meio um pouco para dentro.
    fn flor(&mut self, centro: Vec3, cara: Vec3, tam: f32, tom: Vec3) {
        let cara = cara.normalize_or(Vec3::Y);
        let u = perpendicular(cara);
        let a = self.g.range_f32(0.0, TAU);
        let eixo = u * a.cos() + cara.cross(u) * a.sin();
        let borda = eixo * (tam * 0.5);
        let fundo = centro - cara * (tam * 0.06);
        self.tira(
            &[(centro - borda, tam), (fundo, tam), (centro + borda, tam)],
            cara,
            arbustos::POR_ESPECIE - 1,
            tom,
        );
    }
}

/// Monta a copa: as tiras já na ordem em que saem.
pub(super) fn copa(
    p: &TreeParams,
    galhos: &[Galho],
    (chao, alto): (f32, f32),
    g: &mut DetRng,
    dona: impl Fn(Vec3) -> Option<u32>,
) -> Vec<Tira> {
    let especie = p.especie as u32 - TreeSpecies::Samambaia as u32;
    let mut c = Copa {
        g,
        dona,
        chao,
        alto,
        camada: CAMADA_ARBUSTOS + especie * arbustos::POR_ESPECIE,
        tiras: Vec::new(),
    };
    let (vico, floracao) = (p.vico.clamp(0.1, 1.0), p.floracao.clamp(0.0, 1.0));
    match p.especie {
        TreeSpecies::Samambaia => samambaia(&mut c, galhos, vico),
        TreeSpecies::Azaleia => azaleia(&mut c, galhos, vico, floracao, p.seed),
        _ => aveleira(&mut c, galhos, vico, floracao),
    }
    let mut tiras = c.tiras;
    for k in (1..tiras.len()).rev() {
        tiras.swap(k, g.below(k as u32 + 1) as usize);
    }
    let n = tiras.len() as f32;
    for (k, t) in tiras.iter_mut().enumerate() {
        t.ordem = k as f32 / n;
    }
    tiras
}

fn samambaia<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32) {
    for b in galhos {
        let comp: f32 = b.pontos.windows(2).map(|w| w[0].distance(w[1])).sum();
        let deitada = 1.0 - (b.pontos[b.pontos.len() - 1].y - c.chao) / c.alto.max(0.1);
        // as mais velhas, embaixo, secam
        let seca = c.g.next_f32() < 0.02 + 0.14 * deitada.max(0.0) * (1.6 - vico);
        let larg = comp * arbustos::LARGURA_DA_FRONDE * c.g.range_f32(0.9, 1.15);
        // ela torce um pouco: não se vê a fila de frondes iguais
        let torce = c.g.range_f32(-0.45, 0.45);
        let pontos: Vec<(Vec3, f32)> = b.pontos.iter().map(|&p| (p, larg)).collect();
        let d = pontos[pontos.len() - 1].0 - pontos[0].0;
        let lado = d.cross(Vec3::Y).normalize_or(Vec3::X);
        let (camada, tom) = if seca {
            (2, Vec3::new(0.13, 0.175, 0.11) * c.g.range_f32(0.7, 1.1))
        } else {
            let nova = 1.12 - 0.3 * deitada.clamp(0.0, 1.0);
            (c.g.below(2), c.tom(nova))
        };
        c.tira(&pontos, Vec3::Y + lado * torce, camada, tom);
    }
}

fn azaleia<F: Fn(Vec3) -> Option<u32>>(
    c: &mut Copa<F>,
    galhos: &[Galho],
    vico: f32,
    flor: f32,
    seed: u64,
) {
    // a cor da flor é do pé inteiro e não muda com o lugar: a de cenário é igual à de partículas
    let matiz = DetRng::new(seed ^ 0xF10A).next_f32();
    let cor = if matiz < 0.45 {
        Vec3::new(0.62, 0.085, 0.24)
    } else if matiz < 0.75 {
        Vec3::new(0.66, 0.2, 0.36)
    } else if matiz < 0.9 {
        Vec3::new(0.62, 0.07, 0.1)
    } else {
        Vec3::new(0.7, 0.62, 0.6)
    };
    // um lado floresce mais que o outro
    let sol = c.g.range_f32(0.0, TAU);
    let sol = Vec3::new(sol.cos(), 0.6, sol.sin());
    let meio = galhos[0].pontos[0];
    let filhos: std::collections::BTreeSet<[u32; 3]> = (galhos.iter())
        .map(|b| b.pontos[0].to_array().map(f32::to_bits))
        .collect();
    for b in galhos.iter().filter(|b| b.ordem > 0) {
        let n = b.pontos.len();
        let fim = b.pontos[n - 1];
        let d = (fim - b.pontos[n - 2]).normalize_or(Vec3::Y);
        let ponta = !filhos.contains(&fim.to_array().map(f32::to_bits));
        let luz = 0.62 + 0.4 * ((fim.y - c.chao) / c.alto.max(0.1)).clamp(0.0, 1.0);
        if !ponta {
            // galho velho: uma ou outra folha
            for _ in 0..(2.4 * vico * b.ordem.min(3) as f32 / 3.0 + c.g.next_f32()) as u32 {
                let volta = c.g.range_f32(0.0, TAU);
                let u = perpendicular(d);
                let fora = u * volta.cos() + d.cross(u) * volta.sin() + d * 0.5 + Vec3::Y * 0.3;
                let k = 1 + c.g.below(n as u32 - 1) as usize;
                let pe = b.pontos[k - 1].lerp(b.pontos[k], c.g.next_f32());
                let camada = c.g.below(2);
                let comp = c.g.range_f32(0.07, 0.1);
                c.ramo(pe, fora, comp, comp, 0.2, camada, luz * 0.85);
            }
            continue;
        }
        // cada ponta é um buquê separado do vizinho: entre eles se vê o céu
        let giro = c.g.range_f32(0.0, TAU);
        let u = perpendicular(d);
        let w = d.cross(u);
        let quantos = 2 + (3.4 * vico * c.g.range_f32(0.6, 1.0)) as u32;
        for k in 0..quantos {
            let a = giro + k as f32 * 2.399_963;
            let fora = u * a.cos() + w * a.sin();
            let abre = 0.25 + 0.75 * k as f32 / quantos as f32;
            let comp = c.g.range_f32(0.085, 0.125);
            let camada = c.g.below(2);
            c.ramo(
                fim - d * 0.015,
                d + fora * abre,
                comp,
                comp,
                0.25,
                camada,
                luz,
            );
        }
        let lado = (fim - meio).normalize_or(Vec3::Y).dot(sol.normalize());
        if c.g.next_f32() < flor * (0.95 + 0.6 * lado) {
            let cara = (d + Vec3::Y * 0.4).normalize_or(d);
            for k in 0..3 {
                let a = giro + k as f32 * TAU / 3.0;
                let fora = u * a.cos() + w * a.sin();
                let tam = c.g.range_f32(0.075, 0.098);
                let tom = cor * c.g.range_f32(0.82, 1.15);
                let centro = fim + cara * 0.055 + fora * 0.03;
                c.flor(centro, cara + fora * 0.75, tam, tom);
            }
        }
    }
}

fn aveleira<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32, flor: f32) {
    for b in galhos {
        let rebento = b.ordem == 0 && b.raios[0] < 0.008;
        let n = b.pontos.len() - 1;
        // uns galhos vingam, outros quase não têm folha: abrem-se vãos
        let vigor = c.g.range_f32(0.45, 1.25) * (0.35 + 0.65 * vico);
        let passo = if b.ordem == 2 { 0.075 } else { 0.12 };
        let mut lado = 1.0f32;
        for k in 0..n {
            let (a, z) = (b.pontos[k], b.pontos[k + 1]);
            let alto = ((z.y - c.chao) / c.alto.max(0.1)).clamp(0.0, 1.0);
            // vara nua embaixo
            if b.ordem == 0 && !rebento && (k as f32) < n as f32 * 0.55 {
                continue;
            }
            let d = (z - a).normalize_or(Vec3::Y);
            let fora = d.cross(Vec3::Y).normalize_or(Vec3::X);
            let quantos = (a.distance(z) / passo * vigor + c.g.next_f32()) as u32;
            for _ in 0..quantos {
                lado = -lado;
                let pe = a.lerp(z, c.g.next_f32());
                let dir = d * 0.6
                    + fora * (lado * c.g.range_f32(0.5, 1.0))
                    + Vec3::Y * c.g.range_f32(-0.25, 0.35);
                let comp = c.g.range_f32(0.2, 0.3);
                let cai = c.g.range_f32(0.25, 0.6);
                let camada = c.g.below(2);
                c.ramo(pe, dir, comp, comp, cai, camada, 0.66 + 0.4 * alto);
            }
        }
        let fim = b.pontos[n];
        let d = (fim - b.pontos[n - 1]).normalize_or(Vec3::Y);
        let camada = c.g.below(2);
        let comp = c.g.range_f32(0.2, 0.28);
        c.ramo(fim - d * 0.01, d, comp, comp, 0.35, camada, 0.95);
        if b.ordem == 2 && c.g.next_f32() < flor * 0.35 {
            // o cacho pende debaixo do ramo
            let g = &mut *c.g;
            let cara = Vec3::new(g.normal(), 0.1, g.normal());
            let tam = g.range_f32(0.055, 0.075);
            let tom = Vec3::new(0.3, 0.3, 0.3) * g.range_f32(0.85, 1.15);
            c.tira(
                &[(fim, tam), (fim - Vec3::Y * tam, tam)],
                cara,
                arbustos::POR_ESPECIE - 1,
                tom,
            );
        }
    }
}

/// As tiras que saem depois de `corte`. `poses` = onde começam as poses das folhas.
pub(super) fn malha(tiras: &[Tira], corte: f32, poses: u32) -> Arc<VisualMesh> {
    let mut m = Massa::default();
    for t in tiras.iter().take_while(|t| t.ordem < corte) {
        for q in &t.pedacos {
            let base = m.v.len() as u32;
            for (k, (x, y)) in [(0.0, 0), (1.0, 0), (1.0, 1), (0.0, 1)]
                .into_iter()
                .enumerate()
            {
                let u = if t.espelho { 1.0 - x } else { x };
                m.v.push(VisualVertex {
                    position: q.cantos[k].to_array(),
                    normal: q.normais[k].to_array(),
                    local: t.pe.to_array(),
                    color: [t.tom.x, t.tom.y, t.tom.z, t.balanca],
                    params: [1.0, 0.0, t.ordem, t.camada as f32],
                    state: [u, 0.998 - q.v[y] * 0.996],
                });
                m.j.push(Juntas::uma((poses + q.folha) as u16));
            }
            m.t.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    m.pronta(VisualMeshKind::Copa)
}
