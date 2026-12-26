//! Lugar livre na tela para o que a engine desenha por cima do jogo.

use egui::{Rect, Vec2};

/// Leva `r` para baixo (ou para cima) até sair de cima do que já está na tela. Sem lugar até `limite`
/// (altura percorrida), fica onde estava.
pub fn sem_cobrir(r: Rect, ocupado: &[Rect], para_baixo: bool, folga: f32, limite: f32) -> Rect {
    let mut x = r;
    // cada volta passa de um obstáculo
    for _ in 0..=ocupado.len() {
        let Some(o) = ocupado
            .iter()
            .filter(|o| o.expand(folga - 0.5).intersects(x))
            .max_by(|a, b| {
                let borda = |o: &Rect| if para_baixo { o.max.y } else { -o.min.y };
                borda(a).total_cmp(&borda(b))
            })
        else {
            return x;
        };
        let dy = if para_baixo {
            o.max.y + folga - x.min.y
        } else {
            o.min.y - folga - x.max.y
        };
        x = x.translate(Vec2::new(0.0, dy));
        if (x.min.y - r.min.y).abs() > limite {
            break;
        }
    }
    r
}
