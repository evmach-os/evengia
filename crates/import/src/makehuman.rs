//! Malha base do MakeHuman (CC0) → [`bodies::HumanBase`] (`assets/modelos/humano_base.evhm`).
//!
//! Entradas (do repositório `makehumancommunity/makehuman`, pasta `makehuman/data`):
//!
//! - `3dobjs/base.obj`: malha base `hm08` em decímetros; só o grupo `body` é usado (os
//!   auxiliares — roupa justa, saia, cabelo, olhos, dentes, língua, cubos das articulações —
//!   ficam de fora, mas os cubos entram no cálculo das posições das articulações e os olhos
//!   viram as esferas dos olhos);
//! - `rigs/default.mhskel` (JSON): ossos (`head`/`tail` por nome de articulação, `parent`) e
//!   articulações (lista de vértices cuja média é a posição);
//! - `rigs/default_weights.mhw` (JSON): pesos por osso `[[vértice, peso], ...]`;
//! - `targets/*.target` (texto `índice dx dy dz`): alvos macro (`universal-*` e de etnia).
//!
//! Os 163 ossos do MakeHuman são somados nos 17 do humanoide do gerador pela tabela
//! [`engine_bone_for`] (ossos sem entrada herdam a do ancestral mais próximo: dedos → mão,
//! rosto → cabeça, dedos do pé → pé); ficam os quatro maiores pesos por vértice.

use crate::error::ImportError;
use bodies::skin::{HUMAN_BONES, HUMAN_FORMAT_VERSION, HumanBase, HumanTarget};
use glam::Vec3;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Decímetros (MakeHuman) → metros.
const DM: f32 = 0.1;
/// Metros por unidade dos deslocamentos quantizados dos alvos (20 µm; i16 cobre ±0,65 m).
const UNIDADE_ALVO: f32 = 2e-5;

/// Arquivos de entrada.
#[derive(Clone, Debug)]
pub struct MakeHumanSources {
    /// `base.obj`.
    pub obj: PathBuf,
    /// `default.mhskel`.
    pub skeleton: PathBuf,
    /// `default_weights.mhw`.
    pub weights: PathBuf,
    /// Pasta com os `*.target` (pode não existir: sem alvos).
    pub targets: PathBuf,
    /// Texto de origem gravado no arquivo (URL e commit).
    pub source: String,
}

impl MakeHumanSources {
    /// Arquivos com os nomes padrão dentro de `pasta` (`base.obj`, `default.mhskel`,
    /// `default_weights.mhw`, `targets/`).
    pub fn in_dir(pasta: &Path, source: &str) -> Self {
        Self {
            obj: pasta.join("base.obj"),
            skeleton: pasta.join("default.mhskel"),
            weights: pasta.join("default_weights.mhw"),
            targets: pasta.join("targets"),
            source: source.to_string(),
        }
    }
}

/// Resumo da conversão.
#[derive(Clone, Debug, Default)]
pub struct MakeHumanReport {
    /// Vértices da malha do corpo.
    pub vertices: usize,
    /// Quadriláteros do corpo.
    pub quads: usize,
    /// Arestas de borda (malha aberta) do corpo.
    pub boundary_edges: usize,
    /// Alvos lidos (não vazios).
    pub targets: usize,
    /// Deslocamentos de alvo cortados no limite da quantização.
    pub clamped_deltas: usize,
    /// Peso total por osso do motor (soma dos pesos dos vértices).
    pub bone_weight: BTreeMap<String, f32>,
}

/// Osso do humanoide do gerador para um osso do MakeHuman (só os da cadeia principal; os
/// outros herdam do ancestral).
pub fn engine_bone_for(mh: &str) -> Option<&'static str> {
    let (base, lado) = match mh.rsplit_once('.') {
        Some((b, "L")) => (b, "l"),
        Some((b, "R")) => (b, "r"),
        _ => (mh, ""),
    };
    let central = match base {
        "root" | "spine05" | "pelvis" => Some("pelvis"),
        "spine04" | "spine03" => Some("spine_01"),
        "spine02" | "spine01" | "clavicle" | "breast" | "shoulder01" => Some("spine_02"),
        "neck01" | "neck02" | "neck03" => Some("neck_01"),
        "head" => Some("head"),
        _ => None,
    };
    if central.is_some() {
        return central;
    }
    let membro = match base {
        "upperarm01" | "upperarm02" => "upperarm",
        "lowerarm01" | "lowerarm02" => "lowerarm",
        "wrist" => "hand",
        "upperleg01" | "upperleg02" => "thigh",
        "lowerleg01" | "lowerleg02" => "calf",
        "foot" => "foot",
        _ => return None,
    };
    let nome = format!("{membro}_{lado}");
    HUMAN_BONES.iter().copied().find(|b| *b == nome)
}

