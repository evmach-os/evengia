//! Tela de carregamento (na abertura do programa e nas trocas de fase) e tela de erro da abertura.
//!
//! O projeto a personaliza nos `textos` do tema (`ui/`): `carregamento_imagem` (arquivo dentro de `ui/`) e
//! `carregamento_dicas` (separadas por `|`). O nome mostrado é o da cena.

use crate::sobreposicao::escala_pontos;
use egui::epaint::{Mesh, Shape, Vertex, WHITE_UV};
use egui::{Align2, Color32, ColorImage, FontId, Painter, Pos2, Rect, TextureHandle, Vec2};
use std::path::Path;
use std::sync::Arc;

const FUNDO: Color32 = Color32::from_rgb(9, 12, 18);
const FUNDO_ALTO: Color32 = Color32::from_rgb(28, 38, 54);
const TEXTO: Color32 = Color32::from_rgb(246, 235, 218);
const APAGADO: Color32 = Color32::from_rgb(170, 172, 180);
const DESTAQUE: Color32 = Color32::from_rgb(242, 193, 78);
/// Tempo de cada dica, s.
const DICA: f32 = 6.0;
/// Maior lado da imagem de fundo, px.
const IMAGEM_MAX: u32 = 2560;

/// O que o projeto pôs na tela, lido do disco.
#[derive(Clone, Default)]
pub struct ArteLida {
    imagem: Option<Arc<ColorImage>>,
    dicas: Vec<String>,
}

impl std::fmt::Debug for ArteLida {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArteLida")
            .field("imagem", &self.imagem.as_ref().map(|i| i.resolution()))
            .field("dicas", &self.dicas.len())
            .finish()
    }
}

/// As dicas do texto do tema.
fn separar_dicas(t: &str) -> Vec<String> {
    t.split('|')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .collect()
}

impl ArteLida {
    /// Lê do tema do projeto. Sem nada nele, ou com arquivo ruim, vale o padrão.
    pub fn do_projeto(raiz: &Path) -> Self {
        let pasta = raiz.join("ui");
        let mut ui = ui::UiRuntime::new();
        if !pasta.is_dir() || ui.carregar_pasta(&pasta).is_err() {
            return Self::default();
        }
        let texto = |n: &str| ui.tema().texto(n).unwrap_or_default().trim().to_string();
        let arquivo = texto("carregamento_imagem");
        let imagem = (!arquivo.is_empty())
            .then(|| {
                image::open(pasta.join(&arquivo))
                    .map_err(|e| tracing::warn!("imagem de carregamento {arquivo}: {e}"))
                    .ok()
            })
            .flatten()
            .map(|i| {
                let i = if i.width().max(i.height()) > IMAGEM_MAX {
                    i.thumbnail(IMAGEM_MAX, IMAGEM_MAX)
                } else {
                    i
                }
                .to_rgba8();
                let tamanho = [i.width() as usize, i.height() as usize];
                Arc::new(ColorImage::from_rgba_unmultiplied(tamanho, i.as_raw()))
            });
        Self {
            imagem,
            dicas: separar_dicas(&texto("carregamento_dicas")),
        }
    }
}

/// A mesma coisa, pronta para desenhar.
#[derive(Clone, Default)]
pub struct Arte {
    textura: Option<TextureHandle>,
    dicas: Vec<String>,
    /// Por qual dica começa.
    primeira: usize,
}

impl std::fmt::Debug for Arte {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arte")
            .field("imagem", &self.textura.is_some())
            .field("dicas", &self.dicas.len())
            .finish()
    }
}

impl Arte {
    /// Sobe a imagem para a placa.
    pub fn nova(ctx: &egui::Context, lida: &ArteLida) -> Self {
        let relogio = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as usize);
        Self {
            textura: lida
                .imagem
                .as_ref()
                .map(|i| ctx.load_texture("carregamento", i.clone(), egui::TextureOptions::LINEAR)),
            dicas: lida.dicas.clone(),
            primeira: relogio,
        }
    }

    fn dica(&self, segundos: f32) -> Option<&str> {
        let n = self.dicas.len();
        let i = self.primeira + (segundos / DICA) as usize;
        (n > 0).then(|| self.dicas[i % n].as_str())
    }
}

/// Nome, para o jogador, do que falta na imagem.
pub fn etapa(o: render::OQueFalta) -> &'static str {
    use render::OQueFalta as F;
    match o {
        F::Terreno => "Montando o terreno",
        F::Construcoes => "Erguendo as construções",
        F::Corpos => "Chamando os personagens",
        F::Modelos => "Montando os objetos",
        F::Texturas => "Lendo as imagens",
        F::Agua => "Enchendo os rios",
        F::Plantas => "Plantando as árvores",
        F::Soltos => "Espalhando pedras e terra",
        F::Grama => "Semeando a grama",
        F::Imagem | F::Nada => "Acertando a luz",
    }
}

