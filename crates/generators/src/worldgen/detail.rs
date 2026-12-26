//! Conteúdo de cada região: relevo com bordas compartilhadas, pedaços de rios e estradas,
//! lotes, nascentes, lagos e a vegetação e as rochas sorteadas pelo seed da região.

use super::geom::{chamfer, clip_by_regions};
use super::settle::dry;
use super::{
    Biome, PolylinePiece, RegionCoord, RegionPlan, RockPlacement, Spring, TreePlacement, WorldPlan,
};
use crate::rock::RockParams;
use crate::tree::{TreeParams, TreeSpecies};
use glam::{Vec2, Vec3};
use sim_core::{DetRng, Heightfield};
use std::collections::BTreeMap;

/// Dados auxiliares calculados uma vez para todas as regiões.
pub(crate) struct DetailAux {
    road_d: Vec<f32>,
    lots: Vec<Vec2>,
}

/// Calcula os auxiliares.
pub(crate) fn aux(plan: &WorldPlan) -> DetailAux {
    let mut on_road = vec![false; plan.grade.len()];
    for r in &plan.estradas {
        for &c in &r.celulas {
            on_road[c as usize] = true;
        }
    }
    DetailAux {
        road_d: chamfer(&plan.grade, |k| on_road[k]),
        lots: plan
            .lotes
            .iter()
            .map(|l| Vec2::new(l.pos.x, l.pos.z))
            .collect(),
    }
}

/// Probabilidade de árvore por bioma (fração da densidade máxima).
fn tree_prob(b: Biome) -> f32 {
    match b {
        Biome::FlorestaTropical => 1.0,
        Biome::FlorestaTemperada => 0.9,
        Biome::Taiga => 0.85,
        Biome::Pantano => 0.35,
        Biome::Savana => 0.15,
        Biome::Campo => 0.08,
        Biome::Tundra => 0.05,
        _ => 0.0,
    }
}

/// Probabilidade de rocha por bioma e inclinação.
fn rock_prob(b: Biome, slope: f32) -> f32 {
    let base: f32 = match b {
        Biome::NeveRocha => 0.8,
        Biome::Tundra => 0.4,
        Biome::Deserto => 0.3,
        Biome::Praia => 0.1,
        Biome::Mar | Biome::Lago => 0.0,
        _ => 0.12,
    };
    if slope > 25.0 { base.max(0.6) } else { base }
}

/// Grade alinhada ao mundo que ladrilha a região exatamente.
fn tiling(region_size: f32, spacing: f32) -> f32 {
    let k = (region_size / spacing.max(1.0)).round().max(1.0);
    region_size / k
}

/// Região `c` do plano.
pub(crate) fn region(plan: &WorldPlan, c: RegionCoord) -> RegionPlan {
    region_with(plan, &aux(plan), c)
}

