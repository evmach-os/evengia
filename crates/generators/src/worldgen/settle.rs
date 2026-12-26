//! Assentamentos (escolha por aptidão) e lotes de construção (prefabs).

use super::geom::{chamfer, components};
use super::{Biome, Lot, LotParam, NONE, Settlement, SettlementKind, WorldPlan, mix_seed};
use glam::{Vec2, Vec3};
use std::collections::BTreeMap;

/// Número em [0, 1) derivado de forma estável de um seed e de uma chave.
pub(crate) fn hash01(seed: u64, k: u64) -> f32 {
    (mix_seed(seed, k) >> 40) as f32 / (1u64 << 24) as f32
}

/// Célula de terra firme (sem mar, lago nem rio).
pub(crate) fn dry(plan: &WorldPlan, k: usize) -> bool {
    !plan.mar[k] && plan.lago_em[k] == NONE && plan.rio_em[k] == NONE
}

/// Componente de terra principal (rios contam como terra: atravessáveis por ponte).
pub(crate) fn main_landmass(plan: &WorldPlan) -> Vec<bool> {
    let (label, sizes) = components(&plan.grade, |k| !plan.mar[k] && plan.lago_em[k] == NONE);
    let best = sizes
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0)))
        .map(|(i, _)| i as u32);
    label
        .iter()
        .map(|&l| Some(l) == best && l != NONE)
        .collect()
}

fn biome_suitability(b: Biome, perto_agua: bool) -> f32 {
    match b {
        Biome::Campo => 1.0,
        Biome::FlorestaTemperada | Biome::Savana => 0.8,
        Biome::Taiga => 0.6,
        Biome::FlorestaTropical => 0.5,
        Biome::Tundra => 0.3,
        Biome::Deserto => {
            if perto_agua {
                0.4
            } else {
                0.05
            }
        }
        Biome::Pantano => 0.15,
        Biome::Praia => 0.3,
        Biome::NeveRocha | Biome::Mar | Biome::Lago => 0.0,
    }
}

fn house_material(b: Biome, era: super::Era) -> &'static str {
    match era {
        super::Era::Antiga => "madeira",
        super::Era::Industrial => "pedra",
        super::Era::Medieval => match b {
            Biome::Taiga | Biome::FlorestaTemperada | Biome::FlorestaTropical | Biome::Pantano => {
                "madeira"
            }
            _ => "pedra",
        },
    }
}

/// Escolhe vilas e cidades.
pub(crate) fn choose(plan: &WorldPlan, dist_doce: &[f32], dist_mar: &[f32]) -> Vec<Settlement> {
    let p = &plan.params;
    let g = &plan.grade;
    let d = p.densidade_populacao.clamp(0.0, 1.0);
    if d <= 0.0 {
        return Vec::new();
    }
    let area_km2 = g.tamanho * g.tamanho / 1.0e6;
    let target = (area_km2 * 0.6 * d.powf(0.8)).round().max(1.0) as usize + 1;
    let land = main_landmass(plan);
    let stride = ((40.0 / g.celula).round() as usize).max(1);
    let border = 150.0f32.min(g.tamanho * 0.1);
    let mut cand: Vec<(f32, usize)> = Vec::new();
    for j in (0..g.n).step_by(stride) {
        for i in (0..g.n).step_by(stride) {
            let k = g.idx(i, j);
            if !land[k] || !dry(plan, k) {
                continue;
            }
            let slope = plan.inclinacao[k];
            if slope >= 8.0 || plan.temperatura[k] < 0.5 || dist_doce[k] < 20.0 {
                continue;
            }
            let pos = g.pos(i, j);
            let water = (-dist_doce[k] / 250.0)
                .exp()
                .max(0.8 * (-dist_mar[k] / 300.0).exp());
            let bio = biome_suitability(plan.biomas[k], water > 0.3);
            if bio <= 0.0 {
                continue;
            }
            let edge = pos
                .x
                .min(pos.y)
                .min(g.tamanho - pos.x)
                .min(g.tamanho - pos.y);
            let edge_f = if edge < border { 0.4 } else { 1.0 };
            let score = (0.35 * (1.0 - slope / 8.0)
                + 0.4 * water
                + 0.25 * bio
                + 0.05 * hash01(p.seed, k as u64))
                * edge_f;
            cand.push((score, k));
        }
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let min_d = (0.55 * (g.tamanho * g.tamanho / target as f32).sqrt()).max(350.0);
    let mut picked: Vec<usize> = Vec::new();
    for (_, k) in &cand {
        let pos = g.pos_k(*k);
        if picked.iter().all(|&q| g.pos_k(q).distance(pos) >= min_d) {
            picked.push(*k);
            if picked.len() >= target {
                break;
            }
        }
    }
    let h0 = (10.0 + 50.0 * d) * p.era.size_factor();
    let (mut nv, mut nc) = (0, 0);
    picked
        .iter()
        .enumerate()
        .map(|(rank, &k)| {
            let casas = (h0 / ((rank + 1) as f32).powf(0.85))
                .round()
                .clamp(4.0, 120.0) as u32;
            let tipo = if casas >= 30 {
                SettlementKind::Cidade
            } else {
                SettlementKind::Vila
            };
            let nome = match tipo {
                SettlementKind::Cidade => {
                    nc += 1;
                    format!("cidade_{}", nc - 1)
                }
                SettlementKind::Vila => {
                    nv += 1;
                    format!("vila_{}", nv - 1)
                }
            };
            let pos = g.pos_k(k);
            let b = plan.biomas[k];
            Settlement {
                id: rank,
                nome,
                tipo,
                centro: Vec3::new(pos.x, plan.alturas[k], pos.y),
                casas,
                bioma: b,
                material: house_material(b, p.era).to_string(),
                raio: (casas as f32).sqrt() * 12.0 + 15.0,
            }
        })
        .collect()
}

/// Lugar livre para um lote.
struct Placer<'a> {
    plan: &'a WorldPlan,
    road_d: Vec<f32>,
    dist_doce: &'a [f32],
    placed: Vec<(Vec2, f32)>,
    road_half: f32,
}

