//! Modelo OpenSim 4.x (`.osim`, XML) lido direto, sem OpenSim instalado → [`BodyDef`].
//!
//! Lê `BodySet` (massa, centro de massa, inércia), `JointSet` (PinJoint, CustomJoint,
//! WeldJoint, BallJoint, PlanarJoint, SliderJoint, UniversalJoint, GimbalJoint, FreeJoint, com
//! `socket_parent_frame`/`socket_child_frame` e `PhysicalOffsetFrame` com `translation` e
//! `orientation`; coordenadas com `default_value` e `range`) e `ForceSet` (qualquer músculo com
//! `GeometryPath` e `max_isometric_force`: Thelen2003Muscle, Millard2012EquilibriumMuscle,
//! DeGrooteFregly2016Muscle, Schutte1993Muscle_Deprecated...). `ConditionalPathPoint` vira
//! ponto simples; `MovingPathPoint` vira ponto simples avaliado no valor padrão da coordenada.
//!
//! Pose padrão: `mundo(filho) = mundo(pai) · F_pai · J(q₀) · F_filho⁻¹`, com `F` =
//! translação · Rx·Ry·Rz (`orientation` do OpenSim é sequência X-Y-Z fixa no corpo) e `J` o
//! movimento da junta nas coordenadas padrão. Funções de `TransformAxis` (LinearFunction,
//! Constant, SimmSpline/NaturalCubicSpline/GCVSpline/PiecewiseLinearFunction como
//! interpolação linear dos pontos, PolynomialFunction, MultiplierFunction) são avaliadas.
//!
//! Eixos: o OpenSim usa Y para cima, X para frente e Z para a direita. A convenção de corpo da
//! engine é a mesma (frente +X, cima +Y, direita +Z, mão direita), escolhida para que o plano
//! sagital seja o plano XY do modo 2D; por isso a conversão padrão é só um deslocamento que
//! põe a origem entre os pés (menor y = 0). Com [`BodyForward::PosZ`] o corpo é girado −90° em
//! torno de Y (frente +Z, como personagens glTF).

use crate::error::ImportError;
use crate::scene::put_origin_between_feet;
use bodies::{BodyDef, BodyParams, BoneDef, JointDef, JointKind, MuscleDef, MusclePoint, Species};
use glam::{Affine3A, Quat, Vec3};
use roxmltree::Node;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Corpo do OpenSim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimBody {
    /// Nome.
    pub name: String,
    /// Massa, kg.
    pub mass: f32,
    /// Centro de massa no referencial do corpo, m.
    pub mass_center: Vec3,
    /// Inércia (Ixx, Iyy, Izz, Ixy, Ixz, Iyz), kg·m².
    pub inertia: [f32; 6],
}

/// Coordenada generalizada de uma junta.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimCoordinate {
    /// Nome.
    pub name: String,
    /// Valor padrão (rad ou m).
    pub default_value: f32,
    /// Faixa (mín, máx).
    pub range: (f32, f32),
    /// Presa à faixa.
    pub clamped: bool,
    /// Travada.
    pub locked: bool,
    /// Translacional (m) em vez de rotacional (rad).
    pub translational: bool,
}

/// Função de um `TransformAxis` ou `MovingPathPoint`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OsimFunction {
    /// Constante.
    Constant(f32),
    /// `a·x + b`.
    Linear {
        /// Inclinação.
        a: f32,
        /// Intercepto.
        b: f32,
    },
    /// Pontos (x, y) interpolados linearmente (splines do OpenSim aproximadas).
    Points {
        /// Abscissas crescentes.
        x: Vec<f32>,
        /// Ordenadas.
        y: Vec<f32>,
    },
    /// Polinômio (coeficientes do maior grau para o menor).
    Polynomial(Vec<f32>),
    /// Função multiplicada por uma escala.
    Multiplier {
        /// Escala.
        scale: f32,
        /// Função.
        inner: Box<OsimFunction>,
    },
}

impl OsimFunction {
    /// Avalia em `x`.
    pub fn eval(&self, x: f32) -> f32 {
        match self {
            Self::Constant(c) => *c,
            Self::Linear { a, b } => a * x + b,
            Self::Points { x: xs, y: ys } => {
                let n = xs.len().min(ys.len());
                if n == 0 {
                    return 0.0;
                }
                if n == 1 || x <= xs[0] {
                    return ys[0];
                }
                if x >= xs[n - 1] {
                    return ys[n - 1];
                }
                let i = xs[..n].partition_point(|&v| v <= x).clamp(1, n - 1);
                let t = (x - xs[i - 1]) / (xs[i] - xs[i - 1]).max(1e-12);
                ys[i - 1] + (ys[i] - ys[i - 1]) * t
            }
            Self::Polynomial(c) => c.iter().fold(0.0, |acc, &k| acc * x + k),
            Self::Multiplier { scale, inner } => scale * inner.eval(x),
        }
    }
}

/// Eixo de uma `CustomJoint`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimTransformAxis {
    /// `rotation1..3` ou `translation1..3`.
    pub name: String,
    /// Coordenadas usadas (a primeira é a variável da função).
    pub coordinates: Vec<String>,
    /// Eixo no referencial da junta.
    pub axis: Vec3,
    /// Função da coordenada.
    pub function: OsimFunction,
}