/// Região `c` com auxiliares já calculados.
pub(crate) fn region_with(plan: &WorldPlan, aux: &DetailAux, c: RegionCoord) -> RegionPlan {
    let g = &plan.grade;
    let p = &plan.params;
    let (i0, i1, j0, j1) = g.region_samples(c);
    let (min, max) = g.region_bounds(c);
    let nx = i1 - i0 + 1;
    let nz = j1 - j0 + 1;
    let mut heights = Vec::with_capacity(nx * nz);
    let mut biomas: BTreeMap<Biome, u32> = BTreeMap::new();
    for j in j0..=j1 {
        for i in i0..=i1 {
            let k = g.idx(i, j);
            heights.push(plan.alturas[k]);
            *biomas.entry(plan.biomas[k]).or_insert(0) += 1;
        }
    }
    let dominant = |pred: &dyn Fn(Biome) -> bool| {
        biomas
            .iter()
            .filter(|(b, _)| pred(**b))
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(b, _)| *b)
    };
    let bioma_dominante = dominant(&|b| !b.is_water())
        .or_else(|| dominant(&|_| true))
        .unwrap_or(Biome::Campo);
    let relevo = Heightfield {
        origin: Vec3::new(min.x, 0.0, min.y),
        cell: g.celula,
        nx: nx as u32,
        nz: nz as u32,
        heights,
    };
    let seed = p.region_seed(c);
    let road_half = p.era.road_width() * 0.5;

    let free = |q: Vec2, clear: f32| -> Option<usize> {
        if q.x < 0.0 || q.y < 0.0 || q.x > g.tamanho || q.y > g.tamanho {
            return None;
        }
        if g.region_of(q.x, q.y) != c {
            return None;
        }
        let k = g.nearest(q.x, q.y);
        if !dry(plan, k) || aux.road_d[k] < road_half + clear + 1.0 {
            return None;
        }
        if aux.lots.iter().any(|l| l.distance(q) < 8.0 + clear) {
            return None;
        }
        if plan
            .assentamentos
            .iter()
            .any(|s| Vec2::new(s.centro.x, s.centro.z).distance(q) < s.raio)
        {
            return None;
        }
        Some(k)
    };

    // árvores: grade com tremor, probabilidade por bioma
    let mut rng = DetRng::new(seed);
    let mut arvores = Vec::new();
    if p.densidade_arvores > 0.0 {
        let s = tiling(g.region_size(), (1.0e4 / p.densidade_arvores).sqrt());
        let (ax, az) = ((min.x / s).round() as i64, (min.y / s).round() as i64);
        let cells = (g.region_size() / s).round() as i64;
        for b in az..az + cells {
            for a in ax..ax + cells {
                let q = Vec2::new(
                    (a as f32 + rng.next_f32()) * s,
                    (b as f32 + rng.next_f32()) * s,
                );
                let roll = rng.next_f32();
                let pick = rng.next_f32();
                let age_roll = rng.next_f32();
                let tree_seed = rng.next_u64();
                let rot = rng.range_f32(0.0, std::f32::consts::TAU);
                let Some(k) = free(q, 1.5) else { continue };
                let bioma = plan.biomas[k];
                if plan.inclinacao[k] > 35.0 || roll >= tree_prob(bioma) {
                    continue;
                }
                let (especie, idade) = match bioma {
                    Biome::Taiga => (TreeSpecies::Pinheiro, 8.0 + 52.0 * age_roll),
                    Biome::FlorestaTemperada if pick < 0.6 => {
                        (TreeSpecies::Carvalho, 10.0 + 110.0 * age_roll)
                    }
                    Biome::FlorestaTemperada | Biome::Pantano => {
                        (TreeSpecies::Betula, 6.0 + 44.0 * age_roll)
                    }
                    Biome::Tundra => (TreeSpecies::Betula, 5.0 + 10.0 * age_roll),
                    Biome::Savana => (TreeSpecies::Carvalho, 8.0 + 30.0 * age_roll),
                    Biome::Campo if pick < 0.5 => (TreeSpecies::Betula, 6.0 + 30.0 * age_roll),
                    _ => (TreeSpecies::Carvalho, 10.0 + 90.0 * age_roll),
                };
                arvores.push(TreePlacement {
                    pos: Vec3::new(q.x, plan.height_at(q.x, q.y), q.y),
                    rot_y: rot,
                    params: TreeParams {
                        especie,
                        idade_anos: (idade * 10.0).round() / 10.0,
                        seed: tree_seed,
                        ..TreeParams::default()
                    },
                    bioma,
                });
            }
        }
    }

    // rochas
    let mut rng = DetRng::new(super::mix_seed(seed, 0x0C4A));
    let mut rochas = Vec::new();
    if p.densidade_rochas > 0.0 {
        let s = tiling(g.region_size(), (1.0e4 / p.densidade_rochas).sqrt());
        let (ax, az) = ((min.x / s).round() as i64, (min.y / s).round() as i64);
        let cells = (g.region_size() / s).round() as i64;
        for b in az..az + cells {
            for a in ax..ax + cells {
                let q = Vec2::new(
                    (a as f32 + rng.next_f32()) * s,
                    (b as f32 + rng.next_f32()) * s,
                );
                let roll = rng.next_f32();
                let size = rng.range_f32(0.6, 3.0);
                let sy = rng.range_f32(0.45, 0.8);
                let sz = rng.range_f32(0.7, 1.2);
                let rug = rng.range_f32(0.2, 0.5);
                let rock_seed = rng.next_u64();
                let rot = rng.range_f32(0.0, std::f32::consts::TAU);
                let Some(k) = free(q, size) else { continue };
                let bioma = plan.biomas[k];
                if roll >= rock_prob(bioma, plan.inclinacao[k]) {
                    continue;
                }
                let alt = plan.alturas[k] - p.nivel_do_mar;
                let material = if bioma == Biome::NeveRocha || alt > p.altura_max * 0.6 {
                    "granito"
                } else {
                    "pedra"
                };
                rochas.push(RockPlacement {
                    pos: Vec3::new(q.x, plan.height_at(q.x, q.y), q.y),
                    rot_y: rot,
                    params: RockParams {
                        seed: rock_seed,
                        tamanho: Vec3::new(size, size * sy, size * sz),
                        rugosidade: rug,
                        espacamento: (size / 12.0).max(0.08),
                        material: material.into(),
                        ..RockParams::default()
                    },
                    bioma,
                });
            }
        }
    }

    // lotes, rios, estradas, lagos e nascentes da região
    let lotes = plan
        .lotes
        .iter()
        .filter(|l| g.region_of(l.pos.x, l.pos.z) == c)
        .cloned()
        .collect();
    let mut rios = Vec::new();
    for r in &plan.rios {
        for (rc, pts, ws) in clip_by_regions(g, &r.pontos, &r.larguras) {
            if rc == c {
                rios.push(PolylinePiece {
                    origem: r.id,
                    pontos: pts,
                    larguras: ws,
                    material: "agua".into(),
                });
            }
        }
    }
    let mut estradas = Vec::new();
    for r in &plan.estradas {
        let ws = vec![r.largura; r.pontos.len()];
        for (rc, pts, ww) in clip_by_regions(g, &r.pontos, &ws) {
            if rc == c {
                estradas.push(PolylinePiece {
                    origem: r.id,
                    pontos: pts,
                    larguras: ww,
                    material: r.material.clone(),
                });
            }
        }
    }
    let lagos = plan
        .lagos
        .iter()
        .filter(|l| g.region_of(l.centro.x, l.centro.y) == c)
        .map(|l| l.id)
        .collect();
    let nascentes = plan
        .rios
        .iter()
        .filter(|r| r.nasce_em_lago.is_none())
        .filter_map(|r| {
            let p0 = *r.pontos.first()?;
            (g.region_of(p0.x, p0.z) == c).then(|| Spring {
                rio: r.id,
                pos: p0,
                vazao_l_s: r.vazoes.first().copied().unwrap_or(0.0) * 1000.0,
            })
        })
        .collect();
    RegionPlan {
        coord: c,
        min,
        max,
        seed,
        relevo,
        bioma_dominante,
        material_terreno: bioma_dominante.surface_material().to_string(),
        biomas,
        arvores,
        rochas,
        lotes,
        rios,
        estradas,
        lagos,
        nascentes,
    }
}
