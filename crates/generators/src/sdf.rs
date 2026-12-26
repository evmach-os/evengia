//! Formas por campo de distância com sinal (SDF): árvore [`SdfNode`] serializável em RON,
//! avaliação, gradiente e conversão em asset de partículas ([`sdf_to_asset`]).
//!
//! Convenção: distância negativa = dentro. Ângulos de autor em graus (Euler XYZ intrínseco).
//! Exemplo de RON:
//!
//! ```text
//! Subtracao(
//!     base: UniaoSuave(k: 0.2, filhos: [Esfera(raio: 0.5), Caixa(meias: (0.4, 0.3, 0.4))]),
//!     menos: [Cilindro(raio: 0.15, meia_altura: 1.0)],
//! )
//! ```

use crate::asset::ParticleAsset;
use crate::error::GenError;
use crate::fill::{BondOptions, LatticeBuilder, LatticeCell, MaterialFill};
use crate::noise::{NoiseField, NoiseParams};
use glam::{EulerRot, Quat, Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Phase};

fn one() -> f32 {
    1.0
}

/// Nó de uma forma SDF.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SdfNode {
    /// Esfera centrada na origem.
    Esfera {
        /// Raio, m.
        raio: f32,
    },
    /// Elipsoide centrado na origem (distância aproximada).
    Elipsoide {
        /// Semieixos, m.
        raios: Vec3,
    },
    /// Cápsula entre dois pontos.
    Capsula {
        /// Ponta A.
        a: Vec3,
        /// Ponta B.
        b: Vec3,
        /// Raio, m.
        raio: f32,
    },
    /// Caixa centrada na origem.
    Caixa {
        /// Meias dimensões, m.
        meias: Vec3,
        /// Raio de arredondamento das arestas, m.
        #[serde(default)]
        arredondamento: f32,
    },
    /// Cilindro com eixo Y, centrado na origem.
    Cilindro {
        /// Raio, m.
        raio: f32,
        /// Meia altura, m.
        meia_altura: f32,
    },
    /// Toro no plano XZ, centrado na origem.
    Toro {
        /// Raio do anel, m.
        raio_maior: f32,
        /// Raio do tubo, m.
        raio_menor: f32,
    },
    /// Semiespaço: dentro onde `normal · p < deslocamento` (ilimitado).
    Plano {
        /// Normal (é normalizada).
        normal: Vec3,
        /// Distância da origem ao plano ao longo da normal, m.
        deslocamento: f32,
    },
    /// União (mínimo).
    Uniao(Vec<SdfNode>),
    /// `base` menos todas as formas de `menos`.
    Subtracao {
        /// Forma base.
        base: Box<SdfNode>,
        /// Formas removidas.
        menos: Vec<SdfNode>,
    },
    /// Interseção (máximo).
    Intersecao(Vec<SdfNode>),
    /// União suave (mínimo polinomial com raio de mistura `k`, m).
    UniaoSuave {
        /// Raio de mistura, m.
        k: f32,
        /// Formas.
        filhos: Vec<SdfNode>,
    },
    /// Transformação rígida com escala uniforme.
    Transformada {
        /// Translação, m.
        #[serde(default)]
        translacao: Vec3,
        /// Rotação em graus (Euler XYZ intrínseco).
        #[serde(default)]
        rotacao_graus: Vec3,
        /// Escala uniforme (mantém a distância válida).
        #[serde(default = "one")]
        escala: f32,
        /// Forma transformada.
        filho: Box<SdfNode>,
    },
    /// Deslocamento por ruído: `d(p) + amplitude * ruido(p)`.
    Ruido {
        /// Amplitude do deslocamento, m.
        amplitude: f32,
        /// Parâmetros do ruído.
        #[serde(default)]
        ruido: NoiseParams,
        /// Seed do ruído.
        #[serde(default)]
        seed: u64,
        /// Forma deslocada.
        filho: Box<SdfNode>,
    },
}

impl Default for SdfNode {
    fn default() -> Self {
        Self::Esfera { raio: 0.5 }
    }
}

