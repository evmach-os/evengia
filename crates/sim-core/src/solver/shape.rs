//! Shape matching (Müller et al. 2005) com extração de rotação robusta (Müller et al. 2016,
//! "A Robust Method to Extract the Rotational Part of Deformations") e fratura.
//!
//! Somas por grupo usam a mesma ordem do workgroup da GPU: o elemento `k` vai para a faixa
//! `k % 64`, cada faixa soma em sequência e as 64 faixas são reduzidas em árvore.

use super::equipe;
use super::params::*;
use super::view::{PView, SlicePtr};
use super::{K_KINEMATIC, K_RAPIDA, K_SLEEP, Sub};
use crate::constraint::ShapeMatchGroup;
use crate::event::SimEvent;
use crate::particle::ParticleFlags;
use crate::sim::{Dim, Sim};
use glam::{Mat3, Quat, Vec3};
use std::sync::atomic::{AtomicBool, Ordering};

/// Total de partículas em grupos a partir do qual o shape matching roda em paralelo por grupo
/// (o resultado é o mesmo nos dois caminhos).
pub(crate) const SHAPE_PAR_MIN: usize = 4096;

/// Soma com a ordem do workgroup: faixas `k % GROUP_WG` em sequência + redução em árvore.
#[inline]
pub(crate) fn tree_sum<T: Copy + std::ops::Add<Output = T>>(
    n: usize,
    zero: T,
    f: impl Fn(usize) -> T,
) -> T {
    let mut lanes = [zero; GROUP_WG];
    for (t, lane) in lanes.iter_mut().enumerate() {
        let mut acc = zero;
        let mut k = t;
        while k < n {
            acc = acc + f(k);
            k += GROUP_WG;
        }
        *lane = acc;
    }
    let mut s = GROUP_WG / 2;
    while s > 0 {
        for t in 0..s {
            lanes[t] = lanes[t] + lanes[t + s];
        }
        s /= 2;
    }
    lanes[0]
}

/// Extrai a rotação de `a` por iteração com partida a quente `q` (Müller et al. 2016).
#[inline]
pub(crate) fn extract_rotation(a: &Mat3, q: Quat) -> Quat {
    let mut q = q.normalize();
    if !q.is_finite() {
        q = Quat::IDENTITY;
    }
    for _ in 0..POLAR_ITERS {
        let r = Mat3::from_quat(q);
        let num = r.x_axis.cross(a.x_axis) + r.y_axis.cross(a.y_axis) + r.z_axis.cross(a.z_axis);
        let den =
            (r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis)).abs() + 1e-9;
        let omega = num / den;
        let wl = omega.length();
        if wl < 1e-7 {
            break;
        }
        q = (Quat::from_axis_angle(omega / wl, wl) * q).normalize();
    }
    q
}

/// Rotação ótima no plano XY para a matriz de covariância `a` (modo 2D).
#[inline]
pub(crate) fn extract_rotation_2d(a: &Mat3) -> Quat {
    let theta = (a.x_axis.y - a.y_axis.x).atan2(a.x_axis.x + a.y_axis.y);
    Quat::from_rotation_z(theta)
}

/// Massa usada por partículas fixas num grupo: 1000× a média das dinâmicas (1 se não houver).
#[inline]
pub(crate) fn fixed_weight(m_dyn: f32, n_dyn: f32) -> f32 {
    if n_dyn > 0.0 {
        1000.0 * m_dyn / n_dyn
    } else {
        1.0
    }
}

/// Peso de massa de uma partícula no grupo.
#[inline]
pub(crate) fn mass_weight(inv_mass: f32, m_fixed: f32) -> f32 {
    if inv_mass > 0.0 {
        1.0 / inv_mass
    } else {
        m_fixed
    }
}

/// Tupla somável (para `tree_sum`).
#[derive(Clone, Copy)]
struct Pair2(f32, f32);
impl std::ops::Add for Pair2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
}
impl From<Pair2> for (f32, f32) {
    fn from(p: Pair2) -> Self {
        (p.0, p.1)
    }
}

/// Somável com massa e vetor (para `tree_sum`).
#[derive(Clone, Copy)]
struct Sv(f32, Vec3);
impl std::ops::Add for Sv {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1)
    }
}

/// Somável de matriz 3×3 por colunas (para `tree_sum`).
#[derive(Clone, Copy)]
struct Sm(Vec3, Vec3, Vec3);
impl std::ops::Add for Sm {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}

