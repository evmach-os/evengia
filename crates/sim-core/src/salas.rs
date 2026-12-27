//! Posições locais durante o passo, para a física ser a mesma perto e longe da origem.
//!
//! Um `f32` a 3 km da origem anda de 0,24 em 0,24 mm. No solver a velocidade sai da diferença de posição num subpasso
//! de 1/480 s, e esse degrau vira centímetros por segundo: a água não assenta, o atrito não segura. Por isso, entre
//! [`entrar`] e [`sair`], cada grupo de partículas (uma **sala**) fica relativo a um centro perto dele, com os
//! colisores e os alvos junto. No fim, as posições voltam ao mundo e o que o `f32` de lá não guarda fica em
//! [`crate::Particles::resto`]: nada se perde de um passo para o outro, e quem lê `particles.pos` continua lendo o
//! mundo.
//!
//! - Até [`PERTO`] da origem nada disso acontece: as contas são feitas nas próprias posições do mundo.
//! - Grupos separados (duas vilas) têm cada um a sua sala, e as salas se sobrepõem no espaço local: uma partícula só vê
//!   as vizinhas e os colisores da sala dela.
//! - Os centros são múltiplos de 16 m, para a soma e a subtração serem exatas, e só mudam quando o grupo se afasta
//!   ([`FOLGA`]). Vão no estado salvo.

use crate::collider::{ColisorMovel, Collider, StaticCollider};
use crate::event::SimEvent;
use crate::math::Aabb;
use crate::sim::{Dim, Sim};
use crate::solver::view::SlicePtr;
use crate::solver::{PAR_LIGHT, equipe, par_fill};
use crate::sono::MarcaColisor;
use glam::Vec3;
use std::collections::BTreeMap;

/// Até esta distância da origem, por eixo, m, valem as posições do mundo.
pub(crate) const PERTO: f32 = 128.0;
/// Lado das células que separam os grupos, m: entre dois grupos há pelo menos uma vazia.
const CELULA: f32 = 32.0;
/// Quanto o grupo pode se afastar do centro da sala antes de ela ser recentrada, m.
const FOLGA: f32 = 48.0;
/// Quanto a caixa de um grupo cresce para achar os colisores dele, m.
const MARGEM: f32 = 16.0;
/// Máximo de salas (`common.wgsl` tem o mesmo número); as que passam dividem a última.
pub(crate) const MAX_SALAS: usize = 32;

/// As salas do passo atual. Vazio: posições do mundo.
#[derive(Clone, Debug, Default)]
pub(crate) struct Salas {
    /// Centro de cada sala: posição do mundo = local + centro.
    pub(crate) centros: Vec<Vec3>,
    /// Sala de cada partícula (vazio com uma sala só).
    pub(crate) de: Vec<u8>,
    /// Sala de cada colisor parado local (vazio com uma sala só).
    pub(crate) cols: Vec<u8>,
    /// Sala de cada colisor móvel (vazio com uma sala só).
    pub(crate) moveis: Vec<u8>,
}

impl Salas {
    /// Sala da partícula `i`.
    #[inline]
    pub(crate) fn sala(&self, i: usize) -> u8 {
        self.de.get(i).copied().unwrap_or(0)
    }

    /// Centro da sala da partícula `i`.
    #[inline]
    pub(crate) fn centro(&self, i: usize) -> Vec3 {
        if self.centros.is_empty() {
            Vec3::ZERO
        } else {
            self.centros[self.sala(i) as usize]
        }
    }

    /// Sala do colisor móvel `k`.
    #[inline]
    pub(crate) fn do_movel(&self, k: usize) -> u8 {
        self.moveis.get(k).copied().unwrap_or(0)
    }

    /// O colisor parado `k` é de outra sala.
    #[inline]
    pub(crate) fn outra(&self, i: usize, k: usize) -> bool {
        !self.cols.is_empty() && self.cols[k] != self.sala(i)
    }
}

