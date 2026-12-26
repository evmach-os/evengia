//! Hidrologia: priority-flood, lagos, acumulação de fluxo, rios e escavação dos leitos.

use super::geom::{components, dist_point_segment_xz, outline};
use super::{Lake, NONE, River, RiverEnd, WorldGenParams, WorldGrid};
use glam::{Vec2, Vec3};
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};

/// Altura com ordem total (para a fila de prioridade).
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

/// Resultado da hidrologia.
pub(crate) struct Hydro {
    pub alturas: Vec<f32>,
    pub rio_em: Vec<u32>,
    pub lago_em: Vec<u32>,
    pub rios: Vec<River>,
    pub lagos: Vec<Lake>,
}

/// Profundidade mínima de uma célula de lago, m.
const LAKE_CELL_DEPTH: f32 = 0.3;
/// Profundidade máxima mínima para um lago existir, m.
const LAKE_MIN_DEPTH: f32 = 3.0;
/// Área mínima de um lago, m².
const LAKE_MIN_AREA: f32 = 10_000.0;

/// Priority-flood (Barnes et al. 2014, com fila de poços): nível preenchido, receptor de cada
/// célula (vizinho de nível menor ou igual por onde a água sai) e ordem de processamento
/// (receptores antes dos doadores).
fn priority_flood(g: &WorldGrid, h: &[f32], seeds: &[bool]) -> (Vec<f32>, Vec<u32>, Vec<u32>) {
    let n = g.len();
    let mut filled = h.to_vec();
    let mut recv = vec![NONE; n];
    let mut closed = vec![false; n];
    let mut order = Vec::with_capacity(n);
    let mut open: BinaryHeap<Reverse<Key>> = BinaryHeap::new();
    let mut pit: VecDeque<u32> = VecDeque::new();
    for k in 0..n {
        if seeds[k] {
            closed[k] = true;
            open.push(Reverse(Key(filled[k], k as u32)));
        }
    }
    loop {
        let c = if let Some(c) = pit.pop_front() {
            c as usize
        } else if let Some(Reverse(Key(_, c))) = open.pop() {
            c as usize
        } else {
            break;
        };
        order.push(c as u32);
        for (nb, _) in g.neighbors8(c) {
            if closed[nb] {
                continue;
            }
            closed[nb] = true;
            recv[nb] = c as u32;
            if filled[nb] <= filled[c] {
                filled[nb] = filled[c];
                pit.push_back(nb as u32);
            } else {
                open.push(Reverse(Key(filled[nb], nb as u32)));
            }
        }
    }
    (filled, recv, order)
}

/// Erosão fluvial simplificada: algumas rodadas de inundação → acumulação → incisão dos vales
/// (`E = k·√A`, limitada) fora das depressões. Rebaixa os pontos de transbordo, drena as
/// depressões rasas do relevo por ruído e abre vales contínuos até o mar.
fn precondition(g: &WorldGrid, h: &mut [f32], seeds: &[bool], sea: f32) {
    const ROUNDS: usize = 6;
    const K: f32 = 30.0;
    const CAP: f32 = 30.0;
    const DIFFUSION: usize = 3;
    const KAPPA: f32 = 0.35;
    let n = g.len();
    let cell_km2 = g.celula * g.celula / 1.0e6;
    for _ in 0..ROUNDS {
        let (filled, recv, order) = priority_flood(g, h, seeds);
        let mut acc = vec![cell_km2; n];
        for &c in order.iter().rev() {
            let r = recv[c as usize];
            if r != NONE {
                acc[r as usize] += acc[c as usize];
            }
        }
        for k in 0..n {
            if seeds[k] || filled[k] - h[k] > 0.01 {
                continue;
            }
            let e = (K * acc[k].sqrt()).min(CAP);
            h[k] = (h[k] - e).max(sea + 0.3);
        }
        // difusão de encosta: alarga os vales escavados (paredes menos íngremes)
        for _ in 0..DIFFUSION {
            let prev = h.to_vec();
            for k in 0..n {
                if seeds[k] {
                    continue;
                }
                let (mut sum, mut cnt) = (0.0f32, 0.0f32);
                for (nb, _) in g.neighbors8(k) {
                    sum += prev[nb];
                    cnt += 1.0;
                }
                if cnt > 0.0 {
                    h[k] = (prev[k] + KAPPA * (sum / cnt - prev[k])).max(sea + 0.3);
                }
            }
        }
    }
}

fn river_width(area_m2: f32) -> f32 {
    (2.5 + 6.0 * (area_m2 / 1.0e6).sqrt()).clamp(2.5, 40.0)
}

fn river_depth(width: f32) -> f32 {
    0.6 + 0.08 * width
}

