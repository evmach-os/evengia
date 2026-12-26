//! Campo de distância em grade: forma côncava (caneca, tanque, funil) de um [`crate::ColisorMovel`].
//!
//! A malha vira uma grade regular de distâncias com sinal no espaço do corpo (negativa dentro do
//! material, positiva no vão e fora). A consulta é trilinear, igual na CPU e no WGSL, e o vão continua
//! aberto: líquido e grãos entram, ficam e caem ao virar o corpo.

use crate::hash::HashRapido;
use crate::math::Aabb;
use glam::{IVec3, Quat, Vec3};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Máximo de nós de um campo (128³).
pub const CAMPO_MAX_NOS: usize = 128 * 128 * 128;

/// Por que um campo de distância foi recusado.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ErroCampo {
    /// Dimensões fora de 2 a 1024 por eixo, ou nós demais.
    #[error("campo de distância com dimensões inválidas: {0:?}")]
    Dimensoes([u32; 3]),
    /// Célula ou origem inválida.
    #[error("campo de distância com célula ou origem inválida")]
    Celula,
    /// A quantidade de distâncias não é `nx × ny × nz`.
    #[error("campo de distância com {tem} valores; esperados {esperado}")]
    Quantidade {
        /// Valores dados.
        tem: usize,
        /// Valores esperados.
        esperado: usize,
    },
    /// Há distância não finita.
    #[error("campo de distância com valor não finito")]
    NaoFinito,
    /// Algum nó da borda está dentro do material.
    #[error("campo de distância sem margem: há material na borda da grade")]
    SemMargem,
}

/// Amostra da superfície no espaço do corpo: ponto, normal para fora do material e área.
pub(crate) type AmostraCampo = (Vec3, Vec3, f32);

/// Distância com sinal nos nós de uma grade regular, no espaço do corpo. Imutável: uma forma nova é um
/// campo novo (e vai uma vez para a GPU).
#[derive(Clone, Debug, PartialEq)]
pub struct CampoDistancia {
    origem: Vec3,
    celula: f32,
    dims: [u32; 3],
    dist: Vec<f32>,
    revisao: u64,
    amostras: Vec<AmostraCampo>,
    volume: f32,
}