/// Do que os colisores locais saíram: a revisão dos colisores e a caixa e o centro de cada sala.
type Chave = (u64, Vec<(Vec3, Aabb)>);

/// O que fica guardado de um passo para o outro.
#[derive(Clone, Debug, Default)]
pub(crate) struct Guardados {
    chave: Option<Chave>,
    colisores: Vec<StaticCollider>,
    marcas: Vec<MarcaColisor>,
    cols: Vec<u8>,
}

/// O que [`sair`] devolve ao lugar.
pub(crate) struct Volta {
    moveis: Vec<ColisorMovel>,
    pinos: Vec<Vec3>,
    alvos: BTreeMap<u32, Vec3>,
    eventos: usize,
}

type Celula = [i32; 3];

fn celula(p: Vec3) -> Celula {
    (p / CELULA).floor().as_ivec3().to_array()
}

/// Um grupo de partículas: a caixa dele em células.
#[derive(Clone, Copy)]
struct Grupo {
    lo: Celula,
    hi: Celula,
}

impl Grupo {
    fn juntar(&mut self, o: &Grupo) {
        for a in 0..3 {
            self.lo[a] = self.lo[a].min(o.lo[a]);
            self.hi[a] = self.hi[a].max(o.hi[a]);
        }
    }

    fn caixa(&self) -> Aabb {
        let v = |c: Celula, m: i32| glam::IVec3::from_array(c.map(|x| x + m)).as_vec3() * CELULA;
        Aabb::new(v(self.lo, 0), v(self.hi, 1))
    }

    fn perto(&self) -> bool {
        let c = self.caixa();
        c.min.abs().max(c.max.abs()).max_element() <= PERTO
    }

    /// Centro da sala dele: um dos `antes` enquanto servir.
    fn centro(&self, antes: &[Vec3], planar: bool) -> Vec3 {
        let c = self.caixa();
        if self.perto() {
            return Vec3::ZERO;
        }
        let meio = c.size() * 0.5;
        let serve = |p: &Vec3| {
            let d = (c.min - p).abs().max((c.max - p).abs());
            d.cmple(meio + FOLGA).all() && !(planar && p.z != 0.0)
        };
        if let Some(p) = antes.iter().chain([&Vec3::ZERO]).find(|p| serve(p)) {
            return *p;
        }
        let mut m = c.center();
        if c.min.y.abs().max(c.max.y.abs()) <= PERTO {
            m.y = 0.0;
        }
        if planar {
            m.z = 0.0;
        }
        m
    }
}

/// Células ocupadas pelas partículas vivas, em ordem, e quantas há em cada uma; vazio se todas estão perto da origem.
fn ocupadas(sim: &Sim) -> Vec<(Celula, u32)> {
    let p = &sim.particles;
    let n = p.len();
    let longe = |i: usize| p.pos[i].abs().max_element() > PERTO && p.is_alive(i as u32);
    let alguma: Vec<()> = equipe::juntar(n, PAR_LIGHT, 2048, |mut r, o| {
        if r.any(longe) {
            o.push(());
        }
    });
    if alguma.is_empty() {
        return Vec::new();
    }
    let mut v: Vec<(Celula, u32)> = equipe::juntar(n, PAR_LIGHT, 2048, |r, o| {
        for i in r.filter(|&i| p.is_alive(i as u32) && p.pos[i].is_finite()) {
            somar(o, celula(p.pos[i]), 1);
        }
    });
    v.sort_unstable();
    let mut juntas = Vec::new();
    for (c, q) in v {
        somar(&mut juntas, c, q);
    }
    juntas
}

/// Soma `q` à última célula de `v`, se for `c`; senão a acrescenta.
fn somar(v: &mut Vec<(Celula, u32)>, c: Celula, q: u32) {
    match v.last_mut() {
        Some(u) if u.0 == c => u.1 += q,
        _ => v.push((c, q)),
    }
}

