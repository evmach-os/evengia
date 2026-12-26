//! Tipos geométricos compartilhados.

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Posição, rotação e escala.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Transform {
    /// Translação, m.
    pub translation: Vec3,
    /// Rotação.
    pub rotation: Quat,
    /// Escala por eixo.
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// Transformação identidade.
    pub const IDENTITY: Self = Self {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// Só translação.
    pub fn from_translation(t: Vec3) -> Self {
        Self {
            translation: t,
            ..Self::IDENTITY
        }
    }

    /// Aplica a um ponto.
    pub fn apply(&self, p: Vec3) -> Vec3 {
        self.translation + self.rotation * (self.scale * p)
    }

    /// Aplica a um vetor (sem translação).
    pub fn apply_vector(&self, v: Vec3) -> Vec3 {
        self.rotation * (self.scale * v)
    }

    /// Matriz 4×4.
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }

    /// Composição: `self` aplicado depois de `child` (pai * filho).
    pub fn mul(&self, child: &Transform) -> Transform {
        Transform {
            translation: self.apply(child.translation),
            rotation: self.rotation * child.rotation,
            scale: self.scale * child.scale,
        }
    }
}

/// Caixa alinhada aos eixos.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aabb {
    /// Canto mínimo.
    pub min: Vec3,
    /// Canto máximo.
    pub max: Vec3,
}

impl Default for Aabb {
    /// Caixa vazia ([`Aabb::EMPTY`]).
    fn default() -> Self {
        Self::EMPTY
    }
}

impl Aabb {
    /// Caixa vazia (min = +inf, max = -inf).
    pub const EMPTY: Self = Self {
        min: Vec3::splat(f32::INFINITY),
        max: Vec3::splat(f32::NEG_INFINITY),
    };

    /// Nova caixa.
    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    /// Contém o ponto.
    pub fn contains(&self, p: Vec3) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    /// Expande para incluir o ponto.
    pub fn grow(&mut self, p: Vec3) {
        self.min = self.min.min(p);
        self.max = self.max.max(p);
    }

    /// Centro.
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Tamanho.
    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }

    /// Interseção com outra caixa.
    pub fn intersects(&self, o: &Aabb) -> bool {
        self.min.cmple(o.max).all() && self.max.cmpge(o.min).all()
    }
}
