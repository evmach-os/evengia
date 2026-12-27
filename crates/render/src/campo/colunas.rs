//! Água com uma só superfície de cima: uma altura por coluna, em qualquer fundura. O campo 3D fica para as colunas
//! em que isso não vale: lama, gota solta, queda, vão embaixo da água, frente alta e parede fina.
//!
//! A malha das colunas sai pronta daqui, e com ela um [`Mapa`]: o que a placa precisa para refazer só as alturas a
//! cada poucos quadros. Os vértices do campo 3D perto da emenda se amarram às colunas ([`Colunas::amarrar`]).

use super::*;
use crate::agua::VerticeAgua;
use std::sync::Arc;

/// Colunas de lado de um ladrilho (o mesmo lado dos blocos da água).
const T: i32 = 24;
const TU: usize = T as usize;
/// Lado com uma coluna em volta.
const W: usize = TU + 2;

/// Gota como a coluna a vê.
#[derive(Clone, Copy)]
pub(crate) struct GotaDeColuna {
    pub p: Vec3,
    pub r: f32,
    pub rala: bool,
    pub tinta: [f32; 4],
    pub densidade: f32,
    pub espuma: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tipo {
    Nada,
    Barata,
    Campo,
}

/// Piso já procurado numa coluna.
#[derive(Clone, Copy)]
struct Piso {
    de: f32,
    ate: f32,
    chao: f32,
    n: Vec3,
}

const SEM_PISO: Piso = Piso {
    de: f32::NAN,
    ate: f32::NAN,
    chao: f32::NAN,
    n: Vec3::ZERO,
};

struct Memoria {
    /// Assinatura do que chegava ao ladrilho e o que saiu dela.
    sinal: u64,
    cru: Vec<Cru>,
    pisos: Vec<Piso>,
    vistas: Vec<Option<Box<Vista>>>,
    /// O chão sob a água funda, que a conta da altura não procura.
    fundos: Vec<Piso>,
}

#[derive(Clone, Copy)]
struct Cru {
    /// Altura pela soma dos núcleos.
    t: f32,
    alvo: f32,
    quanto: f32,
    chao: f32,
    raio: f32,
    campo: bool,
    livre: f32,
    volta: f32,
    /// Quanto o piso é barranco, e até onde se vai em volta ([`dobrar`]).
    ladeira: f32,
    vista: u32,
    cor: [f32; 7],
}

const NADA: Cru = Cru {
    t: f32::NAN,
    alvo: f32::NAN,
    quanto: 0.0,
    chao: f32::NAN,
    raio: 0.0,
    campo: false,
    livre: 1.0,
    volta: 1.0,
    ladeira: 0.0,
    vista: 0,
    cor: [0.0; 7],
};

#[derive(Clone, Copy)]
struct Feita {
    topo: f32,
    chao: f32,
    filme: f32,
    tipo: Tipo,
    cor: [f32; 7],
}

const VAZIA: Feita = Feita {
    topo: f32::NAN,
    chao: f32::NAN,
    filme: 0.0,
    tipo: Tipo::Nada,
    cor: [0.0; 7],
};

const SEMENTE: u64 = 0xcbf2_9ce4_8422_2325;

fn misto(h: u64, v: u32) -> u64 {
    (h ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3)
}

/// O que ficou de uma tarefa para a outra e o mapa da última.
#[derive(Default)]
pub(crate) struct Colunas {
    memorias: HashMap<(i32, i32), Memoria>,
    onde: HashMap<(i32, i32), usize>,
    feitas: Vec<Vec<Feita>>,
    campo: std::collections::BTreeMap<(i32, i32), [i32; 4]>,
    /// De que células e alturas saiu o que o campo 3D desenha em cada bloco.
    marca: std::collections::BTreeMap<(i32, i32), u64>,
    /// Assinatura do desenho de cada ladrilho.
    desenho: HashMap<(i32, i32), u64>,
    /// Até a coluna barata mais perto de cada uma, em colunas; [`LONGE`] = nenhuma no alcance da emenda.
    ate_barata: Vec<Vec<[i8; 2]>>,
    /// Colunas que estavam numa poça rasa na última tarefa.
    em_poca: HashMap<(i32, i32), Vec<bool>>,
    /// Gotas no ar, longe de todas as outras, em ordem: têm malha própria e não levam a água de baixo para o campo 3D.
    pingos: Vec<u32>,
    mapa: Option<Arc<Mapa>>,
}

/// Sem coluna barata no alcance da emenda.
const LONGE: [i8; 2] = [i8::MAX; 2];

/// Em quantas colunas a malha 3D passa da altura da placa para a dela.
const EMENDA: usize = 6;

/// Maior janela que a placa refaz, em ladrilhos de lado: o que sobra, longe da câmera, fica na malha da CPU.
const JANELA: i32 = 48;

/// Altura de quem não tem água (ou chão).
pub(crate) const SEM_ALTURA: f32 = -1e9;

/// O que a placa precisa para refazer as alturas das colunas: tudo o que não depende de onde as gotas estão agora.
pub(crate) struct Mapa {
    /// Primeira coluna da janela e quantas são.
    pub de: [i32; 2],
    pub n: [u32; 2],
    pub params: SurfaceParams,
    /// Por coluna da janela: chão (bits de `f32`); parte livre do núcleo, parte livre da volta e quanto é barranco
    /// ([`juntas`]); o que se alcança em volta; e a altura que a CPU achou (bits de `f32`).
    pub fixo: Vec<[u32; 4]>,
    /// Canto, na janela, de cada ladrilho a refazer.
    pub ladrilhos: Vec<[u32; 2]>,
}

/// Direções em que a margem procura o nível nas colunas.
const RUMOS: usize = 8;

/// Até onde se vai em cada direção, de 0 a 1, em quatro bits por direção e sem passar da conta.
fn dobrar(ate: impl Fn(usize) -> f32) -> u32 {
    (0..RUMOS).fold(0, |v, k| {
        v | ((ate(k).clamp(0.0, 1.0) * 15.0 + 0.01) as u32) << (4 * k)
    })
}

/// Três partes de 0 a 1 num número só, com 11, 11 e 10 bits.
fn juntas(livre: f32, volta: f32, ladeira: f32) -> u32 {
    let em = |v: f32, n: f32| (v.clamp(0.0, 1.0) * n).round() as u32;
    em(livre, 2047.0) | em(volta, 2047.0) << 11 | em(ladeira, 1023.0) << 22
}

pub(crate) type MalhaPlana = ((i32, i32), Vec<VerticeAgua>, Vec<u32>);

/// Uma passada sobre todos os ladrilhos, com uma coluna dos vizinhos em volta.
fn passada<X: Copy + Send + Sync, Y: Send>(
    chaves: &[(i32, i32)],
    onde: &HashMap<(i32, i32), usize>,
    a: &[Vec<X>],
    fora: X,
    f: impl Fn(&[X], usize, (i32, i32), usize) -> Y + Sync,
) -> Vec<Vec<Y>> {
    chaves
        .par_iter()
        .enumerate()
        .map(|(k, c)| {
            let m = moldura(*c, onde, a, fora);
            (0..TU * TU)
                .map(|i| {
                    let (x, z) = (i % TU, i / TU);
                    f(
                        &m,
                        (z + 1) * W + x + 1,
                        (c.0 * T + x as i32, c.1 * T + z as i32),
                        k,
                    )
                })
                .collect()
        })
        .collect()
}

fn moldura<X: Copy>(
    c: (i32, i32),
    onde: &HashMap<(i32, i32), usize>,
    a: &[Vec<X>],
    fora: X,
) -> Vec<X> {
    let mut m = vec![fora; W * W];
    for dz in -1..=1i32 {
        for dx in -1..=1i32 {
            let Some(l) = onde.get(&(c.0 + dx, c.1 + dz)).map(|i| &a[*i]) else {
                continue;
            };
            let faixa = |d: i32| match d {
                -1 => (TU - 1, 0, 1),
                0 => (0, 1, TU),
                _ => (0, TU + 1, 1),
            };
            let ((ox, px, nx), (oz, pz, nz)) = (faixa(dx), faixa(dz));
            for z in 0..nz {
                let o = (oz + z) * TU + ox;
                let p = (pz + z) * W + px;
                m[p..p + nx].copy_from_slice(&l[o..o + nx]);
            }
        }
    }
    m
}

/// Os passos de [`EM_VOLTA`], em colunas.
const PARA_ONDE: [(i8, i8); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

const EM_VOLTA: [isize; 8] = [
    -(W as isize) - 1,
    -(W as isize),
    -(W as isize) + 1,
    -1,
    1,
    W as isize - 1,
    W as isize,
    W as isize + 1,
];

impl Colunas {
    pub(crate) fn esquecer(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn esquecer_em(&mut self, caixas: &[Aabb], cell: f32, alcance: f32) {
        let lado = cell * T as f32;
        self.memorias.retain(|(x, z), _| {
            let (x, z) = (*x as f32 * lado, *z as f32 * lado);
            !caixas.iter().any(|b| {
                x + lado + alcance >= b.min.x
                    && x - alcance <= b.max.x
                    && z + lado + alcance >= b.min.z
                    && z - alcance <= b.max.z
            })
        });
    }

    pub(crate) fn tem_ladrilho(&self, x: i32, z: i32) -> bool {
        self.onde.contains_key(&(x, z))
    }

    /// Alguma célula do bloco precisa do campo 3D.
    pub(crate) fn tem_campo(&self, x: i32, z: i32) -> bool {
        self.campo.contains_key(&(x, z))
    }

    pub(crate) fn mapa(&self) -> Option<&Arc<Mapa>> {
        self.mapa.as_ref()
    }

    pub(crate) fn com_campo(&self) -> impl Iterator<Item = ((i32, i32), u64)> + '_ {
        self.marca.iter().map(|(b, m)| (*b, *m))
    }

    /// Caixa `[x0, z0, x1, z1]`, em células, do que o campo tem de cobrir no bloco.
    pub(crate) fn caixa(&self, x: i32, z: i32) -> Option<[i32; 4]> {
        self.campo.get(&(x, z)).copied()
    }

    /// Junta os ladrilhos cuja parte 3D está a até `perto` colunas de algum dos pontos.
    pub(crate) fn ao_alcance(
        &self,
        pontos: &[Vec3],
        perto: f32,
        cell: f32,
    ) -> std::collections::BTreeSet<(i32, i32)> {
        // por pedaços de poucas colunas: são milhares de gotas para dezenas de ladrilhos
        const PEDACO: i32 = 4;
        let folga = perto.ceil() as i32 + PEDACO;
        let onde: std::collections::BTreeSet<(i32, i32)> = (pontos.iter())
            .map(|p| (p / (cell * PEDACO as f32)).floor())
            .map(|p| (p.x as i32 * PEDACO, p.z as i32 * PEDACO))
            .collect();
        (self.campo.iter())
            .filter(|(_, b)| {
                (onde.range((b[0] - folga, i32::MIN)..=(b[2] + folga, i32::MAX)))
                    .any(|(_, z)| *z >= b[1] - folga && *z <= b[3] + folga)
            })
            .map(|(c, _)| *c)
            .collect()
    }

    pub(crate) fn pingos(&self) -> &[u32] {
        &self.pingos
    }

    /// Que colunas da janela são do campo 3D.
    pub(super) fn do_campo(&self, x0: i32, z0: i32, nx: usize, nz: usize) -> Vec<bool> {
        (0..nx * nz)
            .map(|i| self.coluna(x0 + (i % nx) as i32, z0 + (i / nx) as i32).tipo == Tipo::Campo)
            .collect()
    }

    fn coluna(&self, x: i32, z: i32) -> Feita {
        self.onde
            .get(&(x.div_euclid(T), z.div_euclid(T)))
            .map_or(VAZIA, |i| {
                self.feitas[*i][(z.rem_euclid(T) * T + x.rem_euclid(T)) as usize]
            })
    }

    #[cfg(test)]
    pub(crate) fn altura(&self, x: i32, z: i32) -> Option<f32> {
        Some(self.coluna(x, z).topo).filter(|t| !t.is_nan())
    }

    /// Põe no campo 3D as colunas baratas, na altura exata delas, e diz que células são dele.
    pub(super) fn deitar_no_campo(&self, g: &Grade, dens: &mut [f32], iso: f32) -> Vec<bool> {
        let [nx, ny, nz] = g.n;
        let feitas: Vec<Feita> = (0..nx * nz)
            .map(|i| {
                self.coluna(
                    g.primeira[0] + (i % nx) as i32,
                    g.primeira[2] + (i / nx) as i32,
                )
            })
            .collect();
        for (i, f) in feitas.iter().enumerate() {
            if f.tipo != Tipo::Barata {
                continue;
            }
            let base = if f.filme > 0.0 {
                f.chao - 2.5 * g.cell
            } else {
                f32::MIN
            };
            for iy in 0..ny {
                let y = (g.primeira[1] + iy as i32) as f32 * g.cell;
                dens[g.em(i % nx, iy, i / nx)] =
                    iso + (0.5 * (f.topo - y).min(y - base) / g.cell).clamp(-4.0, 4.0);
            }
        }
        (0..nx * nz)
            .map(|i| {
                let (x, z) = (i % nx, i / nx);
                x + 1 < nx
                    && z + 1 < nz
                    && [i, i + 1, i + nx, i + nx + 1]
                        .iter()
                        .any(|k| feitas[*k].tipo == Tipo::Campo)
            })
            .collect()
    }

    pub(crate) fn montar(
        &mut self,
        gotas: &[GotaDeColuna],
        params: &SurfaceParams,
        solidos: &[StaticCollider],
        olho: Vec3,
    ) -> Vec<MalhaPlana> {
        let (h, cell, iso) = (
            params.kernel_radius.max(1e-4),
            params.cell_size.max(1e-4),
            params.iso,
        );
        let maior = gotas.iter().map(|g| g.r).fold(0.0, f32::max);
        let largo = (ESPALHA * maior).max(h) + 2.0 * cell;
        let lado = cell * T as f32;
        let todos: Vec<Perto<'_>> = solidos.iter().map(|s| Perto::novo(&s.shape)).collect();
        let wnorm = 315.0 / (64.0 * std::f32::consts::PI * h * h * h);
        let h2 = h * h;
        // ---- as gotas em cubos do tamanho do núcleo
        let cubo = |p: Vec3| (p / h).floor().as_ivec3();
        let mut cubos: HashMap<glam::IVec3, Vec<u32>> = HashMap::new();
        for (i, g) in gotas.iter().enumerate().filter(|(_, g)| g.p.is_finite()) {
            cubos.entry(cubo(g.p)).or_default().push(i as u32);
        }
        let soma_em = |p: Vec3| {
            let c = cubo(p);
            let mut s = 0.0;
            for i in 0..27 {
                let d = glam::IVec3::new(i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1);
                for g in cubos.get(&(c + d)).into_iter().flatten() {
                    let g = &gotas[*g as usize];
                    let q = (1.0 - g.p.distance_squared(p) / h2).max(0.0);
                    s += 8.0 * g.r * g.r * g.r * wnorm * q * q * q;
                }
            }
            s
        };
        // ---- ladrilhos e o que chega a cada um
        let faixa =
            |c: f32, a: f32| ((c - a) / lado).floor() as i32..=((c + a) / lado).floor() as i32;
        let mut listas: std::collections::BTreeMap<(i32, i32), Vec<u32>> = Default::default();
        for (i, g) in gotas.iter().enumerate().filter(|(_, g)| g.p.is_finite()) {
            for z in faixa(g.p.z, largo) {
                for x in faixa(g.p.x, largo) {
                    listas.entry((x, z)).or_default().push(i as u32);
                }
            }
        }
        let chaves: Vec<(i32, i32)> = listas.keys().copied().collect();
        let onde: HashMap<(i32, i32), usize> =
            chaves.iter().enumerate().map(|(i, c)| (*c, i)).collect();
        // sólidos perto da água de cada ladrilho
        let perto_do: Vec<Vec<Perto<'_>>> = (chaves.par_iter())
            .map(|c| {
                let mut b = Aabb::EMPTY;
                for i in &listas[c] {
                    b.grow(gotas[*i as usize].p);
                }
                let m = Vec3::splat(largo + 7.0 * maior);
                let (a, z) = (b.min - m, b.max + m);
                (todos.iter().copied())
                    .filter(|s| s.min.cmple(z).all() && s.max.cmpge(a).all())
                    .collect()
            })
            .collect();
        // ---- gotas pousadas, e as que nada segura
        let passo = 0.5 * cell;
        let dist = |solidos: &[Perto<'_>], q: Vec3, lim: f32| {
            (solidos.iter())
                .filter(|s| !s.longe(q, lim))
                .map(|s| s.signed_distance(q))
                .fold((lim, Vec3::Y), |a, b| if b.0 < a.0 { b } else { a })
        };
        let piso = |solidos: &[Perto<'_>], q: Vec3, fundo: f32| -> Option<(f32, Vec3)> {
            let lim = fundo + cell;
            let (mut y, (mut d, _)) = (q.y, dist(solidos, q, lim));
            if d < 0.0 {
                return None;
            }
            let fim = q.y - fundo;
            while y > fim {
                let desce = d.max(passo);
                let (e, n) = dist(solidos, q.with_y(y - desce), lim);
                if e < 0.0 {
                    return (n.y > 0.6).then(|| (y - desce * d / (d - e).max(1e-6), n));
                }
                (y, d) = (y - desce, e);
            }
            None
        };
        let pousos: Vec<(Option<Pousada>, bool)> = (gotas.par_iter())
            .map(|a| {
                if !a.p.is_finite() {
                    return (None, true);
                }
                let r = a.r.max(1e-5);
                let c = ((a.p.x / lado).floor() as i32, (a.p.z / lado).floor() as i32);
                let abaixo = soma_em(a.p - Vec3::Y * 2.0 * r);
                // no meio da água funda o piso não importa
                let funda = abaixo > 0.4 && soma_em(a.p - Vec3::Y * 6.0 * r) > 0.4;
                if funda {
                    return (None, !a.rala);
                }
                let Some((chao, n)) = piso(&perto_do[onde[&c]], a.p, 7.0 * r) else {
                    return (None, !a.rala || abaixo < 0.2);
                };
                let alto = (a.p.y - chao) / r;
                let cheio = soma_em(a.p.with_y(0.5 * (a.p.y + chao)));
                let apoio = (1.0 - degrau(1.6, 2.6, alto)).max(degrau(0.2, 0.45, cheio));
                let vol = 8.0 * r * r * r * apoio * (1.0 - degrau(5.5, 7.0, alto));
                let p = (vol > 0.0).then_some(Pousada {
                    p: a.p,
                    r,
                    chao,
                    n,
                    vol,
                    rala: a.rala,
                });
                (p, !a.rala || (alto > 2.6 && abaixo < 0.2))
            })
            .collect();
        // solta e sem ninguém no alcance do núcleo: a soma no centro dela é só dela
        self.pingos = (gotas.par_iter().zip(&pousos).enumerate())
            .filter(|(_, (g, (q, solta)))| {
                let so_ela = 8.0 * g.r * g.r * g.r * wnorm;
                *solta && g.rala && q.is_none() && g.p.is_finite() && soma_em(g.p) < 1.001 * so_ela
            })
            .map(|(i, _)| i as u32)
            .collect();
        // em ordem crescente, como as listas
        for l in listas.values_mut() {
            l.retain(|i| self.pingos.binary_search(i).is_err());
        }
        // ---- cada coluna
        let mut velhas = std::mem::take(&mut self.memorias);
        let memorias: Vec<Memoria> = (chaves.iter())
            .map(|c| {
                velhas.remove(c).unwrap_or_else(|| Memoria {
                    sinal: 0,
                    cru: Vec::new(),
                    pisos: vec![SEM_PISO; TU * TU],
                    vistas: (0..TU * TU).map(|_| None).collect(),
                    fundos: vec![SEM_PISO; TU * TU],
                })
            })
            .collect();
        let gordo = h.max(VIZINHA_COR * maior);
        let prontas: Vec<(Vec<Cru>, Memoria)> = (chaves.par_iter().enumerate())
            .zip(memorias)
            .map(|((k, c), mut mem)| {
                let sinal = listas[c].iter().fold(SEMENTE, |h, i| {
                    let (g, (q, solta)) = (&gotas[*i as usize], &pousos[*i as usize]);
                    let q = q
                        .as_ref()
                        .map_or([0.0; 5], |q| [q.vol, q.chao, q.n.x, q.n.z, 1.0]);
                    let v = [
                        g.p.x,
                        g.p.y,
                        g.p.z,
                        g.r,
                        g.densidade,
                        g.espuma,
                        f32::from(*solta),
                    ];
                    (v.iter().chain(&g.tinta).chain(&q)).fold(h, |h, v| misto(h, v.to_bits()))
                });
                if sinal == mem.sinal && !mem.cru.is_empty() {
                    return (mem.cru.clone(), mem);
                }
                let l = Ladrilho {
                    gotas,
                    pousos: &pousos,
                    ids: &listas[c],
                    solidos: &perto_do[k],
                    cell,
                    h,
                    iso,
                    wnorm,
                    gordo,
                };
                let cru = l.colunas(*c, &mut mem, &dist, &piso);
                (mem.sinal, mem.cru) = (sinal, cru.clone());
                (cru, mem)
            })
            .collect();
        let mut cruas = Vec::with_capacity(prontas.len());
        for (c, (cru, mem)) in chaves.iter().zip(prontas) {
            cruas.push(cru);
            self.memorias.insert(*c, mem);
        }
        // ---- nivela a água funda, junta com o filme, entra uma coluna na parede
        for k in 0..PASSADAS {
            // na mesma altura em que a placa faz esta conta
            if k + 1 == PASSADAS {
                nivelar_margens(&chaves, &onde, &mut cruas, cell);
            }
            cruas = passada(&chaves, &onde, &cruas, NADA, |m, i, _, _| {
                let mut c = m[i];
                if c.t.is_nan() {
                    return c;
                }
                let v = |d: isize| {
                    let t = m[(i as isize + d) as usize].t;
                    if t.is_nan() { c.t } else { t }
                };
                let w = W as isize;
                let media = (4.0 * c.t
                    + 2.0 * (v(-1) + v(1) + v(-w) + v(w))
                    + v(-w - 1)
                    + v(-w + 1)
                    + v(w - 1)
                    + v(w + 1))
                    / 16.0;
                let r = c.raio.max(1e-5);
                let s = (((media - c.t).abs() - 0.35 * r) / (0.4 * r)).clamp(0.0, 1.0);
                c.t = media + (c.t - media) * s;
                c
            });
        }
        let feitas = passada(&chaves, &onde, &cruas, NADA, |m, i, (x, z), k| {
            let c = m[i];
            let junta = |c: &Cru| {
                if c.t.is_nan() {
                    if c.quanto > 0.3 { c.alvo } else { f32::NAN }
                } else if c.quanto > 0.0 {
                    c.t + (c.alvo - c.t) * c.quanto
                } else {
                    c.t
                }
            };
            let mut f = Feita {
                topo: junta(&c),
                chao: c.chao,
                filme: c.quanto,
                tipo: if c.campo { Tipo::Campo } else { Tipo::Barata },
                cor: c.cor,
            };
            if !f.topo.is_nan() {
                return f;
            }
            if f.tipo == Tipo::Barata {
                f.tipo = Tipo::Nada;
            }
            let (mut s, mut n, mut cor, mut filme) = (0.0, 0.0, [0.0f32; 7], 0.0);
            for d in EM_VOLTA {
                let v = &m[(i as isize + d) as usize];
                let t = junta(v);
                if !t.is_nan() {
                    (s, n) = (s + t, n + 1.0);
                    filme += v.quanto;
                    (cor.iter_mut().zip(v.cor)).for_each(|(a, b)| *a += b);
                }
            }
            if n > 0.0 {
                let t = s / n;
                let q = Vec3::new(x as f32 * cell, t, z as f32 * cell);
                if dist(&perto_do[k], q, cell).0 < 0.0 {
                    f.topo = t;
                    f.chao = t;
                    f.filme = filme / n;
                    f.cor = cor.map(|v| v / n);
                    if f.tipo == Tipo::Nada {
                        f.tipo = Tipo::Barata;
                    }
                }
            }
            f
        });
        // ---- frente alta e degrau: uma altura só não basta
        let marcas = passada(&chaves, &onde, &feitas, VAZIA, |m, i, _, _| {
            let f = m[i];
            if f.tipo != Tipo::Barata {
                return f.tipo;
            }
            let alta = f.chao.is_nan() || f.topo > f.chao + 0.5 * cell;
            let ruim = EM_VOLTA.iter().any(|d| {
                let v = m[(i as isize + d) as usize];
                if v.topo.is_nan() {
                    return alta && v.tipo != Tipo::Campo;
                }
                (v.topo - f.topo).abs() > 1.5 * cell && f.filme.min(v.filme) < 0.5
            });
            if ruim { Tipo::Campo } else { Tipo::Barata }
        });
        let mut marcas = marcas;
        self.em_poca = pocas(
            &chaves,
            &onde,
            &cruas,
            &feitas,
            &mut marcas,
            &self.em_poca,
            cell,
        );
        // uma coluna a mais em volta: a emenda cai onde as duas contas já concordam
        let tipos = passada(&chaves, &onde, &marcas, Tipo::Nada, |m, i, _, _| {
            if m[i] == Tipo::Barata
                && (EM_VOLTA.iter()).any(|d| m[(i as isize + d) as usize] == Tipo::Campo)
            {
                Tipo::Campo
            } else {
                m[i]
            }
        });
        let mut feitas = feitas;
        self.campo.clear();
        for (k, l) in feitas.iter_mut().enumerate() {
            for (i, f) in l.iter_mut().enumerate() {
                f.tipo = tipos[k][i];
                match f.tipo {
                    Tipo::Barata | Tipo::Nada => {}
                    Tipo::Campo => {
                        let (x, z) = (
                            chaves[k].0 * T + (i % TU) as i32,
                            chaves[k].1 * T + (i / TU) as i32,
                        );
                        // as quatro células em volta da coluna
                        for (cx, cz) in [(x - 1, z - 1), (x, z - 1), (x - 1, z), (x, z)] {
                            let b = (self.campo)
                                .entry((cx.div_euclid(T), cz.div_euclid(T)))
                                .or_insert([i32::MAX, i32::MAX, i32::MIN, i32::MIN]);
                            *b = [
                                b[0].min(cx),
                                b[1].min(cz),
                                b[2].max(cx + 1),
                                b[3].max(cz + 1),
                            ];
                        }
                    }
                }
            }
        }
        // ---- a emenda: por onde a malha 3D se amarra
        let mut ate: Vec<Vec<[i8; 2]>> = (tipos.iter())
            .map(|l| {
                l.iter()
                    .map(|t| if *t == Tipo::Barata { [0, 0] } else { LONGE })
                    .collect()
            })
            .collect();
        for _ in 0..EMENDA {
            ate = passada(&chaves, &onde, &ate, LONGE, |m, i, _, _| {
                let longe = |a: [i8; 2]| i32::from(a[0]).pow(2) + i32::from(a[1]).pow(2);
                let mut melhor = m[i];
                for (d, (dx, dz)) in EM_VOLTA.iter().zip(PARA_ONDE) {
                    let v = m[(i as isize + d) as usize];
                    if v != LONGE {
                        let v = [v[0] + dx, v[1] + dz];
                        if longe(v) < longe(melhor) {
                            melhor = v;
                        }
                    }
                }
                melhor
            });
        }
        self.ate_barata = ate;
        self.mapa = self.mapear(
            &chaves,
            &tipos,
            &cruas,
            &feitas,
            params,
            olho,
            |k, q| piso(&perto_do[k], q, FUNDO),
            |k| {
                (listas[&chaves[k]].iter())
                    .map(|g| gotas[*g as usize].p.y)
                    .fold(f32::MIN, f32::max)
            },
            maior,
        );
        // A malha 3D velha continua casada com as colunas enquanto a máscara dela for a mesma: a placa soma o que elas
        // subiram. Fora da janela da placa a altura também conta
        let na_janela = |c: &(i32, i32)| {
            self.mapa.as_ref().is_some_and(|m| {
                [(c.0, 0), (c.1, 1)].iter().all(|(c, e)| {
                    let a = c * T - m.de[*e];
                    a >= T && a + 2 * T <= m.n[*e] as i32
                })
            })
        };
        self.marca = (self.campo.keys())
            .map(|c| {
                let m = moldura(*c, &onde, &feitas, VAZIA);
                let alturas = !na_janela(c);
                let h = m.iter().fold(SEMENTE, |h, f| {
                    let h = misto(h, f.tipo as u32);
                    if alturas {
                        misto(h, f.topo.to_bits())
                    } else {
                        h
                    }
                });
                (*c, h)
            })
            .collect();
        // ---- malha: só a de quem mudou, ou de quem tem vizinho que mudou
        let desenho: HashMap<(i32, i32), u64> = (chaves.iter().zip(&feitas))
            .map(|(c, l)| {
                let h = l.iter().fold(SEMENTE, |h, f| {
                    let h = misto(misto(h, f.tipo as u32), f.topo.to_bits());
                    f.cor.iter().fold(h, |h, v| misto(h, v.to_bits()))
                });
                (*c, h)
            })
            .collect();
        let mudou = |c: &(i32, i32)| {
            (0..9).any(|i| {
                let c = (c.0 + i % 3 - 1, c.1 + i / 3 - 1);
                desenho.get(&c) != self.desenho.get(&c)
            })
        };
        let malhas: Vec<MalhaPlana> = (chaves.par_iter())
            .filter(|c| mudou(c))
            .map(|c| {
                let m = moldura(*c, &onde, &feitas, VAZIA);
                let mut novo = vec![u32::MAX; W * W];
                let (mut v, mut t) = (Vec::new(), Vec::new());
                for z in 1..=TU {
                    for x in 1..=TU {
                        let i = z * W + x;
                        let q = [i, i + 1, i + W, i + W + 1];
                        if q.iter().any(|k| m[*k].tipo != Tipo::Barata) {
                            continue;
                        }
                        let n = q.map(|k| {
                            if novo[k] == u32::MAX {
                                novo[k] = v.len() as u32;
                                v.push(vertice(&m, k, *c, cell, &onde, &feitas));
                            }
                            novo[k]
                        });
                        t.extend([n[0], n[2], n[1], n[1], n[2], n[3]]);
                    }
                }
                (*c, v, t)
            })
            .collect();
        self.desenho = desenho;
        self.onde = onde;
        self.feitas = feitas;
        malhas
    }
}

/// A película no barranco segue o nível da água funda que se alcança dali: pela espessura, ela afundaria de um lado
/// e subiria do outro.
fn nivelar_margens(
    chaves: &[(i32, i32)],
    onde: &HashMap<(i32, i32), usize>,
    cruas: &mut [Vec<Cru>],
    cell: f32,
) {
    let de_ca = &*cruas;
    let novos: Vec<Vec<(usize, f32)>> = (chaves.par_iter().enumerate())
        .map(|(k, c)| {
            let mut v = Vec::new();
            // o ladrilho e os oito em volta: a margem nunca olha além deles
            let perto: [Option<&Vec<Cru>>; 9] = std::array::from_fn(|n| {
                let c = (c.0 + n as i32 % 3 - 1, c.1 + n as i32 / 3 - 1);
                onde.get(&c).map(|l| &de_ca[*l])
            });
            for (i, u) in de_ca[k].iter().enumerate() {
                if u.ladeira <= 0.0 || u.quanto <= 0.0 {
                    continue;
                }
                let r = u.raio.max(1e-5);
                let ler = |dx: i32, dz: i32| {
                    // contados do ladrilho anterior
                    let x = usize::try_from((i % TU) as i32 + T + dx).ok()?;
                    let z = usize::try_from((i / TU) as i32 + T + dz).ok()?;
                    let l = (*perto.get(z / TU * 3 + x / TU).filter(|_| x < 3 * TU)?)?;
                    let v = &l[z % TU * TU + x % TU];
                    // sem chão achado é funda
                    let funda = (v.t - v.chao) / r;
                    (!v.t.is_nan()).then_some((
                        v.t,
                        if funda.is_nan() { f32::MAX } else { funda },
                        1.0,
                    ))
                };
                let ate: [f32; RUMOS] =
                    std::array::from_fn(|k| (u.vista >> (4 * k) & 15) as f32 / 15.0);
                if let Some((y, vale)) = nivel_da_margem(&ate, u.chao, r, cell, ler) {
                    let sobe = subir(u.alvo, y, u.alvo - u.chao + 0.03 * r, r);
                    v.push((i, u.alvo + u.ladeira * vale * sobe));
                }
            }
            v
        })
        .collect();
    for (l, v) in cruas.iter_mut().zip(novos) {
        for (i, y) in v {
            l[i].alvo = y;
        }
    }
}

/// Área máxima da poça que fica inteira no campo 3D, m².
const AREA_POCA: f32 = 40.0;
/// E a fundura, em raios de gota: onde o filme acaba.
const FUNDURA_POCA: f32 = 6.5;
/// Quem já é poça só deixa de ser passando disto: na divisa, ela não troca de malha a cada onda.
const FOLGA_POCA: f32 = 1.25;

/// Poça rasa e pequena, sem ligação com água funda: inteira no campo 3D, com o brilho que ela já tem. Devolve onde
/// há poça, para a tarefa seguinte.
fn pocas(
    chaves: &[(i32, i32)],
    onde: &HashMap<(i32, i32), usize>,
    cruas: &[Vec<Cru>],
    feitas: &[Vec<Feita>],
    marcas: &mut [Vec<Tipo>],
    antes: &HashMap<(i32, i32), Vec<bool>>,
    cell: f32,
) -> HashMap<(i32, i32), Vec<bool>> {
    let cabem = |area: f32| (area / (cell * cell)) as usize;
    let maior = cabem(AREA_POCA * FOLGA_POCA);
    let velhas: Vec<Option<&Vec<bool>>> = chaves.iter().map(|c| antes.get(c)).collect();
    let mut agora = HashMap::new();
    let mut visto: Vec<Vec<bool>> = feitas
        .iter()
        .map(|l| l.iter().map(|f| f.topo.is_nan()).collect())
        .collect();
    let (mut fila, mut poca) = (Vec::new(), Vec::new());
    for k0 in 0..chaves.len() {
        for i0 in 0..TU * TU {
            if visto[k0][i0] {
                continue;
            }
            visto[k0][i0] = true;
            fila.push((k0, i0));
            poca.clear();
            // a fundura do pior ponto, em raios, e quantas colunas já eram de poça
            let (mut funda, mut eram) = (0f32, 0);
            while let Some((k, i)) = fila.pop() {
                let f = &feitas[k][i];
                if f.topo != f.chao {
                    // sem chão achado é funda
                    let d = (f.topo - f.chao) / cruas[k][i].raio.max(1e-5);
                    funda = funda.max(if d.is_nan() { f32::MAX } else { d });
                }
                eram += usize::from(velhas[k].is_some_and(|v| v[i]));
                if poca.len() <= maior {
                    poca.push((k, i));
                }
                let (cx, cz) = (i % TU, i / TU);
                if cx > 0 && cx + 1 < TU && cz > 0 && cz + 1 < TU {
                    for i in [i - 1, i + 1, i - TU, i + TU] {
                        if !std::mem::replace(&mut visto[k][i], true) {
                            fila.push((k, i));
                        }
                    }
                    continue;
                }
                let (x, z) = (chaves[k].0 * T + cx as i32, chaves[k].1 * T + cz as i32);
                for (x, z) in [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)] {
                    let Some(k) = onde.get(&(x.div_euclid(T), z.div_euclid(T))) else {
                        continue;
                    };
                    let i = (z.rem_euclid(T) * T + x.rem_euclid(T)) as usize;
                    if !std::mem::replace(&mut visto[*k][i], true) {
                        fila.push((*k, i));
                    }
                }
            }
            let folga = if eram * 2 > poca.len() {
                FOLGA_POCA
            } else {
                1.0
            };
            if funda < FUNDURA_POCA * folga && poca.len() <= cabem(AREA_POCA * folga) {
                for (k, i) in &poca {
                    marcas[*k][*i] = Tipo::Campo;
                    agora
                        .entry(chaves[*k])
                        .or_insert_with(|| vec![false; TU * TU])[*i] = true;
                }
            }
        }
    }
    agora
}

/// O mesmo alcance de cor do resto da água.
const VIZINHA_COR: f32 = 4.2;

fn vertice(
    m: &[Feita],
    k: usize,
    c: (i32, i32),
    cell: f32,
    onde: &HashMap<(i32, i32), usize>,
    feitas: &[Vec<Feita>],
) -> VerticeAgua {
    let f = m[k];
    let (x, z) = (c.0 * T + (k % W) as i32 - 1, c.1 * T + (k / W) as i32 - 1);
    // pelo índice do mundo: os dois lados de uma divisa de ladrilho leem o mesmo
    let alto = |x: i32, z: i32| {
        onde.get(&(x.div_euclid(T), z.div_euclid(T)))
            .map(|i| feitas[*i][(z.rem_euclid(T) * T + x.rem_euclid(T)) as usize].topo)
            .filter(|t| !t.is_nan())
            .unwrap_or(f.topo)
    };
    let n = Vec3::new(
        alto(x - 1, z) - alto(x + 1, z),
        2.0 * cell,
        alto(x, z - 1) - alto(x, z + 1),
    );
    let [a, b, d, e, densidade, espuma, _] = f.cor;
    VerticeAgua {
        position: [x as f32 * cell, f.topo, z as f32 * cell],
        normal: n.normalize().to_array(),
        tint: [a, b, d, e],
        densidade,
        espuma,
        // tem chão ou água embaixo: nunca é gota no ar
        finura: 0.0,
        amarra: [x as f32 * cell, z as f32 * cell, f.topo, 1.0],
    }
}

/// Até onde, abaixo da água, se procura o chão para a placa, m.
const FUNDO: f32 = 6.0;

impl Colunas {
    #[allow(clippy::too_many_arguments)]
    fn mapear(
        &mut self,
        chaves: &[(i32, i32)],
        tipos: &[Vec<Tipo>],
        cruas: &[Vec<Cru>],
        feitas: &[Vec<Feita>],
        params: &SurfaceParams,
        olho: Vec3,
        piso: impl Fn(usize, Vec3) -> Option<(f32, Vec3)> + Sync,
        mais_alta: impl Fn(usize) -> f32 + Sync,
        maior: f32,
    ) -> Option<Arc<Mapa>> {
        let cell = params.cell_size.max(1e-4);
        // quem tem coluna barata e os vizinhos: a normal e a emenda olham em volta
        let mut usados: std::collections::BTreeSet<(i32, i32)> = Default::default();
        for (c, _) in (chaves.iter().zip(tipos)).filter(|(_, l)| l.contains(&Tipo::Barata)) {
            usados.extend((0..9).map(|i| (c.0 + i % 3 - 1, c.1 + i / 3 - 1)));
        }
        let (mut a, mut b) = ([i32::MAX; 2], [i32::MIN; 2]);
        for c in &usados {
            (a, b) = (
                [a[0].min(c.0), a[1].min(c.1)],
                [b[0].max(c.0 + 1), b[1].max(c.1 + 1)],
            );
        }
        if usados.is_empty() {
            return None;
        }
        // grande demais: só em volta da câmera
        for (e, o) in [olho.x, olho.z].into_iter().enumerate() {
            if b[e] - a[e] > JANELA {
                let meio = (o / (cell * T as f32)).floor() as i32 - JANELA / 2;
                a[e] = meio.clamp(a[e], b[e] - JANELA);
                b[e] = a[e] + JANELA;
            }
        }
        usados.retain(|c| c.0 >= a[0] && c.0 < b[0] && c.1 >= a[1] && c.1 < b[1]);
        let (de, n) = (a.map(|v| v * T), [0, 1].map(|e| ((b[e] - a[e]) * T) as u32));
        let onde: HashMap<(i32, i32), usize> =
            chaves.iter().enumerate().map(|(k, c)| (*c, k)).collect();
        let usados_aqui = &usados;
        let partes: Vec<((i32, i32), Vec<[u32; 4]>)> = (self.memorias.par_iter_mut())
            .filter(|(c, _)| usados_aqui.contains(c))
            .filter_map(|(c, mem)| {
                let k = *onde.get(c)?;
                let alta = mais_alta(k);
                let v = (0..TU * TU)
                    .map(|i| {
                        let (u, topo) = (&cruas[k][i], feitas[k][i].topo);
                        let chao = if u.chao.is_nan() {
                            // de um degrau acima da água: a onda não obriga a procurar de novo
                            let y = if topo.is_nan() { alta } else { topo } + maior;
                            let m = &mut mem.fundos[i];
                            if !(y <= m.de && (m.chao.is_nan() || y > m.chao)) {
                                let passo = 4.0 * maior.max(1e-4);
                                let q = Vec3::new(
                                    (c.0 * T + (i % TU) as i32) as f32 * cell,
                                    (y / passo).ceil() * passo,
                                    (c.1 * T + (i / TU) as i32) as f32 * cell,
                                );
                                // sob um teto baixo, sai de onde a água está
                                let r = piso(k, q).or_else(|| piso(k, q.with_y(y)));
                                *m = Piso {
                                    de: q.y,
                                    ate: q.y - FUNDO,
                                    chao: r.map_or(f32::NAN, |r| r.0),
                                    n: Vec3::Y,
                                };
                            }
                            m.chao
                        } else {
                            u.chao
                        };
                        let ou_nada = |v: f32| if v.is_nan() { SEM_ALTURA } else { v };
                        [
                            ou_nada(chao).to_bits(),
                            juntas(u.livre, u.volta, u.ladeira),
                            u.vista,
                            ou_nada(topo).to_bits(),
                        ]
                    })
                    .collect();
                Some((*c, v))
            })
            .collect();
        let nada = SEM_ALTURA.to_bits();
        let mut fixo = vec![[nada, juntas(1.0, 1.0, 0.0), 0, nada]; (n[0] * n[1]) as usize];
        for (c, l) in partes {
            let o = ((c.1 * T - de[1]) as u32 * n[0]) as usize + (c.0 * T - de[0]) as usize;
            for (z, l) in l.as_chunks::<TU>().0.iter().enumerate() {
                let o = o + z * n[0] as usize;
                fixo[o..o + TU].copy_from_slice(l);
            }
        }
        Some(Arc::new(Mapa {
            de,
            n,
            params: *params,
            fixo,
            ladrilhos: (usados.iter())
                .map(|c| [(c.0 * T - de[0]) as u32, (c.1 * T - de[1]) as u32])
                .collect(),
        }))
    }

