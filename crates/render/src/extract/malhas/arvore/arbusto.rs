//! Copa dos arbustos: tiras curvas (fronde, ramo de folhas, flor), cada uma com um ou mais cartões de mesmo pé
//! e mesma ordem de saída, para a tira encolher e crescer inteira.

use super::{Galho, Jeito, Massa, TreeParams, TreeSpecies, Vec3, perpendicular, quanto_balanca};
use crate::gpu::arvores::{CAMADA_ARBUSTOS, CAMADA_LISA, arbustos};
use crate::scene::{Juntas, VisualMesh, VisualMeshKind, VisualVertex};
use glam::Quat;
use sim_core::DetRng;
use std::f32::consts::TAU;
use std::sync::Arc;

/// Lugar da espécie entre as dos arbustos.
pub(super) fn indice(e: TreeSpecies) -> u32 {
    e as u32 - TreeSpecies::Samambaia as u32
}

/// De longe, quantos pedaços seguidos da tira viram um só, em cada nível da copa.
const JUNTA: [usize; super::CORTES_DO_ARBUSTO.len()] = [1, 2, 2, 3, 3, 6, 6, 6, 6];

/// Quanto o caule entra no chão, m: na ladeira o pé não fica no ar.
const ENTERRA: f32 = 0.1;

pub(super) fn jeito(e: TreeSpecies) -> Jeito {
    let v = Vec3::new;
    let (casca, folha) = match e {
        TreeSpecies::Samambaia => ([v(3.0, 6.6, 3.2); 3], v(1.15, 0.62, 0.9)),
        TreeSpecies::Azaleia => (
            [v(2.6, 3.2, 4.0), v(2.4, 3.0, 3.6), v(1.9, 2.8, 2.6)],
            v(1.0, 0.42, 1.0),
        ),
        TreeSpecies::Lavanda => ([v(2.2, 5.2, 4.4); 3], v(2.0, 0.64, 2.9)),
        TreeSpecies::Cotoneaster => (
            [v(1.5, 1.6, 2.1), v(1.5, 1.6, 2.1), v(1.3, 1.3, 1.6)],
            v(0.95, 0.4, 0.95),
        ),
        TreeSpecies::Buxo => (
            [v(2.2, 3.1, 3.7), v(2.0, 2.8, 3.3), v(1.6, 2.7, 1.9)],
            v(1.15, 0.5, 0.85),
        ),
        TreeSpecies::AlecrimDoCampo => (
            [v(2.2, 2.9, 3.7), v(2.0, 2.7, 3.2), v(1.8, 2.6, 2.6)],
            v(2.4, 0.6, 2.7),
        ),
        TreeSpecies::Hibisco => (
            [v(1.9, 2.9, 4.0), v(1.8, 2.7, 3.6), v(1.3, 2.4, 1.9)],
            v(0.9, 0.46, 0.8),
        ),
        TreeSpecies::Sabugueiro => (
            [v(2.2, 3.3, 4.4), v(2.0, 3.0, 3.8), v(1.3, 2.4, 1.8)],
            v(1.3, 0.52, 1.1),
        ),
        TreeSpecies::Bambu => (
            [v(3.6, 7.8, 3.0), v(3.6, 8.8, 3.0), v(3.4, 8.0, 2.9)],
            v(1.95, 0.66, 1.1),
        ),
        _ => (
            [v(2.0, 2.7, 3.5), v(1.7, 2.2, 2.7), v(1.3, 1.6, 1.7)],
            v(1.95, 0.62, 1.1),
        ),
    };
    Jeito {
        camada: match e {
            // casca lisa, com riscos
            TreeSpecies::Azaleia | TreeSpecies::Aveleira => 2,
            _ => CAMADA_LISA,
        },
        pe: 0.0,
        casca,
        folha,
        cartao: 0.0,
        arco: 0.04,
    }
}

/// Quantos trechos do eixo têm haste desenhada: na samambaia, só o pé, porque a fronde já traz a dela.
pub(super) fn trechos_com_haste(e: TreeSpecies, trechos: usize) -> usize {
    if e == TreeSpecies::Samambaia && !enrolada(trechos) {
        trechos.min(1)
    } else {
        trechos
    }
}

/// A fronde que ainda não abriu tem mais trechos que as outras: é uma haste em caracol, sem folha.
fn enrolada(trechos: usize) -> bool {
    trechos > 6
}

/// Os nós do bambu: um anel mais grosso onde um entrenó encontra o outro.
pub(super) fn aneis(e: TreeSpecies, galhos: &[Galho]) -> Vec<Galho> {
    if e != TreeSpecies::Bambu {
        return Vec::new();
    }
    (galhos.iter().filter(|b| b.ordem == 0))
        .flat_map(|b| {
            (1..b.segs.len()).map(|k| {
                let d = (b.pontos[k + 1] - b.pontos[k]).normalize_or(Vec3::Y) * 0.005;
                Galho {
                    ordem: 2,
                    segs: vec![b.segs[k]],
                    pontos: vec![b.pontos[k] - d, b.pontos[k] + d],
                    raios: vec![b.raios[k] * 0.86; 2],
                }
            })
        })
        .collect()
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
    /// Faixa da textura, da esquerda para a direita.
    u: [f32; 2],
    tom: Vec3,
    folha: u32,
}

/// O que sai junto quando a copa rareia.
pub(super) struct Tira {
    pe: Vec3,
    pedacos: Vec<Pedaco>,
    /// Pedaços seguidos de cada lâmina: a pétala de uma flor não emenda na outra.
    por: usize,
    camada: u32,
    /// Textura ao contrário: o mesmo desenho rende dois.
    espelho: bool,
    ordem: f32,
    balanca: f32,
}

/// Uma flor, um cacho ou uma espiga, com o lugar que é só dela.
struct Flor {
    /// As tiras dela.
    tiras: std::ops::Range<usize>,
    /// Onde ela se prende ao ramo: é em volta daqui que ela se vira.
    preso: Vec3,
    /// Para onde ela olha.
    eixo: Vec3,
}

/// O segmento `a`–`b` fura o triângulo.
fn fura(a: Vec3, b: Vec3, t: [Vec3; 3]) -> bool {
    let (e1, e2, d) = (t[1] - t[0], t[2] - t[0], b - a);
    let h = d.cross(e2);
    let det = e1.dot(h);
    if det.abs() < 1e-12 {
        return false;
    }
    let s = a - t[0];
    let u = s.dot(h) / det;
    let q = s.cross(e1);
    let v = d.dot(q) / det;
    let k = e2.dot(q) / det;
    (0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&k)
}

