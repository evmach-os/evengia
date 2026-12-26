//! Restrições XPBD resolvidas por cor: distância (com quebra e dano), volume/área, limite de
//! ângulo e pino.
//!
//! As restrições de uma cor não compartilham partículas não fixas, então cada cor grande é
//! resolvida em paralelo escrevendo direto nos arrays pela [`PView`]: o resultado é
//! idêntico bit a bit ao da resolução sequencial, em qualquer número de threads.

use super::equipe;
use super::params::*;
use super::view::{PView, SlicePtr};
use super::{K_RAPIDA, K_SLEEP, Lote, Sobra, SolverCache, Sub};
use crate::constraint::{
    AngleConstraint, DistanceConstraint, DistanceKind, NONE_INDEX, PinConstraint, VolumeConstraint,
};
use crate::event::SimEvent;
use crate::sim::Sim;
use glam::Vec3;
use std::sync::atomic::{AtomicBool, Ordering};

/// Restrições mínimas numa cor para resolvê-la em paralelo (abaixo disso o custo de acordar as
/// threads passa do ganho; o resultado é o mesmo nos dois caminhos).
pub(crate) const PAR_COLOR_MIN: usize = 2048;

/// Restrições por bloco na equipe de threads do passo.
const PAR_COLOR_GRAO: usize = 32;

/// Resultado de uma restrição de distância.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DistOutcome {
    /// Resolvida normalmente.
    Solved,
    /// Quebrou neste subpasso.
    Broke,
    /// Ignorada (quebrada, morta, degenerada).
    Skipped,
}

/// Compliance "infinita" (ou NaN): a restrição fica desligada. Mesma regra no WGSL.
#[inline]
pub(crate) fn compliance_off(c: f32) -> bool {
    c.is_nan() || c >= COMPLIANCE_OFF
}

/// Limite de quebra efetivo de uma ligação, enfraquecido pelo dano das pontas.
#[inline]
pub(crate) fn effective_break(break_strain: f32, da: f32, db: f32) -> f32 {
    break_strain * (1.0 - DAMAGE_WEAKEN * da.max(db).clamp(0.0, 1.0))
}

/// Executa `f(k)` para cada restrição da lista: em paralelo se a lista for grande, senão em
/// sequência (mesmo resultado — as restrições da lista são independentes).
#[inline]
pub(crate) fn for_color(list: &[u32], f: impl Fn(usize) + Sync + Send) {
    equipe::cada(list.len(), PAR_COLOR_MIN, PAR_COLOR_GRAO, |k| {
        f(list[k] as usize)
    });
}

/// Correção de uma restrição de duas pontas ainda não aplicada (sobra da coloração).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SaidaSobra {
    /// Deslocamento de cada ponta.
    pub d: [Vec3; 2],
    /// Dano a somar nas duas.
    pub dano: f32,
}

