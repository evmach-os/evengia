//! Camada do runtime por cima da interface do projeto: avisos rápidos (save, remapeamento,
//! conflito de tecla, objetivo concluído), erros de script num canto discreto, legendas das
//! falas fora do diálogo, retrato com a boca e a expressão sincronizadas com a fala, aviso de
//! carregamento e o painel de desempenho (F3). Tudo escala com a janela como a interface
//! (referência 1920 × 1080).

use egui::{Align2, Color32, FontId, LayerId, Order, Pos2, Rect, Stroke, Vec2};
use runtime::lugar::sem_cobrir;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// Tipo de aviso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nivel {
    /// Informação.
    Info,
    /// Algo deu certo.
    Sucesso,
    /// Atenção (conflito de tecla).
    Alerta,
    /// Erro.
    Erro,
}

impl Nivel {
    fn cor(self) -> Color32 {
        match self {
            Nivel::Info => Color32::from_rgb(95, 168, 211),
            Nivel::Sucesso => Color32::from_rgb(76, 175, 106),
            Nivel::Alerta => Color32::from_rgb(242, 193, 78),
            Nivel::Erro => Color32::from_rgb(210, 69, 58),
        }
    }
}

#[derive(Clone, Debug)]
struct Aviso {
    texto: String,
    nivel: Nivel,
    ate: Instant,
}

/// Rosto de quem está falando (pesos de blendshape no padrão ARKit, 0..1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rosto {
    /// Nome de quem fala.
    pub nome: String,
    /// Abertura da boca.
    pub boca: f32,
    /// Sorriso.
    pub sorriso: f32,
    /// Bico (vogais fechadas).
    pub bico: f32,
    /// Sobrancelhas levantadas (+) ou franzidas (-).
    pub sobrancelha: f32,
    /// Olhos fechados.
    pub piscar: f32,
}

impl Rosto {
    /// Rosto a partir dos pesos do corpo (`BodyInfo::rosto`).
    pub fn dos_pesos(nome: &str, p: &BTreeMap<String, f32>) -> Self {
        let g = |k: &str| p.get(k).copied().unwrap_or(0.0);
        Self {
            nome: nome.to_string(),
            boca: (g("jawOpen") + 0.5 * g("mouthOpen")).clamp(0.0, 1.0),
            sorriso: ((g("mouthSmileLeft") + g("mouthSmileRight")) * 0.5
                - (g("mouthFrownLeft") + g("mouthFrownRight")) * 0.5)
                .clamp(-1.0, 1.0),
            bico: (g("mouthPucker") + 0.5 * g("mouthFunnel")).clamp(0.0, 1.0),
            sobrancelha: (g("browInnerUp") + 0.5 * (g("browOuterUpLeft") + g("browOuterUpRight"))
                - 0.5 * (g("browDownLeft") + g("browDownRight")))
            .clamp(-1.0, 1.0),
            piscar: ((g("eyeBlinkLeft") + g("eyeBlinkRight")) * 0.5).clamp(0.0, 1.0),
        }
    }
}

/// O que desenhar neste quadro (além dos avisos).
#[derive(Clone, Debug, Default)]
pub struct InfoQuadro {
    /// Um programa controla o jogo (some nos prints).
    pub controlado: bool,
    /// Erros de script (já formatados `arquivo(l,c): mensagem`).
    pub erros_scripts: Vec<String>,
    /// Legenda (quem fala, texto, fração do tempo da fala que já passou).
    pub legenda: Option<(String, String, f32)>,
    /// Retrato de quem fala.
    pub rosto: Option<Rosto>,
    /// Texto de carregamento.
    pub carregando: Option<String>,
    /// Materiais recusados ou com campo desconhecido (`arquivo(l,c): mensagem`).
    pub erros_materiais: Vec<String>,
    /// Erros da interface (arquivo rejeitado na recarga).
    pub erros_ui: Vec<String>,
    /// O que o HUD do jogo ocupa, em pontos: avisos, legenda e retrato procuram lugar fora disto.
    pub ocupado: Vec<Rect>,
}

/// Camada de avisos do runtime.
#[derive(Debug, Default)]
pub struct Sobreposicao {
    avisos: VecDeque<Aviso>,
    /// Erro que fica na tela até alguém fechar.
    erro: Option<String>,
}