/// O cartão com `parte` do tamanho, em volta do meio dele: a beirada da textura é vazia.
fn miolo_do(c: [Vec3; 4], parte: f32) -> [Vec3; 4] {
    let m = (c[0] + c[1] + c[2] + c[3]) * 0.25;
    c.map(|p| m + (p - m) * parte)
}

fn cruzam(a: [Vec3; 4], b: [Vec3; 4]) -> bool {
    let tri = |c: [Vec3; 4]| [[c[0], c[1], c[2]], [c[0], c[2], c[3]]];
    let lados = |c: [Vec3; 4]| [0, 1, 2, 3].map(|k| (c[k], c[(k + 1) % 4]));
    let um = |a, b| {
        lados(a)
            .iter()
            .any(|l| tri(b).iter().any(|t| fura(l.0, l.1, *t)))
    };
    um(a, b) || um(b, a)
}

/// Flor maior que isto, m, guarda também o espaço à frente dela: vista de fora, nada a cobre.
const GRANDE: f32 = 0.05;

/// Cartão de flor: meio, normal e os dois meios-lados.
#[derive(Clone, Copy)]
struct Placa {
    meio: Vec3,
    n: Vec3,
    u: Vec3,
    v: Vec3,
    cantos: [Vec3; 4],
}

impl Placa {
    fn de(q: &Pedaco) -> Self {
        let [a, b, c, d] = q.cantos;
        let (u, v) = ((b + c - a - d) * 0.25, (d + c - a - b) * 0.25);
        Self {
            meio: (a + b + c + d) * 0.25,
            n: u.cross(v).normalize_or(Vec3::Y),
            u,
            v,
            cantos: q.cantos,
        }
    }

    /// Os quatro lados, sem a beirada vazia da textura.
    fn beiras(&self) -> [[Vec3; 2]; 4] {
        let k = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| self.meio + (self.u * x + self.v * y) * 0.75);
        [[k[0], k[1]], [k[1], k[2]], [k[2], k[3]], [k[3], k[0]]]
    }

    /// O traço `a`–`b` passa pelo cartão (`parte` dele), levado `sai` metros pela normal.
    fn corta(&self, a: Vec3, b: Vec3, parte: f32, sai: f32) -> bool {
        let (x, y) = (
            (a - self.meio).dot(self.n) - sai,
            (b - self.meio).dot(self.n) - sai,
        );
        if x * y > 0.0 || x == y {
            return false;
        }
        let p = a.lerp(b, x / (x - y)) - self.meio - self.n * sai;
        p.dot(self.u).abs() <= self.u.length_squared() * parte
            && p.dot(self.v).abs() <= self.v.length_squared() * parte
    }
}

/// Uma flor já no lugar.
struct Posta {
    placas: Vec<Placa>,
    tracos: Vec<[Vec3; 2]>,
    meio: Vec3,
    alcance: f32,
    eixo: Vec3,
    grande: bool,
}

/// Com quanta folga se procura lugar.
#[derive(Clone, Copy, PartialEq)]
enum Folga {
    /// O tremor de uma folha perto da outra, o crescimento de quando a copa rareia e, na flor grande, a frente livre.
    Toda,
    /// Não se cruzam, nem quando as duas crescem.
    Pouca,
    /// Só não se cruzam.
    Nenhuma,
}

/// Quanto flor e folha crescem quando a copa começa a rarear.
const CRESCE: f32 = 1.3;

impl Posta {
    fn nova(tiras: &[Tira], eixo: Vec3) -> Self {
        let placas: Vec<Placa> = (tiras.iter().flat_map(|t| &t.pedacos))
            .map(Placa::de)
            .collect();
        let meio = placas.iter().map(|p| p.meio).sum::<Vec3>() / placas.len().max(1) as f32;
        let borda = |p: &Placa| p.meio.distance(meio) + (p.u + p.v).length() * 0.8;
        let alcance = placas.iter().map(borda).fold(0.0, f32::max);
        Self {
            tracos: tiras.iter().flat_map(Tira::tracos).collect(),
            grande: alcance > GRANDE
                && tiras
                    .iter()
                    .any(|t| t.por != t.pedacos.len() || alcance > 0.075),
            placas,
            meio,
            alcance,
            eixo,
        }
    }

    /// O traço atravessa a flor.
    fn cruza(&self, [a, b]: [Vec3; 2]) -> bool {
        self.placas.iter().any(|p| p.corta(a, b, 0.8, 0.0))
    }

    /// Algum dos pontos do traço está logo à frente da flor.
    fn na_frente(&self, a: Vec3, b: Vec3) -> bool {
        [0.0, 0.25, 0.5, 0.75, 1.0].iter().any(|&k| {
            let d = a.lerp(b, k) - self.meio;
            let x = d.dot(self.eixo);
            (0.0..self.alcance * 0.8).contains(&x)
                && (d - self.eixo * x).length() < self.alcance * 0.72
        })
    }
}

impl Tira {
    /// Traços que cobrem a tira, sem a beirada, que na textura é vazia.
    fn tracos(&self) -> impl Iterator<Item = [Vec3; 2]> {
        self.pedacos.iter().flat_map(|q| {
            let [a, b, c, d] = q.cantos;
            let em = move |x: f32, y: f32| a.lerp(b, x).lerp(d.lerp(c, x), y);
            let longo = [0.1, 0.37, 0.63, 0.9].map(|x| [em(x, 0.05), em(x, 0.95)]);
            let cruz = [0.08, 0.5, 0.92].map(|y| [em(0.1, y), em(0.9, y)]);
            longo.into_iter().chain(cruz)
        })
    }

    fn alcance(&self) -> f32 {
        let cantos = self.pedacos.iter().flat_map(|q| q.cantos);
        cantos.fold(0.0, |m, c| m.max(c.distance(self.pe)))
    }

    fn mover(&mut self, m: &Muda) {
        self.pe = m.leva(self.pe);
        for p in &mut self.pedacos {
            p.cantos = p.cantos.map(|c| m.leva(c));
            p.normais = p.normais.map(|n| m.q * n);
        }
    }
}

/// Mudança de lugar: gira e encolhe em volta de `centro` e recua `vai`.
#[derive(Clone, Copy)]
struct Muda {
    centro: Vec3,
    q: Quat,
    tam: f32,
    vai: Vec3,
}

impl Muda {
    fn leva(&self, p: Vec3) -> Vec3 {
        self.centro + self.vai + self.q * (p - self.centro) * self.tam
    }
}