/// Grupo de cada célula, em ordem de célula.
type Reparte = Vec<(Celula, u32)>;

/// Reparte as células em grupos separados: primeiro os perto da origem, depois os maiores.
fn agrupar(celulas: &[(Celula, u32)], ligacoes: &[(u32, u32)]) -> (Reparte, Vec<Grupo>) {
    let mut pai: Vec<u32> = (0..celulas.len() as u32).collect();
    for (k, (c, _)) in celulas.iter().enumerate() {
        // metade das 26 vizinhas: a outra metade as acha
        for d in (14..27).map(|q| [q / 9 - 1, q / 3 % 3 - 1, q % 3 - 1]) {
            let v = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
            if let Ok(q) = celulas.binary_search_by_key(&v, |q| q.0) {
                crate::sono::unir(&mut pai, k as u32, q as u32);
            }
        }
    }
    for &(a, b) in ligacoes {
        crate::sono::unir(&mut pai, a, b);
    }
    let raizes: Vec<u32> = (0..pai.len() as u32)
        .map(|k| crate::sono::raiz(&mut pai, k))
        .collect();
    let mut todos = BTreeMap::<u32, (Grupo, u32)>::new();
    for (&(c, q), &r) in celulas.iter().zip(&raizes) {
        let g = Grupo { lo: c, hi: c };
        let t = todos.entry(r).or_insert((g, 0));
        t.0.juntar(&g);
        t.1 += q;
    }
    let mut ordem: Vec<(bool, std::cmp::Reverse<u32>, u32)> = (todos.iter())
        .map(|(&r, (g, q))| (!g.perto(), std::cmp::Reverse(*q), r))
        .collect();
    ordem.sort_unstable();
    let mut grupos: Vec<Grupo> = Vec::new();
    let mut numero = BTreeMap::<u32, u32>::new();
    for (_, _, r) in ordem {
        let g = todos[&r].0;
        if grupos.len() < MAX_SALAS {
            grupos.push(g);
        } else {
            grupos[MAX_SALAS - 1].juntar(&g);
        }
        numero.insert(r, grupos.len() as u32 - 1);
    }
    let de = (celulas.iter().zip(&raizes))
        .map(|(c, r)| (c.0, numero[r]))
        .collect();
    (de, grupos)
}

/// Pares de células (posição em `de`) ligadas por restrições que atravessam grupos.
fn ligacoes(sim: &Sim, de: &[(Celula, u32)]) -> Vec<(u32, u32)> {
    let p = &sim.particles;
    let em = |i: u32| {
        let i = i as usize;
        if !p.is_alive(i as u32) {
            return None;
        }
        de.binary_search_by_key(&celula(p.pos[i]), |q| q.0).ok()
    };
    let mut fora = Vec::new();
    let mut ver = |a: u32, b: u32| {
        if let (Some(x), Some(y)) = (em(a), em(b))
            && de[x].1 != de[y].1
        {
            fora.push((x as u32, y as u32));
        }
    };
    let c = &sim.constraints;
    c.distance
        .iter()
        .filter(|d| !d.broken)
        .for_each(|d| ver(d.a, d.b));
    c.muscle.iter().for_each(|m| ver(m.a, m.b));
    c.volume
        .iter()
        .for_each(|v| v.p[1..].iter().for_each(|&q| ver(v.p[0], q)));
    c.aero
        .iter()
        .for_each(|f| f.p[1..].iter().for_each(|&q| ver(f.p[0], q)));
    for a in &c.angle {
        ver(a.a, a.b);
        ver(a.b, a.c);
    }
    for g in &c.shape {
        g.particles.windows(2).for_each(|w| ver(w[0], w[1]));
    }
    fora.sort_unstable();
    fora.dedup();
    fora
}

