//! Contatos partícula-partícula (gather pela lista de vizinhos), colisores estáticos e a fase
//! de velocidades (restituição, XSPH, limite de velocidade, registro de impactos e respingos).
//!
//! Os contatos são Jacobi em duas passadas: a primeira conta os contatos ativos de cada
//! partícula; a segunda soma as correções com divisão de massa ([`pair_share`]). O impulso é o mesmo
//! dos dois lados, então a quantidade de movimento de cada par se conserva (uma escala só de `i`
//! faria pares de corpos encostados se acelerarem sozinhos).

use super::fluid::{pair_kernel, poly6};
use super::granular::cohesion_pull;
use super::lote::{Contatos, LARGURA, por};
use super::params::*;
use super::view::SlicePtr;
use super::{
    ImpactRec, K_GAS, K_GRANULAR, K_GRID, K_KINEMATIC, K_LIQUID, K_RAPIDA, K_SLEEP, PAIR_CONTACT,
    PAIR_GAS, PAIR_NONE, PInfo, Sub, fallback_normal, pair_kind,
};
use super::{cada_perto, por_ativa};
use crate::collider::{Collider, Forma, Superficie};
use crate::material::MaterialId;
use crate::math::Aabb;
use crate::particle::ParticleFlags;
use crate::sim::{Dim, Sim};
use glam::{Quat, Vec3};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};

/// Inteiros por colisor móvel em `SolverCache::acum`: impulso (3), torque (3) e contatos.
pub(crate) const ACUM_POR_COLISOR: usize = 7;
/// Unidades de ponto fixo por N·s nos impulsos acumulados (a soma não depende da ordem).
pub(crate) const ACUM_ESCALA: f32 = 1_048_576.0;

/// Colisor móvel num subpasso: forma no fim dele e o movimento desde o começo.
#[derive(Clone, Debug)]
pub(crate) struct ColPasso {
    forma: Forma,
    caixa: Aabb,
    material: MaterialId,
    /// Índice em `Sim::moveis`.
    indice: usize,
    centro0: Vec3,
    centro1: Vec3,
    giro: Quat,
    velocidade: Vec3,
    angular: Vec3,
    pe: bool,
    /// Sala em que ele está (ver [`crate::salas`]).
    sala: u8,
}

impl ColPasso {
    /// Onde estaria no fim do subpasso um ponto preso ao colisor que estava em `p` no começo.
    #[inline]
    fn levar(&self, p: Vec3) -> Vec3 {
        self.centro1 + self.giro * (p - self.centro0)
    }

    #[inline]
    fn sem_fundo(&self) -> bool {
        matches!(&self.forma, Forma::Primitiva(c) if sem_fundo(c))
    }

    #[inline]
    fn velocidade_em(&self, p: Vec3) -> Vec3 {
        self.velocidade + self.angular.cross(p - self.centro1)
    }
}

/// Poses dos colisores móveis no subpasso, para as partículas lentas (índice 0) e as rápidas (1).
pub(crate) fn preparar_colisores(sim: &mut Sim, sub: Sub) {
    for (cols, h) in sim.cache.cols.iter_mut().zip([sub.hl, sub.h]) {
        cols.clear();
        for (indice, m) in sim.moveis.iter().enumerate() {
            let t1 = sub.t + h;
            let forma = m.forma_em(t1);
            cols.push(ColPasso {
                caixa: forma.aabb(),
                forma,
                material: m.material,
                indice,
                centro0: m.centro + m.velocidade * sub.t,
                centro1: m.centro + m.velocidade * t1,
                giro: m.giro(h),
                velocidade: m.velocidade,
                angular: m.angular,
                pe: m.pe,
                sala: sim.cache.salas.do_movel(indice),
            });
        }
    }
}

/// Mapa de alturas: abaixo dele ainda é dentro.
#[inline]
fn sem_fundo(c: &Collider) -> bool {
    matches!(c, Collider::Heightfield(_))
}

/// O caminho de `a` a `b`, com folga `r`, certamente não toca o colisor de caixa `c` (abaixo de um
/// mapa de alturas ainda é dentro dele).
#[inline]
fn longe(sem_fundo: bool, c: &Aabb, a: Vec3, b: Vec3, r: f32) -> bool {
    let lo = a.min(b) - Vec3::splat(r);
    let hi = a.max(b) + Vec3::splat(r);
    lo.cmpgt(c.max).any() || hi.x < c.min.x || hi.z < c.min.z || (hi.y < c.min.y && !sem_fundo)
}

/// Tira a partícula de um colisor, com atrito de Coulomb. `prev` é a posição do começo do subpasso
/// levada pelo movimento do colisor. Da sobreposição que já havia nela só a fração `sai` se desfaz neste subpasso
/// (ver [`DEPENETRATION_RATE`]). Quem foi `posta` ali dentro não é segura por essa saída: o atrito dela vale só pelo
/// que entrou no subpasso, que é o que o peso e as pancadas apertam. Devolve, se tocou, o que ainda sobra do atrito
/// estático (m, na direção da normal): zero para quem desliza e para quem foi `posta`.
#[inline]
fn resolver(
    x: &mut Vec3,
    prev: Vec3,
    r: f32,
    mu_k: f32,
    sai: f32,
    posta: bool,
    forma: &impl Superficie,
) -> Option<Vec3> {
    if forma.fora_de_alcance(*x) {
        return None;
    }
    let (dist, n) = forma.contato_continuo(prev, *x);
    if dist >= r {
        return None;
    }
    let mut pen = r - dist;
    let mut aperta = pen;
    if sai < 1.0 || posta {
        let havia = (r - forma.sdf(prev).0).clamp(0.0, pen);
        pen -= havia * (1.0 - sai.min(1.0));
        aperta = if posta { aperta - havia } else { pen };
    }
    *x += n * pen;
    let mu_s = mu_k * STATIC_FRICTION_FACTOR;
    let dx = *x - prev;
    let dt = dx - n * dx.dot(n);
    let tl = dt.length();
    if tl > 1e-12 {
        if tl < mu_s * aperta {
            *x -= dt;
        } else {
            *x -= dt * (mu_k * aperta / tl).min(1.0);
        }
    }
    let sobra = if posta { 0.0 } else { mu_s * aperta - tl };
    Some(n * sobra.max(0.0))
}

/// Colisores parados que cada partícula pode alcançar no passo. As partículas são juntadas em células de
/// [`LADO`]; cada célula guarda os colisores que tocam a caixa dela com folga. Enquanto a partícula está na
/// caixa só esses importam; se sair, valem todos.
#[derive(Clone, Debug, Default)]
pub(crate) struct Perto {
    /// Célula de cada partícula.
    de: Vec<u32>,
    celulas: Vec<Celula>,
    itens: Vec<u32>,
}

#[derive(Clone, Debug)]
struct Celula {
    /// Onde a lista vale.
    caixa: Aabb,
    raio: f32,
    inicio: u32,
    fim: u32,
}

/// Lado das células, m.
const LADO: f32 = 1.0;
/// Com até estes colisores, conferir a caixa de todos é mais barato.
const POUCOS: usize = 6;

/// Prepara [`Perto`] com as posições do começo do passo.
pub(crate) fn achar_perto(sim: &mut Sim) {
    let mut q = std::mem::take(&mut sim.cache.perto);
    q.de.clear();
    q.celulas.clear();
    q.itens.clear();
    if sim.colliders.len() > POUCOS {
        let p = &sim.particles;
        let (kind, w) = (&sim.cache.kind, &sim.cache.w_cheio);
        let dt = sim.config.dt;
        let queda = 2.0 * sim.config.gravity.length() * dt * dt;
        // (o mapa só dá o número da célula; a ordem dele nunca é percorrida)
        let mut celula_de = std::collections::HashMap::<[i32; 3], u32>::new();
        q.de.reserve(p.len());
        for i in 0..p.len() {
            if kind[i] & K_GRID == 0 || w[i] <= 0.0 || !p.pos[i].is_finite() {
                q.de.push(u32::MAX);
                continue;
            }
            let x = p.pos[i];
            let c = (x / LADO).floor().as_ivec3().to_array();
            let k = *celula_de.entry(c).or_insert_with(|| {
                q.celulas.push(Celula {
                    caixa: Aabb::EMPTY,
                    raio: 0.0,
                    inicio: 0,
                    fim: 0,
                });
                q.celulas.len() as u32 - 1
            });
            let r = p.radius[i];
            let m = Vec3::splat(r + queda + 1.5 * p.vel[i].length() * dt);
            let c = &mut q.celulas[k as usize];
            c.caixa.grow(x - m);
            c.caixa.grow(x + m);
            c.raio = c.raio.max(r);
            q.de.push(k);
        }
        for c in &mut q.celulas {
            c.inicio = q.itens.len() as u32;
            let alcance = c.raio * FLUID_KERNEL_FACTOR;
            for (k, (col, m)) in sim.colliders.iter().zip(&sim.sono.marcas).enumerate() {
                if !longe(
                    sem_fundo(&col.shape),
                    &m.caixa,
                    c.caixa.min,
                    c.caixa.max,
                    alcance,
                ) {
                    q.itens.push(k as u32);
                }
            }
            c.fim = q.itens.len() as u32;
        }
    }
    let total = sim.colliders.len();
    let w = &sim.cache.w_cheio;
    sim.cache.stats.colisores_vistos = (0..w.len())
        .filter(|&i| w[i] > 0.0)
        .map(
            |i| match q.de.get(i).and_then(|&k| q.celulas.get(k as usize)) {
                Some(c) => c.fim - c.inicio,
                None => total as u32,
            },
        )
        .sum();
    sim.cache.perto = q;
}