impl SdfNode {
    /// Compila a árvore para avaliação rápida (rotações e tabelas de ruído prontas).
    pub fn compile(&self) -> Sdf {
        let root = compile_node(self);
        let bounds = node_bounds(&root);
        Sdf { root, bounds }
    }

    /// Distância no ponto `p` (compila a cada chamada; para muitas amostras use [`Sdf`]).
    pub fn eval(&self, p: Vec3) -> f32 {
        self.compile().eval(p)
    }

    /// Envolve o nó numa transformação.
    pub fn transformed(self, translation: Vec3, rotation_deg: Vec3, scale: f32) -> Self {
        Self::Transformada {
            translacao: translation,
            rotacao_graus: rotation_deg,
            escala: scale,
            filho: Box::new(self),
        }
    }
}

#[derive(Clone, Debug)]
enum Node {
    Sphere(f32),
    Ellipsoid(Vec3),
    Capsule(Vec3, Vec3, f32),
    Cuboid(Vec3, f32),
    Cylinder(f32, f32),
    Torus(f32, f32),
    Plane(Vec3, f32),
    Union(Vec<Node>),
    Subtract(Box<Node>, Vec<Node>),
    Intersect(Vec<Node>),
    SmoothUnion(f32, Vec<Node>),
    Transform {
        t: Vec3,
        rot: Quat,
        inv_rot: Quat,
        s: f32,
        child: Box<Node>,
    },
    Noise {
        amp: f32,
        field: Box<NoiseField>,
        child: Box<Node>,
    },
}

