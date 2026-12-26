//! Campo de distância de uma malha: o colisor fiel que o `Sim` usa para canecas, tanques e funis, que
//! não cabem em poucas caixas.
//!
//! A grade guarda a distância com sinal (negativa dentro do material) em cada nó. Malha fechada tem
//! interior; malha aberta vira uma casca de uma célula. Parede fechada mais fina que a grade enxerga
//! também é engrossada para uma célula, para não vazar. Tudo é determinístico: mesma malha, mesmos bits.

use glam::{IVec3, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Células no maior lado.
const RESOLUCAO: f32 = 48.0;
/// Células de folga em volta da malha: fora da grade, a distância é sempre positiva.
const FOLGA: i32 = 2;
/// Nós em volta de um triângulo com distância calculada direto; os outros recebem por varredura.
const FAIXA: i32 = 2;

/// Campo de distância (ver o módulo).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Campo {
    /// Nó mínimo, no espaço do corpo.
    pub origem: Vec3,
    /// Distância entre nós, m.
    pub celula: f32,
    /// Nós em X, Y e Z.
    pub nos: [u32; 3],
    /// Distâncias, X mais rápido, depois Y, depois Z.
    pub distancias: Vec<f32>,
}

/// Ponto do triângulo mais perto de `p`.
fn no_triangulo(p: Vec3, [a, b, c]: [Vec3; 3]) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let s = 1.0 / (va + vb + vc);
    a + ab * (vb * s) + ac * (vc * s)
}

