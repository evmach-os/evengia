//! Peças de construção: tipo, forma (física e visual) e preenchimento por partículas.
//!
//! Cada peça rígida vira um grupo de shape matching (rigidez 1) com as partículas numa retícula
//! regular de passo `2r` dentro da forma. A forma **visual** (dimensões reais da peça: o tijolo
//! de 21 × 10 × 4,5 cm, a telha de 40 × 24 × 1,5 cm) fica registrada em [`VisualPeca`] para o
//! `render` desenhar a malha da peça na pose do grupo; a forma **física** é a retícula (cada
//! dimensão arredondada para múltiplos de `2r`, no mínimo uma partícula), e é ela que encosta
//! nas vizinhas.

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Tipo de peça.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum TipoPeca {
    /// Tijolo cerâmico (ou adobe) assentado em fiadas.
    #[default]
    Tijolo,
    /// Bloco de pedra (aparelhado ou irregular).
    BlocoPedra,
    /// Tábua (vedação, assoalho, forro, telhado de tábuas).
    Tabua,
    /// Viga (baldrame, frechal, linha, terça, cumeeira, longarina, verga, barrote).
    Viga,
    /// Caibro (perna de tesoura, caibro de telhado).
    Caibro,
    /// Ripa (onde as telhas se apoiam).
    Ripa,
    /// Tora (madeira roliça: parede de toras, pilar roliço).
    Tora,
    /// Telha de barro.
    Telha,
    /// Pilar (esteio, poste, montante).
    Pilar,
    /// Prancha (tabuleiro de ponte, degrau, bancada).
    Prancha,
    /// Lona/tecido (cobertura de barraca e tenda): pano deformável, sem grupo rígido.
    Lona,
}

impl TipoPeca {
    /// Nome em português (minúsculo).
    pub fn nome(self) -> &'static str {
        match self {
            TipoPeca::Tijolo => "tijolo",
            TipoPeca::BlocoPedra => "bloco_pedra",
            TipoPeca::Tabua => "tabua",
            TipoPeca::Viga => "viga",
            TipoPeca::Caibro => "caibro",
            TipoPeca::Ripa => "ripa",
            TipoPeca::Tora => "tora",
            TipoPeca::Telha => "telha",
            TipoPeca::Pilar => "pilar",
            TipoPeca::Prancha => "prancha",
            TipoPeca::Lona => "lona",
        }
    }
}

/// Forma de uma peça no referencial dela (centro na origem).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum FormaPeca {
    /// Caixa com meias-dimensões (x, y, z).
    Caixa {
        /// Meias-dimensões, m.
        meia: Vec3,
    },
    /// Cilindro de eixo Y.
    Cilindro {
        /// Raio, m.
        raio: f32,
        /// Meia altura (meio comprimento), m.
        meia_altura: f32,
    },
    /// Pano retangular no plano XZ, deformável (lona): grade de `nx × nz` partículas, em ordem
    /// de linha (z) e coluna (x): a partícula `(i, k)` é a `k * nx + i` da peça.
    Pano {
        /// Meias-dimensões em x e z, m.
        meia_x: f32,
        /// Meia-dimensão em z, m.
        meia_z: f32,
        /// Partículas em x.
        nx: u32,
        /// Partículas em z.
        nz: u32,
    },
}

impl FormaPeca {
    /// Caixa com dimensões inteiras (não meias).
    pub fn caixa(dim: Vec3) -> Self {
        FormaPeca::Caixa { meia: dim * 0.5 }
    }

    /// Mesma forma com as dimensões multiplicadas por `s` (a grade do pano não muda).
    pub fn escalada(&self, s: f32) -> Self {
        match *self {
            FormaPeca::Caixa { meia } => FormaPeca::Caixa { meia: meia * s },
            FormaPeca::Cilindro { raio, meia_altura } => FormaPeca::Cilindro {
                raio: raio * s,
                meia_altura: meia_altura * s,
            },
            FormaPeca::Pano {
                meia_x,
                meia_z,
                nx,
                nz,
            } => FormaPeca::Pano {
                meia_x: meia_x * s,
                meia_z: meia_z * s,
                nx,
                nz,
            },
        }
    }

    /// Meias-dimensões da caixa envolvente (referencial da peça).
    pub fn meia_envolvente(&self) -> Vec3 {
        match *self {
            FormaPeca::Caixa { meia } => meia,
            FormaPeca::Cilindro { raio, meia_altura } => Vec3::new(raio, meia_altura, raio),
            FormaPeca::Pano { meia_x, meia_z, .. } => Vec3::new(meia_x, 0.0, meia_z),
        }
    }

