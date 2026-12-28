//! Árvores, rochas e formas SDF do `Sim`: a malha sai da definição uma vez, no repouso, e segue as
//! partículas por poses (galho = duas, uma por ponta; rocha e forma rígida = uma).

use super::arvore::{self, Arvore, Poses, Vento};
use super::fora::Fora;
use super::{
    Ctx, Oficina, Saida, Viva, ajustar, chave_texto, fnv, malha_rocha, normais_de, soldar, taubin,
    vertices_neutros,
};
use crate::extract::geometria::Geo;
use crate::scene::{
    Finish, MaterialState, Pose, VisualMaterial, VisualMesh, VisualMeshKind, VisualVertex,
};
use crate::surface::mc_field;
use generators::{GeneratorSpec, RockParams, TreeParams};
use glam::{Quat, Vec3};
use rayon::prelude::*;
use sim_core::{Aabb, BodyId, Phase, Transform};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use world::{EntityKind, Value};

/// Forma pronta no repouso (mundo).
struct Forma {
    /// Da árvore, a madeira de perto.
    malha: Arc<VisualMesh>,
    /// Partículas esperadas.
    total: usize,
    repouso: Vec<Vec3>,
    /// `None` = corpo rígido inteiro.
    arvore: Option<Arvore>,
    /// Partículas representadas (índices do asset).
    cobre: Vec<u32>,
    /// Material de cada partícula do asset, e os nomes deles.
    material: Vec<u16>,
    materiais: Vec<String>,
    /// SDF: vizinhas e pesos por vértice, para deformar.
    macia: Option<Macia>,
}

impl Forma {
    /// Onde a definição põe cada partícula, no mundo.
    fn repouso(&self) -> &[Vec3] {
        self.arvore.as_ref().map_or(&self.repouso, |a| &a.repouso)
    }
}

struct Macia {
    viz: Vec<[(u32, f32); 4]>,
    espacamento: f32,
}

#[derive(Default)]
struct Planta {
    chave: u64,
    forma: Option<Arc<Forma>>,
    /// Partícula do `Sim` de cada partícula do asset.
    mapa: Vec<u32>,
    corpo: BodyId,
    rot: Quat,
    vento: Vento,
    /// Árvore: assinatura do que as poses leram e as poses. Só refaz quando algo se moveu ou mudou de
    /// aparência; o balanço do vento é do shader.
    poses: Option<(u64, Arc<Poses>)>,
    /// Perdeu a forma ou não bate com a definição: aparece pela superfície reconstruída.
    morta: bool,
    /// SDF deformada: assinatura e malha.
    deformada: Option<(u64, Arc<VisualMesh>)>,
    /// Árvore e rocha: onde estava cada partícula do asset no último quadro em que se mexeu (NaN = já não existia).
    ultimas: Vec<Vec3>,
    /// O vento com que a árvore foi desenhada por último, e a pose da rocha.
    balanco: Vec3,
    pousada: Option<(Pose, Aabb)>,
    /// Saiu do `Sim` e ainda não voltou.
    saiu: bool,
    /// O mapa veio da ordem dos índices e ainda não foi comparado com o repouso.
    conferir: bool,
}

impl Planta {
    /// Caiu, entortou ou perdeu pedaço: a definição já não diz como ela é.
    fn mudou(&self) -> bool {
        self.forma.as_ref().is_some_and(|f| {
            let repouso = f.repouso();
            repouso.len() == self.ultimas.len()
                && (repouso.iter().zip(&self.ultimas))
                    .any(|(r, u)| !u.is_finite() || r.distance(*u) > FORA_DO_LUGAR)
        })
    }

    /// Acha de novo as partículas, que voltaram ao `Sim` com outros índices (às vezes os mesmos números, em outra
    /// ordem): cada uma está em `onde`. A que está ali ao lado só serve se for do mesmo material: com a árvore balançando, a
    /// folha pegaria a madeira vizinha. Se menos que `minimo` delas está lá, o mapa fica como estava, e a
    /// resposta é não.
    fn religar(&mut self, c: &Ctx<'_>, ids: &[u32], onde: &[Vec3], minimo: f32) -> bool {
        const CEL: f32 = 0.1;
        let chave = |q: Vec3| (q / CEL).floor().as_ivec3();
        let mut grade: HashMap<glam::IVec3, Vec<u32>> = HashMap::new();
        for &i in ids {
            grade.entry(chave(c.pos(i))).or_default().push(i);
        }
        let forma = self.forma.clone();
        let nomes = forma.as_ref().map_or(&[][..], |f| &f.materiais);
        let materiais: Vec<_> = nomes.iter().map(|n| c.q.materiais.dado.id(n)).collect();
        let outro = |k: usize, i: u32| {
            let m = forma.as_ref().and_then(|f| f.material.get(k));
            m.and_then(|m| materiais.get(usize::from(*m)))
                .is_some_and(|m| *m != c.q.particulas.material[i as usize])
        };
        let perto = |(n, u): (usize, &Vec3)| -> u32 {
            if !u.is_finite() {
                return u32::MAX;
            }
            let k = chave(*u);
            (-1..=1)
                .flat_map(|x| (-1..=1).flat_map(move |y| (-1..=1).map(move |z| (x, y, z))))
                .filter_map(|(x, y, z)| grade.get(&(k + glam::IVec3::new(x, y, z))))
                .flatten()
                .map(|&i| (c.pos(i).distance(*u), i))
                .filter(|(d, _)| *d < CEL)
                .map(|(d, i)| (d > 0.005 && outro(n, i), d, i))
                .min_by(|a, b| (a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))).then(a.2.cmp(&b.2)))
                .map_or(u32::MAX, |(outra, _, i)| {
                    // só há de outro material ao lado: a do mesmo mais perto, um pouco além
                    let iguais = ids.iter().filter(|&&i| outra && !outro(n, i));
                    iguais
                        .map(|&i| (c.pos(i).distance(*u), i))
                        .filter(|(d, _)| *d < 5.0 * CEL)
                        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
                        .map_or(i, |(_, i)| i)
                })
        };
        let mapa: Vec<u32> = onde.iter().enumerate().map(perto).collect();
        let achadas = mapa.iter().filter(|&&i| i != u32::MAX).count();
        let serve = achadas as f32 >= minimo * ids.len() as f32;
        if serve {
            self.mapa = mapa;
            self.morta = false;
        }
        serve
    }
}