/// Roda a hidrologia sobre o relevo bruto.
pub(crate) fn run(p: &WorldGenParams, g: &WorldGrid, raw: Vec<f32>, mar: &[bool]) -> Hydro {
    let n = g.len();
    let mut h = raw;
    // saídas: o mar; sem mar, um lago terminal em volta do ponto mais baixo
    let mut seeds: Vec<bool> = mar.to_vec();
    let mut terminal: Vec<u32> = Vec::new();
    if !seeds.iter().any(|s| *s) {
        let kmin = (0..n)
            .min_by(|&a, &b| h[a].total_cmp(&h[b]).then(a.cmp(&b)))
            .unwrap_or(0);
        let level = h[kmin] + 3.0;
        let mut stack = vec![kmin];
        seeds[kmin] = true;
        while let Some(c) = stack.pop() {
            terminal.push(c as u32);
            for (nb, _) in g.neighbors8(c) {
                if !seeds[nb] && h[nb] <= level {
                    seeds[nb] = true;
                    stack.push(nb);
                }
            }
        }
        for &c in &terminal {
            h[c as usize] = h[c as usize].min(level - 0.5);
        }
    }
    precondition(g, &mut h, &seeds, p.nivel_do_mar);
    let (filled, recv, order) = priority_flood(g, &h, &seeds);

    // lagos: depressões fundas e grandes (mais o lago terminal)
    let lake_cell = |k: usize| !mar[k] && filled[k] - h[k] >= LAKE_CELL_DEPTH;
    let (label, sizes) = components(g, lake_cell);
    let cell_area = g.celula * g.celula;
    let mut comp_ok = vec![false; sizes.len()];
    let mut comp_depth = vec![0.0f32; sizes.len()];
    for k in 0..n {
        if label[k] != NONE {
            let l = label[k] as usize;
            comp_depth[l] = comp_depth[l].max(filled[k] - h[k]);
        }
    }
    for (l, ok) in comp_ok.iter_mut().enumerate() {
        *ok = comp_depth[l] >= LAKE_MIN_DEPTH && sizes[l] as f32 * cell_area >= LAKE_MIN_AREA;
    }
    let mut lago_em = vec![NONE; n];
    let mut lake_cells: Vec<Vec<u32>> = Vec::new();
    let mut remap = vec![NONE; sizes.len()];
    for k in 0..n {
        let l = label[k];
        if l != NONE && comp_ok[l as usize] {
            if remap[l as usize] == NONE {
                remap[l as usize] = lake_cells.len() as u32;
                lake_cells.push(Vec::new());
            }
            let id = remap[l as usize];
            lago_em[k] = id;
            lake_cells[id as usize].push(k as u32);
        }
    }
    if !terminal.is_empty() {
        let id = lake_cells.len() as u32;
        let mut cells: Vec<u32> = terminal
            .iter()
            .copied()
            .filter(|&c| lago_em[c as usize] == NONE)
            .collect();
        cells.sort_unstable();
        for &c in &cells {
            lago_em[c as usize] = id;
        }
        if !cells.is_empty() {
            lake_cells.push(cells);
        }
    }
    // poços rasos viram terreno plano no nível preenchido
    for k in 0..n {
        if !mar[k] && lago_em[k] == NONE && filled[k] > h[k] {
            h[k] = filled[k];
        }
    }
    let lagos: Vec<Lake> = lake_cells
        .iter()
        .enumerate()
        .map(|(id, cells)| {
            let nivel = cells
                .iter()
                .map(|&c| filled[c as usize])
                .fold(f32::NEG_INFINITY, f32::max);
            let fundo = cells
                .iter()
                .map(|&c| h[c as usize])
                .fold(f32::INFINITY, f32::min);
            let centro = cells
                .iter()
                .map(|&c| g.pos_k(c as usize))
                .fold(Vec2::ZERO, |a, b| a + b)
                / cells.len().max(1) as f32;
            Lake {
                id,
                nivel,
                celulas: cells.clone(),
                contorno: outline(g, cells),
                area_m2: cells.len() as f32 * cell_area,
                centro,
                profundidade_max: nivel - fundo,
                fundo,
            }
        })
        .collect();

    // acumulação (chuva proporcional à umidade base)
    let rain = cell_area * (0.5 + p.clima.umidade);
    let mut acc = vec![rain; n];
    for &c in order.iter().rev() {
        let r = recv[c as usize];
        if r != NONE {
            acc[r as usize] += acc[c as usize];
        }
    }
    // escoamento anual: precipitação (400 + 1400·umidade mm/ano) × coeficiente 0,4
    let runoff = (0.4 + 1.4 * p.clima.umidade) * 0.4 / (365.25 * 86400.0) / (0.5 + p.clima.umidade);
    let thr = p.area_minima_rio_km2 * 1.0e6 * (0.5 + p.clima.umidade);
    let is_river = |k: usize| acc[k] >= thr && !mar[k] && lago_em[k] == NONE;
    let mut has_river_donor = vec![false; n];
    let mut lake_donor = vec![NONE; n];
    for k in 0..n {
        let r = recv[k];
        if r == NONE {
            continue;
        }
        if is_river(k) && is_river(r as usize) {
            has_river_donor[r as usize] = true;
        }
        if lago_em[k] != NONE && is_river(r as usize) {
            lake_donor[r as usize] = lago_em[k];
        }
    }
    // comprimento até o fim da rede (cabeceiras mais longas são traçadas primeiro)
    let mut len = vec![0u32; n];
    for &c in &order {
        let c = c as usize;
        let r = recv[c];
        if r != NONE && is_river(c) {
            len[c] = if is_river(r as usize) {
                len[r as usize] + 1
            } else {
                1
            };
        }
    }
    let mut heads: Vec<usize> = (0..n)
        .filter(|&k| is_river(k) && !has_river_donor[k])
        .collect();
    heads.sort_by(|&a, &b| len[b].cmp(&len[a]).then(a.cmp(&b)));
    let mut owner = vec![NONE; n];
    let mut rios: Vec<River> = Vec::new();
    for head in heads {
        let id = rios.len();
        let mut cells = Vec::new();
        let mut c = head;
        let fim = loop {
            cells.push(c as u32);
            owner[c] = id as u32;
            let r = recv[c];
            if r == NONE {
                // não acontece (só saídas não têm receptor); trata como mar
                break RiverEnd::Mar;
            }
            let r = r as usize;
            if mar[r] {
                cells.push(r as u32);
                break RiverEnd::Mar;
            }
            if lago_em[r] != NONE {
                cells.push(r as u32);
                break RiverEnd::Lago(lago_em[r] as usize);
            }
            if owner[r] != NONE {
                cells.push(r as u32);
                break RiverEnd::Confluencia(owner[r] as usize);
            }
            c = r;
        };
        if cells.len() < 3 && matches!(fim, RiverEnd::Confluencia(_)) {
            // fio de água de uma célula: devolve as células ao dono anterior
            for &k in &cells[..cells.len() - 1] {
                owner[k as usize] = NONE;
            }
            continue;
        }
        let mut pontos: Vec<Vec3> = cells
            .iter()
            .map(|&k| {
                let q = g.pos_k(k as usize);
                Vec3::new(q.x, filled[k as usize], q.y)
            })
            .collect();
        // nível da água não crescente (o preenchido já é; garante contra arredondamento)
        for i in 1..pontos.len() {
            pontos[i].y = pontos[i].y.min(pontos[i - 1].y);
        }
        // suaviza o traçado em xz (mantém as pontas)
        for _ in 0..2 {
            let prev = pontos.clone();
            for i in 1..pontos.len().saturating_sub(1) {
                let m = prev[i - 1] * 0.25 + prev[i] * 0.5 + prev[i + 1] * 0.25;
                pontos[i].x = m.x;
                pontos[i].z = m.z;
            }
        }
        let larguras: Vec<f32> = cells
            .iter()
            .map(|&k| river_width(acc[k as usize] / (0.5 + p.clima.umidade)))
            .collect();
        let vazoes: Vec<f32> = cells.iter().map(|&k| acc[k as usize] * runoff).collect();
        rios.push(River {
            id,
            pontos,
            larguras,
            vazoes,
            fim,
            nasce_em_lago: (lake_donor[head] != NONE).then_some(lake_donor[head] as usize),
            celulas: cells,
        });
    }
    // renumera ids (rios descartados não ocupam id) — ids já são sequenciais pela ordem de
    // inserção; confluências apontam para ids de rios inseridos antes

    // ocupação e escavação dos leitos (perfil parabólico, fundo monotônico)
    let mut rio_em = vec![NONE; n];
    for r in &rios {
        let mut bed_prev = f32::INFINITY;
        for s in 0..r.pontos.len().saturating_sub(1) {
            let (a, b) = (r.pontos[s], r.pontos[s + 1]);
            let (wa, wb) = (r.larguras[s], r.larguras[s + 1]);
            let half = wa.max(wb) * 0.5 + g.celula * 0.5;
            let (a2, b2) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z));
            let lo = a2.min(b2) - Vec2::splat(half);
            let hi = a2.max(b2) + Vec2::splat(half);
            let i0 = (lo.x / g.celula).floor().max(0.0) as usize;
            let j0 = (lo.y / g.celula).floor().max(0.0) as usize;
            let i1 = ((hi.x / g.celula).ceil() as usize).min(g.n - 1);
            let j1 = ((hi.y / g.celula).ceil() as usize).min(g.n - 1);
            let bed_center = (a.y - river_depth(wa)).min(bed_prev);
            bed_prev = bed_center;
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let k = g.idx(i, j);
                    if mar[k] || lago_em[k] != NONE {
                        continue;
                    }
                    let (d, t) = dist_point_segment_xz(g.pos(i, j), a2, b2);
                    let w = wa + (wb - wa) * t;
                    let hw = w * 0.5 + g.celula * 0.5;
                    if d > hw {
                        continue;
                    }
                    if rio_em[k] == NONE {
                        rio_em[k] = r.id as u32;
                    }
                    let surf = a.y + (b.y - a.y) * t;
                    let depth = river_depth(w) * (1.0 - (d / hw).powi(2)).max(0.0);
                    let target = (surf - depth).min(bed_center.max(surf - river_depth(w)));
                    if target < h[k] {
                        h[k] = target;
                    }
                }
            }
        }
    }
    Hydro {
        alturas: h,
        rio_em,
        lago_em,
        rios,
        lagos,
    }
}
