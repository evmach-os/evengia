//! Importação glTF 2.0 / GLB (Blender, MPFB).
//!
//! - Malhas: triângulos em espaço do mundo da cena (malhas com skin são deformadas na pose do
//!   arquivo por skinning linear: `Σ wᵢ · mundo(juntaᵢ) · IBMᵢ · v`).
//! - A frente do glTF (+Z) vira a da engine (-Z) em tudo, igual a [`crate::modelo`]: o mesmo arquivo
//!   ocupa o mesmo lugar como malha e como partículas.
//! - Só entra o que o modelo visual desenha: nós fora da cena, colisores (`_col`) e níveis de detalhe
//!   (`_lodN`) não são voxelizados.
//! - Hierarquia: nós com pai, filhos, transformação local e matriz do mundo.
//! - Materiais: `mb:nome` → `nome`; sem prefixo → nome literal; ausente/vazio → `desconhecido`.
//! - `extras` (custom properties do Blender) → [`Marker`] quando há uma chave de tipo
//!   (`evengia_tipo`, `tipo`, `evengia_type` ou `type`); as outras chaves viram propriedades.
//!   Nós marcadores com malha (ex.: volume de gatilho) não são voxelizados.
//! - Skins → ossos ([`ImportedScene::skin_body_def`]) para o rig do MPFB.
//! - Animações → [`ImportedAnimation`] (trilhas por nó/osso com chaves e tempos).

use crate::error::ImportError;
use crate::modelo::gltf::nome_lod;
use crate::voxel::{TriMesh, VoxelOptions, normalize_material_name, voxelize};
use bodies::{BodyDef, BodyParams, BoneDef, FleshDef, JointDef, JointKind};
use generators::{Marker, ParticleAsset};
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::Transform;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use visual::{girar_matriz, girar_rotacao, girar_vetor};

/// Chaves de `extras` que definem o tipo de marcador, em ordem de prioridade.
pub const MARKER_KEYS: [&str; 4] = ["evengia_tipo", "tipo", "evengia_type", "type"];

/// Nó da cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedNode {
    /// Nome (ou `no_<índice>`).
    pub name: String,
    /// Pai.
    pub parent: Option<usize>,
    /// Filhos.
    pub children: Vec<usize>,
    /// Transformação local.
    pub local: Transform,
    /// Matriz do mundo.
    pub world: Mat4,
    /// Malha glTF referenciada.
    pub mesh: Option<usize>,
    /// Skin referenciada.
    pub skin: Option<usize>,
    /// Custom properties (`extras`), valores como texto.
    pub extras: BTreeMap<String, String>,
}

/// Malha de um nó, em espaço do mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedMesh {
    /// Nome da malha (ou do nó).
    pub name: String,
    /// Nó dono.
    pub node: usize,
    /// Triângulos.
    pub mesh: TriMesh,
    /// Deformada por skin.
    pub skinned: bool,
    /// O nó é um marcador (não é voxelizado).
    pub is_marker: bool,
}

/// Skin (armação).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedSkin {
    /// Nome.
    pub name: String,
    /// Nós das juntas.
    pub joints: Vec<usize>,
    /// Matriz do mundo de cada junta na pose de ligação (inversa da IBM).
    pub bind_world: Vec<Mat4>,
}

/// Interpolação de uma trilha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpolation {
    /// Linear (slerp nas rotações).
    #[default]
    Linear,
    /// Degrau.
    Step,
    /// Spline cúbica (as tangentes do glTF são descartadas; amostrada como linear).
    CubicSpline,
}

/// Chave de animação.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key<T> {
    /// Tempo, s.
    pub time: f32,
    /// Valor.
    pub value: T,
}

/// Valores interpoláveis.
pub trait Interpolate: Copy {
    /// Interpola de `a` para `b` com `t` em [0, 1].
    fn interpolate(a: Self, b: Self, t: f32) -> Self;
}

impl Interpolate for Vec3 {
    fn interpolate(a: Self, b: Self, t: f32) -> Self {
        a.lerp(b, t)
    }
}

impl Interpolate for Quat {
    fn interpolate(a: Self, b: Self, t: f32) -> Self {
        a.slerp(b, t).normalize()
    }
}

