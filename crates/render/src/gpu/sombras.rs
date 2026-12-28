//! Enquadramento dos mapas de sombra: cascatas do sol e faces das luzes de cena.

use crate::hibridos::{FormaLuz, LuzCena};
use crate::pose::{CameraPose, Projection};
use crate::quality::QualitySettings;
use glam::{Mat4, Vec3};
use sim_core::Aabb;

/// Máximo de cascatas.
pub(crate) const CASCATAS: usize = 4;

/// Vista e projeção de um mapa de sombra.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VistaSombra {
    pub view: Mat4,
    pub proj: Mat4,
    /// Distância à câmera (no eixo da vista) onde a cascata termina, m.
    pub fim: f32,
    /// Onde ela começa, m (0 = não é cascata).
    pub ini: f32,
    /// Lado do texel no mundo, m.
    pub texel: f32,
    /// Extensão de profundidade, m.
    pub alcance: f32,
}

impl VistaSombra {
    pub(crate) fn view_proj(&self) -> Mat4 {
        self.proj * self.view
    }
}

fn com_faixa(p: Projection, a: f32, b: f32) -> Projection {
    match p {
        Projection::Perspectiva { fov, .. } => Projection::Perspectiva {
            fov,
            near: a,
            far: b,
        },
        Projection::Ortografica { meia_altura, .. } => Projection::Ortografica {
            meia_altura,
            near: a,
            far: b,
        },
        Projection::Mista {
            fov,
            meia_altura,
            t,
            ..
        } => Projection::Mista {
            fov,
            meia_altura,
            near: a,
            far: b,
            t,
        },
    }
}

fn cantos(b: &Aabb) -> [Vec3; 8] {
    std::array::from_fn(|k| {
        Vec3::new(
            if k & 1 == 0 { b.min.x } else { b.max.x },
            if k & 2 == 0 { b.min.y } else { b.max.y },
            if k & 4 == 0 { b.min.z } else { b.max.z },
        )
    })
}

/// Cascatas do sol. Cada uma envolve o pedaço do tronco da câmera numa esfera (o tamanho não
/// muda quando a câmera gira) e anda de texel em texel (a borda da sombra não treme).
pub(crate) fn cascatas(
    camera: &CameraPose,
    aspect: f32,
    luz: Vec3,
    cena: &Aabb,
    s: &QualitySettings,
) -> Vec<VistaSombra> {
    let luz = luz.normalize_or_zero();
    if luz == Vec3::ZERO || !cena.min.is_finite() || !cena.max.is_finite() {
        return Vec::new();
    }
    let n = (s.shadow_cascades as usize).clamp(1, CASCATAS);
    let perto = camera.projection.near().max(0.05);
    let longe = camera
        .projection
        .far()
        .min(s.shadow_distance)
        .max(perto * 2.0);
    let up = if luz.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
    // base fixa da luz, na origem: a grade de texels não depende da câmera
    let view = glam::camera::rh::view::look_at_mat4(luz, Vec3::ZERO, up);
    let (mut z_min, mut z_max) = (f32::INFINITY, f32::NEG_INFINITY);
    for p in cantos(cena) {
        let z = view.transform_point3(p).z;
        z_min = z_min.min(z);
        z_max = z_max.max(z);
    }
    let inv_vista = camera.view_matrix().inverse();
    let mut out = Vec::with_capacity(n);
    let mut a = perto;
    for k in 0..n {
        let f = (k + 1) as f32 / n as f32;
        let log = perto * (longe / perto).powf(f);
        let lin = perto + (longe - perto) * f;
        let b = if k + 1 == n {
            longe
        } else {
            log * 0.7 + lin * 0.3
        };
        let inv = inv_vista * com_faixa(camera.projection, a, b).matrix(aspect).inverse();
        let pts: [Vec3; 8] = std::array::from_fn(|i| {
            inv.project_point3(Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { 0.0 } else { 1.0 },
            ))
        });
        let centro = pts.iter().copied().sum::<Vec3>() / 8.0;
        let raio = pts
            .iter()
            .map(|p| p.distance(centro))
            .fold(0.5f32, f32::max);
        let raio = (raio * 16.0).ceil() / 16.0;
        // margem de dois texels para o filtro
        let texel = raio * 2.0 / (s.shadow_map_size.max(8) as f32 - 4.0);
        let meio = raio + texel * 2.0;
        let c = view.transform_point3(centro);
        let cx = (c.x / texel).round() * texel;
        let cy = (c.y / texel).round() * texel;
        // profundidade: quem está entre a luz e a cascata projeta sombra nela
        let z1 = z_max.min(c.z + raio + 1000.0).max(c.z - raio) + 1.0;
        let z0 = z_min.max(c.z - raio).min(c.z + raio) - 1.0;
        // em degraus: um corpo que se mexe na borda da cena mudaria a escala da profundidade
        let (z0, z1) = ((z0 / 16.0).floor() * 16.0, (z1 / 16.0).ceil() * 16.0);
        let proj = glam::camera::rh::proj::directx::orthographic(
            cx - meio,
            cx + meio,
            cy - meio,
            cy + meio,
            -z1,
            -z0,
        );
        out.push(VistaSombra {
            view,
            proj,
            fim: b,
            ini: if k == 0 { 0.0 } else { a },
            texel,
            alcance: (z1 - z0).max(1e-3),
        });
        a = b;
    }
    out
}