impl OsimTransformAxis {
    /// É eixo de rotação.
    pub fn is_rotation(&self) -> bool {
        self.name.starts_with("rotation")
    }
}

/// Referencial de uma junta (offset em relação a um corpo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimFrame {
    /// Corpo (ou `ground`).
    pub body: String,
    /// Translação no corpo, m.
    pub translation: Vec3,
    /// Orientação (X-Y-Z fixa no corpo), rad.
    pub orientation: Vec3,
}

impl OsimFrame {
    /// Transformação do referencial no corpo.
    pub fn transform(&self) -> Affine3A {
        let o = self.orientation;
        let r =
            Quat::from_rotation_x(o.x) * Quat::from_rotation_y(o.y) * Quat::from_rotation_z(o.z);
        Affine3A::from_rotation_translation(r, self.translation)
    }
}

/// Junta do OpenSim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimJoint {
    /// Nome.
    pub name: String,
    /// Tipo (nome do elemento XML, ex.: `PinJoint`).
    pub kind: String,
    /// Referencial no pai.
    pub parent: OsimFrame,
    /// Referencial no filho.
    pub child: OsimFrame,
    /// Coordenadas.
    pub coordinates: Vec<OsimCoordinate>,
    /// Eixos (só `CustomJoint`).
    pub spatial: Vec<OsimTransformAxis>,
}

/// Tipo de ponto de caminho.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathPointKind {
    /// Fixo.
    Fixo,
    /// Condicional (ativo numa faixa de coordenada; aqui sempre usado).
    Condicional,
    /// Móvel (posição função de coordenada; avaliado no valor padrão).
    Movel,
}

/// Ponto do caminho de um músculo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimPathPoint {
    /// Nome.
    pub name: String,
    /// Tipo.
    pub kind: PathPointKind,
    /// Corpo.
    pub body: String,
    /// Posição no referencial do corpo, m.
    pub location: Vec3,
}

/// Músculo do OpenSim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OsimMuscle {
    /// Nome.
    pub name: String,
    /// Tipo (ex.: `Thelen2003Muscle`).
    pub kind: String,
    /// Força isométrica máxima, N.
    pub max_isometric_force: f32,
    /// Comprimento ótimo da fibra, m.
    pub optimal_fiber_length: f32,
    /// Folga do tendão, m.
    pub tendon_slack_length: f32,
    /// Penação no comprimento ótimo, rad.
    pub pennation_angle: f32,
    /// Velocidade máxima de contração, comprimentos ótimos por segundo.
    pub max_contraction_velocity: f32,
    /// Pontos do caminho.
    pub path: Vec<OsimPathPoint>,
}

/// Modelo OpenSim lido.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OsimModel {
    /// Nome do modelo.
    pub name: String,
    /// Gravidade, m/s².
    pub gravity: Vec3,
    /// Corpos.
    pub bodies: Vec<OsimBody>,
    /// Juntas.
    pub joints: Vec<OsimJoint>,
    /// Músculos.
    pub muscles: Vec<OsimMuscle>,
    /// Avisos (elementos ignorados ou aproximados).
    pub warnings: Vec<String>,
}

/// Direção da frente do corpo convertido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BodyForward {
    /// Frente +X (convenção da engine e do OpenSim; plano sagital = plano do modo 2D).
    #[default]
    PosX,
    /// Frente +Z (convenção de personagens glTF).
    PosZ,
}

/// Opções de conversão para [`BodyDef`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OsimOptions {
    /// Frente do corpo.
    pub frente: BodyForward,
    /// Põe a origem entre os pés (menor y = 0).
    pub origem_entre_pes: bool,
    /// Recalibra fibra ótima e folga do tendão pelo caminho de repouso no motor (ver
    /// [`recalibrate_muscle`]). Sem isso, músculos cujo caminho em segmentos retos sai mais
    /// longo que o do OpenSim (com superfícies de contorno) não seguram a pose de repouso.
    pub recalibrar_musculos: bool,
}

impl Default for OsimOptions {
    fn default() -> Self {
        Self {
            frente: BodyForward::PosX,
            origem_entre_pes: true,
            recalibrar_musculos: true,
        }
    }
}

// ---------- XML ----------

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn child_text<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(n, name).and_then(|c| c.text()).map(str::trim)
}

fn floats(s: &str) -> Result<Vec<f32>, ImportError> {
    s.split_whitespace()
        .map(|t| {
            t.parse::<f32>()
                .map_err(|_| ImportError::Osim(format!("número inválido `{t}`")))
        })
        .collect()
}

fn vec3_text(s: &str) -> Result<Vec3, ImportError> {
    let v = floats(s)?;
    if v.len() < 3 {
        return Err(ImportError::Osim(format!("esperava 3 números em `{s}`")));
    }
    Ok(Vec3::new(v[0], v[1], v[2]))
}

fn child_vec3(n: Node, name: &str) -> Result<Option<Vec3>, ImportError> {
    child_text(n, name).map(vec3_text).transpose()
}

fn child_f32(n: Node, name: &str) -> Result<Option<f32>, ImportError> {
    child_text(n, name)
        .map(|t| {
            t.parse::<f32>()
                .map_err(|_| ImportError::Osim(format!("`{name}` com número inválido `{t}`")))
        })
        .transpose()
}

fn child_bool(n: Node, name: &str) -> bool {
    child_text(n, name).is_some_and(|t| t.eq_ignore_ascii_case("true"))
}

