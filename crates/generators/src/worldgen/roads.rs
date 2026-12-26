//! Estradas: árvore geradora mínima + atalhos entre todas as vilas, A* com custo de
//! inclinação e bioma; mar e lago intransponíveis; travessias de rio viram pontes.

use super::geom::simplify;
use super::{Biome, Bridge, NONE, Road, WorldPlan};
use glam::{Vec2, Vec3};
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

/// Custo fixo de começar uma ponte, em metros equivalentes.
const BRIDGE_COST: f32 = 500.0;
/// Fator de custo de reaproveitar uma estrada existente.
const REUSE: f32 = 0.35;

#[derive(Clone, Copy, PartialEq)]
struct Key(f32, u32);

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Key {
    fn cmp(&self, o: &Self) -> Ordering {
        self.0.total_cmp(&o.0).then(self.1.cmp(&o.1))
    }
}

fn biome_factor(b: Biome) -> f32 {
    match b {
        Biome::Campo | Biome::Praia | Biome::Savana => 1.0,
        Biome::Deserto | Biome::Tundra => 1.2,
        Biome::FlorestaTemperada | Biome::Taiga => 1.5,
        Biome::FlorestaTropical => 1.9,
        Biome::Pantano => 2.6,
        Biome::NeveRocha => 3.0,
        Biome::Mar | Biome::Lago => 1.0e6,
    }
}

struct Router<'a> {
    plan: &'a WorldPlan,
    on_road: Vec<bool>,
    /// Direção da correnteza nas células de rio (zero fora).
    flow: Vec<Vec2>,
}

/// Direção da correnteza em cada célula ocupada por rio (segmento mais próximo).
fn flow_dirs(plan: &WorldPlan) -> Vec<Vec2> {
    let g = &plan.grade;
    let mut best = vec![(f32::INFINITY, Vec2::ZERO); g.len()];
    for r in &plan.rios {
        for (w, lw) in r.pontos.windows(2).zip(r.larguras.windows(2)) {
            let (a, b) = (Vec2::new(w[0].x, w[0].z), Vec2::new(w[1].x, w[1].z));
            let dir = (b - a).normalize_or(Vec2::ZERO);
            let half = lw[0].max(lw[1]) * 0.5 + g.celula;
            let lo = a.min(b) - Vec2::splat(half);
            let hi = a.max(b) + Vec2::splat(half);
            let i0 = (lo.x / g.celula).floor().max(0.0) as usize;
            let j0 = (lo.y / g.celula).floor().max(0.0) as usize;
            let i1 = ((hi.x / g.celula).ceil() as usize).min(g.n - 1);
            let j1 = ((hi.y / g.celula).ceil() as usize).min(g.n - 1);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let k = g.idx(i, j);
                    if plan.rio_em[k] == NONE {
                        continue;
                    }
                    let d = super::geom::dist_point_segment_xz(g.pos(i, j), a, b).0;
                    if d < best[k].0 {
                        best[k] = (d, dir);
                    }
                }
            }
        }
    }
    best.into_iter().map(|(_, d)| d).collect()
}

