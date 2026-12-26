//! Preenchimento de volume com partículas: camadas de material por profundidade, opções de
//! ligação e a retícula regular ([`LatticeBuilder`]) usada pelo SDF, pelas árvores, pelas rochas e
//! pela voxelização de malhas do crate `import`.
//!
//! Convenção da retícula: a célula `c = [i, j, k]` tem centro em `origem + c * espaçamento`
//! (grade alinhada ao mundo, de modo que mudar os limites não desloca as partículas). Cada célula
//! ocupada vira uma partícula de raio `espaçamento / 2` (ou o raio pedido para a célula) e as
//! ligações saem entre células vizinhas.

use crate::asset::{AssetLink, AssetParticle, AssetShapeGroup, ParticleAsset};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::{DistanceKind, Phase};
use std::collections::BTreeMap;

/// Material composto por profundidade: lista de `(profundidade máxima em m, nome do material)`,
/// da superfície para dentro. Uma partícula com profundidade `d` recebe o material da primeira
/// camada com `d <= profundidade máxima`; abaixo da última camada vale o material da última.
///
/// Em RON: `[(0.03, "casca"), (1000.0, "carvalho")]`. A ligação com os compostos
/// `*.composite.ron` do crate `materials` é feita depois, convertendo-os para este tipo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DepthLayers {
    /// Camadas `(profundidade máxima, material)`, em ordem crescente de profundidade.
    pub layers: Vec<(f32, String)>,
}

impl DepthLayers {
    /// Lista vazia (todo ponto cai no `desconhecido`).
    pub fn new() -> Self {
        Self { layers: Vec::new() }
    }

    /// Acrescenta uma camada que vai até `max_depth` metros de profundidade.
    pub fn with(mut self, max_depth: f32, material: impl Into<String>) -> Self {
        self.layers.push((max_depth, material.into()));
        self
    }

    /// Material na profundidade `depth` (m, 0 = superfície).
    pub fn material_at(&self, depth: f32) -> &str {
        for (max, name) in &self.layers {
            if depth <= *max {
                return name;
            }
        }
        self.layers
            .last()
            .map(|(_, n)| n.as_str())
            .unwrap_or(materials::UNKNOWN_MATERIAL)
    }

    /// Quantidade de camadas.
    pub fn len(&self) -> usize {
        self.layers.len()
    }

    /// Sem camadas.
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// Nomes dos materiais, da superfície para dentro.
    pub fn materials(&self) -> impl Iterator<Item = &str> {
        self.layers.iter().map(|(_, n)| n.as_str())
    }
}

/// De onde vem o material de cada partícula ao preencher um volume.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MaterialFill {
    /// Um único material no volume todo.
    Unico(String),
    /// Camadas por profundidade.
    Camadas(DepthLayers),
}

impl Default for MaterialFill {
    fn default() -> Self {
        Self::Unico("pedra".into())
    }
}

impl MaterialFill {
    /// Material na profundidade `depth`.
    pub fn material_at(&self, depth: f32) -> &str {
        match self {
            Self::Unico(name) => name,
            Self::Camadas(layers) => layers.material_at(depth),
        }
    }
}

impl From<&str> for MaterialFill {
    fn from(name: &str) -> Self {
        Self::Unico(name.to_string())
    }
}

impl From<String> for MaterialFill {
    fn from(name: String) -> Self {
        Self::Unico(name)
    }
}

impl From<DepthLayers> for MaterialFill {
    fn from(layers: DepthLayers) -> Self {
        Self::Camadas(layers)
    }
}

/// Tipo de ligação entre partículas vizinhas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BondKind {
    /// Sem ligações (granular, poeira).
    Nenhuma,
    /// Rígida (compliance 0) e inquebrável.
    #[default]
    Rigida,
    /// Mole: rigidez `rigidez` (0..1), inquebrável.
    Mole,
    /// Quebrável: rigidez `rigidez`, quebra acima de `deformacao_quebra`.
    Quebravel,
}

/// Quais vizinhas da retícula recebem ligação.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Neighborhood {
    /// 6 vizinhas pelas faces (não resiste a cisalhamento sozinho).
    Faces,
    /// 18 vizinhas (faces + arestas): resiste a cisalhamento.
    #[default]
    Arestas,
    /// 26 vizinhas (faces + arestas + vértices).
    Completa,
}

impl Neighborhood {
    /// Metade dos deslocamentos de vizinhança (cada par aparece uma vez), em ordem fixa.
    pub fn half_offsets(self) -> Vec<[i32; 3]> {
        let max = match self {
            Self::Faces => 1,
            Self::Arestas => 2,
            Self::Completa => 3,
        };
        let mut out = Vec::new();
        for dx in -1..=1i32 {
            for dy in -1..=1i32 {
                for dz in -1..=1i32 {
                    let o = [dx, dy, dz];
                    let l1 = dx.abs() + dy.abs() + dz.abs();
                    if l1 == 0 || l1 > max {
                        continue;
                    }
                    if o.iter().copied().find(|&c| c != 0).unwrap_or(0) > 0 {
                        out.push(o);
                    }
                }
            }
        }
        out
    }
}

