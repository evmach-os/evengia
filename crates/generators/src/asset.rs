//! Asset de partículas: o que um gerador ou importador entrega para virar simulação.
//!
//! O asset guarda forma e materiais em espaço local: partículas com índice de material numa
//! paleta de nomes, ligações (viram [`DistanceConstraint`] no spawn), grupos rígidos (viram
//! [`ShapeMatchGroup`]), âncoras (partículas presas), corpos articulados e marcadores de jogo.
//! Os materiais só viram [`MaterialId`] no [`ParticleAsset::spawn`], pelo nome, via
//! [`MaterialRegistry`].

use crate::construcao::VisualPeca;
use crate::error::GenError;
use bodies::{BodyDef, JointKind};
use glam::Vec3;
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{
    Aabb, BodyId, DistanceConstraint, DistanceKind, MaterialId, ParticleDesc, ParticleFlags, Phase,
    ShapeMatchGroup, Sim, Transform,
};
use std::collections::BTreeMap;
use std::ops::Range;

/// Partícula do asset (espaço local do asset).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetParticle {
    /// Posição local, m.
    pub pos: Vec3,
    /// Raio, m.
    pub radius: f32,
    /// Índice na paleta `ParticleAsset::materials`.
    pub material: u16,
    /// Fase inicial.
    pub phase: Phase,
    /// Profundidade a partir da superfície, m (para materiais compostos e render).
    pub depth: f32,
}

/// Ligação entre partículas do asset.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetLink {
    /// Partícula A.
    pub a: u32,
    /// Partícula B.
    pub b: u32,
    /// Papel.
    pub kind: DistanceKind,
    /// Rigidez 0..1 (vira compliance no spawn).
    pub stiffness: f32,
    /// Deformação de quebra (`INFINITY` = nunca).
    pub break_strain: f32,
}

/// Grupo de shape matching do asset.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AssetShapeGroup {
    /// Partículas.
    pub particles: Vec<u32>,
    /// Rigidez 0..1.
    pub stiffness: f32,
    /// Pode fraturar.
    pub fracture: bool,
}

/// Marcador de jogo vindo do Blender (custom properties) ou do gerador: spawn, gatilho etc.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    /// Nome do objeto.
    pub name: String,
    /// Tipo (`spawn`, `trigger`, `checkpoint`, `camera`, livre).
    pub kind: String,
    /// Transformação local.
    pub transform: Transform,
    /// Propriedades livres.
    pub props: BTreeMap<String, String>,
}

/// Asset de partículas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ParticleAsset {
    /// Versão do formato.
    pub version: u32,
    /// Nome.
    pub name: String,
    /// Paleta de nomes de material (sem `mb:`).
    pub materials: Vec<String>,
    /// Partículas.
    pub particles: Vec<AssetParticle>,
    /// Ligações.
    pub links: Vec<AssetLink>,
    /// Grupos rígidos.
    pub shape_groups: Vec<AssetShapeGroup>,
    /// Corpos articulados (osso, músculo, carne) contidos no asset.
    pub bodies: Vec<BodyDef>,
    /// Marcadores de jogo.
    pub markers: Vec<Marker>,
    /// Partículas presas no lugar (raízes de árvore, fundações): viram `FIXED` no spawn.
    pub anchors: Vec<u32>,
    /// Peças de construção (tijolo, tábua, telha...) com a forma visual de cada uma, para o
    /// `render` desenhar malhas na pose dos grupos ([`crate::construcao`]).
    #[serde(default)]
    pub pecas: Vec<VisualPeca>,
}

