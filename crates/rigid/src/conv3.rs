//! Conversões e formas do Rapier 3D.

use super::rp;
use crate::tipos::{ErroRigido, FIRMEZA_MOTOR, Forma, Resultado, TipoJunta};
use glam::{Quat, Vec3};
use rp::math::{AngVector, Pose, Rotation, Vector};
use rp::parry::shape::{SharedShape, TriMeshFlags};
use rp::prelude::*;

pub(crate) fn vet(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

pub(crate) fn dev(v: Vector, _z: f32) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub(crate) fn direcao(v: Vector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub(crate) fn ang(v: Vec3) -> AngVector {
    AngVector::new(v.x, v.y, v.z)
}

pub(crate) fn dev_ang(v: AngVector) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

pub(crate) fn rot(q: Quat) -> Rotation {
    let q = if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    Rotation::from_xyzw(q.x, q.y, q.z, q.w)
}

pub(crate) fn dev_rot(q: &Rotation) -> Quat {
    Quat::from_xyzw(q.x, q.y, q.z, q.w)
}

/// Inversa da inércia no mundo, já com as travas.
pub(crate) fn inercia_inversa(b: &RigidBody) -> glam::Mat3 {
    let i = b.mass_properties().effective_world_inv_inertia;
    glam::Mat3::from_cols(
        dev_ang(i * vet(Vec3::X)),
        dev_ang(i * vet(Vec3::Y)),
        dev_ang(i * vet(Vec3::Z)),
    )
}

pub(crate) fn velocidade_angular(rb: &RigidBody) -> AngVector {
    rb.angvel()
}

/// Em 3D o volume dos cascos já é o do corpo.
pub(crate) fn area(_f: &Forma) -> Option<f32> {
    None
}

fn malha(pontos: &[Vec3], triangulos: &[[u32; 3]]) -> Resultado<(Vec<Vector>, Vec<[u32; 3]>)> {
    let n = pontos.len() as u32;
    let tri: Vec<[u32; 3]> = triangulos
        .iter()
        .filter(|t| t.iter().all(|i| *i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .copied()
        .collect();
    if tri.is_empty() {
        return Err(ErroRigido::FormaInvalida("malha sem triângulos".into()));
    }
    Ok((pontos.iter().map(|p| vet(*p)).collect(), tri))
}

pub(crate) fn forma(f: &Forma) -> Resultado<SharedShape> {
    let min = |x: f32| x.abs().max(1e-4);
    Ok(match f {
        Forma::Caixa(m) => SharedShape::cuboid(min(m.x), min(m.y), min(m.z)),
        Forma::Esfera(r) => SharedShape::ball(min(*r)),
        Forma::Capsula { meia_altura, raio } => {
            SharedShape::capsule_y(meia_altura.max(0.0), min(*raio))
        }
        Forma::Cilindro { meia_altura, raio } => {
            SharedShape::cylinder(min(*meia_altura), min(*raio))
        }
        Forma::Cone { meia_altura, raio } => SharedShape::cone(min(*meia_altura), min(*raio)),
        Forma::Casco(p) => {
            let p: Vec<Vector> = p.iter().map(|p| vet(*p)).collect();
            if p.len() < 4 {
                return Err(ErroRigido::FormaInvalida(
                    "casco com menos de 4 pontos".into(),
                ));
            }
            SharedShape::convex_hull(&p)
                .ok_or_else(|| ErroRigido::FormaInvalida("casco convexo degenerado".into()))?
        }
        Forma::Decomposta { pontos, triangulos } => {
            let (p, t) = malha(pontos, triangulos)?;
            let s = SharedShape::convex_decomposition(&p, &t);
            if s.as_compound().is_none_or(|c| c.shapes().is_empty()) {
                return Err(ErroRigido::FormaInvalida(
                    "a decomposição não gerou cascos".into(),
                ));
            }
            s
        }
        Forma::Malha { pontos, triangulos } => {
            let (p, t) = malha(pontos, triangulos)?;
            SharedShape::trimesh_with_flags(p, t, TriMeshFlags::FIX_INTERNAL_EDGES)
                .map_err(|e| ErroRigido::FormaInvalida(e.to_string()))?
        }
        Forma::Alturas {
            celula,
            nx,
            nz,
            alturas,
        } => {
            let (nx, nz) = (*nx as usize, *nz as usize);
            if nx < 2 || nz < 2 || alturas.len() != nx * nz || *celula <= 0.0 {
                return Err(ErroRigido::FormaInvalida("mapa de alturas inválido".into()));
            }
            // o Rapier guarda por colunas (Z mais rápido) e centra a grade na origem
            let mut dados = Vec::with_capacity(nx * nz);
            for ix in 0..nx {
                for iz in 0..nz {
                    dados.push(alturas[iz * nx + ix]);
                }
            }
            let (lx, lz) = ((nx - 1) as f32 * celula, (nz - 1) as f32 * celula);
            let grade =
                SharedShape::heightfield(Array2::new(nz, nx, dados), Vector::new(lx, 1.0, lz));
            SharedShape::compound(vec![(
                Pose::from_translation(Vector::new(lx * 0.5, 0.0, lz * 0.5)),
                grade,
            )])
        }
        Forma::Semiespaco { normal } => SharedShape::halfspace(vet(normal.normalize_or(Vec3::Y))),
        Forma::Composta(v) => composta(v)?,
    })
}

fn composta(v: &[(Vec3, Quat, Forma)]) -> Resultado<SharedShape> {
    let mut partes = Vec::with_capacity(v.len());
    for (p, q, f) in v {
        let base = Pose::from_parts(vet(*p), rot(*q));
        let s = forma(f)?;
        match s.as_compound() {
            Some(c) => partes.extend(c.shapes().iter().map(|(l, s)| (base * *l, s.clone()))),
            None => partes.push((base, s)),
        }
    }
    if partes.is_empty() {
        return Err(ErroRigido::FormaInvalida("composta vazia".into()));
    }
    Ok(SharedShape::compound(partes))
}

/// Referenciais da junta nos dois corpos: X no eixo pedido e ângulo zero na pose de agora.
fn quadros(eixo: Vec3, a: Vec3, b: Vec3, relativa: &Pose) -> (Pose, Pose) {
    let q = Quat::from_rotation_arc(Vec3::X, eixo.normalize_or(Vec3::Y));
    let um = rot(q);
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
        TipoJunta::Dobradica {
            eixo: e,
            limites,
            motor,
        } => {
            let mut j = RevoluteJointBuilder::new(Vector::X).contacts_enabled(colidem);
            if let Some((x, y)) = limites {
                j = j.limits([*x, *y]);
            }
            if let Some(m) = motor {
                j = j
                    .motor_velocity(m.velocidade, FIRMEZA_MOTOR)
                    .motor_max_force(m.forca_max);
            }
            let mut j: GenericJoint = j.build().into();
            (j.local_frame1, j.local_frame2) = quadros(*e, a, b, &relativa);
            j
        }
        TipoJunta::Trilho {
            eixo: e,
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
            (j.local_frame1, j.local_frame2) = quadros(*e, a, b, &relativa);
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