impl Placer<'_> {
    fn ok(&self, pos: Vec2, raio: f32, max_slope: f32) -> bool {
        let g = &self.plan.grade;
        if pos.x < raio || pos.y < raio || pos.x > g.tamanho - raio || pos.y > g.tamanho - raio {
            return false;
        }
        let k = g.nearest(pos.x, pos.y);
        if !dry(self.plan, k)
            || self.plan.inclinacao[k] > max_slope
            || self.dist_doce[k] < raio + 2.0
            || self.road_d[k] < self.road_half + raio + 1.0
        {
            return false;
        }
        // amostra os cantos do lote também
        for (dx, dz) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let q = pos + Vec2::new(dx, dz) * raio * 0.8;
            let kk = g.nearest(q.x, q.y);
            if !dry(self.plan, kk) {
                return false;
            }
        }
        self.placed
            .iter()
            .all(|(q, r)| q.distance(pos) >= r + raio + 1.5)
    }

    fn take(&mut self, pos: Vec2, raio: f32) {
        self.placed.push((pos, raio));
    }
}

fn p_text(s: &str) -> LotParam {
    LotParam::Texto(s.to_string())
}

/// Distribui os lotes: mercados, casas, pontes, acampamentos e encontros.
pub(crate) fn layout(plan: &WorldPlan, dist_doce: &[f32]) -> Vec<Lot> {
    let g = &plan.grade;
    let p = &plan.params;
    let era = p.era.prefab_era();
    let mut on_road = vec![false; g.len()];
    for r in &plan.estradas {
        for &c in &r.celulas {
            on_road[c as usize] = true;
        }
    }
    let road_d = chamfer(g, |k| on_road[k]);
    let mut pl = Placer {
        plan,
        road_d,
        dist_doce,
        placed: Vec::new(),
        road_half: p.era.road_width() * 0.5,
    };
    let mut lots = Vec::new();
    let height = |q: Vec2| plan.height_at(q.x, q.y);
    let biome = |q: Vec2| plan.biome_at(q.x, q.y);

    for s in &plan.assentamentos {
        let c = Vec2::new(s.centro.x, s.centro.z);
        // mercado na praça
        if s.casas >= 8 || s.tipo == SettlementKind::Cidade {
            let mut spots = vec![c];
            for ring in [10.0f32, 20.0, 30.0] {
                for a in 0..12 {
                    let ang = a as f32 * std::f32::consts::TAU / 12.0;
                    spots.push(c + Vec2::new(ang.cos(), ang.sin()) * ring);
                }
            }
            if let Some(q) = spots.into_iter().find(|q| pl.ok(*q, 6.0, 12.0)) {
                pl.take(q, 6.0);
                let mut params = BTreeMap::new();
                params.insert(
                    "barracas".into(),
                    LotParam::Inteiro(((s.casas / 8).clamp(1, 4)) as i64),
                );
                params.insert("material".into(), p_text(&s.material));
                params.insert("era".into(), p_text(era));
                let d = c - q;
                lots.push(Lot {
                    id: format!("{}_mercado", s.nome),
                    prefab: "mercado".into(),
                    params,
                    pos: Vec3::new(q.x, height(q), q.y),
                    rot_y: if d.length() > 0.1 {
                        d.x.atan2(d.y)
                    } else {
                        0.0
                    },
                    escala: Vec3::ONE,
                    assentamento: Some(s.id),
                    bioma: biome(q),
                });
            }
        }
        // casas em anéis, porta voltada para a praça
        let mut placed = 0u32;
        let mut ring = 0u32;
        let start = hash01(p.seed, 7_000 + s.id as u64) * std::f32::consts::TAU;
        while placed < s.casas && ring < 40 {
            let r = 16.0 + 11.0 * ring as f32;
            if r > s.raio * 1.8 + 30.0 {
                break;
            }
            let count = ((std::f32::consts::TAU * r) / 11.0).floor().max(6.0) as u32;
            for a in 0..count {
                if placed >= s.casas {
                    break;
                }
                let ang =
                    start + a as f32 * std::f32::consts::TAU / count as f32 + ring as f32 * 0.37;
                let q = c + Vec2::new(ang.cos(), ang.sin()) * r;
                if !pl.ok(q, 3.2, 15.0) {
                    continue;
                }
                pl.take(q, 3.2);
                let key = mix_seed(p.seed, (s.id as u64) << 20 | placed as u64);
                let flip = hash01(key, 1) < 0.15 && p.era == super::Era::Medieval;
                let material = if flip {
                    if s.material == "madeira" {
                        "pedra"
                    } else {
                        "madeira"
                    }
                } else {
                    s.material.as_str()
                };
                let telhado = match (material, p.era) {
                    ("madeira", _) => "madeira",
                    (_, super::Era::Antiga) => "pedra",
                    _ => "barro",
                };
                let andares =
                    if s.tipo == SettlementKind::Cidade && ring <= 2 && p.era != super::Era::Antiga
                    {
                        2
                    } else {
                        1
                    };
                let kk = g.nearest(q.x, q.y);
                let chamine = material == "pedra"
                    && (plan.temperatura[kk] < 12.0 || p.era == super::Era::Industrial);
                let mut params = BTreeMap::new();
                params.insert("material".into(), p_text(material));
                params.insert("material_telhado".into(), p_text(telhado));
                params.insert("andares".into(), LotParam::Inteiro(andares));
                params.insert("com_chamine".into(), LotParam::Bool(chamine));
                params.insert("era".into(), p_text(era));
                let d = c - q;
                lots.push(Lot {
                    id: format!("{}_casa_{:03}", s.nome, placed),
                    prefab: "casa".into(),
                    params,
                    pos: Vec3::new(q.x, height(q), q.y),
                    rot_y: d.x.atan2(d.y),
                    escala: Vec3::ONE,
                    assentamento: Some(s.id),
                    bioma: biome(q),
                });
                placed += 1;
            }
            ring += 1;
        }
    }

    // pontes nas travessias de rio
    for b in &plan.pontes {
        let material = if p.era == super::Era::Industrial || b.vao > 14.0 {
            "pedra"
        } else {
            "madeira"
        };
        let mut params = BTreeMap::new();
        params.insert("material".into(), p_text(material));
        params.insert("quebrada".into(), LotParam::Bool(false));
        params.insert("corrimao".into(), LotParam::Bool(true));
        let bank = b.inicio.y.min(b.fim.y);
        let width = p.era.road_width();
        lots.push(Lot {
            id: format!("ponte_{:03}", b.id),
            prefab: "ponte".into(),
            params,
            pos: Vec3::new(b.centro.x, bank - 1.8, b.centro.z),
            rot_y: (-b.direcao.y).atan2(b.direcao.x),
            escala: Vec3::new(((b.vao + 2.0) / 8.0).max(1.0), 1.0, (width / 2.0).max(1.0)),
            assentamento: None,
            bioma: biome(Vec2::new(b.centro.x, b.centro.z)),
        });
    }

    // acampamentos e encontros nos ermos
    let n_set = plan.assentamentos.len();
    let n_camps = (n_set / 2).max(1);
    let n_enc = (n_set / 3).max(1);
    let land = main_landmass(plan);
    let stride = ((32.0 / g.celula).round() as usize).max(1);
    let far_from_towns = |q: Vec2, d: f32| {
        plan.assentamentos
            .iter()
            .all(|s| Vec2::new(s.centro.x, s.centro.z).distance(q) >= d + s.raio)
    };
    for (kind, count) in [("acampamento", n_camps), ("encontro_inimigos", n_enc)] {
        let mut cand: Vec<(f32, usize)> = Vec::new();
        for j in (0..g.n).step_by(stride) {
            for i in (0..g.n).step_by(stride) {
                let k = g.idx(i, j);
                if !land[k] || !dry(plan, k) {
                    continue;
                }
                let b = plan.biomas[k];
                let q = g.pos(i, j);
                let score = match kind {
                    "acampamento" => {
                        let ok_b = matches!(
                            b,
                            Biome::FlorestaTemperada
                                | Biome::Taiga
                                | Biome::Campo
                                | Biome::Savana
                                | Biome::FlorestaTropical
                        );
                        if !ok_b
                            || plan.inclinacao[k] > 10.0
                            || dist_doce[k] < 20.0
                            || dist_doce[k] > 300.0
                            || pl.road_d[k] < 30.0
                            || !far_from_towns(q, 400.0)
                        {
                            continue;
                        }
                        (-dist_doce[k] / 150.0).exp()
                    }
                    _ => {
                        let ok_b = matches!(
                            b,
                            Biome::FlorestaTemperada
                                | Biome::Taiga
                                | Biome::Tundra
                                | Biome::FlorestaTropical
                                | Biome::Savana
                        );
                        if !ok_b
                            || plan.inclinacao[k] > 20.0
                            || pl.road_d[k] < 60.0
                            || !far_from_towns(q, 600.0)
                        {
                            continue;
                        }
                        0.5 + 0.5 * (pl.road_d[k] / 500.0).min(1.0)
                    }
                } + 0.2 * hash01(p.seed ^ 0xCA4, k as u64);
                cand.push((score, k));
            }
        }
        cand.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut done = 0usize;
        for (_, k) in cand {
            if done >= count {
                break;
            }
            let q = g.pos_k(k);
            if !pl.ok(q, 7.0, 20.0)
                || lots.iter().any(|l: &Lot| {
                    l.prefab == kind && Vec2::new(l.pos.x, l.pos.z).distance(q) < 500.0
                })
            {
                continue;
            }
            pl.take(q, 7.0);
            let h = hash01(p.seed ^ 0xE1C, k as u64);
            let mut params = BTreeMap::new();
            let b = plan.biomas[k];
            if kind == "acampamento" {
                params.insert("acesa".into(), LotParam::Bool(h < 0.7));
                params.insert("tendas".into(), LotParam::Inteiro(1 + (h * 3.0) as i64 % 3));
                params.insert("era".into(), p_text(era));
            } else {
                let especie = match b {
                    Biome::Taiga | Biome::Tundra => "lobo",
                    Biome::FlorestaTemperada if h > 0.6 => "urso",
                    _ => "javali",
                };
                let dist_town = plan
                    .assentamentos
                    .iter()
                    .map(|s| Vec2::new(s.centro.x, s.centro.z).distance(q))
                    .fold(f32::INFINITY, f32::min);
                let dificuldade = if dist_town > 1500.0 {
                    "dificil"
                } else if dist_town > 900.0 {
                    "normal"
                } else {
                    "facil"
                };
                params.insert(
                    "inimigos".into(),
                    LotParam::Inteiro(1 + (h * 4.0) as i64 % 4),
                );
                params.insert("especie".into(), p_text(especie));
                params.insert("dificuldade".into(), p_text(dificuldade));
                params.insert("raio_gatilho".into(), LotParam::Real(8.0));
            }
            lots.push(Lot {
                id: format!("{kind}_{done:02}"),
                prefab: kind.to_string(),
                params,
                pos: Vec3::new(q.x, plan.alturas[k], q.y),
                rot_y: h * std::f32::consts::TAU,
                escala: Vec3::ONE,
                assentamento: None,
                bioma: b,
            });
            done += 1;
        }
    }
    lots
}
