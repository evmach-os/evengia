//! Lados de uma malha: quais partes são cascas abertas (o avesso aparece) e quais peças vieram com a
//! orientação trocada.

use glam::{DVec3, Vec3};
use sim_core::Aabb;
use std::collections::{BTreeMap, HashMap};
use visual::Parte;

/// Pontos mais perto que esta fração do tamanho da malha são o mesmo.
const SOLDA: f32 = 1e-5;

/// O que foi corrigido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Conserto {
    /// Peças do avesso, viradas.
    pub viradas: usize,
    /// Peças com as normais contra as faces, acertadas.
    pub normais: usize,
}

/// Peça: triângulos ligados por vértices no mesmo ponto.
struct Peca {
    volume: f64,
    contrarios: usize,
    triangulos: usize,
    caixa: Aabb,
    aberta: bool,
}

/// Número de cada posição, soldando as que caem no mesmo ponto.
fn soldar(partes: &[Parte]) -> (Vec<Vec<u32>>, usize) {
    let mut b = Aabb::EMPTY;
    partes
        .iter()
        .flat_map(|p| &p.posicoes)
        .for_each(|v| b.grow(*v));
    let passo = ((b.max - b.min).max_element() * SOLDA).max(1e-7);
    // o mapa só é consultado; a numeração vem da ordem dos vértices
    let mut mapa: HashMap<[i64; 3], u32> = HashMap::new();
    let mut n = 0u32;
    let rotulos = partes
        .iter()
        .map(|p| {
            p.posicoes
                .iter()
                .map(|v| {
                    let q = v.to_array().map(|x| f64::from(x) / f64::from(passo));
                    let c = q.map(|x| x.floor() as i64);
                    // o mesmo ponto pode cair dos dois lados de uma divisão da grade: procura nas
                    // células vizinhas para onde ele está mais perto
                    let lado = [0, 1, 2].map(|k| if q[k] - q[k].floor() < 0.5 { -1 } else { 1 });
                    let achado = (0..8).find_map(|k| {
                        let d = [0, 1, 2].map(|e| c[e] + if k >> e & 1 == 1 { lado[e] } else { 0 });
                        mapa.get(&d).copied()
                    });
                    achado.unwrap_or_else(|| {
                        mapa.insert(c, n);
                        n += 1;
                        n - 1
                    })
                })
                .collect()
        })
        .collect();
    (rotulos, n as usize)
}

fn raiz(pai: &mut [u32], mut i: u32) -> u32 {
    while pai[i as usize] != i {
        pai[i as usize] = pai[pai[i as usize] as usize];
        i = pai[i as usize];
    }
    i
}

fn face(p: &Parte, t: &[u32]) -> Vec3 {
    let [a, b, c] = [t[0], t[1], t[2]].map(|i| p.posicoes[i as usize]);
    (b - a).cross(c - a)
}

