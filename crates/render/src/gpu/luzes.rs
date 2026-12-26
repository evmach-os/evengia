//! Luzes de cena por agrupamento: escolhe até 64 visíveis e marca, em cada célula do tronco de
//! visão, quais a alcançam. O shader só percorre as da célula do ponto.

use super::sombras::{VistaSombra, faces_da_luz};
use super::visao::Tronco;
use crate::hibridos::{FormaLuz, LuzCena};
use crate::pose::CameraPose;
use crate::scene::Molhado;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

/// Máximo de luzes visíveis.
pub(crate) const LUZES_MAX: usize = 64;
/// Máximo de luzes com sombra.
pub(crate) const LUZES_SOMBRA_MAX: usize = 4;
/// Camadas do mapa de sombras das luzes (seis por luz de ponto).
pub(crate) const FACES_MAX: usize = LUZES_SOMBRA_MAX * 6;
/// Células em largura, altura e profundidade (os mesmos números de `common.wgsl`).
pub(crate) const GRADE: [usize; 3] = [16, 9, 24];
/// Profundidade coberta pela grade, m.
const PERTO: f32 = 0.2;
const LONGE: f32 = 400.0;
/// Candela → unidade de radiância da cena (o sol do meio-dia vale 3,2).
const CANDELA: f32 = 0.05;

/// Luz na GPU (`Luz` em `common.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct LuzGpu {
    pub pos_alcance: [f32; 4],
    /// Cor × intensidade; `w` = 1 no holofote.
    pub cor_forma: [f32; 4],
    /// Direção do cone e cosseno da borda.
    pub dir_cos: [f32; 4],
    /// Cosseno do miolo, primeira face de sombra (−1 = sem), texel por metro de distância.
    pub sombra: [f32; 4],
}

/// Uniform das luzes (`Luzes` em `common.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct LuzesUniform {
    pub luzes: [LuzGpu; LUZES_MAX],
    pub faces: [[[f32; 4]; 4]; FACES_MAX],
    pub molhado: MolhadoUniform,
}

/// Chão molhado em volta da câmera e o mapa do que há por cima dele.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct MolhadoUniform {
    pub teto: [[f32; 4]; 4],
    /// Canto (x, z), lado da célula, 1 = janela em uso.
    pub janela: [f32; 4],
    /// Parte inteira: quanto chove, em 64 avos; fração: quanto está molhado.
    pub valores: [f32; Molhado::N * Molhado::N],
}

/// Luzes do quadro.
pub(crate) struct LuzesQuadro {
    pub uniform: Box<LuzesUniform>,
    pub quantas: usize,
    pub celulas: Vec<[u32; 2]>,
    /// Vistas dos mapas de sombra, na ordem das camadas.
    pub faces: Vec<VistaSombra>,
}

impl Default for LuzesQuadro {
    fn default() -> Self {
        Self {
            uniform: Box::new(LuzesUniform::zeroed()),
            quantas: 0,
            celulas: vec![[0; 2]; GRADE[0] * GRADE[1] * GRADE[2]],
            faces: Vec::new(),
        }
    }
}

/// Faixa de profundidade da grade (perto, longe), m.
pub(crate) fn faixa() -> (f32, f32) {
    (PERTO, LONGE)
}

fn fatia(d: f32) -> usize {
    let t = (d.max(PERTO) / PERTO).ln() / (LONGE / PERTO).ln();
    ((t * GRADE[2] as f32) as usize).min(GRADE[2] - 1)
}