impl Perto {
    /// Colisores que importam para `i`, que foi de `a` a `b`. `None`: todos.
    #[inline]
    fn de(&self, i: usize, a: Vec3, b: Vec3) -> Option<&[u32]> {
        let c = self.celulas.get(*self.de.get(i)? as usize)?;
        (c.caixa.contains(a) && c.caixa.contains(b))
            .then(|| &self.itens[c.inicio as usize..c.fim as usize])
    }

    /// Chama `f(k)`, em ordem, para os colisores que `i`, parada em `x`, pode tocar.
    #[inline]
    fn cada(&self, i: usize, x: Vec3, total: usize, mut f: impl FnMut(usize)) {
        match self.de(i, x, x) {
            Some(l) => l.iter().for_each(|&k| f(k as usize)),
            None => (0..total).for_each(f),
        }
    }
}

/// Projeta uma partícula para fora dos colisores parados e depois dos móveis. `reage` recebe, para
/// cada colisor móvel tocado, o índice dele, o ponto e o deslocamento que ele causou.
#[inline]
fn colidir(
    sim: &Sim,
    x: &mut Vec3,
    i: usize,
    mu_i: f32,
    h: f32,
    mut reage: impl FnMut(&ColPasso, Vec3, Vec3),
) -> Vec3 {
    let mut firme = Vec3::ZERO;
    let (prev, r, k) = (
        sim.particles.prev[i],
        sim.particles.radius[i],
        sim.cache.kind[i],
    );
    let liquid = k & K_LIQUID != 0;
    let sai = if k & (K_LIQUID | K_GRANULAR) != 0 {
        1.0
    } else {
        DEPENETRATION_RATE * h
    };
    let posta = sim.particles.flags[i].0 >> ParticleFlags::SAINDO != 0;
    let mu = |m: MaterialId| pair_friction(mu_i, sim.materials.get(m).friction, liquid);
    let perto = &sim.cache.perto;
    let mut lista = perto.de(i, prev, *x);
    let mut q = 0;
    loop {
        let k = match lista {
            Some(l) if q < l.len() => l[q] as usize,
            None if q < sim.colliders.len() => q,
            _ => break,
        };
        q += 1;
        let (c, m) = (&sim.colliders[k], &sim.sono.marcas[k]);
        if !longe(sem_fundo(&c.shape), &m.caixa, prev, *x, r)
            && !sim.cache.salas.outra(i, k)
            && let Some(sobra) = resolver(x, prev, r, mu(c.material), sai, posta, &c.shape)
        {
            firme += sobra;
            if lista.is_some() && perto.de(i, prev, *x).is_none() {
                // empurrada para fora da caixa da lista: confere todos os seguintes
                (lista, q) = (None, k + 1);
            }
        }
    }
    for c in &sim.cache.cols[(k & K_RAPIDA != 0) as usize] {
        let p = c.levar(prev);
        if longe(c.sem_fundo(), &c.caixa, p, *x, r) || c.sala != sim.cache.salas.sala(i) {
            continue;
        }
        let antes = *x;
        if resolver(x, p, r, mu(c.material), 1.0, false, &c.forma).is_some() {
            reage(c, *x, *x - antes);
        }
    }
    firme
}

/// Chama `f(distância, normal)` para os colisores a menos de `alcance` de `x`, os parados e depois os
/// móveis.
#[inline]
pub(crate) fn perto(
    parados: &[crate::collider::StaticCollider],
    marcas: &[crate::sono::MarcaColisor],
    moveis: &[ColPasso],
    salas: &crate::salas::Salas,
    i: usize,
    x: Vec3,
    alcance: f32,
    f: &mut dyn FnMut(f32, Vec3),
) {
    let mut ver = |forma: &dyn Superficie| {
        if !forma.fora_de_alcance(x) {
            let (d, n) = forma.sdf(x);
            if d < alcance {
                f(d, n);
            }
        }
    };
    for (k, (c, m)) in parados.iter().zip(marcas).enumerate() {
        if !longe(sem_fundo(&c.shape), &m.caixa, x, x, alcance) && !salas.outra(i, k) {
            ver(&c.shape);
        }
    }
    for c in moveis {
        if !longe(c.sem_fundo(), &c.caixa, x, x, alcance) && c.sala == salas.sala(i) {
            ver(&c.forma);
        }
    }
}

/// Soma um impulso ao acumulado de um colisor móvel.
fn acumular(acum: &[AtomicI64], c: &ColPasso, ponto: Vec3, j: Vec3, contato: bool) {
    let t = (ponto - c.centro1).cross(j);
    let a = &acum[c.indice * ACUM_POR_COLISOR..][..ACUM_POR_COLISOR];
    for (a, v) in a.iter().zip([j.x, j.y, j.z, t.x, t.y, t.z]) {
        a.fetch_add((v * ACUM_ESCALA) as i64, Ordering::Relaxed);
    }
    a[6].fetch_add(contato as i64, Ordering::Relaxed);
}

/// Vista atômica de um vetor de inteiros.
fn atomicos(v: &mut [i64]) -> &[AtomicI64] {
    // SAFETY: `AtomicI64` tem o mesmo tamanho, alinhamento e representação de `i64`, e o empréstimo
    // exclusivo garante que ninguém mais acessa os itens enquanto a vista existir.
    unsafe { std::slice::from_raw_parts(v.as_mut_ptr().cast::<AtomicI64>(), v.len()) }
}

/// Vista atômica dos pedidos de acordar.
pub(crate) fn pedidos(v: &mut [bool]) -> &[AtomicBool] {
    // SAFETY: `AtomicBool` tem a mesma representação de `bool`; empréstimo exclusivo.
    unsafe { std::slice::from_raw_parts(v.as_mut_ptr().cast::<AtomicBool>(), v.len()) }
}

/// Fração da penetração do par que `i` desfaz numa passada de Jacobi, por divisão de massa (Tonge et
/// al. 2012): cada corpo é repartido entre os seus contatos, então conta com `w × n`. O impulso
/// `min(ω / (w_i n_i + w_j n_j), 1 / (w_i + w_j))` é o mesmo dos dois lados, e uma pedra com centenas
/// de contatos não amolece o de cada grão (dividir tudo pelo maior `n` amolecia).
#[inline]
pub(crate) fn pair_share(wi: f32, wj: f32, ni: u32, nj: u32) -> f32 {
    let dividido = CONTACT_OMEGA / (wi * ni.max(1) as f32 + wj * nj.max(1) as f32);
    wi * dividido.min(1.0 / (wi + wj))
}

/// Contatos ativos (penetração ou coesão granular) da partícula `i` com vizinhos que podem se
/// mover junto (`w_i + w_j > 0`).
#[inline]
fn contact_count(sim: &Sim, i: usize) -> u32 {
    let p = &sim.particles;
    let cache = &sim.cache;
    let info = &cache.info;
    let pi = info[i];
    if pi.kind & K_GRID == 0 || pi.w <= 0.0 {
        return 0;
    }
    let xi = p.pos[i];
    let mut n = 0u32;
    let perto = |j: usize| {
        let range = (pi.radius + info[j].radius) * INTERACTION_FACTOR;
        (xi - p.pos[j]).length_squared() < range * range
    };
    cada_perto(cache.listas().contatos(i), perto, |j| {
        let pj = &info[j];
        if pair_kind(pi.kind, pj.kind, pi.body, pj.body) != PAIR_CONTACT {
            return;
        }
        let rsum = pi.radius + pj.radius;
        let toca = (xi - p.pos[j]).length_squared() < rsum * rsum;
        if toca || (pi.kind & pj.kind & K_GRANULAR != 0 && 0.5 * (pi.coh + pj.coh) > 0.0) {
            n += 1;
        }
    });
    n
}

