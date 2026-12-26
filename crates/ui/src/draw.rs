//! Lista de desenho genérica ([`UiDrawList`]: retângulos, textos e imagens em pixels) gerada a
//! partir do layout, para backends que não usam egui (e usada pelo próprio backend egui).

use crate::format::{Ajuste, AlinhamentoTexto, Fonte, FormaMira};
use crate::layout::{Caixa, Conteudo, MarcaTela, Retangulo, UiLayout};
use crate::text::{MedidorTexto, tamanho_que_cabe};
use crate::theme::Cor;
use crate::visoes::TipoMarca;
use serde::{Deserialize, Serialize};

/// Alinhamento vertical do texto no retângulo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AlinhamentoVertical {
    /// Topo.
    Topo,
    /// Centro.
    #[default]
    Centro,
    /// Base.
    Base,
}

/// Comando de desenho (pixels, origem no canto superior esquerdo).
#[derive(Clone, Debug, PartialEq)]
pub enum UiDrawCmd {
    /// Retângulo com cantos arredondados e borda interna.
    Retangulo {
        /// Retângulo.
        rect: Retangulo,
        /// Preenchimento.
        cor: Cor,
        /// Raio dos cantos.
        raio: f32,
        /// Espessura da borda (0 = sem borda).
        borda: f32,
        /// Cor da borda.
        cor_borda: Cor,
    },
    /// Texto dentro do retângulo.
    Texto {
        /// Retângulo.
        rect: Retangulo,
        /// Texto.
        texto: String,
        /// Tamanho da fonte, pixels.
        tamanho: f32,
        /// Cor.
        cor: Cor,
        /// Família.
        fonte: Fonte,
        /// Alinhamento horizontal.
        alinhamento: AlinhamentoTexto,
        /// Alinhamento vertical.
        vertical: AlinhamentoVertical,
        /// Quebra linhas na largura do retângulo.
        quebrar: bool,
        /// Contorno das letras (transparente = sem contorno).
        contorno: Cor,
    },
    /// Imagem de arquivo (caminho relativo à pasta `ui/`).
    Imagem {
        /// Retângulo.
        rect: Retangulo,
        /// Caminho.
        caminho: String,
        /// Tinta.
        cor: Cor,
        /// Ajuste.
        ajuste: Ajuste,
    },
    /// Polígono convexo.
    Poligono {
        /// Vértices, em ordem.
        pontos: Vec<(f32, f32)>,
        /// Preenchimento.
        cor: Cor,
        /// Espessura do contorno (0 = sem contorno).
        borda: f32,
        /// Cor do contorno.
        cor_borda: Cor,
    },
}

/// Lista de desenho de um quadro.
#[derive(Clone, Debug, PartialEq)]
pub struct UiDrawList {
    /// Tamanho da tela, pixels.
    pub tamanho: (u32, u32),
    /// Escala (pixels por unidade virtual).
    pub escala: f32,
    /// Comandos, de trás para a frente.
    pub comandos: Vec<UiDrawCmd>,
}

/// Contorno de um texto solto sobre a cena: escuro, ou claro se o texto for escuro. Sem ele, o
/// texto claro some contra o céu.
fn contorno_de(texto: Cor) -> Cor {
    let [r, g, b, a] = texto.0;
    let a = (a as u16 * 215 / 255) as u8;
    if r.max(g).max(b) < 90 {
        Cor::rgba(255, 255, 255, a)
    } else {
        Cor::rgba(5, 7, 11, a)
    }
}

fn contem(fora: &Retangulo, dentro: &Retangulo) -> bool {
    dentro.x >= fora.x - 1.0
        && dentro.y >= fora.y - 1.0
        && dentro.direita() <= fora.direita() + 1.0
        && dentro.base() <= fora.base() + 1.0
}

struct G<'a> {
    s: f32,
    /// Contorno dos próximos textos.
    contorno: Cor,
    med: &'a dyn MedidorTexto,
    out: &'a mut Vec<UiDrawCmd>,
}

