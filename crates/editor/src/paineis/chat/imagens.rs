//! Imagens do chat: lidas, decodificadas e coladas fora da thread da tela.

use egui::{ColorImage, Context, TextureHandle, TextureOptions, Ui, Vec2};
use motor::Imagem;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

/// Lado maior da textura de uma prévia, px.
const LADO_MAX: u32 = 1024;

enum Textura {
    Carregando(Receiver<Result<ColorImage, String>>),
    Pronta(TextureHandle),
    Falhou(String),
}

/// Prévias e anexos.
pub(super) struct Imagens {
    // Só busca por chave: a ordem não aparece em lugar nenhum.
    texturas: HashMap<String, Textura>,
    novas: Receiver<Result<Imagem, String>>,
    envio: Sender<Result<Imagem, String>>,
}

impl Default for Imagens {
    fn default() -> Self {
        let (envio, novas) = channel();
        Self {
            texturas: HashMap::new(),
            novas,
            envio,
        }
    }
}

fn decodificar(dados: &[u8]) -> Result<ColorImage, String> {
    let i = image::load_from_memory(dados).map_err(|e| e.to_string())?;
    let i = if i.width().max(i.height()) > LADO_MAX {
        i.thumbnail(LADO_MAX, LADO_MAX)
    } else {
        i
    };
    let r = i.to_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied(
        [r.width() as usize, r.height() as usize],
        r.as_raw(),
    ))
}

impl Imagens {
    fn textura(
        &mut self,
        ctx: &Context,
        chave: String,
        ler: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    ) -> &Textura {
        let t = self.texturas.entry(chave.clone()).or_insert_with(|| {
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(ler().and_then(|d| decodificar(&d)));
                ctx.request_repaint();
            });
            Textura::Carregando(rx)
        });
        if let Textura::Carregando(rx) = t {
            match rx.try_recv() {
                Ok(Ok(i)) => {
                    *t = Textura::Pronta(ctx.load_texture(chave, i, TextureOptions::LINEAR));
                }
                Ok(Err(e)) => *t = Textura::Falhou(e),
                Err(TryRecvError::Disconnected) => *t = Textura::Falhou("leitura parou".into()),
                Err(TryRecvError::Empty) => {}
            }
        }
        t
    }

    fn desenhar(ui: &mut Ui, t: &Textura, altura: f32) {
        match t {
            Textura::Carregando(_) => {
                ui.spinner();
            }
            Textura::Falhou(e) => {
                ui.weak("(imagem sem prévia)").on_hover_text(e);
            }
            Textura::Pronta(t) => {
                let s = t.resolution_vec2();
                let escala = |h: f32, larg: f32| (h / s.y).min(larg / s.x).min(1.0);
                let e = escala(altura, ui.available_width().max(40.0));
                ui.add(egui::Image::new(t).fit_to_exact_size(s * e))
                    .on_hover_ui(|ui| {
                        let e = escala(640.0, 900.0);
                        ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::new(s.x * e, s.y * e)));
                    });
            }
        }
    }

    /// Prévia de um arquivo.
    pub(super) fn arquivo(&mut self, ui: &mut Ui, caminho: &Path, altura: f32) {
        let c = caminho.to_path_buf();
        let ctx = ui.ctx().clone();
        let t = self.textura(&ctx, caminho.display().to_string(), move || {
            std::fs::read(c).map_err(|e| e.to_string())
        });
        Self::desenhar(ui, t, altura);
    }

    /// Prévia de um anexo ainda não enviado.
    pub(super) fn anexo(&mut self, ui: &mut Ui, i: &Imagem, altura: f32) {
        let dados = i.dados.clone();
        let chave = format!("anexo-{:p}-{}", dados.as_ptr(), dados.len());
        let ctx = ui.ctx().clone();
        let t = self.textura(&ctx, chave, move || Ok(dados.as_ref().clone()));
        Self::desenhar(ui, t, altura);
    }

    fn em_segundo_plano(
        &self,
        ctx: &Context,
        f: impl FnOnce() -> Option<Result<Imagem, String>> + Send + 'static,
    ) {
        let (tx, ctx) = (self.envio.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(r) = f() {
                let _ = tx.send(r);
                ctx.request_repaint();
            }
        });
    }

    /// Pega a imagem da área de transferência. `avisar` = reclamar se não houver.
    pub(super) fn colar(&self, ctx: &Context, avisar: bool) {
        self.em_segundo_plano(ctx, move || {
            let r = arboard::Clipboard::new().and_then(|mut c| c.get_image());
            match r {
                Ok(i) => Some(codificar(i.width, i.height, i.bytes.into_owned())),
                Err(arboard::Error::ContentNotAvailable) => {
                    avisar.then(|| Err("Não há imagem na área de transferência.".into()))
                }
                Err(e) => avisar.then(|| Err(format!("Área de transferência: {e}"))),
            }
        });
    }

    /// Lê um arquivo solto na janela.
    pub(super) fn abrir_arquivo(&self, ctx: &Context, caminho: PathBuf, max: u64) {
        self.em_segundo_plano(ctx, move || {
            let nome = caminho.display().to_string();
            Some(
                std::fs::metadata(&caminho)
                    .map_err(|e| e.to_string())
                    .and_then(|m| {
                        if m.len() > max {
                            Err(format!("passa de {} MB", max >> 20))
                        } else {
                            std::fs::read(&caminho).map_err(|e| e.to_string())
                        }
                    })
                    .and_then(|d| Imagem::nova(d).map_err(|e| e.to_string()))
                    .map_err(|e| format!("{nome}: {e}")),
            )
        });
    }

    /// Anexos que ficaram prontos.
    pub(super) fn novas(&self) -> Vec<Result<Imagem, String>> {
        self.novas.try_iter().collect()
    }
}

fn codificar(largura: usize, altura: usize, rgba: Vec<u8>) -> Result<Imagem, String> {
    let i = image::RgbaImage::from_raw(largura as u32, altura as u32, rgba)
        .ok_or("a imagem copiada veio incompleta")?;
    let mut png = std::io::Cursor::new(Vec::new());
    i.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Imagem::nova(png.into_inner()).map_err(|e| e.to_string())
}
