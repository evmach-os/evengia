//! Conversões e formas do Rapier 2D (plano XY; rotação só em Z).

use super::rp;
use crate::tipos::{ErroRigido, FIRMEZA_MOTOR, Forma, Resultado, TipoJunta};
use glam::{Quat, Vec2, Vec3};
use rp::math::{Pose, Rotation, Vector};
use rp::parry::shape::SharedShape;
use rp::prelude::*;

pub(crate) fn vet(v: Vec3) -> Vector {
    Vector::new(v.x, v.y)
}

pub(crate) fn dev(v: Vector, z: f32) -> Vec3 {
    Vec3::new(v.x, v.y, z)
}

pub(crate) fn direcao(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, 0.0)
}

pub(crate) fn ang(v: Vec3) -> f32 {
    v.z
}

pub(crate) fn dev_ang(v: f32) -> Vec3 {
    Vec3::new(0.0, 0.0, v)
}

/// Só a parte em Z da rotação, sem funções trigonométricas (mesmo resultado em toda máquina).
pub(crate) fn rot(q: Quat) -> Rotation {
    let n = q.w * q.w + q.z * q.z;
    if n < 1e-9 {
        return Rotation::IDENTITY;
    }
    Rotation::from_cos_sin_unchecked((q.w * q.w - q.z * q.z) / n, 2.0 * q.w * q.z / n)
}

pub(crate) fn dev_rot(r: &Rotation) -> Quat {
    let w = ((1.0 + r.re) * 0.5).max(0.0).sqrt();
    let z = ((1.0 - r.re) * 0.5).max(0.0).sqrt();
    Quat::from_xyzw(0.0, 0.0, if r.im < 0.0 { -z } else { z }, w)
}

/// Inversa da inércia no mundo, já com as travas: em 2D só há giro em Z.
pub(crate) fn inercia_inversa(b: &RigidBody) -> glam::Mat3 {
    let i = b.mass_properties().effective_world_inv_inertia;
    glam::Mat3::from_diagonal(Vec3::Z * i)
}

pub(crate) fn velocidade_angular(rb: &RigidBody) -> f32 {
    rb.angvel()
}

fn casco(pontos: impl IntoIterator<Item = Vec3>) -> Resultado<SharedShape> {
    let p: Vec<Vector> = pontos.into_iter().map(vet).collect();
    if p.len() < 3 {
        return Err(ErroRigido::FormaInvalida(
            "casco com menos de 3 pontos".into(),
        ));
    }
    SharedShape::convex_hull(&p)
        .ok_or_else(|| ErroRigido::FormaInvalida("casco convexo degenerado".into()))
}

/// Acima disto, os cascos exatos dão lugar à decomposição aproximada do contorno.
const CASCOS_MAX: usize = 64;

