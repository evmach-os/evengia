//! Construções do `Sim`: a geometria das peças fica na GPU no repouso, em lotes, e cada quadro
//! leva uma pose por peça. Nada é remontado quando só as peças se mexem.

use super::fora::{Fora, Veste};
use super::{
    Ctx, DETALHE_PECAS, Oficina, PECA_INTEIRA_MIN, Saida, ajustar, chave_texto, desvio_max, fnv,
    geo_da_peca, pano, vertices_neutros,
};
use crate::extract::geometria::Geo;
use crate::scene::{
    Finish, Juntas, MaterialState, Pose, VisualMaterial, VisualMesh, VisualMeshKind, VisualVertex,
};
use generators::construcao::{FormaPeca, TipoPeca};
use glam::{Quat, Vec3};
use rayon::prelude::*;
use sim_core::Aabb;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;
use world::build::PecaViva;
use world::quadro::PecasQuadro;

/// Ordens diferentes entre peças seguidas (primo com as fiadas usuais).
const ORDENS: usize = 5;

/// Uma construção que dorme não se mexe; a aparência (molhado, calor) é conferida a cada tantos
/// quadros.
const CONFERE_DORMINDO: u32 = 20;

/// Peças por lote (descarte e nível de detalhe por lote).
const LOTE: usize = 512;

struct Lote {
    pecas: Range<usize>,
    /// Fina e grossa (caixas).
    malhas: [Arc<VisualMesh>; 2],
}

struct Geometria {
    lotes: Vec<Lote>,
    /// Variação de tom; `None` = sem malha própria (lona).
    tons: Vec<Option<f32>>,
}

/// Estado de uma peça no quadro.
#[derive(Clone, Copy)]
struct Estado {
    pose: Pose,
    inteira: bool,
    centro: Vec3,
}

#[derive(Default)]
struct Construcao {
    chave: u64,
    geo: Option<Arc<Geometria>>,
    rots: Vec<Quat>,
    assinatura: Option<u64>,
    estados: Vec<Estado>,
    /// Caixa de cada lote (`None` = nenhuma peça inteira).
    limites: Vec<Option<Aabb>>,
    /// Revisão das peças de onde saiu a chave da forma.
    revisao: u64,
    forma: u64,
    /// Quadros desde a última conferência com a construção dormindo.
    dormindo_ha: u32,
    /// Aparência entregue a quem desenha fora do `Sim`.
    vestes: Option<Arc<Vec<Veste>>>,
    /// Lonas: assinatura da pose e a malha.
    panos: BTreeMap<usize, (u64, Arc<VisualMesh>)>,
}

#[derive(Default)]
pub(super) struct Construcoes {
    ativas: BTreeMap<String, Construcao>,
    oficina: Oficina<Geometria>,
}

/// Forma das peças: muda só quando a construção é refeita, não quando perde partículas.
fn chave_das_pecas(pecas: &[PecaViva]) -> u64 {
    let mut h = 0xc0de_0000_0000_0001u64;
    fnv(&mut h, pecas.len() as u64);
    for p in pecas {
        fnv(&mut h, u64::from(p.visual.semente));
        for v in [p.visual.centro.x, p.visual.centro.y, p.visual.centro.z] {
            fnv(&mut h, u64::from(v.to_bits()));
        }
        fnv(&mut h, p.repouso.len() as u64);
    }
    h
}

fn e_pano(p: &PecaViva) -> Option<(u32, u32)> {
    match (p.visual.tipo, p.visual.forma) {
        (TipoPeca::Lona, FormaPeca::Pano { nx, nz, .. }) => Some((nx, nz)),
        _ => None,
    }
}

