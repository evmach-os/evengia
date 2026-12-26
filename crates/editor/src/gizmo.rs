//! Gizmos de mover, girar e escalar desenhados com o painter do egui sobre o viewport. O
//! arrasto só mexe numa transformação de prévia; ao soltar, o editor aplica uma operação de cena
//! `Transformar` pela API (com desfazer).

use crate::camera_editor::projetar;
use crate::ecs::ModoFerramenta;
use egui::{Color32, Painter, Pos2, Stroke, Vec2 as EVec2};
use glam::{Mat4, Quat, Vec2, Vec3};
use render::CameraPose;
use sim_core::Transform;

/// Tamanho do gizmo na tela, px.
pub const TAMANHO_PX: f32 = 90.0;
/// Tolerância do clique, px.
const TOLERANCIA_PX: f32 = 7.0;

/// Parte do gizmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eixo {
    /// Eixo X.
    X,
    /// Eixo Y.
    Y,
    /// Eixo Z.
    Z,
    /// Centro: mover no plano da tela ou escala uniforme.
    Centro,
}

impl Eixo {
    fn indice(self) -> usize {
        match self {
            Eixo::X => 0,
            Eixo::Y => 1,
            Eixo::Z => 2,
            Eixo::Centro => 3,
        }
    }

    fn cor(self) -> Color32 {
        match self {
            Eixo::X => Color32::from_rgb(232, 72, 72),
            Eixo::Y => Color32::from_rgb(96, 206, 96),
            Eixo::Z => Color32::from_rgb(80, 132, 245),
            Eixo::Centro => Color32::from_rgb(220, 220, 220),
        }
    }

    const EIXOS: [Eixo; 3] = [Eixo::X, Eixo::Y, Eixo::Z];
}

const DESTAQUE: Color32 = Color32::from_rgb(255, 214, 64);

/// Arrasto em andamento.
#[derive(Clone, Debug)]
pub struct Arrasto {
    /// Entidade.
    pub id: String,
    /// Ferramenta do arrasto.
    pub modo: ModoFerramenta,
    /// Parte agarrada.
    pub eixo: Eixo,
    /// Transformação no início.
    pub inicial: Transform,
    /// Transformação de prévia.
    pub atual: Transform,
    /// Mouse no início (relativo ao viewport), px.
    pub mouse_inicio: Vec2,
}

/// Geometria do gizmo num quadro.
#[derive(Clone, Copy, Debug)]
pub struct Geometria {
    /// Matriz vista×projeção.
    pub vp: Mat4,
    /// Tamanho do viewport, px.
    pub tamanho: Vec2,
    /// Pose da câmera.
    pub pose: CameraPose,
}

impl Geometria {
    fn tela(&self, p: Vec3) -> Option<Vec2> {
        projetar(&self.vp, p, self.tamanho)
    }

    /// Metros por pixel na profundidade do ponto.
    pub fn metros_por_px(&self, p: Vec3) -> f32 {
        let a = self.tela(p);
        let b = self.tela(p + self.pose.right());
        match (a, b) {
            (Some(a), Some(b)) => 1.0 / (a.distance(b)).max(1e-4),
            _ => 0.01,
        }
    }

    /// Comprimento dos eixos no mundo, m.
    pub fn comprimento(&self, p: Vec3) -> f32 {
        self.metros_por_px(p) * TAMANHO_PX
    }
}

/// Direções dos eixos (globais ou locais à rotação).
pub fn eixos(t: &Transform, local: bool) -> [Vec3; 3] {
    if local {
        [
            t.rotation * Vec3::X,
            t.rotation * Vec3::Y,
            t.rotation * Vec3::Z,
        ]
    } else {
        [Vec3::X, Vec3::Y, Vec3::Z]
    }
}

fn pos(v: Vec2, origem: Pos2) -> Pos2 {
    origem + EVec2::new(v.x, v.y)
}

fn dist_segmento(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

/// Pontos do anel de rotação em torno de `eixo`.
fn anel(g: &Geometria, centro: Vec3, eixo: Vec3, raio: f32) -> Vec<Option<Vec2>> {
    let u = eixo.any_orthonormal_vector();
    let v = eixo.cross(u);
    (0..=48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            g.tela(centro + (u * a.cos() + v * a.sin()) * raio)
        })
        .collect()
}