impl LuzesQuadro {
    /// Refaz para o quadro: descarte, escolha, sombras e células.
    pub(crate) fn montar(
        &mut self,
        luzes: &[LuzCena],
        camera: &CameraPose,
        proj: &Mat4,
        com_sombra: usize,
        lado_sombra: u32,
    ) {
        let view = camera.view_matrix();
        let tronco = Tronco::de(*proj * view);
        let mut vis: Vec<(f32, usize)> = luzes
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.alcance > 0.0
                    && l.intensidade > 0.0
                    && l.posicao.is_finite()
                    && tronco.ve_esfera(l.posicao, l.alcance)
            })
            .map(|(i, l)| {
                let d = (l.posicao.distance(camera.position) - l.alcance).max(0.5);
                (l.cor.max_element() * l.intensidade / (d * d), i)
            })
            .collect();
        vis.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        vis.truncate(LUZES_MAX);
        self.quantas = vis.len();
        self.faces.clear();
        self.celulas.fill([0; 2]);
        let mut sombras = 0;
        for (k, &(_, i)) in vis.iter().enumerate() {
            let l = &luzes[i];
            let meia = (l.angulo_deg.clamp(1.0, 175.0) * 0.5).to_radians();
            let miolo = l
                .interno_deg
                .map_or(meia * 0.8, |a| a.to_radians().clamp(0.0, meia));
            let mut g = LuzGpu {
                pos_alcance: l.posicao.extend(l.alcance).to_array(),
                cor_forma: (l.cor * l.intensidade * CANDELA)
                    .extend(if l.forma == FormaLuz::Holofote {
                        1.0
                    } else {
                        0.0
                    })
                    .to_array(),
                dir_cos: l
                    .direcao
                    .normalize_or(Vec3::NEG_Y)
                    .extend(meia.cos())
                    .to_array(),
                sombra: [miolo.cos(), -1.0, 0.0, 0.0],
            };
            if l.sombras && sombras < com_sombra.min(LUZES_SOMBRA_MAX) {
                sombras += 1;
                let faces = faces_da_luz(l, lado_sombra);
                g.sombra[1] = self.faces.len() as f32;
                g.sombra[2] = faces.first().map_or(0.0, |f| f.texel);
                for f in faces {
                    self.uniform.faces[self.faces.len()] = f.view_proj().to_cols_array_2d();
                    self.faces.push(f);
                }
            }
            self.uniform.luzes[k] = g;
            self.marcar(k, view.transform_point3(l.posicao), l.alcance, proj);
        }
    }

    /// Marca as células que a esfera (no espaço da câmera) pode tocar.
    fn marcar(&mut self, k: usize, c: Vec3, r: f32, proj: &Mat4) {
        let (d0, d1) = (-c.z - r, -c.z + r);
        if d1 <= 0.0 {
            return;
        }
        let (z0, z1) = (fatia(d0), fatia(d1));
        let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let mut inteira = false;
        for i in 0..8 {
            let s = |b: usize| if i & b == 0 { -r } else { r };
            let q: Vec4 = *proj * Vec4::new(c.x + s(1), c.y + s(2), (c.z + s(4)).min(-1e-3), 1.0);
            if q.w <= 1e-4 {
                inteira = true;
                break;
            }
            let n = q.truncate() / q.w;
            lo = lo.min(n);
            hi = hi.max(n);
        }
        if inteira || d0 <= 0.0 {
            lo = Vec3::NEG_ONE;
            hi = Vec3::ONE;
        }
        let cel =
            |v: f32, n: usize| ((v * 0.5 + 0.5) * n as f32).clamp(0.0, n as f32 - 1.0) as usize;
        let (x0, x1) = (cel(lo.x, GRADE[0]), cel(hi.x, GRADE[0]));
        let (y0, y1) = (cel(lo.y, GRADE[1]), cel(hi.y, GRADE[1]));
        for z in z0..=z1 {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    self.celulas[(z * GRADE[1] + y) * GRADE[0] + x][k / 32] |= 1 << (k % 32);
                }
            }
        }
    }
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
                far: 500.0,
            },
        )
    }

    #[test]
    fn limita_e_descarta() {
        let c = camera();
        let p = c.projection_matrix(1.6);
        let mut v: Vec<LuzCena> = (0..100)
            .map(|i| LuzCena {
                posicao: Vec3::new(0.0, 0.0, -5.0 - i as f32),
                ..Default::default()
            })
            .collect();
        v.push(LuzCena {
            posicao: Vec3::Z * 50.0,
            ..Default::default()
        });
        let mut q = LuzesQuadro::default();
        q.montar(&v, &c, &p, 4, 512);
        assert_eq!(q.quantas, LUZES_MAX);
        assert_eq!(q.faces.len(), 24);
        q.montar(&v[100..], &c, &p, 4, 512);
        assert_eq!(q.quantas, 0);
        assert!(q.celulas.iter().all(|c| *c == [0; 2]));
    }

    /// Todo ponto iluminado cai numa célula que marca a luz.
    #[test]
    fn celulas_cobrem_a_esfera() {
        let c = camera();
        let p = c.projection_matrix(1.6);
        let l = LuzCena {
            posicao: Vec3::new(2.0, -1.0, -12.0),
            alcance: 4.0,
            ..Default::default()
        };
        let mut q = LuzesQuadro::default();
        q.montar(&[l], &c, &p, 0, 512);
        for i in 0..200 {
            let a = i as f32 * 0.7;
            let pt =
                l.posicao + Vec3::new(a.sin(), (a * 1.7).cos(), (a * 0.3).sin()).normalize() * 3.99;
            let n = p.project_point3(pt);
            if n.x.abs() >= 1.0 || n.y.abs() >= 1.0 {
                continue;
            }
            let x = ((n.x * 0.5 + 0.5) * 16.0) as usize;
            let y = ((n.y * 0.5 + 0.5) * 9.0) as usize;
            let cel = (fatia(-pt.z) * GRADE[1] + y) * GRADE[0] + x;
            assert_eq!(q.celulas[cel][0] & 1, 1);
        }
    }
}