impl Router<'_> {
    fn blocked(&self, k: usize) -> bool {
        self.plan.mar[k] || self.plan.lago_em[k] != NONE
    }

    fn river(&self, k: usize) -> bool {
        self.plan.rio_em[k] != NONE
    }

    /// A* de `a` a `b`. `max_grade` limita a inclinação de cada passo; com `cross_only`,
    /// passos de rio para rio só atravessam a correnteza (quase perpendiculares), o que
    /// impede andar pelo leito e mantém as pontes curtas.
    fn astar(&self, a: usize, b: usize, max_grade: f32, cross_only: bool) -> Option<Vec<u32>> {
        let g = &self.plan.grade;
        let n = g.len();
        let h = &self.plan.alturas;
        let goal = g.pos_k(b);
        let mut best = vec![f32::INFINITY; n];
        let mut from = vec![NONE; n];
        let mut closed = vec![false; n];
        let mut open: BinaryHeap<Reverse<Key>> = BinaryHeap::new();
        best[a] = 0.0;
        open.push(Reverse(Key(g.pos_k(a).distance(goal) * REUSE, a as u32)));
        while let Some(Reverse(Key(_, c))) = open.pop() {
            let c = c as usize;
            if closed[c] {
                continue;
            }
            if c == b {
                let mut path = vec![b as u32];
                let mut k = b;
                while from[k] != NONE {
                    k = from[k] as usize;
                    path.push(k as u32);
                }
                path.reverse();
                return Some(path);
            }
            closed[c] = true;
            let (ci, cj) = g.ij(c);
            for (nb, dd) in g.neighbors8(c) {
                if closed[nb] || self.blocked(nb) {
                    continue;
                }
                let (ni, nj) = g.ij(nb);
                let diag = ni != ci && nj != cj;
                if diag {
                    // não corta cantos de água
                    let o1 = g.idx(ni, cj);
                    let o2 = g.idx(ci, nj);
                    let crossing = self.river(c) || self.river(nb);
                    if self.blocked(o1)
                        || self.blocked(o2)
                        || (!crossing && (self.river(o1) || self.river(o2)))
                    {
                        continue;
                    }
                }
                if cross_only && self.river(c) && self.river(nb) && !self.on_road[nb] {
                    // dentro do rio só se anda atravessando (> ~66° da correnteza)
                    let (pc, pn) = (g.pos_k(c), g.pos_k(nb));
                    let m = (pn - pc) / dd;
                    let f = self.flow[nb] + self.flow[c];
                    if f.length_squared() > 1e-6 && m.dot(f.normalize()).abs() > 0.4 {
                        continue;
                    }
                }
                let grade = (h[nb] - h[c]).abs() / dd;
                let crossing = self.river(nb) || self.river(c);
                if grade > max_grade && !crossing {
                    continue;
                }
                let mut cost = dd
                    * (1.0 + 6.0 * grade + 60.0 * grade * grade)
                    * biome_factor(self.plan.biomas[nb]);
                if self.river(nb) {
                    if self.on_road[nb] {
                        // ponte existente
                    } else if !self.river(c) {
                        cost += BRIDGE_COST;
                    } else {
                        // andar pelo leito: só o necessário para cruzar
                        cost += dd * 80.0;
                    }
                }
                if self.on_road[nb] {
                    cost *= REUSE;
                }
                let ng = best[c] + cost;
                if ng < best[nb] {
                    best[nb] = ng;
                    from[nb] = c as u32;
                    let f = ng + g.pos_k(nb).distance(goal) * REUSE;
                    open.push(Reverse(Key(f, nb as u32)));
                }
            }
        }
        None
    }
}

struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut c = x;
        while self.0[c] != r {
            let nx = self.0[c];
            self.0[c] = r;
            c = nx;
        }
        r
    }

    fn union(&mut self, a: usize, b: usize) -> bool {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return false;
        }
        self.0[ra.max(rb)] = ra.min(rb);
        true
    }
}

/// Pares a ligar: árvore geradora mínima (Kruskal) + atalhos quando o caminho pela árvore é
/// bem mais longo que a linha reta.
fn edges(pts: &[Vec2]) -> Vec<(usize, usize)> {
    let n = pts.len();
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            pairs.push((pts[i].distance(pts[j]), i, j));
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut dsu = Dsu((0..n).collect());
    let mut mst = Vec::new();
    let mut adj: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    for &(d, i, j) in &pairs {
        if dsu.union(i, j) {
            mst.push((i, j));
            adj[i].push((j, d));
            adj[j].push((i, d));
        }
    }
    let mut out = mst.clone();
    let max_extra = n / 2;
    let mut extra = 0;
    for &(d, i, j) in &pairs {
        if extra >= max_extra || d > 1600.0 {
            break;
        }
        if out.contains(&(i, j)) {
            continue;
        }
        // caminho mais curto no grafo atual (Dijkstra simples, n pequeno)
        let mut dist = vec![f32::INFINITY; n];
        let mut done = vec![false; n];
        dist[i] = 0.0;
        for _ in 0..n {
            let u = (0..n)
                .filter(|&u| !done[u])
                .min_by(|&a, &b| dist[a].total_cmp(&dist[b]).then(a.cmp(&b)));
            let Some(u) = u else { break };
            if dist[u].is_infinite() {
                break;
            }
            done[u] = true;
            for &(v, w) in &adj[u] {
                if dist[u] + w < dist[v] {
                    dist[v] = dist[u] + w;
                }
            }
        }
        if dist[j] > 1.6 * d {
            out.push((i, j));
            adj[i].push((j, d));
            adj[j].push((i, d));
            extra += 1;
        }
    }
    out
}