/// Calcula uma restrição de distância (mesma conta do kernel WGSL `distancia_calc`) sem mover as
/// pontas. `partes`: em quantas restrições resolvidas ao mesmo tempo cada ponta está (1 numa cor); a
/// massa é repartida entre elas, então a soma das correções é estável com qualquer quantidade.
///
/// # Safety
/// Nenhuma outra thread pode escrever posição ou dano das pontas ao mesmo tempo.
#[inline]
pub(crate) unsafe fn calc_distance(
    c: &mut DistanceConstraint,
    lambda: &mut f32,
    v: &PView,
    h: f32,
    partes: [u32; 2],
) -> (DistOutcome, SaidaSobra) {
    let mut s = SaidaSobra::default();
    if c.broken {
        return (DistOutcome::Skipped, s);
    }
    // SAFETY: índices conferidos por `alive`; exclusividade garantida por quem chama.
    unsafe {
        if !v.alive(c.a) || !v.alive(c.b) {
            return (DistOutcome::Skipped, s);
        }
        let (a, b) = (c.a as usize, c.b as usize);
        // ninguém acordado: nem corrige nem quebra (a GPU nem recebe estas; ver `ligacao_dorme`)
        let parada = |i: usize| v.kind(i) & K_SLEEP != 0 || v.fixed(i);
        if (v.kind(a) | v.kind(b)) & K_SLEEP != 0 && parada(a) && parada(b) {
            return (DistOutcome::Skipped, s);
        }
        let (wa, wb) = (v.w(a), v.w(b));
        let d = v.pos(a) - v.pos(b);
        let l = d.length();
        if l < 1e-9 {
            return (DistOutcome::Skipped, s);
        }
        let rest = c.rest.max(1e-6);
        let cval = l - c.rest;
        let strain = cval.abs() / rest;
        // acordar a ponta dormindo se a outra a puxa
        if strain > WAKE_STRAIN {
            if v.kind(a) & K_SLEEP != 0 && wb > 0.0 {
                v.set_wake(a);
            }
            if v.kind(b) & K_SLEEP != 0 && wa > 0.0 {
                v.set_wake(b);
            }
        }
        // ligante: comprimido não quebra (a compressão vai pelo contato entre as peças)
        if c.break_strain.is_finite() && !(c.kind.breaks_only_in_tension() && cval <= 0.0) {
            let thr = effective_break(c.break_strain, v.damage(a), v.damage(b));
            if strain > thr {
                c.broken = true;
                s.dano = DAMAGE_ON_BREAK;
                return (DistOutcome::Broke, s);
            }
            if strain > 0.5 * thr && thr > 0.0 {
                s.dano = DAMAGE_STRAIN_RATE * (strain / thr - 0.5) * h;
            }
        }
        if c.kind == DistanceKind::Tether && cval <= 0.0 {
            return (DistOutcome::Solved, s);
        }
        let wsum = wa * partes[0] as f32 + wb * partes[1] as f32;
        if wsum <= 0.0 {
            return (DistOutcome::Solved, s);
        }
        if compliance_off(c.compliance) {
            // compliance "infinita" (ou NaN): restrição desligada
            return (DistOutcome::Skipped, s);
        }
        let alpha = c.compliance.max(0.0) / (h * h);
        let dl = (-cval - alpha * *lambda) / (wsum + alpha);
        *lambda += dl;
        let n = d / l;
        s.d = [n * (dl * wa), -(n * (dl * wb))];
    }
    (DistOutcome::Solved, s)
}

/// Resolve uma restrição de distância de uma cor.
///
/// # Safety
/// As partículas não fixas de `c` não podem ser acessadas por outra thread ao mesmo tempo
/// (garantido pela coloração).
#[inline]
pub(crate) unsafe fn solve_distance(
    c: &mut DistanceConstraint,
    lambda: &mut f32,
    v: &PView,
    h: f32,
) -> DistOutcome {
    // SAFETY: garantido por quem chama; índices conferidos em `calc_distance`.
    unsafe {
        let (o, s) = calc_distance(c, lambda, v, h, [1, 1]);
        if s.dano > 0.0 {
            v.add_damage(c.a as usize, s.dano);
            v.add_damage(c.b as usize, s.dano);
        }
        if o == DistOutcome::Solved {
            v.add_pos(c.a as usize, s.d[0]);
            v.add_pos(c.b as usize, s.d[1]);
        }
        o
    }
}

/// Resolve uma sobra: calcula todas as correções com as posições atuais (`calc(restrição, partes)`) e
/// depois cada partícula soma as suas, em ordem de restrição. O resultado não depende das threads.
///
/// # Safety
/// `calc` só pode escrever o que é da própria restrição, e nenhuma outra thread pode usar as
/// partículas da sobra ao mesmo tempo. `out` tem uma posição por restrição e lotes diferentes usam
/// posições diferentes.
pub(crate) unsafe fn solve_sobra(
    s: &Sobra,
    v: &PView,
    out: &SlicePtr<SaidaSobra>,
    calc: impl Fn(usize, [u32; 2]) -> SaidaSobra + Sync + Send,
) {
    if s.is_empty() {
        return;
    }
    let um = |(&k, &p): (&u32, &[u32; 2])| {
        // SAFETY: cada restrição aparece uma vez na sobra.
        unsafe {
            *out.get(k as usize) = calc(k as usize, p);
        }
    };
    let somar = |&[p, a, b]: &[u32; 3]| {
        let (mut d, mut dano) = (Vec3::ZERO, 0.0f32);
        for &e in &s.entradas[a as usize..b as usize] {
            // SAFETY: a fase de cálculo terminou; aqui `out` só é lido.
            let o = unsafe { out.ler(s.itens[e as usize / 2] as usize) };
            d += o.d[e as usize % 2];
            dano += o.dano;
        }
        // SAFETY: cada partícula aparece uma vez na sobra.
        unsafe {
            v.add_pos(p as usize, d);
            if dano > 0.0 {
                v.add_damage(p as usize, dano);
            }
        }
    };
    equipe::cada(s.itens.len(), PAR_COLOR_MIN, PAR_COLOR_GRAO, |k| {
        um((&s.itens[k], &s.partes[k]))
    });
    equipe::cada(s.particulas.len(), PAR_COLOR_MIN, PAR_COLOR_GRAO, |k| {
        somar(&s.particulas[k])
    });
}

