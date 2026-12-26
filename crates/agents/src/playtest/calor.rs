//! Mapas de calor 2D sobre o mundo (mortes, posições paradas, caminhos usados) e a gravação em
//! PNG com o chão navegável de fundo.
//!
//! A grade cobre o plano do chão: X × Z em 3D (a primeira linha da imagem é o Z menor, o
//! "norte", para onde `andar` com eixo y positivo leva) e X × Y em 2D (a primeira linha é o Y
//! maior).

use nav::{AgentProfile, NavWorld};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Dim, Vec3};
use std::path::Path;

/// Grade de calor sobre o plano do chão.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapaCalor {
    /// Canto mínimo do plano (x, z em 3D; x, y em 2D), m.
    pub origem: [f32; 2],
    /// Lado da célula, m.
    pub celula: f32,
    /// Colunas (eixo X).
    pub largura: usize,
    /// Linhas (eixo Z em 3D, Y em 2D).
    pub altura: usize,
    /// 3D (X × Z) ou 2D (X × Y).
    pub tres_d: bool,
    /// Valores por célula (`linha * largura + coluna`, linha 0 = coordenada menor).
    pub valores: Vec<f32>,
    /// Soma de tudo que foi acumulado.
    pub total: f32,
}

/// Célula quente: centro no mundo e valor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PontoQuente {
    /// Centro da célula no plano do chão (a altura fica 0 em 3D; em 2D, Z = 0).
    pub posicao: Vec3,
    /// Valor acumulado.
    pub valor: f32,
}

impl MapaCalor {
    /// Mapa vazio cobrindo a área, com células de `celula` metros (no máximo 1024 por lado).
    pub fn new(area: Aabb, dim: Dim, celula: f32) -> Self {
        let tres_d = dim == Dim::D3;
        let (a0, a1) = if tres_d {
            (area.min.z, area.max.z)
        } else {
            (area.min.y, area.max.y)
        };
        let lx = (area.max.x - area.min.x).max(1.0);
        let ly = (a1 - a0).max(1.0);
        let mut c = celula.max(0.05);
        while (lx / c).ceil() > 1024.0 || (ly / c).ceil() > 1024.0 {
            c *= 2.0;
        }
        let largura = (lx / c).ceil() as usize;
        let altura = (ly / c).ceil() as usize;
        Self {
            origem: [area.min.x, a0],
            celula: c,
            largura,
            altura,
            tres_d,
            valores: vec![0.0; largura * altura],
            total: 0.0,
        }
    }

    fn indice(&self, p: Vec3) -> Option<usize> {
        let v = if self.tres_d { p.z } else { p.y };
        let cx = ((p.x - self.origem[0]) / self.celula).floor();
        let cy = ((v - self.origem[1]) / self.celula).floor();
        if cx < 0.0 || cy < 0.0 || cx >= self.largura as f32 || cy >= self.altura as f32 {
            return None;
        }
        Some(cy as usize * self.largura + cx as usize)
    }

    /// Centro (no plano) da célula `i`.
    fn centro(&self, i: usize) -> Vec3 {
        let cx = (i % self.largura) as f32 + 0.5;
        let cy = (i / self.largura) as f32 + 0.5;
        let x = self.origem[0] + cx * self.celula;
        let v = self.origem[1] + cy * self.celula;
        if self.tres_d {
            Vec3::new(x, 0.0, v)
        } else {
            Vec3::new(x, v, 0.0)
        }
    }

    /// Soma `peso` na célula do ponto (fora da grade é ignorado).
    pub fn somar(&mut self, p: Vec3, peso: f32) {
        if !(peso.is_finite() && p.is_finite()) {
            return;
        }
        if let Some(i) = self.indice(p) {
            self.valores[i] += peso;
            self.total += peso;
        }
    }

    /// Soma outro mapa de mesma grade.
    pub fn juntar(&mut self, o: &MapaCalor) {
        if o.valores.len() == self.valores.len() && o.largura == self.largura {
            for (a, b) in self.valores.iter_mut().zip(&o.valores) {
                *a += *b;
            }
            self.total += o.total;
        }
    }

    /// Maior valor.
    pub fn maximo(&self) -> f32 {
        self.valores.iter().copied().fold(0.0, f32::max)
    }