/// Triângulos do lado da malha virado para um dos sentidos de Z, com os vértices do mesmo lugar soldados:
/// cobrem a silhueta sem somar a frente e o fundo. Uma chapa de um lado só vale por qualquer lado.
pub(crate) fn frente(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> (Vec<Vec2>, Vec<[u32; 3]>) {
    let mut mapa = std::collections::BTreeMap::new();
    let mut p: Vec<Vec2> = Vec::new();
    let de: Vec<u32> = pontos
        .iter()
        .map(|v| {
            let k = ((v.x * 1e4).round() as i64, (v.y * 1e4).round() as i64);
            *mapa.entry(k).or_insert_with(|| {
                p.push(v.truncate());
                p.len() as u32 - 1
            })
        })
        .collect();
    let (mut lados, mut areas) = ([Vec::new(), Vec::new()], [0.0f32; 2]);
    for t in triangulos {
        if t.iter().any(|i| *i as usize >= pontos.len()) {
            continue;
        }
        let t = t.map(|i| de[i as usize]);
        let [a, b, c] = t.map(|i| p[i as usize]);
        let area = (b - a).perp_dot(c - a);
        if area.abs() < 1e-7 {
            continue;
        }
        let k = (area < 0.0) as usize;
        areas[k] += area.abs();
        lados[k].push(if k == 1 { [t[0], t[2], t[1]] } else { t });
    }
    let [a, b] = lados;
    // o mesmo triângulo pode aparecer em profundidades diferentes
    let mut t = if areas[0] >= areas[1] { a } else { b };
    for x in &mut t {
        let k = (0..3).min_by_key(|i| x[*i]).unwrap_or(0);
        x.rotate_left(k);
    }
    t.sort_unstable();
    t.dedup();
    (p, t)
}

/// Cascos convexos que cobrem a silhueta com os vãos dela. Exatos (triângulos vizinhos fundidos enquanto
/// der convexo) ou, em malha muito detalhada, aproximados a partir do contorno.
fn cascos(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> Resultado<Vec<SharedShape>> {
    let (p, t) = frente(pontos, triangulos);
    if t.is_empty() {
        return Err(ErroRigido::FormaInvalida("malha sem triângulos".into()));
    }
    let v: Vec<Vector> = p.iter().map(|p| Vector::new(p.x, p.y)).collect();
    if t.len() <= 4096 {
        let exatos: Vec<SharedShape> = rp::parry::transformation::hertel_mehlhorn(&v, &t)
            .into_iter()
            .filter_map(SharedShape::convex_polyline)
            .collect();
        if !exatos.is_empty() && exatos.len() <= CASCOS_MAX {
            return Ok(exatos);
        }
    }
    // contorno: arestas de um triângulo só
    let mut arestas: std::collections::BTreeMap<(u32, u32), (u32, [u32; 2])> = Default::default();
    for t in &t {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let e = arestas.entry((a.min(b), a.max(b))).or_insert((0, [a, b]));
            e.0 += 1;
        }
    }
    let contorno: Vec<[u32; 2]> = arestas
        .into_values()
        .filter(|(n, _)| *n == 1)
        .map(|(_, a)| a)
        .collect();
    let parametros = rp::parry::transformation::vhacd::VHACDParameters {
        concavity: 0.01,
        resolution: 128,
        ..Default::default()
    };
    let s = SharedShape::convex_decomposition_with_params(&v, &contorno, &parametros);
    match s.as_compound() {
        Some(c) if !c.shapes().is_empty() => {
            Ok(c.shapes().iter().map(|(_, s)| s.clone()).collect())
        }
        _ => Err(ErroRigido::FormaInvalida(
            "a decomposição não gerou cascos".into(),
        )),
    }
}

/// Área da silhueta, m²: cascos de malhas com partes na frente de outras se sobrepõem, e a soma deles
/// daria massa demais.
pub(crate) fn area(f: &Forma) -> Option<f32> {
    let Forma::Decomposta { pontos, triangulos } = f else {
        return None;
    };
    let (p, t) = frente(pontos, triangulos);
    let (mut min, mut max) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
    for i in t.iter().flatten() {
        min = min.min(p[*i as usize]);
        max = max.max(p[*i as usize]);
    }
    const LINHAS: usize = 512;
    let passo = (max.y - min.y) / LINHAS as f32;
    if !(passo.is_finite() && passo > 0.0) {
        return None;
    }
    let mut total = 0.0;
    let mut trechos: Vec<(f32, f32)> = Vec::new();
    for l in 0..LINHAS {
        let y = min.y + (l as f32 + 0.5) * passo;
        trechos.clear();
        for t in &t {
            let q = t.map(|i| p[i as usize]);
            let (mut a, mut b) = (f32::INFINITY, f32::NEG_INFINITY);
            for (u, v) in [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])] {
                if (u.y <= y) != (v.y <= y) {
                    let x = u.x + (v.x - u.x) * (y - u.y) / (v.y - u.y);
                    a = a.min(x);
                    b = b.max(x);
                }
            }
            if a < b {
                trechos.push((a, b));
            }
        }
        trechos.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut fim = f32::NEG_INFINITY;
        for (a, b) in &trechos {
            total += (b - a.max(fim)).max(0.0) * passo;
            fim = fim.max(*b);
        }
    }
    Some(total)
}

/// Triângulos projetados no plano, sem os que ficam de lado e com a mesma orientação.
fn silhueta(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> Resultado<SharedShape> {
    let n = pontos.len() as u32;
    let tri: Vec<[u32; 3]> = triangulos
        .iter()
        .filter(|t| t.iter().all(|i| *i < n))
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| pontos[i as usize].truncate());
            let area = (b - a).perp_dot(c - a);
            if area.abs() < 1e-7 {
                None
            } else if area > 0.0 {
                Some(*t)
            } else {
                Some([t[0], t[2], t[1]])
            }
        })
        .collect();
    if tri.is_empty() {
        return Err(ErroRigido::FormaInvalida("malha sem triângulos".into()));
    }
    SharedShape::trimesh(pontos.iter().map(|p| vet(*p)).collect(), tri)
        .map_err(|e| ErroRigido::FormaInvalida(e.to_string()))
}