/// Escala da interface em pontos por unidade virtual (referência 1920 × 1080).
pub fn escala_pontos(ctx: &egui::Context) -> f32 {
    let r = ctx.content_rect();
    (r.width() / ui::REF_LARGURA)
        .min(r.height() / ui::REF_ALTURA)
        .max(0.05)
}

/// Linhas de uma legenda mostradas juntas.
const LINHAS_DA_LEGENDA: usize = 2;

/// Página da legenda na fração `f` da fala. Cada página fica o tempo do que tem para ler.
fn pagina_da_legenda(linhas: &[String], f: f32) -> String {
    let paginas: Vec<String> = linhas
        .chunks(LINHAS_DA_LEGENDA)
        .map(|l| l.iter().map(|t| t.trim()).collect::<Vec<_>>().join("\n"))
        .collect();
    let tamanho = |t: &String| t.chars().count().max(1) as f32;
    let total: f32 = paginas.iter().map(tamanho).sum();
    let mut ate = 0.0;
    for t in &paginas {
        ate += tamanho(t) / total;
        if f < ate {
            return t.clone();
        }
    }
    paginas.last().cloned().unwrap_or_default()
}

/// Maior abertura da boca numa fala sem áudio.
const BOCA_SEM_AUDIO: f32 = 0.35;

/// Abertura da boca na fração `f` de uma fala sem áudio: abre nas vogais, quase fecha nas consoantes e
/// para na pontuação.
pub fn boca_pelo_texto(texto: &str, f: f32) -> f32 {
    // (tempo que o caractere leva, abertura)
    let letra = |c: char| match c {
        '.' | '!' | '?' | '…' | '\n' => (6.0, 0.0),
        ',' | ';' | ':' | '—' | '–' => (3.5, 0.0),
        c if c.is_whitespace() => (0.6, 0.15),
        c if "aáàâãeéêiíoóôõuúüyAÁÀÂÃEÉÊIÍOÓÔÕUÚÜY".contains(c) => {
            (1.3, 1.0)
        }
        c if c.is_alphanumeric() => (0.7, 0.3),
        _ => (0.0, 0.0),
    };
    let total: f32 = texto.chars().map(|c| letra(c).0).sum();
    if total <= 0.0 || !(0.0..1.0).contains(&f) {
        return 0.0;
    }
    let agora = f * total;
    // média em volta do instante, para a boca não saltar de letra em letra
    const JANELA: f32 = 1.4;
    let (mut t, mut soma, mut peso) = (0.0, 0.0, 0.0);
    for c in texto.chars() {
        let (dura, abre) = letra(c);
        let dentro = (t + dura).min(agora + JANELA) - t.max(agora - JANELA);
        if dentro > 0.0 {
            soma += dentro * abre;
            peso += dentro;
        }
        t += dura;
    }
    if peso > 0.0 {
        BOCA_SEM_AUDIO * soma / peso
    } else {
        0.0
    }
}

/// [`caixa_texto`] fora do que o HUD ocupa. Devolve onde ficou.
fn caixa_livre(
    p: &egui::Painter,
    pos: Pos2,
    ancora: Align2,
    texto: &str,
    (tamanho, cor, largura_max): (f32, Color32, f32),
    (fundo, borda): (Color32, Option<Color32>),
    ocupado: &[Rect],
    s: f32,
) -> Rect {
    let g = p.layout(
        texto.to_string(),
        FontId::proportional(tamanho),
        cor,
        largura_max,
    );
    let r = ancora.anchor_size(pos, g.size() + Vec2::new(36.0, 20.0) * s);
    let para_baixo = ancora == Align2::CENTER_TOP;
    let r = sem_cobrir(r, ocupado, para_baixo, 10.0 * s, 420.0 * s);
    caixa_texto(
        p,
        r.min,
        Align2::LEFT_TOP,
        texto,
        tamanho,
        cor,
        largura_max,
        fundo,
        borda,
        s,
    )
}

fn caixa_texto(
    p: &egui::Painter,
    pos: Pos2,
    ancora: Align2,
    texto: &str,
    tamanho: f32,
    cor: Color32,
    largura_max: f32,
    fundo: Color32,
    borda: Option<Color32>,
    s: f32,
) -> Rect {
    let galley = p.layout(
        texto.to_string(),
        FontId::proportional(tamanho),
        cor,
        largura_max,
    );
    let pad = Vec2::new(18.0 * s, 10.0 * s);
    let r = ancora.anchor_size(pos, galley.size() + pad * 2.0);
    p.rect_filled(r, 10.0 * s, fundo);
    if let Some(b) = borda {
        p.rect_stroke(
            r,
            10.0 * s,
            Stroke::new(2.0 * s, b),
            egui::StrokeKind::Inside,
        );
    }
    p.galley(r.min + pad, galley, cor);
    r
}