/// Giros a tentar, do menor para o maior, para os seis lados de `d`; o primeiro é nenhum.
fn giros(d: Vec3, angulos: &'static [f32]) -> impl Iterator<Item = Quat> + Clone {
    let u = perpendicular(d);
    let w = d.cross(u);
    let vira = angulos.iter().flat_map(move |&a| {
        (0..6).map(move |k| {
            let v = TAU * k as f32 / 6.0;
            Quat::from_axis_angle((u * v.cos() + w * v.sin()).normalize_or(Vec3::X), a)
        })
    });
    std::iter::once(Quat::IDENTITY).chain(vira)
}

/// Nenhuma flor atravessa outra, e nenhuma folha atravessa uma flor: a flor se vira no ramo; a folha se vira no pé,
/// recua no ramo e, se não bastar, encurta. Só sai a que não tem para onde ir. Quem não cruza nada fica como estava.
fn dar_lugar(tiras: &mut Vec<Tira>, flores: &mut [Flor], galhos: &[Galho]) {
    let mut sai = vec![false; tiras.len()];
    let mut de_flor = vec![false; tiras.len()];
    let mut postas: Vec<Posta> = Vec::with_capacity(flores.len());
    for f in flores.iter() {
        de_flor[f.tiras.clone()].fill(true);
        let eu = Posta::nova(&tiras[f.tiras.clone()], f.eixo);
        let longe = eu.alcance + eu.meio.distance(f.preso) * 2.0;
        let perto: Vec<&Posta> = (postas.iter())
            .filter(|o| o.meio.distance(eu.meio) < longe + o.alcance + eu.alcance)
            .collect();
        // só a flor grande se desvia de galho: o fruto miúdo nasce encostado nele
        let ramos: Vec<[Vec3; 2]> = (galhos.iter().filter(|_| eu.grande))
            .flat_map(|b| b.pontos.windows(2).map(|w| [w[0], w[1]]))
            .filter(|w| w[0].distance(eu.meio) < longe + 0.4)
            .collect();
        let custo = |m: &Muda| {
            let leva = |t: &[Vec3; 2]| t.map(|p| m.leva(p));
            let v: Vec<Placa> = (eu.placas.iter())
                .map(|p| Placa {
                    meio: m.leva(p.meio),
                    n: m.q * p.n,
                    u: m.q * p.u * m.tam,
                    v: m.q * p.v * m.tam,
                    cantos: p.cantos.map(|c| m.leva(c)),
                })
                .collect();
            let meio = m.leva(eu.meio);
            let cruza = perto.iter().any(|o| {
                o.meio.distance(meio) < o.alcance + eu.alcance
                    && (eu.tracos.iter().any(|t| o.cruza(leva(t)))
                        || o.tracos
                            .iter()
                            .any(|t| v.iter().any(|p| p.corta(t[0], t[1], 0.8, 0.0))))
            });
            let fura = ramos
                .iter()
                .filter(|r| v.iter().any(|p| p.corta(r[0], r[1], 0.8, 0.0)));
            u32::from(cruza) * 1000 + fura.count() as u32
        };
        let nada = Muda {
            centro: f.preso,
            q: Quat::IDENTITY,
            tam: 1.0,
            vai: Vec3::ZERO,
        };
        let mut melhor = (custo(&nada), nada);
        'busca: for tam in [1.0, 0.85, 0.7] {
            for sobe in [0.0, 0.3, 0.6] {
                for q in giros(f.eixo, &[0.25, 0.5, 0.8, 1.1]) {
                    if melhor.0 == 0 || (melhor.0 < 1000 && (tam < 1.0 || sobe > 0.0)) {
                        break 'busca;
                    }
                    let vai = f.eixo * (sobe * eu.alcance);
                    let m = Muda {
                        q,
                        tam,
                        vai,
                        ..nada
                    };
                    let c = custo(&m);
                    if c < melhor.0 {
                        melhor = (c, m);
                    }
                }
            }
        }
        if melhor.0 >= 1000 {
            sai[f.tiras.clone()].fill(true);
            continue;
        }
        for t in &mut tiras[f.tiras.clone()] {
            t.mover(&melhor.1);
        }
        postas.push(Posta::nova(&tiras[f.tiras.clone()], melhor.1.q * f.eixo));
    }
    for (k, t) in tiras.iter_mut().enumerate().filter(|(k, _)| !de_flor[*k]) {
        let alcance = t.alcance();
        let perto: Vec<&Posta> = (postas.iter())
            .filter(|f| f.meio.distance(t.pe) < alcance * CRESCE + f.alcance * 1.9 + 0.045)
            .collect();
        if perto.is_empty() {
            continue;
        }
        let pe = t.pe;
        let tracos: Vec<[Vec3; 2]> = t.tracos().collect();
        // a esfera da folha descarta quase toda pétala antes do teste fino
        let miolo =
            tracos.iter().map(|r| (r[0] + r[1]) * 0.5).sum::<Vec3>() / tracos.len().max(1) as f32;
        let raio = (tracos.iter().flatten()).fold(0.0f32, |m, p| m.max(p.distance(miolo)));
        let placas: Vec<(Placa, f32, f32)> = (perto.iter())
            .flat_map(|f| {
                let vao = 0.004 + 0.06 * f.alcance;
                f.placas
                    .iter()
                    .map(move |p| (*p, (p.u + p.v).length(), vao))
            })
            .collect();
        let grandes: Vec<&&Posta> = perto.iter().filter(|f| f.grande).collect();
        let eu: Vec<Placa> = t.pedacos.iter().map(Placa::de).collect();
        let ultima = std::cell::Cell::new(usize::MAX);
        let livre = |m: &Muda, folga: Folga| {
            let (c, r) = (m.leva(miolo), raio * m.tam);
            let novo = m.leva(pe);
            // quando a copa rareia, a folha cresce em volta do pé dela
            let grande = |p: Vec3| novo + (p - novo) * CRESCE;
            let bate = |cresce: f32, parte: f32, so_uma: bool| {
                let onde = |p: Vec3| {
                    let p = m.leva(p);
                    if cresce > 1.0 { grande(p) } else { p }
                };
                let (c, r) = (if cresce > 1.0 { grande(c) } else { c }, r * cresce);
                let uma = |(p, largo, vao): &(Placa, f32, f32)| {
                    let d = c - p.meio;
                    if d.dot(p.n).abs() > r + vao || d.length_squared() > (r + largo + vao).powi(2)
                    {
                        return false;
                    }
                    let fura = tracos.iter().any(|t| {
                        let [a, b] = t.map(onde);
                        p.corta(a, b, parte, 0.0)
                            || !so_uma && (p.corta(a, b, parte, *vao) || p.corta(a, b, parte, -vao))
                    });
                    // a beira da pétala também pode furar o meio da folha
                    fura || eu.iter().any(|f| {
                        let k = m.tam * cresce;
                        let f = Placa {
                            meio: onde(f.meio),
                            n: m.q * f.n,
                            u: m.q * f.u * k,
                            v: m.q * f.v * k,
                            ..*f
                        };
                        p.beiras().iter().any(|l| f.corta(l[0], l[1], 0.85, 0.0))
                    })
                };
                // quem barrou o último jeito costuma barrar o próximo
                if placas.get(ultima.get()).is_some_and(uma) {
                    return true;
                }
                let quem = placas.iter().position(uma);
                quem.inspect(|&k| ultima.set(k)).is_some()
            };
            // a última palavra é a dos cartões como são, não a dos traços
            let encosta = || {
                placas.iter().any(|(p, largo, _)| {
                    c.distance_squared(p.meio) < (r + largo).powi(2)
                        && t.pedacos.iter().any(|q| {
                            let q = miolo_do(q.cantos.map(|c| m.leva(c)), 0.82);
                            cruzam(miolo_do(p.cantos, 0.74), q)
                        })
                })
            };
            let livre = match folga {
                Folga::Nenhuma => !bate(1.0, 0.8, true),
                Folga::Pouca => !bate(1.0, 0.8, true) && !bate(CRESCE, 0.8, true),
                Folga::Toda => {
                    !bate(1.0, 0.95, false)
                        && !bate(CRESCE, 0.8, true)
                        && !grandes.iter().any(|f| {
                            f.meio.distance(c) < f.alcance + r
                                && tracos
                                    .iter()
                                    .any(|t| f.na_frente(m.leva(t[0]), m.leva(t[1])))
                        })
                }
            };
            livre && !encosta()
        };
        let nada = Muda {
            centro: pe,
            q: Quat::IDENTITY,
            tam: 1.0,
            vai: Vec3::ZERO,
        };
        if livre(&nada, Folga::Toda) {
            continue;
        }
        let d = (tracos.iter().map(|r| r[1] - pe).sum::<Vec3>()).normalize_or(Vec3::Y);
        // recuar é ir para trás da flor mais perto, pelo ramo dela
        let tras = (perto.iter())
            .min_by(|a, b| {
                a.meio
                    .distance_squared(pe)
                    .total_cmp(&b.meio.distance_squared(pe))
            })
            .map_or(Vec3::ZERO, |f| -f.eixo);
        let busca = |folga: Folga, tamanhos: &[f32], recuos: &[f32]| {
            tamanhos.iter().find_map(|&tam| {
                recuos.iter().find_map(|&r| {
                    giros(d, &[0.35, 0.8, 1.3, 1.9])
                        .map(|q| Muda {
                            q,
                            tam,
                            vai: tras * r,
                            ..nada
                        })
                        .find(|m| livre(m, folga))
                })
            })
        };
        let m = busca(Folga::Toda, &[1.0], &[0.0])
            .or_else(|| busca(Folga::Pouca, &[1.0, 0.8], &[0.0, 0.025]))
            .or_else(|| livre(&nada, Folga::Nenhuma).then_some(nada))
            .or_else(|| busca(Folga::Nenhuma, &[1.0, 0.8, 0.6], &[0.0, 0.02, 0.045]))
            .or_else(|| busca(Folga::Nenhuma, &[0.45, 0.32], &[0.0, 0.03, 0.06]));
        match m {
            Some(m) => t.mover(&m),
            None => sai[k] = true,
        }
    }
    let mut n = 0;
    tiras.retain(|_| {
        n += 1;
        !sai[n - 1]
    });
}

