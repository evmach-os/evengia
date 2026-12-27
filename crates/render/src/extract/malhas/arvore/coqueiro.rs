//! Coqueiro (só `arvore_cenario`): estipe curvo com anéis, bainha de fibra, cocos e uma coroa de folhas longas.
//!
//! A folha é uma raque curva com folíolos dos dois lados. Cada tira de malha leva 1, 2, 4... folíolos do mesmo
//! desenho, conforme a distância: a folha tem a mesma forma em todos os níveis, com menos vértices.

use super::{
    Arvore, CORTES, Juntas, Massa, Pose, VisualMesh, VisualMeshKind, VisualVertex, perpendicular,
    quanto_balanca, semente_de,
};
use crate::extract::geometria::hash01;
use crate::gpu::arvores::{CAMADA_ESTIPE, CAMADA_FIBRA, CAMADA_FOLIOLOS, FOLIOLOS_NA_IMAGEM};
use generators::{TreeParams, grow_tree};
use glam::{Quat, Vec3};
use sim_core::{Aabb, DetRng};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Folíolos de cada lado de uma folha: múltiplo da maior tira.
const FOLIOLOS: usize = 64;

/// Folíolos por tira e linhas ao longo dela, em cada nível da copa.
const TIRAS: [(usize, usize); CORTES.len()] = [(1, 4), (2, 3), (4, 3), (8, 2), (16, 2)];

/// Trechos da raque.
const TRECHOS: usize = 16;

/// Onde os folíolos começam: antes disso a raque é nua.
const PECIOLO: f32 = 0.13;

/// Altura de um anel do estipe, m.
const ANEL: f32 = 0.11;

/// Anéis numa repetição da casca (`estipe` em `gpu/arvores.rs`).
const ANEIS_NA_IMAGEM: f32 = 4.0;

// aparências: uma pose para cada, que depois é gravada nos vértices
const ESTIPE: u16 = 0;
const FIBRA: u16 = 1;
const COCO: u16 = 2;
const VERDE: u16 = 3;
const SECA: u16 = 4;

/// Uma folha da coroa.
struct Folha {
    eixo: Vec<Vec3>,
    /// Lado direito e face de cima em cada ponto do eixo.
    lado: Vec<Vec3>,
    cima: Vec<Vec3>,
    comp: f32,
    /// 0 = nova, 1 = velha.
    idade: f32,
    seca: bool,
    tom: Vec3,
    semente: u32,
}

impl Folha {
    /// Ponto do eixo, tangente, lado e face em `t` (0..1).
    fn em(&self, t: f32) -> [Vec3; 4] {
        let x = t.clamp(0.0, 1.0) * TRECHOS as f32;
        let k = (x as usize).min(TRECHOS - 1);
        let f = x - k as f32;
        let entre = |v: &[Vec3]| v[k].lerp(v[k + 1], f);
        [
            entre(&self.eixo),
            (self.eixo[k + 1] - self.eixo[k]).normalize_or(Vec3::Y),
            entre(&self.lado).normalize_or(Vec3::X),
            entre(&self.cima).normalize_or(Vec3::Y),
        ]
    }
}