/// Referencial de um grupo para as posições atuais. Tudo em coordenadas relativas à primeira
/// partícula (`origin`), para que o arredondamento de f32 não crie deriva sistemática do
/// centro de massa.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    /// Posição da primeira partícula (origem local).
    pub origin: Vec3,
    /// Centro de massa relativo à origem.
    pub c: Vec3,
    /// Rotação ótima.
    pub r: Quat,
    /// Média ponderada das correções (removida para conservar a quantidade de movimento).
    pub mu: Vec3,
    /// Massa total (0 = grupo vazio).
    pub mass: f32,
}

impl Frame {
    /// Correção da partícula `k` (posição atual `x`, deslocamento de repouso `q`).
    #[inline]
    pub(crate) fn delta(&self, x: Vec3, q: Vec3) -> Vec3 {
        (self.c + self.r * q) - (x - self.origin) - self.mu
    }
}

/// Centro de massa, rotação ótima e correção média de um grupo para as posições atuais.
pub(crate) fn group_frame(
    g: &ShapeMatchGroup,
    pos: &[Vec3],
    inv_mass: &[f32],
    warm: Quat,
    planar: bool,
) -> Frame {
    let n = g.particles.len().min(g.rest_offsets.len());
    if n == 0 {
        return Frame {
            origin: Vec3::ZERO,
            c: Vec3::ZERO,
            r: warm,
            mu: Vec3::ZERO,
            mass: 0.0,
        };
    }
    let mass = {
        let (m_dyn, n_dyn): (f32, f32) = tree_sum(n, Pair2(0.0, 0.0), |k| {
            let w = inv_mass[g.particles[k] as usize];
            if w > 0.0 {
                Pair2(1.0 / w, 1.0)
            } else {
                Pair2(0.0, 0.0)
            }
        })
        .into();
        let m_fixed = fixed_weight(m_dyn, n_dyn);
        move |k: usize| mass_weight(inv_mass[g.particles[k] as usize], m_fixed)
    };
    let origin = pos[g.particles[0] as usize];
    let rel = |k: usize| pos[g.particles[k] as usize] - origin;
    let s = tree_sum(n, Sv(0.0, Vec3::ZERO), |k| {
        let m = mass(k);
        Sv(m, rel(k) * m)
    });
    let msum = s.0;
    if msum <= 0.0 {
        return Frame {
            origin,
            c: Vec3::ZERO,
            r: warm,
            mu: Vec3::ZERO,
            mass: 0.0,
        };
    }
    let c = s.1 / msum;
    let a = {
        let s = tree_sum(n, Sm(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO), |k| {
            let d = (rel(k) - c) * mass(k);
            let q = g.rest_offsets[k];
            Sm(d * q.x, d * q.y, d * q.z)
        });
        Mat3::from_cols(s.0, s.1, s.2)
    };
    let r = if planar {
        extract_rotation_2d(&a)
    } else {
        extract_rotation(&a, warm)
    };
    let mut f = Frame {
        origin,
        c,
        r,
        mu: Vec3::ZERO,
        mass: msum,
    };
    let m = tree_sum(n, Vec3::ZERO, |k| {
        f.delta(pos[g.particles[k] as usize], g.rest_offsets[k]) * mass(k)
    });
    f.mu = m / msum;
    f
}

/// Fração de correção por subpasso para rigidez `s` por `SHAPE_REF_DT`.
#[inline]
pub(crate) fn substep_stiffness(s: f32, h: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    if s >= 1.0 {
        1.0
    } else {
        1.0 - (1.0 - s).powf(h / SHAPE_REF_DT)
    }
}

const FRAME_VAZIO: Frame = Frame {
    origin: Vec3::ZERO,
    c: Vec3::ZERO,
    r: Quat::IDENTITY,
    mu: Vec3::ZERO,
    mass: 0.0,
};

/// Subpasso de um grupo: a ilha inteira é rápida ou lenta (membros fixos não têm classe).
#[inline]
fn grupo_h(g: &ShapeMatchGroup, kind: &[u8], sub: Sub) -> f32 {
    if g.particles
        .iter()
        .any(|&k| kind[k as usize] & K_RAPIDA != 0)
    {
        sub.h
    } else {
        sub.hl
    }
}

/// Lista os grupos que não dormem. Vale o passo inteiro: classe e massa só mudam entre um passo e outro. Num grupo
/// que dorme é preciso olhar todos os membros, e por subpasso isso custava mais que os grupos acordados.
pub(crate) fn listar_grupos(sim: &mut Sim) {
    let (kind, w_cheio) = (&sim.cache.kind, &sim.cache.w_cheio);
    sim.cache.grupos.clear();
    for (gi, g) in sim.constraints.shape.iter().enumerate() {
        // um grupo dorme inteiro, menos as presas
        let acordado = g.particles.iter().any(|&k| {
            let k = k as usize;
            kind[k] & K_SLEEP == 0 && (w_cheio[k] > 0.0 || kind[k] & K_KINEMATIC != 0)
        });
        if acordado {
            let mut m = g.particles.iter();
            let rapida = m.any(|&k| kind[k as usize] & K_RAPIDA != 0);
            sim.cache.grupos.push((gi as u32, rapida));
        }
    }
}