fn objects<'a, 'i>(set: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    child(set, "objects")
        .into_iter()
        .flat_map(|o| o.children().filter(|c| c.is_element()))
}

fn name_attr(n: Node) -> String {
    n.attribute("name").unwrap_or("").to_string()
}

const FUNCTION_TAGS: [&str; 10] = [
    "LinearFunction",
    "Constant",
    "SimmSpline",
    "NaturalCubicSpline",
    "GCVSpline",
    "PiecewiseLinearFunction",
    "PiecewiseConstantFunction",
    "PolynomialFunction",
    "MultiplierFunction",
    "StepFunction",
];

fn parse_function(n: Node) -> Result<OsimFunction, ImportError> {
    match n.tag_name().name() {
        "LinearFunction" => {
            let c = floats(child_text(n, "coefficients").unwrap_or("1 0"))?;
            Ok(OsimFunction::Linear {
                a: c.first().copied().unwrap_or(1.0),
                b: c.get(1).copied().unwrap_or(0.0),
            })
        }
        "Constant" => Ok(OsimFunction::Constant(
            child_f32(n, "value")?.unwrap_or(0.0),
        )),
        "PolynomialFunction" => Ok(OsimFunction::Polynomial(floats(
            child_text(n, "coefficients").unwrap_or("0"),
        )?)),
        "MultiplierFunction" => {
            let scale = child_f32(n, "scale")?.unwrap_or(1.0);
            let inner = find_function(n)?.unwrap_or(OsimFunction::Linear { a: 1.0, b: 0.0 });
            Ok(OsimFunction::Multiplier {
                scale,
                inner: Box::new(inner),
            })
        }
        "StepFunction" => {
            let start = child_f32(n, "transition_start_time")?.unwrap_or(0.0);
            let end = child_f32(n, "transition_end_time")?.unwrap_or(1.0);
            let v0 = child_f32(n, "start_value")?.unwrap_or(0.0);
            let v1 = child_f32(n, "end_value")?.unwrap_or(1.0);
            Ok(OsimFunction::Points {
                x: vec![start, end],
                y: vec![v0, v1],
            })
        }
        _ => {
            let x = floats(child_text(n, "x").unwrap_or(""))?;
            let y = floats(child_text(n, "y").unwrap_or(""))?;
            Ok(OsimFunction::Points { x, y })
        }
    }
}

/// Procura uma função como filha direta (4.x) ou dentro de `<function>` (3.x).
fn find_function(n: Node) -> Result<Option<OsimFunction>, ImportError> {
    for c in n.children().filter(|c| c.is_element()) {
        let tag = c.tag_name().name();
        if FUNCTION_TAGS.contains(&tag) {
            return parse_function(c).map(Some);
        }
        if tag == "function" {
            for g in c.children().filter(|g| g.is_element()) {
                if FUNCTION_TAGS.contains(&g.tag_name().name()) {
                    return parse_function(g).map(Some);
                }
            }
        }
    }
    Ok(None)
}

/// Resolve um caminho de socket (`/bodyset/pelvis`, `../pelvis`, `/ground`, `pelvis`) para um
/// nome de corpo conhecido.
fn resolve_body(path: &str, known: &BTreeMap<String, usize>) -> Option<String> {
    path.split('/')
        .rev()
        .filter(|c| !c.is_empty() && *c != ".." && *c != ".")
        .find(|c| *c == "ground" || known.contains_key(*c))
        .map(str::to_string)
}

