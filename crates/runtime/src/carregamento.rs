//! Telas do runtime antes de o jogo existir: carregamento com andamento e erro legível.

use crate::sobreposicao::escala_pontos;
use egui::{Align2, Color32, FontId, Pos2, Rect, Vec2};

const FUNDO: Color32 = Color32::from_rgb(9, 12, 18);
const TEXTO: Color32 = Color32::from_rgb(246, 235, 218);
const APAGADO: Color32 = Color32::from_rgb(150, 150, 155);
const DESTAQUE: Color32 = Color32::from_rgb(242, 193, 78);

/// Tela de carregamento.
pub fn desenhar(ui: &egui::Ui, nome: &str, fracao: f32, etapa: &str, segundos: f64) {
    let tela = ui.ctx().content_rect();
    let s = escala_pontos(ui.ctx());
    let p = ui.painter();
    p.rect_filled(tela, 0.0, FUNDO);
    let c = tela.center();
    p.text(
        c - Vec2::new(0.0, 90.0 * s),
        Align2::CENTER_CENTER,
        nome,
        FontId::proportional(64.0 * s),
        TEXTO,
    );
    let barra = Rect::from_center_size(c + Vec2::new(0.0, 30.0 * s), Vec2::new(720.0, 12.0) * s);
    p.rect_filled(barra, 6.0 * s, Color32::from_rgb(38, 44, 56));
    let cheia = Rect::from_min_size(
        barra.min,
        Vec2::new(barra.width() * fracao.clamp(0.0, 1.0), barra.height()),
    );
    p.rect_filled(cheia, 6.0 * s, DESTAQUE);
    p.text(
        Pos2::new(c.x, barra.max.y + 24.0 * s),
        Align2::CENTER_TOP,
        etapa,
        FontId::proportional(28.0 * s),
        APAGADO,
    );
    // etapas longas não têm fração interna: o tempo mostra que segue andando
    if segundos > 3.0 {
        p.text(
            Pos2::new(c.x, barra.max.y + 66.0 * s),
            Align2::CENTER_TOP,
            format!("{segundos:.0} s"),
            FontId::proportional(22.0 * s),
            APAGADO,
        );
    }
}

/// Tela de erro.
pub fn desenhar_erro(ui: &egui::Ui, nome: &str, erro: &str) {
    let tela = ui.ctx().content_rect();
    let s = escala_pontos(ui.ctx());
    let p = ui.painter();
    p.rect_filled(tela, 0.0, FUNDO);
    let c = tela.center();
    let topo = tela.min.y + tela.height() * 0.25;
    p.text(
        Pos2::new(c.x, topo),
        Align2::CENTER_CENTER,
        format!("Não foi possível abrir {nome}"),
        FontId::proportional(48.0 * s),
        TEXTO,
    );
    let g = p.layout(
        erro.to_string(),
        FontId::proportional((28.0 * s).max(12.0)),
        Color32::from_rgb(255, 190, 180),
        tela.width() * 0.8,
    );
    p.galley(Pos2::new(c.x - g.size().x * 0.5, topo + 70.0 * s), g, TEXTO);
    p.text(
        Pos2::new(c.x, tela.max.y - 60.0 * s),
        Align2::CENTER_CENTER,
        "Esc fecha",
        FontId::proportional((24.0 * s).max(12.0)),
        APAGADO,
    );
}