fn ler(p: &Path) -> Result<String, ImportError> {
    std::fs::read_to_string(p).map_err(|e| ImportError::io(p, e))
}

fn erro(m: impl Into<String>) -> ImportError {
    ImportError::Voxel(format!("MakeHuman: {}", m.into()))
}

struct Obj {
    v: Vec<Vec3>,
    grupos: BTreeMap<String, Vec<Vec<u32>>>,
}

fn ler_obj(texto: &str) -> Result<Obj, ImportError> {
    let mut v = Vec::new();
    let mut grupos: BTreeMap<String, Vec<Vec<u32>>> = BTreeMap::new();
    let mut atual = String::from("body");
    for (n, linha) in texto.lines().enumerate() {
        let mut it = linha.split_whitespace();
        match it.next() {
            Some("v") => {
                let c: Vec<f32> = it.take(3).filter_map(|x| x.parse().ok()).collect();
                if c.len() != 3 {
                    return Err(erro(format!("vértice inválido na linha {}", n + 1)));
                }
                v.push(Vec3::new(c[0], c[1], c[2]) * DM);
            }
            Some("g") => atual = it.next().unwrap_or("body").to_string(),
            Some("f") => {
                let mut f = Vec::new();
                for t in it {
                    let i: i64 = t
                        .split('/')
                        .next()
                        .and_then(|x| x.parse().ok())
                        .ok_or_else(|| erro(format!("face inválida na linha {}", n + 1)))?;
                    let i = if i < 0 { v.len() as i64 + i } else { i - 1 };
                    if i < 0 || i as usize >= v.len() {
                        return Err(erro(format!("índice de face fora na linha {}", n + 1)));
                    }
                    f.push(i as u32);
                }
                grupos.entry(atual.clone()).or_default().push(f);
            }
            _ => {}
        }
    }
    Ok(Obj { v, grupos })
}