/// De longe a copa rareia e o que fica cresce: a folha que então cruzaria uma flor que ainda se vê troca de vez
/// com outra, e sai antes. Quantas folhas e flores ficam a cada distância não muda.
fn sair_antes(tiras: &mut [Tira]) {
    /// Crescimentos conferidos, do mais perto ao mais longe.
    const VEZES: [f32; 6] = [1.2, 1.45, 1.75, 2.1, 2.5, 3.0];
    let total = tiras.len() as f32;
    let flor = |t: &Tira| super::e_flor(t.camada as f32);
    let flores: Vec<(Vec3, f32, f32, Vec<Placa>)> = (tiras.iter().enumerate())
        .filter(|(_, t)| flor(t))
        .map(|(k, t)| {
            let placas = t.pedacos.iter().map(Placa::de).collect();
            (t.pe, t.alcance(), k as f32 / total, placas)
        })
        .collect();
    if flores.is_empty() {
        return;
    }
    // até que crescimento ela não encosta em flor nenhuma
    let nota = |t: &Tira| -> usize {
        let alcance = t.alcance();
        let tracos: Vec<[Vec3; 2]> = t.tracos().collect();
        let mut antes = 1.0f32;
        VEZES
            .iter()
            .take_while(|&&g| {
                // a conta de `crescimento` ao contrário: que flores ainda se veem com este tamanho
                let vistas = antes.powf(-1.0 / 0.45);
                antes = g;
                let leva = |p: Vec3, pe: Vec3| pe + (p - pe) * g;
                !flores.iter().any(|(pe, r, ordem, placas)| {
                    *ordem < vistas
                        && pe.distance_squared(t.pe) < ((r + alcance) * g).powi(2)
                        && placas.iter().any(|p| {
                            let p = Placa {
                                meio: leva(p.meio, *pe),
                                u: p.u * g,
                                v: p.v * g,
                                ..*p
                            };
                            (tracos.iter())
                                .any(|&[a, b]| p.corta(leva(a, t.pe), leva(b, t.pe), 0.85, 0.0))
                        })
                })
            })
            .count()
    };
    let folhas: Vec<usize> = (0..tiras.len()).filter(|&k| !flor(&tiras[k])).collect();
    let mut ordem: Vec<(usize, usize)> = folhas
        .iter()
        .map(|&k| (VEZES.len() - nota(&tiras[k]), k))
        .collect();
    ordem.sort_unstable();
    // `folhas[i]` recebe a tira `ordem[i].1`
    let mut velhas: Vec<Tira> = Vec::with_capacity(folhas.len());
    for &(_, k) in &ordem {
        let vazia = Tira {
            pe: Vec3::ZERO,
            pedacos: Vec::new(),
            por: 1,
            camada: 0,
            espelho: false,
            ordem: 0.0,
            balanca: 0.0,
        };
        velhas.push(std::mem::replace(&mut tiras[k], vazia));
    }
    for (&k, t) in folhas.iter().zip(velhas) {
        tiras[k] = t;
    }
}