    /// Amarra às colunas os vértices do campo 3D perto da emenda: na divisa andam com ela, e daí para dentro cada vez
    /// menos.
    pub(crate) fn amarrar(&self, v: &mut [VerticeAgua], cell: f32) {
        for v in v {
            let p = v.position;
            let (gx, gz) = (p[0] / cell, p[2] / cell);
            // os vértices ficam nas arestas da grade: numa coluna, ou entre duas
            let parte = |g: f32| {
                let r = g.round();
                if (g - r).abs() < 0.01 {
                    (r as i32, 0.0)
                } else {
                    (g.floor() as i32, g - g.floor())
                }
            };
            let ((x, fx), (z, fz)) = (parte(gx), parte(gz));
            let a = self.coluna(x, z);
            let b = self.coluna(x + i32::from(fx > 0.0), z + i32::from(fz > 0.0));
            let (local, amarra, peso) = if a.tipo == Tipo::Barata && b.tipo == Tipo::Barata {
                let y = a.topo + (b.topo - a.topo) * fx.max(fz);
                (y, [p[0], p[2], y], 1.0)
            } else {
                let (x, z) = (gx.round() as i32, gz.round() as i32);
                let Some(k) = self.onde.get(&(x.div_euclid(T), z.div_euclid(T))) else {
                    continue;
                };
                let i = (z.rem_euclid(T) * T + x.rem_euclid(T)) as usize;
                let d = self.ate_barata[*k][i];
                if d == LONGE {
                    continue;
                }
                let (cx, cz) = (x + i32::from(d[0]), z + i32::from(d[1]));
                let c = self.coluna(cx, cz);
                let (ax, az) = (cx as f32 * cell, cz as f32 * cell);
                let longe = (p[0] - ax).hypot(p[2] - az) / cell;
                let topo = self.feitas[*k][i].topo;
                (
                    if topo.is_nan() { c.topo } else { topo },
                    [ax, az, c.topo],
                    (1.0 - longe / (EMENDA as f32 + 1.0)).max(0.0),
                )
            };
            // só a face de cima
            let peso = peso * (1.0 - degrau(1.5, 2.5, (p[1] - local).abs() / cell));
            if peso > 0.0 {
                v.amarra = [amarra[0], amarra[1], amarra[2], peso];
            }
        }
    }
}

struct Ladrilho<'a> {
    gotas: &'a [GotaDeColuna],
    pousos: &'a [(Option<Pousada>, bool)],
    ids: &'a [u32],
    solidos: &'a [Perto<'a>],
    cell: f32,
    h: f32,
    iso: f32,
    wnorm: f32,
    /// Alcance em que as gotas entram na altura e na cor.
    gordo: f32,
}