/// Shape matching de todos os grupos, em duas fases paralelas por grupo:
///
/// 1. referencial de cada grupo (centro de massa, rotação, correção média) com as posições
///    atuais, sem escrever nada;
/// 2. para cada grupo, só nas partículas que ele "possui" (`group_of`, uma dona por partícula):
///    correção-alvo em `cache.goal`, checagem de fratura por impacto das ligações internas e
///    projeção. Como cada partícula tem um único grupo dono, os grupos escrevem em partículas
///    disjuntas e o resultado não depende do número de threads.
pub(crate) fn solve_shapes(sim: &mut Sim, sub: Sub) {
    let n_groups = sim.constraints.shape.len();
    if sim.cache.grupos.is_empty() {
        return;
    }
    let planar = sim.config.dim == Dim::D2;
    // total de membros: grupos pequenos rodam em sequência (acordar as threads custa mais)
    let cache_members: usize = (sim.cache.grupos.iter())
        .map(|&(g, _)| sim.constraints.shape[g as usize].particles.len())
        .sum();
    let min_grupos = if cache_members >= SHAPE_PAR_MIN {
        2
    } else {
        usize::MAX
    };
    // 1) referenciais
    {
        let groups = &sim.constraints.shape;
        let p = &sim.particles;
        let rots = &sim.shape_rotations;
        let ativos = &sim.cache.grupos;
        let frames = &mut sim.cache.frames;
        frames.resize(n_groups, FRAME_VAZIO);
        let fp = SlicePtr::new(frames);
        equipe::cada(ativos.len(), min_grupos, 1, |q| {
            let (gi, rapida) = ativos[q];
            let gi = gi as usize;
            if sub.completo || rapida {
                let f = group_frame(&groups[gi], &p.pos, &p.inv_mass, rots[gi], planar);
                // SAFETY: cada grupo uma vez.
                unsafe { *fp.get(gi) = f };
            }
        });
    }
    // 2) correções, fratura e projeção por grupo
    let quebrou = AtomicBool::new(false);
    {
        let cache = &mut sim.cache;
        if cache.bond_out.len() != sim.constraints.distance.len() {
            cache.bond_out.clear();
            cache.bond_out.resize(sim.constraints.distance.len(), 0);
        }
        let groups = &sim.constraints.shape;
        let frames = &cache.frames;
        let group_of = &cache.group_of;
        let bond_off = &cache.group_bond_off;
        let bonds = &cache.group_bonds;
        let w = &cache.w;
        let kind = &cache.kind;
        let ativos = &cache.grupos;
        let quebrou = &quebrou;
        let view = PView::new(&mut sim.particles, &cache.w, &cache.kind, &mut cache.wake);
        let goal = SlicePtr::new(&mut cache.goal);
        let dist = SlicePtr::new(&mut sim.constraints.distance);
        let out = SlicePtr::new(&mut cache.bond_out);
        let task = |q: usize| {
            let (gi, rapida) = ativos[q];
            if !(sub.completo || rapida) {
                return;
            }
            let gi = gi as usize;
            let g = &groups[gi];
            let h = grupo_h(g, kind, sub);
            let scale = FRACTURE_REF_H / h;
            let f = frames[gi];
            let s = substep_stiffness(g.stiffness, h);
            let n = g.particles.len().min(g.rest_offsets.len());
            // SAFETY: o grupo só toca partículas das quais é dono e as próprias ligações de
            // fratura (as duas pontas são do grupo); donos são únicos.
            unsafe {
                for k in 0..n {
                    let pi = g.particles[k] as usize;
                    if group_of[pi] == gi as u32 {
                        *goal.get(pi) = f.delta(view.pos(pi), g.rest_offsets[k]);
                    }
                }
                if bond_off.len() > gi + 1 {
                    for &b in &bonds[bond_off[gi] as usize..bond_off[gi + 1] as usize] {
                        let d = dist.get(b as usize);
                        if d.broken || !d.break_strain.is_finite() {
                            continue;
                        }
                        let (a, bb) = (d.a as usize, d.b as usize);
                        let dev = *goal.get(a) - *goal.get(bb);
                        let eps = dev.length() / d.rest.max(1e-6) * scale;
                        let thr = super::distance::effective_break(
                            d.break_strain,
                            view.damage(a),
                            view.damage(bb),
                        );
                        if eps > thr {
                            d.broken = true;
                            *out.get(b as usize) = 1;
                            quebrou.store(true, Ordering::Relaxed);
                        }
                    }
                }
                for k in 0..n {
                    let pi = g.particles[k] as usize;
                    if group_of[pi] != gi as u32 || w[pi] <= 0.0 {
                        continue;
                    }
                    let dev = *goal.get(pi);
                    if g.allow_fracture {
                        let eps = dev.length() / (2.0 * view.radius(pi)).max(1e-6) * scale;
                        if eps > DAMAGE_IMPACT_STRAIN {
                            view.add_damage(
                                pi,
                                (eps - DAMAGE_IMPACT_STRAIN) * DAMAGE_IMPACT_STRAIN_RATE * h,
                            );
                        }
                    }
                    view.add_pos(pi, dev * s);
                }
            }
        };
        equipe::cada(ativos.len(), min_grupos, 1, task);
    }
    for &(gi, rapida) in &sim.cache.grupos {
        if sub.completo || rapida {
            let gi = gi as usize;
            sim.shape_rotations[gi] = sim.cache.frames[gi].r;
        }
    }
    // eventos das quebras por impacto, na ordem das ligações
    if !quebrou.into_inner() {
        return;
    }
    let cache = &mut sim.cache;
    for &(k, _) in &cache.fracture_bonds {
        let k = k as usize;
        if cache.bond_out[k] == 0 {
            continue;
        }
        cache.bond_out[k] = 0;
        cache.new_breaks.push(k as u32);
        let d = sim.constraints.distance[k];
        let p = &sim.particles;
        let (a, b) = (d.a as usize, d.b as usize);
        sim.events.push(SimEvent::Break {
            pos: (p.pos[a] + p.pos[b]) * 0.5,
            a: d.a,
            b: d.b,
            kind: d.kind,
            material: p.material[a],
        });
    }
}

