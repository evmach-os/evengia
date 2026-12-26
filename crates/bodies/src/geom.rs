//! Funções geométricas usadas pelo corpo: rotação ótima de um grupo de partículas,
//! vetor de rotação, decomposição balanço-torção e utilidades.

use glam::{Mat3, Quat, Vec3};

/// Rotação ótima `R` que leva os vetores de repouso aos atuais, a partir da matriz
/// `A = Σ wᵢ (pᵢ - c) ⊗ dᵢ` (método iterativo de Müller et al., 2016), partindo de `guess`.
pub fn extract_rotation(a: &Mat3, guess: Quat, iterations: u32) -> Quat {
    let mut q = guess.normalize();
    if !q.is_finite() {
        q = Quat::IDENTITY;
    }
    for _ in 0..iterations {
        let r = Mat3::from_quat(q);
        let num = r.x_axis.cross(a.x_axis) + r.y_axis.cross(a.y_axis) + r.z_axis.cross(a.z_axis);
        let den =
            (r.x_axis.dot(a.x_axis) + r.y_axis.dot(a.y_axis) + r.z_axis.dot(a.z_axis)).abs() + 1e-9;
        let omega = num / den;
        let w = omega.length();
        if !w.is_finite() || w < 1e-9 {
            break;
        }
        q = (Quat::from_axis_angle(omega / w, w) * q).normalize();
    }
    q
}

/// Matriz `a ⊗ b` (coluna `a` vezes linha `b`).
pub fn outer(a: Vec3, b: Vec3) -> Mat3 {
    Mat3::from_cols(a * b.x, a * b.y, a * b.z)
}

/// Vetor de rotação (eixo × ângulo, rad) pelo caminho mais curto.
pub fn rotation_vector(q: Quat) -> Vec3 {
    let q = if q.w < 0.0 { -q } else { q };
    let v = Vec3::new(q.x, q.y, q.z);
    let s = v.length();
    if s < 1e-7 {
        return v * 2.0;
    }
    let angle = 2.0 * s.atan2(q.w);
    v * (angle / s)
}

/// Quatérnio a partir de um vetor de rotação.
pub fn from_rotation_vector(v: Vec3) -> Quat {
    let a = v.length();
    if a < 1e-9 {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(v / a, a)
}

/// Ângulo de torção de `q` em torno do eixo unitário `axis` (decomposição balanço-torção),
/// em (-π, π].
pub fn twist_angle(q: Quat, axis: Vec3) -> f32 {
    let q = if q.w < 0.0 { -q } else { q };
    let p = Vec3::new(q.x, q.y, q.z).dot(axis);
    let a = 2.0 * p.atan2(q.w);
    wrap_angle(a)
}

/// Ângulo em (-π, π].
pub fn wrap_angle(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    let mut x = a % tau;
    if x > std::f32::consts::PI {
        x -= tau;
    } else if x <= -std::f32::consts::PI {
        x += tau;
    }
    x
}

/// Vetor unitário perpendicular a `u`, estável (prefere o eixo X do corpo).
pub fn perpendicular(u: Vec3) -> Vec3 {
    let u = u.normalize_or(Vec3::Y);
    let r = if u.dot(Vec3::X).abs() < 0.9 {
        Vec3::X
    } else {
        Vec3::Z
    };
    (r - u * r.dot(u)).normalize_or(Vec3::Z)
}

/// Interpolação suave de Hermite em [0, 1].
pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Remove a componente de `v` ao longo de `up`.
pub fn horizontal(v: Vec3, up: Vec3) -> Vec3 {
    v - up * v.dot(up)
}

/// Limita o módulo de um vetor.
pub fn clamp_length(v: Vec3, max: f32) -> Vec3 {
    let l = v.length();
    if l > max && l > 0.0 { v * (max / l) } else { v }
}

/// Distância de um ponto ao segmento `a`–`b`.
pub fn point_segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}