impl G<'_> {
    fn ret(&mut self, rect: Retangulo, cor: Cor, raio: f32, borda: f32, cor_borda: Cor) {
        if cor.invisivel() && (borda <= 0.0 || cor_borda.invisivel()) {
            return;
        }
        self.out.push(UiDrawCmd::Retangulo {
            rect,
            cor,
            raio,
            borda,
            cor_borda,
        });
    }

    fn txt(
        &mut self,
        rect: Retangulo,
        texto: &str,
        tamanho: f32,
        cor: Cor,
        fonte: Fonte,
        al: AlinhamentoTexto,
        v: AlinhamentoVertical,
        quebrar: bool,
    ) {
        if texto.is_empty() {
            return;
        }
        // texto que não cabe no retângulo encolhe (nunca é cortado)
        let tamanho = tamanho_que_cabe(self.med, texto, tamanho, fonte, rect.w, rect.h, quebrar);
        self.out.push(UiDrawCmd::Texto {
            rect,
            texto: texto.to_string(),
            tamanho,
            cor,
            fonte,
            alinhamento: al,
            vertical: v,
            quebrar,
            contorno: self.contorno,
        });
    }

    /// Imagem de um item ou, sem ela, a inicial do nome sobre uma cor tirada dele.
    fn icone(&mut self, ic: Retangulo, nome: &str, icone: &str, fonte: Fonte) {
        if icone.is_empty() {
            let mut h: u32 = 2166136261;
            for b in nome.bytes() {
                h = (h ^ b as u32).wrapping_mul(16777619);
            }
            let cor = Cor::rgba(
                70 + (h % 120) as u8,
                70 + ((h >> 8) % 120) as u8,
                70 + ((h >> 16) % 120) as u8,
                255,
            );
            self.ret(ic, cor, 6.0 * self.s, 0.0, Cor::TRANSPARENTE);
            let ini: String = nome
                .chars()
                .next()
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            self.txt(
                ic,
                &ini,
                ic.h.min(ic.w) * 0.55,
                Cor::BRANCO,
                fonte,
                AlinhamentoTexto::Centro,
                AlinhamentoVertical::Centro,
                false,
            );
        } else {
            self.out.push(UiDrawCmd::Imagem {
                rect: ic,
                caminho: icone.to_string(),
                cor: Cor::BRANCO,
                ajuste: Ajuste::Conter,
            });
        }
    }

    /// Marca do minimapa centrada em (x, y).
    fn marca(&mut self, m: &MarcaTela, x: f32, y: f32, tamanho: f32) {
        let t = tamanho * 0.5;
        let contorno = Cor::rgba(0, 0, 0, 170);
        let fio = 1.5 * self.s;
        match m.tipo {
            // objetivo: losango maior; inimigo: triângulo; item e loja: quadrado; resto: círculo
            TipoMarca::Objetivo => {
                let t = t * 1.3;
                self.out.push(UiDrawCmd::Poligono {
                    pontos: vec![(x, y - t), (x + t, y), (x, y + t), (x - t, y)],
                    cor: m.cor,
                    borda: fio,
                    cor_borda: contorno,
                });
            }
            TipoMarca::Inimigo => self.out.push(UiDrawCmd::Poligono {
                pontos: vec![(x, y - t), (x + t, y + t * 0.8), (x - t, y + t * 0.8)],
                cor: m.cor,
                borda: fio,
                cor_borda: contorno,
            }),
            TipoMarca::Item | TipoMarca::Loja => {
                let t = if m.tipo == TipoMarca::Item {
                    t * 0.7
                } else {
                    t
                };
                let r = Retangulo::new(x - t, y - t, 2.0 * t, 2.0 * t);
                self.ret(r, m.cor, 2.0 * self.s, fio, contorno);
            }
            TipoMarca::Ponto | TipoMarca::Aliado | TipoMarca::Veiculo => {
                let r = Retangulo::new(x - t, y - t, 2.0 * t, 2.0 * t);
                self.ret(r, m.cor, t, fio, contorno);
            }
        }
    }

    /// Seta do jogador centrada em (x, y), `angulo` no sentido horário a partir do alto. São
    /// dois triângulos porque o desenho só aceita polígonos convexos.
    fn seta(&mut self, x: f32, y: f32, tamanho: f32, angulo: f32, cor: Cor) {
        let (sen, cos) = angulo.sin_cos();
        let p = |px: f32, py: f32| {
            let (px, py) = (px * tamanho, py * tamanho);
            (x + px * cos - py * sen, y + px * sen + py * cos)
        };
        for lado in [-1.0, 1.0] {
            self.out.push(UiDrawCmd::Poligono {
                pontos: vec![p(0.0, -0.75), p(0.55 * lado, 0.6), p(0.0, 0.3)],
                cor,
                borda: 0.0,
                cor_borda: Cor::TRANSPARENTE,
            });
        }
    }

    /// `solto`: texto do HUD direto sobre a cena, que ganha contorno.
    fn caixa(&mut self, c: &Caixa, foco: bool, solto: bool) {
        let e = &c.estilo;
        let s = self.s;
        let raio = e.raio * s;
        let borda = e.borda * s;
        let fonte_px = e.tamanho_fonte * s;
        let r = c.rect;
        let ri = c.interno;
        // fundo de elementos focáveis "de linha" (sliders etc.): realce suave com borda forte
        let fundo_linha = |g: &mut G, foco: bool| {
            let bg = if foco {
                e.cor_fundo.misturar(e.cor_foco, 0.22)
            } else {
                e.cor_fundo
            };
            let (b, cb) = if foco {
                ((3.0 * s).max(borda), e.cor_foco)
            } else {
                (borda, e.cor_borda)
            };
            g.ret(r, bg, raio, b, cb);
        };
        match &c.conteudo {
            Conteudo::Fundo { cor } => self.ret(r, *cor, raio, borda, e.cor_borda),
            Conteudo::Texto {
                texto,
                tamanho,
                alinhamento,
                quebrar,
                cor,
            } => {
                let v = if *quebrar {
                    AlinhamentoVertical::Topo
                } else {
                    AlinhamentoVertical::Centro
                };
                if solto {
                    self.contorno = contorno_de(*cor);
                }
                self.txt(
                    ri,
                    texto,
                    *tamanho,
                    *cor,
                    e.fonte,
                    *alinhamento,
                    v,
                    *quebrar,
                );
                self.contorno = Cor::TRANSPARENTE;
            }
            Conteudo::Botao {
                texto,
                icone,
                alinhamento,
                selecionado,
                desabilitado,
            } => {
                let (bg, mut tc, cb) = if foco {
                    (e.cor_foco, e.cor_texto_foco, e.cor_foco)
                } else if *selecionado {
                    (
                        e.cor_fundo.misturar(e.cor_destaque, 0.25),
                        e.cor_texto,
                        e.cor_destaque,
                    )
                } else {
                    (e.cor_fundo, e.cor_texto, e.cor_borda)
                };
                if *desabilitado {
                    tc = tc.com_alfa(0.4);
                }
                self.ret(r, bg, raio, borda, cb);
                if *selecionado {
                    // o traço de baixo continua visível quando a aba escolhida tem o foco
                    let h = 5.0 * s;
                    let cor = if foco {
                        e.cor_texto_foco
                    } else {
                        e.cor_destaque
                    };
                    self.ret(
                        Retangulo::new(r.x + r.w * 0.2, r.base() - h - 3.0 * s, r.w * 0.6, h),
                        cor,
                        h * 0.5,
                        0.0,
                        Cor::TRANSPARENTE,
                    );
                }
                let mut tr = ri;
                if !icone.is_empty() {
                    let lado = ri.h;
                    self.out.push(UiDrawCmd::Imagem {
                        rect: Retangulo::new(ri.x, ri.y, lado, lado),
                        caminho: icone.clone(),
                        cor: Cor::BRANCO,
                        ajuste: Ajuste::Conter,
                    });
                    tr = Retangulo::new(
                        ri.x + lado + 8.0 * s,
                        ri.y,
                        (ri.w - lado - 8.0 * s).max(0.0),
                        ri.h,
                    );
                }
                self.txt(
                    tr,
                    texto,
                    fonte_px,
                    tc,
                    e.fonte,
                    *alinhamento,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Barra { fracao, texto, cor } => {
                self.ret(r, e.cor_fundo, raio, 0.0, Cor::TRANSPARENTE);
                if *fracao > 0.0 {
                    let w = (r.w * fracao).max(raio.min(r.w));
                    self.ret(
                        Retangulo::new(r.x, r.y, w, r.h),
                        *cor,
                        raio,
                        0.0,
                        Cor::TRANSPARENTE,
                    );
                }
                self.ret(r, Cor::TRANSPARENTE, raio, borda, e.cor_borda);
                self.txt(
                    r,
                    texto,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Centro,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Imagem {
                caminho,
                cor,
                ajuste,
            } => self.out.push(UiDrawCmd::Imagem {
                rect: r,
                caminho: caminho.clone(),
                cor: *cor,
                ajuste: *ajuste,
            }),
            Conteudo::Slider {
                rotulo,
                fracao,
                texto_valor,
            } => {
                fundo_linha(self, foco);
                let rot = Retangulo::new(ri.x, ri.y, ri.w * 0.43, ri.h);
                self.txt(
                    rot,
                    rotulo,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                let tx = ri.x + ri.w * 0.45;
                let tw = ri.w * 0.37;
                let th = (ri.h * 0.18).max(4.0 * s);
                let ty = ri.y + (ri.h - th) * 0.5;
                self.ret(
                    Retangulo::new(tx, ty, tw, th),
                    Cor::rgba(0, 0, 0, 140),
                    th * 0.5,
                    0.0,
                    Cor::TRANSPARENTE,
                );
                self.ret(
                    Retangulo::new(tx, ty, tw * fracao, th),
                    e.cor_destaque,
                    th * 0.5,
                    0.0,
                    Cor::TRANSPARENTE,
                );
                let k = (ri.h * 0.62).max(8.0 * s);
                let kx = tx + tw * fracao - k * 0.5;
                let kc = if foco { e.cor_foco } else { e.cor_texto };
                self.ret(
                    Retangulo::new(kx, ri.y + (ri.h - k) * 0.5, k, k),
                    kc,
                    k * 0.5,
                    2.0 * s,
                    Cor::rgba(0, 0, 0, 160),
                );
                let vr = Retangulo::new(
                    tx + tw + 12.0 * s,
                    ri.y,
                    (ri.direita() - tx - tw - 12.0 * s).max(0.0),
                    ri.h,
                );
                self.txt(
                    vr,
                    texto_valor,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Direita,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Alternador {
                rotulo,
                ligado,
                texto,
            } => {
                fundo_linha(self, foco);
                let rot = Retangulo::new(ri.x, ri.y, ri.w * 0.6, ri.h);
                self.txt(
                    rot,
                    rotulo,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                let ph = ri.h * 0.6;
                let pw = ph * 2.0;
                let px = ri.direita() - pw;
                let py = ri.y + (ri.h - ph) * 0.5;
                let fundo = if *ligado {
                    e.cor_destaque
                } else {
                    Cor::rgba(70, 76, 88, 255)
                };
                self.ret(
                    Retangulo::new(px, py, pw, ph),
                    fundo,
                    ph * 0.5,
                    0.0,
                    Cor::TRANSPARENTE,
                );
                let k = ph - 6.0 * s;
                let kx = if *ligado {
                    px + pw - k - 3.0 * s
                } else {
                    px + 3.0 * s
                };
                self.ret(
                    Retangulo::new(kx, py + 3.0 * s, k, k),
                    Cor::rgba(245, 245, 245, 255),
                    k * 0.5,
                    0.0,
                    Cor::TRANSPARENTE,
                );
                let tr = Retangulo::new(
                    ri.x + ri.w * 0.6,
                    ri.y,
                    (px - ri.x - ri.w * 0.6 - 16.0 * s).max(0.0),
                    ri.h,
                );
                self.txt(
                    tr,
                    texto,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Direita,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Seletor { rotulo, valor } => {
                fundo_linha(self, foco);
                let rot = Retangulo::new(ri.x, ri.y, ri.w * 0.45, ri.h);
                self.txt(
                    rot,
                    rotulo,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                let vr = Retangulo::new(ri.x + ri.w * 0.5, ri.y, ri.w * 0.5, ri.h);
                let seta = if foco {
                    e.cor_foco
                } else {
                    e.cor_texto.com_alfa(0.6)
                };
                self.txt(
                    vr,
                    "<",
                    fonte_px,
                    seta,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                self.txt(
                    vr,
                    ">",
                    fonte_px,
                    seta,
                    e.fonte,
                    AlinhamentoTexto::Direita,
                    AlinhamentoVertical::Centro,
                    false,
                );
                // o valor fica entre as setas (nome comprido encolhe em vez de passar por cima)
                let folga = (fonte_px * 0.9).min(vr.w * 0.25);
                let meio = Retangulo::new(vr.x + folga, vr.y, vr.w - 2.0 * folga, vr.h);
                self.txt(
                    meio,
                    valor,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Centro,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Controle {
                rotulo,
                binding,
                capturando,
                conflito,
            } => {
                fundo_linha(self, foco);
                // com conflito, o rótulo sobe e o aviso fica embaixo dele
                let rot = if conflito.is_some() {
                    Retangulo::new(ri.x, r.y + 2.0 * s, ri.w * 0.62, r.h * 0.56)
                } else {
                    Retangulo::new(ri.x, ri.y, ri.w * 0.62, ri.h)
                };
                self.txt(
                    rot,
                    rotulo,
                    fonte_px,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                let kw = ri.w * 0.3;
                let kr = Retangulo::new(ri.direita() - kw, ri.y + ri.h * 0.1, kw, ri.h * 0.8);
                let (bg, bc, t) = if *capturando {
                    (
                        e.cor_destaque.com_alfa(0.25),
                        e.cor_destaque,
                        "pressione...".to_string(),
                    )
                } else {
                    (Cor::rgba(0, 0, 0, 110), e.cor_borda, binding.clone())
                };
                self.ret(kr, bg, 6.0 * s, 2.0 * s, bc);
                self.txt(
                    kr,
                    &t,
                    fonte_px * 0.9,
                    e.cor_texto,
                    e.fonte,
                    AlinhamentoTexto::Centro,
                    AlinhamentoVertical::Centro,
                    false,
                );
                if let Some(cf) = conflito {
                    let cr = Retangulo::new(ri.x, r.y + r.h * 0.54, ri.w * 0.66, r.h * 0.42);
                    self.txt(
                        cr,
                        &format!("Conflito: {cf}"),
                        fonte_px * 0.58,
                        Cor::rgba(242, 193, 78, 255),
                        e.fonte,
                        AlinhamentoTexto::Esquerda,
                        AlinhamentoVertical::Centro,
                        false,
                    );
                }
            }
            Conteudo::Item {
                nome,
                quantidade,
                icone,
                mostrar_quantidade,
            } => {
                let (bg, tc, cb) = if foco {
                    (e.cor_foco, e.cor_texto_foco, e.cor_foco)
                } else {
                    (e.cor_fundo, e.cor_texto, e.cor_borda)
                };
                self.ret(r, bg, raio, borda, cb);
                let grade = ri.w < ri.h * 2.5;
                let nome_px = fonte_px * 0.7;
                let lado = if grade {
                    (ri.h - nome_px * 1.35).min(ri.w).max(1.0)
                } else {
                    ri.h.min(ri.w)
                };
                let ic = if grade {
                    Retangulo::new(ri.x + (ri.w - lado) * 0.5, ri.y, lado, lado)
                } else {
                    Retangulo::new(ri.x, ri.y, lado, lado)
                };
                self.icone(ic, nome, icone, e.fonte);
                if grade {
                    // célula de grade: nome embaixo, quantidade no canto
                    let nr =
                        Retangulo::new(ri.x - 4.0 * s, ri.y + lado, ri.w + 8.0 * s, ri.h - lado);
                    self.txt(
                        nr,
                        nome,
                        nome_px,
                        tc,
                        e.fonte,
                        AlinhamentoTexto::Centro,
                        AlinhamentoVertical::Centro,
                        false,
                    );
                    if *mostrar_quantidade && *quantidade > 1 {
                        let qr = Retangulo::new(ri.x, ri.y, ri.w, fonte_px * 1.2);
                        self.txt(
                            qr,
                            &format!("×{quantidade}"),
                            fonte_px * 0.8,
                            tc,
                            e.fonte,
                            AlinhamentoTexto::Direita,
                            AlinhamentoVertical::Topo,
                            false,
                        );
                    }
                } else {
                    let tr = Retangulo::new(
                        ri.x + lado + 12.0 * s,
                        ri.y,
                        (ri.w - lado - 12.0 * s).max(0.0),
                        ri.h,
                    );
                    self.txt(
                        tr,
                        nome,
                        fonte_px,
                        tc,
                        e.fonte,
                        AlinhamentoTexto::Esquerda,
                        AlinhamentoVertical::Centro,
                        false,
                    );
                    if *mostrar_quantidade {
                        self.txt(
                            tr,
                            &format!("×{quantidade}"),
                            fonte_px,
                            tc,
                            e.fonte,
                            AlinhamentoTexto::Direita,
                            AlinhamentoVertical::Centro,
                            false,
                        );
                    }
                }
            }
            Conteudo::Linha {
                titulo,
                detalhe,
                direita,
                barra,
                icone,
                destaque,
                apagada,
            } => {
                let (bg, tc, cb) = if foco {
                    (e.cor_foco, e.cor_texto_foco, e.cor_foco)
                } else if *destaque {
                    (
                        e.cor_fundo.misturar(e.cor_destaque, 0.28),
                        e.cor_texto,
                        e.cor_destaque,
                    )
                } else {
                    (e.cor_fundo, e.cor_texto, e.cor_borda)
                };
                let tc = if *apagada { tc.com_alfa(0.5) } else { tc };
                self.ret(r, bg, raio, 0.0, Cor::TRANSPARENTE);
                if let Some((f, cor)) = barra
                    && *f > 0.0
                {
                    let w = (r.w * f).max(raio.min(r.w));
                    self.ret(
                        Retangulo::new(r.x, r.y, w, r.h),
                        cor.com_alfa(0.65),
                        raio,
                        0.0,
                        Cor::TRANSPARENTE,
                    );
                }
                self.ret(r, Cor::TRANSPARENTE, raio, borda, cb);
                let mut x = ri.x;
                if let Some((nome, img)) = icone {
                    let lado = ri.h.min(ri.w);
                    self.icone(Retangulo::new(x, ri.y, lado, lado), nome, img, e.fonte);
                    x += lado + 14.0 * s;
                }
                let w = (ri.direita() - x).max(0.0);
                let wd = if direita.is_empty() {
                    0.0
                } else {
                    // o texto da direita ocupa o que precisa, até 45 % da linha
                    let (m, _) = self.med.medir(direita, fonte_px, e.fonte, None);
                    (m + 2.0 * s).min(w * 0.45)
                };
                let we = (w - wd - if wd > 0.0 { 14.0 * s } else { 0.0 }).max(0.0);
                let ht = if detalhe.is_empty() {
                    ri.h
                } else {
                    ri.h * 0.56
                };
                self.txt(
                    Retangulo::new(x, ri.y, we, ht),
                    titulo,
                    fonte_px,
                    tc,
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                self.txt(
                    Retangulo::new(x, ri.y + ht, we, ri.h - ht),
                    detalhe,
                    fonte_px * 0.7,
                    tc.com_alfa(0.8),
                    e.fonte,
                    AlinhamentoTexto::Esquerda,
                    AlinhamentoVertical::Centro,
                    false,
                );
                self.txt(
                    Retangulo::new(ri.direita() - wd, ri.y, wd, ri.h),
                    direita,
                    fonte_px,
                    tc,
                    e.fonte,
                    AlinhamentoTexto::Direita,
                    AlinhamentoVertical::Centro,
                    false,
                );
            }
            Conteudo::Minimapa {
                redondo,
                seta,
                tamanho_marca,
                marcas,
            } => {
                let raio_mapa = if *redondo { r.w.min(r.h) * 0.5 } else { raio };
                let (cx, cy) = r.centro();
                let (mx, my) = if *redondo {
                    (raio_mapa, raio_mapa)
                } else {
                    (r.w * 0.5, r.h * 0.5)
                };
                let quadro = Retangulo::new(cx - mx, cy - my, 2.0 * mx, 2.0 * my);
                self.ret(quadro, e.cor_fundo, raio_mapa, borda, e.cor_borda);
                // as marcas da borda ficam inteiras dentro do mapa
                let folga = tamanho_marca * 0.7 + borda;
                for m in marcas {
                    let x = cx + m.pos.0 * (mx - folga).max(0.0);
                    let y = cy + m.pos.1 * (my - folga).max(0.0);
                    self.marca(m, x, y, *tamanho_marca);
                }
                self.seta(cx, cy, tamanho_marca * 1.4, *seta, e.cor_destaque);
            }
            Conteudo::Icone {
                nome,
                icone,
                quantidade,
            } => {
                self.ret(r, e.cor_fundo, raio, borda, e.cor_borda);
                let lado = ri.w.min(ri.h);
                let (cx, cy) = ri.centro();
                let quadro = Retangulo::new(cx - lado * 0.5, cy - lado * 0.5, lado, lado);
                if !nome.is_empty() || !icone.is_empty() {
                    self.icone(quadro, nome, icone, e.fonte);
                }
                if let Some(q) = quantidade {
                    let qr = Retangulo::new(ri.x, ri.base() - fonte_px, ri.w, fonte_px);
                    self.txt(
                        qr,
                        &format!("×{q}"),
                        fonte_px * 0.85,
                        e.cor_texto,
                        e.fonte,
                        AlinhamentoTexto::Direita,
                        AlinhamentoVertical::Centro,
                        false,
                    );
                }
            }
            Conteudo::Mira {
                forma,
                cor,
                abertura,
                comprimento,
                espessura,
            } => {
                let (cx, cy) = r.centro();
                let e2 = espessura * 0.5;
                if *forma == FormaMira::Cruz {
                    for (x, y, w, h) in [
                        (
                            cx - e2,
                            cy - abertura - comprimento,
                            *espessura,
                            *comprimento,
                        ),
                        (cx - e2, cy + abertura, *espessura, *comprimento),
                        (
                            cx - abertura - comprimento,
                            cy - e2,
                            *comprimento,
                            *espessura,
                        ),
                        (cx + abertura, cy - e2, *comprimento, *espessura),
                    ] {
                        let t = Retangulo::new(x, y, w, h);
                        self.ret(t, *cor, 0.0, 0.0, Cor::TRANSPARENTE);
                    }
                }
                if *forma == FormaMira::Circulo {
                    let c = Retangulo::new(
                        cx - abertura,
                        cy - abertura,
                        2.0 * abertura,
                        2.0 * abertura,
                    );
                    self.ret(c, Cor::TRANSPARENTE, *abertura, *espessura, *cor);
                }
                let ponto = Retangulo::new(cx - e2, cy - e2, *espessura, *espessura);
                self.ret(ponto, *cor, e2, 0.0, Cor::TRANSPARENTE);
            }
        }
    }
}

/// Gera a lista de desenho do layout; `focos[i]` é a chave com foco da tela `i` (só a tela
/// interativa tem). Telas (fora o HUD) cobertas por um `Menu` não são desenhadas. `med` mede os
/// textos para que caibam nos seus retângulos (o tamanho da fonte diminui em vez de cortar).
pub(crate) fn gerar(
    lay: &UiLayout,
    focos: &[Option<String>],
    med: &dyn MedidorTexto,
) -> UiDrawList {
    let mut comandos = Vec::new();
    {
        let mut g = G {
            s: lay.escala,
            contorno: Cor::TRANSPARENTE,
            med,
            out: &mut comandos,
        };
        for (i, t) in lay.telas.iter().enumerate() {
            let coberta = t.tipo != crate::format::TipoTela::Hud
                && lay.telas[i + 1..]
                    .iter()
                    .any(|o| o.tipo == crate::format::TipoTela::Menu);
            if coberta {
                continue;
            }
            if let Some(f) = t.fundo {
                g.ret(
                    Retangulo::new(0.0, 0.0, lay.tamanho.0 as f32, lay.tamanho.1 as f32),
                    f,
                    0.0,
                    0.0,
                    Cor::TRANSPARENTE,
                );
            }
            let foco = focos.get(i).cloned().flatten();
            // sobre uma caixa escura o texto já se lê, e o contorno só emendaria as letras miúdas
            let mut fundos: Vec<Retangulo> = Vec::new();
            for c in t.caixas.iter().filter(|c| !c.oculta) {
                let tem_foco =
                    c.comportamento.is_some() && foco.as_deref() == Some(c.chave.as_str());
                if let Conteudo::Fundo { cor } = &c.conteudo
                    && cor.0[3] >= 96
                {
                    fundos.push(c.rect);
                }
                let solto = t.tipo == crate::format::TipoTela::Hud
                    && !fundos.iter().any(|f| contem(f, &c.rect));
                g.caixa(c, tem_foco, solto);
            }
        }
    }
    UiDrawList {
        tamanho: lay.tamanho,
        escala: lay.escala,
        comandos,
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::data::UiDadosMemoria;
    use crate::runtime::UiRuntime;
    use crate::text::MedidorAproximado;
    use crate::visoes::{MarcaMapa, MinimapaUi};

    fn desenhar(raiz: &str, foco: bool, d: &UiDadosMemoria) -> Vec<UiDrawCmd> {
        let mut rt = UiRuntime::com_medidor(Box::new(MedidorAproximado));
        let texto = format!("(version: 1, telas: [(id: \"t\", raiz: {raiz})])");
        if let Err(e) = rt.carregar_texto("t.ui.ron", &texto) {
            panic!("documento de teste rejeitado: {e:?}");
        }
        assert!(rt.abrir("t").is_ok());
        if !foco {
            rt.definir_foco("a");
        }
        rt.desenhar((1920, 1080), d).comandos
    }

    #[test]
    fn foco_muda_o_desenho_de_todo_elemento_interativo() {
        let d = UiDadosMemoria::new();
        for w in [
            r#"Botao((id: "b", texto: "B"))"#,
            r#"Botao((id: "b", texto: "B", selecionado: "1 == 1"))"#,
            r#"Slider((id: "b", ligacao: Sensibilidade, maximo: 2))"#,
            r#"Alternador((id: "b", ligacao: TelaCheia))"#,
            r#"Seletor((id: "b", ligacao: Qualidade))"#,
            r#"SeletorDeControle((id: "b", acao: "pular"))"#,
        ] {
            let raiz = format!("Coluna((filhos: [{w}, Botao((id: \"a\", texto: \"A\"))]))");
            assert_ne!(desenhar(&raiz, true, &d), desenhar(&raiz, false, &d), "{w}");
        }
    }

    #[test]
    fn texto_do_hud_tem_contorno_e_o_dos_menus_nao() {
        let contornos = |tipo: &str, cor: &str| -> Vec<Cor> {
            let mut rt = UiRuntime::com_medidor(Box::new(MedidorAproximado));
            let texto = format!(
                r##"(version: 1, tema: (estilos: {{"x": (cor_texto: "{cor}")}}), telas: [(id: "t", tipo: {tipo}, raiz: Texto((texto: "Cristais 0/4", estilo: "x")))])"##
            );
            assert!(rt.carregar_texto("t.ui.ron", &texto).is_ok(), "{texto}");
            assert!(rt.substituir_pilha(&["t"]).is_ok());
            rt.desenhar((1280, 720), &UiDadosMemoria::new())
                .comandos
                .iter()
                .filter_map(|c| match c {
                    UiDrawCmd::Texto { contorno, .. } => Some(*contorno),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(contornos("Hud", "#ECE8E1"), [Cor::rgba(5, 7, 11, 215)]);
        assert_eq!(contornos("Hud", "#101010"), [Cor::rgba(255, 255, 255, 215)]);
        assert_eq!(contornos("Menu", "#ECE8E1"), [Cor::TRANSPARENTE]);
    }

    #[test]
    fn texto_do_hud_sobre_caixa_nao_tem_contorno() {
        let texto = r##"(version: 1, tema: (estilos: {
            "escura": (cor_fundo: "#000000C8"), "clara": (cor_fundo: "#00000010"),
        }), telas: [(id: "t", tipo: Hud, raiz: Coluna((filhos: [
            Texto((texto: "solto")),
            Painel((estilo: "escura", filhos: [Texto((texto: "na caixa"))])),
            Painel((estilo: "clara", filhos: [Texto((texto: "quase sem caixa"))])),
        ])))])"##;
        let mut rt = UiRuntime::com_medidor(Box::new(MedidorAproximado));
        if let Err(e) = rt.carregar_texto("t.ui.ron", texto) {
            panic!("{e:?}");
        }
        assert!(rt.substituir_pilha(&["t"]).is_ok());
        for c in rt.desenhar((1280, 720), &UiDadosMemoria::new()).comandos {
            if let UiDrawCmd::Texto {
                texto, contorno, ..
            } = c
            {
                assert_eq!(contorno.invisivel(), texto == "na caixa", "{texto}");
            }
        }
    }

    #[test]
    fn minimapa_desenha_dentro_do_quadro() {
        let mut d = UiDadosMemoria::new();
        d.minimapa = Some(MinimapaUi {
            alcance: 10.0,
            marcas: vec![MarcaMapa {
                posicao: (300.0, 0.0),
                tipo: TipoMarca::Objetivo,
                cor: String::new(),
            }],
            ..Default::default()
        });
        let cmds = desenhar(
            r#"Minimapa((ancora: Centro, largura: Fixo(200), altura: Fixo(200)))"#,
            true,
            &d,
        );
        let poligonos: Vec<&Vec<(f32, f32)>> = cmds
            .iter()
            .filter_map(|c| match c {
                UiDrawCmd::Poligono { pontos, .. } => Some(pontos),
                _ => None,
            })
            .collect();
        // o losango do objetivo e as duas metades da seta
        assert_eq!(poligonos.len(), 3);
        for (x, y) in poligonos.into_iter().flatten() {
            assert!((860.0..=1060.0).contains(x) && (440.0..=640.0).contains(y));
        }
    }

    #[test]
    fn mira_em_cruz_tem_quatro_tracos_e_um_ponto() {
        let d = UiDadosMemoria::new();
        let cmds = desenhar("Mira((ancora: Centro))", true, &d);
        assert_eq!(cmds.len(), 5);
    }
}