/// Divide os grupos fraturados pelos componentes conexos das ligações estruturais e de ligante
/// intactas.
/// Devolve `true` se algum grupo mudou.
pub(crate) fn split_fractured(sim: &mut Sim) -> bool {
    // toda quebra (por tração ou por impacto) está em `new_breaks`
    let mut todo: Vec<usize> = Vec::new();
    // gastas aqui: são índices, e qualquer remoção de ligação depois disto os muda
    for k in std::mem::take(&mut sim.cache.new_breaks) {
        let d = sim.constraints.distance[k as usize];
        let (a, b) = (d.a as usize, d.b as usize);
        if a < sim.cache.group_of.len() && b < sim.cache.group_of.len() {
            let ga = sim.cache.group_of[a];
            if ga != u32::MAX
                && ga == sim.cache.group_of[b]
                && sim
                    .constraints
                    .shape
                    .get(ga as usize)
                    .is_some_and(|g| g.allow_fracture)
            {
                todo.push(ga as usize);
            }
        }
    }
    todo.sort_unstable();
    todo.dedup();
    if todo.is_empty() {
        return false;
    }
    let n = sim.particles.len();
    // ligações estruturais intactas por grupo
    let mut changed = false;
    let mut new_groups: Vec<(usize, Vec<ShapeMatchGroup>)> = Vec::new();
    // posição local de cada partícula no grupo em exame
    let mut local = vec![u32::MAX; n];
    for &gi in &todo {
        let g = &sim.constraints.shape[gi];
        let members = &g.particles;
        for (k, &pi) in members.iter().enumerate() {
            if (pi as usize) < n {
                local[pi as usize] = k as u32;
            }
        }
        // union-find determinístico (raiz = menor índice local)
        let mut parent: Vec<u32> = (0..members.len() as u32).collect();
        fn find(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        let (b0, b1) = (
            sim.cache.group_bond_off[gi] as usize,
            sim.cache.group_bond_off[gi + 1] as usize,
        );
        for &q in &sim.cache.group_bonds[b0..b1] {
            let d = &sim.constraints.distance[q as usize];
            if d.broken || !d.kind.joins_fracture_groups() {
                continue;
            }
            let (a, b) = (d.a as usize, d.b as usize);
            if a >= n || b >= n {
                continue;
            }
            let (la, lb) = (local[a], local[b]);
            if la == u32::MAX || lb == u32::MAX {
                continue;
            }
            let (ra, rb) = (find(&mut parent, la), find(&mut parent, lb));
            if ra != rb {
                let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent[hi as usize] = lo;
            }
        }
        for &pi in members {
            if (pi as usize) < n {
                local[pi as usize] = u32::MAX;
            }
        }
        // componentes em ordem do primeiro membro
        let mut comp_of_root: std::collections::BTreeMap<u32, usize> = Default::default();
        let mut comps: Vec<Vec<usize>> = Vec::new();
        for k in 0..members.len() {
            let r = find(&mut parent, k as u32);
            let ci = *comp_of_root.entry(r).or_insert_with(|| {
                comps.push(Vec::new());
                comps.len() - 1
            });
            comps[ci].push(k);
        }
        if comps.len() <= 1 {
            continue;
        }
        changed = true;
        // as que se soltam de dentro das vizinhas saem marcadas, menos a maior, que segue como estava
        let maior = (0..comps.len()).rev().max_by_key(|&c| comps[c].len());
        let dentro = |k: &usize| sim.cache.encavalada[members[*k] as usize];
        let saem = (comps.iter().enumerate())
            .filter(|(c, comp)| Some(*c) != maior && comp.iter().any(dentro));
        for (_, comp) in saem {
            for &k in comp {
                let marca = ParticleFlags::POSTA.with(ParticleFlags::ENTRE);
                sim.particles.flags[members[k] as usize].insert(marca);
            }
        }
        let inv = &sim.particles.inv_mass;
        let mut pieces = Vec::new();
        for comp in comps {
            if comp.len() < 2 {
                continue;
            }
            let parts: Vec<u32> = comp.iter().map(|&k| members[k]).collect();
            let offs: Vec<Vec3> = comp.iter().map(|&k| g.rest_offsets[k]).collect();
            // recentra os deslocamentos de repouso no novo centro de massa
            let (mut m_dyn, mut n_dyn) = (0.0f32, 0.0f32);
            for &pi in &parts {
                let w = inv[pi as usize];
                if w > 0.0 {
                    m_dyn += 1.0 / w;
                    n_dyn += 1.0;
                }
            }
            let m_fixed = fixed_weight(m_dyn, n_dyn);
            let mut msum = 0.0f32;
            let mut cm = Vec3::ZERO;
            for (k, &pi) in parts.iter().enumerate() {
                let m = mass_weight(inv[pi as usize], m_fixed);
                msum += m;
                cm += offs[k] * m;
            }
            let cm = if msum > 0.0 { cm / msum } else { Vec3::ZERO };
            pieces.push(ShapeMatchGroup {
                particles: parts,
                rest_offsets: offs.iter().map(|o| *o - cm).collect(),
                stiffness: g.stiffness,
                body: g.body,
                allow_fracture: g.allow_fracture,
            });
        }
        new_groups.push((gi, pieces));
    }
    if !changed {
        return false;
    }
    // substitui cada grupo fraturado pela primeira peça e acrescenta as outras no fim
    let mut removed: Vec<usize> = Vec::new();
    for (gi, pieces) in new_groups {
        let rot = sim
            .shape_rotations
            .get(gi)
            .copied()
            .unwrap_or(Quat::IDENTITY);
        let mut it = pieces.into_iter();
        match it.next() {
            Some(first) => sim.constraints.shape[gi] = first,
            None => removed.push(gi),
        }
        for piece in it {
            sim.constraints.shape.push(piece);
            sim.shape_rotations.push(rot);
        }
    }
    removed.sort_unstable();
    for gi in removed.into_iter().rev() {
        sim.constraints.shape.remove(gi);
        if gi < sim.shape_rotations.len() {
            sim.shape_rotations.remove(gi);
        }
    }
    sim.cache.invalidate();
    true
}

/// Deslocamentos de repouso (relativos ao centro de massa, com os mesmos pesos do solver) de
/// `parts` para as posições `pos`.
pub(crate) fn rest_offsets(parts: &[u32], pos: &[Vec3], inv_mass: &[f32]) -> Vec<Vec3> {
    let (mut m_dyn, mut n_dyn) = (0.0f32, 0.0f32);
    for &pi in parts {
        let w = inv_mass[pi as usize];
        if w > 0.0 {
            m_dyn += 1.0 / w;
            n_dyn += 1.0;
        }
    }
    let m_fixed = fixed_weight(m_dyn, n_dyn);
    let mut msum = 0.0f32;
    let mut cm = Vec3::ZERO;
    for &pi in parts {
        let m = mass_weight(inv_mass[pi as usize], m_fixed);
        msum += m;
        cm += pos[pi as usize] * m;
    }
    let cm = if msum > 0.0 { cm / msum } else { Vec3::ZERO };
    parts.iter().map(|&pi| pos[pi as usize] - cm).collect()
}