fn compile_node(n: &SdfNode) -> Node {
    match n {
        SdfNode::Esfera { raio } => Node::Sphere(raio.abs()),
        SdfNode::Elipsoide { raios } => Node::Ellipsoid(raios.abs().max(Vec3::splat(1e-6))),
        SdfNode::Capsula { a, b, raio } => Node::Capsule(*a, *b, raio.abs()),
        SdfNode::Caixa {
            meias,
            arredondamento,
        } => {
            let m = meias.abs();
            Node::Cuboid(m, arredondamento.clamp(0.0, m.min_element()))
        }
        SdfNode::Cilindro { raio, meia_altura } => Node::Cylinder(raio.abs(), meia_altura.abs()),
        SdfNode::Toro {
            raio_maior,
            raio_menor,
        } => Node::Torus(raio_maior.abs(), raio_menor.abs()),
        SdfNode::Plano {
            normal,
            deslocamento,
        } => Node::Plane(normal.normalize_or(Vec3::Y), *deslocamento),
        SdfNode::Uniao(v) => Node::Union(v.iter().map(compile_node).collect()),
        SdfNode::Subtracao { base, menos } => Node::Subtract(
            Box::new(compile_node(base)),
            menos.iter().map(compile_node).collect(),
        ),
        SdfNode::Intersecao(v) => Node::Intersect(v.iter().map(compile_node).collect()),
        SdfNode::UniaoSuave { k, filhos } => {
            Node::SmoothUnion(k.abs().max(1e-6), filhos.iter().map(compile_node).collect())
        }
        SdfNode::Transformada {
            translacao,
            rotacao_graus,
            escala,
            filho,
        } => {
            let r = rotacao_graus * (std::f32::consts::PI / 180.0);
            let rot = Quat::from_euler(EulerRot::XYZ, r.x, r.y, r.z).normalize();
            let s = if escala.abs() > 1e-6 {
                escala.abs()
            } else {
                1.0
            };
            Node::Transform {
                t: *translacao,
                rot,
                inv_rot: rot.conjugate(),
                s,
                child: Box::new(compile_node(filho)),
            }
        }
        SdfNode::Ruido {
            amplitude,
            ruido,
            seed,
            filho,
        } => Node::Noise {
            amp: *amplitude,
            field: Box::new(NoiseField::new(*seed, *ruido)),
            child: Box::new(compile_node(filho)),
        },
    }
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn eval_node(n: &Node, p: Vec3) -> f32 {
    match n {
        Node::Sphere(r) => p.length() - r,
        Node::Ellipsoid(r) => {
            let k0 = (p / *r).length();
            let k1 = (p / (*r * *r)).length();
            if k1 > 1e-12 {
                k0 * (k0 - 1.0) / k1
            } else {
                -r.min_element()
            }
        }
        Node::Capsule(a, b, r) => {
            let ab = *b - *a;
            let t = ((p - *a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
            (p - (*a + ab * t)).length() - r
        }
        Node::Cuboid(b, r) => {
            let q = p.abs() - (*b - Vec3::splat(*r));
            q.max(Vec3::ZERO).length() + q.max_element().min(0.0) - r
        }
        Node::Cylinder(r, h) => {
            let d = Vec2::new(Vec2::new(p.x, p.z).length() - r, p.y.abs() - h);
            d.x.max(d.y).min(0.0) + d.max(Vec2::ZERO).length()
        }
        Node::Torus(rr, r) => {
            let q = Vec2::new(Vec2::new(p.x, p.z).length() - rr, p.y);
            q.length() - r
        }
        Node::Plane(nrm, d) => nrm.dot(p) - d,
        Node::Union(v) => v
            .iter()
            .map(|c| eval_node(c, p))
            .fold(f32::INFINITY, f32::min),
        Node::Subtract(base, minus) => {
            let mut d = eval_node(base, p);
            for m in minus {
                d = d.max(-eval_node(m, p));
            }
            d
        }
        Node::Intersect(v) => v
            .iter()
            .map(|c| eval_node(c, p))
            .fold(f32::NEG_INFINITY, f32::max),
        Node::SmoothUnion(k, v) => {
            let mut it = v.iter().map(|c| eval_node(c, p));
            match it.next() {
                Some(first) => it.fold(first, |a, b| smin(a, b, *k)),
                None => f32::INFINITY,
            }
        }
        Node::Transform {
            t,
            inv_rot,
            s,
            child,
            ..
        } => *s * eval_node(child, (*inv_rot * (p - *t)) / *s),
        Node::Noise { amp, field, child } => eval_node(child, p) + amp * field.sample3(p),
    }
}

fn union_bounds(a: Aabb, b: Aabb) -> Aabb {
    Aabb::new(a.min.min(b.min), a.max.max(b.max))
}

fn intersect_bounds(a: Aabb, b: Aabb) -> Aabb {
    Aabb::new(a.min.max(b.min), a.max.min(b.max))
}

fn expand(b: Aabb, e: f32) -> Aabb {
    Aabb::new(b.min - Vec3::splat(e), b.max + Vec3::splat(e))
}

fn node_bounds(n: &Node) -> Option<Aabb> {
    match n {
        Node::Sphere(r) => Some(Aabb::new(Vec3::splat(-r), Vec3::splat(*r))),
        Node::Ellipsoid(r) => Some(Aabb::new(-*r, *r)),
        Node::Capsule(a, b, r) => Some(expand(Aabb::new(a.min(*b), a.max(*b)), *r)),
        Node::Cuboid(b, _) => Some(Aabb::new(-*b, *b)),
        Node::Cylinder(r, h) => Some(Aabb::new(Vec3::new(-r, -h, -r), Vec3::new(*r, *h, *r))),
        Node::Torus(rr, r) => {
            let e = rr + r;
            Some(Aabb::new(Vec3::new(-e, -r, -e), Vec3::new(e, *r, e)))
        }
        Node::Plane(..) => None,
        Node::Union(v) => {
            let mut acc: Option<Aabb> = None;
            for c in v {
                let b = node_bounds(c)?;
                acc = Some(match acc {
                    Some(a) => union_bounds(a, b),
                    None => b,
                });
            }
            acc
        }
        Node::Subtract(base, _) => node_bounds(base),
        Node::Intersect(v) => {
            let mut acc: Option<Aabb> = None;
            for c in v {
                if let Some(b) = node_bounds(c) {
                    acc = Some(match acc {
                        Some(a) => intersect_bounds(a, b),
                        None => b,
                    });
                }
            }
            acc
        }
        Node::SmoothUnion(k, v) => {
            let mut acc: Option<Aabb> = None;
            for c in v {
                let b = node_bounds(c)?;
                acc = Some(match acc {
                    Some(a) => union_bounds(a, b),
                    None => b,
                });
            }
            acc.map(|b| expand(b, k * 0.25))
        }
        Node::Transform {
            t, rot, s, child, ..
        } => {
            let b = node_bounds(child)?;
            let mut out = Aabb::EMPTY;
            for i in 0..8 {
                let c = Vec3::new(
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                );
                out.grow(*t + *rot * (c * *s));
            }
            Some(out)
        }
        Node::Noise { amp, child, .. } => node_bounds(child).map(|b| expand(b, amp.abs())),
    }
}

/// Forma SDF compilada, pronta para avaliar muitas vezes.
#[derive(Clone, Debug)]
pub struct Sdf {
    root: Node,
    bounds: Option<Aabb>,
}

impl Sdf {
    /// Distância com sinal no ponto `p` (negativa = dentro).
    pub fn eval(&self, p: Vec3) -> f32 {
        eval_node(&self.root, p)
    }

    /// Gradiente por diferenças centrais com passo `eps` (m).
    pub fn gradient_eps(&self, p: Vec3, eps: f32) -> Vec3 {
        let e = eps.max(1e-6);
        let dx = self.eval(p + Vec3::X * e) - self.eval(p - Vec3::X * e);
        let dy = self.eval(p + Vec3::Y * e) - self.eval(p - Vec3::Y * e);
        let dz = self.eval(p + Vec3::Z * e) - self.eval(p - Vec3::Z * e);
        Vec3::new(dx, dy, dz) / (2.0 * e)
    }

    /// Gradiente com passo de 1 mm.
    pub fn gradient(&self, p: Vec3) -> Vec3 {
        self.gradient_eps(p, 1e-3)
    }

    /// Normal da superfície (gradiente normalizado).
    pub fn normal(&self, p: Vec3) -> Vec3 {
        self.gradient(p).normalize_or(Vec3::Y)
    }

    /// Caixa conservadora que contém o interior (`None` = ilimitada, ex.: plano).
    pub fn bounds(&self) -> Option<Aabb> {
        self.bounds
    }
}

/// Opções de [`sdf_to_asset`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SdfFillOptions {
    /// Nome do asset.
    pub nome: String,
    /// Ligações entre vizinhas.
    pub ligacao: BondOptions,
    /// Limites extras (obrigatório para formas ilimitadas).
    pub limites: Option<Aabb>,
    /// Modo 2D: amostra só a fatia `z = plano_z`.
    pub plano_z: Option<f32>,
    /// Limite de células da grade (proteção contra espaçamento pequeno demais).
    pub max_celulas: u64,
}

impl Default for SdfFillOptions {
    fn default() -> Self {
        Self {
            nome: "sdf".into(),
            ligacao: BondOptions::default(),
            limites: None,
            plano_z: None,
            max_celulas: 20_000_000,
        }
    }
}

/// Converte uma forma SDF em asset de partículas.
///
/// Amostra a grade alinhada ao mundo (centros em múltiplos de `spacing`) dentro dos limites da
/// forma; cada centro com distância `<= 0` vira uma partícula de raio `spacing / 2`, com
/// profundidade `-sdf` e material de `fill` nessa profundidade. As ligações e o grupo de
/// shape matching seguem `opts.ligacao`.
pub fn sdf_to_asset(
    sdf: &SdfNode,
    spacing: f32,
    fill: &MaterialFill,
    opts: &SdfFillOptions,
) -> Result<ParticleAsset, GenError> {
    compiled_sdf_to_asset(&sdf.compile(), spacing, fill, opts)
}

/// Igual a [`sdf_to_asset`], com a forma já compilada.
pub fn compiled_sdf_to_asset(
    sdf: &Sdf,
    spacing: f32,
    fill: &MaterialFill,
    opts: &SdfFillOptions,
) -> Result<ParticleAsset, GenError> {
    if !(spacing.is_finite() && spacing > 0.0) {
        return Err(GenError::InvalidParam(format!(
            "espaçamento {spacing} deve ser positivo"
        )));
    }
    let bounds = match (sdf.bounds(), opts.limites) {
        (Some(a), Some(b)) => intersect_bounds(a, b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return Err(GenError::UnboundedSdf),
    };
    let origin = Vec3::new(0.0, 0.0, opts.plano_z.unwrap_or(0.0));
    let mut builder = LatticeBuilder::new(&opts.nome, origin, spacing);
    let lo = (bounds.min / spacing).ceil();
    let hi = (bounds.max / spacing).floor();
    if !(lo.is_finite() && hi.is_finite()) || hi.x < lo.x || hi.y < lo.y {
        return Ok(builder.finish_with_bonds(&opts.ligacao));
    }
    let (k0, k1) = match opts.plano_z {
        Some(z) => {
            if z < bounds.min.z || z > bounds.max.z {
                return Ok(builder.finish_with_bonds(&opts.ligacao));
            }
            (0i32, 0i32)
        }
        None => {
            if hi.z < lo.z {
                return Ok(builder.finish_with_bonds(&opts.ligacao));
            }
            (lo.z as i32, hi.z as i32)
        }
    };
    let (i0, i1, j0, j1) = (lo.x as i32, hi.x as i32, lo.y as i32, hi.y as i32);
    let cells = (i1 - i0 + 1) as u64 * (j1 - j0 + 1) as u64 * (k1 - k0 + 1) as u64;
    if cells > opts.max_celulas {
        return Err(GenError::TooLarge {
            cells,
            limit: opts.max_celulas,
        });
    }
    let slices: Vec<Vec<([i32; 3], f32)>> = (k0..=k1)
        .into_par_iter()
        .map(|k| {
            let mut out = Vec::new();
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let c = [i, j, k];
                    let p = origin + Vec3::new(i as f32, j as f32, k as f32) * spacing;
                    let d = sdf.eval(p);
                    if d <= 0.0 {
                        out.push((c, d));
                    }
                }
            }
            out
        })
        .collect();
    let radius = spacing * 0.5;
    for (c, d) in slices.into_iter().flatten() {
        let depth = -d;
        let material = builder.material(fill.material_at(depth));
        builder.set(
            c,
            LatticeCell {
                depth,
                material,
                phase: Phase::Solid,
                radius,
                tag: 0,
            },
        );
    }
    Ok(builder.finish_with_bonds(&opts.ligacao))
}

/// Arquivo de forma SDF da engine (`*.sdf.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SdfSpec {
    /// Versão do formato.
    pub versao: u32,
    /// Nome do asset.
    pub nome: String,
    /// Forma.
    pub forma: SdfNode,
    /// Espaçamento das partículas, m.
    pub espacamento: f32,
    /// Materiais.
    pub material: MaterialFill,
    /// Ligações.
    pub ligacao: BondOptions,
    /// Limites extras.
    pub limites: Option<Aabb>,
    /// Modo 2D.
    pub plano_z: Option<f32>,
}

impl Default for SdfSpec {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            nome: "sdf".into(),
            forma: SdfNode::default(),
            espacamento: 0.1,
            material: MaterialFill::default(),
            ligacao: BondOptions::default(),
            limites: None,
            plano_z: None,
        }
    }
}

impl SdfSpec {
    /// Lê de RON, conferindo e migrando a versão.
    pub fn from_ron(text: &str) -> Result<Self, GenError> {
        let mut s: Self = ron::from_str(text).map_err(|e| GenError::Ron(e.to_string()))?;
        s.versao = crate::spec::migrate_version(s.versao)?;
        Ok(s)
    }

    /// Escreve em RON legível.
    pub fn to_ron(&self) -> Result<String, GenError> {
        crate::spec::to_ron_pretty(self)
    }

    /// Gera o asset.
    pub fn build(&self) -> Result<ParticleAsset, GenError> {
        let opts = SdfFillOptions {
            nome: self.nome.clone(),
            ligacao: self.ligacao,
            limites: self.limites,
            plano_z: self.plano_z,
            ..SdfFillOptions::default()
        };
        sdf_to_asset(&self.forma, self.espacamento, &self.material, &opts)
    }
}