/// Volume do tetraedro (3D) ou área do triângulo: com sinal (eixo Z) no modo 2D e sem sinal
/// num triângulo 3D. Devolve (valor, gradientes dos 4 vértices).
#[inline]
pub(crate) fn volume_and_grads(x: [Vec3; 4], tetra: bool, planar: bool) -> (f32, [Vec3; 4]) {
    let e1 = x[1] - x[0];
    let e2 = x[2] - x[0];
    if tetra {
        let e3 = x[3] - x[0];
        let v = e1.dot(e2.cross(e3)) / 6.0;
        let g1 = e2.cross(e3) / 6.0;
        let g2 = e3.cross(e1) / 6.0;
        let g3 = e1.cross(e2) / 6.0;
        (v, [-(g1 + g2 + g3), g1, g2, g3])
    } else {
        let nrm = e1.cross(e2);
        let (area, nh) = if planar {
            (0.5 * nrm.z, Vec3::Z)
        } else {
            let l = nrm.length();
            if l < 1e-12 {
                return (0.0, [Vec3::ZERO; 4]);
            }
            (0.5 * l, nrm / l)
        };
        let g1 = e2.cross(nh) * 0.5;
        let g2 = nh.cross(e1) * 0.5;
        (area, [-(g1 + g2), g1, g2, Vec3::ZERO])
    }
}

/// Resolve uma restrição de volume/área.
///
/// # Safety
/// Como [`solve_distance`].
#[inline]
pub(crate) unsafe fn solve_volume(
    c: &VolumeConstraint,
    lambda: &mut f32,
    v: &PView,
    h: f32,
    planar: bool,
) {
    let tetra = c.p[3] != NONE_INDEX;
    let cnt = if tetra { 4 } else { 3 };
    let mut x = [Vec3::ZERO; 4];
    let mut ws = [0.0f32; 4];
    // SAFETY: índices conferidos por `alive`; exclusividade pela coloração.
    unsafe {
        for k in 0..cnt {
            if !v.alive(c.p[k]) {
                return;
            }
            x[k] = v.pos(c.p[k] as usize);
            ws[k] = v.w(c.p[k] as usize);
        }
        let (vol, g) = volume_and_grads(x, tetra, planar);
        let mut denom = 0.0;
        for k in 0..cnt {
            denom += ws[k] * g[k].length_squared();
        }
        if compliance_off(c.compliance) {
            return;
        }
        let alpha = c.compliance.max(0.0) / (h * h);
        if denom + alpha <= 1e-20 {
            return;
        }
        let cval = vol - c.rest;
        let dl = (-cval - alpha * *lambda) / (denom + alpha);
        *lambda += dl;
        for k in 0..cnt {
            v.add_pos(c.p[k] as usize, g[k] * (dl * ws[k]));
        }
    }
}

/// Resolve um limite de ângulo no vértice `b`.
///
/// # Safety
/// Como [`solve_distance`].
#[inline]
pub(crate) unsafe fn solve_angle(c: &AngleConstraint, lambda: &mut f32, v: &PView, h: f32) {
    // SAFETY: índices conferidos por `alive`; exclusividade pela coloração.
    unsafe {
        if !(v.alive(c.a) && v.alive(c.b) && v.alive(c.c)) {
            return;
        }
        let (a, b, cc) = (c.a as usize, c.b as usize, c.c as usize);
        let u = v.pos(a) - v.pos(b);
        let w = v.pos(cc) - v.pos(b);
        let (lu, lw) = (u.length(), w.length());
        if lu < 1e-9 || lw < 1e-9 {
            return;
        }
        let (un, wn) = (u / lu, w / lw);
        let cos = un.dot(wn).clamp(-1.0, 1.0);
        let theta = cos.acos();
        let target = if theta < c.min_angle {
            c.min_angle
        } else if theta > c.max_angle {
            c.max_angle
        } else {
            return;
        };
        let sin = (1.0 - cos * cos).max(0.0).sqrt().max(1e-3);
        // dθ/da = -(ŵ - cos û) / (|u| sinθ); dθ/dc = -(û - cos ŵ) / (|w| sinθ)
        let ga = -(wn - un * cos) / (lu * sin);
        let gc = -(un - wn * cos) / (lw * sin);
        let gb = -(ga + gc);
        let (wa, wb, wc) = (v.w(a), v.w(b), v.w(cc));
        let denom = wa * ga.length_squared() + wb * gb.length_squared() + wc * gc.length_squared();
        if compliance_off(c.compliance) {
            return;
        }
        let alpha = c.compliance.max(0.0) / (h * h);
        if denom + alpha <= 1e-20 {
            return;
        }
        let cval = theta - target;
        let dl = (-cval - alpha * *lambda) / (denom + alpha);
        *lambda += dl;
        v.add_pos(a, ga * (dl * wa));
        v.add_pos(b, gb * (dl * wb));
        v.add_pos(cc, gc * (dl * wc));
    }
}