/// Caixa que envolve a geometria de uma peça: o nível de longe.
fn caixa_simples(g: &Geo) -> (Vec<Vec3>, Vec<Vec3>, Vec<u32>) {
    let mut b = Aabb::EMPTY;
    for p in &g.p {
        b.grow(*p);
    }
    let (c, m) = ((b.min + b.max) * 0.5, (b.max - b.min) * 0.5);
    let (mut p, mut n, mut t) = (Vec::new(), Vec::new(), Vec::new());
    for eixo in 0..3 {
        for sinal in [1.0f32, -1.0] {
            let mut normal = Vec3::ZERO;
            normal[eixo] = sinal;
            let mut u = Vec3::ZERO;
            u[(eixo + 1) % 3] = 1.0;
            let v = normal.cross(u);
            let base = p.len() as u32;
            for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                p.push(c + (normal + u * a + v * b) * m);
                n.push(normal);
            }
            t.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    (p, n, t)
}

fn montar(pecas: &[PecaViva], raios: &[f32]) -> Geometria {
    // geometria no mundo (repouso) e caixa simples de cada peça
    let feitas: Vec<Option<(Geo, Geo, f32)>> = pecas
        .par_iter()
        .zip(raios)
        .map(|(p, &raio)| {
            let v = &p.visual;
            if e_pano(p).is_some() {
                return None;
            }
            let inv = v.rotacao.inverse();
            let fisico = |meia: Vec3| -> Vec3 {
                p.repouso.iter().fold(meia, |h, r| {
                    h.max((inv * (*r - v.centro)).abs() + Vec3::splat(raio))
                })
            };
            let (geo, tom) = geo_da_peca(v, &p.material, &fisico)?;
            let (cp, cn, ct) = caixa_simples(&geo);
            // o rejunte é desenhado pela distância às bordas, que a caixa simples não tem
            let fin = match geo.f.first() {
                Some(Finish::Alvenaria) | None => Finish::Tijolo,
                Some(f) => *f,
            };
            let simples = Geo {
                l: cp.clone(),
                f: vec![fin; cp.len()],
                p: cp,
                n: cn,
                t: ct,
            };
            let mut a = Geo::default();
            a.juntar(&geo, v.rotacao, v.centro);
            let mut b = Geo::default();
            b.juntar(&simples, v.rotacao, v.centro);
            Some((a, b, tom))
        })
        .collect();
    let faixas: Vec<Range<usize>> = (0..pecas.len())
        .step_by(LOTE)
        .map(|i| i..(i + LOTE).min(pecas.len()))
        .collect();
    let lotes = faixas
        .into_par_iter()
        .map(|faixa| {
            let malha = |qual: fn(&(Geo, Geo, f32)) -> &Geo| {
                let mut v: Vec<VisualVertex> = Vec::new();
                let (mut j, mut t) = (Vec::new(), Vec::new());
                for (k, f) in feitas[faixa.clone()].iter().enumerate() {
                    let Some(g) = f.as_ref().map(qual) else {
                        continue;
                    };
                    let base = v.len() as u32;
                    v.extend(vertices_neutros(g));
                    j.resize(v.len(), Juntas::uma(k as u16));
                    t.extend(g.t.iter().map(|i| i + base));
                }
                Arc::new(VisualMesh::nova(VisualMeshKind::Peca, v, j, t))
            };
            Lote {
                malhas: [malha(|f| &f.0), malha(|f| &f.1)],
                pecas: faixa,
            }
        })
        .collect();
    Geometria {
        lotes,
        tons: feitas.iter().map(|f| f.as_ref().map(|f| f.2)).collect(),
    }
}

/// Assinatura do quadro: posição e aparência das peças.
fn assinar(c: &Ctx<'_>, pecas: &[PecaViva]) -> u64 {
    // por blocos de peças, em paralelo, combinados em ordem
    let partes: Vec<u64> = pecas
        .par_chunks(256)
        .map(|ps| {
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for p in ps {
                let mut cor = None;
                for &i in &p.particulas {
                    if i != u32::MAX && c.viva(i) {
                        let q = c.pos(i);
                        fnv(&mut h, u64::from(i));
                        fnv(&mut h, u64::from(q.x.to_bits()));
                        fnv(&mut h, u64::from(q.y.to_bits()));
                        fnv(&mut h, u64::from(q.z.to_bits()));
                        cor.get_or_insert(i);
                    } else {
                        fnv(&mut h, u64::MAX);
                    }
                }
                if let Some(i) = cor {
                    fnv(&mut h, c.resumo_aparencia(i));
                }
            }
            h
        })
        .collect();
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    for p in partes {
        fnv(&mut h, p);
    }
    h
}

/// Pose da peça pelas partículas vivas dela. Sem [`PECA_INTEIRA_MIN`] dos pontos, ou deformada,
/// não é inteira e some (o pedaço aparece pela superfície reconstruída).
fn estado_da_peca(
    c: &Ctx<'_>,
    p: &PecaViva,
    tom: Option<f32>,
    rot: &mut Quat,
    (ids, rep, agora): &mut (Vec<u32>, Vec<Vec3>, Vec<Vec3>),
) -> Estado {
    let some = Estado {
        pose: Pose::escondida(),
        inteira: false,
        centro: Vec3::NAN,
    };
    ids.clear();
    rep.clear();
    agora.clear();
    for (&i, r) in p.particulas.iter().zip(&p.repouso) {
        if i != u32::MAX && c.viva(i) {
            ids.push(i);
            rep.push(*r);
            agora.push(c.pos(i));
        }
    }
    if ids.is_empty() || (ids.len() as f32) < PECA_INTEIRA_MIN * p.particulas.len() as f32 {
        return some;
    }
    let Some(tom) = tom else {
        // lona: precisa de todos os pontos
        return Estado {
            inteira: e_pano(p).is_some() && ids.len() == p.particulas.len(),
            centro: agora[0],
            ..some
        };
    };
    let c0 = rep.iter().copied().sum::<Vec3>() / rep.len() as f32;
    rep.iter_mut().for_each(|r| *r -= c0);
    let (c1, r, desvio) = ajustar(rep, agora, *rot);
    if desvio > desvio_max(c.raio(ids[0])) {
        return some;
    }
    *rot = r;
    Estado {
        pose: c.vestir(Pose::rigida(r, c1 - r * c0), ids[0], tom),
        inteira: true,
        centro: c1,
    }
}

impl Construcoes {
    /// (faltam, prontas).
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.oficina.em_andamento(), self.oficina.feitas())
    }

    fn guardar(&mut self, esperar: bool) {
        for (k, sig, g) in self.oficina.colher(esperar) {
            if let Some((_, v)) = self.ativas.iter_mut().find(|(id, _)| chave_texto(id) == k) {
                v.chave = sig;
                v.rots = vec![Quat::IDENTITY; g.tons.len()];
                v.geo = Some(Arc::new(g));
                v.assinatura = None;
                v.panos.clear();
            }
        }
    }

    /// `lista`: id e peças das construções a desenhar. As que acabaram de sair do `Sim` continuam aqui, como
    /// estavam, até `fora` ter a malha delas; e as que entraram ficam por conta de `fora` até a geometria
    /// daqui chegar.
    pub(super) fn extrair(
        &mut self,
        c: &Ctx<'_>,
        s: &mut Saida<'_>,
        lista: &[(String, Arc<PecasQuadro>, bool)],
        fora: &mut Fora,
    ) {
        self.guardar(false);
        let vistas: BTreeSet<&String> = lista.iter().map(|(id, ..)| id).collect();
        self.ativas.retain(|k, v| {
            if vistas.contains(k) {
                return true;
            }
            if v.vestes.is_none() && v.estados.iter().any(|e| e.inteira) {
                let vestes = Arc::new(v.estados.iter().map(|e| veste(&e.pose)).collect());
                v.vestes = Some(Arc::clone(&vestes));
                fora.vestir(k, vestes);
            }
            let espera =
                !c.esperar && c.q.fora.contains_key(k) && v.geo.is_some() && !fora.pronta(k);
            if espera {
                desenhar_parada(v, c, s);
            }
            espera
        });
        for (id, ..) in lista.iter() {
            if let Some(v) = self.ativas.get_mut(id) {
                v.vestes = None;
            }
        }
        for (id, pecas, dorme) in lista {
            let v = self.ativas.entry(id.clone()).or_default();
            if v.revisao != pecas.revisao || v.forma == 0 {
                v.revisao = pecas.revisao;
                v.forma = chave_das_pecas(&pecas.pecas);
                v.assinatura = None;
            }
            let chave = v.forma;
            v.dormindo_ha = if *dorme { v.dormindo_ha + 1 } else { 0 };
            if v.chave != chave {
                let raios: Vec<f32> = pecas
                    .pecas
                    .iter()
                    .map(|p| {
                        p.particulas
                            .iter()
                            .find(|&&i| i != u32::MAX && c.viva(i))
                            .map_or(0.0, |&i| c.raio(i))
                    })
                    .collect();
                let copia = pecas.clone();
                self.oficina
                    .pedir(chave_texto(id), chave, move || montar(&copia.pecas, &raios));
            }
        }
        if c.esperar {
            self.guardar(true);
        }
        for (id, pecas, _) in lista {
            if let Some(v) = self.ativas.get_mut(id) {
                desenhar(v, c, s, &pecas.pecas);
                // sem isto a casa apareceria pelas partículas, derretida, até a geometria chegar
                if v.geo.is_none() && fora.segurar(id) {
                    for &i in pecas.pecas.iter().flat_map(|p| &p.particulas) {
                        if i != u32::MAX {
                            s.cobrir(c, i);
                        }
                    }
                }
            }
        }
    }
}