/// O que a tela mostra neste quadro.
#[derive(Clone, Copy, Debug)]
pub struct Andamento<'a> {
    /// Fase ou jogo.
    pub nome: &'a str,
    /// 0..1.
    pub fracao: f32,
    /// O que está fazendo.
    pub etapa: &'a str,
    /// Há quanto tempo.
    pub segundos: f32,
    /// 1 = tapa tudo.
    pub opacidade: f32,
    /// Com nome, barra e dica; sem, só o fundo.
    pub texto: bool,
}

/// Retângulo com uma cor em cima e outra embaixo.
fn degrade(p: &Painter, r: Rect, cima: Color32, baixo: Color32) {
    let mut m = Mesh::default();
    for (pos, color) in [
        (r.left_top(), cima),
        (r.right_top(), cima),
        (r.right_bottom(), baixo),
        (r.left_bottom(), baixo),
    ] {
        m.vertices.push(Vertex {
            pos,
            uv: WHITE_UV,
            color,
        });
    }
    m.indices = vec![0, 1, 2, 0, 2, 3];
    p.add(Shape::mesh(m));
}

/// Parte da imagem que enche a tela sem esticar.
fn corte(imagem: Vec2, tela: Vec2) -> Rect {
    let k = (tela.x / imagem.x).max(tela.y / imagem.y);
    let meio = tela / (imagem * k) * 0.5;
    Rect::from_min_max(
        Pos2::new(0.5 - meio.x, 0.5 - meio.y),
        Pos2::new(0.5 + meio.x, 0.5 + meio.y),
    )
}

/// Tela de carregamento.
pub fn desenhar(p: &Painter, arte: &Arte, a: &Andamento<'_>) {
    let tela = p.ctx().content_rect();
    let s = escala_pontos(p.ctx());
    let cor = |c: Color32| c.gamma_multiply(a.opacidade.clamp(0.0, 1.0));
    if !a.texto {
        p.rect_filled(tela, 0.0, cor(FUNDO));
        return;
    }
    match &arte.textura {
        Some(t) => {
            p.rect_filled(tela, 0.0, cor(FUNDO));
            let uv = corte(t.resolution_vec2(), tela.size());
            p.image(t.id(), tela, uv, cor(Color32::WHITE));
            let metade = Rect::from_min_max(Pos2::new(tela.min.x, tela.center().y), tela.max);
            degrade(p, metade, Color32::TRANSPARENT, cor(FUNDO));
        }
        None => degrade(p, tela, cor(FUNDO_ALTO), cor(FUNDO)),
    }
    let margem = 96.0 * s;
    let (esq, dir) = (tela.min.x + margem, tela.max.x - margem);
    let barra = Rect::from_min_max(
        Pos2::new(esq, tela.max.y - margem - 6.0 * s),
        Pos2::new(dir, tela.max.y - margem),
    );
    p.rect_filled(barra, 3.0 * s, cor(Color32::from_white_alpha(38)));
    let mut cheia = barra;
    cheia.set_width(barra.width() * a.fracao.clamp(0.0, 1.0));
    p.rect_filled(cheia, 3.0 * s, cor(DESTAQUE));
    p.text(
        barra.min - Vec2::new(0.0, 22.0 * s),
        Align2::LEFT_BOTTOM,
        a.nome,
        FontId::proportional(64.0 * s),
        cor(TEXTO),
    );
    // etapas longas não têm fração interna: o tempo mostra que segue andando
    let etapa = if a.segundos > 3.0 {
        format!("{} · {:.0} s", a.etapa, a.segundos)
    } else {
        a.etapa.to_string()
    };
    p.text(
        Pos2::new(dir, barra.max.y + 18.0 * s),
        Align2::RIGHT_TOP,
        etapa,
        FontId::proportional((24.0 * s).max(11.0)),
        cor(APAGADO),
    );
    if let Some(d) = arte.dica(a.segundos) {
        let g = p.layout(
            d.to_string(),
            FontId::proportional((28.0 * s).max(12.0)),
            cor(TEXTO),
            barra.width() * 0.66,
        );
        p.galley(Pos2::new(esq, barra.max.y + 18.0 * s), g, cor(TEXTO));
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

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn dicas_do_tema() {
        assert_eq!(separar_dicas(" Corra.| |Pule. "), ["Corra.", "Pule."]);
        assert!(separar_dicas("").is_empty());
        let a = Arte {
            dicas: separar_dicas("a|b"),
            ..Arte::default()
        };
        assert_eq!(a.dica(0.0), Some("a"));
        assert_eq!(a.dica(DICA + 0.1), Some("b"));
        assert_eq!(a.dica(DICA * 2.0 + 0.1), Some("a"));
        assert_eq!(Arte::default().dica(1.0), None);
    }

    #[test]
    fn imagem_enche_a_tela_sem_esticar() {
        let r = corte(Vec2::new(1000.0, 1000.0), Vec2::new(1920.0, 1080.0));
        assert_eq!((r.min.x, r.max.x), (0.0, 1.0));
        assert!((r.height() - 0.5625).abs() < 1e-4 && (r.center().y - 0.5).abs() < 1e-4);
    }
}