/// `forma` relativa ao centro `o`.
fn mover(forma: &mut Collider, o: Vec3) {
    match forma {
        Collider::Plane { normal, offset } => {
            *offset = (*offset as f64 - normal.as_dvec3().dot(o.as_dvec3())) as f32;
        }
        Collider::Box { center, .. } | Collider::Sphere { center, .. } => *center -= o,
        Collider::Capsule { a, b, .. } => {
            *a -= o;
            *b -= o;
        }
        Collider::Heightfield(h) => h.origin -= o,
    }
}

/// Põe a simulação em posições locais. `None`: está toda perto da origem e fica como está.
pub(crate) fn entrar(sim: &mut Sim) -> Option<Volta> {
    let planar = sim.config.dim == Dim::D2;
    let celulas = ocupadas(sim);
    let mut de = Vec::new();
    let mut grupos = Vec::new();
    if !celulas.is_empty() {
        (de, grupos) = agrupar(&celulas, &[]);
        if grupos.len() > 1 {
            let l = ligacoes(sim, &de);
            if !l.is_empty() {
                (de, grupos) = agrupar(&celulas, &l);
            }
        }
    }
    let antes = std::mem::take(&mut sim.centros);
    let centros: Vec<Vec3> = grupos.iter().map(|g| g.centro(&antes, planar)).collect();
    if centros.iter().all(|c| *c == Vec3::ZERO) {
        sim.particles.resto.clear();
        sim.cache.salas = Salas::default();
        if sim.cache.salas_guardadas.chave.is_some() {
            // a placa tinha os colisores locais
            sim.cache.salas_guardadas = Guardados::default();
            sim.cache.revisao_colisores += 1;
        }
        return None;
    }
    sim.centros.clone_from(&centros);
    let uma = centros.len() == 1;
    let n = sim.particles.len();
    let mut salas = Salas {
        centros,
        ..std::mem::take(&mut sim.cache.salas)
    };
    if uma {
        salas.de.clear();
    } else {
        salas.de.resize(n, 0);
        let p = &sim.particles;
        par_fill(&mut salas.de, PAR_LIGHT, |i| {
            de.binary_search_by_key(&celula(p.pos[i]), |q| q.0)
                .map_or(0, |k| de[k].1 as u8)
        });
    }
    // partículas
    let p = &mut sim.particles;
    p.resto.resize(n, Vec3::ZERO);
    let (x, xp) = (SlicePtr::new(&mut p.pos), SlicePtr::new(&mut p.prev));
    let resto = &p.resto;
    equipe::cada(n, PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        let (x, xp) = unsafe { (x.get(i), xp.get(i)) };
        let o = salas.centro(i);
        let l = *x - o;
        let com = l + resto[i];
        // o resto só vale para a posição de que saiu
        *x = if com + o == *x { com } else { l };
        *xp = *x;
    });
    // colisores parados: refeitos só quando eles ou as salas mudam
    let chave: Vec<(Vec3, Aabb)> = (salas.centros.iter().zip(&grupos))
        .map(|(c, g)| (*c, if uma { Aabb::EMPTY } else { g.caixa() }))
        .collect();
    let g = &mut sim.cache.salas_guardadas;
    let mudou_sala = g.chave.as_ref().is_none_or(|c| c.1 != chave);
    if mudou_sala {
        sim.cache.revisao_colisores += 1;
    }
    let revisao = sim.cache.revisao_colisores;
    if mudou_sala || g.chave.as_ref().is_some_and(|c| c.0 != revisao) {
        g.colisores.clear();
        g.marcas.clear();
        g.cols.clear();
        for (s, (o, caixa)) in chave.iter().enumerate() {
            for (c, m) in sim.colliders.iter().zip(&sim.sono.marcas) {
                // (quem está embaixo de um mapa de alturas ainda está dentro dele)
                let acima = m.caixa.max.cmpge(caixa.min - MARGEM).all();
                let abaixo = |a: usize| m.caixa.min[a] <= caixa.max[a] + MARGEM;
                if !(uma || acima && abaixo(0) && abaixo(2)) {
                    continue;
                }
                let mut c = c.clone();
                mover(&mut c.shape, *o);
                g.marcas.push(MarcaColisor {
                    base: m.base,
                    linhas: Vec::new(),
                    caixa: c.shape.aabb(),
                    z0: 0.0,
                    cell: m.cell,
                });
                g.colisores.push(c);
                if !uma {
                    g.cols.push(s as u8);
                }
            }
        }
        g.chave = Some((revisao, chave));
    }
    std::mem::swap(&mut sim.colliders, &mut g.colisores);
    std::mem::swap(&mut sim.sono.marcas, &mut g.marcas);
    salas.cols.clone_from(&g.cols);
    // móveis: na sala do grupo mais próximo
    let moveis = sim.moveis.clone();
    salas.moveis.clear();
    for m in &mut sim.moveis {
        let s = sala_do_ponto(&grupos, &de, m.centro);
        let o = salas.centros[s as usize];
        if !uma {
            salas.moveis.push(s);
        }
        mover(&mut m.shape, o);
        m.centro -= o;
        if let Some(c) = &mut m.campo {
            c.posicao -= o;
        }
    }
    let pinos = sim.constraints.pins.iter().map(|q| q.target).collect();
    for q in &mut sim.constraints.pins {
        q.target -= salas.centro(q.particle as usize);
    }
    let alvos = sim.kinematic_targets.clone();
    for (&i, t) in &mut sim.kinematic_targets {
        *t -= salas.centro(i as usize);
    }
    sim.cache.salas = salas;
    Some(Volta {
        moveis,
        pinos,
        alvos,
        eventos: sim.events.len(),
    })
}