/// Lê o XML de um `.osim`.
pub fn parse_osim(xml: &str) -> Result<OsimModel, ImportError> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| ImportError::Xml(e.to_string()))?;
    let root = doc.root_element();
    let model = if root.tag_name().name() == "Model" {
        root
    } else {
        child(root, "Model").ok_or_else(|| ImportError::Osim("elemento <Model> ausente".into()))?
    };
    let mut out = OsimModel {
        name: name_attr(model),
        gravity: child_vec3(model, "gravity")?.unwrap_or(Vec3::new(0.0, -9.80665, 0.0)),
        ..OsimModel::default()
    };

    // corpos
    if let Some(set) = child(model, "BodySet") {
        for b in objects(set).filter(|b| b.tag_name().name() == "Body") {
            let inertia = match child_text(b, "inertia") {
                Some(t) => {
                    let v = floats(t)?;
                    let mut a = [0.0f32; 6];
                    for (k, x) in v.iter().take(6).enumerate() {
                        a[k] = *x;
                    }
                    a
                }
                None => {
                    let g = |n: &str| child_f32(b, n).map(|v| v.unwrap_or(0.0));
                    [
                        g("inertia_xx")?,
                        g("inertia_yy")?,
                        g("inertia_zz")?,
                        g("inertia_xy")?,
                        g("inertia_xz")?,
                        g("inertia_yz")?,
                    ]
                }
            };
            out.bodies.push(OsimBody {
                name: name_attr(b),
                mass: child_f32(b, "mass")?.unwrap_or(0.0),
                mass_center: child_vec3(b, "mass_center")?.unwrap_or(Vec3::ZERO),
                inertia,
            });
        }
    }
    let known: BTreeMap<String, usize> = out
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name.clone(), i))
        .collect();

    // juntas
    let mut coord_defaults: BTreeMap<String, f32> = BTreeMap::new();
    if let Some(set) = child(model, "JointSet") {
        for j in objects(set) {
            let kind = j.tag_name().name().to_string();
            let name = name_attr(j);
            // referenciais locais
            let mut frames: BTreeMap<String, OsimFrame> = BTreeMap::new();
            if let Some(fs) = child(j, "frames") {
                for f in fs.children().filter(|f| f.is_element()) {
                    let parent_path = child_text(f, "socket_parent").unwrap_or("");
                    let Some(body) = resolve_body(parent_path, &known) else {
                        out.warnings.push(format!(
                            "junta `{name}`: referencial `{}` com pai desconhecido `{parent_path}`",
                            name_attr(f)
                        ));
                        continue;
                    };
                    frames.insert(
                        name_attr(f),
                        OsimFrame {
                            body,
                            translation: child_vec3(f, "translation")?.unwrap_or(Vec3::ZERO),
                            orientation: child_vec3(f, "orientation")?.unwrap_or(Vec3::ZERO),
                        },
                    );
                }
            }
            let resolve_frame = |socket: &str| -> Option<OsimFrame> {
                let text = child_text(j, socket)
                    .or_else(|| child_text(j, &format!("{socket}_connectee_name")))?;
                let local = text.rsplit('/').next().unwrap_or(text);
                if let Some(f) = frames.get(local) {
                    return Some(f.clone());
                }
                resolve_body(text, &known).map(|body| OsimFrame {
                    body,
                    translation: Vec3::ZERO,
                    orientation: Vec3::ZERO,
                })
            };
            let (Some(parent), Some(childf)) = (
                resolve_frame("socket_parent_frame"),
                resolve_frame("socket_child_frame"),
            ) else {
                out.warnings.push(format!(
                    "junta `{name}` ({kind}) sem socket_parent_frame/socket_child_frame válidos \
                     (formato 3.x não suportado); ignorada"
                ));
                continue;
            };
            let mut coordinates = Vec::new();
            if let Some(cs) = child(j, "coordinates") {
                for c in cs
                    .children()
                    .filter(|c| c.is_element() && c.tag_name().name() == "Coordinate")
                {
                    let range = match child_text(c, "range") {
                        Some(t) => {
                            let v = floats(t)?;
                            (
                                v.first().copied().unwrap_or(-std::f32::consts::PI),
                                v.get(1).copied().unwrap_or(std::f32::consts::PI),
                            )
                        }
                        None => (-std::f32::consts::PI, std::f32::consts::PI),
                    };
                    let coord = OsimCoordinate {
                        name: name_attr(c),
                        default_value: child_f32(c, "default_value")?.unwrap_or(0.0),
                        range: (range.0.min(range.1), range.0.max(range.1)),
                        clamped: child_bool(c, "clamped"),
                        locked: child_bool(c, "locked"),
                        translational: false,
                    };
                    coord_defaults.insert(coord.name.clone(), coord.default_value);
                    coordinates.push(coord);
                }
            }
            let mut spatial = Vec::new();
            if let Some(st) = child(j, "SpatialTransform") {
                for ax in st
                    .children()
                    .filter(|c| c.is_element() && c.tag_name().name() == "TransformAxis")
                {
                    let coords: Vec<String> = child_text(ax, "coordinates")
                        .unwrap_or("")
                        .split_whitespace()
                        .map(str::to_string)
                        .collect();
                    let function = match find_function(ax)? {
                        Some(f) => f,
                        None if coords.is_empty() => OsimFunction::Constant(0.0),
                        None => OsimFunction::Linear { a: 1.0, b: 0.0 },
                    };
                    spatial.push(OsimTransformAxis {
                        name: name_attr(ax),
                        coordinates: coords,
                        axis: child_vec3(ax, "axis")?.unwrap_or(Vec3::Z),
                        function,
                    });
                }
            }
            // coordenadas translacionais pelo tipo de junta (ou pelos eixos da CustomJoint)
            for (i, c) in coordinates.iter_mut().enumerate() {
                c.translational = match kind.as_str() {
                    "SliderJoint" => true,
                    "PlanarJoint" => i >= 1,
                    "FreeJoint" => i >= 3,
                    "PinJoint" | "BallJoint" | "GimbalJoint" | "UniversalJoint" | "WeldJoint" => {
                        false
                    }
                    _ => {
                        let uses = |rot: bool| {
                            spatial.iter().any(|ax| {
                                ax.is_rotation() == rot
                                    && ax.coordinates.first() == Some(&c.name)
                                    && !matches!(ax.function, OsimFunction::Constant(_))
                            })
                        };
                        uses(false) && !uses(true)
                    }
                };
            }
            out.joints.push(OsimJoint {
                name,
                kind,
                parent,
                child: childf,
                coordinates,
                spatial,
            });
        }
    }

    // músculos
    if let Some(set) = child(model, "ForceSet") {
        for m in objects(set) {
            let (Some(gp), Some(_)) = (
                child(m, "GeometryPath"),
                child_text(m, "max_isometric_force"),
            ) else {
                continue;
            };
            let mname = name_attr(m);
            let mut path = Vec::new();
            if let Some(pps) = child(gp, "PathPointSet") {
                for p in objects(pps) {
                    let tag = p.tag_name().name();
                    let kind = match tag {
                        "PathPoint" => PathPointKind::Fixo,
                        "ConditionalPathPoint" => PathPointKind::Condicional,
                        "MovingPathPoint" => PathPointKind::Movel,
                        other => {
                            out.warnings.push(format!(
                                "músculo `{mname}`: ponto `{other}` desconhecido ignorado"
                            ));
                            continue;
                        }
                    };
                    let frame_text = child_text(p, "socket_parent_frame")
                        .or_else(|| child_text(p, "body"))
                        .unwrap_or("");
                    let Some(body) = resolve_body(frame_text, &known) else {
                        out.warnings.push(format!(
                            "músculo `{mname}`: ponto `{}` em referencial desconhecido `{frame_text}`",
                            name_attr(p)
                        ));
                        continue;
                    };
                    let location = match child_vec3(p, "location")? {
                        Some(l) => l,
                        None => {
                            let mut l = Vec3::ZERO;
                            for (k, axis) in ["x", "y", "z"].iter().enumerate() {
                                let Some(fnode) = child(p, &format!("{axis}_location")) else {
                                    continue;
                                };
                                let Some(f) = find_function(fnode)? else {
                                    continue;
                                };
                                let coord = child_text(p, &format!("socket_{axis}_coordinate"))
                                    .or_else(|| child_text(p, &format!("{axis}_coordinate")))
                                    .and_then(|c| c.rsplit('/').next())
                                    .unwrap_or("");
                                let q = coord_defaults.get(coord).copied().unwrap_or(0.0);
                                l[k] = f.eval(q);
                            }
                            l
                        }
                    };
                    path.push(OsimPathPoint {
                        name: name_attr(p),
                        kind,
                        body,
                        location,
                    });
                }
            }
            out.muscles.push(OsimMuscle {
                name: mname,
                kind: m.tag_name().name().to_string(),
                max_isometric_force: child_f32(m, "max_isometric_force")?.unwrap_or(1000.0),
                optimal_fiber_length: child_f32(m, "optimal_fiber_length")?.unwrap_or(0.1),
                tendon_slack_length: child_f32(m, "tendon_slack_length")?.unwrap_or(0.1),
                pennation_angle: child_f32(m, "pennation_angle_at_optimal")?.unwrap_or(0.0),
                max_contraction_velocity: child_f32(m, "max_contraction_velocity")?.unwrap_or(10.0),
                path,
            });
        }
    }
    Ok(out)
}

