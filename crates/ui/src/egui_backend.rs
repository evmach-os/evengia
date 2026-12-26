//! Backend egui: pinta exatamente o layout calculado pelo [`UiRuntime`] (não usa o layout do
//! egui), traduz a entrada do egui para [`UiInput`] e renderiza telas fora da tela numa imagem
//! RGBA com um rasterizador de triângulos na CPU (para PNGs, testes e screenshots do MCP).

use crate::data::UiData;
use crate::draw::{AlinhamentoVertical, UiDrawCmd, UiDrawList};
use crate::format::{Ajuste, AlinhamentoTexto};
use crate::input::{Dispositivo, Ponteiro, UiInput};
use crate::runtime::{UiError, UiRuntime};
use crate::text::familia;
use crate::theme::Cor;
use egui::epaint::{ClippedPrimitive, ImageData, Primitive, TextureId};
use egui::{
    Color32, ColorImage, CornerRadius, FontId, Id, Key, LayerId, Order, Pos2, Rect, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Vec2,
};
use std::collections::BTreeMap;
use std::path::Path;

fn c32(c: Cor) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0[0], c.0[1], c.0[2], c.0[3])
}

#[derive(Clone, Default)]
struct CacheTexturas(BTreeMap<String, Option<(TextureHandle, [usize; 2])>>);

fn id_cache() -> Id {
    Id::unique("evengia_ui_texturas")
}

/// Lê uma imagem PNG do disco.
pub fn carregar_imagem(caminho: &Path) -> Option<ColorImage> {
    let img = image::open(caminho).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        img.as_raw(),
    ))
}

fn textura(
    ctx: &egui::Context,
    pasta: Option<&Path>,
    caminho: &str,
) -> Option<(TextureHandle, [usize; 2])> {
    let chave = format!(
        "{}|{caminho}",
        pasta.map(|p| p.display().to_string()).unwrap_or_default()
    );
    let achada = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<CacheTexturas>(id_cache())
            .0
            .get(&chave)
            .cloned()
    });
    if let Some(v) = achada {
        return v;
    }
    let nova = pasta
        .and_then(|p| carregar_imagem(&p.join(caminho)))
        .map(|img| {
            let tam = img.resolution();
            (
                ctx.load_texture(format!("ui:{caminho}"), img, TextureOptions::LINEAR),
                tam,
            )
        });
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<CacheTexturas>(id_cache())
            .0
            .insert(chave, nova.clone())
    });
    nova
}

/// Esquece as texturas de imagens carregadas (recarregue depois de trocar arquivos de imagem).
pub fn esquecer_texturas(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<CacheTexturas>(id_cache()));
}