/// Canal de uma propriedade (translação, rotação ou escala).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Channel<T> {
    /// Interpolação.
    pub interpolation: Interpolation,
    /// Chaves em ordem de tempo.
    pub keys: Vec<Key<T>>,
}

impl<T: Interpolate> Channel<T> {
    /// Valor no tempo `t` (preso às pontas).
    pub fn sample(&self, t: f32) -> Option<T> {
        let first = self.keys.first()?;
        if t <= first.time || self.keys.len() == 1 {
            return Some(first.value);
        }
        let last = self.keys[self.keys.len() - 1];
        if t >= last.time {
            return Some(last.value);
        }
        let i = self.keys.partition_point(|k| k.time <= t).max(1);
        let (a, b) = (self.keys[i - 1], self.keys[i]);
        if self.interpolation == Interpolation::Step {
            return Some(a.value);
        }
        let span = (b.time - a.time).max(1e-9);
        Some(T::interpolate(a.value, b.value, (t - a.time) / span))
    }
}

/// Trilha de um nó/osso.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeTrack {
    /// Nome do nó/osso.
    pub node: String,
    /// Índice do nó.
    pub node_index: usize,
    /// Translação local.
    pub translation: Option<Channel<Vec3>>,
    /// Rotação local.
    pub rotation: Option<Channel<Quat>>,
    /// Escala local.
    pub scale: Option<Channel<Vec3>>,
}

impl NodeTrack {
    /// Transformação local no tempo `t`, partindo de `rest` para as propriedades sem canal.
    pub fn sample(&self, t: f32, rest: &Transform) -> Transform {
        Transform {
            translation: self
                .translation
                .as_ref()
                .and_then(|c| c.sample(t))
                .unwrap_or(rest.translation),
            rotation: self
                .rotation
                .as_ref()
                .and_then(|c| c.sample(t))
                .unwrap_or(rest.rotation),
            scale: self
                .scale
                .as_ref()
                .and_then(|c| c.sample(t))
                .unwrap_or(rest.scale),
        }
    }
}

/// Animação importada (a conversão para o clipe do `bodies` é feita depois).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImportedAnimation {
    /// Nome.
    pub name: String,
    /// Duração (maior tempo de chave), s.
    pub duration: f32,
    /// Trilhas por nó, em ordem de índice do nó.
    pub tracks: Vec<NodeTrack>,
}

impl ImportedAnimation {
    /// Trilha pelo nome do nó/osso.
    pub fn track(&self, node: &str) -> Option<&NodeTrack> {
        self.tracks.iter().find(|t| t.node == node)
    }
}

/// Cena glTF importada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportedScene {
    /// Nós.
    pub nodes: Vec<ImportedNode>,
    /// Malhas por nó, em espaço do mundo.
    pub meshes: Vec<ImportedMesh>,
    /// Materiais usados (sem `mb:`), em ordem de aparição.
    pub materials: Vec<String>,
    /// Marcadores.
    pub markers: Vec<Marker>,
    /// Skins.
    pub skins: Vec<ImportedSkin>,
    /// Animações.
    pub animations: Vec<ImportedAnimation>,
}

fn mat4_to_transform(m: &Mat4) -> Transform {
    let (scale, rotation, translation) = m.to_scale_rotation_translation();
    Transform {
        translation,
        rotation,
        scale,
    }
}

fn json_to_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Lê um `.glb` ou `.gltf` do disco (buffers externos relativos à pasta do arquivo).
pub fn import_gltf(path: &Path) -> Result<ImportedScene, ImportError> {
    let bytes = std::fs::read(path).map_err(|e| ImportError::io(path, e))?;
    import_gltf_slice(&bytes, path.parent())
}

