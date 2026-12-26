//! O que aparece: tronco de visão, tamanho na tela e fatias do terreno.

use crate::pose::CameraPose;
use crate::scene::VisualVertex;
use glam::{Mat4, Vec3, Vec4};
use sim_core::Aabb;
use std::ops::Range;

/// Tronco de visão (planos com a normal para dentro).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tronco {
    planos: [Vec4; 6],
}

impl Tronco {
    /// Pelos planos de uma matriz de projeção × vista (profundidade 0..1).
    pub(crate) fn de(vp: Mat4) -> Self {
        let l = vp.transpose();
        let (x, y, z, w) = (l.x_axis, l.y_axis, l.z_axis, l.w_axis);
        Self {
            planos: [w + x, w - x, w + y, w - y, z, w - z].map(|p| {
                let n = p.truncate().length();
                if n > 1e-12 { p / n } else { Vec4::W }
            }),
        }
    }

    /// Sem o plano próximo: quem está entre a luz e a cena ainda projeta sombra.
    pub(crate) fn da_luz(vp: Mat4) -> Self {
        let mut t = Self::de(vp);
        t.planos[4] = Vec4::W;
        t
    }

    /// A caixa toca o tronco (conservador).
    pub(crate) fn ve(&self, b: &Aabb) -> bool {
        let c = (b.min + b.max) * 0.5;
        let m = (b.max - b.min) * 0.5;
        self.planos.iter().all(|p| {
            let n = p.truncate();
            n.dot(c) + p.w + n.abs().dot(m) >= 0.0
        })
    }

    /// A esfera toca o tronco (conservador).
    #[inline]
    pub(crate) fn ve_esfera(&self, c: Vec3, r: f32) -> bool {
        self.planos.iter().all(|p| p.truncate().dot(c) + p.w >= -r)
    }
}

/// Distância de um ponto à caixa, m.
pub(crate) fn distancia(p: Vec3, b: &Aabb) -> f32 {
    (p - p.clamp(b.min, b.max)).length()
}

/// Fração da altura da tela ocupada pela caixa (pela esfera que a envolve).
pub(crate) fn tamanho_na_tela(b: &Aabb, camera: &CameraPose, proj: &Mat4) -> f32 {
    let raio = (b.max - b.min).length() * 0.5;
    let d = ((b.min + b.max) * 0.5 - camera.position).length();
    // `w` do clip no centro: a distância na perspectiva, 1 na ortográfica
    let w = (-proj.z_axis.w * d + proj.w_axis.w).max(1e-3);
    if d <= raio && camera.projection.ortho_weight() < 0.5 {
        return 1.0;
    }
    (raio * proj.y_axis.y / w).max(0.0)
}

/// Pedaço do terreno com a caixa dele.
#[derive(Clone, Debug)]
pub(crate) struct Fatia {
    pub indices: Range<u32>,
    pub limites: Aabb,
}

/// Reordena os triângulos por quadra para descartar o que está fora da vista.
pub(crate) fn fatiar(vertices: &[VisualVertex], indices: &[u32]) -> (Vec<u32>, Vec<Fatia>) {
    const POR_LADO: f32 = 16.0;
    let p = |i: u32| Vec3::from_array(vertices[i as usize].position);
    let mut caixa = Aabb::EMPTY;
    for v in vertices {
        caixa.grow(Vec3::from_array(v.position));
    }
    let tam = caixa.max - caixa.min;
    let lado = (tam.x.max(tam.z) / POR_LADO).max(8.0);
    let mut tris: Vec<(u32, u32)> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let c = (p(t[0]) + p(t[1]) + p(t[2])) / 3.0 - caixa.min;
            let q = (c / lado).max(Vec3::ZERO);
            (((q.z as u32) << 16) | (q.x as u32), k as u32)
        })
        .collect();
    tris.sort_unstable();
    let mut out = Vec::with_capacity(indices.len());
    let mut fatias: Vec<Fatia> = Vec::new();
    let mut atual = None;
    for (quadra, k) in tris {
        if atual != Some(quadra) {
            atual = Some(quadra);
            fatias.push(Fatia {
                indices: out.len() as u32..out.len() as u32,
                limites: Aabb::EMPTY,
            });
        }
        if let Some(f) = fatias.last_mut() {
            for &i in &indices[k as usize * 3..k as usize * 3 + 3] {
                out.push(i);
                f.limites.grow(p(i));
            }
            f.indices.end = out.len() as u32;
        }
    }
    (out, fatias)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::Projection;

    fn camera() -> CameraPose {
        CameraPose::look_at(
            Vec3::ZERO,
            Vec3::NEG_Z,
            Vec3::Y,
            Projection::Perspectiva {
                fov: 1.0,
                near: 0.1,
                far: 100.0,
            },
        )
    }

    fn caixa(c: Vec3) -> Aabb {
        Aabb::new(c - Vec3::splat(0.5), c + Vec3::splat(0.5))
    }

    #[test]
    fn descarta_o_que_esta_fora() {
        let c = camera();
        let t = Tronco::de(c.view_projection(1.5));
        assert!(t.ve(&caixa(Vec3::new(0.0, 0.0, -10.0))));
        assert!(!t.ve(&caixa(Vec3::new(0.0, 0.0, 10.0))));
        assert!(!t.ve(&caixa(Vec3::new(50.0, 0.0, -10.0))));
        assert!(!t.ve(&caixa(Vec3::new(0.0, 0.0, -150.0))));
        assert!(t.ve_esfera(Vec3::new(0.0, 0.0, 0.5), 1.0));
        assert!(!t.ve_esfera(Vec3::new(0.0, 0.0, 5.0), 1.0));
    }

    #[test]
    fn tamanho_na_tela_cai_com_a_distancia() {
        let c = camera();
        let p = c.projection_matrix(1.5);
        let perto = tamanho_na_tela(&caixa(Vec3::NEG_Z * 5.0), &c, &p);
        let longe = tamanho_na_tela(&caixa(Vec3::NEG_Z * 50.0), &c, &p);
        assert!(perto > longe * 9.0 && perto < longe * 11.0);
    }

    #[test]
    fn fatias_guardam_todos_os_triangulos() {
        let n = 41u32;
        let mut v = Vec::new();
        for z in 0..n {
            for x in 0..n {
                v.push(VisualVertex {
                    position: [x as f32 * 10.0, 0.0, z as f32 * 10.0],
                    ..Default::default()
                });
            }
        }
        let mut t = Vec::new();
        for z in 0..n - 1 {
            for x in 0..n - 1 {
                let a = z * n + x;
                t.extend([a, a + n, a + 1, a + 1, a + n, a + n + 1]);
            }
        }
        let (novos, fatias) = fatiar(&v, &t);
        assert_eq!(novos.len(), t.len());
        assert!(fatias.len() > 100);
        let soma: u32 = fatias.iter().map(|f| f.indices.end - f.indices.start).sum();
        assert_eq!(soma as usize, t.len());
        let (mut a, mut b) = (novos, t);
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b);
    }
}