/// Grupo de shape matching criado junto com o volume.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeGroupOptions {
    /// Rigidez do grupo, 0..1 (1 = rígido).
    pub rigidez: f32,
    /// O grupo pode fraturar quando as ligações quebram.
    pub fratura: bool,
}

impl Default for ShapeGroupOptions {
    fn default() -> Self {
        Self {
            rigidez: 1.0,
            fratura: false,
        }
    }
}

/// Opções de ligação de um volume preenchido.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BondOptions {
    /// Tipo de ligação.
    pub tipo: BondKind,
    /// Rigidez 0..1 (usada por `Mole` e `Quebravel`; `Rigida` é sempre 1).
    pub rigidez: f32,
    /// Deformação relativa de quebra (só `Quebravel`).
    pub deformacao_quebra: f32,
    /// Vizinhança ligada.
    pub vizinhanca: Neighborhood,
    /// Grupo de shape matching com todas as partículas (opcional).
    pub grupo_rigido: Option<ShapeGroupOptions>,
}

impl Default for BondOptions {
    fn default() -> Self {
        Self {
            tipo: BondKind::Rigida,
            rigidez: 1.0,
            deformacao_quebra: 0.05,
            vizinhanca: Neighborhood::Arestas,
            grupo_rigido: None,
        }
    }
}

impl BondOptions {
    /// Sem ligações.
    pub fn none() -> Self {
        Self {
            tipo: BondKind::Nenhuma,
            ..Self::default()
        }
    }

    /// Ligações rígidas.
    pub fn rigid() -> Self {
        Self::default()
    }

    /// Ligações moles com rigidez `stiffness` (0..1).
    pub fn soft(stiffness: f32) -> Self {
        Self {
            tipo: BondKind::Mole,
            rigidez: stiffness,
            ..Self::default()
        }
    }

    /// Ligações quebráveis.
    pub fn breakable(stiffness: f32, break_strain: f32) -> Self {
        Self {
            tipo: BondKind::Quebravel,
            rigidez: stiffness,
            deformacao_quebra: break_strain,
            ..Self::default()
        }
    }

    /// Mesmas opções com outra vizinhança.
    pub fn with_neighborhood(mut self, n: Neighborhood) -> Self {
        self.vizinhanca = n;
        self
    }

    /// Mesmas opções com um grupo de shape matching.
    pub fn with_shape_group(mut self, stiffness: f32, fracture: bool) -> Self {
        self.grupo_rigido = Some(ShapeGroupOptions {
            rigidez: stiffness,
            fratura: fracture,
        });
        self
    }

    /// Parâmetros da ligação estrutural resultante (`None` = não ligar).
    pub fn link_spec(&self) -> Option<LinkSpec> {
        let (stiffness, break_strain) = match self.tipo {
            BondKind::Nenhuma => return None,
            BondKind::Rigida => (1.0, f32::INFINITY),
            BondKind::Mole => (self.rigidez.clamp(0.0, 1.0), f32::INFINITY),
            BondKind::Quebravel => (
                self.rigidez.clamp(0.0, 1.0),
                self.deformacao_quebra.max(1e-4),
            ),
        };
        Some(LinkSpec {
            kind: DistanceKind::Structural,
            stiffness,
            break_strain,
        })
    }
}

/// Parâmetros de uma ligação a criar entre duas células.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinkSpec {
    /// Papel da ligação.
    pub kind: DistanceKind,
    /// Rigidez 0..1.
    pub stiffness: f32,
    /// Deformação de quebra (`INFINITY` = nunca).
    pub break_strain: f32,
}

/// Conteúdo de uma célula ocupada da retícula.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatticeCell {
    /// Profundidade a partir da superfície, m.
    pub depth: f32,
    /// Índice do material na paleta do [`LatticeBuilder`].
    pub material: u16,
    /// Fase inicial.
    pub phase: Phase,
    /// Raio da partícula, m.
    pub radius: f32,
    /// Etiqueta livre de quem constrói (ex.: 0 = madeira, 1 = folha), usada para escolher a
    /// ligação entre duas células.
    pub tag: u8,
}

/// Construtor de asset sobre uma retícula regular esparsa (ordem determinística).
#[derive(Clone, Debug)]
pub struct LatticeBuilder {
    asset: ParticleAsset,
    origin: Vec3,
    spacing: f32,
    cells: BTreeMap<[i32; 3], LatticeCell>,
}