/// Lê um glTF/GLB da memória. Imagens não são decodificadas.
pub fn import_gltf_slice(bytes: &[u8], base: Option<&Path>) -> Result<ImportedScene, ImportError> {
    let gltf::Gltf { document, blob } =
        gltf::Gltf::from_slice(bytes).map_err(|e| ImportError::Gltf(e.to_string()))?;
    let buffers = gltf::import_buffers(&document, base, blob)
        .map_err(|e| ImportError::Gltf(e.to_string()))?;
    let tamanhos: Vec<usize> = buffers.iter().map(|b| b.len()).collect();
    crate::modelo::documento::conferir_intervalos(bytes, &tamanhos).map_err(ImportError::Gltf)?;
    let get = |b: gltf::Buffer| buffers.get(b.index()).map(|d| &d[..]);

    // nós e hierarquia
    let n = document.nodes().len();
    let mut parent = vec![None; n];
    for node in document.nodes() {
        for c in node.children() {
            parent[c.index()] = Some(node.index());
        }
    }
    let mut nodes: Vec<ImportedNode> = document
        .nodes()
        .map(|node| {
            let (t, r, s) = node.transform().decomposed();
            let extras = node
                .extras()
                .as_ref()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw.get()).ok())
                .and_then(|v| match v {
                    serde_json::Value::Object(map) => Some(
                        map.iter()
                            .map(|(k, v)| (k.clone(), json_to_text(v)))
                            .collect::<BTreeMap<_, _>>(),
                    ),
                    _ => None,
                })
                .unwrap_or_default();
            ImportedNode {
                name: node
                    .name()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("no_{}", node.index())),
                parent: parent[node.index()],
                children: node.children().map(|c| c.index()).collect(),
                local: Transform {
                    translation: Vec3::from_array(t),
                    rotation: Quat::from_array(r).normalize(),
                    scale: Vec3::from_array(s),
                },
                world: Mat4::IDENTITY,
                mesh: node.mesh().map(|m| m.index()),
                skin: node.skin().map(|s| s.index()),
                extras,
            }
        })
        .collect();
    // matrizes do mundo (raízes primeiro, em profundidade, ordem fixa)
    let mut stack: Vec<(usize, Mat4)> = (0..n)
        .rev()
        .filter(|&i| parent[i].is_none())
        .map(|i| (i, Mat4::IDENTITY))
        .collect();
    let mut visited = vec![false; n];
    while let Some((i, pm)) = stack.pop() {
        if visited[i] {
            continue;
        }
        visited[i] = true;
        let w = pm * nodes[i].local.matrix();
        nodes[i].world = w;
        for &c in nodes[i].children.iter().rev() {
            stack.push((c, w));
        }
    }

    // marcadores
    let mut markers = Vec::new();
    let mut is_marker = vec![false; n];
    for (i, node) in nodes.iter().enumerate() {
        let Some(key) = MARKER_KEYS.iter().find(|k| node.extras.contains_key(**k)) else {
            continue;
        };
        is_marker[i] = true;
        let props = node
            .extras
            .iter()
            .filter(|(k, _)| k.as_str() != *key)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        markers.push(Marker {
            name: node.name.clone(),
            kind: node.extras[*key].clone(),
            transform: mat4_to_transform(&node.world),
            props,
        });
    }

    // skins
    let mut skins = Vec::new();
    for skin in document.skins() {
        let joints: Vec<usize> = skin.joints().map(|j| j.index()).collect();
        let reader = skin.reader(get);
        let ibms: Option<Vec<Mat4>> = reader
            .read_inverse_bind_matrices()
            .map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect());
        let bind_world = joints
            .iter()
            .enumerate()
            .map(|(k, &j)| match ibms.as_ref().and_then(|v| v.get(k)) {
                Some(ibm) if ibm.determinant().abs() > 1e-12 => ibm.inverse(),
                _ => nodes[j].world,
            })
            .collect();
        skins.push(ImportedSkin {
            name: skin
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("skin_{}", skin.index())),
            joints,
            bind_world,
        });
    }

    // o que a cena desenha: colisor e nível de detalhe ocupariam o mesmo volume duas vezes
    let mut na_cena = vec![false; n];
    match document
        .default_scene()
        .or_else(|| document.scenes().next())
    {
        Some(cena) => {
            let mut pilha: Vec<usize> = cena.nodes().map(|x| x.index()).collect();
            while let Some(i) = pilha.pop() {
                if !std::mem::replace(&mut na_cena[i], true) {
                    pilha.extend(&nodes[i].children);
                }
            }
        }
        None => na_cena.fill(true),
    }
    let chave = |i: usize, nome: &str| (nodes[i].parent, nome.to_ascii_lowercase());
    let principais: BTreeSet<_> = (0..n)
        .filter(|i| nodes[*i].mesh.is_some())
        .filter_map(|i| match nome_lod(&nodes[i].name) {
            None => Some(chave(i, &nodes[i].name)),
            Some((base, 0)) => Some(chave(i, base)),
            Some(_) => None,
        })
        .collect();
    let desenhado = |i: usize| {
        let nome = &nodes[i].name;
        let nivel = nome_lod(nome).is_some_and(|(b, k)| k > 0 && principais.contains(&chave(i, b)));
        na_cena[i] && !nivel && !nome.to_ascii_lowercase().ends_with(visual::SUFIXO_COLISOR)
    };

    // malhas
    let mut meshes = Vec::new();
    let mut materials: Vec<String> = Vec::new();
    for node in document.nodes() {
        let Some(mesh) = node.mesh() else { continue };
        let ni = node.index();
        if !desenhado(ni) {
            continue;
        }
        let world = nodes[ni].world;
        // matrizes de skinning: mundo(junta) · IBM
        let skin_mats: Option<Vec<Mat4>> = node.skin().map(|skin| {
            let reader = skin.reader(get);
            let ibms: Vec<Mat4> = reader
                .read_inverse_bind_matrices()
                .map(|it| it.map(|m| Mat4::from_cols_array_2d(&m)).collect())
                .unwrap_or_default();
            skin.joints()
                .enumerate()
                .map(|(k, j)| {
                    nodes[j.index()].world * ibms.get(k).copied().unwrap_or(Mat4::IDENTITY)
                })
                .collect()
        });
        let mut tm = TriMesh::new();
        for prim in mesh.primitives() {
            let reader = prim.reader(get);
            let Some(pos_iter) = reader.read_positions() else {
                continue;
            };
            let local: Vec<Vec3> = pos_iter.map(Vec3::from_array).collect();
            let joints: Option<Vec<[u16; 4]>> =
                reader.read_joints(0).map(|j| j.into_u16().collect());
            let weights: Option<Vec<[f32; 4]>> =
                reader.read_weights(0).map(|w| w.into_f32().collect());
            let positions: Vec<Vec3> = match (&skin_mats, &joints, &weights) {
                (Some(mats), Some(js), Some(ws)) => local
                    .iter()
                    .enumerate()
                    .map(|(vi, v)| {
                        let (j, w) = (js.get(vi), ws.get(vi));
                        let (Some(j), Some(w)) = (j, w) else {
                            return world.transform_point3(*v);
                        };
                        let mut acc = Vec3::ZERO;
                        let mut wsum = 0.0;
                        for k in 0..4 {
                            if w[k] > 0.0
                                && let Some(m) = mats.get(j[k] as usize)
                            {
                                acc += m.transform_point3(*v) * w[k];
                                wsum += w[k];
                            }
                        }
                        if wsum > 1e-6 {
                            acc / wsum
                        } else {
                            world.transform_point3(*v)
                        }
                    })
                    .collect(),
                _ => local.iter().map(|v| world.transform_point3(*v)).collect(),
            };
            let indices: Vec<u32> = match reader.read_indices() {
                Some(ix) => ix.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            let tris: Vec<[u32; 3]> = match prim.mode() {
                gltf::mesh::Mode::Triangles => indices.as_chunks::<3>().0.to_vec(),
                gltf::mesh::Mode::TriangleStrip => (2..indices.len())
                    .map(|i| {
                        if i % 2 == 0 {
                            [indices[i - 2], indices[i - 1], indices[i]]
                        } else {
                            [indices[i - 1], indices[i - 2], indices[i]]
                        }
                    })
                    .collect(),
                gltf::mesh::Mode::TriangleFan => (2..indices.len())
                    .map(|i| [indices[0], indices[i - 1], indices[i]])
                    .collect(),
                _ => continue,
            };
            let mat_name = normalize_material_name(prim.material().name());
            if !materials.contains(&mat_name) {
                materials.push(mat_name.clone());
            }
            for t in tris {
                let (Some(a), Some(b), Some(c)) = (
                    positions.get(t[0] as usize),
                    positions.get(t[1] as usize),
                    positions.get(t[2] as usize),
                ) else {
                    return Err(ImportError::Gltf(format!(
                        "malha `{}` com índice fora dos vértices",
                        mesh.name().unwrap_or("?")
                    )));
                };
                tm.push_triangle(*a, *b, *c, &mat_name);
            }
        }
        meshes.push(ImportedMesh {
            name: mesh
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| nodes[ni].name.clone()),
            node: ni,
            mesh: tm,
            skinned: skin_mats.is_some(),
            is_marker: is_marker[ni],
        });
    }

    // animações
    let mut animations = Vec::new();
    for anim in document.animations() {
        let mut tracks: BTreeMap<usize, NodeTrack> = BTreeMap::new();
        let mut duration = 0.0f32;
        for ch in anim.channels() {
            let target = ch.target().node().index();
            let interpolation = match ch.sampler().interpolation() {
                gltf::animation::Interpolation::Linear => Interpolation::Linear,
                gltf::animation::Interpolation::Step => Interpolation::Step,
                gltf::animation::Interpolation::CubicSpline => Interpolation::CubicSpline,
            };
            let reader = ch.reader(get);
            let Some(inputs) = reader.read_inputs() else {
                continue;
            };
            let times: Vec<f32> = inputs.collect();
            if let Some(&last) = times.last() {
                duration = duration.max(last);
            }
            // spline cúbica: (tangente de entrada, valor, tangente de saída) por chave
            let pick = |k: usize| {
                if interpolation == Interpolation::CubicSpline {
                    3 * k + 1
                } else {
                    k
                }
            };
            let track = tracks.entry(target).or_insert_with(|| NodeTrack {
                node: nodes[target].name.clone(),
                node_index: target,
                translation: None,
                rotation: None,
                scale: None,
            });
            match reader.read_outputs() {
                Some(gltf::animation::util::ReadOutputs::Translations(it)) => {
                    let v: Vec<Vec3> = it.map(Vec3::from_array).collect();
                    track.translation = Some(Channel {
                        interpolation,
                        keys: keys_from(&times, &v, pick),
                    });
                }
                Some(gltf::animation::util::ReadOutputs::Rotations(it)) => {
                    let v: Vec<Quat> = it
                        .into_f32()
                        .map(|q| Quat::from_array(q).normalize())
                        .collect();
                    track.rotation = Some(Channel {
                        interpolation,
                        keys: keys_from(&times, &v, pick),
                    });
                }
                Some(gltf::animation::util::ReadOutputs::Scales(it)) => {
                    let v: Vec<Vec3> = it.map(Vec3::from_array).collect();
                    track.scale = Some(Channel {
                        interpolation,
                        keys: keys_from(&times, &v, pick),
                    });
                }
                _ => {}
            }
        }
        animations.push(ImportedAnimation {
            name: anim
                .name()
                .map(str::to_string)
                .unwrap_or_else(|| format!("animacao_{}", anim.index())),
            duration,
            tracks: tracks.into_values().collect(),
        });
    }

    let mut cena = ImportedScene {
        nodes,
        meshes,
        materials,
        markers,
        skins,
        animations,
    };
    cena.girar_frente();
    Ok(cena)
}