    /// As `n` células mais quentes (maior valor primeiro; empate pela posição na grade).
    pub fn pontos_quentes(&self, n: usize) -> Vec<PontoQuente> {
        let mut v: Vec<(usize, f32)> = self
            .valores
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, x)| *x > 0.0)
            .collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        v.into_iter()
            .take(n)
            .map(|(i, valor)| PontoQuente {
                posicao: self.centro(i),
                valor,
            })
            .collect()
    }

    /// Janela que cobre as células com valor e as marcas, com `margem` células de folga (a
    /// grade inteira se não houver nada).
    pub fn janela_ativa(&self, marcas: &[Vec3], margem: usize) -> Janela {
        let mut c0 = usize::MAX;
        let mut g0 = usize::MAX;
        let (mut c1, mut g1) = (0usize, 0usize);
        let mut incluir = |i: usize| {
            let (c, g) = (i % self.largura, i / self.largura);
            c0 = c0.min(c);
            g0 = g0.min(g);
            c1 = c1.max(c + 1);
            g1 = g1.max(g + 1);
        };
        for (i, v) in self.valores.iter().enumerate() {
            if *v > 0.0 {
                incluir(i);
            }
        }
        for p in marcas {
            if let Some(i) = self.indice(*p) {
                incluir(i);
            }
        }
        if c0 == usize::MAX {
            return Janela {
                c0: 0,
                c1: self.largura,
                g0: 0,
                g1: self.altura,
            };
        }
        Janela {
            c0: c0.saturating_sub(margem),
            c1: (c1 + margem).min(self.largura),
            g0: g0.saturating_sub(margem),
            g1: (g1 + margem).min(self.altura),
        }
    }

    /// Grava em PNG (ver [`FundoNavegacao`] e [`MapaCalor::para_rgb`]).
    pub fn salvar_png(
        &self,
        caminho: &Path,
        fundo: Option<&FundoNavegacao>,
        marcas: &[(Vec3, [u8; 3])],
        janela: Option<Janela>,
    ) -> Result<(), String> {
        let (l, a, rgb) = self.para_rgb(fundo, marcas, janela);
        escrever_png(caminho, l as u32, a as u32, &rgb)
    }

    /// Imagem RGB (largura, altura, bytes) da janela dada (`None` = a grade inteira): fundo
    /// do chão navegável, calor em escala logarítmica (roxo → vermelho → amarelo → branco) e
    /// marcas (alvos, início).
    pub fn para_rgb(
        &self,
        fundo: Option<&FundoNavegacao>,
        marcas: &[(Vec3, [u8; 3])],
        janela: Option<Janela>,
    ) -> (usize, usize, Vec<u8>) {
        let j = janela.unwrap_or(Janela {
            c0: 0,
            c1: self.largura,
            g0: 0,
            g1: self.altura,
        });
        let (jl, ja) = (
            j.c1.saturating_sub(j.c0).max(1),
            j.g1.saturating_sub(j.g0).max(1),
        );
        let esc = (768 / jl.max(ja)).clamp(2, 24);
        let (lw, lh) = (jl * esc, ja * esc);
        let mut img = vec![0u8; lw * lh * 3];
        let max = self.maximo().max(1e-6);
        // 3D: linha 0 da imagem = Z menor; 2D: linha 0 da imagem = Y maior.
        let linha_de = |g: usize| {
            if self.tres_d { g - j.g0 } else { j.g1 - 1 - g }
        };
        for g in j.g0..j.g1.min(self.altura) {
            let linha = linha_de(g);
            for col in j.c0..j.c1.min(self.largura) {
                let i = g * self.largura + col;
                let base = fundo
                    .and_then(|f| f.celulas.get(i).copied())
                    .unwrap_or(TipoChao::Fora)
                    .cor();
                let v = self.valores[i];
                let cor = if v > 0.0 {
                    let t = ((1.0 + v).ln() / (1.0 + max).ln()).clamp(0.0, 1.0);
                    misturar(base, rampa(t), 0.35 + 0.65 * t)
                } else {
                    base
                };
                let x0 = (col - j.c0) * esc;
                for dy in 0..esc {
                    for dx in 0..esc {
                        let k = ((linha * esc + dy) * lw + x0 + dx) * 3;
                        img[k..k + 3].copy_from_slice(&cor);
                    }
                }
            }
        }
        for (p, cor) in marcas {
            let Some(i) = self.indice(*p) else {
                continue;
            };
            let (col, g) = (i % self.largura, i / self.largura);
            if col < j.c0 || col >= j.c1 || g < j.g0 || g >= j.g1 {
                continue;
            }
            let cx = ((col - j.c0) * esc + esc / 2) as i64;
            let cy = (linha_de(g) * esc + esc / 2) as i64;
            let r = (esc as i64).max(3);
            for dy in -r..=r {
                for dx in -r..=r {
                    let borda = dx.abs() == r || dy.abs() == r;
                    let (x, y) = (cx + dx, cy + dy);
                    if borda && x >= 0 && y >= 0 && (x as usize) < lw && (y as usize) < lh {
                        let k = (y as usize * lw + x as usize) * 3;
                        img[k..k + 3].copy_from_slice(cor);
                    }
                }
            }
        }
        (lw, lh, img)
    }
}