/// Converte os arquivos do MakeHuman.
pub fn convert_makehuman(
    src: &MakeHumanSources,
) -> Result<(HumanBase, MakeHumanReport), ImportError> {
    let obj = ler_obj(&ler(&src.obj)?)?;
    let corpo = obj
        .grupos
        .get("body")
        .ok_or_else(|| erro("base.obj sem o grupo `body`"))?;
    // vértices do corpo, renumerados em ordem
    let mut novo: BTreeMap<u32, u32> = BTreeMap::new();
    for f in corpo {
        for &i in f {
            novo.insert(i, 0);
        }
    }
    for (k, v) in novo.values_mut().enumerate() {
        *v = k as u32;
    }
    let n = novo.len();
    let mut rep = MakeHumanReport {
        vertices: n,
        ..MakeHumanReport::default()
    };
    let positions: Vec<Vec3> = novo.keys().map(|&i| obj.v[i as usize]).collect();
    let mut quads = Vec::with_capacity(corpo.len());
    let mut arestas: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for f in corpo {
        let q: Vec<u32> = f.iter().map(|i| novo[i]).collect();
        for k in 0..q.len() {
            let (a, b) = (q[k], q[(k + 1) % q.len()]);
            *arestas.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
        match q.len() {
            4 => quads.push([q[0], q[1], q[2], q[3]]),
            3 => quads.push([q[0], q[1], q[2], q[2]]),
            _ => return Err(erro("face do corpo com mais de 4 vértices")),
        }
    }
    rep.quads = quads.len();
    rep.boundary_edges = arestas.values().filter(|&&c| c == 1).count();

    // ---- esqueleto ----
    let esq: serde_json::Value = serde_json::from_str(&ler(&src.skeleton)?)
        .map_err(|e| erro(format!("default.mhskel: {e}")))?;
    let juntas = esq
        .get("joints")
        .and_then(|j| j.as_object())
        .ok_or_else(|| erro("default.mhskel sem `joints`"))?;
    let mut junta: BTreeMap<String, Vec3> = BTreeMap::new();
    for (nome, lista) in juntas {
        let ids: Vec<usize> = lista
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_u64())
                    .map(|x| x as usize)
                    .collect()
            })
            .unwrap_or_default();
        let validos: Vec<Vec3> = ids.iter().filter_map(|&i| obj.v.get(i).copied()).collect();
        if !validos.is_empty() {
            junta.insert(
                nome.clone(),
                validos.iter().copied().sum::<Vec3>() / validos.len() as f32,
            );
        }
    }
    let ossos = esq
        .get("bones")
        .and_then(|b| b.as_object())
        .ok_or_else(|| erro("default.mhskel sem `bones`"))?;
    let campo = |osso: &str, k: &str| -> Option<String> {
        ossos.get(osso)?.get(k)?.as_str().map(str::to_string)
    };
    let pos_osso = |osso: &str, k: &str| -> Result<Vec3, ImportError> {
        campo(osso, k)
            .and_then(|j| junta.get(&j).copied())
            .ok_or_else(|| erro(format!("osso `{osso}` sem `{k}`")))
    };
    // osso do motor de cada osso do MakeHuman (subindo pelos pais)
    let mut motor: BTreeMap<String, &'static str> = BTreeMap::new();
    for nome in ossos.keys() {
        let mut x = nome.clone();
        let mut achou = None;
        for _ in 0..64 {
            if let Some(e) = engine_bone_for(&x) {
                achou = Some(e);
                break;
            }
            match campo(&x, "parent") {
                Some(p) => x = p,
                None => break,
            }
        }
        if let Some(e) = achou {
            motor.insert(nome.clone(), e);
        }
    }

    // ---- pesos ----
    let mhw: serde_json::Value = serde_json::from_str(&ler(&src.weights)?)
        .map_err(|e| erro(format!("default_weights.mhw: {e}")))?;
    let pesos = mhw
        .get("weights")
        .and_then(|w| w.as_object())
        .ok_or_else(|| erro("default_weights.mhw sem `weights`"))?;
    let mut acum: Vec<[f32; 17]> = vec![[0.0; 17]; n];
    for (osso, lista) in pesos {
        let Some(e) = motor.get(osso) else {
            continue;
        };
        let k = HUMAN_BONES.iter().position(|b| b == e).unwrap_or(0);
        for par in lista.as_array().into_iter().flatten() {
            let (Some(i), Some(w)) = (
                par.get(0).and_then(|x| x.as_u64()),
                par.get(1).and_then(|x| x.as_f64()),
            ) else {
                continue;
            };
            if let Some(&j) = novo.get(&(i as u32)) {
                acum[j as usize][k] += w as f32;
            }
        }
    }
    let mut weight_bones = Vec::with_capacity(n);
    let mut weight_values = Vec::with_capacity(n);
    for (i, a) in acum.iter().enumerate() {
        let mut pares: Vec<(usize, f32)> = a
            .iter()
            .copied()
            .enumerate()
            .filter(|p| p.1 > 1e-4)
            .collect();
        pares.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        pares.truncate(4);
        let soma: f32 = pares.iter().map(|p| p.1).sum();
        if soma <= 0.0 {
            return Err(erro(format!("vértice {i} sem peso")));
        }
        let mut b = [0u8; 4];
        let mut w = [0u16; 4];
        let mut total = 0u32;
        for (k, &(o, x)) in pares.iter().enumerate() {
            b[k] = o as u8;
            w[k] = ((x / soma) * 65535.0).round() as u16;
            total += w[k] as u32;
        }
        // o maior absorve o arredondamento: soma exata 65535
        w[0] = (w[0] as i64 + 65535 - total as i64).clamp(0, 65535) as u16;
        for (k, &(o, x)) in pares.iter().enumerate() {
            *rep.bone_weight
                .entry(HUMAN_BONES[o].to_string())
                .or_insert(0.0) += x / soma;
            let _ = k;
        }
        weight_bones.push(b);
        weight_values.push(w);
    }

    // ---- marcos ----
    let mut marcos: Vec<(String, [f32; 3])> = Vec::new();
    let mut marco = |nome: &str, p: Vec3| marcos.push((nome.to_string(), p.to_array()));
    let quadril_l = pos_osso("upperleg01.L", "head")?;
    let quadril_r = pos_osso("upperleg01.R", "head")?;
    marco("pelve", (quadril_l + quadril_r) * 0.5);
    marco("c7", pos_osso("neck01", "head")?);
    marco("cranio", pos_osso("head", "head")?);
    let (mut topo, mut sola) = (positions[0], positions[0]);
    for p in &positions {
        if p.y > topo.y {
            topo = *p;
        }
        if p.y < sola.y {
            sola = *p;
        }
    }
    marco("topo", Vec3::new(0.0, topo.y, topo.z));
    marco("sola", Vec3::new(0.0, sola.y, 0.0));
    let k_pe = |s: &str| {
        HUMAN_BONES
            .iter()
            .position(|b| *b == format!("foot_{s}"))
            .unwrap_or(0)
    };
    for (s, m) in [("l", "L"), ("r", "R")] {
        marco(&format!("olho_{s}"), pos_osso(&format!("eye.{m}"), "head")?);
        marco(
            &format!("ombro_{s}"),
            pos_osso(&format!("upperarm01.{m}"), "head")?,
        );
        marco(
            &format!("cotovelo_{s}"),
            pos_osso(&format!("lowerarm01.{m}"), "head")?,
        );
        marco(
            &format!("punho_{s}"),
            pos_osso(&format!("wrist.{m}"), "head")?,
        );
        marco(
            &format!("ponta_mao_{s}"),
            pos_osso(&format!("finger3-3.{m}"), "tail")?,
        );
        marco(
            &format!("quadril_{s}"),
            pos_osso(&format!("upperleg01.{m}"), "head")?,
        );
        marco(
            &format!("joelho_{s}"),
            pos_osso(&format!("lowerleg01.{m}"), "head")?,
        );
        marco(
            &format!("tornozelo_{s}"),
            pos_osso(&format!("foot.{m}"), "head")?,
        );
        // calcanhar e ponta: extremos em Z dos vértices do pé
        let kp = k_pe(s) as u8;
        let mut cal: Option<Vec3> = None;
        let mut pon: Option<Vec3> = None;
        for (i, p) in positions.iter().enumerate() {
            let w = weight_bones[i]
                .iter()
                .zip(&weight_values[i])
                .filter(|(b, _)| **b == kp)
                .map(|(_, w)| *w as f32 / 65535.0)
                .sum::<f32>();
            if w < 0.5 {
                continue;
            }
            if cal.is_none_or(|c| p.z < c.z) {
                cal = Some(*p);
            }
            if pon.is_none_or(|c| p.z > c.z) {
                pon = Some(*p);
            }
        }
        let (cal, pon) = (
            cal.ok_or_else(|| erro("pé sem vértices"))?,
            pon.ok_or_else(|| erro("pé sem vértices"))?,
        );
        marco(&format!("calcanhar_{s}"), cal);
        marco(&format!("ponta_pe_{s}"), pon);
    }

    // ---- olhos (auxiliares) ----
    let mut eyes = Vec::new();
    for g in ["helper-l-eye", "helper-r-eye"] {
        let Some(fs) = obj.grupos.get(g) else {
            continue;
        };
        let mut ids: Vec<u32> = fs.iter().flatten().copied().collect();
        ids.sort_unstable();
        ids.dedup();
        let c = ids.iter().map(|&i| obj.v[i as usize]).sum::<Vec3>() / ids.len().max(1) as f32;
        let r = ids
            .iter()
            .map(|&i| (obj.v[i as usize] - c).length())
            .sum::<f32>()
            / ids.len().max(1) as f32;
        eyes.push((c.to_array(), r));
    }

    // ---- alvos ----
    let mut targets = Vec::new();
    if src.targets.is_dir() {
        let mut arquivos: Vec<PathBuf> = std::fs::read_dir(&src.targets)
            .map_err(|e| ImportError::io(&src.targets, e))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "target"))
            .collect();
        arquivos.sort();
        for a in arquivos {
            let nome = a
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut t = HumanTarget {
                name: nome,
                indices: Vec::new(),
                deltas: Vec::new(),
                unit: UNIDADE_ALVO,
            };
            for linha in ler(&a)?.lines() {
                let l = linha.trim();
                if l.is_empty() || l.starts_with('#') {
                    continue;
                }
                let c: Vec<&str> = l.split_whitespace().collect();
                if c.len() < 4 {
                    continue;
                }
                let (Ok(i), Ok(x), Ok(y), Ok(z)) = (
                    c[0].parse::<u32>(),
                    c[1].parse::<f32>(),
                    c[2].parse::<f32>(),
                    c[3].parse::<f32>(),
                ) else {
                    continue;
                };
                let Some(&j) = novo.get(&i) else {
                    continue;
                };
                let mut q = |v: f32| -> i16 {
                    let u = (v * DM / UNIDADE_ALVO).round();
                    if u.abs() > i16::MAX as f32 {
                        rep.clamped_deltas += 1;
                    }
                    u.clamp(i16::MIN as f32, i16::MAX as f32) as i16
                };
                let d = [q(x), q(y), q(z)];
                if d == [0, 0, 0] {
                    continue;
                }
                t.indices.push(j);
                t.deltas.push(d);
            }
            if !t.indices.is_empty() {
                targets.push(t);
            }
        }
    }
    rep.targets = targets.len();

    Ok((
        HumanBase {
            version: HUMAN_FORMAT_VERSION,
            source: src.source.clone(),
            license:
                "CC0 1.0 Universal (assets do MakeHuman: malha base, esqueleto, pesos e alvos)"
                    .into(),
            positions: positions.iter().map(|p| p.to_array()).collect(),
            quads,
            bones: HUMAN_BONES.iter().map(|b| b.to_string()).collect(),
            weight_bones,
            weight_values,
            landmarks: marcos,
            targets,
            eyes,
        },
        rep,
    ))
}
