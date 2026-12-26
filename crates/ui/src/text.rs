//! Medição de texto para o layout. O padrão usa as mesmas fontes do egui (epaint), para que o
//! layout calculado e o desenho no egui coincidam.

use crate::format::Fonte;
use egui::epaint::text::{FontDefinitions, FontFamily, FontId, Fonts, TextOptions, ViewportKey};
use std::sync::Mutex;

/// Mede texto em unidades virtuais.
pub trait MedidorTexto: Send + Sync {
    /// Largura e altura do texto no tamanho dado; `quebra` = largura máxima (quebra linhas).
    fn medir(&self, texto: &str, tamanho: f32, fonte: Fonte, quebra: Option<f32>) -> (f32, f32);
    /// Início de um quadro (limpeza de caches).
    fn novo_quadro(&self) {}
}

/// Maior tamanho de fonte (até `tamanho`) com que o texto cabe em `largura` × `altura`, nas
/// mesmas unidades. Numa linha (`quebrar` falso): a largura do texto e a altura da letra (o
/// tamanho da fonte) dentro do retângulo. Com quebra de linha: o bloco quebrado na largura não
/// passa da altura (a quebra já impede que passe da largura). Texto que não cabe encolhe em vez
/// de ter caracteres cortados; o que cabe fica no tamanho pedido.
pub fn tamanho_que_cabe(
    med: &dyn MedidorTexto,
    texto: &str,
    tamanho: f32,
    fonte: Fonte,
    largura: f32,
    altura: f32,
    quebrar: bool,
) -> f32 {
    if texto.is_empty() || !(tamanho > 0.0 && largura > 0.0 && altura > 0.0) {
        return tamanho;
    }
    let mut t = tamanho;
    // a medida não é linear no tamanho (dicas de fonte, quebras novas): algumas rodadas
    for _ in 0..6 {
        let (w, h) = med.medir(texto, t, fonte, quebrar.then_some(largura));
        let k = if quebrar {
            // folga de arredondamento: o layout mediu o mesmo bloco em unidades virtuais
            let limite = altura * 1.02 + 1.0;
            if h > limite { (altura / h).sqrt() } else { 1.0 }
        } else {
            let kx = if w > largura { largura / w } else { 1.0 };
            let ky = if t > altura { altura / t } else { 1.0 };
            kx.min(ky)
        };
        if k >= 1.0 {
            break;
        }
        t = (t * k * 0.99).max(1.0);
        if t <= 1.0 {
            break;
        }
    }
    t
}

/// Família egui da fonte.
pub fn familia(f: Fonte) -> FontFamily {
    match f {
        Fonte::Proporcional => FontFamily::Proportional,
        Fonte::Mono => FontFamily::Monospace,
    }
}

/// Medidor com as fontes padrão do egui.
pub struct MedidorEgui {
    fonts: Mutex<Fonts>,
}

impl std::fmt::Debug for MedidorEgui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MedidorEgui")
    }
}

impl Default for MedidorEgui {
    fn default() -> Self {
        Self::new()
    }
}

impl MedidorEgui {
    /// Carrega as fontes padrão (operação cara: crie uma vez).
    pub fn new() -> Self {
        Self::com_fontes(FontDefinitions::default())
    }

    /// Com definições de fonte próprias (as mesmas passadas ao `egui::Context::set_fonts`).
    pub fn com_fontes(defs: FontDefinitions) -> Self {
        let opts = TextOptions {
            max_texture_side: 8192,
            ..TextOptions::default()
        };
        Self {
            fonts: Mutex::new(Fonts::new(opts, defs)),
        }
    }
}

impl MedidorTexto for MedidorEgui {
    fn medir(&self, texto: &str, tamanho: f32, fonte: Fonte, quebra: Option<f32>) -> (f32, f32) {
        if texto.is_empty() {
            return (0.0, tamanho.max(1.0) * 1.2);
        }
        let mut f = self.fonts.lock().unwrap_or_else(|e| e.into_inner());
        let galley = f.with_pixels_per_point(1.0).layout(
            texto.to_string(),
            FontId::new(tamanho.max(1.0), familia(fonte)),
            egui::Color32::WHITE,
            quebra.unwrap_or(f32::INFINITY).max(1.0),
        );
        let s = galley.size();
        (s.x, s.y)
    }

    fn novo_quadro(&self) {
        let mut f = self.fonts.lock().unwrap_or_else(|e| e.into_inner());
        let opts = TextOptions {
            max_texture_side: 8192,
            ..TextOptions::default()
        };
        f.begin_pass(opts, ViewportKey::default());
    }
}

/// Medidor aproximado (sem fontes): larguras médias por classe de caractere.
#[derive(Clone, Copy, Debug, Default)]
pub struct MedidorAproximado;

impl MedidorTexto for MedidorAproximado {
    fn medir(&self, texto: &str, tamanho: f32, fonte: Fonte, quebra: Option<f32>) -> (f32, f32) {
        let largura_char = |c: char| -> f32 {
            if fonte == Fonte::Mono {
                return 0.6;
            }
            match c {
                'i' | 'l' | 'j' | '.' | ',' | ':' | ';' | '|' | '!' | '\'' | 'í' => 0.26,
                ' ' => 0.28,
                'm' | 'w' | 'M' | 'W' => 0.82,
                c if c.is_uppercase() => 0.64,
                c if c.is_ascii_digit() => 0.55,
                _ => 0.5,
            }
        };
        let linha = tamanho * 1.25;
        let mut w_max = 0.0f32;
        let mut linhas = 0;
        for l in texto.split('\n') {
            let mut w = 0.0f32;
            for palavra in l.split(' ') {
                let pw: f32 = palavra.chars().map(largura_char).sum::<f32>() * tamanho;
                let sp = if w > 0.0 { 0.28 * tamanho } else { 0.0 };
                if let Some(q) = quebra
                    && w > 0.0
                    && w + sp + pw > q
                {
                    w_max = w_max.max(w);
                    linhas += 1;
                    w = pw;
                } else {
                    w += sp + pw;
                }
            }
            w_max = w_max.max(w);
            linhas += 1;
        }
        (w_max, linhas.max(1) as f32 * linha)
    }
}