/// As partículas do mapa estão em outra ordem: vizinhas na lista ficaram longe uma da outra. Na planta que só se
/// inclinou ou tombou, elas andam juntas; trocá-las pelas mais perto do repouso daria a uma folha a cor da madeira.
fn fora_de_ordem(c: &Ctx<'_>, repouso: &[Vec3], mapa: &[u32], corpo: BodyId) -> bool {
    let anda = |k: usize| (c.do_corpo(mapa[k], corpo)).then(|| c.pos(mapa[k]) - repouso[k]);
    let mut antes = None;
    let (mut pares, mut soltos) = (0, 0);
    for agora in (0..mapa.len()).map(anda) {
        if let (Some(a), Some(b)) = (antes, agora) {
            let a: Vec3 = a;
            pares += 1;
            soltos += usize::from(a.distance(b) > FORA_DO_LUGAR);
        }
        antes = agora;
    }
    soltos * 20 > pares
}

/// Plantas fora do `Sim`, no lugar da definição, que ficam guardadas para voltar. As outras são remontadas, e as
/// partículas delas, procuradas em volta do repouso.
const GUARDADAS: usize = 48;

/// Uma partícula de árvore a mais que isto do repouso, m, está fora do lugar (o balanço do vento não chega aqui).
const FORA_DO_LUGAR: f32 = 0.3;

#[derive(Default)]
pub(super) struct Plantas {
    vivas: BTreeMap<String, Planta>,
    oficina: Oficina<Option<Forma>>,
}

fn forma_da_arvore(p: &TreeParams, xf: &Transform) -> Option<Forma> {
    let t = generators::generate_tree(p).ok()?;
    let a = arvore::montar(&t, p, xf)?;
    let n = t.asset.particles.len();
    let malha = a.malhas(0.0).next()?.clone();
    Some(Forma {
        malha,
        total: n,
        repouso: Vec::new(),
        cobre: (0..n as u32).collect(),
        material: t.asset.particles.iter().map(|q| q.material).collect(),
        materiais: t.asset.materials,
        macia: None,
        arvore: Some(a),
    })
}

fn rocha(p: &RockParams, xf: &Transform) -> Option<Forma> {
    let asset = GeneratorSpec::Rocha(p.clone()).build().ok()?;
    let escala = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
    let mut g = malha_rocha(p);
    g.p.iter_mut().for_each(|q| *q *= escala);
    let mut no_mundo = Geo::default();
    no_mundo.juntar(&g, xf.rotation, xf.translation);
    let n = asset.particles.len();
    Some(Forma {
        malha: Arc::new(VisualMesh::nova(
            VisualMeshKind::Rocha,
            vertices_neutros(&no_mundo).collect(),
            Vec::new(),
            no_mundo.t,
        )),
        total: n,
        repouso: asset.particles.iter().map(|q| xf.apply(q.pos)).collect(),
        arvore: None,
        cobre: (0..n as u32).collect(),
        material: Vec::new(),
        materiais: Vec::new(),
        macia: None,
    })
}