fn caixa_do_lote(l: &Lote, estados: &[Estado], pecas: &[PecaViva]) -> Option<Aabb> {
    let estados = &estados[l.pecas.clone()];
    let mut b = Aabb::EMPTY;
    let mut raio = 0.0f32;
    for (e, p) in estados.iter().zip(&pecas[l.pecas.clone()]) {
        if e.inteira {
            b.grow(e.centro);
            raio = raio.max(
                p.repouso
                    .iter()
                    .fold(0.0, |r: f32, q| r.max(q.distance_squared(p.visual.centro))),
            );
        }
    }
    if b.min.x > b.max.x {
        return None;
    }
    let folga = Vec3::splat(raio.sqrt() + 0.15);
    Some(Aabb::new(b.min - folga, b.max + folga))
}

fn desenhar(v: &mut Construcao, c: &Ctx<'_>, s: &mut Saida<'_>, pecas: &[PecaViva]) {
    let Some(geo) = v.geo.clone().filter(|g| g.tons.len() == pecas.len()) else {
        return;
    };
    let parada = v.assinatura.is_some()
        && v.dormindo_ha > 2
        && !v.dormindo_ha.is_multiple_of(CONFERE_DORMINDO);
    let sig = if parada {
        v.assinatura.unwrap_or(0)
    } else {
        assinar(c, pecas)
    };
    if v.assinatura != Some(sig) {
        v.assinatura = Some(sig);
        pecas
            .par_iter()
            .zip(&geo.tons)
            .zip(v.rots.par_iter_mut())
            .with_min_len(32)
            .enumerate()
            .map_init(Default::default, |tmp, (k, ((p, tom), rot))| {
                let mut e = estado_da_peca(c, p, *tom, rot, tmp);
                // vizinhas se sobrepõem no mesmo plano: uma ordem fixa diz quem fica por cima
                e.pose.estado[3] = (k % ORDENS) as f32;
                e
            })
            .collect_into_vec(&mut v.estados);
        let estados = &v.estados;
        v.limites = geo
            .lotes
            .iter()
            .map(|l| caixa_do_lote(l, estados, pecas))
            .collect();
    }
    for (l, limites) in geo.lotes.iter().zip(&v.limites) {
        let Some(limites) = *limites else {
            continue;
        };
        let estados = &v.estados[l.pecas.clone()];
        let ini = s.cena.poses.len();
        s.cena.poses.extend(estados.iter().map(|e| e.pose));
        let nivel = usize::from(c.distancia(&limites) > DETALHE_PECAS);
        let destaque = estados.iter().any(|e| e.pose.params[3] > 0.5);
        s.objeto(l.malhas[nivel].clone(), ini, 1, limites, destaque);
    }
    for (k, (e, p)) in v.estados.iter().zip(pecas).enumerate() {
        if !e.inteira {
            s.stats.broken_pieces += 1;
            continue;
        }
        s.stats.pieces += 1;
        if let Some((nx, nz)) = e_pano(p) {
            let mut sig = 0u64;
            for &i in &p.particulas {
                let q = c.pos(i);
                fnv(&mut sig, u64::from(q.x.to_bits()));
                fnv(&mut sig, u64::from(q.y.to_bits()));
                fnv(&mut sig, u64::from(q.z.to_bits()));
            }
            fnv(&mut sig, c.resumo_aparencia(p.particulas[0]));
            if v.panos.get(&k).is_none_or(|(x, _)| *x != sig) {
                let pts: Vec<Vec3> = p.particulas.iter().map(|&i| c.pos(i)).collect();
                let (cor, mat, est) = c.aparencia(p.particulas[0]);
                let (vs, t) = pano(&pts, nx, nz, cor, &mat, &est);
                let m = Arc::new(VisualMesh::nova(VisualMeshKind::Peca, vs, Vec::new(), t));
                v.panos.insert(k, (sig, m));
            }
            if let Some((_, m)) = v.panos.get(&k) {
                s.malha_no_mundo(m.clone(), c.destaque(p.particulas[0]));
            }
        }
        for &i in p.particulas.iter().filter(|&&i| i != u32::MAX) {
            s.cobrir(c, i);
        }
    }
}