fn desenhar_rosto(p: &egui::Painter, centro: Pos2, raio: f32, r: &Rosto, s: f32) {
    let pele = Color32::from_rgb(222, 180, 140);
    let escuro = Color32::from_rgb(40, 28, 24);
    p.circle_filled(
        centro,
        raio * 1.08,
        Color32::from_rgba_unmultiplied(0, 0, 0, 160),
    );
    p.circle_filled(centro, raio, pele);
    // olhos (piscar achata)
    let olho_y = centro.y - raio * 0.18;
    let abertura = (1.0 - r.piscar).clamp(0.05, 1.0);
    for lado in [-1.0f32, 1.0] {
        let c = Pos2::new(centro.x + lado * raio * 0.36, olho_y);
        p.add(egui::Shape::ellipse_filled(
            c,
            Vec2::new(raio * 0.13, raio * 0.13 * abertura),
            Color32::WHITE,
        ));
        if abertura > 0.3 {
            p.circle_filled(c, raio * 0.06, escuro);
        }
        // sobrancelhas
        let sy = olho_y - raio * (0.26 + 0.12 * r.sobrancelha);
        let inclin = -lado * raio * 0.06 * r.sobrancelha.min(0.0);
        p.line_segment(
            [
                Pos2::new(c.x - raio * 0.16, sy + inclin),
                Pos2::new(c.x + raio * 0.16, sy - inclin),
            ],
            Stroke::new(raio * 0.06, escuro),
        );
    }
    // boca: largura pelo sorriso e pelo bico, altura pela abertura
    let boca_c = Pos2::new(centro.x, centro.y + raio * 0.42);
    let largura = raio * 0.42 * (1.0 + 0.35 * r.sorriso - 0.45 * r.bico).clamp(0.4, 1.6);
    let altura = raio * (0.03 + 0.38 * r.boca);
    if altura > raio * 0.06 {
        p.add(egui::Shape::ellipse_filled(
            boca_c,
            Vec2::new(largura, altura),
            Color32::from_rgb(90, 30, 35),
        ));
    } else {
        let curva = raio * 0.12 * r.sorriso;
        let pts: Vec<Pos2> = (0..=8)
            .map(|i| {
                let t = i as f32 / 8.0 * 2.0 - 1.0;
                Pos2::new(
                    boca_c.x + t * largura,
                    boca_c.y + curva * (1.0 - t * t) * 1.0,
                )
            })
            .collect();
        p.add(egui::Shape::line(
            pts,
            Stroke::new(3.0 * s.max(0.5), Color32::from_rgb(90, 30, 35)),
        ));
    }
}

impl Sobreposicao {
    /// Camada vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mostra um aviso por alguns segundos.
    pub fn avisar(&mut self, nivel: Nivel, texto: impl Into<String>) {
        let texto = texto.into();
        match nivel {
            Nivel::Erro => tracing::warn!("{texto}"),
            _ => tracing::info!("{texto}"),
        }
        let dur = match nivel {
            Nivel::Erro | Nivel::Alerta => 5.0,
            _ => 3.0,
        };
        self.avisos.push_back(Aviso {
            texto,
            nivel,
            ate: Instant::now() + Duration::from_secs_f32(dur),
        });
        while self.avisos.len() > 5 {
            self.avisos.pop_front();
        }
    }

    /// Há aviso para mostrar.
    pub fn tem_avisos(&self) -> bool {
        !self.avisos.is_empty()
    }

    /// Tira os avisos da tela (a de fim da partida já diz o que aconteceu).
    pub fn limpar_avisos(&mut self) {
        self.avisos.clear();
    }

    /// Mostra um erro que precisa ser lido: fica até [`Sobreposicao::fechar_erro`].
    pub fn mostrar_erro(&mut self, texto: impl Into<String>) {
        let texto = texto.into();
        tracing::error!("{texto}");
        self.erro = Some(texto);
    }

    /// Erro na tela.
    pub fn erro(&self) -> Option<&str> {
        self.erro.as_deref()
    }