/// Lê um `.osim` do disco.
pub fn load_osim(path: &Path) -> Result<OsimModel, ImportError> {
    let text = std::fs::read_to_string(path).map_err(|e| ImportError::io(path, e))?;
    parse_osim(&text)
}

fn rot_axis(axis: Vec3, angle: f32) -> Quat {
    Quat::from_axis_angle(axis.normalize_or(Vec3::Z), angle)
}

impl OsimJoint {
    fn coord(&self, i: usize) -> f32 {
        self.coordinates
            .get(i)
            .map(|c| c.default_value)
            .unwrap_or(0.0)
    }

    fn coord_by_name(&self, name: &str) -> f32 {
        self.coordinates
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.default_value)
            .unwrap_or(0.0)
    }

    /// Movimento da junta (referencial do pai → referencial do filho) nas coordenadas padrão.
    pub fn motion(&self) -> Affine3A {
        let rxyz = |a: f32, b: f32, c: f32| {
            Quat::from_rotation_x(a) * Quat::from_rotation_y(b) * Quat::from_rotation_z(c)
        };
        match self.kind.as_str() {
            "PinJoint" => Affine3A::from_quat(Quat::from_rotation_z(self.coord(0))),
            "SliderJoint" => Affine3A::from_translation(Vec3::X * self.coord(0)),
            "WeldJoint" => Affine3A::IDENTITY,
            "BallJoint" | "GimbalJoint" => {
                Affine3A::from_quat(rxyz(self.coord(0), self.coord(1), self.coord(2)))
            }
            "UniversalJoint" => Affine3A::from_quat(rxyz(self.coord(0), self.coord(1), 0.0)),
            "PlanarJoint" => Affine3A::from_rotation_translation(
                Quat::from_rotation_z(self.coord(0)),
                Vec3::new(self.coord(1), self.coord(2), 0.0),
            ),
            "FreeJoint" => Affine3A::from_rotation_translation(
                rxyz(self.coord(0), self.coord(1), self.coord(2)),
                Vec3::new(self.coord(3), self.coord(4), self.coord(5)),
            ),
            _ => {
                // CustomJoint (e desconhecidas com SpatialTransform)
                let mut r = Quat::IDENTITY;
                let mut t = Vec3::ZERO;
                for ax in &self.spatial {
                    let q = ax
                        .coordinates
                        .first()
                        .map(|c| self.coord_by_name(c))
                        .unwrap_or(0.0);
                    let v = ax.function.eval(q);
                    if ax.is_rotation() {
                        r *= rot_axis(ax.axis, v);
                    } else {
                        t += ax.axis.normalize_or(Vec3::ZERO) * v;
                    }
                }
                Affine3A::from_rotation_translation(r, t)
            }
        }
    }

    /// Eixos de rotação livres no referencial do pai da junta, com a faixa da coordenada.
    pub fn rotational_dofs(&self) -> Vec<(Vec3, (f32, f32))> {
        let range = |i: usize| {
            self.coordinates
                .get(i)
                .map(|c| c.range)
                .unwrap_or((-std::f32::consts::PI, std::f32::consts::PI))
        };
        match self.kind.as_str() {
            "PinJoint" => vec![(Vec3::Z, range(0))],
            "PlanarJoint" => vec![(Vec3::Z, range(0))],
            "SliderJoint" | "WeldJoint" => Vec::new(),
            "UniversalJoint" => vec![(Vec3::X, range(0)), (Vec3::Y, range(1))],
            "BallJoint" | "GimbalJoint" | "FreeJoint" => {
                vec![
                    (Vec3::X, range(0)),
                    (Vec3::Y, range(1)),
                    (Vec3::Z, range(2)),
                ]
            }
            _ => self
                .spatial
                .iter()
                .filter(|ax| ax.is_rotation() && !ax.coordinates.is_empty())
                .filter(|ax| !matches!(ax.function, OsimFunction::Constant(_)))
                .map(|ax| {
                    let r = self
                        .coordinates
                        .iter()
                        .find(|c| Some(&c.name) == ax.coordinates.first())
                        .map(|c| c.range)
                        .unwrap_or((-std::f32::consts::PI, std::f32::consts::PI));
                    (ax.axis.normalize_or(Vec3::Z), r)
                })
                .collect(),
        }
    }
}