/// Traça as estradas e cria as pontes.
pub(crate) fn build(plan: &WorldPlan) -> (Vec<Road>, Vec<Bridge>) {
    let g = &plan.grade;
    let s = &plan.assentamentos;
    if s.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let pts: Vec<Vec2> = s
        .iter()
        .map(|a| Vec2::new(a.centro.x, a.centro.z))
        .collect();
    let mut router = Router {
        plan,
        on_road: vec![false; g.len()],
        flow: flow_dirs(plan),
    };
    let width = plan.params.era.road_width();
    let material = plan.params.era.road_material().to_string();
    let mut roads: Vec<Road> = Vec::new();
    let mut bridges: Vec<Bridge> = Vec::new();
    let pos3 = |k: usize| {
        let q = g.pos_k(k);
        Vec3::new(q.x, plan.alturas[k], q.y)
    };
    for (ia, ib) in edges(&pts) {
        let a = g.nearest(pts[ia].x, pts[ia].y);
        let b = g.nearest(pts[ib].x, pts[ib].y);
        let path = router
            .astar(a, b, 0.45, true)
            .or_else(|| router.astar(a, b, f32::INFINITY, true))
            .or_else(|| router.astar(a, b, f32::INFINITY, false));
        let Some(path) = path else { continue };
        let id = roads.len();
        // pontes: trechos seguidos sobre rio
        let mut road_bridges = Vec::new();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut i = 0;
        while i < path.len() {
            if router.river(path[i] as usize) {
                let s0 = i;
                while i + 1 < path.len() && router.river(path[i + 1] as usize) {
                    i += 1;
                }
                runs.push((s0, i));
            }
            i += 1;
        }
        for &(s0, e0) in &runs {
            let before = path[s0.saturating_sub(1)] as usize;
            let after = path[(e0 + 1).min(path.len() - 1)] as usize;
            let (pa, pb) = (pos3(before), pos3(after));
            let center = (pa + pb) * 0.5;
            // reaproveita ponte existente só se as duas margens desta travessia ficam junto
            // do vão dela (então todo o trecho fica sobre a ponte)
            let near = |br: &Bridge, q: Vec3| {
                super::geom::dist_point_segment_xz(
                    Vec2::new(q.x, q.z),
                    Vec2::new(br.inicio.x, br.inicio.z),
                    Vec2::new(br.fim.x, br.fim.z),
                )
                .0 <= g.celula * 1.5
            };
            if let Some(existing) = bridges.iter().find(|br| near(br, pa) && near(br, pb)) {
                road_bridges.push(existing.id);
                continue;
            }
            let dir = Vec2::new(pb.x - pa.x, pb.z - pa.z);
            let bid = bridges.len();
            bridges.push(Bridge {
                id: bid,
                estrada: id,
                rio: Some(plan.rio_em[path[s0] as usize] as usize),
                centro: Vec3::new(center.x, pa.y.min(pb.y), center.z),
                direcao: dir.normalize_or(Vec2::X),
                vao: dir.length(),
                inicio: pa,
                fim: pb,
            });
            road_bridges.push(bid);
        }
        for &c in &path {
            router.on_road[c as usize] = true;
        }
        // traçado: trechos secos simplificados sem tocar água; pontes como segmento reto
        let water = |k: usize| plan.mar[k] || plan.lago_em[k] != NONE || plan.rio_em[k] != NONE;
        let seg_dry = |p0: Vec3, p1: Vec3| -> bool {
            let d = Vec2::new(p1.x - p0.x, p1.z - p0.z).length();
            let steps = (d / (g.celula / 3.0)).ceil().max(1.0) as usize;
            (0..=steps).all(|t| {
                let q = p0.lerp(p1, t as f32 / steps as f32);
                !water(g.nearest(q.x, q.z))
            })
        };
        let mut pontos: Vec<Vec3> = Vec::new();
        let mut cursor = 0usize;
        let push_dry = |from: usize, to: usize, out: &mut Vec<Vec3>| {
            if to < from {
                return;
            }
            let stretch: Vec<Vec3> = path[from..=to].iter().map(|&k| pos3(k as usize)).collect();
            let simp = simplify(&stretch, g.celula * 0.6, &seg_dry);
            for p in simp {
                if out.last() != Some(&p) {
                    out.push(p);
                }
            }
        };
        for &(s0, e0) in &runs {
            let before = s0.saturating_sub(1);
            let after = (e0 + 1).min(path.len() - 1);
            push_dry(cursor, before, &mut pontos);
            let pb = pos3(path[after] as usize);
            if pontos.last() != Some(&pb) {
                pontos.push(pb);
            }
            cursor = after;
        }
        push_dry(cursor, path.len() - 1, &mut pontos);
        let comprimento = pontos.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        roads.push(Road {
            id,
            a: ia,
            b: ib,
            pontos,
            largura: width,
            material: material.clone(),
            pontes: road_bridges,
            comprimento,
            celulas: path,
        });
    }
    (roads, bridges)
}