struct Copa<'a, F> {
    g: &'a mut DetRng,
    dona: F,
    chao: f32,
    alto: f32,
    /// Primeira camada da espécie.
    camada: u32,
    tiras: Vec<Tira>,
    flores: Vec<Flor>,
}

impl<F: Fn(Vec3) -> Option<u32>> Copa<'_, F> {
    /// Pedaços pelos `pontos`, com a largura de cada um; `cara` é para onde a face olha.
    fn lamina(
        &self,
        pontos: &[(Vec3, f32)],
        cara: Vec3,
        u: [f32; 2],
        tom: Vec3,
    ) -> Option<Vec<Pedaco>> {
        let n = pontos.len() - 1;
        let eixo = |k: usize| {
            let (a, b) = (pontos[k.saturating_sub(1)].0, pontos[(k + 1).min(n)].0);
            (b - a).normalize_or(Vec3::Y)
        };
        let lado = |k: usize| eixo(k).cross(cara).normalize_or(perpendicular(eixo(k)));
        let mut pedacos = Vec::with_capacity(n);
        for k in 0..n {
            let ((a, la), (b, lb)) = (pontos[k], pontos[k + 1]);
            let folha = (self.dona)((a + b) * 0.5)?;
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
                u,
                tom,
                folha,
            });
        }
        Some(pedacos)
    }

    /// Junta lâminas de `por` pedaços numa tira só, de pé em `pe`.
    fn juntar(&mut self, pe: Vec3, pedacos: Vec<Pedaco>, por: usize, camada: u32) {
        self.tiras.push(Tira {
            pe,
            pedacos,
            por,
            camada: self.camada + camada,
            espelho: self.g.next_f32() < 0.5,
            ordem: 0.0,
            balanca: quanto_balanca(pe.y - self.chao, self.alto),
        });
    }

    /// As tiras de `ini` em diante são uma flor presa em `preso` e voltada para `eixo`: ganham lugar próprio.
    fn reservar(&mut self, ini: usize, preso: Vec3, eixo: Vec3) {
        if self.tiras.len() > ini {
            self.flores.push(Flor {
                tiras: ini..self.tiras.len(),
                preso,
                eixo: eixo.normalize_or(Vec3::Y),
            });
        }
    }

    /// Tira de uma lâmina só.
    fn tira(&mut self, pontos: &[(Vec3, f32)], cara: Vec3, camada: u32, tom: Vec3) {
        if let Some(v) = self.lamina(pontos, cara, [0.0, 1.0], tom) {
            let por = v.len();
            self.juntar(pontos[0].0, v, por, camada);
        }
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
        self.ramo_virado(None, (pe, dir), (comp, larg), cai, camada, luz);
    }

    /// O mesmo, com a face para `cara` (`None` = deitada para a luz).
    fn ramo_virado(
        &mut self,
        cara: Option<Vec3>,
        (pe, dir): (Vec3, Vec3),
        (comp, larg): (f32, f32),
        cai: f32,
        camada: u32,
        luz: f32,
    ) {
        let mut p = pe;
        let mut d = dir.normalize_or(Vec3::Y);
        let mut pontos = vec![(p, larg)];
        for _ in 0..2 {
            p += d * (comp * 0.5);
            pontos.push((p, larg));
            d = (d - Vec3::Y * cai).normalize_or(d);
        }
        let cara = cara.unwrap_or_else(|| {
            // a folha se deita para a luz, uma mais, outra menos
            let g = &mut *self.g;
            Vec3::Y * 0.75 + Vec3::new(g.normal(), g.normal(), g.normal()) * 0.5
        });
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

/// Monta a copa: as tiras já na ordem em que saem. `desviar` = nenhuma folha atravessa uma flor.
pub(super) fn copa(
    p: &TreeParams,
    galhos: &[Galho],
    (chao, alto): (f32, f32),
    g: &mut DetRng,
    dona: impl Fn(Vec3) -> Option<u32>,
    desviar: bool,
) -> Vec<Tira> {
    let mut c = Copa {
        g,
        dona,
        chao,
        alto,
        camada: CAMADA_ARBUSTOS + indice(p.especie) * arbustos::POR_ESPECIE,
        tiras: Vec::new(),
        flores: Vec::new(),
    };
    let (vico, floracao) = (p.vico.clamp(0.1, 1.0), p.floracao.clamp(0.0, 1.0));
    match p.especie {
        TreeSpecies::Samambaia => samambaia(&mut c, galhos, vico),
        TreeSpecies::Azaleia => azaleia(&mut c, galhos, vico, floracao, p.seed),
        TreeSpecies::Lavanda => lavanda(&mut c, galhos, vico, floracao),
        TreeSpecies::Cotoneaster => cotoneaster(&mut c, galhos, vico, floracao),
        TreeSpecies::Buxo => buxo(&mut c, galhos, vico, floracao),
        TreeSpecies::AlecrimDoCampo => alecrim(&mut c, galhos, vico, floracao),
        TreeSpecies::Hibisco => hibisco(&mut c, galhos, vico, floracao, p.seed),
        TreeSpecies::Sabugueiro => sabugueiro(&mut c, galhos, vico, floracao),
        TreeSpecies::Bambu => bambu(&mut c, galhos, vico),
        _ => aveleira(&mut c, galhos, vico, floracao),
    }
    let mut tiras = c.tiras;
    if desviar {
        dar_lugar(&mut tiras, &mut c.flores, galhos);
    }
    for k in (1..tiras.len()).rev() {
        tiras.swap(k, g.below(k as u32 + 1) as usize);
    }
    if desviar {
        sair_antes(&mut tiras);
    }
    let n = tiras.len() as f32;
    for (k, t) in tiras.iter_mut().enumerate() {
        t.ordem = k as f32 / n;
    }
    tiras
}

fn samambaia<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32) {
    for b in galhos.iter().filter(|b| !enrolada(b.segs.len())) {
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
            let ini = c.tiras.len();
            for k in 0..3 {
                let a = giro + k as f32 * TAU / 3.0;
                let fora = u * a.cos() + w * a.sin();
                let tam = c.g.range_f32(0.075, 0.098);
                let tom = cor * c.g.range_f32(0.82, 1.15);
                let centro = fim + cara * 0.055 + fora * 0.03;
                c.flor(centro, cara + fora * 0.75, tam, tom);
            }
            c.reservar(ini, fim, cara);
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
            let ini = c.tiras.len();
            c.tira(
                &[(fim, tam), (fim - Vec3::Y * tam, tam)],
                cara,
                arbustos::POR_ESPECIE - 1,
                tom,
            );
            c.reservar(ini, fim, -Vec3::Y);
        }
    }
}