    /// Volume, m³ (pano: área × 1 mm).
    pub fn volume(&self) -> f32 {
        match *self {
            FormaPeca::Caixa { meia } => 8.0 * meia.x * meia.y * meia.z,
            FormaPeca::Cilindro { raio, meia_altura } => {
                std::f32::consts::PI * raio * raio * 2.0 * meia_altura
            }
            FormaPeca::Pano { meia_x, meia_z, .. } => 4.0 * meia_x * meia_z * 1e-3,
        }
    }
}

/// O que o `render` precisa para desenhar uma peça como malha (tijolo parecer tijolo).
///
/// A pose de repouso é `centro` + `rotacao` no espaço do asset. Na simulação, a pose atual sai
/// das partículas da peça: [`pose_da_peca`](super::pose_da_peca) compara as posições de
/// repouso (asset transformado pelo spawn) com as atuais e devolve translação + rotação do
/// grupo, que levam o referencial de repouso da peça ao atual. Para um [`FormaPeca::Pano`] a
/// malha é a própria grade das `particulas`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VisualPeca {
    /// Tipo da peça (o render escolhe a malha: tijolo, telha capa-canal, tora...).
    pub tipo: TipoPeca,
    /// Forma com as dimensões reais (visuais) da peça.
    pub forma: FormaPeca,
    /// Índice do material na paleta do asset.
    pub material: u16,
    /// Centro da peça em repouso (espaço do asset), m.
    pub centro: Vec3,
    /// Orientação da peça em repouso (espaço do asset).
    pub rotacao: Quat,
    /// Partículas da peça (índices do asset), na ordem da retícula.
    pub particulas: Vec<u32>,
    /// Grupo rígido da peça (`ParticleAsset::shape_groups`); `None` = pano ou peça fixa.
    pub grupo: Option<u32>,
    /// Peça presa no lugar (fundação enterrada): partículas `FIXED`.
    pub fixa: bool,
    /// Semente de variação visual (veios, lascas da pedra irregular, cor), estável por peça.
    pub semente: u32,
    /// Pedra irregular (lascada) em vez de aparelhada: o `render` deforma a malha pela semente.
    #[serde(default)]
    pub irregular: bool,
}

/// Peça a montar (antes de virar partículas).
#[derive(Clone, Debug, PartialEq)]
pub struct Peca {
    /// Tipo.
    pub tipo: TipoPeca,
    /// Forma visual (dimensões reais).
    pub forma: FormaPeca,
    /// Material da peça (nome).
    pub material: String,
    /// Centro, m (espaço da construção).
    pub centro: Vec3,
    /// Orientação.
    pub rotacao: Quat,
    /// Raio das partículas, m.
    pub raio: f32,
    /// Partículas por eixo local (caixa) — define a forma física `2r × n`; para cilindro, `x`
    /// e `z` são ignorados e `y` é a quantidade ao longo do eixo.
    pub n: [u32; 3],
    /// Presa no lugar (fundação): partículas `FIXED`, sem grupo.
    pub fixa: bool,
    /// Conjunto da montagem (decide o ligante com as vizinhas: parede 1, telhado...).
    pub conjunto: u32,
    /// Semente de variação visual.
    pub semente: u32,
    /// Deslocamento do centro visual em relação ao físico (referencial da peça): peças finas
    /// (telha, tábua, ripa) ficam com a face de baixo da malha na face de baixo da retícula.
    pub desloc_visual: Vec3,
    /// Pedra irregular (só aparência).
    pub irregular: bool,
    /// Peças que recortam esta (encaixe de toras): partículas desta que invadem as delas somem.
    pub recortada_por: Vec<usize>,
}

impl Peca {
    /// Peça de caixa com `n` partículas por eixo de raio `raio`; a forma visual é `visual`
    /// (dimensões inteiras).
    #[allow(clippy::too_many_arguments)]
    pub fn caixa(
        tipo: TipoPeca,
        material: &str,
        centro: Vec3,
        rotacao: Quat,
        visual: Vec3,
        raio: f32,
        n: [u32; 3],
        conjunto: u32,
    ) -> Self {
        Self {
            tipo,
            forma: FormaPeca::caixa(visual),
            material: material.to_string(),
            centro,
            rotacao,
            raio,
            n: [n[0].max(1), n[1].max(1), n[2].max(1)],
            fixa: false,
            conjunto,
            semente: 0,
            desloc_visual: Vec3::ZERO,
            irregular: false,
            recortada_por: Vec::new(),
        }
    }