/// Correção de contato de uma partícula (soma em ordem fixa de vizinhos). As vizinhas dormindo que
/// ela empurra são marcadas em `acorda`.
#[inline]
fn contact_delta(sim: &Sim, sub: Sub, count: &[u32], acorda: &[AtomicBool], i: usize) -> Vec3 {
    let p = &sim.particles;
    let cache = &sim.cache;
    let info = &cache.info;
    let pi = info[i];
    let ki = pi.kind;
    if ki & K_GRID == 0 || ki & K_SLEEP != 0 {
        return Vec3::ZERO;
    }
    let wi = pi.w;
    // uma cinemática não é corrigida, mas acorda quem ela empurra
    if wi <= 0.0 && ki & K_KINEMATIC == 0 {
        return Vec3::ZERO;
    }
    let xi = p.pos[i];
    let ri = pi.radius;
    let dxi = xi - p.prev[i];
    let ni = count[i];
    let mut d = Vec3::ZERO;
    let wake_speed = sim.config.wake_speed;
    let mut lote = Contatos::default();
    let perto = |j: usize| {
        let range = (ri + info[j].radius) * INTERACTION_FACTOR;
        (xi - p.pos[j]).length_squared() < range * range
    };
    cada_perto(cache.listas().contatos(i), perto, |j| {
        let pj = &info[j];
        let kj = pj.kind;
        let rsum = ri + pj.radius;
        let range = rsum * INTERACTION_FACTOR;
        let dv = xi - p.pos[j];
        let dist2 = dv.length_squared();
        let devagar = dist2 < rsum * rsum && postos_dentro(sim, i, j);
        // o caso comum vai em lote
        if !devagar
            && kj & (K_SLEEP | K_GAS) == 0
            && ki & K_GAS == 0
            && wi > 0.0
            && dist2 > 1e-12 * rsum * rsum
        {
            if pair_kind(ki, kj, pi.body, pj.body) != PAIR_CONTACT {
                return;
            }
            let k = lote.n;
            por(&mut lote.d, k, dv);
            por(&mut lote.u, k, dxi - (p.pos[j] - p.prev[j]));
            lote.rsum[k] = rsum;
            lote.wj[k] = pj.w;
            lote.cj[k] = count[j].max(1) as f32;
            lote.mu[k] = pair_friction(pi.mu, pj.mu, (ki | kj) & K_LIQUID != 0);
            lote.coh[k] = if ki & kj & K_GRANULAR != 0 {
                (0.5 * (pi.coh + pj.coh)).max(0.0)
            } else {
                0.0
            };
            lote.n += 1;
            if lote.n == LARGURA {
                d += lote.corrigir(wi, ni);
            }
            return;
        }
        let dist = dist2.sqrt();
        let n = if dist > 1e-6 * rsum {
            dv / dist
        } else {
            fallback_normal(i, j)
        };
        let pk = pair_kind(ki, kj, pi.body, pj.body);
        if kj & K_SLEEP != 0 && dist < rsum * (1.0 + 2.0 * CONTACT_SLOP) {
            let depressa = -p.vel[i].dot(n) > wake_speed;
            // grão, pedra ou gota que bate numa estrutura: quem decide é o impulso, antes do passo ([`crate::sono`])
            let solta = cache.solta_em_ligada(i, j);
            let bate = depressa && !solta;
            let afunda = pk == PAIR_CONTACT
                && !(solta && depressa)
                && rsum - dist > WAKE_PENETRATION * ri.min(pj.radius);
            // o apoio de quem dorme em cima está saindo do lugar
            let g = sim.config.gravity;
            let lim = 2.0 * sim.config.limiar_sono;
            // (num líquido, qualquer vizinha que escorre abre espaço)
            // (a gota que pinga do beiral não segura ninguém; a água funda, sim)
            let pinga =
                solta && ki & K_LIQUID != 0 && cache.density[i] < 1.0 - LIQUID_SURFACE_DENSITY;
            let apoio = (n.dot(g) > 0.3 * g.length() || kj & K_LIQUID != 0)
                && !pinga
                && p.vel[i].length_squared() > lim * lim;
            if bate || afunda || apoio {
                acorda[j].store(true, Ordering::Relaxed);
            }
            // a água que dorme só se move no passo seguinte: até lá, quem bate nela passa. Contada como parada, uma
            // gota pararia uma bola 20 vezes mais pesada
            if bate && kj & K_LIQUID != 0 {
                return;
            }
        }
        if pk == PAIR_NONE || wi <= 0.0 {
            return;
        }
        let wj = pj.w;
        if pk == PAIR_GAS {
            d += n * ((range - dist) * GAS_REPULSION * (wi / (wi + wj)));
            return;
        }
        let s = pair_share(wi, wj, ni, count[j]);
        if dist < rsum {
            let dx = dxi - (p.pos[j] - p.prev[j]);
            let dn = dx.dot(n);
            let pen = rsum - dist;
            // a correção vira velocidade: quem foi posto dentro de outro se afasta devagar, e o atrito segue o da
            // sobreposição inteira
            let empurra = if devagar {
                let antes = (p.vel[i] - p.vel[j]).dot(n);
                let e = 0.5 * (pi.rest + pj.rest);
                let abre = antes.max(-e * antes).max(DEPENETRATION_SPEED);
                pen.min((abre * sub.de(ki).min(sub.de(kj)) - dn).max(0.0))
            } else {
                pen
            };
            d += n * (empurra * s);
            let mu_k = pair_friction(pi.mu, pj.mu, (ki | kj) & K_LIQUID != 0);
            let mu_s = mu_k * STATIC_FRICTION_FACTOR;
            let dt = dx - n * dn;
            let tl = dt.length();
            if tl > 1e-12 {
                if tl < mu_s * pen {
                    d -= dt * s;
                } else {
                    d -= dt * ((mu_k * pen / tl).min(1.0) * s);
                }
            }
        } else if ki & kj & K_GRANULAR != 0 {
            let coh = 0.5 * (pi.coh + pj.coh);
            if coh > 0.0 {
                d -= n * cohesion_pull(dist, rsum, coh, s);
            }
        }
    });
    if lote.n > 0 {
        d += lote.corrigir(wi, ni);
    }
    // os pares de líquido com líquido ficam fora dos contatos: quem escorre passa por eles só para acordar as
    // vizinhas que dormem
    let lim = (2.0 * sim.config.limiar_sono).min(wake_speed);
    if ki & K_LIQUID != 0 && p.vel[i].length_squared() > lim * lim {
        for &j in cache.listas().liquidos(i) {
            let j = j as usize;
            if info[j].kind & K_SLEEP != 0 && perto(j) {
                acorda[j].store(true, Ordering::Relaxed);
            }
        }
    }
    d
}

/// O par é de sólidos de corpos diferentes.
#[inline]
fn entre_corpos(a: &PInfo, b: &PInfo) -> bool {
    (a.kind | b.kind) & (K_LIQUID | K_GAS | K_GRANULAR) == 0
        && (a.body != b.body || !a.body.is_some())
}

/// O par já começou o subpasso sobreposto em mais que `parte` do raio menor.
#[inline]
fn sobrepostos(sim: &Sim, i: usize, j: usize, parte: f32) -> bool {
    let (a, b) = (sim.cache.info[i].radius, sim.cache.info[j].radius);
    let p = &sim.particles;
    a + b - p.prev[i].distance(p.prev[j]) > parte * a.min(b)
}

/// O par já começou o subpasso sobreposto.
#[inline]
fn ja_sobrepostos(sim: &Sim, i: usize, j: usize) -> bool {
    sobrepostos(sim, i, j, SAIU)
}

/// O par é de sólidos do mesmo corpo.
#[inline]
fn do_mesmo_corpo(a: &PInfo, b: &PInfo) -> bool {
    (a.kind | b.kind) & (K_LIQUID | K_GAS | K_GRANULAR) == 0 && a.body == b.body && a.body.is_some()
}

/// As duas são do mesmo grupo rígido.
#[inline]
fn mesmo_grupo(sim: &Sim, i: usize, j: usize) -> bool {
    let g = &sim.cache.group_of;
    g.get(i)
        .is_some_and(|&a| a != u32::MAX && g.get(j) == Some(&a))
}

/// Um dos dois foi posto dentro do outro ([`ParticleFlags::ENTRE`]). Batida não conta: quem chega andando nunca ganha a
/// marca. No primeiro subpasso ela ainda não foi conferida, e vale a sobreposição.
///
/// As peças de um corpo só podem nascer umas dentro das outras ([`super::Topology::encavalada`]). No mesmo grupo rígido
/// isso vale sempre para elas: desfeita de uma vez, a sobreposição empurrava as partículas para fora da forma até o dano
/// partir as ligações de uma estrutura parada. A que se solta leva a marca, e não é lançada pelas que a cercavam.
#[inline]
fn postos_dentro(sim: &Sim, i: usize, j: usize) -> bool {
    let (a, b) = (sim.particles.flags[i], sim.particles.flags[j]);
    if !entre_corpos(&sim.cache.info[i], &sim.cache.info[j]) {
        return do_mesmo_corpo(&sim.cache.info[i], &sim.cache.info[j])
            && if mesmo_grupo(sim, i, j) {
                sim.cache.encavalada[i]
                    && sim.cache.encavalada[j]
                    && sobrepostos(sim, i, j, PECA_DENTRO)
            } else {
                a.with(b).contains(ParticleFlags::ENTRE) && ja_sobrepostos(sim, i, j)
            };
    }
    a.with(b).contains(ParticleFlags::ENTRE)
        || (a.contains(ParticleFlags::POSTA) || b.contains(ParticleFlags::POSTA))
            && ja_sobrepostos(sim, i, j)
}

/// Atrito de um par: a média dos dois materiais; com um líquido no par, o menor dos dois (a
/// água escorre sobre a rocha: com a média, 0,02 da água e 0,6 do chão davam 0,31 e a água
/// grudava no chão e nas paredes como areia).
#[inline]
pub(crate) fn pair_friction(mu_a: f32, mu_b: f32, liquid: bool) -> f32 {
    if liquid {
        mu_a.min(mu_b)
    } else {
        0.5 * (mu_a + mu_b)
    }
}

/// Contatos (Jacobi com divisão de massa por par) e depois colisores. A contagem de contatos que dá a
/// escala é sempre a das posições desta passada.
pub(crate) fn solve_contacts(sim: &mut Sim, sub: Sub) {
    let mut count = std::mem::take(&mut sim.cache.ccount);
    let mut delta = std::mem::take(&mut sim.cache.delta);
    let mut wake = std::mem::take(&mut sim.cache.wake);
    {
        let s: &Sim = sim;
        let n = count.len();
        if !sub.completo {
            // quem não participa não conta contatos
            count.fill(0);
        }
        let c = SlicePtr::new(&mut count);
        // SAFETY (os dois laços): cada índice uma vez.
        por_ativa(&s.cache, n, sub, super::PAR_HEAVY, |i| unsafe {
            *c.get(i) = contact_count(s, i);
        });
        let (cnt, acorda) = (&count, pedidos(&mut wake));
        let d = SlicePtr::new(&mut delta);
        por_ativa(&s.cache, n, sub, super::PAR_HEAVY, |i| unsafe {
            *d.get(i) = contact_delta(s, sub, cnt, acorda, i);
        });
    }
    let contatos: u64 = count.iter().map(|&c| c as u64).sum();
    sim.cache.wake = wake;
    sim.cache.ccount = count;
    sim.cache.stats.contacts = (contatos / 2) as u32;
    aplicar_e_colidir(sim, sub, &delta, false);
    sim.cache.delta = delta;
}