pub(crate) fn forma(f: &Forma) -> Resultado<SharedShape> {
    let min = |x: f32| x.abs().max(1e-4);
    Ok(match f {
        Forma::Caixa(m) => SharedShape::cuboid(min(m.x), min(m.y)),
        Forma::Esfera(r) => SharedShape::ball(min(*r)),
        Forma::Capsula { meia_altura, raio } => {
            SharedShape::capsule_y(meia_altura.max(0.0), min(*raio))
        }
        Forma::Cilindro { meia_altura, raio } => SharedShape::cuboid(min(*raio), min(*meia_altura)),
        Forma::Cone { meia_altura, raio } => {
            let (h, r) = (min(*meia_altura), min(*raio));
            casco([
                Vec2::new(-r, -h).extend(0.0),
                Vec2::new(r, -h).extend(0.0),
                Vec2::new(0.0, h).extend(0.0),
            ])?
        }
        Forma::Casco(p) => casco(p.iter().copied())?,
        Forma::Decomposta { pontos, triangulos } => {
            let partes = cascos(pontos, triangulos)?;
            SharedShape::compound(partes.into_iter().map(|s| (Pose::IDENTITY, s)).collect())
        }
        Forma::Malha { pontos, triangulos } => silhueta(pontos, triangulos)?,
        Forma::Alturas {
            celula,
            nx,
            alturas,
            ..
        } => {
            let nx = *nx as usize;
            if nx < 2 || alturas.len() < nx || *celula <= 0.0 {
                return Err(ErroRigido::FormaInvalida("mapa de alturas inválido".into()));
            }
            let p = (0..nx)
                .map(|i| Vector::new(i as f32 * celula, alturas[i]))
                .collect();
            SharedShape::polyline(p, None)
        }
        Forma::Semiespaco { normal } => {
            let n = Vec3::new(normal.x, normal.y, 0.0).normalize_or(Vec3::Y);
            SharedShape::halfspace(vet(n))
        }
        Forma::Composta(v) => {
            let mut partes = Vec::with_capacity(v.len());
            for (p, q, f) in v {
                let base = Pose::from_parts(vet(*p), rot(*q));
                let s = forma(f)?;
                match s.as_compound() {
                    Some(c) => {
                        partes.extend(c.shapes().iter().map(|(l, s)| (base * *l, s.clone())))
                    }
                    None => partes.push((base, s)),
                }
            }
            if partes.is_empty() {
                return Err(ErroRigido::FormaInvalida("composta vazia".into()));
            }
            SharedShape::compound(partes)
        }
    })
}

/// Referenciais da junta nos dois corpos: X no eixo pedido e ângulo zero na pose de agora.
fn quadros(eixo: Vec3, a: Vec3, b: Vec3, relativa: &Pose) -> (Pose, Pose) {
    let e = Vec2::new(eixo.x, eixo.y).normalize_or(Vec2::X);
    let um = Rotation::from_cos_sin_unchecked(e.x, e.y);
    let dois = relativa.rotation.inverse() * um;
    (Pose::from_parts(vet(a), um), Pose::from_parts(vet(b), dois))
}

pub(crate) fn junta(
    tipo: &TipoJunta,
    a: Vec3,
    b: Vec3,
    relativa: Pose,
    colidem: bool,
) -> GenericJoint {
    match tipo {
        TipoJunta::Fixa => FixedJointBuilder::new()
            .local_frame1(relativa)
            .local_frame2(Pose::IDENTITY)
            .contacts_enabled(colidem)
            .build()
            .into(),
        TipoJunta::Dobradica { limites, motor, .. } => {
            let mut j = RevoluteJointBuilder::new().contacts_enabled(colidem);
            if let Some((x, y)) = limites {
                j = j.limits([*x, *y]);
            }
            if let Some(m) = motor {
                j = j
                    .motor_velocity(m.velocidade, FIRMEZA_MOTOR)
                    .motor_max_force(m.forca_max);
            }
            let mut j: GenericJoint = j.build().into();
            (j.local_frame1, j.local_frame2) = quadros(Vec3::X, a, b, &relativa);
            j
        }
        TipoJunta::Trilho {
            eixo,
            limites,
            motor,
        } => {
            let mut j = PrismaticJointBuilder::new(Vector::X).contacts_enabled(colidem);
            if let Some((x, y)) = limites {
                j = j.limits([*x, *y]);
            }
            if let Some(m) = motor {
                j = j
                    .motor_velocity(m.velocidade, FIRMEZA_MOTOR)
                    .motor_max_force(m.forca_max);
            }
            let mut j: GenericJoint = j.build().into();
            (j.local_frame1, j.local_frame2) = quadros(*eixo, a, b, &relativa);
            j
        }
        TipoJunta::Corda { comprimento } => RopeJointBuilder::new(comprimento.max(1e-3))
            .local_anchor1(vet(a))
            .local_anchor2(vet(b))
            .contacts_enabled(colidem)
            .build()
            .into(),
    }
}