impl LatticeBuilder {
    /// Nova retícula com centro da célula `[0, 0, 0]` em `origin` e lado `spacing` (m).
    pub fn new(name: &str, origin: Vec3, spacing: f32) -> Self {
        let asset = ParticleAsset {
            version: crate::ASSET_FORMAT_VERSION,
            name: name.to_string(),
            ..ParticleAsset::default()
        };
        Self {
            asset,
            origin,
            spacing: spacing.max(1e-6),
            cells: BTreeMap::new(),
        }
    }

    /// Lado da célula, m.
    pub fn spacing(&self) -> f32 {
        self.spacing
    }

    /// Centro da célula `[0, 0, 0]`.
    pub fn origin(&self) -> Vec3 {
        self.origin
    }

    /// Célula que contém o ponto `p`.
    pub fn cell_of(&self, p: Vec3) -> [i32; 3] {
        let f = ((p - self.origin) / self.spacing).round();
        [f.x as i32, f.y as i32, f.z as i32]
    }

    /// Centro da célula `c`.
    pub fn center(&self, c: [i32; 3]) -> Vec3 {
        self.origin + Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.spacing
    }

    /// Índice do material na paleta (acrescenta se faltar).
    pub fn material(&mut self, name: &str) -> u16 {
        self.asset.material_index(name)
    }

    /// Ocupa (ou sobrescreve) a célula `c`.
    pub fn set(&mut self, c: [i32; 3], cell: LatticeCell) {
        self.cells.insert(c, cell);
    }

    /// Ocupa a célula `c` só se ela estiver vazia ou com profundidade menor. Devolve se a
    /// célula foi escrita.
    pub fn set_deeper(&mut self, c: [i32; 3], cell: LatticeCell) -> bool {
        match self.cells.get_mut(&c) {
            Some(old) if old.depth >= cell.depth => false,
            Some(old) => {
                *old = cell;
                true
            }
            None => {
                self.cells.insert(c, cell);
                true
            }
        }
    }

    /// Conteúdo da célula `c`.
    pub fn get(&self, c: [i32; 3]) -> Option<&LatticeCell> {
        self.cells.get(&c)
    }

    /// A célula `c` está ocupada.
    pub fn contains(&self, c: [i32; 3]) -> bool {
        self.cells.contains_key(&c)
    }

    /// Esvazia a célula `c`.
    pub fn remove(&mut self, c: [i32; 3]) -> Option<LatticeCell> {
        self.cells.remove(&c)
    }

    /// Células ocupadas.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Nenhuma célula ocupada.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Células ocupadas em ordem determinística.
    pub fn cells(&self) -> impl Iterator<Item = (&[i32; 3], &LatticeCell)> {
        self.cells.iter()
    }

    /// Fecha o asset ligando vizinhas com as [`BondOptions`] (todas as células iguais).
    pub fn finish_with_bonds(self, bonds: &BondOptions) -> ParticleAsset {
        let spec = bonds.link_spec();
        let group = bonds.grupo_rigido;
        self.finish(bonds.vizinhanca, |_, _| spec, group)
    }

    /// Fecha o asset: uma partícula por célula (ordem da chave), ligação entre vizinhas
    /// decidida por `link(a, b)` e, se pedido, um grupo de shape matching com tudo.
    pub fn finish(
        self,
        neighborhood: Neighborhood,
        link: impl Fn(&LatticeCell, &LatticeCell) -> Option<LinkSpec>,
        group: Option<ShapeGroupOptions>,
    ) -> ParticleAsset {
        let mut asset = self.asset;
        let mut index: BTreeMap<[i32; 3], u32> = BTreeMap::new();
        asset.particles.reserve(self.cells.len());
        for (c, cell) in &self.cells {
            let pos = self.origin + Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) * self.spacing;
            index.insert(*c, asset.particles.len() as u32);
            asset.particles.push(AssetParticle {
                pos,
                radius: cell.radius,
                material: cell.material,
                phase: cell.phase,
                depth: cell.depth,
            });
        }
        let offsets = neighborhood.half_offsets();
        for (c, cell) in &self.cells {
            let a = index[c];
            for o in &offsets {
                let n = [c[0] + o[0], c[1] + o[1], c[2] + o[2]];
                let Some(&b) = index.get(&n) else { continue };
                let Some(other) = self.cells.get(&n) else {
                    continue;
                };
                if let Some(spec) = link(cell, other) {
                    asset.links.push(AssetLink {
                        a,
                        b,
                        kind: spec.kind,
                        stiffness: spec.stiffness,
                        break_strain: spec.break_strain,
                    });
                }
            }
        }
        if let Some(g) = group
            && asset.particles.len() >= 2
        {
            asset.shape_groups.push(AssetShapeGroup {
                particles: (0..asset.particles.len() as u32).collect(),
                stiffness: g.rigidez.clamp(0.0, 1.0),
                fracture: g.fratura,
            });
        }
        asset
    }
}