/// Soma as correções e projeta nos colisores, e guarda em `cache.firme` o atrito que sobrou a cada partícula de corpo
/// rígido. `pbf`: segunda projeção do subpasso, só dos líquidos e sem atrito (o PBF acabou de empurrá-los, talvez para dentro de uma parede).
pub(crate) fn aplicar_e_colidir(sim: &mut Sim, sub: Sub, delta: &[Vec3], pbf: bool) {
    let is2d = sim.config.dim == Dim::D2;
    let pz = sim.config.plane_z;
    let mut pos = std::mem::take(&mut sim.particles.pos);
    let mut acum = std::mem::take(&mut sim.cache.acum);
    let mut firme = std::mem::take(&mut sim.cache.firme);
    {
        let s: &Sim = sim;
        let firme = SlicePtr::new(&mut firme);
        let acum = atomicos(&mut acum);
        let (w, kind, info) = (&s.cache.w, &s.cache.kind, &s.cache.info);
        let inv_mass = &s.particles.inv_mass;
        let sem_colisor = s.colliders.is_empty() && s.moveis.is_empty();
        let body = |(i, x): (usize, &mut Vec3)| {
            if w[i] <= 0.0 || (pbf && kind[i] & K_LIQUID == 0) {
                return;
            }
            *x += delta[i];
            if !sem_colisor && kind[i] & K_GRID != 0 {
                let mu = if pbf { 0.0 } else { info[i].mu };
                let sobra = colidir(s, x, i, mu, sub.de(kind[i]), |c, ponto, dx| {
                    // a troca com líquidos vem da pressão e do arrasto (`flutuacao`)
                    if kind[i] & K_LIQUID == 0 {
                        let j = dx * (-1.0 / (inv_mass[i] * sub.de(kind[i])));
                        acumular(acum, c, ponto, j, true);
                    }
                });
                if !pbf {
                    // SAFETY: cada índice uma vez.
                    unsafe { *firme.get(i) = sobra };
                }
            }
            if is2d {
                x.z = pz;
            }
        };
        let n = pos.len();
        let x = SlicePtr::new(&mut pos);
        // SAFETY: cada índice uma vez.
        por_ativa(&s.cache, n, sub, super::PAR_LIGHT, |i| {
            body((i, unsafe { x.get(i) }))
        });
    }
    sim.particles.pos = pos;
    sim.cache.acum = acum;
    sim.cache.firme = firme;
}

/// Quanto tirar da velocidade `v` de um corpo que saiu de sobreposições a `saiu` m/s: o que ele ganhou nesse rumo
/// sobre a de `antes` e sobre a `do_outro`, de quem o tirou, até o que a saída explica.
///
/// Sair de uma sobreposição muda a posição, e não a velocidade: vale para o chão, para o sólido parado e para quem
/// anda, em corpo inteiro ou partícula só. O que outros corpos deram a ele fica, e parado sobre o apoio ele não ganhou
/// nada: o peso de cima continua sustentado.
#[inline]
fn devolver(v: Vec3, antes: Vec3, saiu: Vec3, do_outro: f32) -> Vec3 {
    let s = saiu.length();
    if s < 1e-9 {
        return Vec3::ZERO;
    }
    let n = saiu / s;
    n * (v.dot(n) - antes.dot(n).max(do_outro).max(0.0)).clamp(0.0, s)
}

/// [`devolver`] de cada corpo rígido, no ponto por onde ele sai e com o movimento do corpo inteiro: só a camada que toca
/// saiu, mas a forma leva o resto junto. O que se tira é um impulso nesse ponto, então quem sai por uma ponta perde
/// também o giro que ela lhe deu.
///
/// `mexe` diz, por grupo, se algum membro está marcado ou foi tirado de algum lugar: nos outros não há o que fazer, e
/// percorrer todos os corpos acordados a cada subpasso custava até 3% do passo.
fn devolver_grupos(sim: &Sim, out: &mut [VelOut], mexe: &[AtomicU8]) {
    let (p, cache) = (&sim.particles, &sim.cache);
    for &(g, _) in &cache.grupos {
        if mexe[g as usize].load(Ordering::Relaxed) & SAI == 0 {
            continue;
        }
        let grupo = &sim.constraints.shape[g as usize];
        let membros = || {
            let dele = |&k: &usize| cache.w[k] > 0.0 && cache.group_of[k] == g;
            grupo.particles.iter().map(|&k| k as usize).filter(dele)
        };
        let marcada = |o: &VelOut| o.flags.0 >> ParticleFlags::SAINDO != 0;
        if membros().any(|k| marcada(&out[k])) && !membros().any(|k| out[k].dentro) {
            for k in membros() {
                out[k].flags.remove(ParticleFlags::POSTA);
            }
        }
        // um corpo rígido está dentro de outro por inteiro, e não só pela camada que toca
        if membros().any(|k| out[k].flags.contains(ParticleFlags::ENTRE)) {
            for k in membros() {
                if marcada(&out[k]) {
                    out[k].flags.insert(ParticleFlags::ENTRE);
                }
            }
        }
        if membros().all(|k| out[k].saiu == Vec3::ZERO) {
            continue;
        }
        let origem = p.pos[grupo.particles[0] as usize];
        let (mut m, mut peso) = (0.0f32, 0.0f32);
        let (mut v, mut antes, mut saiu) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        let (mut centro, mut ponto) = (Vec3::ZERO, Vec3::ZERO);
        for k in membros() {
            let (mk, x) = (1.0 / cache.w[k], p.pos[k] - origem);
            let pk = out[k].saiu.length() * mk;
            m += mk;
            v += out[k].v * mk;
            antes += p.vel[k] * mk;
            saiu += out[k].saiu * mk;
            centro += x * mk;
            ponto += x * pk;
            peso += pk;
        }
        let n = saiu.normalize_or_zero();
        let (v, antes, centro) = (v / m, antes / m, centro / m);
        // momento angular de agora e de antes, e a inércia
        let (mut l, mut l0) = (Vec3::ZERO, Vec3::ZERO);
        let (mut diag, mut fora) = (Vec3::ZERO, Vec3::ZERO);
        for k in membros() {
            let (mk, x) = (1.0 / cache.w[k], p.pos[k] - origem - centro);
            l += x.cross(out[k].v) * mk;
            l0 += x.cross(p.vel[k]) * mk;
            let q = x * x;
            diag += Vec3::new(q.y + q.z, q.x + q.z, q.x + q.y) * mk;
            fora -= Vec3::new(x.x * x.y, x.x * x.z, x.y * x.z) * mk;
        }
        let braco = (ponto / peso - centro).cross(n);
        let gira = resolver_inercia(diag, fora, braco);
        let s = membros().map(|k| out[k].saiu.dot(n)).fold(0.0, f32::max);
        let do_outro = membros().map(|k| out[k].do_outro).fold(0.0, f32::max);
        let agora = v.dot(n) + l.dot(gira);
        let certa = (antes.dot(n) + l0.dot(gira)).max(do_outro).max(0.0);
        let j = (agora - certa).clamp(0.0, s) / (1.0 / m + braco.dot(gira));
        let (dv, dw) = (n * (j / m), gira * j);
        // o corpo inteiro depois disso: o que quem saiu ainda tem além dele é tremor de dentro do corpo, e volta para o
        // corpo como o mesmo impulso
        let corpo = v - dv;
        let giro = resolver_inercia(diag, fora, l) - dw;
        if !(corpo.is_finite() && giro.is_finite()) {
            continue;
        }
        let (mut p_solto, mut em) = (0.0f32, Vec3::ZERO);
        for k in membros() {
            let x = p.pos[k] - origem - centro;
            out[k].v -= dv + dw.cross(x);
            let teto = out[k].saiu.dot(n).max(0.0);
            let u = (out[k].v - corpo - giro.cross(x)).dot(n).clamp(0.0, teto);
            out[k].v -= n * u;
            p_solto += u / cache.w[k];
            em += x * (u / cache.w[k]);
        }
        if p_solto > 0.0 {
            let dw = resolver_inercia(diag, fora, em.cross(n));
            for k in membros() {
                out[k].v += n * (p_solto / m) + dw.cross(p.pos[k] - origem - centro);
            }
        }
    }
}

/// Marcas de cada corpo rígido em [`update_velocities`]: sai de uma sobreposição, e tem apoio que não desliza.
const SAI: u8 = 1;
const FIRME: u8 = 2;