/// Resolve um pino.
///
/// # Safety
/// Como [`solve_distance`].
#[inline]
pub(crate) unsafe fn solve_pin(c: &PinConstraint, lambda: &mut f32, v: &PView, h: f32) {
    // SAFETY: índice conferido por `alive`; exclusividade pela coloração.
    unsafe {
        if !v.alive(c.particle) {
            return;
        }
        let i = c.particle as usize;
        let wi = v.w(i);
        let d = v.pos(i) - c.target;
        let l = d.length();
        if l < 1e-9 || wi <= 0.0 {
            return;
        }
        if compliance_off(c.compliance) {
            return;
        }
        let alpha = c.compliance.max(0.0) / (h * h);
        let dl = (-l - alpha * *lambda) / (wi + alpha);
        *lambda += dl;
        v.add_pos(i, (d / l) * (dl * wi));
    }
}

/// Tamanho do subpasso de cada restrição de um lote.
#[derive(Clone, Copy)]
pub(crate) struct Passada {
    h: f32,
    /// O lote tem ilhas rápidas e lentas: decide pelas pontas, como a GPU (`restricao_ativa` e `h_de`).
    misto: Option<Sub>,
}

impl Passada {
    /// O subpasso da restrição entre `ids`, ou `None` se ela não participa deste.
    #[inline]
    pub(crate) fn de(&self, v: &PView, ids: &[u32]) -> Option<f32> {
        let Some(sub) = self.misto else {
            return Some(self.h);
        };
        let k = v.classes(ids);
        (sub.completo || k & K_RAPIDA != 0).then(|| sub.de(k))
    }
}

/// Executa `f(lote, passada)` para os lotes que participam do subpasso, em paralelo se houver mais de um e
/// trabalho bastante.
pub(crate) fn for_lotes(lotes: &[Lote], sub: Sub, f: impl Fn(&Lote, Passada) + Sync + Send) {
    let um = |l: &Lote| {
        if !l.dorme && (sub.completo || l.rapida) {
            let h = if l.rapida { sub.h } else { sub.hl };
            let misto = l.mista.then_some(sub);
            f(l, Passada { h, misto });
        }
    };
    let ativos = lotes
        .iter()
        .filter(|l| !l.dorme && (sub.completo || l.rapida));
    // um lote grande divide as próprias cores; vários, um por thread
    let (quantos, total) = ativos.fold((0, 0), |(q, t), l| (q + 1, t + l.total));
    if quantos > 2 && total >= PAR_COLOR_GRAO * 12 {
        equipe::cada(lotes.len(), 2, 1, |k| um(&lotes[k]));
    } else {
        lotes.iter().for_each(um);
    }
}