/// Opções extras do spawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnOptions {
    /// Velocidade inicial de todas as partículas, m/s.
    pub velocity: Vec3,
    /// Temperatura inicial, °C (`None` = ambiente da simulação).
    pub temperature: Option<f32>,
    /// Umidade inicial, 0..1.
    pub moisture: f32,
    /// Marcadores somados a todas as partículas.
    pub extra_flags: ParticleFlags,
    /// Partículas do mesmo corpo colidem entre si. Falso (padrão) liga `NO_SELF_COLLIDE`
    /// quando `body` é um corpo de verdade: as ligações já mantêm a forma.
    pub self_collide: bool,
    /// Combustível = massa da partícula para materiais com ponto de ignição finito.
    pub fuel_from_mass: bool,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            velocity: Vec3::ZERO,
            temperature: None,
            moisture: 0.0,
            extra_flags: ParticleFlags::NONE,
            self_collide: false,
            fuel_from_mass: true,
        }
    }
}

/// Resultado do spawn de um asset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnedAsset {
    /// Índice no `Sim` de cada partícula do asset (mesma ordem de `ParticleAsset::particles`).
    /// Não é necessariamente contínuo: o `Sim` reaproveita slots livres.
    pub particles: Vec<u32>,
    /// Faixa das restrições de distância criadas em `sim.constraints.distance`
    /// (válida no momento do spawn).
    pub distance: Range<usize>,
    /// Faixa dos grupos de shape matching criados em `sim.constraints.shape`.
    pub shape_groups: Range<usize>,
    /// Corpo dono das partículas.
    pub body: BodyId,
    /// Marcadores em espaço do mundo.
    pub markers: Vec<Marker>,
    /// Corpos articulados do asset em espaço do mundo, para o `bodies` instanciar.
    pub bodies: Vec<BodyDef>,
}

impl SpawnedAsset {
    /// Partículas criadas.
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }

    /// Restrições criadas (distância + grupos).
    pub fn constraint_count(&self) -> usize {
        self.distance.len() + self.shape_groups.len()
    }
}

/// Converte rigidez 0..1 em compliance XPBD (m/N).
///
/// Escala logarítmica de constante elástica: `k = 10^(1 + 7·s)` N/m, de 10 N/m (`s = 0`, bem
/// mole) a 10⁸ N/m; `s >= 1` é rígida (compliance 0). Compliance = `1 / k`.
pub fn stiffness_to_compliance(stiffness: f32) -> f32 {
    let s = stiffness.clamp(0.0, 1.0);
    if s >= 1.0 {
        0.0
    } else {
        10f32.powf(-1.0 - 7.0 * s)
    }
}

/// Aplica uma transformação a uma definição de corpo (ossos, juntas, músculos, olhos).
pub fn transform_body_def(def: &BodyDef, xf: &Transform) -> BodyDef {
    let mut out = def.clone();
    let s = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
    for b in &mut out.bones {
        b.head = xf.apply(b.head);
        b.tail = xf.apply(b.tail);
        b.radius *= s;
    }
    for j in &mut out.joints {
        j.anchor = xf.apply(j.anchor);
        if let JointKind::Hinge { axis, .. } = &mut j.kind {
            *axis = xf.rotation * *axis;
        }
    }
    for m in &mut out.muscles {
        m.origin.pos = xf.apply(m.origin.pos);
        m.insertion.pos = xf.apply(m.insertion.pos);
        for v in &mut m.via {
            v.pos = xf.apply(v.pos);
        }
    }
    out.eye_offset = xf.apply(out.eye_offset);
    out
}

/// Aplica uma transformação a um marcador.
pub fn transform_marker(m: &Marker, xf: &Transform) -> Marker {
    Marker {
        transform: xf.mul(&m.transform),
        ..m.clone()
    }
}

impl ParticleAsset {
    /// Asset vazio com nome.
    pub fn new(name: &str) -> Self {
        Self {
            version: crate::ASSET_FORMAT_VERSION,
            name: name.to_string(),
            ..Self::default()
        }
    }

    /// Índice do material na paleta (acrescenta se faltar).
    pub fn material_index(&mut self, name: &str) -> u16 {
        let name = name.strip_prefix("mb:").unwrap_or(name);
        if let Some(i) = self.materials.iter().position(|m| m == name) {
            return i as u16;
        }
        self.materials.push(name.to_string());
        (self.materials.len() - 1) as u16
    }