/// Janela retangular da grade de um [`MapaCalor`] (colunas `c0..c1`, linhas `g0..g1`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Janela {
    /// Primeira coluna.
    pub c0: usize,
    /// Coluna depois da última.
    pub c1: usize,
    /// Primeira linha.
    pub g0: usize,
    /// Linha depois da última.
    pub g1: usize,
}

/// Tipo do chão de uma célula do fundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoChao {
    /// Sem chão navegável.
    Fora,
    /// Andável.
    Andavel,
    /// Líquido (raso: andável mais caro).
    Agua,
    /// Bloqueado (obstáculo, encosta, água funda para o perfil).
    Bloqueado,
}

impl TipoChao {
    fn cor(self) -> [u8; 3] {
        match self {
            TipoChao::Fora => [8, 8, 12],
            TipoChao::Andavel => [58, 62, 58],
            TipoChao::Agua => [28, 52, 110],
            TipoChao::Bloqueado => [26, 24, 24],
        }
    }
}

/// Fundo dos mapas: o chão navegável na mesma grade do mapa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FundoNavegacao {
    /// Tipo por célula (mesma ordem de [`MapaCalor::valores`]).
    pub celulas: Vec<TipoChao>,
}

impl FundoNavegacao {
    /// Amostra o campo de navegação no centro de cada célula do mapa.
    pub fn amostrar(mapa: &MapaCalor, nav: &NavWorld, perfil: &AgentProfile, altura: f32) -> Self {
        let mut celulas = Vec::with_capacity(mapa.valores.len());
        for i in 0..mapa.valores.len() {
            let mut p = mapa.centro(i);
            if mapa.tres_d {
                p.y = altura;
            } else {
                p.z = 0.0;
            }
            let t = match nav.celula_em(p) {
                None => TipoChao::Fora,
                Some(c) => {
                    if c.agua > perfil.profundidade_vau && !perfil.nada {
                        TipoChao::Agua
                    } else if nav.custo_em(p, perfil).is_none() {
                        TipoChao::Bloqueado
                    } else if c.agua > 0.0 {
                        TipoChao::Agua
                    } else {
                        TipoChao::Andavel
                    }
                }
            };
            celulas.push(t);
        }
        Self { celulas }
    }
}

fn rampa(t: f32) -> [u8; 3] {
    // roxo escuro → vermelho → laranja → amarelo → branco
    const P: [(f32, [f32; 3]); 5] = [
        (0.0, [70.0, 20.0, 110.0]),
        (0.35, [200.0, 30.0, 40.0]),
        (0.6, [245.0, 120.0, 20.0]),
        (0.85, [250.0, 230.0, 60.0]),
        (1.0, [255.0, 255.0, 255.0]),
    ];
    for w in P.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return [
                (c0[0] + (c1[0] - c0[0]) * f) as u8,
                (c0[1] + (c1[1] - c0[1]) * f) as u8,
                (c0[2] + (c1[2] - c0[2]) * f) as u8,
            ];
        }
    }
    [255, 255, 255]
}

fn misturar(a: [u8; 3], b: [u8; 3], f: f32) -> [u8; 3] {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// Grava uma imagem RGB de 8 bits em PNG.
pub(crate) fn escrever_png(
    caminho: &Path,
    largura: u32,
    altura: u32,
    rgb: &[u8],
) -> Result<(), String> {
    if let Some(p) = caminho.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let arquivo =
        std::fs::File::create(caminho).map_err(|e| format!("{}: {e}", caminho.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(arquivo), largura, altura);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc
        .write_header()
        .map_err(|e| format!("{}: {e}", caminho.display()))?;
    w.write_image_data(rgb)
        .map_err(|e| format!("{}: {e}", caminho.display()))?;
    w.finish()
        .map_err(|e| format!("{}: {e}", caminho.display()))
}