/// Segura no lugar o corpo rígido apoiado em colisores parados enquanto o atrito basta.
///
/// O atrito de cada partícula só para a que toca, e a forma reparte essa parada com as outras: por subpasso o corpo
/// perdia só a parte do movimento que cabe à camada de baixo, e numa ladeira descia para sempre, tanto mais depressa
/// quanto menos partículas tocassem. Aqui o que falta para o apoio parar é dado ao corpo inteiro, como um impulso no
/// meio do apoio e um giro em torno da normal, até o que sobra do atrito estático das partículas que não deslizam.
/// Tombar, rolar e sair do chão não mudam, e o corpo nunca ganha energia aqui.
///
/// O apoio também não segura mais que o peso do corpo. Quem é empurrado contra o chão entra nele, e essa entrada não é
/// carga: contada como tal, ela prendia o corpo contra quem o empurra, cada vez mais fundo, e ele saltava ao se soltar.
///
/// Quem ainda está saindo de onde foi posto não é seguro: a camada que sai não diz quanto o peso aperta.
fn segurar_grupos(sim: &mut Sim, sub: Sub, out: &mut [VelOut], mexe: &[AtomicU8]) {
    let g_abs = sim.config.gravity.length();
    let (p, cache) = (&mut sim.particles, &sim.cache);
    for &(g, _) in &cache.grupos {
        if mexe[g as usize].load(Ordering::Relaxed) & FIRME == 0 {
            continue;
        }
        let grupo = &sim.constraints.shape[g as usize];
        let membros = || {
            let dele = |&k: &usize| cache.w[k] > 0.0 && cache.group_of[k] == g;
            grupo.particles.iter().map(|&k| k as usize).filter(dele)
        };
        let origem = p.pos[grupo.particles[0] as usize];
        let (mut m, mut peso, mut pesa) = (0.0f32, 0.0f32, 0.0f32);
        let (mut v, mut aperta) = (Vec3::ZERO, Vec3::ZERO);
        let (mut centro, mut ponto) = (Vec3::ZERO, Vec3::ZERO);
        for k in membros() {
            let (mk, x) = (1.0 / cache.w[k], p.pos[k] - origem);
            // N·s
            let h = sub.de(cache.kind[k]);
            let f = cache.firme[k] * (mk / h);
            let fl = f.length();
            m += mk;
            pesa += mk * h * g_abs;
            v += out[k].v * mk;
            aperta += f;
            centro += x * mk;
            ponto += x * fl;
            peso += fl;
        }
        let segura = aperta.length();
        let teto = segura.min(pesa);
        if teto <= 0.0 {
            continue;
        }
        let (n, v, centro) = (aperta / segura, v / m, centro / m);
        let ponto = ponto / peso;
        let (mut l, mut torce) = (Vec3::ZERO, 0.0f32);
        let (mut diag, mut fora) = (Vec3::ZERO, Vec3::ZERO);
        for k in membros() {
            let (mk, x) = (1.0 / cache.w[k], p.pos[k] - origem - centro);
            l += x.cross(out[k].v) * mk;
            let q = x * x;
            diag += Vec3::new(q.y + q.z, q.x + q.z, q.x + q.y) * mk;
            fora -= Vec3::new(x.x * x.y, x.x * x.z, x.y * x.z) * mk;
            let f = cache.firme[k].length();
            if f > 0.0 {
                torce += f * (mk / sub.de(cache.kind[k])) * (x + centro - ponto).length();
            }
        }
        let giro = resolver_inercia(diag, fora, l);
        let braco = ponto - centro;
        let u = v + giro.cross(braco);
        let u = u - n * u.dot(n);
        let ul = u.length();
        let (mut dv, mut dw, mut resta) = (Vec3::ZERO, Vec3::ZERO, 1.0);
        if ul > 1e-9 {
            let t = u / ul;
            let a = braco.cross(t);
            let gira = resolver_inercia(diag, fora, a);
            let j = (ul / (1.0 / m + a.dot(gira))).min(teto);
            (dv, dw, resta) = (t * (j / m), gira * j, 1.0 - j / teto);
        }
        let gira = resolver_inercia(diag, fora, n);
        let solto = n.dot(gira);
        if solto > 0.0 {
            let teto = torce * (teto / segura) * resta;
            dw += gira * ((giro - dw).dot(n) / solto).clamp(-teto, teto);
        }
        if !(dv.is_finite() && dw.is_finite()) {
            continue;
        }
        for k in membros() {
            let d = dv + dw.cross(p.pos[k] - origem - centro);
            // (quem já estava parada também recebe: a média do corpo é que tem de parar)
            if std::mem::take(&mut out[k].parada) {
                p.pos[k] = p.prev[k];
            }
            out[k].v -= d;
            p.pos[k] -= d * sub.de(cache.kind[k]);
        }
    }
}

/// `I⁻¹ b`, com a inércia dada pela diagonal e por (xy, xz, yz). Um corpo de uma linha só não gira em torno dela: a
/// pequena parcela somada à diagonal deixa a conta existir.
fn resolver_inercia(diag: Vec3, fora: Vec3, b: Vec3) -> Vec3 {
    let t = diag.x + diag.y + diag.z;
    if t <= 0.0 {
        return Vec3::ZERO;
    }
    let d = diag / t + Vec3::splat(1e-4);
    let f = fora / t;
    let c0 = Vec3::new(d.x, f.x, f.y);
    let c1 = Vec3::new(f.x, d.y, f.z);
    let c2 = Vec3::new(f.y, f.z, d.z);
    let r = Vec3::new(
        c1.cross(c2).dot(b),
        c2.cross(c0).dot(b),
        c0.cross(c1).dot(b),
    );
    r / (c0.dot(c1.cross(c2)) * t)
}

/// Maior velocidade com que quem vem a `a` pode sair da batida com quem vem a `b`: `s` é `1 + e` vezes a parte da massa
/// de `b`, e ele sai com `(1 - s) a + s b`.
fn teto_da_batida(a: Vec3, b: Vec3, s: f32) -> f32 {
    let (a, b) = (a.length(), b.length());
    if s > 1.0 {
        (s - 1.0) * a + s * b
    } else {
        a.max(b)
    }
}

/// Saída da fase de velocidades de uma partícula.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct VelOut {
    v: Vec3,
    /// Velocidade que sair de sobreposições com colisores deu a quem é de um corpo rígido ([`devolver`]).
    saiu: Vec3,
    /// Velocidade de quem o tirou, nesse rumo: um elevador ainda leva quem sai de dentro dele.
    do_outro: f32,
    /// Marcadores depois do subpasso ([`ParticleFlags::POSTA`]).
    flags: ParticleFlags,
    /// Marcada e ainda dentro de um colisor parado ou de outro corpo.
    dentro: bool,
    rec: ImpactRec,
    damage: f32,
    /// Sólido apoiado e quase parado: volta para onde estava no começo do subpasso.
    parada: bool,
    /// Pasta (limite de escoamento ou adesão): a posição acompanha a velocidade corrigida, senão o que
    /// a gravidade andou no subpasso ficaria e a lama parada escorreria.
    pasta: bool,
}