/// Direção à volta de `d`, `a` rad em torno dele.
fn em_volta(d: Vec3, a: f32) -> Vec3 {
    let u = perpendicular(d);
    u * a.cos() + d.cross(u) * a.sin()
}

/// Fim de um galho, a direção dele ali e se nada continua dali.
fn pontas(galhos: &[Galho]) -> Vec<(Vec3, Vec3, bool)> {
    let bits = |v: Vec3| v.to_array().map(f32::to_bits);
    let pes: std::collections::BTreeSet<[u32; 3]> =
        galhos.iter().map(|b| bits(b.pontos[0])).collect();
    (galhos.iter())
        .map(|b| {
            let n = b.pontos.len();
            let fim = b.pontos[n - 1];
            let d = (fim - b.pontos[n - 2]).normalize_or(Vec3::Y);
            (fim, d, !pes.contains(&bits(fim)))
        })
        .collect()
}

/// Ramos ao longo de um galho.
struct AoLongo {
    /// Distância média entre um e outro, m.
    passo: f32,
    comp: (f32, f32),
    /// Largura, fração do comprimento.
    larg: f32,
    cai: f32,
    /// Quanto o ramo se abre do galho.
    abre: f32,
    /// Folha miúda: os ramos se viram para fora da copa, em roseta. De perfil virariam riscos.
    roseta: bool,
}

impl<F: Fn(Vec3) -> Option<u32>> Copa<'_, F> {
    fn luz(&self, p: Vec3, baixo: f32) -> f32 {
        baixo + (1.04 - baixo) * ((p.y - self.chao) / self.alto.max(0.1)).clamp(0.0, 1.0)
    }

    /// Veste o galho de `de` a `ate` (frações dele).
    fn vestir(&mut self, b: &Galho, (de, ate): (f32, f32), vigor: f32, r: &AoLongo) {
        let n = b.pontos.len() - 1;
        let mut volta = self.g.range_f32(0.0, TAU);
        for k in 0..n {
            let (a, z) = (b.pontos[k], b.pontos[k + 1]);
            let d = (z - a).normalize_or(Vec3::Y);
            let quantos = (a.distance(z) / r.passo * vigor + self.g.next_f32()) as u32;
            for _ in 0..quantos {
                let q = self.g.next_f32();
                let t = (k as f32 + q) / n as f32;
                volta += 2.399_963;
                if !(de..=ate).contains(&t) {
                    continue;
                }
                let pe = a.lerp(z, q);
                let sobe = Vec3::Y * self.g.range_f32(-0.1, 0.3);
                let dir =
                    d * 0.7 + em_volta(d, volta) * (r.abre * self.g.range_f32(0.6, 1.1)) + sobe;
                let comp = self.g.range_f32(r.comp.0, r.comp.1);
                let camada = self.g.below(2);
                let luz = self.luz(pe, 0.64);
                let cara = r.roseta.then(|| {
                    let g = &mut *self.g;
                    em_volta(d, volta)
                        + Vec3::Y * 0.35
                        + Vec3::new(g.normal(), g.normal(), g.normal()) * 0.25
                });
                self.ramo_virado(cara, (pe, dir), (comp, comp * r.larg), r.cai, camada, luz);
            }
        }
    }

    /// Buquê de `n` ramos na ponta.
    fn buque(&mut self, (fim, d): (Vec3, Vec3), n: u32, r: &AoLongo, baixo: f32) {
        let giro = self.g.range_f32(0.0, TAU);
        for k in 0..n {
            let fora = em_volta(d, giro + k as f32 * 2.399_963);
            let abre = r.abre * (0.2 + 0.8 * k as f32 / n as f32);
            let comp = self.g.range_f32(r.comp.0, r.comp.1);
            let camada = self.g.below(2);
            let luz = self.luz(fim, baixo);
            let pe = fim - d * (0.12 * comp);
            let (dir, cara) = if r.roseta {
                let g = &mut *self.g;
                let acaso = Vec3::new(g.normal(), g.normal(), g.normal()) * 0.22;
                (d * 0.3 + fora * (0.55 + 0.45 * abre), Some(d + acaso))
            } else {
                (d + fora * abre, None)
            };
            self.ramo_virado(cara, (pe, dir), (comp, comp * r.larg), r.cai, camada, luz);
        }
    }
}

const FLOR: u32 = arbustos::POR_ESPECIE - 1;

fn lavanda<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32, flor: f32) {
    let r = AoLongo {
        passo: 0.017,
        comp: (0.07, 0.105),
        larg: 0.72,
        cai: 0.1,
        abre: 0.75,
        roseta: false,
    };
    for b in galhos {
        let com_espiga = b.segs.len() > 3;
        let ate = if com_espiga { 0.6 } else { 1.0 };
        c.vestir(b, (0.12, ate), 0.45 + 0.55 * vico, &r);
        let n = b.pontos.len();
        let (fim, antes) = (b.pontos[n - 1], b.pontos[n - 2]);
        let d = (fim - antes).normalize_or(Vec3::Y);
        if !com_espiga {
            c.buque((fim, d), 3, &r, 0.7);
        } else if c.g.next_f32() >= 0.15 + 1.5 * flor {
            // ainda em botão: a haste acaba em folha
            c.buque((fim, d), 1, &r, 0.9);
        } else {
            let alto = c.g.range_f32(0.052, 0.082);
            let tom = Vec3::new(0.115, 0.082, 0.19) * c.g.range_f32(0.75, 1.2);
            let giro = c.g.range_f32(0.0, TAU);
            let pe = fim - d * 0.008;
            let pontos = [(pe, alto * 0.36), (pe + d * alto, alto * 0.36)];
            // duas lâminas em cruz: a espiga é roliça de qualquer lado
            let duas: Option<Vec<Pedaco>> = [0.0, TAU / 4.0]
                .iter()
                .map(|a| {
                    Some(
                        c.lamina(&pontos, em_volta(d, giro + a), [0.0, 1.0], tom)?
                            .remove(0),
                    )
                })
                .collect();
            if let Some(v) = duas {
                let ini = c.tiras.len();
                c.juntar(pe, v, 1, FLOR);
                c.reservar(ini, pe, d);
            }
        }
    }
}