/// Pinta uma lista de desenho com o pintor do egui. `origem` é o canto da área da UI (pontos) e
/// `ppp` a razão pixels/ponto; `pasta` resolve os caminhos das imagens.
pub fn pintar(
    lista: &UiDrawList,
    painter: &egui::Painter,
    origem: Pos2,
    ppp: f32,
    pasta: Option<&Path>,
) {
    let ppp = ppp.max(1e-3);
    let conv = |r: &crate::layout::Retangulo| {
        Rect::from_min_size(
            origem + Vec2::new(r.x / ppp, r.y / ppp),
            Vec2::new(r.w / ppp, r.h / ppp),
        )
    };
    let raio = |v: f32| CornerRadius::same((v / ppp).round().clamp(0.0, 255.0) as u8);
    for cmd in &lista.comandos {
        match cmd {
            UiDrawCmd::Retangulo {
                rect,
                cor,
                raio: rr,
                borda,
                cor_borda,
            } => {
                let r = conv(rect);
                let cr = raio(rr.min(rect.w * 0.5).min(rect.h * 0.5));
                if !cor.invisivel() {
                    painter.rect_filled(r, cr, c32(*cor));
                }
                if *borda > 0.0 && !cor_borda.invisivel() {
                    painter.rect_stroke(
                        r,
                        cr,
                        Stroke::new(borda / ppp, c32(*cor_borda)),
                        StrokeKind::Inside,
                    );
                }
            }
            UiDrawCmd::Texto {
                rect,
                texto,
                tamanho,
                cor,
                fonte,
                alinhamento,
                vertical,
                quebrar,
                contorno,
            } => {
                let r = conv(rect);
                let font = FontId::new((tamanho / ppp).max(1.0), familia(*fonte));
                let wrap = if *quebrar {
                    r.width().max(1.0)
                } else {
                    f32::INFINITY
                };
                let galley = painter.layout(texto.clone(), font, c32(*cor), wrap);
                let gs = galley.size();
                let x = match alinhamento {
                    AlinhamentoTexto::Esquerda => r.left(),
                    AlinhamentoTexto::Centro => r.center().x - gs.x * 0.5,
                    AlinhamentoTexto::Direita => r.right() - gs.x,
                };
                let y = match vertical {
                    AlinhamentoVertical::Topo => r.top(),
                    AlinhamentoVertical::Centro => r.center().y - gs.y * 0.5,
                    AlinhamentoVertical::Base => r.bottom() - gs.y,
                };
                // O tamanho já vem ajustado para caber no retângulo (`draw`): sem recorte pelo
                // retângulo, que cortaria letras por diferenças de arredondamento ou pela altura
                // da linha (maior que a letra).
                if !contorno.invisivel() {
                    // letra miúda: um pixel só nos quatro lados, e mais leve, para não emendar
                    let miuda = *tamanho < 18.0;
                    let mut cor = *contorno;
                    if miuda {
                        cor.0[3] = (cor.0[3] as u16 * 7 / 10) as u8;
                    }
                    let d = (tamanho * 0.05).max(1.0) / ppp;
                    let lados = [
                        (-1.0, 0.0),
                        (1.0, 0.0),
                        (0.0, -1.0),
                        (0.0, 1.0),
                        (-0.7, -0.7),
                        (0.7, -0.7),
                        (-0.7, 0.7),
                        (0.7, 0.7),
                    ];
                    for (dx, dy) in lados.into_iter().take(if miuda { 4 } else { 8 }) {
                        painter.galley_with_override_text_color(
                            Pos2::new(x + dx * d, y + dy * d),
                            galley.clone(),
                            c32(cor),
                        );
                    }
                }
                painter.galley(Pos2::new(x, y), galley, c32(*cor));
            }
            UiDrawCmd::Poligono {
                pontos,
                cor,
                borda,
                cor_borda,
            } => {
                let pts: Vec<Pos2> = pontos
                    .iter()
                    .map(|(x, y)| origem + Vec2::new(x / ppp, y / ppp))
                    .collect();
                let fio = if *borda > 0.0 {
                    Stroke::new(borda / ppp, c32(*cor_borda))
                } else {
                    Stroke::NONE
                };
                painter.add(egui::Shape::convex_polygon(pts, c32(*cor), fio));
            }
            UiDrawCmd::Imagem {
                rect,
                caminho,
                cor,
                ajuste,
            } => {
                let r = conv(rect);
                match textura(painter.ctx(), pasta, caminho) {
                    Some((tex, [w, h])) => {
                        let alvo = match ajuste {
                            Ajuste::Esticar => r,
                            Ajuste::Conter => {
                                let k =
                                    (r.width() / w.max(1) as f32).min(r.height() / h.max(1) as f32);
                                Rect::from_center_size(
                                    r.center(),
                                    Vec2::new(w as f32 * k, h as f32 * k),
                                )
                            }
                        };
                        painter.image(
                            tex.id(),
                            alvo,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            c32(*cor),
                        );
                    }
                    None => {
                        // imagem ausente: moldura com "?"
                        painter.rect_stroke(
                            r,
                            CornerRadius::same(4),
                            Stroke::new(2.0, Color32::from_rgb(255, 64, 200)),
                            StrokeKind::Inside,
                        );
                        painter.text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            "?",
                            FontId::proportional((r.height() * 0.5).max(8.0)),
                            Color32::from_rgb(255, 64, 200),
                        );
                    }
                }
            }
        }
    }
}

/// Desenha a UI na tela inteira do contexto (camada da frente).
pub fn desenhar(rt: &UiRuntime, ctx: &egui::Context, dados: &dyn UiData) {
    let area = ctx.content_rect();
    let ppp = ctx.pixels_per_point();
    let tamanho = (
        (area.width() * ppp).round().max(1.0) as u32,
        (area.height() * ppp).round().max(1.0) as u32,
    );
    let lista = rt.desenhar(tamanho, dados);
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("evengia_ui")));
    pintar(&lista, &painter, area.min, ppp, rt.pasta());
}

/// Desenha a UI dentro da área de um `egui::Ui` (pré-visualização no editor).
pub fn desenhar_ui(rt: &UiRuntime, ui: &mut egui::Ui, dados: &dyn UiData) {
    let area = ui.max_rect();
    let ppp = ui.ctx().pixels_per_point();
    let tamanho = (
        (area.width() * ppp).round().max(1.0) as u32,
        (area.height() * ppp).round().max(1.0) as u32,
    );
    let lista = rt.desenhar(tamanho, dados);
    let painter = ui.painter_at(area);
    pintar(&lista, &painter, area.min, ppp, rt.pasta());
}

