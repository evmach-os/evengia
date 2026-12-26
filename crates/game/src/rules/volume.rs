//! Volumes de gatilho e checkpoint: caixa orientada, esfera e cápsula. No modo 2D o volume vira
//! a figura correspondente no plano XY (retângulo, círculo, cápsula plana): a coordenada `z` é
//! ignorada.

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Dim, Transform};

fn quat_identidade(q: &Quat) -> bool {
    *q == Quat::IDENTITY
}

/// Meia espessura usada no eixo Z de volumes no modo 2D (o plano é "infinito" em Z).
const Z_2D: f32 = 1.0e6;

/// Volume no espaço do mundo.
///
/// ```ron
/// Caixa(centro: (0.0, 1.0, -12.0), meia: (2.0, 1.0, 1.0))
/// Esfera(centro: (4.0, 0.0, 0.0), raio: 3.0)
/// Capsula(a: (0.0, 0.0, 0.0), b: (0.0, 2.0, 0.0), raio: 0.5)
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Volume {
    /// Caixa orientada.
    Caixa {
        /// Centro, m.
        #[serde(default)]
        centro: Vec3,
        /// Meias dimensões, m.
        meia: Vec3,
        /// Rotação (em 2D, só em torno de Z faz sentido).
        #[serde(default, skip_serializing_if = "quat_identidade")]
        rotacao: Quat,
    },
    /// Esfera (círculo em 2D).
    Esfera {
        /// Centro, m.
        #[serde(default)]
        centro: Vec3,
        /// Raio, m.
        raio: f32,
    },
    /// Cápsula entre dois pontos (cápsula plana em 2D).
    Capsula {
        /// Ponta A, m.
        a: Vec3,
        /// Ponta B, m.
        b: Vec3,
        /// Raio, m.
        raio: f32,
    },
}

impl Default for Volume {
    fn default() -> Self {
        Volume::Esfera {
            centro: Vec3::ZERO,
            raio: 1.0,
        }
    }
}

fn dist_segmento(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > 1e-12 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

impl Volume {
    /// Caixa alinhada aos eixos.
    pub fn caixa(centro: Vec3, meia: Vec3) -> Self {
        Volume::Caixa {
            centro,
            meia,
            rotacao: Quat::IDENTITY,
        }
    }

    /// Esfera.
    pub fn esfera(centro: Vec3, raio: f32) -> Self {
        Volume::Esfera { centro, raio }
    }

    /// Contém o ponto (no 2D, só X e Y contam).
    pub fn contains(&self, p: Vec3, dim: Dim) -> bool {
        let d2 = dim == Dim::D2;
        match self {
            Volume::Caixa {
                centro,
                meia,
                rotacao,
            } => {
                let mut q = p;
                if d2 {
                    q.z = centro.z;
                }
                let l = rotacao.conjugate() * (q - *centro);
                l.x.abs() <= meia.x && l.y.abs() <= meia.y && (d2 || l.z.abs() <= meia.z)
            }
            Volume::Esfera { centro, raio } => {
                let mut q = p;
                if d2 {
                    q.z = centro.z;
                }
                q.distance_squared(*centro) <= raio * raio
            }
            Volume::Capsula { a, b, raio } => {
                if d2 {
                    let pp = Vec3::new(p.x, p.y, 0.0);
                    let aa = Vec3::new(a.x, a.y, 0.0);
                    let bb = Vec3::new(b.x, b.y, 0.0);
                    dist_segmento(pp, aa, bb) <= *raio
                } else {
                    dist_segmento(p, *a, *b) <= *raio
                }
            }
        }
    }

    /// Centro do volume.
    pub fn centro(&self) -> Vec3 {
        match self {
            Volume::Caixa { centro, .. } | Volume::Esfera { centro, .. } => *centro,
            Volume::Capsula { a, b, .. } => (*a + *b) * 0.5,
        }
    }

    /// Caixa envolvente (no 2D, infinita em Z).
    pub fn aabb(&self, dim: Dim) -> Aabb {
        let mut b = match self {
            Volume::Caixa {
                centro,
                meia,
                rotacao,
            } => {
                let mut b = Aabb::EMPTY;
                for i in 0..8 {
                    let c = Vec3::new(
                        if i & 1 == 0 { -meia.x } else { meia.x },
                        if i & 2 == 0 { -meia.y } else { meia.y },
                        if i & 4 == 0 { -meia.z } else { meia.z },
                    );
                    b.grow(*centro + *rotacao * c);
                }
                b
            }
            Volume::Esfera { centro, raio } => {
                Aabb::new(*centro - Vec3::splat(*raio), *centro + Vec3::splat(*raio))
            }
            Volume::Capsula { a, b, raio } => {
                let r = Vec3::splat(*raio);
                Aabb::new(a.min(*b) - r, a.max(*b) + r)
            }
        };
        if dim == Dim::D2 {
            b.min.z = -Z_2D;
            b.max.z = Z_2D;
        }
        b
    }

    /// Volume deslocado.
    pub fn translated(&self, d: Vec3) -> Volume {
        match self {
            Volume::Caixa {
                centro,
                meia,
                rotacao,
            } => Volume::Caixa {
                centro: *centro + d,
                meia: *meia,
                rotacao: *rotacao,
            },
            Volume::Esfera { centro, raio } => Volume::Esfera {
                centro: *centro + d,
                raio: *raio,
            },
            Volume::Capsula { a, b, raio } => Volume::Capsula {
                a: *a + d,
                b: *b + d,
                raio: *raio,
            },
        }
    }

    /// Volume levado por uma transformação (instância de prefab ou região): posições passam
    /// pela transformação, a rotação compõe e as medidas escalam.
    pub fn transformed(&self, t: &Transform) -> Volume {
        let s = t.scale.abs();
        let s_max = s.x.max(s.y).max(s.z);
        match self {
            Volume::Caixa {
                centro,
                meia,
                rotacao,
            } => Volume::Caixa {
                centro: t.apply(*centro),
                meia: *meia * s,
                rotacao: t.rotation * *rotacao,
            },
            Volume::Esfera { centro, raio } => Volume::Esfera {
                centro: t.apply(*centro),
                raio: raio * s_max,
            },
            Volume::Capsula { a, b, raio } => Volume::Capsula {
                a: t.apply(*a),
                b: t.apply(*b),
                raio: raio * s_max,
            },
        }
    }

    /// Erro de medida (dimensões não positivas).
    pub fn check(&self) -> Result<(), String> {
        let ok = match self {
            Volume::Caixa { meia, .. } => meia.x > 0.0 && meia.y > 0.0 && meia.z >= 0.0,
            Volume::Esfera { raio, .. } | Volume::Capsula { raio, .. } => *raio > 0.0,
        };
        if ok && !self.centro().is_finite() {
            return Err("volume com coordenadas inválidas".into());
        }
        if ok {
            Ok(())
        } else {
            Err("volume com medidas não positivas".into())
        }
    }
}
