//! Prints da janela (`--print-a-cada N PASTA` e os `print` do roteiro): a captura vem do
//! próprio eframe (quadro composto, mundo + interface) e o PNG é codificado numa thread à
//! parte para não travar o jogo.

use crate::atendimento::{DestinoDeQuadros, PrintEmCurso};
use crossbeam_channel::{Receiver, Sender};
use runtime::controle::PrintJogo;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

struct Pedido {
    caminho: PathBuf,
    imagem: Arc<egui::ColorImage>,
}

/// Gravador de prints.
pub struct Prints {
    pasta: PathBuf,
    tx: Option<Sender<Pedido>>,
    thread: Option<JoinHandle<usize>>,
    pendentes: Arc<AtomicUsize>,
    parar: Arc<AtomicBool>,
    pedidos: usize,
}

impl std::fmt::Debug for Prints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prints")
            .field("pasta", &self.pasta)
            .field("pedidos", &self.pedidos)
            .finish()
    }
}

/// Pixels opacos da captura.
fn rgba(imagem: &egui::ColorImage) -> (u32, u32, Vec<u8>) {
    let [w, h] = imagem.resolution();
    let mut bytes = Vec::with_capacity(w * h * 4);
    for c in imagem.pixels() {
        let [r, g, b, _] = c.to_array();
        bytes.extend_from_slice(&[r, g, b, 255]);
    }
    (w as u32, h as u32, bytes)
}

fn codificar(imagem: &egui::ColorImage, quadro: u64) -> Result<PrintJogo, String> {
    use base64::Engine as _;
    let (largura, altura, bytes) = rgba(imagem);
    let img = image::RgbaImage::from_raw(largura, altura, bytes)
        .filter(|_| largura > 0 && altura > 0)
        .ok_or("a janela devolveu uma imagem vazia")?;
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| format!("codificar o print: {e}"))?;
    Ok(PrintJogo {
        largura,
        altura,
        png: base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
        quadro,
    })
}

/// Pede a imagem final da janela para o canal de controle. O eframe captura o quadro seguinte ao
/// `quadro` atual, mesmo com a janela minimizada; se ele desistir, o canal devolvido fecha.
pub fn pedir_para_controle(ctx: &egui::Context, quadro: u64) -> PrintEmCurso {
    let (tx, rx) = crossbeam_channel::bounded(1);
    ctx.request_screenshot(move |imagem| {
        // fora da thread que espera a GPU, que atende também os outros prints
        let r = std::thread::Builder::new()
            .name("evengia-print-controle".into())
            .spawn(move || {
                let _ = tx.send(codificar(&imagem, quadro + 1));
            });
        if let Err(e) = r {
            tracing::warn!("thread do print: {e}");
        }
    });
    rx
}

/// Pede os pixels do quadro seguinte ao `quadro` atual.
pub fn pedir_quadro(ctx: &egui::Context, quadro: u64, destino: DestinoDeQuadros) {
    ctx.request_screenshot(move |imagem| {
        let _ = destino.send((quadro + 1, imagem));
    });
}

fn gravar(rx: Receiver<Pedido>, pendentes: Arc<AtomicUsize>, parar: Arc<AtomicBool>) -> usize {
    let mut n = 0;
    loop {
        // pedidos de print que o eframe nunca completou seguram um remetente: a thread sai
        // pelo sinal de parada, depois de gravar o que já chegou
        let p = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(p) => p,
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if parar.load(Ordering::SeqCst) {
                    break;
                }
                continue;
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        };
        let (w, h, bytes) = rgba(&p.imagem);
        match image::RgbaImage::from_raw(w, h, bytes) {
            Some(img) => match img.save(&p.caminho) {
                Ok(()) => {
                    n += 1;
                    tracing::info!("print {} ({w}×{h})", p.caminho.display());
                }
                Err(e) => tracing::warn!("print {}: {e}", p.caminho.display()),
            },
            None => tracing::warn!("print {}: imagem inválida", p.caminho.display()),
        }
        pendentes.fetch_sub(1, Ordering::SeqCst);
    }
    n
}

fn nome_seguro(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl Prints {
    /// Gravador na pasta (criada se preciso).
    pub fn new(pasta: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(pasta)
            .map_err(|e| anyhow::anyhow!("pasta de prints {}: {e}", pasta.display()))?;
        let (tx, rx) = crossbeam_channel::unbounded::<Pedido>();
        let pendentes = Arc::new(AtomicUsize::new(0));
        let parar = Arc::new(AtomicBool::new(false));
        let (p2, s2) = (pendentes.clone(), parar.clone());
        let thread = std::thread::Builder::new()
            .name("evengia-prints".into())
            .spawn(move || gravar(rx, p2, s2))
            .map_err(|e| anyhow::anyhow!("thread de prints: {e}"))?;
        Ok(Self {
            pasta: pasta.to_path_buf(),
            tx: Some(tx),
            thread: Some(thread),
            pendentes,
            parar,
            pedidos: 0,
        })
    }

    /// Pasta dos prints.
    pub fn pasta(&self) -> &Path {
        &self.pasta
    }

    /// Pede o print do próximo quadro desenhado (`quadro_00042_<rotulo>.png`).
    pub fn pedir(&mut self, ctx: &egui::Context, quadro: u64, rotulo: &str) {
        let Some(tx) = self.tx.clone() else {
            return;
        };
        let caminho = self
            .pasta
            .join(format!("quadro_{quadro:05}_{}.png", nome_seguro(rotulo)));
        self.pendentes.fetch_add(1, Ordering::SeqCst);
        self.pedidos += 1;
        let pend = self.pendentes.clone();
        ctx.request_screenshot(move |imagem| {
            if tx.send(Pedido { caminho, imagem }).is_err() {
                pend.fetch_sub(1, Ordering::SeqCst);
            }
        });
    }

    /// Prints pedidos e ainda não gravados.
    pub fn pendentes(&self) -> usize {
        self.pendentes.load(Ordering::SeqCst)
    }

    /// Prints pedidos no total.
    pub fn pedidos(&self) -> usize {
        self.pedidos
    }

    /// Espera os prints na fila e encerra a thread; devolve quantos foram gravados.
    pub fn finalizar(&mut self) -> usize {
        self.tx = None;
        self.parar.store(true, Ordering::SeqCst);
        self.thread.take().and_then(|t| t.join().ok()).unwrap_or(0)
    }
}

impl Drop for Prints {
    fn drop(&mut self) {
        self.finalizar();
    }
}
