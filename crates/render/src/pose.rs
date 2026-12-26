//! Pose de câmera (posição, rotação e projeção) já avaliada para um quadro.

use glam::{Mat4, Quat, Vec3};

/// Projeção da câmera. Ângulos em radianos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// Perspectiva com campo de visão vertical `fov` (radianos).
    Perspectiva {
        /// Campo de visão vertical, rad.
        fov: f32,
        /// Plano próximo, m.
        near: f32,
        /// Plano distante, m.
        far: f32,
    },
    /// Ortográfica: `meia_altura` metros visíveis acima e abaixo do centro.
    Ortografica {
        /// Meia altura visível, m.
        meia_altura: f32,
        /// Plano próximo, m (pode ser negativo).
        near: f32,
        /// Plano distante, m.
        far: f32,
    },
    /// Mistura entre perspectiva (`t = 0`) e ortográfica (`t = 1`), usada nas transições
    /// suaves entre câmeras de projeções diferentes. A matriz é a interpolação elemento a
    /// elemento das duas matrizes.
    Mista {
        /// Campo de visão vertical da parte perspectiva, rad.
        fov: f32,
        /// Meia altura da parte ortográfica, m.
        meia_altura: f32,
        /// Plano próximo, m.
        near: f32,
        /// Plano distante, m.
        far: f32,
        /// Peso da ortográfica, 0..1.
        t: f32,
    },
}

impl Default for Projection {
    fn default() -> Self {
        Self::Perspectiva {
            fov: 60f32.to_radians(),
            near: 0.05,
            far: 2000.0,
        }
    }
}

/// Forma canônica usada na interpolação: (fov, meia_altura, near, far, peso ortográfico).
#[derive(Clone, Copy, Debug)]
struct Canonica {
    fov: Option<f32>,
    meia_altura: Option<f32>,
    near: f32,
    far: f32,
    t: f32,
}

impl Projection {
    /// Plano próximo, m.
    pub fn near(&self) -> f32 {
        match *self {
            Self::Perspectiva { near, .. }
            | Self::Ortografica { near, .. }
            | Self::Mista { near, .. } => near,
        }
    }

    /// Plano distante, m.
    pub fn far(&self) -> f32 {
        match *self {
            Self::Perspectiva { far, .. }
            | Self::Ortografica { far, .. }
            | Self::Mista { far, .. } => far,
        }
    }

    /// Peso da parte ortográfica: 0 = perspectiva pura, 1 = ortográfica pura.
    pub fn ortho_weight(&self) -> f32 {
        match *self {
            Self::Perspectiva { .. } => 0.0,
            Self::Ortografica { .. } => 1.0,
            Self::Mista { t, .. } => t.clamp(0.0, 1.0),
        }
    }

    /// Matriz de projeção (mão direita, profundidade 0..1 do wgpu) para a razão de aspecto
    /// `aspect` = largura / altura.
    pub fn matrix(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(1e-4);
        match *self {
            Self::Perspectiva { fov, near, far } => perspectiva(fov, aspect, near, far),
            Self::Ortografica {
                meia_altura,
                near,
                far,
            } => ortografica(meia_altura, aspect, near, far),
            Self::Mista {
                fov,
                meia_altura,
                near,
                far,
                t,
            } => {
                let t = t.clamp(0.0, 1.0);
                let p = perspectiva(fov, aspect, near, far);
                let o = ortografica(meia_altura, aspect, near, far);
                Mat4::from_cols(
                    p.x_axis.lerp(o.x_axis, t),
                    p.y_axis.lerp(o.y_axis, t),
                    p.z_axis.lerp(o.z_axis, t),
                    p.w_axis.lerp(o.w_axis, t),
                )
            }
        }
    }

    fn canonica(&self) -> Canonica {
        match *self {
            Self::Perspectiva { fov, near, far } => Canonica {
                fov: Some(fov),
                meia_altura: None,
                near,
                far,
                t: 0.0,
            },
            Self::Ortografica {
                meia_altura,
                near,
                far,
            } => Canonica {
                fov: None,
                meia_altura: Some(meia_altura),
                near,
                far,
                t: 1.0,
            },
            Self::Mista {
                fov,
                meia_altura,
                near,
                far,
                t,
            } => Canonica {
                fov: Some(fov),
                meia_altura: Some(meia_altura),
                near,
                far,
                t,
            },
        }
    }