#[derive(Clone, Copy)]
struct Soma {
    esp: f32,
    rala: f32,
    raio: f32,
    min: f32,
    max: f32,
    perto: (f32, u32),
}

const ZERO: Soma = Soma {
    esp: 0.0,
    rala: 0.0,
    raio: 0.0,
    min: f32::MAX,
    max: f32::MIN,
    perto: (f32::MAX, u32::MAX),
};

fn juntar(s: &mut Soma, q: &Pousada, d: Vec3, peso: f32) {
    let e = q.espessura(d.x * d.x + d.z * d.z) * peso;
    if e > 0.0 {
        let y = q.piso_em(d);
        s.esp += e;
        s.rala += if q.rala { e } else { 0.0 };
        s.raio += e * q.r;
        (s.min, s.max) = (s.min.min(y), s.max.max(y));
    }
}

impl Ladrilho<'_> {
    fn colunas(
        &self,
        c: (i32, i32),
        mem: &mut Memoria,
        dist: &impl Fn(&[Perto<'_>], Vec3, f32) -> (f32, Vec3),
        piso: &impl Fn(&[Perto<'_>], Vec3, f32) -> Option<(f32, Vec3)>,
    ) -> Vec<Cru> {
        let (cell, h) = (self.cell, self.h);
        let origem = Vec3::new((c.0 * T) as f32 * cell, 0.0, (c.1 * T) as f32 * cell);
        let ponto = |i: usize| {
            Vec3::new(
                (c.0 * T + (i % TU) as i32) as f32 * cell,
                0.0,
                (c.1 * T + (i / TU) as i32) as f32 * cell,
            )
        };
        let faixa = |c: f32, a: f32, o: f32| {
            let x = ((c - a - o) / cell).ceil().max(0.0) as usize;
            let y = ((c + a - o) / cell).floor() + 1.0;
            x..(y.clamp(0.0, T as f32) as usize).max(x)
        };
        // o filme que cada pousada põe, o que é do campo 3D, e quem alcança cada pedaço
        const PEDACO: usize = 8;
        const LADO: usize = TU / PEDACO;
        let mut somas = vec![ZERO; TU * TU];
        let mut campo = vec![false; TU * TU];
        let mut pousadas: Vec<(u32, &Pousada)> = Vec::new();
        for i in self.ids {
            let g = &self.gotas[*i as usize];
            let (q, solta) = &self.pousos[*i as usize];
            if *solta {
                let a = h + 2.0 * cell;
                for z in faixa(g.p.z, a, origem.z) {
                    let xs = faixa(g.p.x, a, origem.x);
                    campo[z * TU + xs.start.min(TU)..z * TU + xs.end.min(TU)].fill(true);
                }
            }
            let Some(q) = q else { continue };
            pousadas.push((*i, q));
            let a = ESPALHA * q.r;
            for z in faixa(q.p.z, a, origem.z) {
                for x in faixa(q.p.x, a, origem.x) {
                    let d = ponto(z * TU + x) - q.p;
                    let s = &mut somas[z * TU + x];
                    juntar(s, q, d, 1.0);
                    let d2 = d.x * d.x + d.z * d.z;
                    if d2 < s.perto.0 {
                        s.perto = (d2, *i);
                    }
                }
            }
        }
        let mut por_pedaco: Vec<Vec<u32>> = vec![Vec::new(); LADO * LADO];
        for (k, (_, q)) in pousadas.iter().enumerate() {
            let a = ESPALHA * q.r + cell;
            let f = |c: f32, o: f32| {
                let v = |d: f32| ((c + d - o) / (cell * PEDACO as f32)).floor() as i32;
                v(-a).max(0)..=v(a).min(LADO as i32 - 1)
            };
            for z in f(q.p.z, origem.z) {
                for x in f(q.p.x, origem.x) {
                    por_pedaco[z as usize * LADO + x as usize].push(k as u32);
                }
            }
        }
        // gotas em caixas do alcance, para a altura e a cor
        let caixas = (T as f32 * cell / self.gordo).ceil() as i32 + 2;
        let caixa = |p: Vec3| {
            let q = ((p - origem) / self.gordo).floor();
            (q.x as i32 + 1, q.z as i32 + 1)
        };
        let mut em_caixas: Vec<Vec<u32>> = vec![Vec::new(); (caixas * caixas) as usize];
        for i in self.ids {
            let (x, z) = caixa(self.gotas[*i as usize].p);
            if (0..caixas).contains(&x) && (0..caixas).contains(&z) {
                em_caixas[(z * caixas + x) as usize].push(*i);
            }
        }
        let finas: Vec<&Perto<'_>> = (self.solidos.iter())
            .filter(|s| (s.max - s.min).with_y(f32::MAX).min_element() < 2.5 * cell)
            .collect();
        let mut perto: Vec<(f32, u32)> = Vec::new();
        let mut ys: Vec<f32> = Vec::new();
        (0..TU * TU)
            .map(|i| {
                let c = ponto(i);
                let mut cru = NADA;
                cru.campo = campo[i];
                perto.clear();
                let (cx, cz) = caixa(c);
                for z in (cz - 1).max(0)..(cz + 2).min(caixas) {
                    for x in (cx - 1).max(0)..(cx + 2).min(caixas) {
                        for k in &em_caixas[(z * caixas + x) as usize] {
                            let g = &self.gotas[*k as usize];
                            let d2 = (g.p - c).with_y(0.0).length_squared();
                            if d2 < self.gordo * self.gordo
                                && !(self.pousos[*k as usize].1 && g.rala)
                            {
                                perto.push((d2, *k));
                            }
                        }
                    }
                }
                let s = somas[i];
                if perto.is_empty() && s.esp <= 0.0 {
                    return cru;
                }
                self.altura(c, &perto, &mut cru, &mut ys);
                if s.rala > 0.0 {
                    let ids = &por_pedaco[i / TU / PEDACO * LADO + i % TU / PEDACO];
                    self.filme(c, i, s, &mut cru, mem, &pousadas, ids, dist, piso);
                }
                if !cru.campo
                    && !finas.is_empty()
                    && let Some(y) = [cru.t, cru.alvo].into_iter().find(|y| !y.is_nan())
                {
                    cru.campo = finas.iter().any(|s| !s.longe(c.with_y(y), h));
                }
                let y = if cru.quanto > 0.5 || cru.t.is_nan() {
                    cru.alvo
                } else {
                    cru.t
                };
                if !y.is_nan() {
                    cru.cor = self.cor(c.with_y(y), &perto, s.perto.1);
                }
                cru
            })
            .collect()
    }

    /// Onde a soma dos núcleos cruza o limiar na coluna, e se há vão embaixo.
    fn altura(&self, c: Vec3, perto: &[(f32, u32)], cru: &mut Cru, ys: &mut Vec<f32>) {
        let (cell, h, h2) = (self.cell, self.h, self.h * self.h);
        let (mut maior, mut r) = (f32::MIN, 0.0f32);
        ys.clear();
        for (d2, k) in perto {
            let g = &self.gotas[*k as usize];
            if *d2 < h2 {
                maior = maior.max(g.p.y);
                r = r.max(g.r);
            }
            if *d2 < (2.0 * g.r).powi(2) {
                ys.push(g.p.y);
            }
        }
        if maior == f32::MIN {
            return;
        }
        cru.raio = r;
        ys.sort_unstable_by(f32::total_cmp);
        if ys.windows(2).any(|w| w[1] - w[0] > 3.2 * r) {
            cru.campo = true;
        }
        // paredes tapam parte do núcleo; o piso não chega à altura de quem é fundo
        let livre = |y: f32| {
            let q = c.with_y(y);
            let mut l = 1.0;
            for s in self.solidos.iter().filter(|s| !s.longe(q, h)) {
                let (d, n) = s.signed_distance(q);
                if d < 0.0 {
                    return 0.0;
                }
                if d < h && n.y < 0.6 {
                    l *= parte_livre(d / h);
                }
            }
            l
        };
        let l = livre(maior);
        cru.livre = l;
        if l <= 0.0 {
            return;
        }
        let soma = |y: f32| {
            let s: f32 = (perto.iter())
                .map(|(d2, k)| {
                    let g = &self.gotas[*k as usize];
                    let q = (1.0 - (d2 + (g.p.y - y).powi(2)) / h2).max(0.0);
                    8.0 * g.r * g.r * g.r * self.wnorm * q * q * q
                })
                .sum();
            s / l.max(0.2)
        };
        let mut y = ((maior + h) / cell).floor() * cell;
        let mut antes = 0.0;
        while y > maior - h {
            let s = soma(y);
            if s >= self.iso {
                cru.t = y + cell * (s - self.iso) / (s - antes).max(1e-6);
                return;
            }
            (antes, y) = (s, y - cell);
        }
    }

    /// Cor, densidade, espuma e finura do ponto da superfície, como em `tingir`.
    fn cor(&self, p: Vec3, perto: &[(f32, u32)], pousada: u32) -> [f32; 7] {
        let h2 = self.h * self.h;
        let mut s = [0.0f32; 7];
        let (mut raio, mut peso, mut juntas) = (0.0, 0.0, 0.0f32);
        let mut mais = (f32::MAX, pousada);
        for (d2, k) in perto {
            let g = &self.gotas[*k as usize];
            let d2 = d2 + (g.p.y - p.y).powi(2);
            if d2 < mais.0 {
                mais = (d2, *k);
            }
            let v = VIZINHA_COR * g.r;
            if d2 < v * v {
                juntas += ((v - d2.sqrt()) / (0.5 * g.r)).clamp(0.0, 1.0);
            }
            let q = 1.0 - d2 / h2;
            if q > 0.0 {
                let w = q * q * q;
                let c = [
                    g.tinta[0],
                    g.tinta[1],
                    g.tinta[2],
                    g.tinta[3],
                    g.densidade,
                    g.espuma,
                    0.0,
                ];
                (s.iter_mut().zip(c)).for_each(|(a, b)| *a += b * w);
                raio += g.r * w;
                peso += w;
            }
        }
        if peso > 0.0 {
            let junto = ((peso - 1.0) * 0.5f32).clamp(0.0, 1.0);
            let solta = ((9.0 - juntas) / 3.0).clamp(0.0, 1.0);
            let mut s = s.map(|v| v / peso);
            s[5] *= junto;
            s[6] = solta * peso / (2.0 * raio).max(1e-6);
            return s;
        }
        let Some(g) = self.gotas.get(mais.1 as usize) else {
            return s;
        };
        let t = g.tinta;
        [t[0], t[1], t[2], t[3], g.densidade, 0.0, 0.5 / g.r]
    }

    /// A água rasa: a mesma conta de `espalhar`, com o piso e a vista de cada coluna guardados.
    #[allow(clippy::too_many_arguments)]
    fn filme(
        &self,
        c: Vec3,
        i: usize,
        mut s: Soma,
        cru: &mut Cru,
        mem: &mut Memoria,
        pousadas: &[(u32, &Pousada)],
        ids: &[u32],
        dist: &impl Fn(&[Perto<'_>], Vec3, f32) -> (f32, Vec3),
        piso: &impl Fn(&[Perto<'_>], Vec3, f32) -> Option<(f32, Vec3)>,
    ) {
        const RAIOS: usize = 16;
        let cell = self.cell;
        let raio = s.raio / s.esp;
        let folga = 1.2 * raio;
        let (de, ate) = (s.max + folga, s.min - folga);
        // o mesmo trecho já andado dá o mesmo piso
        let m = &mut mem.pisos[i];
        let serve = de <= m.de
            && de > m.de - 2.0 * raio
            && (if m.chao.is_nan() {
                ate >= m.ate
            } else {
                de > m.chao
            });
        if !serve {
            let sobe = c.with_y(de + raio);
            let q = if dist(self.solidos, sobe, cell).0 > 0.0 {
                sobe
            } else {
                c.with_y(de)
            };
            let fim = ate - raio;
            let r = piso(self.solidos, q, q.y - fim);
            *m = Piso {
                de: q.y,
                ate: fim,
                chao: r.map_or(f32::NAN, |r| r.0),
                n: r.map_or(Vec3::ZERO, |r| r.1),
            };
        }
        let (chao, n) = (m.chao, m.n);
        if chao.is_nan() || chao < ate {
            return;
        }
        let funda = if cru.t.is_nan() {
            0.0
        } else {
            (cru.t - chao) / raio
        };
        cru.chao = chao;
        let rasa = 1.0 - degrau(4.0, 6.5, funda);
        if rasa <= 0.0 {
            return;
        }
        let alcance = ESPALHA * raio;
        (cru.ladeira, cru.vista) = (inclinado(n), u32::MAX);
        let em_pe = c.with_y(chao + 0.5 * raio);
        let paredes: Vec<&Perto<'_>> = (self.solidos.iter())
            .filter(|s| !s.longe(em_pe, alcance))
            .filter(|s| {
                let (d, n) = s.signed_distance(em_pe);
                d < alcance && n.y < 0.95
            })
            .collect();
        if !paredes.is_empty() || s.max - s.min > folga {
            let caixa = |s: &Perto<'_>| matches!(s.forma, Collider::Box { .. });
            let redondas = !paredes.iter().all(|s| caixa(s));
            let (alto, largo) = (0.02 * cell, 0.01 * cell);
            let (k_piso, k_raio) = ((chao / alto).round(), (raio / largo).round().max(1.0));
            let (em_pe, raio, alcance) = if redondas {
                let r = k_raio * largo;
                (c.with_y(k_piso * alto + 0.5 * r), r, ESPALHA * r)
            } else {
                (em_pe, raio, alcance)
            };
            let ate_parede = |q: Vec3| {
                (paredes.iter())
                    .filter(|s| !caixa(s))
                    .map(|s| s.signed_distance(q).0)
                    .fold(alcance, f32::min)
            };
            let livre = |u: Vec3, ate: f32| {
                let u = Vec3::new(u.x, -(n.x * u.x + n.z * u.z) / n.y, u.z);
                let ate = (paredes.iter())
                    .filter_map(|s| s.entrada(em_pe, u, ate))
                    .fold(ate, f32::min);
                if !redondas {
                    return ate;
                }
                let (mut t, mut antes) = (0.0, (0.0, 1.0));
                loop {
                    let d = ate_parede(em_pe + u * t);
                    if d < 0.0 {
                        let (t0, d0) = antes;
                        return (t0 + (t - t0) * d0 / (d0 - d)).min(ate);
                    }
                    if t >= ate {
                        return ate;
                    }
                    antes = (t, d);
                    t = (t + (0.7 * d).max(0.1 * raio)).min(ate);
                }
            };
            let v = &mut mem.vistas[i];
            if v.as_ref()
                .is_none_or(|v| (v.piso, v.raio) != (k_piso as i32, k_raio as i32))
            {
                *v = Some(Box::new(Vista {
                    piso: k_piso as i32,
                    raio: k_raio as i32,
                    ate: [f32::NAN; FINOS],
                    vez: 0,
                }));
            }
            let Some(vista) = v else { return };
            let mut fino = |k: usize| {
                if !redondas {
                    let (a, b) = (k as f32 / FINOS as f32 * std::f32::consts::TAU).sin_cos();
                    return livre(Vec3::new(b, 0.0, a), alcance);
                }
                if vista.ate[k].is_nan() {
                    let (a, b) = (k as f32 / FINOS as f32 * std::f32::consts::TAU).sin_cos();
                    vista.ate[k] = livre(Vec3::new(b, 0.0, a), alcance);
                }
                vista.ate[k]
            };
            let ate: [f32; RAIOS] = std::array::from_fn(|k| fino(k * (FINOS / RAIOS)));
            cru.vista = dobrar(|k| ate[k * (RAIOS / RUMOS)] / alcance);
            let menor = ate.iter().copied().fold(f32::MAX, f32::min);
            let volta = ate
                .iter()
                .map(|t| 1.0 - (1.0 - (t / alcance).powi(2)).max(0.0).powi(4))
                .sum::<f32>()
                / RAIOS as f32;
            let mut perto = ZERO;
            for k in ids {
                let q = pousadas[*k as usize].1;
                let d = c - q.p;
                let l = d.x * d.x + d.z * d.z;
                if l >= (ESPALHA * q.r).powi(2) || (q.piso_em(d) - chao).abs() > folga {
                    continue;
                }
                let l = l.sqrt();
                let mut peso = 1.0;
                if l > menor {
                    let k = (-d.z).atan2(-d.x) / std::f32::consts::TAU * RAIOS as f32;
                    let k = k.rem_euclid(RAIOS as f32);
                    let (a, b) = (k as usize % RAIOS, (k as usize + 1) % RAIOS);
                    if l > ate[a].min(ate[b]) {
                        let k = k * (FINOS / RAIOS) as f32;
                        let (a, b) = (k as usize % FINOS, (k as usize + 1) % FINOS);
                        let (a, b) = (fino(a), fino(b));
                        let meio = a + (b - a) * k.fract();
                        // na tela a altura vem da placa: contra terreno, a direção entre duas olhadas basta
                        let chega = if redondas {
                            meio
                        } else {
                            livre(-d.with_y(0.0) / l, l)
                        };
                        peso = 1.0 - ((l - chega) / (SOME * q.r)).clamp(0.0, 1.0);
                        if peso <= 0.0 {
                            continue;
                        }
                    }
                }
                juntar(&mut perto, q, d, peso);
            }
            s = perto;
            let volta = volta.max(0.2);
            cru.volta = volta;
            s.esp /= volta;
            s.rala /= volta;
            if s.esp <= 0.0 {
                return;
            }
        }
        let quanto = rasa * degrau(0.3, 0.7, s.rala / s.esp);
        if quanto <= 0.0 {
            return;
        }
        let n = |lado: f32| manchas(c.x / (lado * raio), c.z / (lado * raio));
        let fina = 1.0 - degrau(0.5, 1.4, s.esp / raio);
        let falha = 0.9 * fina * (0.6 * n(4.0) + 0.4 * n(1.9));
        cru.alvo = chao + s.esp * (1.0 - falha) - 0.03 * raio;
        cru.quanto = quanto;
        cru.raio = cru.raio.max(raio);
    }
}