impl OsimModel {
    /// Massa total dos corpos, kg.
    pub fn total_mass(&self) -> f32 {
        self.bodies.iter().map(|b| b.mass).sum()
    }

    /// Índice do corpo pelo nome.
    pub fn body(&self, name: &str) -> Option<usize> {
        self.bodies.iter().position(|b| b.name == name)
    }

    /// Transformação do mundo de cada corpo na pose padrão (`ground` = identidade), em ordem
    /// de descoberta a partir do chão. Corpos desconectados ficam de fora.
    pub fn default_pose(&self) -> BTreeMap<String, Affine3A> {
        let mut world: BTreeMap<String, Affine3A> = BTreeMap::new();
        world.insert("ground".into(), Affine3A::IDENTITY);
        loop {
            let mut progressed = false;
            for j in &self.joints {
                if world.contains_key(&j.child.body) {
                    continue;
                }
                let Some(pw) = world.get(&j.parent.body).copied() else {
                    continue;
                };
                let w = pw * j.parent.transform() * j.motion() * j.child.transform().inverse();
                world.insert(j.child.body.clone(), w);
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        world
    }

    /// Converte em definição de corpo (ver documentação do módulo).
    ///
    /// - Um osso por corpo; `head` na junta com o pai; `tail` na junta do filho principal
    ///   (maior massa na subárvore; dois filhos com massas a menos de 5% → ponto médio, ex.:
    ///   pelve entre os quadris) ou, numa folha, no dobro do caminho até o centro de massa.
    /// - Juntas: 0 rotações livres → `Fixed`; 1 → `Hinge` com o eixo no espaço do corpo e a
    ///   faixa da coordenada; 2 ou mais → `Ball` com o maior |limite|.
    /// - Músculos com pontos no espaço do corpo na pose padrão; pontos no chão são ignorados.
    pub fn to_body_def(&self, opts: &OsimOptions) -> Result<BodyDef, ImportError> {
        let pose = self.default_pose();
        let mut warnings = self.warnings.clone();
        // árvore: filho → junta
        let mut joint_of: BTreeMap<&str, &OsimJoint> = BTreeMap::new();
        for j in &self.joints {
            if j.child.body == "ground" {
                continue;
            }
            if joint_of.contains_key(j.child.body.as_str()) {
                warnings.push(format!(
                    "corpo `{}` com mais de uma junta (laço fechado); `{}` ignorada",
                    j.child.body, j.name
                ));
                continue;
            }
            joint_of.insert(j.child.body.as_str(), j);
        }
        // ordem: busca em largura a partir do chão, filhos na ordem das juntas
        let mut order: Vec<&str> = Vec::new();
        let mut frontier: Vec<&str> = vec!["ground"];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for p in frontier {
                for j in &self.joints {
                    let c = j.child.body.as_str();
                    if j.parent.body == p
                        && joint_of.get(c).is_some_and(|jj| jj.name == j.name)
                        && !order.contains(&c)
                        && pose.contains_key(c)
                    {
                        order.push(c);
                        next.push(c);
                    }
                }
            }
            frontier = next;
        }
        if order.is_empty() {
            return Err(ImportError::Osim(
                "nenhum corpo ligado ao chão por juntas".into(),
            ));
        }
        let bone_of: BTreeMap<&str, usize> =
            order.iter().enumerate().map(|(i, &b)| (b, i)).collect();
        let mass_of = |name: &str| self.body(name).map(|i| self.bodies[i].mass).unwrap_or(0.0);
        // massa da subárvore (de trás para frente na ordem da busca)
        let mut subtree: BTreeMap<&str, f32> = BTreeMap::new();
        for &b in order.iter().rev() {
            let own = mass_of(b);
            let kids: f32 = order
                .iter()
                .filter(|&&c| joint_of.get(c).is_some_and(|j| j.parent.body == b))
                .map(|c| subtree.get(c).copied().unwrap_or(0.0))
                .sum();
            subtree.insert(b, own + kids);
        }
        // posição da junta: origem do referencial do filho depois do movimento (em juntas com
        // translação, como a PlanarJoint da pelve ou o joelho com spline, difere do lado do pai)
        let joint_pos = |j: &OsimJoint| -> Vec3 {
            let cw = pose
                .get(&j.child.body)
                .copied()
                .unwrap_or(Affine3A::IDENTITY);
            (cw * j.child.transform()).transform_point3(Vec3::ZERO)
        };
        let rot = match opts.frente {
            BodyForward::PosX => Quat::IDENTITY,
            BodyForward::PosZ => Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        };

        let mut bones = Vec::with_capacity(order.len());
        let mut joints = Vec::new();
        for &b in &order {
            let j = joint_of[b];
            let head = joint_pos(j);
            let mut kids: Vec<(&str, f32, Vec3)> = order
                .iter()
                .filter_map(|&c| {
                    let jc = joint_of.get(c)?;
                    (jc.parent.body == b).then(|| (c, subtree[c], joint_pos(jc)))
                })
                .collect();
            kids.sort_by(|a, b| b.1.total_cmp(&a.1));
            let tail = match kids.as_slice() {
                [] => {
                    let w = pose.get(b).copied().unwrap_or(Affine3A::IDENTITY);
                    let com = self
                        .body(b)
                        .map(|i| w.transform_point3(self.bodies[i].mass_center))
                        .unwrap_or(head);
                    let d = com - head;
                    if d.length() > 0.01 {
                        head + d * 2.0
                    } else {
                        head - Vec3::Y * 0.1
                    }
                }
                [only] => only.2,
                [a, second, ..] => {
                    if a.1 > 0.0 && (a.1 - second.1).abs() <= 0.05 * a.1 {
                        (a.2 + second.2) * 0.5
                    } else {
                        a.2
                    }
                }
            };
            let tail = if (tail - head).length() < 1e-3 {
                head - Vec3::Y * 0.05
            } else {
                tail
            };
            let mass = mass_of(b);
            let len = (tail - head).length().max(0.01);
            let radius = (mass / (1100.0 * std::f32::consts::PI * len))
                .max(0.0)
                .sqrt()
                .clamp(0.01, 0.12);
            let parent_bone = bone_of.get(j.parent.body.as_str()).copied();
            let idx = bones.len();
            bones.push(BoneDef {
                name: b.to_string(),
                parent: parent_bone,
                head: rot * head,
                tail: rot * tail,
                radius,
                mass,
                material: "osso".into(),
            });
            match parent_bone {
                Some(p) => {
                    let frame_rot = pose
                        .get(&j.parent.body)
                        .map(|w| *w * j.parent.transform())
                        .unwrap_or(Affine3A::IDENTITY);
                    let dofs = j.rotational_dofs();
                    let kind = match dofs.as_slice() {
                        [] => JointKind::Fixed,
                        [(axis, (min, max))] => JointKind::Hinge {
                            axis: (rot * frame_rot.transform_vector3(*axis)).normalize_or(Vec3::Z),
                            min: *min,
                            max: *max,
                        },
                        many => JointKind::Ball {
                            cone: many
                                .iter()
                                .map(|(_, (a, b))| a.abs().max(b.abs()))
                                .fold(0.0f32, f32::max)
                                .clamp(0.1, std::f32::consts::PI),
                        },
                    };
                    joints.push(JointDef {
                        name: j.name.clone(),
                        parent: p,
                        child: idx,
                        anchor: rot * head,
                        kind,
                    });
                }
                None => {
                    if j.kind == "WeldJoint" {
                        warnings.push(format!("corpo raiz `{b}` soldado ao chão"));
                    }
                }
            }
        }

        let mut muscles = Vec::new();
        for m in &self.muscles {
            let mut pts = Vec::new();
            for p in &m.path {
                let Some(&bone) = bone_of.get(p.body.as_str()) else {
                    if p.body == "ground" {
                        warnings.push(format!(
                            "músculo `{}`: ponto `{}` no chão ignorado",
                            m.name, p.name
                        ));
                    }
                    continue;
                };
                let w = pose.get(&p.body).copied().unwrap_or(Affine3A::IDENTITY);
                pts.push(MusclePoint {
                    bone,
                    pos: rot * w.transform_point3(p.location),
                });
            }
            if pts.len() < 2 {
                warnings.push(format!(
                    "músculo `{}` com menos de 2 pontos em ossos; ignorado",
                    m.name
                ));
                continue;
            }
            let origin = pts.remove(0);
            let insertion = pts.pop().unwrap_or_else(|| origin.clone());
            muscles.push(MuscleDef {
                name: m.name.clone(),
                origin,
                insertion,
                via: pts,
                max_isometric_force: m.max_isometric_force,
                optimal_fiber_length: m.optimal_fiber_length,
                tendon_slack_length: m.tendon_slack_length,
                pennation: m.pennation_angle,
                max_contraction_velocity: m.max_contraction_velocity,
            });
        }

        if opts.recalibrar_musculos {
            for m in &mut muscles {
                let antes = m.optimal_fiber_length + m.tendon_slack_length;
                let k = recalibrate_muscle(m);
                if (k - 1.0).abs() > 0.05 {
                    tracing::debug!(
                        "osim `{}`: músculo `{}` recalibrado ×{k:.2} (ótimo+folga {antes:.3} → {:.3} m)",
                        self.name,
                        m.name,
                        m.optimal_fiber_length + m.tendon_slack_length
                    );
                }
            }
        }
        let head_bone = ["head", "skull", "torso"].iter().find_map(|n| {
            bones
                .iter()
                .position(|b: &BoneDef| b.name.eq_ignore_ascii_case(n))
        });
        let mut def = BodyDef {
            version: bodies::BODY_FORMAT_VERSION,
            name: self.name.clone(),
            params: BodyParams {
                species: Species::Humanoid,
                mass: self.total_mass(),
                ..BodyParams::default()
            },
            bones,
            joints,
            muscles,
            flesh: None,
            head_bone,
            eye_offset: Vec3::ZERO,
        };
        if opts.origem_entre_pes {
            put_origin_between_feet(&mut def);
        }
        def.params.height = def
            .bones
            .iter()
            .map(|b| b.head.y.max(b.tail.y))
            .fold(0.0, f32::max);
        if let Some(h) = def.head_bone {
            let b = &def.bones[h];
            def.eye_offset = b.tail;
        }
        for w in warnings {
            tracing::warn!("osim `{}`: {w}", self.name);
        }
        Ok(def)
    }
}

/// Recalibra um músculo importado para o caminho dele no motor: escala fibra ótima e folga do
/// tendão pelo mesmo fator `k` (mantém a proporção fibra/tendão e a força máxima) até a pose de
/// repouso ficar segura com a ativação de repouso dos corpos gerados
/// ([`bodies::generate::REST_ACTIVATION`] com a contração [`bodies::generate::REST_CONTRACTION`]):
/// `k · (fibra · (1 − a·c) + folga) = caminho de repouso`. O solver resolve o músculo como
/// distância ativa com alvo `fibra · (1 − a·c) + folga`: com o caminho de repouso acima de
/// `fibra + folga` (o caso dos caminhos em segmentos retos, mais longos que os do OpenSim com
/// superfícies de contorno) nenhuma ativação segura a pose e o corpo senta. Devolve `k`.
pub fn recalibrate_muscle(def: &mut MuscleDef) -> f32 {
    let repouso = muscle_path_length(def);
    let fibra = def.optimal_fiber_length.max(0.0);
    let folga = def.tendon_slack_length.max(0.0);
    let alvo = fibra
        * (1.0 - bodies::generate::REST_ACTIVATION * bodies::generate::REST_CONTRACTION)
        + folga;
    if repouso <= 1e-4 || alvo <= 1e-6 {
        return 1.0;
    }
    let k = repouso / alvo;
    def.optimal_fiber_length = (fibra * k).max(1e-3);
    def.tendon_slack_length = folga * k;
    k
}

/// Comprimento do caminho de um músculo na pose padrão (soma dos trechos), m.
pub fn muscle_path_length(def: &MuscleDef) -> f32 {
    let mut pts = vec![def.origin.pos];
    pts.extend(def.via.iter().map(|p| p.pos));
    pts.push(def.insertion.pos);
    pts.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

#[cfg(test)]
mod testes {
    use super::*;

    fn musculo(fibra: f32, folga: f32, pontos: &[Vec3]) -> MuscleDef {
        let p = |pos: Vec3| MusclePoint { bone: 0, pos };
        MuscleDef {
            name: "teste".into(),
            origin: p(pontos[0]),
            insertion: p(pontos[pontos.len() - 1]),
            via: pontos[1..pontos.len() - 1].iter().map(|&x| p(x)).collect(),
            max_isometric_force: 1000.0,
            optimal_fiber_length: fibra,
            tendon_slack_length: folga,
            pennation: 0.0,
            max_contraction_velocity: 10.0,
        }
    }

    /// O caso do `vasti_r` do humano: caminho de repouso 0,328 m com ótimo 0,249 e folga 0,138 —
    /// depois da recalibração o repouso fica no alvo com a ativação de repouso, com a mesma
    /// proporção fibra/tendão e a mesma força.
    #[test]
    fn recalibra_pela_ativacao_de_repouso() {
        let mut m = musculo(
            0.249,
            0.138,
            &[
                Vec3::ZERO,
                Vec3::new(0.0, -0.2, 0.0),
                Vec3::new(0.0, -0.328, 0.0),
            ],
        );
        let proporcao = m.tendon_slack_length / m.optimal_fiber_length;
        recalibrate_muscle(&mut m);
        let a = bodies::generate::REST_ACTIVATION * bodies::generate::REST_CONTRACTION;
        let alvo = m.optimal_fiber_length * (1.0 - a) + m.tendon_slack_length;
        assert!((alvo - 0.328).abs() < 1e-4, "alvo {alvo}");
        assert!((m.tendon_slack_length / m.optimal_fiber_length - proporcao).abs() < 1e-4);
        assert_eq!(m.max_isometric_force, 1000.0);
        // sem ativação o músculo fica mais comprido que o repouso: a pose é alcançável
        assert!(m.optimal_fiber_length + m.tendon_slack_length > 0.328);
    }

    #[test]
    fn caminho_degenerado_nao_mexe() {
        let mut m = musculo(0.1, 0.05, &[Vec3::ZERO, Vec3::ZERO]);
        assert_eq!(recalibrate_muscle(&mut m), 1.0);
        assert_eq!(m.optimal_fiber_length, 0.1);
    }
}