/// Parte do gizmo sob o mouse (`mouse` relativo ao viewport).
pub fn testar(
    g: &Geometria,
    t: &Transform,
    modo: ModoFerramenta,
    local: bool,
    mouse: Vec2,
) -> Option<Eixo> {
    let o = t.translation;
    let c = g.tela(o)?;
    let l = g.comprimento(o);
    let dirs = eixos(t, local || modo == ModoFerramenta::Escalar);
    match modo {
        ModoFerramenta::Mover | ModoFerramenta::Escalar => {
            if mouse.distance(c) < TOLERANCIA_PX + 2.0 {
                return Some(Eixo::Centro);
            }
            let mut melhor: Option<(f32, Eixo)> = None;
            for (i, e) in Eixo::EIXOS.iter().enumerate() {
                if let Some(p) = g.tela(o + dirs[i] * l) {
                    let d = dist_segmento(mouse, c, p);
                    if d < TOLERANCIA_PX && melhor.is_none_or(|(m, _)| d < m) {
                        melhor = Some((d, *e));
                    }
                }
            }
            melhor.map(|(_, e)| e)
        }
        ModoFerramenta::Girar => {
            let mut melhor: Option<(f32, Eixo)> = None;
            for (i, e) in Eixo::EIXOS.iter().enumerate() {
                let pts = anel(g, o, dirs[i], l);
                for w in pts.windows(2) {
                    if let (Some(a), Some(b)) = (w[0], w[1]) {
                        let d = dist_segmento(mouse, a, b);
                        if d < TOLERANCIA_PX && melhor.is_none_or(|(m, _)| d < m) {
                            melhor = Some((d, *e));
                        }
                    }
                }
            }
            melhor.map(|(_, e)| e)
        }
        _ => None,
    }
}

/// Transformação de prévia para o mouse atual.
pub fn arrastar(
    g: &Geometria,
    a: &Arrasto,
    local: bool,
    passo_mover: f32,
    passo_girar_deg: f32,
    mouse: Vec2,
) -> Transform {
    let t0 = a.inicial;
    let o = t0.translation;
    let mut t = t0;
    let delta = mouse - a.mouse_inicio;
    let l = g.comprimento(o);
    let encaixar = |x: f32, passo: f32| {
        if passo > 0.0 {
            (x / passo).round() * passo
        } else {
            x
        }
    };
    match a.modo {
        ModoFerramenta::Mover => {
            if a.eixo == Eixo::Centro {
                let m = g.metros_por_px(o);
                let d = g.pose.right() * (delta.x * m) - g.pose.up() * (delta.y * m);
                t.translation = o + Vec3::new(
                    encaixar(d.x, passo_mover),
                    encaixar(d.y, passo_mover),
                    encaixar(d.z, passo_mover),
                );
            } else {
                let dir = eixos(&t0, local)[a.eixo.indice()];
                if let (Some(c), Some(p)) = (g.tela(o), g.tela(o + dir * l)) {
                    let s = p - c;
                    let lpx = s.length().max(1e-3);
                    let metros = delta.dot(s / lpx) / lpx * l;
                    t.translation = o + dir * encaixar(metros, passo_mover);
                }
            }
        }
        ModoFerramenta::Escalar => {
            if a.eixo == Eixo::Centro {
                let f = (1.0 + (delta.x - delta.y) / 120.0).max(0.01);
                t.scale = t0.scale * f;
            } else {
                let i = a.eixo.indice();
                let dir = eixos(&t0, true)[i];
                if let (Some(c), Some(p)) = (g.tela(o), g.tela(o + dir * l)) {
                    let s = p - c;
                    let lpx = s.length().max(1e-3);
                    let f = (1.0 + delta.dot(s / lpx) / lpx).max(0.01);
                    let mut sc = t0.scale;
                    sc[i] = (sc[i] * f).max(1e-3);
                    t.scale = sc;
                }
            }
        }
        ModoFerramenta::Girar => {
            let i = a.eixo.indice().min(2);
            let dir = eixos(&t0, local)[i];
            if let Some(c) = g.tela(o) {
                let v0 = a.mouse_inicio - c;
                let v1 = mouse - c;
                if v0.length() > 2.0 && v1.length() > 2.0 {
                    let mut ang = v0.angle_to(v1);
                    // Na tela o y cresce para baixo: o giro visto é o contrário.
                    ang = -ang;
                    if dir.dot(g.pose.forward()) > 0.0 {
                        ang = -ang;
                    }
                    let graus = encaixar(ang.to_degrees(), passo_girar_deg);
                    t.rotation =
                        (Quat::from_axis_angle(dir, graus.to_radians()) * t0.rotation).normalize();
                }
            }
        }
        _ => {}
    }
    t
}