fn degrau(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A coroa: as folhas novas em pé no meio, as velhas deitadas, e umas secas penduradas junto ao estipe.
fn coroa(topo: Vec3, alto: f32, eixo: Vec3, g: &mut DetRng) -> Vec<Folha> {
    let vivas = 21 + g.below(5) as usize;
    let secas = 2 + g.below(3) as usize;
    let comp = (1.7 + 0.33 * alto).clamp(0.8, 5.2);
    let mut volta = g.range_f32(0.0, TAU);
    let mut out = Vec::with_capacity(vivas + secas);
    for n in 0..vivas + secas {
        let seca = n >= vivas;
        let idade = if seca {
            1.0
        } else {
            (n as f32 + g.range_f32(-0.3, 0.3)).max(0.0) / vivas as f32
        };
        volta += 2.399_963 + g.range_f32(-0.22, 0.22);
        // ângulo com o horizonte no pé, e quanto a folha cai até a ponta
        let (sobe, cai) = if seca {
            (g.range_f32(-0.9, -0.35), g.range_f32(0.5, 0.9))
        } else {
            (
                1.42 - 1.55 * idade.powf(0.85) + g.range_f32(-0.1, 0.1),
                0.75 + 0.75 * idade + g.range_f32(-0.12, 0.2),
            )
        };
        let comp = comp
            * g.range_f32(0.88, 1.08)
            * (0.62 + 0.38 * degrau(0.0, 0.25, idade))
            * if seca { 0.8 } else { 1.0 };
        let desvia = g.range_f32(-0.35, 0.35);
        let torce = g.range_f32(-0.5, 0.5);
        let passo = comp / TRECHOS as f32;
        // sai da bainha: um palmo para fora do meio do estipe
        let radial = Vec3::new(volta.cos(), 0.0, volta.sin());
        let mut p = topo + radial * 0.07 - eixo * (0.06 + 0.3 * idade);
        let (mut pontos, mut lado, mut cima) = (vec![p], Vec::new(), Vec::new());
        for k in 0..=TRECHOS {
            let t = k as f32 / TRECHOS as f32;
            let e = (sobe - cai * t.powf(1.35)).max(-1.5);
            let az = volta + desvia * t * t;
            let d = Vec3::new(az.cos() * e.cos(), e.sin(), az.sin() * e.cos());
            let l = Vec3::new(-az.sin(), 0.0, az.cos());
            let q = Quat::from_axis_angle(d, torce * t);
            lado.push(q * l);
            cima.push(q * l.cross(d));
            if k < TRECHOS {
                p += d * passo;
                pontos.push(p);
            }
        }
        let velha = degrau(0.62, 1.0, idade);
        let tom = if seca {
            Vec3::splat(g.range_f32(0.75, 1.2))
        } else {
            // as de baixo amarelam
            Vec3::ONE.lerp(Vec3::new(1.5, 1.08, 0.9), velha * g.next_f32())
                * g.range_f32(0.88, 1.12)
                * (1.0 - 0.18 * idade)
        };
        out.push(Folha {
            eixo: pontos,
            lado,
            cima,
            comp,
            idade,
            seca,
            tom,
            semente: g.below(u32::MAX),
        });
    }
    out
}

/// O que a copa inteira partilha: o balanço do topo e o centro da coroa.
struct Topo {
    balanca: f32,
    centro: Vec3,
}

/// Uma tira de `n` folíolos a partir do folíolo `k`, do lado `s` (±1).
fn tira(m: &mut Massa, f: &Folha, topo: &Topo, (k, n): (usize, usize), linhas: usize, s: f32) {
    let r = |c: u32| hash01(f.semente ^ (k as u32 * 2 + u32::from(s > 0.0)), c) - 0.5;
    let base = m.v.len() as u32;
    let em = |q: usize| PECIOLO + (1.0 - PECIOLO) * q as f32 / FOLIOLOS as f32;
    // o acaso de um folíolo; numa tira de muitos ele se cancela
    let acaso = 1.0 / (n as f32).sqrt();
    let u0 = (k % FOLIOLOS_NA_IMAGEM as usize) as f32 / FOLIOLOS_NA_IMAGEM;
    let caidos = if f.seca { 1.0 } else { 0.22 + 0.5 * f.idade };
    for (borda, q) in [(0.0, k), (1.0, k + n)] {
        let t = em(q);
        let [pe, eixo, lado, cima] = f.em(t);
        let x = (t - PECIOLO) / (1.0 - PECIOLO);
        let comp = f.comp
            * 0.235
            * (0.4 + 0.6 * degrau(0.0, 0.2, x))
            * (1.0 - 0.7 * x.powf(2.6))
            * (1.0 + 0.24 * r(1) * acaso)
            * if f.seca { 0.8 } else { 1.0 };
        // abrem quase de lado perto do pé e se fecham para a ponta
        let frente = 0.42 + 0.75 * x + 0.3 * r(2) * acaso;
        let ergue = if f.seca { -0.2 } else { 0.42 - 0.3 * f.idade } + 0.36 * r(3) * acaso;
        let d = (lado * s * frente.cos() + eixo * frente.sin() + cima * ergue).normalize_or(lado);
        let cai = (caidos + 0.3 * r(4) * acaso).max(0.05);
        // fração da folha até aqui, para ela balançar mais na ponta
        let flexao = t * t;
        for j in 0..=linhas {
            let v = j as f32 / linhas as f32;
            // o peso dobra o folíolo para baixo sem esticá-lo
            let desce = cai * v * v;
            let p = pe + (d * v - Vec3::Y * desce).clamp_length_max(v.max(1e-4)) * comp;
            let rumo = d - Vec3::Y * (2.0 * cai * v);
            let mut normal = rumo.cross(eixo).normalize_or(cima) * s;
            if normal.dot(cima) < 0.0 {
                normal = -normal;
            }
            let fora = (p - topo.centro).normalize_or(Vec3::Y);
            let normal = (normal * 0.7 + fora * 0.4 + Vec3::Y * 0.2).normalize_or(Vec3::Y);
            // no meio da coroa a luz chega pouco
            let luz = 0.55 + 0.45 * degrau(0.03, 0.42, t + 0.12 * v);
            let tom = f.tom * (luz * (1.0 + 0.2 * r(5) * acaso));
            m.v.push(VisualVertex {
                position: p.to_array(),
                normal: normal.to_array(),
                local: f.eixo[0].to_array(),
                color: [tom.x, tom.y, tom.z, topo.balanca],
                params: [1.0, 0.0, flexao, CAMADA_FOLIOLOS as f32],
                state: [
                    u0 + borda * n as f32 / FOLIOLOS_NA_IMAGEM,
                    0.998 - v * 0.996,
                ],
            });
            m.j.push(Juntas::uma(if f.seca { SECA } else { VERDE }));
        }
    }
    let l = linhas as u32 + 1;
    for j in 0..linhas as u32 {
        let q = base + j;
        m.t.extend([q, q + l, q + l + 1, q, q + l + 1, q + 1]);
    }
}

/// Raque da folha: tubo achatado, com a cor do meio de um folíolo.
fn raque(m: &mut Massa, f: &Folha, topo: &Topo, lados: usize) {
    let base = m.v.len() as u32;
    let porte = f.comp / 4.0;
    let l1 = lados + 1;
    for k in 0..=TRECHOS {
        let t = k as f32 / TRECHOS as f32;
        let [p, _, lado, cima] = f.em(t);
        let largo = porte * (0.02 * (1.0 - t) + 0.004 + 0.05 * (-t / 0.05).exp());
        let alto = porte * (0.017 * (1.0 - t) + 0.004 + 0.012 * (-t / 0.05).exp());
        for q in 0..=lados {
            let a = TAU * (q % lados) as f32 / lados as f32;
            let n = lado * (a.cos() / largo) + cima * (a.sin() / alto);
            let tom = f.tom * if f.seca { 0.8 } else { 1.25 };
            m.v.push(VisualVertex {
                position: (p + lado * (a.cos() * largo) + cima * (a.sin() * alto)).to_array(),
                normal: n.normalize_or(cima).to_array(),
                local: f.eixo[0].to_array(),
                color: [tom.x * 1.1, tom.y, tom.z, topo.balanca],
                params: [1.0, 0.0, t * t, CAMADA_FOLIOLOS as f32],
                state: [0.5 / FOLIOLOS_NA_IMAGEM, 0.7],
            });
            m.j.push(Juntas::uma(if f.seca { SECA } else { VERDE }));
        }
    }
    for k in 0..TRECHOS as u32 {
        for q in 0..lados as u32 {
            let a = base + k * l1 as u32 + q;
            let l = l1 as u32;
            m.t.extend([a, a + l, a + l + 1, a, a + l + 1, a + 1]);
        }
    }
}

fn copa(folhas: &[Folha], topo: &Topo, nivel: usize) -> Arc<VisualMesh> {
    let (n, linhas) = TIRAS[nivel];
    let mut m = Massa::default();
    if nivel < 3 {
        for f in folhas {
            raque(&mut m, f, topo, [6, 4, 3][nivel]);
        }
    }
    // a sombra só desenha o começo da malha (`FRACAO_NA_SOMBRA`): uma tira em cada três fica para o fim
    for do_fim in [false, true] {
        for f in folhas {
            for (q, k) in (0..FOLIOLOS).step_by(n).enumerate() {
                if (q % 3 == 2) == do_fim {
                    tira(&mut m, f, topo, (k, n), linhas, 1.0);
                    tira(&mut m, f, topo, (k, n), linhas, -1.0);
                }
            }
        }
    }
    m.pronta(VisualMeshKind::Copa)
}

/// Madeira em montagem: altura do pé e da árvore, para o balanço e a terra do pé.
struct Madeira {
    m: Massa,
    alto: f32,
}

/// Aparência de uma parte da madeira.
#[derive(Clone, Copy)]
struct Pele {
    pose: u16,
    camada: u32,
    tom: f32,
}

impl Madeira {
    fn ponto(&mut self, p: Vec3, n: Vec3, uv: [f32; 2], y: f32, pele: Pele) {
        self.m.v.push(VisualVertex {
            position: p.to_array(),
            normal: n.to_array(),
            local: [uv[0], uv[1], quanto_balanca(y, self.alto)],
            color: [pele.tom, pele.tom, pele.tom, p.y],
            params: [1.0, 0.0, 0.0, pele.camada as f32],
            state: [0.0; 2],
        });
        self.m.j.push(Juntas::uma(pele.pose));
    }

    fn costurar(&mut self, base: u32, voltas: usize, lados: usize) {
        let l = lados as u32 + 1;
        for k in 0..voltas as u32 {
            for q in 0..lados as u32 {
                let a = base + k * l + q;
                self.m.t.extend([a, a + l, a + l + 1, a, a + l + 1, a + 1]);
            }
        }
    }

    /// Tubo em pé pelos pontos dados: centro, raio e a repetição da casca ao longo dele.
    fn tubo(&mut self, pontos: &[(Vec3, f32, f32)], lados: usize, voltas: f32, pele: Pele) {
        let base = self.m.v.len() as u32;
        let n = pontos.len();
        let mut u = Vec3::X;
        for (k, &(c, r, v)) in pontos.iter().enumerate() {
            let (a, b) = (pontos[k.saturating_sub(1)], pontos[(k + 1).min(n - 1)]);
            let d = (b.0 - a.0).normalize_or(Vec3::Y);
            u = (u - d * d.dot(u)).normalize_or(perpendicular(d));
            let w = d.cross(u);
            let abre = (b.1 - a.1) / a.0.distance(b.0).max(1e-4);
            for q in 0..=lados {
                let ang = TAU * (q % lados) as f32 / lados as f32;
                let fora = u * ang.cos() + w * ang.sin();
                let uv = [voltas * q as f32 / lados as f32, v];
                self.ponto(
                    c + fora * r,
                    (fora - d * abre).normalize_or(fora),
                    uv,
                    c.y,
                    pele,
                );
            }
        }
        self.costurar(base, n - 1, lados);
    }

    /// Coco: ovo de pé, com a ponta para baixo.
    fn coco(&mut self, c: Vec3, r: f32, (lados, voltas): (usize, usize), pele: Pele) {
        let base = self.m.v.len() as u32;
        for k in 0..=voltas {
            let a = PI * k as f32 / voltas as f32;
            for q in 0..=lados {
                let b = TAU * (q % lados) as f32 / lados as f32;
                let n = Vec3::new(a.sin() * b.cos(), -a.cos(), a.sin() * b.sin());
                let ponta = 1.0 - 0.14 * a.cos().max(0.0).powi(2);
                let p = c + n * Vec3::new(r * ponta, r * 1.22, r * ponta);
                let uv = [q as f32 / lados as f32, k as f32 / voltas as f32];
                // preso à coroa: balança com o topo
                self.ponto(p, n, uv, self.alto, pele);
            }
        }
        self.costurar(base, voltas, lados);
    }
}

/// Monta o coqueiro no pé da origem, com as poses que dão a cor de cada parte. `cor` = a do material pelo nome,
/// só usada quando a cena troca o material padrão.
pub(in crate::extract::malhas) fn montar(
    p: &TreeParams,
    cor: impl Fn(&str) -> Vec3,
) -> Option<(Arvore, Vec<Pose>)> {
    crate::gpu::arvores::preparar_especies(&[p.especie]);
    let e = grow_tree(p).ok()?;
    let (primeiro, ultimo) = (e.segments.first()?, e.segments.last()?);
    let (topo, alto) = (ultimo.b, ultimo.b.y);
    let semente = semente_de(p.seed, Vec3::ZERO);
    let mut g = DetRng::new(semente ^ 0xC0C0);
    let eixo_do_topo = (ultimo.b - ultimo.a).normalize_or(Vec3::Y);
    let folhas = if p.folhas {
        coroa(topo, alto, eixo_do_topo, &mut g)
    } else {
        Vec::new()
    };

    // ---- estipe
    let em = |y: f32| -> (Vec3, f32) {
        let s = (e.segments.iter().find(|s| s.b.y >= y)).unwrap_or(ultimo);
        let f = (y - s.a.y) / (s.b.y - s.a.y).max(1e-6);
        (s.a.lerp(s.b, f), s.ra + (s.rb - s.ra) * f.clamp(0.0, 1.0))
    };
    let aneis = (alto / ANEL).round().max(3.0);
    let r0 = primeiro.ra;
    let raio = |y: f32, r: f32| {
        // o pé é um bulbo, e a coroa aperta o topo
        r * (1.0 + 0.75 * (-y.max(0.0) / (1.3 * r0)).exp())
    };
    let cocos: Vec<(Vec3, f32, f32)> = if p.folhas && alto > 2.5 {
        let quantos = 6 + g.below(6);
        let ini = g.range_f32(0.0, TAU);
        (0..quantos)
            .map(|k| {
                // em cachos de três
                let a = ini + (k / 3) as f32 * 2.2 + (k % 3) as f32 * 0.62 + g.range_f32(-0.1, 0.1);
                let fora = Vec3::new(a.cos(), 0.0, a.sin()) * g.range_f32(0.2, 0.27);
                let desce = 0.3 + 0.13 * (k % 2) as f32 + g.range_f32(0.0, 0.1);
                (
                    topo + fora - eixo_do_topo * desce,
                    g.range_f32(0.09, 0.118),
                    g.range_f32(0.75, 1.25),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let madeira = std::array::from_fn(|n| {
        let mut w = Madeira {
            m: Massa::default(),
            alto,
        };
        let casca = Pele {
            pose: ESTIPE,
            camada: CAMADA_ESTIPE,
            tom: 1.0,
        };
        // de perto o degrau de cada anel aparece no contorno
        let fases: &[f32] = [&[0.0, 0.14, 0.55][..], &[0.0], &[0.0]][n];
        let salto = [1, 2, 6][n];
        let mut pontos = vec![{
            let (c, r) = em(0.0);
            (
                c - Vec3::Y * 0.4,
                raio(0.0, r),
                -0.4 / ANEL / ANEIS_NA_IMAGEM,
            )
        }];
        for k in (0..aneis as usize).step_by(salto) {
            for f in fases {
                let y = (k as f32 + f) / aneis * alto;
                let (c, r) = em(y);
                let degrau = match *f {
                    0.0 if n == 0 => -0.035,
                    f if f < 0.3 => 0.03,
                    _ => 0.0,
                };
                let torto = 1.0 + 0.05 * (hash01(semente as u32, k as u32) - 0.5);
                let v = (k as f32 + f) / ANEIS_NA_IMAGEM;
                pontos.push((c, raio(y, r) * (1.0 + degrau) * torto, v));
            }
        }
        let (c, r) = em(alto);
        pontos.push((c, r, aneis / ANEIS_NA_IMAGEM));
        w.tubo(&pontos, [20, 10, 6][n], 2.0, casca);
        // bainha: fibra velha em volta do topo, de onde saem as folhas
        let fibra = Pele {
            pose: FIBRA,
            camada: CAMADA_FIBRA,
            tom: 1.0,
        };
        let r = ultimo.rb;
        let bainha: Vec<_> = [
            (-0.62, 1.02),
            (-0.5, 1.22),
            (-0.3, 1.5),
            (-0.1, 1.35),
            (0.08, 0.85),
            (0.24, 0.12),
        ]
        .into_iter()
        .map(|(y, k)| (topo + eixo_do_topo * y, r * k, y * 1.6))
        .collect();
        w.tubo(&bainha, [16, 9, 5][n], 2.0, fibra);
        for &(c, r, tom) in &cocos {
            let pele = Pele {
                pose: COCO,
                camada: CAMADA_FIBRA,
                tom,
            };
            w.coco(c, r, [(12, 8), (7, 5), (4, 3)][n], pele);
        }
        w.m.pronta(VisualMeshKind::Tronco)
    });
    let no_topo = Topo {
        balanca: quanto_balanca(alto, alto),
        centro: topo - Vec3::Y * 0.5,
    };
    let copa: Vec<_> = if folhas.is_empty() {
        Vec::new()
    } else {
        (0..CORTES.len())
            .map(|n| copa(&folhas, &no_topo, n))
            .collect()
    };
    let mut limites = Aabb::EMPTY;
    for b in std::iter::once(&madeira[0])
        .chain(copa.first())
        .filter_map(|m: &Arc<VisualMesh>| m.limites())
    {
        limites.grow(b.min);
        limites.grow(b.max);
    }

    let da_cena = |m: &Option<String>, padrao: Vec3| m.as_deref().map_or(padrao, &cor);
    let verde = da_cena(&p.material_folha, Vec3::new(0.06, 0.108, 0.023));
    let poses = [
        da_cena(&p.material_casca, Vec3::new(0.34, 0.295, 0.235)),
        Vec3::new(0.15, 0.092, 0.045),
        Vec3::new(0.2, 0.225, 0.045),
        verde,
        Vec3::new(0.25, 0.155, 0.07),
    ]
    .map(|c| Pose {
        cor: [c.x, c.y, c.z, 1.0],
        ..Pose::default()
    });
    let forma = Arvore {
        vara: madeira[2].clone(),
        madeira,
        copa,
        segmentos: Vec::new(),
        folhas: Vec::new(),
        materiais: [String::new(), String::new()],
        repouso: Vec::new(),
        passo: 0.0,
        limites,
        miudo: false,
        rareia: super::Rareia::ARVORE,
    };
    Some((forma, poses.to_vec()))
}

#[cfg(test)]
mod testes {
    use super::*;
    use generators::TreeSpecies;

    fn coqueiro(seed: u64) -> Arvore {
        let p = TreeParams {
            especie: TreeSpecies::Coqueiro,
            idade_anos: 11.0,
            seed,
            ..TreeParams::default()
        };
        montar(&p, |_| Vec3::ONE).expect("coqueiro").0
    }

    /// Todos os níveis têm a mesma silhueta, com cada vez menos vértices, e as folhas pendem.
    #[test]
    fn niveis_do_coqueiro_tem_a_mesma_silhueta() {
        for seed in 1..4 {
            let a = coqueiro(seed);
            let caixa = |m: &VisualMesh| m.limites().expect("malha");
            let cheia = caixa(&a.copa[0]);
            let mut antes = usize::MAX;
            for m in &a.copa {
                assert!(m.vertices().len() < antes);
                antes = m.vertices().len();
                let b = caixa(m);
                let d = (b.min - cheia.min).abs().max((b.max - cheia.max).abs());
                assert!(d.max_element() < 0.35, "{d}");
                assert!(m.vertices().iter().all(|v| {
                    let n = Vec3::from_array(v.normal);
                    Vec3::from_array(v.position).is_finite() && (n.length() - 1.0).abs() < 1e-3
                }));
            }
            println!(
                "semente {seed}, {} m: {} a {antes} vértices na copa, {} no estipe",
                a.limites.size(),
                a.copa[0].vertices().len(),
                a.madeira[0].vertices().len()
            );
            assert!(a.copa[0].vertices().len() < 40_000);
            let topo = TreeSpecies::Coqueiro.height_at_age(11.0);
            assert!(cheia.min.y < topo - 1.2, "nenhuma folha pende");
            assert!(cheia.max.y > topo + 1.0, "nenhuma folha sobe");
            assert!(a.limites().min.y > -1.0);
        }
    }

    /// Duas sementes dão coqueiros diferentes, e a mesma, o mesmo.
    #[test]
    fn a_semente_decide_o_coqueiro() {
        let v = |s| coqueiro(s).copa[2].vertices()[100].position;
        assert_eq!(v(1), v(1));
        assert_ne!(v(1), v(2));
    }
}