/// Velocidade final de uma partícula: restituição (contatos e colisores), XSPH e limite.
#[inline]
fn velocity_gather(sim: &Sim, i: usize, sub: Sub, acum: &[AtomicI64]) -> VelOut {
    // velocidade nova `(x - prev) / h` (calculada na hora para os vizinhos, sem passada extra)
    let p0 = &sim.particles;
    let c0 = &sim.cache;
    let (ih, ihl) = (1.0 / sub.h, 1.0 / sub.hl);
    // (quem não se move neste subpasso fica com a velocidade que tem; fixas e dormindo têm zero)
    let vel_new = |j: usize| -> Vec3 {
        if c0.w[j] > 0.0 {
            (p0.pos[j] - p0.prev[j]) * if c0.kind[j] & K_RAPIDA != 0 { ih } else { ihl }
        } else {
            p0.vel[j]
        }
    };
    let p = &sim.particles;
    let cache = &sim.cache;
    let ki = cache.kind[i];
    let wi = cache.w[i];
    if wi <= 0.0 {
        return VelOut {
            v: vel_new(i),
            ..Default::default()
        };
    }
    let h = sub.de(ki);
    let mats = &sim.materials;
    let cfg = &sim.config;
    // apoios: contatos com o que está parado ou se move livre (encostada numa cinemática ou num
    // colisor em movimento, a partícula acompanha e não é travada)
    let (mut apoios, mut levada, mut carga) = (0u32, false, 0.0f32);
    let xi = p.pos[i];
    let ri = p.radius[i];
    let mi = mats.get(p.material[i]);
    let vi_old = p.vel[i];
    let vi = vel_new(i);
    let thr = 2.0 * cfg.gravity.length() * h + 1e-4;
    let mut dv_c = Vec3::ZERO;
    let cnt = &cache.ccount;
    let mut xsph = Vec3::ZERO;
    let mut rec = ImpactRec::default();
    let liquid_i = ki & K_LIQUID != 0;
    let norm = cache.fluid;
    let planar = norm.planar;
    let s_i = if liquid_i { norm.rest(ri) } else { 1.0 };
    // pasta: velocidade em volta no começo do subpasso e altura da coluna que ela sustenta
    let escoamento = if liquid_i {
        cache.rheo[i].yield_stress
    } else {
        0.0
    };
    let g = cfg.gravity.length().max(1.0);
    let coluna = |k: usize| -cache.pbf_lambda[k] * cache.w[k] / (h * h * g);
    let (mut v_volta, mut h_volta, mut w_volta) = (vi_old, 0.0f32, 1.0f32);
    if escoamento > 0.0 {
        h_volta = coluna(i);
    }
    // atrito da água rasa no chão que ela molha: na parede ela escorre
    let raso = ((1.0 - cache.density[i]) / LIQUID_SURFACE_DENSITY).clamp(0.0, 1.0);
    let baixo = cfg.gravity.normalize_or_zero();
    // altura da lâmina ali: a camada de `i` e a coluna que a pressão em volta sustenta
    let altura = || {
        let nucleo = |j: usize| {
            let hk = pair_kernel(ri, cache.info[j].radius);
            (xi - p.pos[j]).length_squared() < hk * hk
        };
        let (mut col, mut peso) = (coluna(i), 1.0f32);
        cada_perto(cache.listas().liquidos(i), nucleo, |j| {
            let hk = pair_kernel(ri, cache.info[j].radius);
            let w = poly6((xi - p.pos[j]).length_squared(), hk, planar) / s_i;
            col += coluna(j) * w;
            peso += w;
        });
        2.0 * ri + col / peso
    };
    // o grão não sai mais depressa do que a maior das batidas o lançaria: as correções de várias vizinhas somadas
    // passavam disso. `no_monte`: só toca grãos e colisores
    let grao = ki & K_GRANULAR != 0;
    let mut teto_grao = vi_old.length().max(GRAIN_SLACK);
    let mut no_monte = true;
    let solta = if grao {
        GRAIN_SLACK
    } else {
        DEPENETRATION_SPEED
    };
    let mut dv_adesao = Vec3::ZERO;
    let mut dv_camada = Vec3::ZERO;
    let (mut segura, mut no_solido) = (0.0f32, false);
    // quem foi posto no lugar confere se está dentro de outro corpo
    let confere =
        p.flags[i].contains(ParticleFlags::POSTA) || p.flags[i].contains(ParticleFlags::ENTRE);
    let mut entre = false;
    // peça que se soltou de um corpo e ainda está dentro das outras dele
    let marcada = p.flags[i].contains(ParticleFlags::ENTRE);
    let mut na_peca = false;
    if ki & K_GRID != 0 {
        let listas = cache.listas();
        if liquid_i {
            let nucleo = |j: usize| {
                let hk = pair_kernel(ri, cache.info[j].radius);
                (xi - p.pos[j]).length_squared() < hk * hk
            };
            cada_perto(listas.liquidos(i), nucleo, |j| {
                let hk = pair_kernel(ri, cache.info[j].radius);
                let dist2 = (xi - p.pos[j]).length_squared();
                let peso = poly6(dist2, hk, planar) / s_i;
                xsph += (vel_new(j) - vi) * peso;
                if escoamento > 0.0 {
                    // Bingham entre camadas: até o limite de escoamento, a tensão na área comum (um quarto
                    // da seção: quatro vizinhas cruzam cada plano) iguala as velocidades
                    let rs = ri + p.radius[j];
                    if dist2 < rs * rs * INTERACTION_FACTOR * INTERACTION_FACTOR {
                        let tau = 0.5 * (escoamento + cache.rheo[j].yield_stress);
                        let u = vel_new(j) - vi;
                        let ul = u.length();
                        let teto = tau * 0.25 * rs * rs * h * wi;
                        let quer = ul * YIELD_SHARE * 2.0 * wi / (wi + cache.w[j]);
                        if ul > 1e-9 {
                            dv_camada += u * (quer.min(teto) / ul);
                        }
                    }
                    v_volta += p.vel[j] * peso;
                    h_volta += coluna(j) * peso;
                    w_volta += peso;
                }
            });
        }
        let toca = |j: usize| {
            let pj = &cache.info[j];
            // um líquido ainda adere um pouco além do contato
            let folga = if (ki ^ pj.kind) & K_LIQUID != 0 {
                ADHESION_RANGE
            } else {
                CONTACT_SLOP
            };
            let lim = (ri + pj.radius) * (1.0 + folga);
            (xi - p.pos[j]).length_squared() < lim * lim
        };
        // quem está batendo: restituição, impacto e respingo
        let mut bater = |j: usize, vrel_pre: f32| {
            let pj = &cache.info[j];
            let d = xi - p.pos[j];
            let n = d.normalize_or(fallback_normal(i, j));
            let wj = pj.w;
            // água que dorme: só responde no passo seguinte, já acordada ([`contact_delta`])
            if pj.kind & (K_LIQUID | K_SLEEP) == K_LIQUID | K_SLEEP && -vrel_pre > cfg.wake_speed {
                return Vec3::ZERO;
            }
            let vrel_new = (vi - vel_new(j)).dot(n);
            let e = 0.5 * (mi.restitution + pj.rest);
            let target = -e * vrel_pre;
            // registro de impacto (cada par contado uma vez: do lado de menor índice ou contra
            // obstáculo estático)
            if i < j || wj <= 0.0 {
                let imp = -vrel_pre * (1.0 + e) / (wi + wj);
                if imp > rec.impulse {
                    rec.impulse = imp;
                    rec.other = pj.mat as u32 + 1;
                }
            }
            let liquid_j = pj.kind & K_LIQUID != 0;
            if (liquid_i || liquid_j) && -vrel_pre > SPLASH_SPEED && -vrel_pre > rec.splash {
                rec.splash = -vrel_pre;
                rec.splash_material = if liquid_i {
                    p.material[i].0 as u32 + 1
                } else {
                    p.material[j].0 as u32 + 1
                };
            }
            // desfazer a sobreposição da batida também não lança a gota nem o grão (entre dois sólidos ainda lança: ver
            // `docs/CONTRACTS.md`)
            let teto = if (ki | pj.kind) & K_GRANULAR != 0 {
                target.max(GRAIN_SLACK)
            } else if liquid_i != liquid_j {
                target.max(DEPENETRATION_SPEED)
            } else {
                f32::INFINITY
            };
            n * ((vrel_new.clamp(target, teto) - vrel_new) * pair_share(wi, wj, cnt[i], cnt[j]))
        };
        let mut lote = Contatos::default();
        let mut fechar = |lote: &mut Contatos| {
            let (d, c, antes) = lote.separar(wi, cnt[i], thr, solta);
            dv_c += d;
            // velocidade que os contatos desfazem por subpasso: a carga do grão
            carga += c / h;
            for (j, pre) in lote.j.iter().zip(antes).take(lote.n) {
                if pre < -thr {
                    dv_c += bater(*j as usize, pre);
                }
            }
            lote.n = 0;
        };
        cada_perto(listas.contatos(i), toca, |j| {
            let pj = &cache.info[j];
            if pair_kind(ki, pj.kind, cache.info[i].body, pj.body) != PAIR_CONTACT {
                return;
            }
            let rsum = ri + pj.radius;
            let mut d = xi - p.pos[j];
            let dist2 = d.length_squared();
            if (ki ^ pj.kind) & K_LIQUID != 0 && dist2 > 0.0 {
                // adesão: impulso igual dos dois lados, até o que a área de contato segura
                let (l, sol) = if liquid_i { (i, j) } else { (j, i) };
                let (rl, ml) = (p.radius[l], mats.get(p.material[l]));
                let tau = adesao(mats, p.material[l], p.material[sol]);
                let alc = rsum + ADHESION_RANGE * rl;
                if tau > 0.0 && dist2 < alc * alc {
                    let n = d / dist2.sqrt();
                    let rel = vi - vel_new(j);
                    let u = rel - n * rel.dot(n).min(0.0);
                    let ul = u.length();
                    let teto = tau * h / (2.0 * rl * ml.density * p.inv_mass[l].max(1e-12)) * wi;
                    let quer = ul * pair_share(wi, pj.w, cnt[i], cnt[j]);
                    if ul > 1e-9 {
                        dv_adesao -= u * (quer.min(teto) / ul);
                    }
                    no_solido |= liquid_i;
                }
            }
            let lim = rsum * (1.0 + CONTACT_SLOP);
            if dist2 >= lim * lim {
                return;
            }
            entre |= confere && entre_corpos(&cache.info[i], pj) && ja_sobrepostos(sim, i, j);
            if marcada && do_mesmo_corpo(&cache.info[i], pj) && !mesmo_grupo(sim, i, j) {
                entre |= ja_sobrepostos(sim, i, j);
                na_peca |= sobrepostos(sim, i, j, PECA_DENTRO);
            }
            if grao {
                let e = 0.5 * (mi.restitution + pj.rest);
                let s = (1.0 + e) * wi / (wi + pj.w);
                teto_grao = teto_grao.max(teto_da_batida(vi_old, p.vel[j], s));
                no_monte &= pj.kind & K_GRANULAR != 0;
            }
            apoios += 1;
            levada |= pj.kind & K_KINEMATIC != 0 && p.vel[j].length_squared() > 1e-8;
            if d.length_squared() <= 1e-12 * rsum * rsum {
                d = fallback_normal(i, j) * (1e-6 * rsum);
            }
            let k = lote.n;
            por(&mut lote.d, k, d);
            por(&mut lote.u, k, vi - vel_new(j));
            por(&mut lote.v, k, vi_old - p.vel[j]);
            lote.rsum[k] = rsum;
            lote.wj[k] = pj.w;
            lote.cj[k] = cnt[j].max(1) as f32;
            lote.j[k] = j as u32;
            lote.n += 1;
            if lote.n == LARGURA {
                fechar(&mut lote);
            }
        });
        if lote.n > 0 {
            fechar(&mut lote);
        }
    }
    let mut dv = dv_c;
    if liquid_i {
        // coeficiente por `SHAPE_REF_DT` convertido para o subpasso: aplicado inteiro a cada
        // subpasso, 16 subpassos davam uma água 16 vezes mais viscosa (geleia)
        let c = XSPH_BASE + cache.rheo[i].viscosity.clamp(0.0, 1.0) * XSPH_VISCOSITY;
        dv += xsph * super::shape::substep_stiffness(c, h);
    }
    dv += dv_adesao + dv_camada;
    let (mut saiu, mut do_outro) = (Vec3::ZERO, 0.0f32);
    let de_grupo = cache.group_of.get(i).is_some_and(|&g| g != u32::MAX);
    let saindo = p.flags[i].0 >> ParticleFlags::SAINDO;
    let mut dentro = 0.0f32;
    // maior velocidade dos pés que tocam este líquido
    let mut toque: Option<f32> = None;
    if ki & K_GRID != 0 {
        let mut tocar = |forma: &dyn Superficie, material: MaterialId, movel: Option<&ColPasso>| {
            if forma.fora_de_alcance(xi) {
                return;
            }
            let (dist, n) = forma.sdf(xi);
            let vs = movel.map_or(Vec3::ZERO, |c| c.velocidade_em(xi));
            if liquid_i && dist < ri * (1.0 + ADHESION_RANGE) {
                no_solido = true;
                // a pasta não desliza no fundo antes de ceder por dentro
                let mut tau = adesao(mats, p.material[i], material).max(escoamento);
                let apoio = n.dot(-baixo);
                if escoamento <= 0.0 && apoio > 0.0 {
                    let u = (vi - vs).length();
                    let fina = 2.0 * ri / altura();
                    let viscoso = FILM_FRICTION * 2.0 * ri * fina * fina;
                    tau += mi.density * apoio * u * (FILM_DRAG * raso * u + viscoso);
                }
                if tau > 0.0 {
                    let u = vi + dv - vs;
                    let vn = u.dot(n);
                    let u = u - n * vn.min(0.0);
                    let ul = u.length();
                    let teto = tau * h / (2.0 * ri * mi.density);
                    if ul > 1e-9 {
                        dv -= u * (teto.min(ul) / ul);
                        segura = segura.max(teto);
                    }
                }
            }
            if dist >= ri * (1.0 + CONTACT_SLOP) {
                return;
            }
            if grao {
                let e = 0.5 * (mi.restitution + mats.get(material).restitution);
                teto_grao = teto_grao.max(teto_da_batida(vi_old, vs, 1.0 + e));
            }
            apoios += 1;
            if liquid_i && movel.is_some_and(|c| c.pe) {
                toque = Some(toque.unwrap_or(0.0).max(vs.length()));
            }
            levada |= vs.length_squared() > 1e-8;
            // contato que se forma jogando não é saída: só conta quem foi posto dentro de um colisor parado, ou quem o
            // colisor que anda empurra
            let sai = ki & (K_LIQUID | K_GRANULAR) == 0
                && if movel.is_some() {
                    vs.length_squared() > 1e-8
                } else {
                    saindo != 0
                };
            if sai {
                let (de, parte) = match movel {
                    Some(c) => (c.levar(p.prev[i]), 1.0),
                    None => (p.prev[i], (DEPENETRATION_RATE * h).min(1.0)),
                };
                let (d, n) = forma.sdf(de);
                // dois colisores lado a lado não contam a mesma saída duas vezes
                let mais = (ri - d).max(0.0) * parte / h - saiu.dot(n);
                if movel.is_none() {
                    dentro = dentro.max(ri - d);
                }
                if mais > 0.0 {
                    saiu += n * mais;
                    do_outro = do_outro.max(vs.dot(n));
                }
            }
            let vn_pre = (vi_old - vs).dot(n);
            let vn_new = (vi + dv - vs).dot(n);
            if vn_pre >= -thr {
                // idem: sair de dentro do colisor não lança a partícula. O que não escoa nem isso, se o colisor está
                // parado: ele não cede, e com subpassos mais curtos que os de antes a mesma sobreposição viraria um
                // salto. No corpo rígido que está saindo a conta é do corpo ([`devolver_grupos`]): cortada sozinha, a
                // camada que toca freava as outras
                let cede = ki & (K_LIQUID | K_GRANULAR) != 0 || movel.is_some();
                let teto = vn_pre.max(if cede { solta } else { 0.0 });
                if vn_new > teto && !(de_grupo && sai) {
                    dv -= n * (vn_new - teto);
                }
                return;
            }
            let e = 0.5 * (mi.restitution + mats.get(material).restitution);
            let target = -e * vn_pre;
            if vn_new < target {
                let salto = n * (target - vn_new);
                dv += salto;
                if let Some(c) = movel.filter(|_| !liquid_i) {
                    acumular(acum, c, xi, salto * (-1.0 / wi), false);
                }
            } else if grao || (liquid_i && movel.is_some()) {
                // o fundo que cai com a carga e para de uma vez entra nela: sair dele não a lança
                dv -= n * (vn_new - target.max(solta)).max(0.0);
            }
            let imp = -vn_pre * (1.0 + e) / wi;
            if imp > rec.impulse {
                rec.impulse = imp;
                rec.other = material.0 as u32 + 1;
            }
            if liquid_i && -vn_pre > SPLASH_SPEED && -vn_pre > rec.splash {
                rec.splash = -vn_pre;
                rec.splash_material = p.material[i].0 as u32 + 1;
            }
        };
        cache.perto.cada(i, xi, sim.colliders.len(), |k| {
            let (c, m) = (&sim.colliders[k], &sim.sono.marcas[k]);
            if !longe(
                sem_fundo(&c.shape),
                &m.caixa,
                xi,
                xi,
                ri * (1.0 + ADHESION_RANGE),
            ) && !cache.salas.outra(i, k)
            {
                tocar(&c.shape, c.material, None);
            }
        });
        for c in &cache.cols[(ki & K_RAPIDA != 0) as usize] {
            if !longe(c.sem_fundo(), &c.caixa, xi, xi, ri * (1.0 + ADHESION_RANGE))
                && c.sala == cache.salas.sala(i)
            {
                tocar(&c.forma, c.material, Some(c));
            }
        }
    }
    let mut v = vi + dv;
    if grao && apoios > 0 {
        if no_monte && baixo != Vec3::ZERO {
            // (a gravidade do subpasso só soma a quem desce)
            let cai = (cfg.gravity.dot(v.normalize_or_zero()) * h).max(0.0);
            v = v.clamp_length_max(teto_grao + cai);
        } else {
            // contra um corpo solto, só a subida: cortar o empurrão para os lados de um só dos dois perderia quantidade
            // de movimento
            v += baixo * (-v.dot(baixo) - teto_grao).max(0.0);
        }
    }
    if !de_grupo {
        v -= devolver(v, vi_old, saiu, do_outro);
        saiu = Vec3::ZERO;
    }
    let vagar = 2.0 * cfg.limiar_sono;
    if liquid_i && v.length_squared() < vagar * vagar && cfg.gravity != Vec3::ZERO {
        // líquido quase parado: o atrito interno que o kernel não resolve tira o resto da agitação, em vez
        // de ela rodar para sempre entre as partículas
        let k = super::shape::substep_stiffness(LIQUID_REST_DAMPING, h);
        v *= 1.0 - k * (1.0 - v.length() / vagar);
    }
    if escoamento > 0.0 {
        // Bingham: abaixo do limite de escoamento a camada não muda de velocidade. A tensão que a segura,
        // `τ`, freia a coluna inteira acima do plano que cederia: `τ / (ρ H)`
        let col = h_volta / w_volta;
        let apoio = if no_solido {
            1.0
        } else {
            (col / (YIELD_SUPPORT * ri)).clamp(0.0, 1.0)
        };
        let teto = apoio * escoamento * h / (mi.density * (2.0 * ri + col));
        // (a predição já somou a gravidade às velocidades: a referência é antes dela)
        let u = v - (v_volta / w_volta - cfg.gravity * h);
        let ul = u.length();
        if ul > 1e-9 {
            v -= u * (teto.min(ul) / ul);
        }
        segura = segura.max(teto);
    }
    // o pé dá ao líquido no máximo a própria velocidade: o que passa disso é a sobreposição desfeita, e a gota
    // espremida sob um pé sairia como bala
    if let Some(u) = toque {
        v = v.clamp_length_max(vi_old.length().max(u) + cfg.gravity.length() * h);
    }
    let s = v.length();
    if s > cfg.max_velocity {
        v *= cfg.max_velocity / s;
    }
    if cfg.dim == Dim::D2 {
        v.z = 0.0;
    }
    // dano por impacto (sólidos não granulares)
    let mut damage = 0.0;
    if ki & (K_LIQUID | K_GAS | K_GRANULAR) == 0 {
        let dvi = rec.impulse * wi;
        if dvi > DAMAGE_IMPACT_SPEED {
            damage = (dvi - DAMAGE_IMPACT_SPEED) * DAMAGE_IMPACT_RATE;
        }
    }
    let solido = ki & (K_LIQUID | K_GAS) == 0;
    // (a carga só conta para grãos: num corpo, travar partículas uma a uma briga com as restrições)
    if cache.presa[i] != 0 {
        carga = 0.0;
    }
    let parada = solido
        && apoios > 0
        && !levada
        && v.length()
            < REST_FACTOR * cache.info[i].mu * (cfg.gravity.length() * h).max(0.5 * carga);
    // a marca de quem foi posto no lugar acaba quando ele sai, ou em 1 s
    let mut flags = p.flags[i];
    if saindo != 0 {
        flags.remove(ParticleFlags::POSTA.with(ParticleFlags::ENTRE));
        // (num corpo rígido ela acaba quando o corpo inteiro sai: [`devolver_grupos`])
        if dentro > SAIU * ri || entre || de_grupo {
            let falta = if na_peca && p.flags[i].contains(ParticleFlags::POSTA) {
                // acabou de se soltar e ainda está dentro das outras: sem prazo, porque no fim dele seria lançada
                saindo
            } else if p.flags[i].contains(ParticleFlags::POSTA) {
                (1.0 / h + 0.5).floor().min(4094.0) as u32
            } else {
                saindo - 1
            };
            flags.insert(ParticleFlags(falta << ParticleFlags::SAINDO));
            if entre && falta > 0 {
                flags.insert(ParticleFlags::ENTRE);
            }
        }
    }
    VelOut {
        v: if parada { Vec3::ZERO } else { v },
        saiu,
        do_outro,
        flags,
        dentro: saindo != 0 && (entre || dentro > SAIU * ri),
        rec,
        damage,
        parada,
        pasta: segura > 0.0,
    }
}