    /// Nome do material de uma partícula.
    pub fn material_name(&self, particle: usize) -> &str {
        self.particles
            .get(particle)
            .and_then(|p| self.materials.get(p.material as usize))
            .map(String::as_str)
            .unwrap_or(materials::UNKNOWN_MATERIAL)
    }

    /// Acrescenta uma partícula e devolve o índice.
    pub fn push_particle(&mut self, pos: Vec3, radius: f32, material: &str, depth: f32) -> u32 {
        let m = self.material_index(material);
        self.particles.push(AssetParticle {
            pos,
            radius,
            material: m,
            phase: Phase::Solid,
            depth,
        });
        (self.particles.len() - 1) as u32
    }

    /// Acrescenta uma ligação estrutural.
    pub fn push_link(&mut self, a: u32, b: u32, stiffness: f32, break_strain: f32) {
        self.links.push(AssetLink {
            a,
            b,
            kind: DistanceKind::Structural,
            stiffness,
            break_strain,
        });
    }

    /// Quantidade de partículas.
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }

    /// Quantidade de ligações.
    pub fn link_count(&self) -> usize {
        self.links.len()
    }

    /// Não tem partículas, corpos nem marcadores.
    pub fn is_empty(&self) -> bool {
        self.particles.is_empty() && self.bodies.is_empty() && self.markers.is_empty()
    }

    /// Caixa que contém todas as partículas (com o raio). Vazia se não houver partículas.
    pub fn bounds(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in &self.particles {
            b.grow(p.pos - Vec3::splat(p.radius));
            b.grow(p.pos + Vec3::splat(p.radius));
        }
        b
    }

    /// Centro geométrico (média simples das posições).
    pub fn centroid(&self) -> Vec3 {
        if self.particles.is_empty() {
            return Vec3::ZERO;
        }
        let sum: Vec3 = self.particles.iter().map(|p| p.pos).sum();
        sum / self.particles.len() as f32
    }

    /// Partículas por nome de material, em ordem alfabética.
    pub fn material_counts(&self) -> BTreeMap<String, usize> {
        let mut out = BTreeMap::new();
        for p in &self.particles {
            let name = self
                .materials
                .get(p.material as usize)
                .cloned()
                .unwrap_or_else(|| materials::UNKNOWN_MATERIAL.to_string());
            *out.entry(name).or_insert(0) += 1;
        }
        out
    }

    /// Verifica índices de material, ligações, grupos e âncoras.
    pub fn validate(&self) -> Result<(), GenError> {
        let n = self.particles.len() as u32;
        for (i, p) in self.particles.iter().enumerate() {
            if p.material as usize >= self.materials.len() {
                return Err(GenError::InvalidAsset(format!(
                    "partícula {i} usa material {} fora da paleta ({} nomes)",
                    p.material,
                    self.materials.len()
                )));
            }
            if !p.pos.is_finite() || !p.radius.is_finite() || p.radius <= 0.0 {
                return Err(GenError::InvalidAsset(format!(
                    "partícula {i} com posição ou raio inválido"
                )));
            }
        }
        for (i, l) in self.links.iter().enumerate() {
            if let DistanceKind::Ligante(m) = l.kind
                && m.index() >= self.materials.len()
            {
                return Err(GenError::InvalidAsset(format!(
                    "ligação {i} usa ligante {} fora da paleta",
                    m.0
                )));
            }
            if l.a >= n || l.b >= n || l.a == l.b {
                return Err(GenError::InvalidAsset(format!(
                    "ligação {i} ({}, {}) inválida para {n} partículas",
                    l.a, l.b
                )));
            }
        }
        for (i, g) in self.shape_groups.iter().enumerate() {
            if g.particles.iter().any(|&p| p >= n) {
                return Err(GenError::InvalidAsset(format!(
                    "grupo {i} referencia partícula inexistente"
                )));
            }
        }
        if self.anchors.iter().any(|&p| p >= n) {
            return Err(GenError::InvalidAsset(
                "âncora referencia partícula inexistente".into(),
            ));
        }
        for (i, v) in self.pecas.iter().enumerate() {
            if v.particulas.iter().any(|&p| p >= n)
                || v.grupo
                    .is_some_and(|g| g as usize >= self.shape_groups.len())
                || v.material as usize >= self.materials.len()
            {
                return Err(GenError::InvalidAsset(format!(
                    "peça {i} referencia partícula, grupo ou material inexistente"
                )));
            }
        }
        Ok(())
    }

    /// Aplica a transformação no próprio asset (posições, raios, corpos e marcadores).
    pub fn transform(&mut self, xf: &Transform) {
        let s = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
        for p in &mut self.particles {
            p.pos = xf.apply(p.pos);
            p.radius *= s;
            p.depth *= s;
        }
        for b in &mut self.bodies {
            *b = transform_body_def(b, xf);
        }
        for m in &mut self.markers {
            *m = transform_marker(m, xf);
        }
        for v in &mut self.pecas {
            v.centro = xf.apply(v.centro);
            v.rotacao = (xf.rotation * v.rotacao).normalize();
            v.forma = v.forma.escalada(s);
        }
    }

    /// Cópia transformada.
    pub fn transformed(&self, xf: &Transform) -> Self {
        let mut out = self.clone();
        out.transform(xf);
        out
    }

    /// Acrescenta `other` transformado por `xf`, unificando as paletas pelos nomes.
    pub fn merge(&mut self, other: &ParticleAsset, xf: &Transform) {
        let other = other.transformed(xf);
        let base = self.particles.len() as u32;
        let remap: Vec<u16> = other
            .materials
            .iter()
            .map(|m| self.material_index(m))
            .collect();
        for p in &other.particles {
            let mut q = *p;
            q.material = remap.get(p.material as usize).copied().unwrap_or(0);
            self.particles.push(q);
        }
        let base_grupos = self.shape_groups.len() as u32;
        for l in &other.links {
            let kind = match l.kind {
                DistanceKind::Ligante(m) => {
                    DistanceKind::Ligante(MaterialId(remap.get(m.index()).copied().unwrap_or(0)))
                }
                k => k,
            };
            self.links.push(AssetLink {
                a: l.a + base,
                b: l.b + base,
                kind,
                ..*l
            });
        }
        for v in &other.pecas {
            let mut v = v.clone();
            v.material = remap.get(v.material as usize).copied().unwrap_or(0);
            v.particulas.iter_mut().for_each(|p| *p += base);
            v.grupo = v.grupo.map(|g| g + base_grupos);
            self.pecas.push(v);
        }
        for g in &other.shape_groups {
            self.shape_groups.push(AssetShapeGroup {
                particles: g.particles.iter().map(|&p| p + base).collect(),
                ..g.clone()
            });
        }
        self.anchors.extend(other.anchors.iter().map(|&a| a + base));
        self.bodies.extend(other.bodies);
        self.markers.extend(other.markers);
    }

    /// Mantém só as partículas aceitas por `keep(índice, partícula)`, reindexando ligações,
    /// grupos (grupos com menos de 2 partículas somem) e âncoras.
    pub fn retain_particles(&mut self, mut keep: impl FnMut(usize, &AssetParticle) -> bool) {
        let mut map = vec![u32::MAX; self.particles.len()];
        let mut kept = Vec::with_capacity(self.particles.len());
        for (i, p) in self.particles.iter().enumerate() {
            if keep(i, p) {
                map[i] = kept.len() as u32;
                kept.push(*p);
            }
        }
        self.particles = kept;
        let get = |i: u32| map.get(i as usize).copied().unwrap_or(u32::MAX);
        self.links.retain_mut(|l| {
            let (a, b) = (get(l.a), get(l.b));
            l.a = a;
            l.b = b;
            a != u32::MAX && b != u32::MAX
        });
        for g in &mut self.shape_groups {
            g.particles = g
                .particles
                .iter()
                .map(|&p| get(p))
                .filter(|&p| p != u32::MAX)
                .collect();
        }
        // grupos que ficam (>= 2 partículas) e o novo índice de cada um
        let mut novo_grupo = vec![u32::MAX; self.shape_groups.len()];
        let mut ng = 0u32;
        for (gi, g) in self.shape_groups.iter().enumerate() {
            if g.particles.len() >= 2 {
                novo_grupo[gi] = ng;
                ng += 1;
            }
        }
        self.shape_groups.retain(|g| g.particles.len() >= 2);
        for v in &mut self.pecas {
            v.particulas = v
                .particulas
                .iter()
                .map(|&p| get(p))
                .filter(|&p| p != u32::MAX)
                .collect();
            v.grupo = v
                .grupo
                .and_then(|g| novo_grupo.get(g as usize).copied())
                .filter(|&g| g != u32::MAX);
        }
        self.pecas.retain(|v| {
            !v.particulas.is_empty() && (v.grupo.is_some() || v.fixa || v.particulas.len() >= 2)
        });
        self.anchors = self
            .anchors
            .iter()
            .map(|&p| get(p))
            .filter(|&p| p != u32::MAX)
            .collect();
    }

    /// Fatia para o modo 2D: mantém as partículas com `|z - plane_z| <= half_thickness` e as
    /// achata em `z = plane_z`.
    pub fn slice_plane(&self, plane_z: f32, half_thickness: f32) -> Self {
        let mut out = self.clone();
        out.retain_particles(|_, p| (p.pos.z - plane_z).abs() <= half_thickness);
        for p in &mut out.particles {
            p.pos.z = plane_z;
        }
        out
    }

    /// Cria as partículas e restrições no `sim` com a transformação `xf`, opções padrão.
    pub fn spawn(
        &self,
        sim: &mut Sim,
        registry: &MaterialRegistry,
        xf: &Transform,
        body: BodyId,
    ) -> SpawnedAsset {
        self.spawn_with(sim, registry, xf, body, &SpawnOptions::default())
    }

    /// Cria as partículas e restrições no `sim`.
    ///
    /// - Material de cada partícula: `registry.id(nome da paleta)` (nome sem tabela →
    ///   `desconhecido`).
    /// - Massa: calculada pelo `Sim` a partir da densidade e do raio.
    /// - Ligações → [`DistanceConstraint`] com comprimento de repouso medido depois do spawn
    ///   (vale também no 2D, onde o `Sim` achata `z`) e compliance de
    ///   [`stiffness_to_compliance`].
    /// - Grupos → [`ShapeMatchGroup`] com deslocamentos relativos ao centro de massa.
    /// - Âncoras → `ParticleFlags::FIXED`; ficam fora dos grupos de shape matching (uma
    ///   partícula fixa dentro de um grupo conflita com a projeção do grupo) e seguram o grupo
    ///   pelas ligações.
    /// - Corpos e marcadores voltam em espaço do mundo em [`SpawnedAsset`].
    pub fn spawn_with(
        &self,
        sim: &mut Sim,
        registry: &MaterialRegistry,
        xf: &Transform,
        body: BodyId,
        opts: &SpawnOptions,
    ) -> SpawnedAsset {
        let ids: Vec<MaterialId> = self.materials.iter().map(|m| registry.id(m)).collect();
        let s = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
        let mut anchored = vec![false; self.particles.len()];
        for &a in &self.anchors {
            if let Some(f) = anchored.get_mut(a as usize) {
                *f = true;
            }
        }
        let temperature = opts.temperature.unwrap_or(sim.config.ambient_temperature);
        let mut indices = Vec::with_capacity(self.particles.len());
        for (i, p) in self.particles.iter().enumerate() {
            let material = ids
                .get(p.material as usize)
                .copied()
                .unwrap_or(MaterialId::UNKNOWN);
            let mut flags = opts.extra_flags;
            if body.is_some() && !opts.self_collide {
                flags.insert(ParticleFlags::NO_SELF_COLLIDE);
            }
            if anchored[i] {
                flags.insert(ParticleFlags::FIXED);
            }
            let desc = ParticleDesc {
                pos: xf.apply(p.pos),
                vel: if anchored[i] {
                    Vec3::ZERO
                } else {
                    opts.velocity
                },
                mass: 0.0,
                radius: (p.radius * s).max(1e-5),
                material,
                temperature,
                moisture: opts.moisture,
                fuel: 0.0,
                phase: p.phase,
                body,
                flags,
            };
            let idx = sim.spawn_particle(desc);
            if opts.fuel_from_mass && sim.materials.get(material).ignition_point.is_finite() {
                let k = idx as usize;
                let w = sim.particles.inv_mass[k];
                let mass = if w > 0.0 {
                    1.0 / w
                } else {
                    let r = desc.radius;
                    sim.materials.get(material).density * 4.0 / 3.0
                        * std::f32::consts::PI
                        * r
                        * r
                        * r
                };
                sim.particles.fuel[k] = mass;
            }
            indices.push(idx);
        }

        let d0 = sim.constraints.distance.len();
        for l in &self.links {
            let (Some(&a), Some(&b)) = (indices.get(l.a as usize), indices.get(l.b as usize))
            else {
                continue;
            };
            let rest = (sim.particles.pos[a as usize] - sim.particles.pos[b as usize]).length();
            if rest < 1e-6 {
                continue;
            }
            let mut c = DistanceConstraint::new(a, b, rest, stiffness_to_compliance(l.stiffness));
            c.break_strain = l.break_strain;
            // o ligante vem como índice da paleta: vira o id do material no registro
            c.kind = match l.kind {
                DistanceKind::Ligante(m) => DistanceKind::Ligante(
                    ids.get(m.index()).copied().unwrap_or(MaterialId::UNKNOWN),
                ),
                k => k,
            };
            sim.add_distance(c);
        }
        let d1 = sim.constraints.distance.len();

        let g0 = sim.constraints.shape.len();
        for g in &self.shape_groups {
            let parts: Vec<u32> = g
                .particles
                .iter()
                .filter_map(|&p| indices.get(p as usize).copied())
                .collect();
            if parts.len() < 2 {
                continue;
            }
            // só presas: nada a mover
            if parts
                .iter()
                .all(|&p| sim.particles.inv_mass[p as usize] <= 0.0)
            {
                continue;
            }
            let mut total = 0.0f32;
            let mut com = Vec3::ZERO;
            for &p in &parts {
                let w = sim.particles.inv_mass[p as usize];
                let m = if w > 0.0 { 1.0 / w } else { 1e6 };
                total += m;
                com += sim.particles.pos[p as usize] * m;
            }
            let com = if total > 0.0 { com / total } else { Vec3::ZERO };
            let rest_offsets = parts
                .iter()
                .map(|&p| sim.particles.pos[p as usize] - com)
                .collect();
            sim.constraints.shape.push(ShapeMatchGroup {
                particles: parts,
                rest_offsets,
                stiffness: g.stiffness.clamp(0.0, 1.0),
                body,
                allow_fracture: g.fracture,
            });
        }
        let g1 = sim.constraints.shape.len();

        SpawnedAsset {
            particles: indices,
            distance: d0..d1,
            shape_groups: g0..g1,
            body,
            markers: self
                .markers
                .iter()
                .map(|m| transform_marker(m, xf))
                .collect(),
            bodies: self
                .bodies
                .iter()
                .map(|b| transform_body_def(b, xf))
                .collect(),
        }
    }
}
