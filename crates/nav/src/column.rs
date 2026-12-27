//! Construção de uma coluna: intervalos sólidos dos colisores estáticos e das partículas,
//! fusão dos vãos pequenos e células (pisos) com líquido, calor e material.

use crate::cell::{CellFlags, NavCell};
use crate::config::NavConfig;
use crate::costs::CustosResolvidos;
use sim_core::{Collider, MaterialId, Vec3};

/// Intervalo sólido vertical numa coluna.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Interval {
    /// Base, m (`-inf` para terreno).
    pub lo: f32,
    /// Topo, m.
    pub hi: f32,
    /// Material do topo.
    pub mat: MaterialId,
    /// Topo da parte que é terreno ou plano (`-inf` = nenhuma).
    pub terreno: f32,
}

/// Papel de uma partícula na navegação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PKind {
    /// Sólido que sustenta ou bloqueia (fixo, cinemático, granular ou pesado).
    Obstaculo,
    /// Sólido leve e solto (só conta para o calor).
    Leve,
    /// Líquido.
    Liquido,
    /// Gás.
    Gas,
}

/// Dados de uma partícula usados na coluna.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PInfo {
    /// Posição horizontal, m.
    pub x: f32,
    /// Posição horizontal, m.
    pub z: f32,
    /// Altura do centro, m.
    pub y: f32,
    /// Raio, m.
    pub r: f32,
    /// Papel.
    pub kind: PKind,
    /// Material.
    pub mat: MaterialId,
    /// Temperatura, °C.
    pub temp: f32,
    /// Em chamas (marca `BURNING` ou material de fogo).
    pub fire: bool,
}

/// Intervalo sólido de um colisor na vertical que passa por (x, z), se houver.
pub(crate) fn collider_interval(shape: &Collider, x: f32, z: f32) -> Option<(f32, f32)> {
    match shape {
        // fora da grade ele responde a altura da borda: num mundo de vários mapas, o mais alto deles cobriria tudo
        Collider::Heightfield(h) => h
            .covers(x, z)
            .then(|| (f32::NEG_INFINITY, h.height_at(x, z))),
        Collider::Plane { normal, offset } => {
            // sólido onde normal · p - offset < 0
            if normal.y.abs() > 1e-4 {
                let ys = (offset - normal.x * x - normal.z * z) / normal.y;
                if normal.y > 0.0 {
                    Some((f32::NEG_INFINITY, ys))
                } else {
                    Some((ys, f32::INFINITY))
                }
            } else if normal.x * x + normal.z * z - offset < 0.0 {
                Some((f32::NEG_INFINITY, f32::INFINITY))
            } else {
                None
            }
        }
        Collider::Sphere { center, radius } => {
            let d2 = (x - center.x).powi(2) + (z - center.z).powi(2);
            let r2 = radius * radius;
            if d2 > r2 {
                return None;
            }
            let h = (r2 - d2).sqrt();
            Some((center.y - h, center.y + h))
        }
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            let ext = half.length() + 1.0;
            let y0 = center.y - ext;
            let inv = rotation.conjugate();
            let lo = inv * (Vec3::new(x, y0, z) - *center);
            let ld = inv * Vec3::Y;
            let mut tmin = 0.0f32;
            let mut tmax = 2.0 * ext;
            for i in 0..3 {
                let (o, d, h) = (lo[i], ld[i], half[i]);
                if d.abs() < 1e-9 {
                    if o.abs() > h {
                        return None;
                    }
                } else {
                    let t1 = (-h - o) / d;
                    let t2 = (h - o) / d;
                    tmin = tmin.max(t1.min(t2));
                    tmax = tmax.min(t1.max(t2));
                    if tmin > tmax {
                        return None;
                    }
                }
            }
            Some((y0 + tmin, y0 + tmax))
        }
        Collider::Capsule { a, b, radius } => {
            // rejeição horizontal: distância do ponto ao segmento projetado em XZ
            let p = glam::Vec2::new(x, z);
            let a2 = glam::Vec2::new(a.x, a.z);
            let b2 = glam::Vec2::new(b.x, b.z);
            let ab = b2 - a2;
            let t = ((p - a2).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
            if (a2 + ab * t - p).length() > *radius {
                return None;
            }
            let lo = a.y.min(b.y) - radius;
            let hi = a.y.max(b.y) + radius;
            convex_interval(|y| shape.signed_distance(Vec3::new(x, y, z)).0, lo, hi)
        }
    }
}

/// Interseção de uma vertical com um corpo convexo dado pela distância com sinal `f` (convexa ao
/// longo da reta), procurada em `[lo, hi]`.
fn convex_interval(f: impl Fn(f32) -> f32, lo: f32, hi: f32) -> Option<(f32, f32)> {
    // seção áurea para o mínimo
    let g = 0.618_034f32;
    let (mut a, mut b) = (lo, hi);
    let mut c = b - g * (b - a);
    let mut d = a + g * (b - a);
    let (mut fc, mut fd) = (f(c), f(d));
    for _ in 0..40 {
        if fc < fd {
            b = d;
            d = c;
            fd = fc;
            c = b - g * (b - a);
            fc = f(c);
        } else {
            a = c;
            c = d;
            fc = fd;
            d = a + g * (b - a);
            fd = f(d);
        }
    }
    let ym = 0.5 * (a + b);
    if f(ym) > 0.0 {
        return None;
    }
    let bisect = |mut out: f32, mut inn: f32| {
        for _ in 0..30 {
            let m = 0.5 * (out + inn);
            if f(m) > 0.0 {
                out = m;
            } else {
                inn = m;
            }
        }
        0.5 * (out + inn)
    };
    Some((bisect(lo, ym), bisect(hi, ym)))
}