/// Gauss-Seidel por cores: distância, volume, ângulo e pinos de cada cor. Lotes de ilhas
/// independentes rodam em paralelo, e cada cor grande também. Quebras viram eventos em ordem de
/// índice.
pub(crate) fn solve_colors(sim: &mut Sim, sub: Sub, stiff_only: bool) {
    let planar = sim.config.dim == crate::sim::Dim::D2;
    let cache: &mut SolverCache = &mut sim.cache;
    if cache.colors.is_empty() && cache.sobras[..2].iter().all(Sobra::is_empty) {
        return;
    }
    let n_dist = sim.constraints.distance.len();
    if cache.dist_out.len() != n_dist {
        cache.dist_out.clear();
        cache.dist_out.resize(n_dist, 0);
    }
    if cache.sobra_out.len() < n_dist {
        cache.sobra_out.resize(n_dist, SaidaSobra::default());
    }
    let correcoes = SlicePtr::new(&mut cache.sobra_out);
    let quebrou = AtomicBool::new(false);
    let view = PView::new(&mut sim.particles, &cache.w, &cache.kind, &mut cache.wake);
    let dist = SlicePtr::new(&mut sim.constraints.distance);
    let lam_d = SlicePtr::new(&mut cache.lambda_dist);
    let out = SlicePtr::new(&mut cache.dist_out);
    let vols = &sim.constraints.volume;
    let lam_v = SlicePtr::new(&mut cache.lambda_vol);
    let angles = &sim.constraints.angle;
    let lam_a = SlicePtr::new(&mut cache.lambda_angle);
    let pins = &sim.constraints.pins;
    let lam_p = SlicePtr::new(&mut cache.lambda_pin);
    for_lotes(&cache.lotes, sub, |lote, passada| {
        // a sobra vem antes das cores: a última palavra é do Gauss-Seidel (e das juntas)
        let sobra = |s: &Sobra| {
            // SAFETY: cada restrição está numa sobra só, e as partículas do lote são só dele.
            unsafe {
                solve_sobra(s, &view, &correcoes, |k, partes| {
                    let c = dist.get(k);
                    let Some(h) = passada.de(&view, &[c.a, c.b]) else {
                        return SaidaSobra::default();
                    };
                    let (o, r) = calc_distance(c, lam_d.get(k), &view, h, partes);
                    if o == DistOutcome::Broke {
                        *out.get(k) = 1;
                        quebrou.store(true, Ordering::Relaxed);
                    }
                    r
                });
            }
        };
        // as iterações extras só refinam juntas, limites e cabos: o reforço dos ossos já é garantido
        // pelo shape matching
        if !(stiff_only && lote.sobras[0].reforco) {
            sobra(&lote.sobras[0]);
        }
        let mut moles = false;
        for batch in &lote.cores {
            if !moles && batch.stiff == [0; 4] {
                moles = true;
                if stiff_only {
                    break;
                }
                sobra(&lote.sobras[1]);
            }
            // só o prefixo rígido de cada lista nas iterações extras
            let take = |list: &[u32], k: usize| -> usize {
                if stiff_only {
                    batch.stiff[k] as usize
                } else {
                    list.len()
                }
            };
            let dlist = if stiff_only {
                &batch.distance[..batch.nucleo as usize]
            } else {
                &batch.distance[..]
            };
            let vlist = &batch.volume[..take(&batch.volume, 1)];
            let alist = &batch.angle[..take(&batch.angle, 2)];
            let plist = &batch.pin[..take(&batch.pin, 3)];
            // SAFETY (todos os blocos abaixo): cada índice de restrição aparece uma vez na cor, as
            // restrições da cor não compartilham partículas não fixas e lotes diferentes também não.
            for_color(dlist, |k| unsafe {
                let c = dist.get(k);
                let Some(h) = passada.de(&view, &[c.a, c.b]) else {
                    return;
                };
                if solve_distance(c, lam_d.get(k), &view, h) == DistOutcome::Broke {
                    *out.get(k) = 1;
                    quebrou.store(true, Ordering::Relaxed);
                }
            });
            for_color(vlist, |k| unsafe {
                if let Some(h) = passada.de(&view, &vols[k].p) {
                    solve_volume(&vols[k], lam_v.get(k), &view, h, planar);
                }
            });
            for_color(alist, |k| unsafe {
                let a = &angles[k];
                if let Some(h) = passada.de(&view, &[a.a, a.b, a.c]) {
                    solve_angle(a, lam_a.get(k), &view, h);
                }
            });
            for_color(plist, |k| unsafe {
                if let Some(h) = passada.de(&view, &[pins[k].particle]) {
                    solve_pin(&pins[k], lam_p.get(k), &view, h);
                }
            });
        }
        if !moles && !stiff_only {
            sobra(&lote.sobras[1]);
        }
    });
    if !quebrou.into_inner() {
        return;
    }
    for (k, o) in cache.dist_out.iter_mut().enumerate() {
        if *o == 0 {
            continue;
        }
        *o = 0;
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
