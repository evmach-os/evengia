//! Utilidades geométricas da geração de mundo.

use super::{RegionCoord, WorldGrid};
use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

/// Distância (m) de cada amostra à fonte mais próxima, por chanfro 8-vizinho em duas
/// passadas (determinístico, O(n)).
pub(crate) fn chamfer(grid: &WorldGrid, source: impl Fn(usize) -> bool) -> Vec<f32> {
    let n = grid.n;
    let a = grid.celula;
    let b = grid.celula * std::f32::consts::SQRT_2;
    let mut d: Vec<f32> = (0..n * n)
        .map(|k| if source(k) { 0.0 } else { f32::INFINITY })
        .collect();
    for j in 0..n {
        for i in 0..n {
            let k = j * n + i;
            let mut v = d[k];
            if i > 0 {
                v = v.min(d[k - 1] + a);
            }
            if j > 0 {
                v = v.min(d[k - n] + a);
                if i > 0 {
                    v = v.min(d[k - n - 1] + b);
                }
                if i + 1 < n {
                    v = v.min(d[k - n + 1] + b);
                }
            }
            d[k] = v;
        }
    }
    for j in (0..n).rev() {
        for i in (0..n).rev() {
            let k = j * n + i;
            let mut v = d[k];
            if i + 1 < n {
                v = v.min(d[k + 1] + a);
            }
            if j + 1 < n {
                v = v.min(d[k + n] + a);
                if i + 1 < n {
                    v = v.min(d[k + n + 1] + b);
                }
                if i > 0 {
                    v = v.min(d[k + n - 1] + b);
                }
            }
            d[k] = v;
        }
    }
    d
}

/// Distância do ponto ao segmento (plano XZ) e o parâmetro t ∈ [0, 1].
pub(crate) fn dist_point_segment_xz(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    ((p - (a + ab * t)).length(), t)
}