/// Buffers reaproveitados na construção das colunas.
#[derive(Default)]
pub(crate) struct ColumnScratch {
    solids: Vec<Interval>,
    merged: Vec<Interval>,
    liq: Vec<(MaterialId, u32)>,
}

/// Distância do centro da coluna, além do raio, até onde uma partícula é piso ou teto dela, m: um chão de
/// partículas com até quatro raios entre elas não fica com buraco.
const MEIO_PISO: f32 = 0.1;

/// Água de definição mais funda que isto acima do piso é de outro lugar, não deste, m.
const FUNDO_MAX: f32 = 12.0;

/// Constrói as células de uma coluna (centro horizontal `centro`; `None` no modo 2D) a partir dos intervalos dos
/// colisores, do nível da água que só existe na definição e das partículas.
pub(crate) fn build_column(
    colliders: &[Interval],
    nivel: Option<(f32, MaterialId)>,
    parts: &[PInfo],
    centro: Option<(f32, f32)>,
    cfg: &NavConfig,
    custos: &CustosResolvidos,
    s: &mut ColumnScratch,
    out: &mut Vec<NavCell>,
) {
    s.solids.clear();
    s.solids.extend_from_slice(colliders);
    for p in parts {
        // como os colisores, só conta o que passa pelo centro da coluna; o que fica na beira é medido pela
        // folga, e o resto da célula continua sendo chão
        let no_centro = centro.is_none_or(|(x, z)| (p.x - x).hypot(p.z - z) <= p.r + MEIO_PISO);
        if p.kind == PKind::Obstaculo && no_centro {
            s.solids.push(Interval {
                lo: p.y - p.r,
                hi: p.y + p.r,
                mat: p.mat,
                terreno: f32::NEG_INFINITY,
            });
        }
    }
    if s.solids.is_empty() {
        return;
    }
    s.solids.sort_by(|a, b| {
        a.lo.total_cmp(&b.lo)
            .then(a.hi.total_cmp(&b.hi))
            .then(a.mat.cmp(&b.mat))
    });
    s.merged.clear();
    let mut cur = s.solids[0];
    for iv in &s.solids[1..] {
        if iv.lo <= cur.hi + cfg.vao_minimo {
            cur.terreno = cur.terreno.max(iv.terreno);
            if iv.hi >= cur.hi {
                cur.hi = iv.hi;
                cur.mat = iv.mat;
            }
        } else {
            s.merged.push(cur);
            cur = *iv;
        }
    }
    s.merged.push(cur);

    let mut layers = 0usize;
    for k in 0..s.merged.len() {
        if layers >= cfg.max_camadas {
            break;
        }
        let iv = s.merged[k];
        if !iv.hi.is_finite() {
            continue;
        }
        let teto = s.merged.get(k + 1).map_or(f32::INFINITY, |n| n.lo);
        if teto - iv.hi < cfg.vao_minimo {
            continue;
        }
        let mut c = NavCell::plana(iv.hi, iv.mat);
        c.base = iv.lo;
        c.terreno = iv.terreno;
        c.teto = teto;
        // líquido, calor e gás junto a este piso
        let topo_calor = teto.min(iv.hi + cfg.altura_calor);
        let definida = nivel.filter(|(y, _)| *y > iv.hi && *y - iv.hi < FUNDO_MAX);
        let mut agua_topo = definida.map_or(f32::NEG_INFINITY, |d| d.0);
        s.liq.clear();
        for p in parts {
            if p.y >= teto {
                continue;
            }
            match p.kind {
                // a superfície do rio que corre sobe e desce sem parar: ali vale o nível da definição
                PKind::Liquido if definida.is_some_and(|d| d.1 == p.mat) => {}
                PKind::Liquido if p.y >= iv.hi - p.r => {
                    agua_topo = agua_topo.max(p.y + p.r);
                    match s.liq.iter_mut().find(|(m, _)| *m == p.mat) {
                        Some(e) => e.1 += 1,
                        None => s.liq.push((p.mat, 1)),
                    }
                }
                _ => {}
            }
            if p.y >= iv.hi - 0.3 && p.y <= topo_calor {
                if p.kind == PKind::Gas {
                    c.calor_gas = c.calor_gas.max(p.temp);
                } else {
                    c.calor = c.calor.max(p.temp);
                }
                if p.fire || custos.get(p.mat).fogo {
                    c.flags.insert(CellFlags::FOGO);
                }
            }
        }
        if agua_topo > iv.hi {
            c.agua = (agua_topo - iv.hi).min(teto - iv.hi);
            // líquido dominante; empate fica com o menor id
            let mut best = (MaterialId::UNKNOWN, 0u32);
            for &(m, n) in &s.liq {
                if n > best.1 || (n == best.1 && m < best.0) {
                    best = (m, n);
                }
            }
            c.liquido = match definida {
                Some((_, m)) if best.1 == 0 => m,
                _ => best.0,
            };
        }
        c.calor_proximo = c.calor;
        out.push(c);
        layers += 1;
    }
}

/// Partícula que obstrui, para medir a folga.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ponto {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub r: f32,
}

impl PInfo {
    /// O ponto desta partícula, se ela é obstáculo.
    pub fn ponto(&self) -> Option<Ponto> {
        (self.kind == PKind::Obstaculo).then_some(Ponto {
            x: self.x,
            y: self.y,
            z: self.z,
            r: self.r,
        })
    }
}