/// Entrada da UI a partir do teclado e do mouse do egui (setas, Tab/Shift+Tab, Enter/Espaço,
/// Esc/Backspace, ponteiro em pixels relativos a `area`).
pub fn entrada(ctx: &egui::Context, area: Rect) -> UiInput {
    ctx.input(|i| {
        let mut u = UiInput {
            cima: i.key_pressed(Key::ArrowUp),
            baixo: i.key_pressed(Key::ArrowDown),
            esquerda: i.key_pressed(Key::ArrowLeft),
            direita: i.key_pressed(Key::ArrowRight),
            confirmar: i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
            voltar: i.key_pressed(Key::Escape) || i.key_pressed(Key::Backspace),
            ..UiInput::default()
        };
        if i.key_pressed(Key::Tab) {
            if i.modifiers.shift {
                u.anterior = true;
            } else {
                u.proximo = true;
            }
        }
        let ppp = i.pixels_per_point();
        if let Some(p) = i.pointer.latest_pos() {
            u.ponteiro = Some(Ponteiro {
                x: (p.x - area.min.x) * ppp,
                y: (p.y - area.min.y) * ppp,
                pressionado: i.pointer.primary_down(),
                clicou: i.pointer.primary_released(),
            });
        }
        u.dispositivo = if i.pointer.is_moving() || i.pointer.any_click() {
            Dispositivo::Ponteiro
        } else {
            Dispositivo::Teclado
        };
        u
    })
}

/// Imagem RGBA8 (sRGB, alfa não pré-multiplicado).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImagemRgba {
    /// Largura.
    pub largura: u32,
    /// Altura.
    pub altura: u32,
    /// Pixels, linha a linha.
    pub pixels: Vec<u8>,
}

impl ImagemRgba {
    /// Pixel (x, y).
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let k = ((y.min(self.altura - 1) * self.largura + x.min(self.largura - 1)) * 4) as usize;
        [
            self.pixels[k],
            self.pixels[k + 1],
            self.pixels[k + 2],
            self.pixels[k + 3],
        ]
    }

    /// Grava em PNG.
    pub fn salvar_png(&self, caminho: &Path) -> Result<(), UiError> {
        let io = |e: String| UiError::Io(caminho.display().to_string(), e);
        if let Some(p) = caminho.parent()
            && !p.as_os_str().is_empty()
        {
            std::fs::create_dir_all(p).map_err(|e| io(e.to_string()))?;
        }
        let f = std::fs::File::create(caminho).map_err(|e| io(e.to_string()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), self.largura, self.altura);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| io(e.to_string()))?;
        w.write_image_data(&self.pixels)
            .map_err(|e| io(e.to_string()))?;
        w.finish().map_err(|e| io(e.to_string()))?;
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct Tex {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Tex {
    fn amostrar(&self, u: f32, v: f32) -> [f32; 4] {
        let x = u * self.w as f32 - 0.5;
        let y = v * self.h as f32 - 0.5;
        let x0 = x.floor();
        let y0 = y.floor();
        let fx = x - x0;
        let fy = y - y0;
        let at = |xi: f32, yi: f32| {
            let xi = (xi as i64).clamp(0, self.w as i64 - 1) as usize;
            let yi = (yi as i64).clamp(0, self.h as i64 - 1) as usize;
            self.px[yi * self.w + xi]
        };
        let a = at(x0, y0);
        let b = at(x0 + 1.0, y0);
        let c = at(x0, y0 + 1.0);
        let d = at(x0 + 1.0, y0 + 1.0);
        let mut o = [0.0; 4];
        for k in 0..4 {
            let top = a[k] + (b[k] - a[k]) * fx;
            let bot = c[k] + (d[k] - c[k]) * fx;
            o[k] = top + (bot - top) * fy;
        }
        o
    }
}

/// Renderizador de UI fora da tela: um `egui::Context` próprio, o tesselador do egui e um
/// rasterizador de triângulos na CPU (cor por vértice × textura bilinear, mistura com alfa
/// pré-multiplicado, regra de preenchimento sem pixels duplicados nas arestas comuns).
pub struct RenderizadorCpu {
    ctx: egui::Context,
    texturas: BTreeMap<TextureId, Tex>,
}

impl std::fmt::Debug for RenderizadorCpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderizadorCpu")
            .field("texturas", &self.texturas.len())
            .finish()
    }
}