    /// Fecha o erro.
    pub fn fechar_erro(&mut self) {
        self.erro = None;
    }

    /// Desenha a camada.
    pub fn desenhar(&mut self, ctx: &egui::Context, info: &InfoQuadro) {
        let agora = Instant::now();
        self.avisos.retain(|a| a.ate > agora);
        let p = ctx.layer_painter(LayerId::new(
            Order::Tooltip,
            egui::Id::unique("evengia_runtime"),
        ));
        let tela = ctx.content_rect();
        let s = escala_pontos(ctx);
        let fundo = Color32::from_rgba_unmultiplied(12, 16, 24, 225);
        if info.controlado {
            let cor = Color32::from_rgb(230, 170, 60);
            p.rect_stroke(
                tela,
                0.0,
                egui::Stroke::new(3.0 * s, cor.gamma_multiply(0.7)),
                egui::StrokeKind::Inside,
            );
            caixa_texto(
                &p,
                Pos2::new(tela.center().x, tela.max.y - 6.0 * s),
                Align2::CENTER_BOTTOM,
                "Jogo controlado por um programa",
                15.0 * s,
                cor,
                tela.width() * 0.6,
                fundo,
                None,
                s,
            );
        }
        // avisos (topo, centro)
        let mut y = tela.min.y + 24.0 * s;
        for a in &self.avisos {
            let r = caixa_livre(
                &p,
                Pos2::new(tela.center().x, y),
                Align2::CENTER_TOP,
                &a.texto,
                (
                    28.0 * s,
                    Color32::from_rgb(236, 232, 225),
                    tela.width() * 0.6,
                ),
                (fundo, Some(a.nivel.cor())),
                &info.ocupado,
                s,
            );
            y = r.max.y + 10.0 * s;
        }
        // erros de script e da interface (canto inferior esquerdo, discreto)
        let mut erros: Vec<String> = Vec::new();
        if !info.erros_scripts.is_empty() {
            erros.push(format!("Scripts com erro ({}):", info.erros_scripts.len()));
            erros.extend(info.erros_scripts.iter().take(3).cloned());
        }
        if !info.erros_materiais.is_empty() {
            erros.push(format!(
                "Materiais com problema ({}):",
                info.erros_materiais.len()
            ));
            // a lista de campos válidos fica para o registro e o Studio
            erros.extend(info.erros_materiais.iter().take(2).map(|e| {
                e.split_once("; os desta versão são:")
                    .or_else(|| e.split_once("; campos válidos:"))
                    .map_or(e.as_str(), |(antes, _)| antes)
                    .to_string()
            }));
        }
        if !info.erros_ui.is_empty() {
            erros.push("Interface com erro:".into());
            erros.extend(info.erros_ui.iter().take(2).cloned());
        }
        if !erros.is_empty() {
            caixa_texto(
                &p,
                Pos2::new(tela.min.x + 16.0 * s, tela.max.y - 16.0 * s),
                Align2::LEFT_BOTTOM,
                &erros.join("\n"),
                20.0 * s,
                Color32::from_rgb(255, 190, 180),
                tela.width() * 0.45,
                Color32::from_rgba_unmultiplied(60, 10, 10, 200),
                Some(Nivel::Erro.cor()),
                s,
            );
        }
        // retrato com a boca sincronizada
        if let Some(r) = &info.rosto {
            let raio = 70.0 * s;
            // rosto e nome juntos, acima do que o jogo põe no canto (o minimapa)
            let alto = if r.nome.is_empty() { 2.0 } else { 2.6 };
            let lugar = Rect::from_min_size(
                Pos2::new(tela.min.x + 40.0 * s, tela.max.y - 330.0 * s - raio * alto),
                Vec2::new(2.0 * raio, alto * raio),
            );
            let lugar = sem_cobrir(lugar, &info.ocupado, false, 16.0 * s, 420.0 * s);
            let c = Pos2::new(lugar.center().x, lugar.min.y + raio);
            desenhar_rosto(&p, c, raio, r, s);
            if !r.nome.is_empty() {
                p.text(
                    Pos2::new(c.x, c.y + raio * 1.2),
                    Align2::CENTER_TOP,
                    &r.nome,
                    FontId::proportional(22.0 * s),
                    Color32::from_rgb(236, 232, 225),
                );
            }
        }
        // legenda (falas fora do diálogo)
        if let Some((quem, texto, f)) = &info.legenda {
            let t = if quem.is_empty() {
                texto.clone()
            } else {
                format!("{quem}: {texto}")
            };
            let largura = tela.width() * 0.62;
            let linhas: Vec<String> = p
                .layout(t, FontId::proportional(30.0 * s), Color32::WHITE, largura)
                .rows
                .iter()
                .map(|l| l.text())
                .collect();
            caixa_livre(
                &p,
                Pos2::new(tela.center().x, tela.max.y - 170.0 * s),
                Align2::CENTER_BOTTOM,
                &pagina_da_legenda(&linhas, *f),
                (30.0 * s, Color32::WHITE, tela.width() * 0.8),
                (Color32::from_rgba_unmultiplied(0, 0, 0, 170), None),
                &info.ocupado,
                s,
            );
        }
        // carregando
        if let Some(t) = &info.carregando {
            p.rect_filled(tela, 0.0, Color32::from_rgba_unmultiplied(5, 7, 11, 235));
            p.text(
                tela.center(),
                Align2::CENTER_CENTER,
                t,
                FontId::proportional(44.0 * s),
                Color32::from_rgb(246, 235, 218),
            );
        }
        if let Some(e) = &self.erro {
            p.rect_filled(tela, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 170));
            caixa_texto(
                &p,
                tela.center(),
                Align2::CENTER_CENTER,
                &format!("{e}\n\nEnter, Esc ou clique fecha"),
                (28.0 * s).max(13.0),
                Color32::from_rgb(255, 225, 215),
                tela.width() * 0.7,
                Color32::from_rgb(38, 14, 16),
                Some(Nivel::Erro.cor()),
                s,
            );
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn avisos_descem_e_o_retrato_sobe_ate_o_lugar_livre() {
        let r =
            |x: f32, y: f32, l: f32, a: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::new(l, a));
        let relogio = r(900.0, 20.0, 120.0, 60.0);
        let barra = r(700.0, 95.0, 500.0, 30.0);
        let aviso = r(800.0, 24.0, 300.0, 50.0);
        let a = sem_cobrir(aviso, &[relogio, barra], true, 10.0, 420.0);
        assert_eq!(a.min.y, 135.0);
        // nada no caminho: fica no lugar dele
        assert_eq!(
            sem_cobrir(aviso, &[r(0.0, 0.0, 200.0, 200.0)], true, 10.0, 420.0),
            aviso
        );
        let minimapa = r(40.0, 780.0, 260.0, 260.0);
        let rosto = r(40.0, 568.0, 140.0, 230.0);
        let x = sem_cobrir(rosto, &[minimapa], false, 16.0, 420.0);
        assert_eq!(x.max.y, 764.0);
        // tela tomada: não some para fora dela
        assert_eq!(
            sem_cobrir(aviso, &[r(0.0, 0.0, 1920.0, 1080.0)], true, 10.0, 420.0),
            aviso
        );
    }