    /// Interpola duas projeções (`t = 0` dá `a`, `t = 1` dá `b`): FOV, meia altura e planos
    /// são interpolados; entre perspectiva e ortográfica o resultado é [`Projection::Mista`].
    pub fn lerp(a: &Projection, b: &Projection, t: f32) -> Projection {
        let t = t.clamp(0.0, 1.0);
        let ca = a.canonica();
        let cb = b.canonica();
        let mix = |x: Option<f32>, y: Option<f32>, padrao: f32| -> f32 {
            match (x, y) {
                (Some(x), Some(y)) => x + (y - x) * t,
                (Some(x), None) => x,
                (None, Some(y)) => y,
                (None, None) => padrao,
            }
        };
        let fov = mix(ca.fov, cb.fov, 60f32.to_radians());
        let meia_altura = mix(ca.meia_altura, cb.meia_altura, 10.0);
        let near = ca.near + (cb.near - ca.near) * t;
        let far = ca.far + (cb.far - ca.far) * t;
        let w = ca.t + (cb.t - ca.t) * t;
        if w <= 1e-4 {
            Projection::Perspectiva { fov, near, far }
        } else if w >= 1.0 - 1e-4 {
            Projection::Ortografica {
                meia_altura,
                near,
                far,
            }
        } else {
            Projection::Mista {
                fov,
                meia_altura,
                near,
                far,
                t: w,
            }
        }
    }
}

fn perspectiva(fov: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let near = near.max(1e-4);
    let far = far.max(near * 1.001);
    glam::camera::rh::proj::directx::perspective(fov.clamp(1e-3, 3.1), aspect, near, far)
}

fn ortografica(meia_altura: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let h = meia_altura.max(1e-4);
    let w = h * aspect;
    let far = if far > near { far } else { near + 1.0 };
    glam::camera::rh::proj::directx::orthographic(-w, w, -h, h, near, far)
}

/// Pose de câmera para um quadro: a câmera olha para `-Z` local, com `+Y` local para cima.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPose {
    /// Posição no mundo, m.
    pub position: Vec3,
    /// Rotação (local → mundo).
    pub rotation: Quat,
    /// Projeção.
    pub projection: Projection,
}

impl Default for CameraPose {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 2.0, 10.0),
            rotation: Quat::IDENTITY,
            projection: Projection::default(),
        }
    }
}

impl CameraPose {
    /// Pose olhando de `eye` para `target`, com `up` como referência de "para cima".
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3, projection: Projection) -> Self {
        Self {
            position: eye,
            rotation: look_rotation(target - eye, up),
            projection,
        }
    }

    /// Direção para onde a câmera olha (`-Z` local).
    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }

    /// Direita da câmera (`+X` local).
    pub fn right(&self) -> Vec3 {
        self.rotation * Vec3::X
    }

    /// Cima da câmera (`+Y` local).
    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }

    /// Matriz de visão (mundo → câmera).
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::from_rotation_translation(self.rotation.normalize(), self.position).inverse()
    }

    /// Matriz de projeção para a razão de aspecto dada.
    pub fn projection_matrix(&self, aspect: f32) -> Mat4 {
        self.projection.matrix(aspect)
    }

    /// Projeção × visão.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection_matrix(aspect) * self.view_matrix()
    }
}

/// Rotação que faz `-Z` apontar para `dir`, mantendo `up` como referência vertical. Se `dir`
/// for paralelo a `up`, usa `-Z` do mundo como referência alternativa.
pub fn look_rotation(dir: Vec3, up: Vec3) -> Quat {
    let f = dir.normalize_or(Vec3::NEG_Z);
    let mut up = up.normalize_or(Vec3::Y);
    if f.cross(up).length_squared() < 1e-8 {
        up = if f.y.abs() > 0.9 {
            Vec3::NEG_Z
        } else {
            Vec3::Y
        };
    }
    let r = f.cross(up).normalize();
    let u = r.cross(f);
    Quat::from_mat3(&glam::Mat3::from_cols(r, u, -f)).normalize()
}