/// Junta vértices no mesmo lugar (as malhas repetem vértices nas quinas) e tira triângulos sem área.
fn soldar(pontos: &[Vec3], triangulos: &[[u32; 3]], tol: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut mapa: BTreeMap<[i64; 3], u32> = BTreeMap::new();
    let mut novos: Vec<Vec3> = Vec::new();
    let mut de = Vec::with_capacity(pontos.len());
    for p in pontos {
        let q = *p / tol;
        let k = [q.x.round() as i64, q.y.round() as i64, q.z.round() as i64];
        de.push(*mapa.entry(k).or_insert_with(|| {
            novos.push(*p);
            novos.len() as u32 - 1
        }));
    }
    let t = triangulos
        .iter()
        .filter(|t| t.iter().all(|i| (*i as usize) < pontos.len()))
        .map(|t| t.map(|i| de[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    (novos, t)
}

/// Toda aresta é percorrida o mesmo número de vezes nos dois sentidos.
fn fechada(t: &[[u32; 3]]) -> bool {
    let mut arestas: BTreeMap<(u32, u32), i32> = BTreeMap::new();
    for t in t {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *arestas.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    !t.is_empty() && arestas.values().all(|n| *n == 0)
}

struct Grade {
    origem: Vec3,
    celula: f32,
    nos: IVec3,
}

impl Grade {
    fn indice(&self, c: IVec3) -> usize {
        (c.x + self.nos.x * (c.y + self.nos.y * c.z)) as usize
    }
    fn ponto(&self, c: IVec3) -> Vec3 {
        self.origem + c.as_vec3() * self.celula
    }
    fn total(&self) -> usize {
        (self.nos.x * self.nos.y * self.nos.z) as usize
    }
}

/// Distância sem sinal de cada nó ao triângulo mais perto, e qual é ele.
fn distancias(g: &Grade, tri: &[[Vec3; 3]]) -> (Vec<f32>, Vec<u32>) {
    let mut d2 = vec![f32::INFINITY; g.total()];
    let mut dono = vec![u32::MAX; g.total()];
    for (k, t) in tri.iter().enumerate() {
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        let a = ((lo - g.origem) / g.celula).floor().as_ivec3() - FAIXA;
        let b = ((hi - g.origem) / g.celula).ceil().as_ivec3() + FAIXA;
        let (a, b) = (a.max(IVec3::ZERO), b.min(g.nos - 1));
        for z in a.z..=b.z {
            for y in a.y..=b.y {
                for x in a.x..=b.x {
                    let c = IVec3::new(x, y, z);
                    let p = g.ponto(c);
                    let d = (p - no_triangulo(p, *t)).length_squared();
                    let i = g.indice(c);
                    if d < d2[i] {
                        d2[i] = d;
                        dono[i] = k as u32;
                    }
                }
            }
        }
    }
    // o resto da grade: o triângulo do vizinho é o candidato, em varreduras nos oito sentidos
    for _ in 0..2 {
        for s in 0..8 {
            let sinal = |k: u32| if s >> k & 1 == 0 { 1 } else { -1 };
            let passo = IVec3::new(sinal(0), sinal(1), sinal(2));
            for iz in 0..g.nos.z {
                for iy in 0..g.nos.y {
                    for ix in 0..g.nos.x {
                        let vira = |i: i32, n: i32, s: i32| if s > 0 { i } else { n - 1 - i };
                        let c = IVec3::new(
                            vira(ix, g.nos.x, passo.x),
                            vira(iy, g.nos.y, passo.y),
                            vira(iz, g.nos.z, passo.z),
                        );
                        let i = g.indice(c);
                        let p = g.ponto(c);
                        for v in [
                            IVec3::new(passo.x, 0, 0),
                            IVec3::new(0, passo.y, 0),
                            IVec3::new(0, 0, passo.z),
                        ] {
                            let n = c - v;
                            if n.cmplt(IVec3::ZERO).any() || n.cmpge(g.nos).any() {
                                continue;
                            }
                            let k = dono[g.indice(n)];
                            if k == u32::MAX || k == dono[i] {
                                continue;
                            }
                            let d = (p - no_triangulo(p, tri[k as usize])).length_squared();
                            if d < d2[i] {
                                d2[i] = d;
                                dono[i] = k;
                            }
                        }
                    }
                }
            }
        }
    }
    (d2.into_iter().map(f32::sqrt).collect(), dono)
}

/// Nós dentro da malha fechada: voltas do contorno em torno do nó, contadas em raios nos três eixos; vale
/// a maioria, porque um raio pode raspar numa aresta.
fn dentro(g: &Grade, tri: &[[Vec3; 3]]) -> Vec<bool> {
    let mut votos = vec![0u8; g.total()];
    for eixo in 0..3 {
        let (u, v) = ((eixo + 1) % 3, (eixo + 2) % 3);
        let (nu, nv, ne) = (g.nos[u], g.nos[v], g.nos[eixo]);
        let mut cortes: Vec<Vec<(f32, i32)>> = vec![Vec::new(); (nu * nv) as usize];
        // desvio irracional: o raio não passa exatamente por vértices alinhados à grade
        let (du, dv) = (g.celula * 1.234e-3, g.celula * 2.718e-3);
        for t in tri {
            let q = t.map(|p| ((p[u] - g.origem[u] - du), (p[v] - g.origem[v] - dv)));
            let area =
                (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[1].1 - q[0].1) * (q[2].0 - q[0].0);
            if area == 0.0 {
                continue;
            }
            let faixa = |k: usize, n: i32| {
                let c = |p: (f32, f32)| if k == 0 { p.0 } else { p.1 } / g.celula;
                let lo = c(q[0]).min(c(q[1])).min(c(q[2])).ceil() as i32;
                let hi = c(q[0]).max(c(q[1])).max(c(q[2])).floor() as i32;
                (lo.max(0), hi.min(n - 1))
            };
            let ((u0, u1), (v0, v1)) = (faixa(0, nu), faixa(1, nv));
            for iv in v0..=v1 {
                for iu in u0..=u1 {
                    let p = (iu as f32 * g.celula, iv as f32 * g.celula);
                    let w = |a: (f32, f32), b: (f32, f32)| {
                        ((b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)) / area
                    };
                    let (w0, w1, w2) = (w(q[1], q[2]), w(q[2], q[0]), w(q[0], q[1]));
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let e = t[0][eixo] * w0 + t[1][eixo] * w1 + t[2][eixo] * w2;
                    cortes[(iu + nu * iv) as usize].push((e, if area > 0.0 { 1 } else { -1 }));
                }
            }
        }
        for iv in 0..nv {
            for iu in 0..nu {
                let c = &mut cortes[(iu + nu * iv) as usize];
                c.sort_by(|a, b| a.0.total_cmp(&b.0));
                let (mut k, mut voltas) = (0, 0);
                for ie in 0..ne {
                    let e = g.origem[eixo] + ie as f32 * g.celula;
                    while k < c.len() && c[k].0 < e {
                        voltas += c[k].1;
                        k += 1;
                    }
                    if voltas != 0 {
                        let mut n = IVec3::ZERO;
                        n[eixo] = ie;
                        n[u] = iu;
                        n[v] = iv;
                        votos[g.indice(n)] += 1;
                    }
                }
            }
        }
    }
    votos.into_iter().map(|v| v >= 2).collect()
}

impl Campo {
    /// Campo de uma malha no espaço do corpo (já na escala). `None` = malha sem superfície.
    pub fn da_malha(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> Option<Self> {
        let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for i in triangulos.iter().flatten() {
            let p = *pontos.get(*i as usize)?;
            if !p.is_finite() {
                return None;
            }
            min = min.min(p);
            max = max.max(p);
        }
        let lado = (max - min).max_element();
        if !(lado.is_finite() && lado > 1e-5) {
            return None;
        }
        let (p, mut t) = soldar(pontos, triangulos, lado * 1e-5);
        if t.is_empty() {
            return None;
        }
        let fechada = fechada(&t);
        let canto = |t: &[u32; 3]| t.map(|i| p[i as usize]);
        let volume: f32 = t
            .iter()
            .map(canto)
            .map(|[a, b, c]| (a - min).dot((b - min).cross(c - min)) / 6.0)
            .sum();
        if fechada && volume < 0.0 {
            // malha do avesso
            t.iter_mut().for_each(|t| t.swap(1, 2));
        }
        let tri: Vec<[Vec3; 3]> = t.iter().map(canto).collect();

        let celula = lado / RESOLUCAO;
        let g = Grade {
            origem: min - Vec3::splat(celula * FOLGA as f32),
            celula,
            nos: ((max - min) / celula).ceil().as_ivec3() + 2 * FOLGA + 1,
        };
        let (d, dono) = distancias(&g, &tri);
        let casca = 0.5 * celula;
        let mut c = Self {
            origem: g.origem,
            celula,
            nos: g.nos.as_uvec3().to_array(),
            distancias: d.clone(),
        };
        if fechada {
            for (x, dentro) in c.distancias.iter_mut().zip(dentro(&g, &tri)) {
                if dentro {
                    *x = -*x;
                }
            }
            // parede que a grade não enxerga: um pouco para dentro da face ainda não é material
            let fina: Vec<bool> = tri
                .iter()
                .map(|t| {
                    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                    let q = (t[0] + t[1] + t[2]) / 3.0 - n * (celula * 0.5);
                    c.distancia(q).0 > -0.2 * celula
                })
                .collect();
            for (i, x) in c.distancias.iter_mut().enumerate() {
                if dono
                    .get(i)
                    .is_some_and(|k| fina.get(*k as usize) == Some(&true))
                {
                    *x = x.min(d[i] - casca);
                }
            }
        } else {
            c.distancias.iter_mut().for_each(|x| *x -= casca);
        }
        Some(c)
    }

    /// Campo de um contorno no plano XY (cena 2D), dado por triângulos que o cobrem. Vale para qualquer
    /// Z a menos de uma célula do plano.
    pub fn do_plano(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> Option<Self> {
        let tri: Vec<[glam::Vec2; 3]> = triangulos
            .iter()
            .filter(|t| t.iter().all(|i| (*i as usize) < pontos.len()))
            .map(|t| t.map(|i| pontos[i as usize].truncate()))
            .map(|[a, b, c]| {
                if (b - a).perp_dot(c - a) < 0.0 {
                    [a, c, b]
                } else {
                    [a, b, c]
                }
            })
            .filter(|[a, b, c]| (*b - *a).perp_dot(*c - *a) > 1e-9)
            .collect();
        let (mut min, mut max) = (glam::Vec2::INFINITY, glam::Vec2::NEG_INFINITY);
        for p in tri.iter().flatten() {
            min = min.min(*p);
            max = max.max(*p);
        }
        let lado = (max - min).max_element();
        if !(lado.is_finite() && lado > 1e-5) {
            return None;
        }
        let celula = lado / (RESOLUCAO * 2.0);
        let n = ((max - min) / celula).ceil().as_ivec2() + 2 * FOLGA + 1;
        let origem = min - glam::Vec2::splat(celula * FOLGA as f32);
        // dentro de qualquer triângulo é material; a distância vem da borda das células cheias, exata
        // até meia célula, corrigida pela distância ao próprio triângulo do lado de fora
        let mut fora = vec![f32::INFINITY; (n.x * n.y) as usize];
        for t in &tri {
            for y in 0..n.y {
                for x in 0..n.x {
                    let p = origem + glam::Vec2::new(x as f32, y as f32) * celula;
                    let q = no_triangulo(p.extend(0.0), t.map(|v| v.extend(0.0)));
                    let i = (x + n.x * y) as usize;
                    // dentro do triângulo o ponto mais perto é o próprio, a menos do arredondamento
                    let d = (p.extend(0.0) - q).length();
                    fora[i] = fora[i].min(if d < celula * 1e-3 { 0.0 } else { d });
                }
            }
        }
        let vazios: Vec<glam::IVec2> = (0..n.y)
            .flat_map(|y| (0..n.x).map(move |x| glam::IVec2::new(x, y)))
            .filter(|c| fora[(c.x + n.x * c.y) as usize] > 0.0)
            .collect();
        // só os vazios encostados em material servem de borda
        let cheio = |c: glam::IVec2| {
            c.cmpge(glam::IVec2::ZERO).all()
                && c.cmplt(n).all()
                && fora[(c.x + n.x * c.y) as usize] <= 0.0
        };
        let borda: Vec<glam::IVec2> = vazios
            .into_iter()
            .filter(|c| {
                [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(x, y)| cheio(*c + glam::IVec2::new(*x, *y)))
            })
            .collect();
        let mut plano = fora.clone();
        for y in 0..n.y {
            for x in 0..n.x {
                let c = glam::IVec2::new(x, y);
                if !cheio(c) {
                    continue;
                }
                // do nó cheio ao vazio, menos o que o vazio ainda dista do material
                let d = borda
                    .iter()
                    .map(|b| {
                        (*b - c).as_vec2().length() * celula - fora[(b.x + n.x * b.y) as usize]
                    })
                    .fold(f32::INFINITY, f32::min);
                plano[(x + n.x * y) as usize] = -d.max(0.0);
            }
        }
        // as camadas de fora são a margem que o `Sim` exige; as de dentro repetem o plano
        let margem: Vec<f32> = plano.iter().map(|d| d.max(celula)).collect();
        let camadas = [&margem, &plano, &plano, &plano, &margem];
        Some(Self {
            origem: origem.extend(-2.0 * celula),
            celula,
            nos: [n.x as u32, n.y as u32, camadas.len() as u32],
            distancias: camadas.into_iter().flatten().copied().collect(),
        })
    }

    /// Distância com sinal e normal num ponto do espaço do corpo: a referência da consulta.
    pub fn distancia(&self, p: Vec3) -> (f32, Vec3) {
        let n = glam::UVec3::from_array(self.nos).as_ivec3();
        let q = (p - self.origem) / self.celula;
        let max = (n - 1).as_vec3();
        let preso = q.clamp(Vec3::ZERO, max);
        let c = preso.floor().as_ivec3().min(n - 2).max(IVec3::ZERO);
        let f = preso - c.as_vec3();
        let v = |x: i32, y: i32, z: i32| {
            let k = c + IVec3::new(x, y, z);
            self.distancias[(k.x + n.x * (k.y + n.y * k.z)) as usize]
        };
        let mis = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let (a00, a10) = (
            mis(v(0, 0, 0), v(1, 0, 0), f.x),
            mis(v(0, 1, 0), v(1, 1, 0), f.x),
        );
        let (a01, a11) = (
            mis(v(0, 0, 1), v(1, 0, 1), f.x),
            mis(v(0, 1, 1), v(1, 1, 1), f.x),
        );
        let (b0, b1) = (mis(a00, a10, f.y), mis(a01, a11, f.y));
        let d = mis(b0, b1, f.z);
        let dx = |y: i32, z: i32| v(1, y, z) - v(0, y, z);
        let g = Vec3::new(
            mis(
                mis(dx(0, 0), dx(1, 0), f.y),
                mis(dx(0, 1), dx(1, 1), f.y),
                f.z,
            ),
            mis(a10 - a00, a11 - a01, f.z),
            b1 - b0,
        );
        let fora = (q - preso) * self.celula;
        let l = fora.length();
        if l > 1e-9 {
            return (l + d, fora / l);
        }
        (d, g.normalize_or(Vec3::Y))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Caixa como malha, com o lado de fora para fora (ou para dentro, se `avesso`).
    fn caixa(min: Vec3, max: Vec3, avesso: bool, p: &mut Vec<Vec3>, t: &mut Vec<[u32; 3]>) {
        let b = p.len() as u32;
        for k in 0..8 {
            let e = |i: usize| if k >> i & 1 == 1 { max[i] } else { min[i] };
            p.push(Vec3::new(e(0), e(1), e(2)));
        }
        for f in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            for x in [[f[0], f[1], f[2]], [f[0], f[2], f[3]]] {
                let x = x.map(|i| i + b);
                t.push(if avesso { [x[0], x[2], x[1]] } else { x });
            }
        }
    }

    #[test]
    fn caixa_cheia_tem_a_distancia_exata() {
        let (mut p, mut t) = (Vec::new(), Vec::new());
        caixa(Vec3::splat(-0.5), Vec3::splat(0.5), false, &mut p, &mut t);
        let c = Campo::da_malha(&p, &t).expect("campo");
        for (q, d, n) in [
            (Vec3::new(0.0, 0.7, 0.0), 0.2, Vec3::Y),
            (Vec3::new(0.0, -0.4, 0.0), -0.1, Vec3::NEG_Y),
            (Vec3::new(3.0, 0.0, 0.0), 2.5, Vec3::X),
        ] {
            let (x, m) = c.distancia(q);
            assert!((x - d).abs() < 0.01, "{q}: {x}");
            assert!(m.dot(n) > 0.99, "{q}: {m}");
        }
        assert_eq!(c, Campo::da_malha(&p, &t).expect("campo"));
    }

    /// Copo quadrado aberto em cima: paredes e fundo com `e` de espessura.
    fn copo(e: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        // corte em U revirado em Y daria malha redonda; quadrado basta e é exato
        let (r, h) = (0.5, 1.0);
        let s = r - e;
        let anel = |x: f32, y: f32| {
            [
                Vec3::new(-x, y, -x),
                Vec3::new(x, y, -x),
                Vec3::new(x, y, x),
                Vec3::new(-x, y, x),
            ]
        };
        let p: Vec<Vec3> = [anel(r, 0.0), anel(r, h), anel(s, h), anel(s, e)].concat();
        let mut t = Vec::new();
        for k in 0..3u32 {
            for i in 0..4u32 {
                let j = (i + 1) % 4;
                let (a, b, c, d) = (k * 4 + i, k * 4 + j, k * 4 + 4 + i, k * 4 + 4 + j);
                t.push([a, c, b]);
                t.push([b, c, d]);
            }
        }
        t.extend([[0, 1, 2], [0, 2, 3], [12, 14, 13], [12, 15, 14]]);
        (p, t)
    }

    #[test]
    fn copo_e_oco_em_cima_e_nao_vaza() {
        // parede grossa e parede mais fina que a célula da grade
        for e in [0.1, 0.005] {
            let (p, t) = copo(e);
            let c = Campo::da_malha(&p, &t).expect("campo");
            let (d, _) = c.distancia(Vec3::new(0.0, 0.5, 0.0));
            assert!(d > 0.3, "o vão está fechado: {d}");
            assert!(c.distancia(Vec3::new(0.0, 1.05, 0.0)).0 > 0.0);
            // toda reta de dentro para fora cruza material
            for (o, dir) in [
                (Vec3::new(0.0, 0.5, 0.0), Vec3::X),
                (Vec3::new(0.0, 0.5, 0.013), Vec3::NEG_X),
                (Vec3::new(0.21, 0.3, 0.0), Vec3::Z),
                (Vec3::new(0.1, 0.5, 0.1), Vec3::NEG_Y),
            ] {
                let menor = (0..400)
                    .map(|k| c.distancia(o + dir * (k as f32 * 0.0025)).0)
                    .fold(f32::INFINITY, f32::min);
                assert!(menor < 0.0, "vaza por {dir} com parede de {e}: {menor}");
            }
        }
    }

    #[test]
    fn malha_aberta_vira_casca() {
        let p = [
            Vec3::new(-1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, -1.0),
            Vec3::new(1.0, 0.0, 1.0),
            Vec3::new(-1.0, 0.0, 1.0),
        ];
        let c = Campo::da_malha(&p, &[[0, 2, 1], [0, 3, 2]]).expect("campo");
        assert!(c.distancia(Vec3::ZERO).0 < 0.0);
        assert!(c.distancia(Vec3::Y * 0.1).0 > 0.0);
        assert!(c.distancia(Vec3::NEG_Y * 0.1).1.y < -0.99);
        assert!(Campo::da_malha(&p, &[]).is_none());
    }

    #[test]
    fn plano_guarda_o_vao_de_um_u() {
        let (mut p, mut t) = (Vec::new(), Vec::new());
        for (a, b) in [
            (Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.1, 1.0)),
            (Vec3::new(-0.5, 0.1, 0.0), Vec3::new(-0.4, 1.0, 1.0)),
            (Vec3::new(0.4, 0.1, 0.0), Vec3::new(0.5, 1.0, 1.0)),
        ] {
            caixa(a, b, false, &mut p, &mut t);
        }
        let c = Campo::do_plano(&p, &t).expect("campo");
        assert!((c.distancia(Vec3::new(0.0, 0.6, 0.0)).0 - 0.4).abs() < 0.02);
        assert!(c.distancia(Vec3::new(-0.45, 0.6, 0.0)).0 < -0.03);
        assert!(c.distancia(Vec3::new(0.0, 0.05, 0.0)).0 < -0.03);
    }
}