/// Douglas–Peucker com predicado: um trecho só é aceito se o desvio for menor que `tol` e
/// `ok(a, b)` aceitar o segmento direto (ex.: não cortar água).
pub(crate) fn simplify(points: &[Vec3], tol: f32, ok: &dyn Fn(Vec3, Vec3) -> bool) -> Vec<Vec3> {
    let n = points.len();
    if n <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (pa, pb) = (points[a], points[b]);
        let mut best = (0.0f32, a + 1);
        for (k, p) in points.iter().enumerate().take(b).skip(a + 1) {
            let ab = pb - pa;
            let t = ((*p - pa).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let d = (*p - (pa + ab * t)).length();
            if d > best.0 {
                best = (d, k);
            }
        }
        if best.0 > tol || !ok(pa, pb) {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect()
}

/// Corta uma polilinha nas bordas das regiões. Devolve pedaços (região, pontos, larguras) na
/// ordem do traçado; pontos de corte entram nos dois pedaços vizinhos.
pub(crate) fn clip_by_regions(
    grid: &WorldGrid,
    points: &[Vec3],
    widths: &[f32],
) -> Vec<(RegionCoord, Vec<Vec3>, Vec<f32>)> {
    let mut out: Vec<(RegionCoord, Vec<Vec3>, Vec<f32>)> = Vec::new();
    if points.len() < 2 {
        return out;
    }
    let r = grid.region_size();
    let w_at = |k: usize| widths.get(k).copied().unwrap_or(1.0);
    for s in 0..points.len() - 1 {
        let (p0, p1) = (points[s], points[s + 1]);
        let (w0, w1) = (w_at(s), w_at(s + 1));
        let mut ts = vec![0.0f32, 1.0];
        for (c0, c1) in [(p0.x, p1.x), (p0.z, p1.z)] {
            if (c1 - c0).abs() < 1e-9 {
                continue;
            }
            let (lo, hi) = (c0.min(c1), c0.max(c1));
            let mut line = (lo / r).floor() * r + r;
            while line < hi {
                let t = (line - c0) / (c1 - c0);
                if t > 1e-6 && t < 1.0 - 1e-6 {
                    ts.push(t);
                }
                line += r;
            }
        }
        ts.sort_by(f32::total_cmp);
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
        for w in ts.windows(2) {
            let (ta, tb) = (w[0], w[1]);
            let pa = p0.lerp(p1, ta);
            let pb = p0.lerp(p1, tb);
            let wa = w0 + (w1 - w0) * ta;
            let wb = w0 + (w1 - w0) * tb;
            let mid = (pa + pb) * 0.5;
            let reg = grid.region_of(mid.x, mid.z);
            match out.last_mut() {
                Some((rc, pts, ws)) if *rc == reg => {
                    pts.push(pb);
                    ws.push(wb);
                }
                _ => out.push((reg, vec![pa, pb], vec![wa, wb])),
            }
        }
    }
    out
}

/// Contorno externo de um conjunto de células (cada amostra vale um quadrado de lado
/// `celula` centrado nela). Devolve o laço de maior área, anti-horário, em (x, z).
pub(crate) fn outline(grid: &WorldGrid, cells: &[u32]) -> Vec<Vec2> {
    let n = grid.n;
    let set: std::collections::BTreeSet<u32> = cells.iter().copied().collect();
    let inside = |i: i64, j: i64| {
        i >= 0
            && j >= 0
            && (i as usize) < n
            && (j as usize) < n
            && set.contains(&((j as usize * n + i as usize) as u32))
    };
    // arestas orientadas entre cantos (ci, cj): canto (i, j) fica em ((i - ½)·c, (j - ½)·c)
    let mut edges: BTreeMap<(i64, i64), Vec<(i64, i64)>> = BTreeMap::new();
    for &k in cells {
        let (i, j) = grid.ij(k as usize);
        let (i, j) = (i as i64, j as i64);
        if !inside(i, j - 1) {
            edges.entry((i, j)).or_default().push((i + 1, j));
        }
        if !inside(i + 1, j) {
            edges.entry((i + 1, j)).or_default().push((i + 1, j + 1));
        }
        if !inside(i, j + 1) {
            edges.entry((i + 1, j + 1)).or_default().push((i, j + 1));
        }
        if !inside(i - 1, j) {
            edges.entry((i, j + 1)).or_default().push((i, j));
        }
    }
    let mut best: (f32, Vec<(i64, i64)>) = (0.0, Vec::new());
    while let Some(start) = edges.iter().find(|(_, v)| !v.is_empty()).map(|(k, _)| *k) {
        let mut lp = vec![start];
        let mut cur = start;
        while let Some(next) = edges.get_mut(&cur).and_then(|v| {
            if v.is_empty() {
                None
            } else {
                Some(v.remove(0))
            }
        }) {
            if next == start {
                break;
            }
            lp.push(next);
            cur = next;
            if lp.len() > 4 * cells.len() + 8 {
                break;
            }
        }
        let mut area = 0.0f32;
        for w in 0..lp.len() {
            let (a, b) = (lp[w], lp[(w + 1) % lp.len()]);
            area += (a.0 * b.1 - b.0 * a.1) as f32;
        }
        if area.abs() > best.0 {
            best = (area.abs(), lp);
        }
    }
    let c = grid.celula;
    let pts: Vec<Vec3> = best
        .1
        .iter()
        .map(|&(i, j)| Vec3::new((i as f32 - 0.5) * c, 0.0, (j as f32 - 0.5) * c))
        .collect();
    if pts.len() < 3 {
        return pts.iter().map(|p| Vec2::new(p.x, p.z)).collect();
    }
    // fecha o laço para simplificar e reabre
    let mut closed = pts.clone();
    closed.push(pts[0]);
    let simp = simplify(&closed, c * 0.75, &|_, _| true);
    let mut out: Vec<Vec2> = simp.iter().map(|p| Vec2::new(p.x, p.z)).collect();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// Componentes conexos (8-vizinhos) das células aceitas por `member`, em ordem de menor
/// índice. Devolve o rótulo por célula (`u32::MAX` = fora) e os tamanhos.
pub(crate) fn components(
    grid: &WorldGrid,
    member: impl Fn(usize) -> bool,
) -> (Vec<u32>, Vec<usize>) {
    let n = grid.len();
    let mut label = vec![u32::MAX; n];
    let mut sizes = Vec::new();
    let mut stack = Vec::new();
    for s in 0..n {
        if label[s] != u32::MAX || !member(s) {
            continue;
        }
        let id = sizes.len() as u32;
        let mut size = 0usize;
        label[s] = id;
        stack.push(s);
        while let Some(c) = stack.pop() {
            size += 1;
            for (nb, _) in grid.neighbors8(c) {
                if label[nb] == u32::MAX && member(nb) {
                    label[nb] = id;
                    stack.push(nb);
                }
            }
        }
        sizes.push(size);
    }
    (label, sizes)
}