impl Default for RenderizadorCpu {
    fn default() -> Self {
        Self::new()
    }
}

impl RenderizadorCpu {
    /// Novo renderizador.
    pub fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            texturas: BTreeMap::new(),
        }
    }

    /// Renderiza as telas abertas do runtime no tamanho dado, sobre a cor de fundo.
    pub fn renderizar(
        &mut self,
        rt: &UiRuntime,
        dados: &dyn UiData,
        tamanho: (u32, u32),
        fundo: Cor,
    ) -> ImagemRgba {
        let (w, h) = (tamanho.0.max(1), tamanho.1.max(1));
        let mut raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(w as f32, h as f32),
            )),
            max_texture_side: Some(16384),
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(1.0);
        self.ctx.set_zoom_factor(1.0);
        let mut out = self.ctx.run_pass(raw, |c| desenhar(rt, c, dados));
        let ppp = out.pixels_per_point;
        let set = std::mem::take(&mut out.textures_delta.set);
        let free = std::mem::take(&mut out.textures_delta.free);
        let shapes = std::mem::take(&mut out.shapes);
        let mut deltas: Vec<_> = set.into_iter().collect();
        deltas.sort_by_key(|(id, _)| *id);
        for (id, lista) in deltas {
            for d in lista {
                let ImageData::Color(img) = &d.image;
                let novo: Vec<[f32; 4]> = img
                    .pixels()
                    .iter()
                    .map(|c| {
                        [
                            c.r() as f32 / 255.0,
                            c.g() as f32 / 255.0,
                            c.b() as f32 / 255.0,
                            c.a() as f32 / 255.0,
                        ]
                    })
                    .collect();
                let [iw, ih] = img.resolution();
                match d.pos {
                    None => {
                        self.texturas.insert(
                            id,
                            Tex {
                                w: iw,
                                h: ih,
                                px: novo,
                            },
                        );
                    }
                    Some([x0, y0]) => {
                        if let Some(t) = self.texturas.get_mut(&id) {
                            for y in 0..ih {
                                for x in 0..iw {
                                    if x0 + x < t.w && y0 + y < t.h {
                                        t.px[(y0 + y) * t.w + x0 + x] = novo[y * iw + x];
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let prims = self.ctx.tessellate(shapes, ppp);
        let mut buf = vec![
            [
                fundo.0[0] as f32 / 255.0,
                fundo.0[1] as f32 / 255.0,
                fundo.0[2] as f32 / 255.0,
                1.0,
            ];
            (w * h) as usize
        ];
        rasterizar(
            &prims,
            &self.texturas,
            ppp,
            w as usize,
            h as usize,
            &mut buf,
        );
        for id in free {
            self.texturas.remove(&id);
        }
        let mut pixels = Vec::with_capacity(buf.len() * 4);
        for p in buf {
            let a = p[3].clamp(0.0, 1.0);
            let un = |c: f32| {
                if a > 0.0 {
                    ((c / a).clamp(0.0, 1.0) * 255.0).round() as u8
                } else {
                    0
                }
            };
            pixels.extend_from_slice(&[un(p[0]), un(p[1]), un(p[2]), (a * 255.0).round() as u8]);
        }
        ImagemRgba {
            largura: w,
            altura: h,
            pixels,
        }
    }
}

/// Renderiza fora da tela (cria um renderizador só para esta imagem).
pub fn renderizar(
    rt: &UiRuntime,
    dados: &dyn UiData,
    tamanho: (u32, u32),
    fundo: Cor,
) -> ImagemRgba {
    RenderizadorCpu::new().renderizar(rt, dados, tamanho, fundo)
}

fn rasterizar(
    prims: &[ClippedPrimitive],
    texs: &BTreeMap<TextureId, Tex>,
    ppp: f32,
    w: usize,
    h: usize,
    buf: &mut [[f32; 4]],
) {
    for cp in prims {
        let clip = cp.clip_rect;
        let cx0 = ((clip.min.x * ppp).floor().max(0.0) as usize).min(w);
        let cy0 = ((clip.min.y * ppp).floor().max(0.0) as usize).min(h);
        let cx1 = ((clip.max.x * ppp).ceil().max(0.0) as usize).min(w);
        let cy1 = ((clip.max.y * ppp).ceil().max(0.0) as usize).min(h);
        match &cp.primitive {
            Primitive::Mesh(m) => {
                let tex = texs.get(&m.texture_id);
                for tri in m.indices.as_chunks::<3>().0 {
                    let v = [
                        &m.vertices[tri[0] as usize],
                        &m.vertices[tri[1] as usize],
                        &m.vertices[tri[2] as usize],
                    ];
                    triangulo(v, tex, ppp, (cx0, cy0, cx1, cy1), w, buf);
                }
            }
            Primitive::Clear(r) => {
                let x0 = ((r.min.x * ppp) as usize).max(cx0);
                let y0 = ((r.min.y * ppp) as usize).max(cy0);
                let x1 = ((r.max.x * ppp) as usize).min(cx1);
                let y1 = ((r.max.y * ppp) as usize).min(cy1);
                for y in y0..y1 {
                    for x in x0..x1 {
                        buf[y * w + x] = [0.0; 4];
                    }
                }
            }
            Primitive::Callback(_) => {}
        }
    }
}

fn triangulo(
    v: [&egui::epaint::Vertex; 3],
    tex: Option<&Tex>,
    ppp: f32,
    clip: (usize, usize, usize, usize),
    w: usize,
    buf: &mut [[f32; 4]],
) {
    let p = |k: usize| {
        (
            v[k].pos.x as f64 * ppp as f64,
            v[k].pos.y as f64 * ppp as f64,
        )
    };
    let (a, mut b, mut c) = (p(0), p(1), p(2));
    let (ia, mut ib, mut ic) = (0usize, 1usize, 2usize);
    let edge = |a: (f64, f64), b: (f64, f64), q: (f64, f64)| {
        (q.0 - a.0) * (b.1 - a.1) - (q.1 - a.1) * (b.0 - a.0)
    };
    let mut area = edge(a, b, c);
    if area.abs() < 1e-12 {
        return;
    }
    if area < 0.0 {
        std::mem::swap(&mut b, &mut c);
        std::mem::swap(&mut ib, &mut ic);
        area = -area;
    }
    let x0 = (a.0.min(b.0).min(c.0).floor().max(clip.0 as f64)) as usize;
    let y0 = (a.1.min(b.1).min(c.1).floor().max(clip.1 as f64)) as usize;
    let x1 = (a.0.max(b.0).max(c.0).ceil().min(clip.2 as f64)).max(0.0) as usize;
    let y1 = (a.1.max(b.1).max(c.1).ceil().min(clip.3 as f64)).max(0.0) as usize;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let col = |k: usize| {
        let c = v[k].color;
        [
            c.r() as f32 / 255.0,
            c.g() as f32 / 255.0,
            c.b() as f32 / 255.0,
            c.a() as f32 / 255.0,
        ]
    };
    let cols = [col(ia), col(ib), col(ic)];
    let uvs = [v[ia].uv, v[ib].uv, v[ic].uv];
    let uv_const = uvs[0] == uvs[1] && uvs[1] == uvs[2];
    let tex_const = match (tex, uv_const) {
        (Some(t), true) => Some(t.amostrar(uvs[0].x, uvs[0].y)),
        (None, _) => Some([1.0; 4]),
        _ => None,
    };
    // regra de preenchimento: pixel exatamente na aresta entra só para um dos lados
    let inclui = |e: f64, de: (f64, f64), para: (f64, f64)| {
        if e.abs() > 1e-9 {
            e > 0.0
        } else {
            let (dx, dy) = (para.0 - de.0, para.1 - de.1);
            dy > 0.0 || (dy == 0.0 && dx > 0.0)
        }
    };
    for y in y0..y1 {
        let py = y as f64 + 0.5;
        for x in x0..x1 {
            let q = (x as f64 + 0.5, py);
            let e0 = edge(b, c, q);
            let e1 = edge(c, a, q);
            let e2 = edge(a, b, q);
            if !(inclui(e0, b, c) && inclui(e1, c, a) && inclui(e2, a, b)) {
                continue;
            }
            let (l0, l1) = ((e0 / area) as f32, (e1 / area) as f32);
            let l2 = 1.0 - l0 - l1;
            let texel = match tex_const {
                Some(t) => t,
                None => {
                    let u = uvs[0].x * l0 + uvs[1].x * l1 + uvs[2].x * l2;
                    let vv = uvs[0].y * l0 + uvs[1].y * l1 + uvs[2].y * l2;
                    tex.map_or([1.0; 4], |t| t.amostrar(u, vv))
                }
            };
            let dst = &mut buf[y * w + x];
            let mut src = [0.0f32; 4];
            for k in 0..4 {
                src[k] = (cols[0][k] * l0 + cols[1][k] * l1 + cols[2][k] * l2) * texel[k];
            }
            let ia = 1.0 - src[3];
            for k in 0..4 {
                dst[k] = src[k] + dst[k] * ia;
            }
        }
    }
}