fn keys_from<T: Copy>(times: &[f32], values: &[T], pick: impl Fn(usize) -> usize) -> Vec<Key<T>> {
    times
        .iter()
        .enumerate()
        .filter_map(|(k, &time)| values.get(pick(k)).map(|&value| Key { time, value }))
        .collect()
}

/// Rotação da frente dos modelos importados (-Z) para a do `bodies` (frente +X, cima +Y, direita +Z):
/// -90° em torno de Y.
pub fn gltf_to_engine_body() -> Quat {
    Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2)
}

/// Desloca um corpo para a origem ficar entre os pés: menor y = 0 e (x, z) = média das pontas
/// mais baixas (até 5 cm acima do mínimo). Devolve o deslocamento aplicado.
pub fn put_origin_between_feet(def: &mut BodyDef) -> Vec3 {
    let mut min_y = f32::INFINITY;
    for b in &def.bones {
        min_y = min_y.min(b.head.y).min(b.tail.y);
    }
    if !min_y.is_finite() {
        return Vec3::ZERO;
    }
    let mut acc = Vec3::ZERO;
    let mut n = 0.0;
    for b in &def.bones {
        for p in [b.head, b.tail] {
            if p.y <= min_y + 0.05 {
                acc += p;
                n += 1.0;
            }
        }
    }
    let feet = if n > 0.0 { acc / n } else { Vec3::ZERO };
    let shift = Vec3::new(-feet.x, -min_y, -feet.z);
    let xf = Transform::from_translation(shift);
    *def = generators::transform_body_def(def, &xf);
    shift
}