/// Desenha o gizmo (com a parte destacada).
pub fn desenhar(
    painter: &Painter,
    origem: Pos2,
    g: &Geometria,
    t: &Transform,
    modo: ModoFerramenta,
    local: bool,
    destaque: Option<Eixo>,
) {
    let o = t.translation;
    let Some(c) = g.tela(o) else {
        return;
    };
    let l = g.comprimento(o);
    let dirs = eixos(t, local || modo == ModoFerramenta::Escalar);
    let cor = |e: Eixo| {
        if destaque == Some(e) {
            DESTAQUE
        } else {
            e.cor()
        }
    };
    match modo {
        ModoFerramenta::Mover | ModoFerramenta::Escalar => {
            for (i, e) in Eixo::EIXOS.iter().enumerate() {
                let Some(p) = g.tela(o + dirs[i] * l) else {
                    continue;
                };
                let k = cor(*e);
                painter.line_segment([pos(c, origem), pos(p, origem)], Stroke::new(3.0, k));
                if modo == ModoFerramenta::Mover {
                    let d = (p - c).normalize_or_zero();
                    let n = Vec2::new(-d.y, d.x);
                    let ponta = [
                        pos(p + d * 12.0, origem),
                        pos(p + n * 6.0, origem),
                        pos(p - n * 6.0, origem),
                    ];
                    painter.add(egui::Shape::convex_polygon(ponta.to_vec(), k, Stroke::NONE));
                } else {
                    painter.rect_filled(
                        egui::Rect::from_center_size(pos(p, origem), EVec2::splat(10.0)),
                        1.0,
                        k,
                    );
                }
                let rotulo = ["X", "Y", "Z"][i];
                painter.text(
                    pos(p + (p - c).normalize_or_zero() * 20.0, origem),
                    egui::Align2::CENTER_CENTER,
                    rotulo,
                    egui::FontId::proportional(12.0),
                    k,
                );
            }
            let k = cor(Eixo::Centro);
            if modo == ModoFerramenta::Mover {
                painter.circle_stroke(pos(c, origem), 6.0, Stroke::new(2.0, k));
            } else {
                painter.rect_filled(
                    egui::Rect::from_center_size(pos(c, origem), EVec2::splat(11.0)),
                    1.0,
                    k,
                );
            }
        }
        ModoFerramenta::Girar => {
            for (i, e) in Eixo::EIXOS.iter().enumerate() {
                let pts = anel(g, o, dirs[i], l);
                let k = cor(*e);
                let largura = if destaque == Some(*e) { 3.5 } else { 2.0 };
                for w in pts.windows(2) {
                    if let (Some(a), Some(b)) = (w[0], w[1]) {
                        painter.line_segment(
                            [pos(a, origem), pos(b, origem)],
                            Stroke::new(largura, k),
                        );
                    }
                }
            }
            painter.circle_filled(pos(c, origem), 3.0, Color32::WHITE);
        }
        _ => {}
    }
}

/// Texto da mudança em andamento (mostrado junto ao gizmo).
pub fn descricao(a: &Arrasto) -> String {
    let i = a.inicial;
    let f = a.atual;
    match a.modo {
        ModoFerramenta::Mover => {
            let d = f.translation - i.translation;
            format!("Δ ({:.2}, {:.2}, {:.2}) m", d.x, d.y, d.z)
        }
        ModoFerramenta::Girar => {
            let q = f.rotation * i.rotation.inverse();
            let (eixo, ang) = q.to_axis_angle();
            format!(
                "{:.1}° em ({:.2}, {:.2}, {:.2})",
                ang.to_degrees(),
                eixo.x,
                eixo.y,
                eixo.z
            )
        }
        ModoFerramenta::Escalar => format!(
            "escala ({:.2}, {:.2}, {:.2})",
            f.scale.x, f.scale.y, f.scale.z
        ),
        _ => String::new(),
    }
}