fn cotoneaster<F: Fn(Vec3) -> Option<u32>>(
    c: &mut Copa<F>,
    galhos: &[Galho],
    vico: f32,
    flor: f32,
) {
    let r = AoLongo {
        passo: 0.026,
        comp: (0.05, 0.075),
        larg: 0.8,
        cai: 0.12,
        abre: 0.6,
        roseta: false,
    };
    for (b, (fim, d, _)) in galhos.iter().zip(pontas(galhos)) {
        let vigor = c.g.range_f32(0.6, 1.2) * (0.35 + 0.65 * vico);
        let de = if b.ordem == 0 { 0.22 } else { 0.05 };
        c.vestir(b, (de, 1.0), vigor, &r);
        c.buque((fim, d), 1, &r, 0.7);
        if b.ordem == 0 {
            continue;
        }
        for q in &b.pontos[1..] {
            if c.g.next_f32() < flor * 0.62 {
                let cara = Vec3::Y + em_volta(Vec3::Y, c.g.range_f32(0.0, TAU)) * 0.5;
                let tam = c.g.range_f32(0.026, 0.037);
                let tom = Vec3::new(0.2, 0.12, 0.12) * c.g.range_f32(0.8, 1.15);
                let ini = c.tiras.len();
                c.flor(*q + Vec3::Y * 0.011, cara, tam, tom);
                c.reservar(ini, *q, cara);
            }
        }
    }
}

fn buxo<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32, flor: f32) {
    let r = AoLongo {
        passo: 0.05,
        comp: (0.058, 0.085),
        larg: 0.85,
        cai: 0.12,
        abre: 0.95,
        roseta: true,
    };
    for (b, (fim, d, ponta)) in galhos.iter().zip(pontas(galhos)) {
        if b.ordem >= 2 {
            c.vestir(b, (0.2, 1.0), 0.7 * vico, &r);
        }
        if !ponta {
            continue;
        }
        let n = 4 + (3.4 * vico * c.g.range_f32(0.5, 1.0)) as u32;
        c.buque((fim, d), n, &r, 0.58);
        // brotação nova, verde-clara, mais em cima
        let alto = c.luz(fim, 0.0);
        if c.g.next_f32() < flor * 0.75 * alto {
            let tom = Vec3::new(0.1, 0.17, 0.035) * c.g.range_f32(0.8, 1.15);
            let comp = c.g.range_f32(0.045, 0.062);
            let cara = em_volta(d, c.g.range_f32(0.0, TAU));
            let pe = fim + d * 0.02;
            c.tira(
                &[(pe, comp * 0.8), (pe + d * comp, comp * 0.8)],
                cara,
                FLOR,
                tom,
            );
        }
    }
}

fn alecrim<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32, flor: f32) {
    let r = AoLongo {
        passo: 0.027,
        comp: (0.06, 0.095),
        larg: 0.7,
        cai: 0.1,
        abre: 0.6,
        roseta: false,
    };
    for (b, (fim, d, ponta)) in galhos.iter().zip(pontas(galhos)) {
        if b.ordem == 0 {
            continue;
        }
        // uns galhos secaram: ficam só a vara e um pouco de folha
        let seco = c.g.next_f32() < 0.12 + 0.35 * (1.0 - vico);
        let vigor = c.g.range_f32(0.5, 1.15) * if seco { 0.15 } else { 0.4 + 0.6 * vico };
        c.vestir(b, (if b.ordem == 1 { 0.45 } else { 0.1 }, 1.0), vigor, &r);
        if !ponta || seco {
            continue;
        }
        c.buque((fim, d), 2, &r, 0.66);
        if c.g.next_f32() < flor * 0.9 {
            let comp = c.g.range_f32(0.06, 0.095);
            let tom = Vec3::splat(0.17) * c.g.range_f32(0.8, 1.2);
            let cara = em_volta(d, c.g.range_f32(0.0, TAU));
            let pe = fim - d * 0.02;
            let ini = c.tiras.len();
            c.tira(
                &[(pe, comp * 0.75), (pe + d * comp, comp * 0.75)],
                cara,
                FLOR,
                tom,
            );
            c.reservar(ini, pe, d);
        }
    }
}

fn hibisco<F: Fn(Vec3) -> Option<u32>>(
    c: &mut Copa<F>,
    galhos: &[Galho],
    vico: f32,
    flor: f32,
    seed: u64,
) {
    let r = AoLongo {
        passo: 0.1,
        comp: (0.15, 0.21),
        larg: 0.95,
        cai: 0.32,
        abre: 0.95,
        roseta: false,
    };
    // a cor é do pé inteiro
    let matiz = DetRng::new(seed ^ 0xF10A).next_f32();
    let cor = if matiz < 0.5 {
        Vec3::new(0.27, 0.011, 0.017)
    } else if matiz < 0.75 {
        Vec3::new(0.3, 0.06, 0.12)
    } else if matiz < 0.9 {
        Vec3::new(0.34, 0.17, 0.02)
    } else {
        Vec3::new(0.3, 0.28, 0.25)
    };
    for (b, (fim, d, ponta)) in galhos.iter().zip(pontas(galhos)) {
        if b.ordem >= 2 {
            c.vestir(b, (0.15, 1.0), c_vigor(vico), &r);
        }
        if !ponta {
            continue;
        }
        let n = 2 + (2.4 * vico * c.g.range_f32(0.6, 1.0)) as u32;
        c.buque((fim, d), n, &r, 0.6);
        if c.g.next_f32() < flor * 0.42 {
            // a flor olha para fora e um pouco para cima
            let lado = em_volta(d, c.g.range_f32(0.0, TAU)) * 0.6;
            let cara = (d + lado + Vec3::Y * 0.25).normalize_or(d);
            let tam = c.g.range_f32(0.06, 0.076);
            let centro = fim + cara * 0.045;
            let giro = c.g.range_f32(0.0, TAU);
            let tom = cor * c.g.range_f32(0.85, 1.12);
            let mut flor = Vec::new();
            for k in 0..5 {
                let fora = em_volta(cara, giro + k as f32 * TAU / 5.0);
                let larg = tam * 1.02;
                // sobe em funil e a beirada vira para trás
                let pontos = [
                    (centro, larg),
                    (centro + (cara * 0.42 + fora * 0.42) * tam, larg),
                    (centro + (cara * 0.4 + fora * 1.02) * tam, larg),
                ];
                flor.extend(
                    c.lamina(&pontos, cara, [0.0, arbustos::PETALA], tom)
                        .into_iter()
                        .flatten(),
                );
            }
            let cai = (cara - Vec3::Y * 0.25).normalize_or(cara);
            let meio = centro + cara * (tam * 0.6);
            let coluna = [
                (centro, 0.022),
                (meio, 0.022),
                (meio + cai * (tam * 0.6), 0.022),
            ];
            let ouro = Vec3::new(0.3, 0.24, 0.2);
            let faixa = [arbustos::PETALA, 1.0];
            flor.extend(
                c.lamina(&coluna, em_volta(cara, giro), faixa, ouro)
                    .into_iter()
                    .flatten(),
            );
            if flor.len() == 12 {
                let ini = c.tiras.len();
                c.juntar(centro, flor, 2, FLOR);
                c.reservar(ini, fim, cara);
            }
        }
    }
}