/// Construção que saiu do `Sim` há pouco, na última pose.
fn desenhar_parada(v: &Construcao, c: &Ctx<'_>, s: &mut Saida<'_>) {
    let Some(geo) = &v.geo else {
        return;
    };
    for (l, limites) in geo.lotes.iter().zip(&v.limites) {
        let Some(limites) = *limites else {
            continue;
        };
        let ini = s.cena.poses.len();
        let estados = &v.estados[l.pecas.clone()];
        s.cena.poses.extend(estados.iter().map(|e| e.pose));
        let nivel = usize::from(c.distancia(&limites) > DETALHE_PECAS);
        s.objeto(l.malhas[nivel].clone(), ini, 1, limites, false);
    }
    for (_, m) in v.panos.values() {
        s.malha_no_mundo(m.clone(), 0.0);
    }
    s.stats.pieces += v.estados.iter().filter(|e| e.inteira).count();
}

fn veste(p: &Pose) -> Veste {
    Veste {
        cor: p.cor,
        material: VisualMaterial {
            roughness: p.params[0],
            emission: p.params[1],
            ..VisualMaterial::default()
        },
        estado: MaterialState {
            wet: p.params[2],
            burnt: p.estado[0],
            frozen: p.estado[1],
        },
        inteira: p.linhas[0] != [0.0; 4],
        giro: giro_da_pose(p),
    }
}

/// Giro de uma pose rígida (escondida = nenhum).
fn giro_da_pose(p: &Pose) -> Quat {
    let [x, y, z] = p.linhas.map(|l| Vec3::new(l[0], l[1], l[2]));
    let m = glam::Mat3::from_cols(x, y, z).transpose();
    if m.determinant() > 0.5 {
        Quat::from_mat3(&m).normalize()
    } else {
        Quat::IDENTITY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caixa_simples_e_fechada_e_virada_para_fora() {
        let g = Geo {
            p: vec![Vec3::new(-1.0, -2.0, -3.0), Vec3::new(3.0, 2.0, 1.0)],
            ..Geo::default()
        };
        let (p, n, t) = caixa_simples(&g);
        assert_eq!((p.len(), t.len()), (24, 36));
        let centro = Vec3::new(1.0, 0.0, -1.0);
        for f in t.as_chunks::<3>().0 {
            let [a, b, c] = f.map(|i| p[i as usize]);
            let nf = (b - a).cross(c - a).normalize();
            assert!((nf - n[f[0] as usize]).length() < 1e-5);
            assert!(nf.dot(a - centro) > 0.0);
        }
    }
}