/// Meio lado do mapa do que há por cima do chão, m.
const MEIO_TETO: f32 = 36.0;
/// Quanto acima da câmera ainda conta como teto, e quanto abaixo dela ainda se consulta, m.
const TETO_ACIMA: f32 = 60.0;
const TETO_ABAIXO: f32 = 60.0;

/// Vista de cima, em volta da câmera: diz onde a chuva não chega. Anda em degraus de 4 m.
pub(crate) fn teto(olho: Vec3, lado: u32) -> VistaSombra {
    let c = (olho / 4.0).round() * 4.0;
    let view = glam::camera::rh::view::look_at_mat4(Vec3::Y, Vec3::ZERO, Vec3::Z);
    let v = view.transform_point3(c);
    let m = MEIO_TETO;
    let proj = glam::camera::rh::proj::directx::orthographic(
        v.x - m,
        v.x + m,
        v.y - m,
        v.y + m,
        -(v.z + TETO_ACIMA),
        -(v.z - TETO_ABAIXO),
    );
    VistaSombra {
        view,
        proj,
        fim: m,
        ini: 0.0,
        texel: m * 2.0 / lado.max(1) as f32,
        alcance: TETO_ACIMA + TETO_ABAIXO,
    }
}

/// Vistas de sombra de uma luz de cena: uma no holofote, seis na de ponto (+X, −X, +Y, −Y, +Z,
/// −Z, a mesma ordem do shader).
pub(crate) fn faces_da_luz(l: &LuzCena, lado: u32) -> Vec<VistaSombra> {
    let perto = 0.05;
    let longe = l.alcance.max(0.1);
    let vista = |dir: Vec3, fov: f32| {
        let up = if dir.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
        VistaSombra {
            view: glam::camera::rh::view::look_at_mat4(l.posicao, l.posicao + dir, up),
            proj: Projection::Perspectiva {
                fov,
                near: perto,
                far: longe,
            }
            .matrix(1.0),
            fim: longe,
            ini: 0.0,
            texel: 2.0 * (fov * 0.5).tan() / lado.max(1) as f32,
            alcance: longe - perto,
        }
    };
    match l.forma {
        FormaLuz::Holofote => {
            let fov = (l.angulo_deg.clamp(2.0, 160.0) + 2.0).to_radians();
            vec![vista(l.direcao.normalize_or(Vec3::NEG_Y), fov)]
        }
        FormaLuz::Ponto => [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ]
        .into_iter()
        // um grau a mais por lado: o filtro não lê fora da face
        .map(|d| vista(d, 92f32.to_radians()))
        .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quality::QualityPreset;

    fn camera(p: Vec3, alvo: Vec3) -> CameraPose {
        CameraPose::look_at(
            p,
            alvo,
            Vec3::Y,
            Projection::Perspectiva {
                fov: 1.0,
                near: 0.1,
                far: 500.0,
            },
        )
    }

    #[test]
    fn cascatas_cobrem_o_tronco_e_nao_tremem() {
        let s = QualityPreset::Alta.settings();
        let cena = Aabb::new(
            Vec3::new(-100.0, 0.0, -100.0),
            Vec3::new(100.0, 20.0, 100.0),
        );
        let luz = Vec3::new(0.4, 0.8, 0.2);
        let cam = camera(Vec3::new(0.0, 2.0, 0.0), Vec3::new(5.0, 1.0, -9.0));
        let c = cascatas(&cam, 1.6, luz, &cena, &s);
        assert_eq!(c.len(), 4);
        assert!(
            c.windows(2)
                .all(|w| w[0].fim < w[1].fim && w[0].texel < w[1].texel)
        );
        for (dist, v) in [(1.0, 0), (s.shadow_distance * 0.98, 3)] {
            let p = cam.position + cam.forward() * dist;
            let q = c[v].view_proj().project_point3(p);
            assert!(q.x.abs() <= 1.0 && q.y.abs() <= 1.0 && (0.0..=1.0).contains(&q.z));
        }
        // andar com a câmera desloca o mapa por um número inteiro de texels
        let cam2 = camera(Vec3::new(0.013, 2.0, 0.021), Vec3::new(5.013, 1.0, -8.979));
        let c2 = cascatas(&cam2, 1.6, luz, &cena, &s);
        let p = Vec3::new(1.0, 1.0, -2.0);
        let a = c[0].view_proj().project_point3(p).x;
        let b = c2[0].view_proj().project_point3(p).x;
        let texels = (a - b) * 0.5 * s.shadow_map_size as f32;
        assert!((texels - texels.round()).abs() < 0.05, "{texels}");
    }

    #[test]
    fn faces_do_ponto_cobrem_todas_as_direcoes() {
        let l = LuzCena::default();
        let f = faces_da_luz(&l, 512);
        assert_eq!(f.len(), 6);
        for (k, d) in [
            Vec3::X,
            Vec3::NEG_X,
            Vec3::Y,
            Vec3::NEG_Y,
            Vec3::Z,
            Vec3::NEG_Z,
        ]
        .into_iter()
        .enumerate()
        {
            let q = f[k].view_proj().project_point3(d * 3.0);
            assert!(q.truncate().length() < 1e-4 && (0.0..1.0).contains(&q.z));
        }
    }
}