/// Marca [`Parte::aberta`] e acerta a orientação: peça fechada do avesso é virada, normal contra a face
/// é trocada (na peça fechada) ou a face segue a normal (na aberta).
pub(super) fn conferir(partes: &mut [Parte]) -> Conserto {
    let (rotulos, n) = soldar(partes);
    let mut pai: Vec<u32> = (0..n as u32).collect();
    for (p, r) in partes.iter().zip(&rotulos) {
        for t in p.indices.as_chunks::<3>().0 {
            let a = raiz(&mut pai, r[t[0] as usize]);
            for v in &t[1..] {
                let b = raiz(&mut pai, r[*v as usize]);
                pai[b as usize] = a;
            }
        }
    }
    let mut pecas: BTreeMap<u32, Peca> = BTreeMap::new();
    let mut arestas: BTreeMap<(u32, u32), i32> = BTreeMap::new();
    for (p, r) in partes.iter().zip(&rotulos) {
        for t in p.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| r[i as usize]);
            if a == b || b == c || a == c {
                continue;
            }
            let x = pecas.entry(raiz(&mut pai, a)).or_insert(Peca {
                volume: 0.0,
                contrarios: 0,
                triangulos: 0,
                caixa: Aabb::EMPTY,
                aberta: false,
            });
            let [pa, pb, pc] = t.map(|i| p.posicoes[i as usize]);
            let d = |v: Vec3| -> DVec3 { v.as_dvec3() };
            x.volume += d(pa).dot(d(pb).cross(d(pc))) / 6.0;
            x.triangulos += 1;
            let normal: Vec3 = t
                .iter()
                .filter_map(|i| p.normais.get(*i as usize))
                .copied()
                .sum();
            x.contrarios += usize::from(normal.dot(face(p, t)) < 0.0);
            [pa, pb, pc].into_iter().for_each(|v| x.caixa.grow(v));
            for (i, j) in [(a, b), (b, c), (c, a)] {
                // cada aresta precisa de uma volta igual no sentido oposto
                let (k, s) = if i < j { ((i, j), 1) } else { ((j, i), -1) };
                *arestas.entry(k).or_insert(0) += s;
            }
        }
    }
    for ((a, _), soma) in &arestas {
        if *soma != 0
            && let Some(x) = pecas.get_mut(&raiz(&mut pai, *a))
        {
            x.aberta = true;
        }
    }
    // o que fazer com cada peça: (virar as faces, virar as normais)
    let mut feito = Conserto::default();
    let mut acao: BTreeMap<u32, (bool, bool)> = BTreeMap::new();
    for (k, x) in &pecas {
        let contra = x.contrarios * 2 > x.triangulos;
        let (faces, normais) = if x.aberta {
            (contra, false)
        } else if x.volume < 0.0 {
            // o forro de um objeto oco é virado para dentro de propósito
            let forro = pecas.iter().any(|(j, y)| {
                j != k
                    && !y.aberta
                    && y.volume > 0.0
                    && y.caixa.min.cmple(x.caixa.min).all()
                    && y.caixa.max.cmpge(x.caixa.max).all()
            });
            if contra {
                (true, false)
            } else {
                (!forro, !forro)
            }
        } else {
            (false, contra)
        };
        if faces || normais {
            if !x.aberta && x.volume < 0.0 {
                feito.viradas += 1;
            } else {
                feito.normais += 1;
            }
            acao.insert(*k, (faces, normais));
        }
    }
    for (p, r) in partes.iter_mut().zip(&rotulos) {
        let mut trocar = vec![false; p.posicoes.len()];
        p.aberta = false;
        for t in p.indices.as_chunks_mut::<3>().0 {
            let k = raiz(&mut pai, r[t[0] as usize]);
            p.aberta |= pecas.get(&k).is_some_and(|x| x.aberta);
            let Some((faces, normais)) = acao.get(&k) else {
                continue;
            };
            if *normais {
                t.iter().for_each(|i| trocar[*i as usize] = true);
            }
            if *faces {
                t.swap(1, 2);
            }
        }
        for (i, _) in trocar.iter().enumerate().filter(|(_, t)| **t) {
            if let Some(n) = p.normais.get_mut(i) {
                *n = -*n;
            }
            if let Some(t) = p.tangentes.get_mut(i) {
                t.w = -t.w;
            }
        }
        for f in &mut p.formas {
            for (v, n) in f.vertices.iter().zip(&mut f.normais) {
                if trocar[*v as usize] {
                    *n = -*n;
                }
            }
        }
    }
    feito
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parte(posicoes: Vec<Vec3>, indices: Vec<u32>) -> Parte {
        let mut normais = vec![Vec3::ZERO; posicoes.len()];
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| posicoes[i as usize]);
            t.iter()
                .for_each(|i| normais[*i as usize] += (b - a).cross(c - a));
        }
        normais.iter_mut().for_each(|n| *n = n.normalize());
        Parte {
            posicoes,
            normais,
            indices,
            ..Parte::default()
        }
    }

    /// Tubo ao longo de Y com `n` lados; `tampas` fecha as pontas.
    fn tubo(n: u32, tampas: bool) -> Parte {
        let mut v = Vec::new();
        for y in [0.0, 1.0] {
            for k in 0..n {
                let a = k as f32 / n as f32 * std::f32::consts::TAU;
                v.push(Vec3::new(a.cos(), y, a.sin()));
            }
        }
        let mut t = Vec::new();
        for k in 0..n {
            let (a, b) = (k, (k + 1) % n);
            t.extend([a, a + n, b, b, a + n, b + n]);
            if tampas && k > 0 && k + 1 < n {
                t.extend([0, k, k + 1, n, n + k + 1, n + k]);
            }
        }
        parte(v, t)
    }

    #[test]
    fn tubo_aberto_e_fechado() {
        let mut a = [tubo(12, false)];
        assert_eq!(conferir(&mut a), Conserto::default());
        assert!(a[0].aberta);
        let mut f = [tubo(12, true)];
        assert_eq!(conferir(&mut f), Conserto::default());
        assert!(!f[0].aberta);
        // sem solda (um vértice por canto), continua fechado
        let p = &f[0];
        let solta = parte(
            p.indices.iter().map(|i| p.posicoes[*i as usize]).collect(),
            (0..p.indices.len() as u32).collect(),
        );
        let mut s = [solta];
        conferir(&mut s);
        assert!(!s[0].aberta);
    }

    #[test]
    fn peca_do_avesso_e_normal_contraria_sao_acertadas() {
        let certo = tubo(12, true);
        let mut avesso = certo.clone();
        avesso
            .indices
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .for_each(|t| t.swap(1, 2));
        let mut faces_e_normais = avesso.clone();
        faces_e_normais.normais.iter_mut().for_each(|n| *n = -*n);
        let mut so_normais = certo.clone();
        so_normais.normais.iter_mut().for_each(|n| *n = -*n);
        for (x, espera) in [
            (
                avesso,
                Conserto {
                    viradas: 1,
                    normais: 0,
                },
            ),
            (
                faces_e_normais,
                Conserto {
                    viradas: 1,
                    normais: 0,
                },
            ),
            (
                so_normais,
                Conserto {
                    viradas: 0,
                    normais: 1,
                },
            ),
        ] {
            let mut x = [x];
            assert_eq!(conferir(&mut x), espera);
            assert_eq!(x[0].indices, certo.indices);
            assert_eq!(x[0].normais, certo.normais);
        }
    }

    #[test]
    fn forro_de_objeto_oco_fica_como_veio() {
        let fora = tubo(12, true);
        let mut forro = tubo(12, true);
        for p in &mut forro.posicoes {
            *p = Vec3::new(p.x * 0.8, 0.1 + p.y * 0.8, p.z * 0.8);
        }
        forro
            .indices
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .for_each(|t| t.swap(1, 2));
        forro.normais.iter_mut().for_each(|n| *n = -*n);
        let antes = forro.clone();
        let mut v = [fora, forro];
        assert_eq!(conferir(&mut v), Conserto::default());
        assert_eq!(v[1], antes);
    }
}