impl CampoDistancia {
    /// Campo com `dims` nós por eixo a partir de `origem` (canto mínimo), espaçados de `celula` metros.
    /// `dist` em ordem x, depois y, depois z (`x + nx·(y + ny·z)`), em metros, negativa dentro do
    /// material.
    ///
    /// Deixe pelo menos um nó de margem fora do material em todos os lados, e célula de no máximo
    /// metade da parede mais fina (senão a parede some entre dois nós).
    pub fn novo(
        origem: Vec3,
        celula: f32,
        dims: [u32; 3],
        dist: Vec<f32>,
    ) -> Result<Arc<Self>, ErroCampo> {
        let esperado = dims.iter().map(|&d| d as usize).product::<usize>();
        if dims.iter().any(|d| !(2..=1024).contains(d)) || esperado > CAMPO_MAX_NOS {
            return Err(ErroCampo::Dimensoes(dims));
        }
        if !(celula.is_finite() && celula > 0.0 && origem.is_finite()) {
            return Err(ErroCampo::Celula);
        }
        if dist.len() != esperado {
            return Err(ErroCampo::Quantidade {
                tem: dist.len(),
                esperado,
            });
        }
        if dist.iter().any(|d| !d.is_finite()) {
            return Err(ErroCampo::NaoFinito);
        }
        let mut h = HashRapido::default();
        h.reais(&[origem.x, origem.y, origem.z, celula]);
        h.par(dims[0], dims[1]);
        h.u64(dims[2] as u64);
        h.reais(&dist);
        let mut c = Self {
            origem,
            celula,
            dims,
            dist,
            revisao: h.finish(),
            amostras: Vec::new(),
            volume: 0.0,
        };
        let [nx, ny, nz] = dims.map(|d| d as i32);
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let borda =
                        x == 0 || y == 0 || z == 0 || x == nx - 1 || y == ny - 1 || z == nz - 1;
                    if borda && c.no(x, y, z) <= 0.0 {
                        return Err(ErroCampo::SemMargem);
                    }
                }
            }
        }
        c.amostrar();
        Ok(Arc::new(c))
    }

    /// Identificação do conteúdo (campos iguais têm a mesma).
    pub fn revisao(&self) -> u64 {
        self.revisao
    }

    /// Canto mínimo da grade.
    pub fn origem(&self) -> Vec3 {
        self.origem
    }

    /// Espaçamento dos nós, m.
    pub fn celula(&self) -> f32 {
        self.celula
    }

    /// Nós por eixo.
    pub fn dims(&self) -> [u32; 3] {
        self.dims
    }

    /// Distâncias dos nós.
    pub fn distancias(&self) -> &[f32] {
        &self.dist
    }

    /// Volume de material, m³ (sem o vão).
    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub(crate) fn amostras(&self) -> &[AmostraCampo] {
        &self.amostras
    }

    /// Caixa da grade no espaço do corpo.
    pub fn caixa(&self) -> Aabb {
        let [x, y, z] = self.dims.map(|d| (d - 1) as f32 * self.celula);
        Aabb::new(self.origem, self.origem + Vec3::new(x, y, z))
    }

    #[inline]
    fn no(&self, x: i32, y: i32, z: i32) -> f32 {
        let [nx, ny, _] = self.dims;
        self.dist[x as usize + nx as usize * (y as usize + ny as usize * z as usize)]
    }

    /// Distância com sinal e normal (para fora do material) num ponto do espaço do corpo. Fora da
    /// grade, um limite inferior da distância. Mesma conta no WGSL (`campo_sdf`).
    pub fn distancia(&self, p: Vec3) -> (f32, Vec3) {
        let cx = self.caixa();
        let c = p.clamp(cx.min, cx.max);
        let g = (c - self.origem) / self.celula;
        let lim = |v: f32, n: u32| (v.floor() as i32).clamp(0, n as i32 - 2);
        let i = IVec3::new(
            lim(g.x, self.dims[0]),
            lim(g.y, self.dims[1]),
            lim(g.z, self.dims[2]),
        );
        let t = g - i.as_vec3();
        let v = |a: i32, b: i32, d: i32| self.no(i.x + a, i.y + b, i.z + d);
        let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let (v00, v10) = (
            l(v(0, 0, 0), v(1, 0, 0), t.x),
            l(v(0, 1, 0), v(1, 1, 0), t.x),
        );
        let (v01, v11) = (
            l(v(0, 0, 1), v(1, 0, 1), t.x),
            l(v(0, 1, 1), v(1, 1, 1), t.x),
        );
        let (v0, v1) = (l(v00, v10, t.y), l(v01, v11, t.y));
        let d = l(v0, v1, t.z);
        // gradiente da própria interpolação
        let gx = l(
            l(v(1, 0, 0) - v(0, 0, 0), v(1, 1, 0) - v(0, 1, 0), t.y),
            l(v(1, 0, 1) - v(0, 0, 1), v(1, 1, 1) - v(0, 1, 1), t.y),
            t.z,
        );
        let gy = l(v10 - v00, v11 - v01, t.z);
        let n = Vec3::new(gx, gy, v1 - v0).normalize_or(Vec3::Y);
        let fora = p - c;
        let f2 = fora.length_squared();
        if f2 <= 0.0 {
            return (d, n);
        }
        // a superfície está do outro lado da face da grade: o ângulo em `c` é de pelo menos 90°
        let v = d.max(0.0);
        ((f2 + v * v).sqrt(), (fora + n * v).normalize_or(n))
    }

    /// Superfície em pontos com área, pelo gradiente de um degrau suave da distância. A soma de
    /// `normal × área` é zero e a de `ponto × normal × área` dá o volume (diferenças centrais que se
    /// cancelam em telescópio), então a pressão nela dá o empuxo certo.
    fn amostrar(&mut self) {
        let h = self.celula;
        let degrau = |d: f32| {
            let x = (d / h).clamp(-1.0, 1.0);
            0.5 + 0.75 * (x - x * x * x / 3.0)
        };
        let [nx, ny, nz] = self.dims.map(|d| d as i32);
        let valor = |x: i32, y: i32, z: i32| {
            if x < 0 || y < 0 || z < 0 || x >= nx || y >= ny || z >= nz {
                1.0
            } else {
                degrau(self.no(x, y, z))
            }
        };
        // juntas por bloco de 4³ nós e direção dominante (as duas faces de uma parede fina não se
        // misturam): soma de normal × área, centro ponderado
        let mut blocos: BTreeMap<([i32; 3], u8), (Vec3, Vec3, f32)> = BTreeMap::new();
        let mut volume = 0.0f64;
        for z in -1..=nz {
            for y in -1..=ny {
                for x in -1..=nx {
                    volume += (1.0 - valor(x, y, z)) as f64;
                    let g = Vec3::new(
                        valor(x + 1, y, z) - valor(x - 1, y, z),
                        valor(x, y + 1, z) - valor(x, y - 1, z),
                        valor(x, y, z + 1) - valor(x, y, z - 1),
                    ) * (0.5 * h * h);
                    let a = g.length();
                    if a <= 1e-6 * h * h {
                        continue;
                    }
                    let m = g.abs();
                    let eixo = if m.x >= m.y && m.x >= m.z {
                        0
                    } else if m.y >= m.z {
                        1
                    } else {
                        2
                    };
                    let lado = eixo * 2 + (g[eixo as usize] > 0.0) as u8;
                    let p = self.origem + Vec3::new(x as f32, y as f32, z as f32) * h;
                    let b = blocos
                        .entry(([x.div_euclid(4), y.div_euclid(4), z.div_euclid(4)], lado))
                        .or_default();
                    b.0 += p * a;
                    b.1 += g;
                    b.2 += a;
                }
            }
        }
        self.volume = (volume * (h as f64).powi(3)) as f32;
        self.amostras = blocos
            .into_values()
            .filter_map(|(p, na, a)| {
                let area = na.length();
                (area > 0.0).then(|| (p / a, na / area, area))
            })
            .collect();
    }
}