fn girar_transform(t: &mut Transform) {
    t.translation = girar_vetor(t.translation);
    t.rotation = girar_rotacao(t.rotation);
}

impl ImportedScene {
    /// Vira a cena 180° em Y, em todos os espaços locais, como [`visual::Modelo::girar_frente`].
    fn girar_frente(&mut self) {
        for n in &mut self.nodes {
            girar_transform(&mut n.local);
            n.world = girar_matriz(n.world);
        }
        for p in self.meshes.iter_mut().flat_map(|m| &mut m.mesh.positions) {
            *p = girar_vetor(*p);
        }
        for m in &mut self.markers {
            girar_transform(&mut m.transform);
        }
        for m in self.skins.iter_mut().flat_map(|s| &mut s.bind_world) {
            *m = girar_matriz(*m);
        }
        for t in self.animations.iter_mut().flat_map(|a| &mut a.tracks) {
            for k in t.translation.iter_mut().flat_map(|c| &mut c.keys) {
                k.value = girar_vetor(k.value);
            }
            for k in t.rotation.iter_mut().flat_map(|c| &mut c.keys) {
                k.value = girar_rotacao(k.value);
            }
        }
    }

    /// Índice do nó pelo nome.
    pub fn node(&self, name: &str) -> Option<usize> {
        self.nodes.iter().position(|n| n.name == name)
    }