/// Sala do grupo com a célula mais próxima de `x`.
fn sala_do_ponto(grupos: &[Grupo], de: &[(Celula, u32)], x: Vec3) -> u8 {
    if grupos.len() < 2 {
        return 0;
    }
    let c = celula(x);
    let longe = |q: &Celula| {
        let d = |a: usize| q[a] as i64 - c[a] as i64;
        (0..3).map(|a| d(a) * d(a)).sum::<i64>()
    };
    de.iter()
        .min_by_key(|q| longe(&q.0))
        .map_or(0, |q| q.1 as u8)
}

/// Volta às posições do mundo.
pub(crate) fn sair(sim: &mut Sim, volta: Option<Volta>) {
    let Some(v) = volta else {
        return;
    };
    let salas = &sim.cache.salas;
    let p = &mut sim.particles;
    let n = p.len();
    let (x, xp, r) = (
        SlicePtr::new(&mut p.pos),
        SlicePtr::new(&mut p.prev),
        SlicePtr::new(&mut p.resto),
    );
    equipe::cada(n, PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        let (x, xp, r) = unsafe { (x.get(i), xp.get(i), r.get(i)) };
        let o = salas.centro(i);
        (*x, *r) = ao_mundo(*x, o);
        *xp += o;
    });
    for e in &mut sim.events[v.eventos..] {
        if let SimEvent::Break { pos, a, .. } = e {
            *pos += salas.centro(*a as usize);
        }
    }
    let g = &mut sim.cache.salas_guardadas;
    std::mem::swap(&mut sim.colliders, &mut g.colisores);
    std::mem::swap(&mut sim.sono.marcas, &mut g.marcas);
    sim.moveis = v.moveis;
    for (q, t) in sim.constraints.pins.iter_mut().zip(v.pinos) {
        q.target = t;
    }
    sim.kinematic_targets = v.alvos;
}

/// Posição do mundo e o resto do arredondamento dela.
#[inline]
pub(crate) fn ao_mundo(local: Vec3, centro: Vec3) -> (Vec3, Vec3) {
    let x = local + centro;
    (x, local - (x - centro))
}