    #[test]
    fn legenda_longa_passa_em_paginas_sem_perder_texto() {
        let l: Vec<String> = ["um dois ", "tres quatro ", "cinco"]
            .map(String::from)
            .into();
        assert_eq!(pagina_da_legenda(&l, 0.0), "um dois\ntres quatro");
        assert_eq!(pagina_da_legenda(&l, 0.95), "cinco");
        assert_eq!(pagina_da_legenda(&l, 1.0), "cinco");
        assert_eq!(pagina_da_legenda(&l[..1], 0.5), "um dois");
        assert_eq!(pagina_da_legenda(&[], 0.5), "");
    }

    #[test]
    fn boca_sem_audio_nao_grita_e_para_na_pontuacao() {
        let t = "Preciso achar os cristais. Vamos, depressa!";
        let v: Vec<f32> = (0..400)
            .map(|i| boca_pelo_texto(t, i as f32 / 400.0))
            .collect();
        assert!(v.iter().all(|x| (0.0..=BOCA_SEM_AUDIO).contains(x)));
        assert!(v.iter().any(|x| *x > 0.2));
        // fecha no ponto do meio e no fim, sem saltos
        assert!(v[200..300].contains(&0.0) && v[399] == 0.0);
        assert!(v.windows(2).all(|p| (p[0] - p[1]).abs() < 0.12));
        assert_eq!(boca_pelo_texto("...", 0.5), 0.0);
        assert_eq!(boca_pelo_texto("", 0.5), 0.0);
    }
}