    /// Alinha a face de baixo (y local) da forma visual com a da retícula física.
    pub fn assentar_visual_embaixo(mut self) -> Self {
        let fis = self.meia_fisica().y;
        let vis = self.forma.meia_envolvente().y;
        self.desloc_visual = Vec3::new(0.0, vis - fis, 0.0);
        self
    }

    /// Meias-dimensões físicas (retícula) da caixa no referencial da peça.
    pub fn meia_fisica(&self) -> Vec3 {
        match self.forma {
            FormaPeca::Cilindro { raio, .. } => {
                let m = self.n[1] as f32 * self.raio;
                Vec3::new(raio, m, raio)
            }
            FormaPeca::Pano { meia_x, meia_z, .. } => Vec3::new(meia_x, self.raio, meia_z),
            FormaPeca::Caixa { .. } => Vec3::new(
                self.n[0] as f32 * self.raio,
                self.n[1] as f32 * self.raio,
                self.n[2] as f32 * self.raio,
            ),
        }
    }

    /// Posições locais (referencial da peça) das partículas, em ordem determinística.
    pub fn posicoes_locais(&self) -> Vec<Vec3> {
        let r = self.raio;
        let s = 2.0 * r;
        match self.forma {
            FormaPeca::Caixa { .. } => {
                let [nx, ny, nz] = self.n;
                let mut v = Vec::with_capacity((nx * ny * nz) as usize);
                let o = |n: u32| -(n as f32 - 1.0) * r;
                for k in 0..nz {
                    for j in 0..ny {
                        for i in 0..nx {
                            v.push(Vec3::new(
                                o(nx) + i as f32 * s,
                                o(ny) + j as f32 * s,
                                o(nz) + k as f32 * s,
                            ));
                        }
                    }
                }
                v
            }
            FormaPeca::Cilindro { raio, .. } => {
                // seção: pontos da retícula 2r dentro do círculo (centros a até raio - r/2); ao
                // menos uma linha de 2 para a rotação ficar definida
                let ny = self.n[1].max(1);
                let lim = (raio - 0.5 * r).max(0.0);
                let m = (raio / s).ceil() as i32 + 1;
                let mut secao = Vec::new();
                // retícula com meio passo de deslocamento se o diâmetro comporta número par
                let par = ((2.0 * raio / s).round() as i32) % 2 == 0;
                let off = if par { r } else { 0.0 };
                for kz in -m..=m {
                    for kx in -m..=m {
                        let p = Vec3::new(kx as f32 * s + off, 0.0, kz as f32 * s + off);
                        if p.x * p.x + p.z * p.z <= lim * lim + 1e-9 {
                            secao.push(p);
                        }
                    }
                }
                if secao.len() < 2 {
                    secao = vec![Vec3::new(-r, 0.0, 0.0), Vec3::new(r, 0.0, 0.0)];
                }
                let o = -(ny as f32 - 1.0) * r;
                let mut v = Vec::with_capacity(secao.len() * ny as usize);
                for j in 0..ny {
                    for q in &secao {
                        v.push(Vec3::new(q.x, o + j as f32 * s, q.z));
                    }
                }
                v
            }
            FormaPeca::Pano {
                meia_x,
                meia_z,
                nx,
                nz,
            } => {
                let (nx, nz) = (nx.max(2), nz.max(2));
                let mut v = Vec::with_capacity((nx * nz) as usize);
                for k in 0..nz {
                    for i in 0..nx {
                        let fx = i as f32 / (nx - 1) as f32;
                        let fz = k as f32 / (nz - 1) as f32;
                        v.push(Vec3::new(
                            -meia_x + 2.0 * meia_x * fx,
                            0.0,
                            -meia_z + 2.0 * meia_z * fz,
                        ));
                    }
                }
                v
            }
        }
    }

    /// Posições no espaço da construção.
    pub fn posicoes(&self) -> Vec<Vec3> {
        self.posicoes_locais()
            .into_iter()
            .map(|p| self.centro + self.rotacao * p)
            .collect()
    }
}

/// Quantidade de partículas de raio `r` que cabem (arredondado, mínimo 1) em `comprimento`.
pub fn n_para(comprimento: f32, r: f32) -> u32 {
    ((comprimento / (2.0 * r)).round() as i64).max(1) as u32
}