/// Campo de distância posto no mundo (pose do corpo no **início** do passo).
#[derive(Clone, Debug, PartialEq)]
pub struct CampoPosto {
    /// Campo, dividido entre os corpos que usam a mesma forma.
    pub campo: Arc<CampoDistancia>,
    /// Posição da origem do corpo.
    pub posicao: Vec3,
    /// Rotação do corpo.
    pub rotacao: Quat,
}

impl CampoPosto {
    /// Distância com sinal e normal num ponto do mundo.
    pub fn signed_distance(&self, p: Vec3) -> (f32, Vec3) {
        let (d, n) = self
            .campo
            .distancia(self.rotacao.conjugate() * (p - self.posicao));
        (d, self.rotacao * n)
    }

    /// Caixa no mundo.
    pub fn aabb(&self) -> Aabb {
        let c = self.campo.caixa();
        let mut o = Aabb::EMPTY;
        for k in 0..8 {
            let q = |b: i32, a: f32, z: f32| if k >> b & 1 == 0 { a } else { z };
            let p = Vec3::new(
                q(0, c.min.x, c.max.x),
                q(1, c.min.y, c.max.y),
                q(2, c.min.z, c.max.z),
            );
            o.grow(self.posicao + self.rotacao * p);
        }
        o
    }
}

/// Forma serializada: a grade; as amostras são refeitas na leitura.
#[derive(Serialize, Deserialize)]
struct CampoGravado {
    origem: Vec3,
    celula: f32,
    dims: [u32; 3],
    dist: Vec<f32>,
    posicao: Vec3,
    rotacao: Quat,
}

impl Serialize for CampoPosto {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        CampoGravado {
            origem: self.campo.origem,
            celula: self.campo.celula,
            dims: self.campo.dims,
            dist: self.campo.dist.clone(),
            posicao: self.posicao,
            rotacao: self.rotacao,
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for CampoPosto {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let g = CampoGravado::deserialize(d)?;
        Ok(Self {
            campo: CampoDistancia::novo(g.origem, g.celula, g.dims, g.dist)
                .map_err(serde::de::Error::custom)?,
            posicao: g.posicao,
            rotacao: g.rotacao,
        })
    }
}