/// Quanto de folha há ao longo dos galhos finos.
fn c_vigor(vico: f32) -> f32 {
    0.35 + 0.65 * vico
}

fn sabugueiro<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32, flor: f32) {
    let r = AoLongo {
        passo: 0.15,
        comp: (0.2, 0.29),
        larg: 0.95,
        cai: 0.4,
        abre: 1.0,
        roseta: false,
    };
    for (b, (fim, d, _)) in galhos.iter().zip(pontas(galhos)) {
        let vigor = c.g.range_f32(0.5, 1.25) * c_vigor(vico);
        c.vestir(b, (if b.ordem == 0 { 0.3 } else { 0.1 }, 1.0), vigor, &r);
        c.buque((fim, d), 1 + u32::from(b.ordem < 2), &r, 0.66);
        let alto = c.luz(fim, 0.0);
        if b.ordem > 0 && c.g.next_f32() < flor * 1.5 * (alto - 0.25).max(0.0) {
            let cara = Vec3::Y + d * 0.45;
            let tam = c.g.range_f32(0.12, 0.19);
            let tom = Vec3::splat(0.225) * c.g.range_f32(0.85, 1.12);
            let sobe = c.g.range_f32(0.05, 0.09);
            let ini = c.tiras.len();
            c.flor(fim + Vec3::Y * sobe, cara, tam, tom);
            c.reservar(ini, fim, cara);
        }
    }
}

fn bambu<F: Fn(Vec3) -> Option<u32>>(c: &mut Copa<F>, galhos: &[Galho], vico: f32) {
    let r = AoLongo {
        passo: 0.12,
        comp: (0.17, 0.26),
        larg: 0.85,
        cai: 0.5,
        abre: 0.7,
        roseta: false,
    };
    for (b, (fim, d, _)) in galhos.iter().zip(pontas(galhos)) {
        if b.ordem == 0 {
            c.buque((fim, d), 2, &r, 0.8);
            continue;
        }
        let vigor = c.g.range_f32(0.55, 1.3) * c_vigor(vico);
        c.vestir(b, (0.3, 1.0), vigor, &r);
        c.buque((fim, d), 2, &r, 0.72);
        if c.g.next_f32() < 0.05 + 0.2 * (1.0 - vico) {
            let comp = c.g.range_f32(0.15, 0.21);
            let baixo = (d - Vec3::Y * 1.2).normalize_or(-Vec3::Y);
            let tom = Vec3::new(0.2, 0.18, 0.12) * c.g.range_f32(0.8, 1.15);
            let cara = em_volta(baixo, c.g.range_f32(0.0, TAU));
            let meio = b.pontos[1];
            c.tira(
                &[(meio, comp * 0.8), (meio + baixo * comp, comp * 0.8)],
                cara,
                FLOR,
                tom,
            );
        }
    }
}

/// As tiras que saem depois de `corte`, no `nivel` da copa. `poses` = onde começam as poses das folhas.
pub(super) fn malha(tiras: &[Tira], corte: f32, nivel: usize, poses: u32) -> Arc<VisualMesh> {
    let mut m = Massa::default();
    for t in tiras.iter().take_while(|t| t.ordem < corte) {
        let laminas = t.pedacos.chunks(t.por);
        for juntos in laminas.flat_map(|l| l.chunks(JUNTA[nivel])) {
            let (Some(a), Some(b)) = (juntos.first(), juntos.last()) else {
                continue;
            };
            let q = Pedaco {
                cantos: [a.cantos[0], a.cantos[1], b.cantos[2], b.cantos[3]],
                normais: [a.normais[0], a.normais[1], b.normais[2], b.normais[3]],
                v: [a.v[0], b.v[1]],
                u: a.u,
                tom: a.tom,
                folha: juntos[juntos.len() / 2].folha,
            };
            let base = m.v.len() as u32;
            for (k, (x, y)) in [(0.0, 0), (1.0, 0), (1.0, 1), (0.0, 1)]
                .into_iter()
                .enumerate()
            {
                let x = if t.espelho { 1.0 - x } else { x };
                let u = q.u[0] + (q.u[1] - q.u[0]) * x;
                m.v.push(VisualVertex {
                    position: q.cantos[k].to_array(),
                    normal: q.normais[k].to_array(),
                    local: t.pe.to_array(),
                    color: [q.tom.x, q.tom.y, q.tom.z, t.balanca],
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

#[cfg(test)]
pub(super) mod prova {
    use super::*;

    /// (flores, folhas, folhas que cruzam alguma flor) no nível `nivel`, com tudo `cresce` vezes maior em volta
    /// do pé, como o shader faz quando a copa rareia até `corte`.
    pub fn contar(tiras: &[Tira], nivel: usize, corte: f32, cresce: f32) -> (usize, usize, usize) {
        let e_flor = |t: &Tira| super::super::e_flor(t.camada as f32);
        let quadros = |t: &Tira, parte: f32| -> Vec<[Vec3; 4]> {
            let l = t.pedacos.chunks(t.por).flat_map(|l| l.chunks(JUNTA[nivel]));
            l.map(|v| {
                let (a, b) = (&v[0], &v[v.len() - 1]);
                let c = [a.cantos[0], a.cantos[1], b.cantos[2], b.cantos[3]];
                miolo_do(c.map(|p| t.pe + (p - t.pe) * cresce), parte)
            })
            .collect()
        };
        let vistas = || tiras.iter().filter(|t| t.ordem < corte);
        let flores: Vec<(Vec3, f32, Vec<[Vec3; 4]>)> = vistas()
            .filter(|t| e_flor(t))
            .map(|t| (t.pe, t.alcance() * cresce, quadros(t, 0.72)))
            .collect();
        let folhas: Vec<&Tira> = vistas().filter(|t| !e_flor(t)).collect();
        let n = (folhas.iter())
            .filter(|t| {
                let (alcance, q) = (t.alcance() * cresce, quadros(t, 0.8));
                (flores.iter())
                    .filter(|f| f.0.distance(t.pe) < f.1 + alcance)
                    .any(|f| f.2.iter().any(|a| q.iter().any(|b| cruzam(*a, *b))))
            })
            .count();
        (flores.len(), folhas.len(), n)
    }
}