/// Adesão de um líquido a um sólido, Pa.
#[inline]
fn adesao(mats: &crate::material::MaterialTable, liquido: MaterialId, solido: MaterialId) -> f32 {
    mats.get(liquido).adhesion * mats.get(solido).wettability
}

/// Fase de velocidades: `v = (x - prev) / h`, restituição, XSPH, limite, repouso, registros e
/// correção de valores não finitos (a partícula volta para o começo do subpasso, parada).
pub(crate) fn update_velocities(sim: &mut Sim, sub: Sub) {
    let mut out = std::mem::take(&mut sim.cache.vel_out);
    let mut acum = std::mem::take(&mut sim.cache.acum);
    out.resize(sim.particles.len(), VelOut::default());
    let marcadas = AtomicBool::new(false);
    {
        let s: &Sim = sim;
        let acum = atomicos(&mut acum);
        let n = out.len();
        let o = SlicePtr::new(&mut out);
        // SAFETY: cada índice uma vez.
        let mexe: Vec<AtomicU8> = (s.constraints.shape.iter())
            .map(|_| AtomicU8::new(0))
            .collect();
        por_ativa(&s.cache, n, sub, super::PAR_HEAVY, |i| {
            let novo = velocity_gather(s, i, sub, acum);
            let marcada = s.particles.flags[i].0 >> ParticleFlags::SAINDO != 0;
            if marcada {
                marcadas.store(true, Ordering::Relaxed);
            }
            let sai = u8::from(marcada || novo.saiu != Vec3::ZERO) * SAI;
            let marca = sai | (u8::from(s.cache.firme[i] != Vec3::ZERO) * FIRME);
            if marca != 0
                && let Some(m) = (s.cache.group_of.get(i)).and_then(|&g| mexe.get(g as usize))
            {
                m.fetch_or(marca, Ordering::Relaxed);
            }
            unsafe { *o.get(i) = novo };
        });
        devolver_grupos(s, &mut out, &mexe);
        segurar_grupos(sim, sub, &mut out, &mexe);
    }
    let p = &mut sim.particles;
    let cache = &mut sim.cache;
    let mut impact = std::mem::take(&mut cache.impact);
    let (w, prev, kind) = (&cache.w, &p.prev, &cache.kind);
    let ruins = AtomicBool::new(false);
    let body =
        |(i, (((v, x), dmg), r)): (usize, (((&mut Vec3, &mut Vec3), &mut f32), &mut ImpactRec))| {
            if w[i] <= 0.0 {
                return;
            }
            let o = &out[i];
            if !(x.is_finite() && o.v.is_finite()) {
                *x = prev[i];
                *v = Vec3::ZERO;
                ruins.store(true, Ordering::Relaxed);
                return;
            }
            *v = o.v;
            if o.parada {
                *x = prev[i];
            } else if o.pasta {
                *x = prev[i] + o.v * sub.de(kind[i]);
            }
            if o.damage > 0.0 {
                *dmg = (*dmg + o.damage).min(1.0);
            }
            if o.rec.impulse > r.impulse {
                r.impulse = o.rec.impulse;
                r.other = o.rec.other;
            }
            if o.rec.splash > r.splash {
                r.splash = o.rec.splash;
                r.splash_material = o.rec.splash_material;
            }
        };
    let n = p.vel.len();
    let (v, x) = (SlicePtr::new(&mut p.vel), SlicePtr::new(&mut p.pos));
    let (d, r) = (SlicePtr::new(&mut p.damage), SlicePtr::new(&mut impact));
    let f = SlicePtr::new(&mut p.flags);
    // só o que sai de uma sobreposição muda de marcador aqui
    let marcadas = marcadas.into_inner();
    por_ativa(cache, n, sub, super::PAR_LIGHT, |i| {
        if marcadas && w[i] > 0.0 {
            // SAFETY: cada índice uma vez.
            unsafe { *f.get(i) = out[i].flags };
        }
        // SAFETY: cada índice uma vez.
        unsafe { body((i, (((v.get(i), x.get(i)), d.get(i)), r.get(i)))) }
    });
    cache.impact = impact;
    if ruins.into_inner() {
        let n = out
            .iter()
            .zip(&cache.w)
            .filter(|(o, w)| **w > 0.0 && !o.v.is_finite());
        cache.stats.nan_corrigidos += (n.count() as u32).max(1);
    }
    cache.vel_out = out;
    cache.acum = acum;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builders::{particle_of, spawn_rigid_block};
    use crate::particle::{BodyId, ParticleDesc};
    use crate::rng::DetRng;

    /// Segurar o corpo pelo apoio só tira energia dele, e nunca lhe dá mais que o que o peso faria no subpasso: com o
    /// apoio plano, numa quina ou nas duas pontas, por mais que ele aperte.
    #[test]
    fn segurar_nunca_da_energia() {
        for (dim, n) in [
            (Dim::D2, [16, 1, 1]),
            (Dim::D2, [6, 4, 1]),
            (Dim::D3, [16, 1, 5]),
            (Dim::D3, [6, 4, 4]),
        ] {
            let mut s = crate::scenes::empty(dim, 7);
            let material = s.mats.ground;
            let sim = &mut s.sim;
            sim.definir_motor(crate::Motor::Cpu);
            let t = ParticleDesc {
                mass: 0.7,
                ..particle_of(sim, material, BodyId(1))
            };
            let b = spawn_rigid_block(sim, Vec3::Y, n, 0.1, t, 1.0, None);
            // um passo no ar, para montar os buffers
            sim.step();
            let ids: Vec<usize> = b.particles.iter().map(|&i| i as usize).collect();
            let h = sim.config.dt / 8.0;
            let sub = Sub {
                h,
                hl: h,
                completo: true,
                t: 0.0,
            };
            let baixo = ids
                .iter()
                .map(|&i| sim.particles.pos[i].y)
                .fold(f32::MAX, f32::min);
            let x = |sim: &Sim, i: usize| sim.particles.pos[i].x;
            let meio = ids.iter().map(|&i| x(sim, i)).sum::<f32>() / ids.len() as f32;
            let ponta = ids.iter().map(|&i| x(sim, i)).fold(f32::MAX, f32::min);
            let mut rng = DetRng::new(5);
            for apoio in ["plano", "quina", "duas pontas"] {
                let mut segurou = 0;
                for k in 0..200 {
                    let inicio = sim.particles.clone();
                    // de um aperto de peso a um corpo cravado 20 cm
                    let forca = [1e-5, 1e-3, 0.2][k % 3];
                    for &i in &ids {
                        let p = sim.particles.pos[i];
                        let toca = p.y < baixo + 0.05
                            && match apoio {
                                "plano" => true,
                                "quina" => p.x < ponta + 0.05,
                                _ => (p.x - meio).abs() > meio - ponta - 0.05,
                            };
                        let normal = if apoio == "quina" {
                            Vec3::new(1.0, 1.0, 0.0).normalize()
                        } else {
                            Vec3::Y
                        };
                        sim.cache.firme[i] = if toca { normal * forca } else { Vec3::ZERO };
                    }
                    let mut sorteia = |a: f32| {
                        let z = if dim == Dim::D2 {
                            0.0
                        } else {
                            rng.range_f32(-a, a)
                        };
                        Vec3::new(rng.range_f32(-a, a), rng.range_f32(-a, a), z)
                    };
                    let (v, w) = (sorteia(2.0), sorteia(3.0));
                    let w = if dim == Dim::D2 { Vec3::Z * w.x } else { w };
                    let mut out = vec![VelOut::default(); sim.particles.len()];
                    for (q, &i) in ids.iter().enumerate() {
                        // algumas já paradas, como as que o repouso prende
                        out[i].parada = q % 7 == 3;
                        if !out[i].parada {
                            out[i].v = v + w.cross(sim.particles.pos[i]) + sorteia(0.2);
                        }
                    }
                    let conta = |out: &[VelOut]| {
                        let soma =
                            |f: fn(&VelOut) -> f32| ids.iter().map(|&i| f(&out[i])).sum::<f32>();
                        let v = ids.iter().map(|&i| out[i].v).sum::<Vec3>() / ids.len() as f32;
                        (soma(|o| o.v.length_squared()), v)
                    };
                    let (antes, v0) = conta(&out);
                    segurar_grupos(sim, sub, &mut out, &[AtomicU8::new(FIRME)]);
                    let (depois, v1) = conta(&out);
                    assert!(
                        depois <= antes * (1.0 + 1e-5),
                        "{dim:?} {n:?} {apoio}: {antes} {depois}"
                    );
                    let muda = v0.distance(v1);
                    assert!(
                        muda <= 9.82 * h,
                        "{dim:?} {n:?} {apoio}: {muda} m/s num subpasso"
                    );
                    segurou += usize::from(depois < antes);
                    sim.particles = inicio;
                }
                assert!(
                    segurou > 150,
                    "{dim:?} {n:?} {apoio}: só agiu {segurou} vezes"
                );
            }
        }
    }
}