    /// Triângulos de todas as malhas não marcadoras.
    pub fn triangle_count(&self) -> usize {
        self.meshes
            .iter()
            .filter(|m| !m.is_marker)
            .map(|m| m.mesh.triangle_count())
            .sum()
    }

    /// Converte uma skin em definição de corpo (ossos com hierarquia, juntas esféricas).
    ///
    /// - `head` = posição da junta na pose de ligação; `tail` = cabeça do filho mais alinhado
    ///   ao eixo +Y local da junta (eixo do osso no Blender) ou, numa folha, `head` + eixo Y
    ///   com 60% do comprimento do pai (mínimo 5 cm).
    /// - Eixos convertidos com [`gltf_to_engine_body`] e origem entre os pés.
    /// - Massa: 70 kg repartidos pelo comprimento dos ossos; raio = 12% do comprimento.
    /// - Juntas: `Ball { cone: 1,2 rad }` (o glTF não traz limites; o `bodies` refina).
    pub fn skin_body_def(&self, skin: usize) -> Option<BodyDef> {
        let sk = self.skins.get(skin)?;
        let rot = gltf_to_engine_body();
        let k = sk.joints.len();
        let joint_slot: BTreeMap<usize, usize> =
            sk.joints.iter().enumerate().map(|(i, &j)| (j, i)).collect();
        let parent_of = |slot: usize| -> Option<usize> {
            let mut p = self.nodes.get(sk.joints[slot])?.parent;
            while let Some(pi) = p {
                if let Some(&s) = joint_slot.get(&pi) {
                    return Some(s);
                }
                p = self.nodes[pi].parent;
            }
            None
        };
        let heads: Vec<Vec3> = sk
            .bind_world
            .iter()
            .map(|m| rot * m.transform_point3(Vec3::ZERO))
            .collect();
        let yaxis: Vec<Vec3> = sk
            .bind_world
            .iter()
            .map(|m| (rot * m.transform_vector3(Vec3::Y)).normalize_or(Vec3::Y))
            .collect();
        let parents: Vec<Option<usize>> = (0..k).map(parent_of).collect();
        // ordem topológica: pais antes dos filhos
        let mut order = Vec::with_capacity(k);
        let mut placed = vec![false; k];
        while order.len() < k {
            let before = order.len();
            for i in 0..k {
                if !placed[i] && parents[i].is_none_or(|p| placed[p]) {
                    placed[i] = true;
                    order.push(i);
                }
            }
            if order.len() == before {
                // ciclo (arquivo inválido): coloca o resto como raízes
                for (i, p) in placed.iter_mut().enumerate() {
                    if !*p {
                        *p = true;
                        order.push(i);
                    }
                }
            }
        }
        let new_index: BTreeMap<usize, usize> =
            order.iter().enumerate().map(|(ni, &s)| (s, ni)).collect();
        let mut tails = vec![Vec3::ZERO; k];
        let mut lengths = vec![0.0f32; k];
        for &s in &order {
            let children: Vec<usize> = (0..k).filter(|&c| parents[c] == Some(s)).collect();
            let best = children
                .iter()
                .filter(|&&c| (heads[c] - heads[s]).length() > 1e-4)
                .max_by(|&&a, &&b| {
                    let da = (heads[a] - heads[s]).normalize().dot(yaxis[s]);
                    let db = (heads[b] - heads[s]).normalize().dot(yaxis[s]);
                    da.total_cmp(&db).then(b.cmp(&a))
                });
            tails[s] = match best {
                Some(&c) => heads[c],
                None => {
                    let pl = parents[s].map(|p| lengths[p]).unwrap_or(0.1);
                    heads[s] + yaxis[s] * (pl * 0.6).max(0.05)
                }
            };
            lengths[s] = (tails[s] - heads[s]).length();
        }
        let total_len: f32 = lengths.iter().sum::<f32>().max(1e-6);
        let total_mass = BodyParams::default().mass;
        let bones: Vec<BoneDef> = order
            .iter()
            .map(|&s| BoneDef {
                name: self.nodes[sk.joints[s]].name.clone(),
                parent: parents[s].map(|p| new_index[&p]),
                head: heads[s],
                tail: tails[s],
                radius: (lengths[s] * 0.12).clamp(0.01, 0.08),
                mass: total_mass * lengths[s] / total_len,
                material: "osso".into(),
            })
            .collect();
        let joints: Vec<JointDef> = bones
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                b.parent.map(|p| JointDef {
                    name: b.name.clone(),
                    parent: p,
                    child: i,
                    anchor: b.head,
                    kind: JointKind::Ball { cone: 1.2 },
                })
            })
            .collect();
        let head_bone = bones
            .iter()
            .position(|b| b.name.to_lowercase().contains("head"));
        let mut def = BodyDef {
            version: bodies::BODY_FORMAT_VERSION,
            name: sk.name.clone(),
            params: BodyParams::default(),
            bones,
            joints,
            muscles: Vec::new(),
            flesh: Some(FleshDef::default()),
            head_bone,
            eye_offset: Vec3::ZERO,
        };
        put_origin_between_feet(&mut def);
        let top = def
            .bones
            .iter()
            .map(|b| b.head.y.max(b.tail.y))
            .fold(0.0, f32::max);
        def.params.height = top;
        if let Some(h) = def.head_bone {
            let b = &def.bones[h];
            def.eye_offset = (b.head + b.tail) * 0.5 + Vec3::X * 0.08;
        }
        Some(def)
    }

    /// Converte a cena em asset de partículas: cada malha não marcadora é voxelizada
    /// separadamente (ligações só dentro de cada malha) e mesclada; marcadores e corpos das
    /// skins entram no asset.
    pub fn to_particle_asset(
        &self,
        name: &str,
        opts: &VoxelOptions,
    ) -> Result<ParticleAsset, ImportError> {
        let mut asset = ParticleAsset::new(name);
        for m in self.meshes.iter().filter(|m| !m.is_marker) {
            if m.mesh.triangles.is_empty() {
                continue;
            }
            let part = voxelize(&m.mesh, &m.name, opts)?;
            asset.merge(&part, &Transform::IDENTITY);
        }
        asset.markers = self.markers.clone();
        for i in 0..self.skins.len() {
            if let Some(def) = self.skin_body_def(i) {
                asset.bodies.push(def);
            }
        }
        Ok(asset)
    }
}