/// Malha do campo de distância exato, capturada com as partículas na posição de repouso.
fn sdf(forma: &Value, t: &Transform, repouso: Vec<Vec3>, fin: Finish) -> Option<Forma> {
    let p = world::build::parse_sdf_entity(forma).ok()?;
    let sdf = p.forma.compile();
    let b = sdf.bounds()?;
    let escala = ((t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0).max(1e-6);
    let esp = (p.espacamento / escala).max(1e-3);
    let ext = (b.max - b.min).max(Vec3::splat(1e-3));
    let mut cel = (esp * 0.4).max(ext.max_element() / 160.0);
    let margem = Vec3::splat(cel * 2.0);
    let lo = b.min - margem;
    let tam = ext + margem * 2.0;
    let dims = |c: f32| [tam.x, tam.y, tam.z].map(|v| (v / c).ceil() as usize + 1);
    let mut d = dims(cel);
    while d[0] * d[1] * d[2] > 1_500_000 {
        cel *= 1.15;
        d = dims(cel);
    }
    let mut campo = vec![0f32; d[0] * d[1] * d[2]];
    campo
        .par_chunks_mut(d[0] * d[1])
        .enumerate()
        .for_each(|(z, plano)| {
            for y in 0..d[1] {
                for x in 0..d[0] {
                    plano[y * d[0] + x] =
                        -sdf.eval(lo + Vec3::new(x as f32, y as f32, z as f32) * cel);
                }
            }
        });
    let (vs, tris) = mc_field(&campo, d, lo, cel, 0.0);
    let (vs, tris) = soldar(vs, tris);
    if vs.is_empty() {
        return None;
    }
    let mut pm: Vec<Vec3> = vs
        .iter()
        .map(|x| t.apply(Vec3::from_array(x.position)))
        .collect();
    taubin(&mut pm, &tris, 2);
    let nrm = normais_de(&pm, &tris);
    let espacamento = p.espacamento.max(1e-3);
    let viz = vizinhas(&pm, &repouso, espacamento)?;
    let neutro = VisualMaterial {
        roughness: 1.0,
        ..VisualMaterial::default()
    };
    let v = (0..pm.len())
        .map(|k| {
            VisualVertex::new(
                pm[k],
                nrm[k],
                Vec3::from_array(vs[k].position),
                [1.0; 4],
                fin,
                &neutro,
                &MaterialState::default(),
            )
        })
        .collect();
    Some(Forma {
        malha: Arc::new(VisualMesh::nova(
            VisualMeshKind::Reconstruida,
            v,
            Vec::new(),
            tris,
        )),
        total: repouso.len(),
        cobre: (0..repouso.len() as u32).collect(),
        repouso,
        material: Vec::new(),
        materiais: Vec::new(),
        arvore: None,
        macia: Some(Macia { viz, espacamento }),
    })
}

/// Quatro partículas mais próximas de cada vértice, com pesos pelo inverso da distância.
fn vizinhas(vertices: &[Vec3], ps: &[Vec3], esp: f32) -> Option<Vec<[(u32, f32); 4]>> {
    let h = esp * 1.5;
    let chave = |q: Vec3| (q / h).floor().as_ivec3();
    let mut grade: HashMap<glam::IVec3, Vec<u32>> = HashMap::new();
    for (k, q) in ps.iter().enumerate() {
        grade.entry(chave(*q)).or_default().push(k as u32);
    }
    vertices
        .par_iter()
        .map(|q| {
            let c = chave(*q);
            let mut melhores: Vec<(f32, u32)> = Vec::new();
            for raio in 1..5 {
                melhores.clear();
                for dx in -raio..=raio {
                    for dy in -raio..=raio {
                        for dz in -raio..=raio {
                            for &k in grade
                                .get(&(c + glam::IVec3::new(dx, dy, dz)))
                                .into_iter()
                                .flatten()
                            {
                                melhores.push((ps[k as usize].distance(*q), k));
                            }
                        }
                    }
                }
                if melhores.len() >= 4 {
                    break;
                }
            }
            melhores.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut w = [(0u32, 0f32); 4];
            for (x, &(dist, k)) in w.iter_mut().zip(&melhores) {
                *x = (k, 1.0 / (dist + esp * 0.1));
            }
            let soma: f32 = w.iter().map(|x| x.1).sum();
            if soma <= 0.0 {
                return None;
            }
            w.iter_mut().for_each(|x| x.1 /= soma);
            Some(w)
        })
        .collect()
}

/// O que montar para uma entidade; `None` se ela não tem forma aqui.
fn pedido(
    c: &Ctx<'_>,
    e: &Viva<'_>,
    kind: &EntityKind,
) -> Option<Box<dyn FnOnce() -> Option<Forma> + Send>> {
    let xf = e.transform;
    match kind {
        EntityKind::Gerador { tipo, params } => {
            let spec = match tipo.as_str() {
                "arvore" => GeneratorSpec::Arvore(params.deserialize_into::<TreeParams>().ok()?),
                "rocha" => GeneratorSpec::Rocha(params.deserialize_into::<RockParams>().ok()?),
                "spec" => params.deserialize_into::<GeneratorSpec>().ok()?,
                _ => return None,
            };
            match spec {
                GeneratorSpec::Arvore(p) => Some(Box::new(move || forma_da_arvore(&p, &xf))),
                GeneratorSpec::Rocha(p) => Some(Box::new(move || rocha(&p, &xf))),
                _ => None,
            }
        }
        EntityKind::Sdf { forma, .. } => {
            let ps = &c.q.particulas;
            let solido = e.particulas.len() >= 4
                && e.particulas.iter().all(|&i| {
                    c.viva(i) && ps.fase[i as usize] == Phase::Solid && !c.mat(i).granular
                });
            if !solido {
                return None;
            }
            let forma = forma.clone();
            let repouso = e.particulas.iter().map(|&i| ps.pos[i as usize]).collect();
            let fin = c.acabamento(e.particulas[0]);
            Some(Box::new(move || sdf(&forma, &xf, repouso, fin)))
        }
        _ => None,
    }
}

/// Partícula, outra do mesmo grupo de forma, e o repouso da primeira visto da segunda.
type Par = (u32, u32, Vec3);

/// Mapa inteiro de uma árvore que já tinha perdido partículas quando apareceu (save reaberto). Na dúvida,
/// `None`: ela aparece pela superfície reconstruída.
fn mapa_da_ferida(vivas: &[u32], corpo: BodyId, a: &Arvore, c: &Ctx<'_>) -> Option<Vec<u32>> {
    let total = a.repouso.len();
    if vivas.len() >= total {
        return None;
    }
    let mut pares: Vec<Par> = Vec::new();
    for g in c.q.grupos.dado.iter().filter(|g| g.body == corpo) {
        let mut do_grupo =
            (g.particles.iter().zip(&g.rest_offsets)).filter(|&(&i, _)| c.do_corpo(i, corpo));
        if let Some((&i0, r0)) = do_grupo.next() {
            pares.extend(do_grupo.map(|(&i, r)| (i, i0, *r - *r0)));
        }
    }
    let base = encaixe(vivas, &pares, &a.repouso, a.passo)?;
    let mapa: Vec<u32> = (base..base + total as u32).collect();
    // lugar vago que outro corpo já tomou não é dela, e toda viva tem de estar no mapa
    let dela = |i: &&u32| (**i as usize) < c.q.particulas.len() && c.do_corpo(**i, corpo);
    (mapa.iter().filter(dela).count() == vivas.len()).then_some(mapa)
}

/// Primeiro índice de uma árvore que perdeu partículas. Ela nasce com índices seguidos, e quem saiu deixou o
/// lugar vago. O repouso guardado nos grupos de forma não muda com a queda: no começo certo todos os pares
/// batem com o gerador, e nos outros não. `None` se faltam pares, se algum não bate, ou se outro começo chega
/// perto.
fn encaixe(vivas: &[u32], pares: &[Par], repouso: &[Vec3], passo: f32) -> Option<u32> {
    const MINIMO: usize = 24;
    const USADOS: usize = 512;
    let total = u32::try_from(repouso.len()).ok()?;
    let (&primeira, &ultima) = (vivas.first()?, vivas.last()?);
    if pares.len() < MINIMO || !vivas.windows(2).all(|w| w[0] < w[1]) || ultima - primeira >= total
    {
        return None;
    }
    let pulo = pares.len().div_ceil(USADOS);
    let usados: Vec<&Par> = pares.iter().step_by(pulo).collect();
    let batem = |base: u32| -> usize {
        let em = |i: u32| (i.checked_sub(base)).and_then(|k| repouso.get(k as usize));
        (usados.iter())
            .filter(|(i, i0, d)| {
                (em(*i).zip(em(*i0))).is_some_and(|(p, p0)| (*p - *p0).distance(*d) < passo * 0.05)
            })
            .count()
    };
    let (mut certo, mut segundo) = (None, 0);
    for base in (ultima + 1).saturating_sub(total)..=primeira {
        match batem(base) {
            n if n == usados.len() && certo.is_none() => certo = Some(base),
            n => segundo = segundo.max(n),
        }
    }
    certo.filter(|_| segundo * 10 <= usados.len() * 9)
}

impl Plantas {
    /// (faltam, prontas).
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.oficina.em_andamento(), self.oficina.feitas())
    }

    fn guardar(&mut self, c: &Ctx<'_>, esperar: bool) {
        for (k, sig, f) in self.oficina.colher(esperar) {
            if let Some((_, p)) = self
                .vivas
                .iter_mut()
                .find(|(id, p)| chave_texto(id) == k && p.chave == sig)
            {
                if let Some(a) = f.as_ref().and_then(|f| f.arvore.as_ref())
                    && let Some(m) = mapa_da_ferida(&p.mapa, p.corpo, a, c)
                {
                    p.mapa = m;
                }
                p.morta = f.as_ref().is_none_or(|f| f.total != p.mapa.len());
                p.forma = f.map(Arc::new);
            }
        }
    }

    pub(super) fn extrair(
        &mut self,
        c: &Ctx<'_>,
        s: &mut Saida<'_>,
        lista: &[(&str, Viva<'_>, &EntityKind)],
        fora: &mut Fora,
    ) {
        self.guardar(c, false);
        let vistas: BTreeSet<&str> = lista.iter().map(|(id, ..)| *id).collect();
        // a que saiu do `Sim` continua como estava até `fora` ter a malha dela, e fica guardada para voltar com cada
        // partícula no lugar dela
        let mut paradas = 0;
        self.vivas.retain(|k, p| {
            if vistas.contains(k.as_str()) {
                return true;
            }
            if p.morta || p.ultimas.is_empty() || !c.q.fora.contains_key(k) {
                return false;
            }
            let mudou = p.mudou();
            if mudou {
                fora.deitar(k, &p.ultimas);
            }
            p.saiu = true;
            let espera = !c.esperar && !fora.pronta(k);
            if espera && let Some(f) = &p.forma {
                match (&f.arvore, &p.poses, p.pousada) {
                    (Some(a), Some((_, v)), _) => por_na_cena(a, v, p.balanco, c, s),
                    (None, _, Some((pose, limites))) => {
                        let ini = s.cena.poses.len();
                        s.cena.poses.push(pose);
                        s.objeto(f.malha.clone(), ini, 1, limites, false);
                    }
                    _ => {}
                }
            }
            paradas += usize::from(!mudou);
            espera || mudou || paradas <= GUARDADAS
        });
        for (id, e, kind) in lista {
            let mut chave = 0x91a7_0000_0000_0001u64;
            fnv(&mut chave, u64::from(e.corpo.0));
            let t = e.transform;
            for v in t
                .translation
                .to_array()
                .into_iter()
                .chain(t.scale.to_array())
                .chain(t.rotation.to_array())
            {
                fnv(&mut chave, u64::from(v.to_bits()));
            }
            // volta com a forma que tinha, cada partícula onde estava ao sair
            if let Some(p) = self.vivas.get_mut(*id)
                && std::mem::take(&mut p.saiu)
                && p.chave == chave
            {
                let mudou = p.mudou();
                let onde = std::mem::take(&mut p.ultimas);
                if !p.religar(c, e.particulas, &onde, 0.5) && !mudou {
                    p.mapa = e.particulas.to_vec();
                    p.conferir = true;
                }
                p.ultimas = onde;
                continue;
            }
            // as partículas mudaram de índice (saíram e voltaram do `Sim`): recaptura o mapa
            let trocou = self.vivas.get(*id).is_some_and(|p| {
                p.forma
                    .as_ref()
                    .is_some_and(|f| f.total == e.particulas.len() && f.macia.is_none())
                    && p.mapa.iter().filter(|&&i| c.do_corpo(i, p.corpo)).count() * 2 < p.mapa.len()
            });
            if trocou {
                if let Some(p) = self.vivas.get_mut(*id) {
                    p.mapa = e.particulas.to_vec();
                    p.morta = false;
                    p.conferir = true;
                }
                continue;
            }
            if self.vivas.get(*id).is_some_and(|p| p.chave == chave) {
                continue;
            }
            let montar = pedido(c, e, kind);
            self.vivas.insert(
                (*id).to_string(),
                Planta {
                    chave,
                    mapa: e.particulas.to_vec(),
                    corpo: e.corpo,
                    morta: montar.is_none(),
                    conferir: true,
                    ..Planta::default()
                },
            );
            if let Some(m) = montar {
                self.oficina.pedir(chave_texto(id), chave, m);
            }
        }
        if c.esperar {
            self.guardar(c, true);
        }
        // as poses das árvores, todas ao mesmo tempo
        let mut ventos = Vec::new();
        for (id, e, _) in lista {
            let Some(p) = self.vivas.get_mut(*id) else {
                ventos.push(None);
                continue;
            };
            if p.forma.is_none() && fora.segurar(id) {
                e.particulas.iter().for_each(|&i| s.cobrir(c, i));
            }
            let Some(f) = p.forma.clone().filter(|_| !p.morta) else {
                ventos.push(None);
                continue;
            };
            let repouso = f.repouso();
            if f.macia.is_none()
                && repouso.len() == p.mapa.len()
                && std::mem::take(&mut p.conferir)
                && fora_de_ordem(c, repouso, &p.mapa, p.corpo)
            {
                // quase todas: a que só rolou um pouco também tem partículas perto do repouso
                p.religar(c, e.particulas, repouso, 0.9);
            }
            ventos.push((f.arvore.is_some()).then(|| p.vento.seguir(&e.balanco, c.q.tempo_s)));
        }
        let vivas = &self.vivas;
        let poses: Vec<Option<(u64, Arc<Poses>)>> = (lista.par_iter().zip(&ventos))
            .map(|((id, ..), vento)| {
                (*vento)?;
                let p = vivas.get(*id)?;
                Some(poses_da_arvore(p, p.forma.as_ref()?.arvore.as_ref()?, c))
            })
            .collect();
        for (((id, ..), v), vento) in lista.iter().zip(poses).zip(ventos) {
            let Some(p) = self.vivas.get_mut(*id) else {
                continue;
            };
            let Some(f) = p.forma.clone().filter(|_| !p.morta) else {
                continue;
            };
            if let (Some(a), Some(v), Some(vento)) = (&f.arvore, v, vento) {
                if p.poses.as_ref().is_none_or(|x| x.0 != v.0) {
                    p.ultimas.clear();
                    (p.ultimas).extend(p.mapa.iter().map(|&i| {
                        if c.do_corpo(i, p.corpo) {
                            c.pos(i)
                        } else {
                            Vec3::NAN
                        }
                    }));
                }
                let poses = v.1.clone();
                p.poses = Some(v);
                p.balanco = vento;
                desenhar_arvore(p, &f, a, &poses, vento, c, s);
            } else {
                rigida(p, &f, c, s);
            }
        }
    }
}

fn poses_da_arvore(p: &Planta, a: &Arvore, c: &Ctx<'_>) -> (u64, Arc<Poses>) {
    let viva = |k: u32| (p.mapa.get(k as usize).copied()).filter(|&i| c.do_corpo(i, p.corpo));
    let mut sig = 0xcbf2_9ce4_8422_2325;
    for k in a.lidas() {
        let Some(i) = viva(k) else {
            fnv(&mut sig, 1);
            continue;
        };
        let q = c.pos(i);
        fnv(
            &mut sig,
            u64::from(q.x.to_bits()) | u64::from(q.y.to_bits()) << 32,
        );
        fnv(&mut sig, u64::from(q.z.to_bits()));
        fnv(&mut sig, c.resumo_aparencia(i));
    }
    if let Some((s, v)) = &p.poses
        && *s == sig
    {
        return (sig, v.clone());
    }
    let v = a.poses(
        |k| viva(k).map(|i| c.pos(i)),
        |pose, k| c.vestir(pose, p.mapa[k as usize], 1.0),
        |k| c.mat(p.mapa[k as usize]).produto_queima,
        a.razao(|nome| c.cor_do_material(nome)),
        Vec3::ZERO,
    );
    (sig, Arc::new(v))
}

fn por_na_cena(a: &Arvore, v: &Poses, vento: Vec3, c: &Ctx<'_>, s: &mut Saida<'_>) {
    let ini = s.cena.poses.len();
    let destaque = v.poses.iter().any(|p| p.params[3] > 0.5);
    s.cena.poses.extend(v.poses.iter().map(|p| {
        let mut p = *p;
        p.estado[2] = vento.x;
        p.estado[3] = vento.z;
        p
    }));
    // os cartões passam das partículas
    let folga = Vec3::splat(1.2);
    let limites = Aabb::new(v.limites.min - folga, v.limites.max + folga);
    for m in a.malhas(c.distancia(&limites)) {
        s.objeto(m.clone(), ini, 1, limites, destaque);
    }
    s.stats.tree_segments += v.bons;
    s.stats.leaves += a.quantas_folhas();
}

fn desenhar_arvore(
    p: &mut Planta,
    f: &Forma,
    a: &Arvore,
    v: &Poses,
    vento: Vec3,
    c: &Ctx<'_>,
    s: &mut Saida<'_>,
) {
    if v.bons == 0 || v.ruins * 3 > v.bons + v.ruins {
        // o mapa não bate com as partículas, ou a árvore se desfez
        p.morta = v.ruins > 0;
        return;
    }
    por_na_cena(a, v, vento, c, s);
    for &k in &f.cobre {
        if let Some(&i) = p.mapa.get(k as usize)
            && c.do_corpo(i, p.corpo)
        {
            s.cobrir(c, i);
        }
    }
}

fn rigida(p: &mut Planta, f: &Forma, c: &Ctx<'_>, s: &mut Saida<'_>) {
    if !p.mapa.iter().all(|&i| c.do_corpo(i, p.corpo)) {
        // perdeu partículas: fica para a superfície reconstruída
        return;
    }
    let agora: Vec<Vec3> = p.mapa.iter().map(|&i| c.pos(i)).collect();
    let c0 = f.repouso.iter().copied().sum::<Vec3>() / f.repouso.len().max(1) as f32;
    let rel: Vec<Vec3> = f.repouso.iter().map(|q| *q - c0).collect();
    let (c1, r, desvio) = ajustar(&rel, &agora, p.rot);
    p.rot = r;
    let limites = c.caixa(&p.mapa, 0.1);
    let tolerancia = match &f.macia {
        Some(m) => m.espacamento * 0.1,
        None => c.raio(p.mapa[0]) * 0.8 + 0.01,
    };
    if desvio <= tolerancia {
        let ini = s.cena.poses.len();
        let pose = c.vestir(Pose::rigida(r, c1 - r * c0), p.mapa[0], 1.0);
        s.cena.poses.push(pose);
        s.objeto(f.malha.clone(), ini, 1, limites, pose.params[3] > 0.5);
        if f.macia.is_none() {
            p.pousada = Some((pose, limites));
            p.ultimas = agora;
        }
    } else if let Some(m) = &f.macia {
        // deformada: os vértices seguem o deslocamento das partículas vizinhas
        let desloc: Vec<Vec3> = agora.iter().zip(&f.repouso).map(|(a, r)| *a - *r).collect();
        let mut sig = c.resumo_aparencia(p.mapa[0]);
        for d in &desloc {
            fnv(&mut sig, u64::from(d.x.to_bits()));
            fnv(&mut sig, u64::from(d.y.to_bits()));
            fnv(&mut sig, u64::from(d.z.to_bits()));
        }
        if p.deformada.as_ref().is_none_or(|(x, _)| *x != sig) {
            // girada e deformada: mede o rasgo no referencial do corpo
            let local: Vec<Vec3> = agora
                .iter()
                .zip(&rel)
                .map(|(a, q)| r.inverse() * (*a - c1) - *q)
                .collect();
            let limite = m.espacamento * 1.2;
            let rasgou = m.viz.par_iter().any(|w| {
                let media: Vec3 = w.iter().map(|&(k, x)| local[k as usize] * x).sum();
                w.iter()
                    .any(|&(k, x)| x > 0.0 && local[k as usize].distance(media) > limite)
            });
            if rasgou {
                p.morta = true;
                return;
            }
            let base = f.malha.vertices();
            let pos: Vec<Vec3> = base
                .par_iter()
                .zip(&m.viz)
                .map(|(v, w)| {
                    let d: Vec3 = w.iter().map(|&(k, x)| local[k as usize] * x).sum();
                    c1 + r * (Vec3::from_array(v.position) - c0 + d)
                })
                .collect();
            let nrm = normais_de(&pos, f.malha.indices());
            let vs = base
                .par_iter()
                .enumerate()
                .map(|(k, v)| {
                    let i = p.mapa[m.viz[k][0].0 as usize];
                    let (cor, mat, est) = c.aparencia(i);
                    VisualVertex::new(
                        pos[k],
                        nrm[k],
                        Vec3::from_array(v.local),
                        cor,
                        c.acabamento(i),
                        &mat,
                        &est,
                    )
                })
                .collect();
            let nova = VisualMesh::nova(
                VisualMeshKind::Reconstruida,
                vs,
                Vec::new(),
                f.malha.indices().to_vec(),
            );
            p.deformada = Some((sig, Arc::new(nova)));
        }
        if let Some((_, malha)) = &p.deformada {
            s.malha_no_mundo(malha.clone(), c.destaque(p.mapa[0]));
        }
    } else {
        return;
    }
    if f.macia.is_some() {
        s.stats.sdf_shapes += 1;
    } else {
        s.stats.rocks += 1;
    }
    for &i in &p.mapa {
        s.cobrir(c, i);
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::{ExtractCache, ExtractOptions, VisualMeshKind};
    use generators::TreeSpecies;
    use world::{Scene, SceneEntity, Snapshot, World, WorldOptions};

    fn entidade(id: &str, x: f32, seed: u64, idade: f32) -> SceneEntity {
        let p = TreeParams {
            especie: TreeSpecies::Carvalho,
            idade_anos: idade,
            seed,
            folhas_por_ponta: 1,
            espacamento: 0.1,
            ..TreeParams::default()
        };
        let mut e = SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: "arvore".into(),
                params: Value::from_serialize(&p).expect("parâmetros"),
            },
        );
        e.transform.translation.x = x;
        e
    }

    fn mundo(arvores: Vec<SceneEntity>) -> World {
        let mut c: Scene = Scene::new("feridas", sim_core::Dim::D3);
        c.entidades = vec![SceneEntity::new(
            "chao",
            EntityKind::Gerador {
                tipo: "plano".into(),
                params: Value::map_from([("material", "terra")]),
            },
        )];
        c.entidades.extend(arvores);
        World::from_scene(c, WorldOptions::default()).expect("mundo")
    }

    /// As poses do tronco e da copa de cada árvore desenhada, em ordem de posição na cena.
    fn desenho(w: &World, cache: &mut ExtractCache) -> Vec<Vec<crate::scene::Pose>> {
        let opts = ExtractOptions {
            camera_position: Some(Vec3::new(2.0, 1.5, 6.0)),
            esperar: true,
            ..Default::default()
        };
        // o vento do desenho se assenta em alguns quadros
        for _ in 0..3 {
            drop(crate::extract_scene(w, &opts, cache));
        }
        let c = crate::extract_scene(w, &opts, cache);
        (c.objetos.iter())
            .filter(|o| o.malha.kind() == VisualMeshKind::Tronco)
            .map(|o| c.poses[o.poses.start as usize..o.poses.end as usize].to_vec())
            .collect()
    }

    fn reabrir(w: &World) -> World {
        let s = w.snapshot("ferida").and_then(|s| s.to_bytes());
        let s = Snapshot::from_bytes(&s.expect("save")).expect("save");
        World::from_snapshot(&s, WorldOptions::default()).expect("reabrir")
    }

    fn iguais(a: &[crate::scene::Pose], b: &[crate::scene::Pose]) -> bool {
        a.len() == b.len()
            && a.iter().zip(b).all(|(a, b)| {
                (a.linhas.as_flattened().iter())
                    .chain(&a.cor)
                    .zip(b.linhas.as_flattened().iter().chain(&b.cor))
                    .all(|(x, y)| (x - y).abs() < 1e-3)
            })
    }

    /// Tira de uma árvore as partículas de madeira e folha nesta faixa de altura.
    fn ferir(w: &mut World, id: &str, de: f32, ate: f32) {
        let mut saem = w.entity_particles(id);
        saem.retain(|&i| (de..ate).contains(&w.sim.particles.pos[i as usize].y));
        assert!(!saem.is_empty());
        w.sim.despawn_particles(&saem);
    }

    #[test]
    fn duas_iguais_lado_a_lado_reabrem_cada_uma_com_a_sua_ferida() {
        let mut w = mundo(vec![
            entidade("a", -3.0, 7, 6.0),
            entidade("b", 3.0, 7, 6.0),
        ]);
        w.step_n(2);
        let mut cache = ExtractCache::new();
        assert_eq!(desenho(&w, &mut cache).len(), 2);
        ferir(&mut w, "a", 1.6, 1.9);
        ferir(&mut w, "b", 2.2, 9.0);
        let antes = desenho(&w, &mut cache);
        assert_eq!(antes.len(), 2);
        assert!(!iguais(&antes[0], &antes[1]));
        let depois = desenho(&reabrir(&w), &mut ExtractCache::new());
        assert_eq!(depois.len(), 2, "alguma voltou como superfície");
        for (k, (a, d)) in antes.iter().zip(&depois).enumerate() {
            assert!(iguais(a, d), "árvore {k} reabriu diferente");
        }
    }

    #[test]
    fn tombada_antes_de_salvar_reabre_no_lugar() {
        let mut w = mundo(vec![entidade("a", 0.0, 7, 6.0)]);
        w.step_n(2);
        let mut cache = ExtractCache::new();
        let em_pe = desenho(&w, &mut cache);
        let y = |i: u32| w.sim.particles.pos[i as usize].y - 0.5;
        let ks: Vec<usize> = (w.sim.constraints.distance.iter().enumerate())
            .filter(|(_, d)| y(d.a) * y(d.b) <= 0.0)
            .map(|(k, _)| k)
            .collect();
        assert!(w.sim.break_distances(&ks) > 0);
        for i in w.entity_particles("a") {
            let h = w.sim.particles.pos[i as usize].y;
            if h > 0.5 {
                w.sim.particles.vel[i as usize].x += h;
            }
        }
        w.step_n(240);
        let alto = |w: &World| {
            let p = &w.sim.particles.pos;
            (w.entity_particles("a").iter()).fold(0.0f32, |m, &i| m.max(p[i as usize].y))
        };
        assert!(alto(&w) < 2.0, "não tombou: {} m", alto(&w));
        // perde a ponta de um galho depois de cair
        let ids = w.entity_particles("a");
        w.sim.despawn_particles(&ids[ids.len() - 12..]);
        let antes = desenho(&w, &mut cache);
        assert_eq!(antes.len(), 1);
        assert!(!iguais(&em_pe[0], &antes[0]));
        let depois = desenho(&reabrir(&w), &mut ExtractCache::new());
        assert_eq!(depois.len(), 1, "voltou como superfície");
        assert!(iguais(&antes[0], &depois[0]));
    }

    /// Refeita mais velha no meio do jogo, a árvore pode cair em índices espalhados: ou reabre igual, ou como
    /// superfície, e nunca com o desenho errado.
    #[test]
    fn a_que_cresceu_reabre_igual_ou_como_superficie() {
        let mut w = mundo(vec![
            entidade("a", -3.0, 7, 4.0),
            entidade("b", 3.0, 8, 6.0),
        ]);
        w.step_n(2);
        ferir(&mut w, "b", 2.2, 9.0);
        let antiga = w.entity_particles("a").len();
        w.defs.get_mut("a").expect("a").kind = entidade("a", -3.0, 7, 7.0).kind;
        w.rebuild_entity("a").expect("crescida");
        assert!(w.entity_particles("a").len() > antiga);
        w.step_n(2);
        let mut cache = ExtractCache::new();
        desenho(&w, &mut cache);
        ferir(&mut w, "a", 1.6, 1.9);
        let antes = desenho(&w, &mut cache);
        assert!(!antes.is_empty());
        let depois = desenho(&reabrir(&w), &mut ExtractCache::new());
        for d in &depois {
            assert!(
                antes.iter().any(|a| iguais(a, d)),
                "reabriu com o desenho errado"
            );
        }
    }

    #[test]
    fn na_duvida_nao_encaixa() {
        let gerar = |seed| {
            let p = TreeParams {
                idade_anos: 6.0,
                seed,
                folhas_por_ponta: 1,
                espacamento: 0.1,
                ..TreeParams::default()
            };
            let t = generators::generate_tree(&p).expect("árvore");
            t.asset.particles.iter().map(|q| q.pos).collect::<Vec<_>>()
        };
        let r = gerar(7);
        let n = r.len() as u32;
        // nasceu no índice 100 e perdeu o começo e o fim
        let vivas: Vec<u32> = (100 + 9..100 + n - 14).collect();
        let pares = |r: &[Vec3], v: &[u32]| -> Vec<Par> {
            (v[1..].iter())
                .map(|&i| (i, v[0], r[i as usize - 100] - r[v[0] as usize - 100]))
                .collect()
        };
        let p = pares(&r, &vivas);
        assert_eq!(encaixe(&vivas, &p, &r, 0.1), Some(100));
        // poucos pares
        assert_eq!(encaixe(&vivas, &p[..20], &r, 0.1), None);
        // um só par fora do lugar
        let mut torto = p.clone();
        torto[0].2.x += 0.05;
        assert_eq!(encaixe(&vivas, &torto, &r, 0.1), None);
        // outra árvore
        assert_eq!(encaixe(&vivas, &p, &gerar(8), 0.1), None);
        // índices fora de ordem, ou espalhados por mais do que a árvore ocupa
        let mut trocadas = vivas.clone();
        trocadas.swap(3, 4);
        assert_eq!(encaixe(&trocadas, &p, &r, 0.1), None);
        let mut longe = vivas.clone();
        *longe.last_mut().expect("viva") += n;
        assert_eq!(encaixe(&longe, &p, &r, 0.1), None);
        // uma fileira reta encaixa em mais de um lugar
        let reta: Vec<Vec3> = (0..60).map(|k| Vec3::Y * k as f32 * 0.1).collect();
        let v: Vec<u32> = (110..150).collect();
        assert_eq!(encaixe(&v, &pares(&reta, &v), &reta, 0.1), None);
    }

    #[test]
    #[ignore = "medida, não prova"]
    fn custo_de_abrir_50() {
        let arvores =
            (0..50).map(|k| entidade(&format!("a{k}"), (k as f32 - 25.0) * 3.0, 7 + k, 6.0));
        let mut w = mundo(arvores.collect());
        w.step_n(2);
        for ferida in [false, true] {
            if ferida {
                for k in 0..50 {
                    ferir(&mut w, &format!("a{k}"), 1.6, 1.9);
                }
            }
            let z = reabrir(&w);
            for vez in 0..4 {
                let t = std::time::Instant::now();
                let n = desenho(&z, &mut ExtractCache::new()).len();
                println!(
                    "feridas {ferida}, vez {vez}: {n} desenhadas, {:.1} ms",
                    t.elapsed().as_secs_f64() * 1e3
                );
            }
        }
    }
}
