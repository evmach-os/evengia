//! Construtores prontos de estruturas de partículas: redes, blocos rígidos (com fratura),
//! corpos moles, tecidos, cordas e volumes de líquido/granular.
//!
//! Partículas em rede têm espaçamento `2r` (encostadas). No modo 2D a terceira dimensão da
//! rede é ignorada. Tudo é determinístico; o "tremor" opcional das posições usa `Sim::rng`.

use crate::constraint::{DistanceConstraint, DistanceKind, NONE_INDEX};
use crate::particle::{BodyId, ParticleDesc, ParticleFlags};
use crate::sim::{Dim, Sim};
use glam::Vec3;

/// Resultado de um construtor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    /// Partículas criadas, na ordem da rede (x mais rápido, depois y, depois z).
    pub particles: Vec<u32>,
    /// Grupo de shape matching criado, se houver.
    pub group: Option<usize>,
    /// Faixa de índices das restrições de distância criadas.
    pub distance: std::ops::Range<usize>,
}

/// Dimensões efetivas de uma rede (z = 1 no modo 2D).
fn dims(sim: &Sim, counts: [u32; 3]) -> [u32; 3] {
    if sim.config.dim == Dim::D2 {
        [counts[0].max(1), counts[1].max(1), 1]
    } else {
        [counts[0].max(1), counts[1].max(1), counts[2].max(1)]
    }
}

/// Cria uma rede `counts` de partículas de raio `radius` com o canto mínimo (centro da primeira
/// partícula) em `origin`, a partir do modelo `template` (posição ignorada). `jitter` desloca
/// cada partícula aleatoriamente até `jitter × r` (no plano, em 2D).
pub fn spawn_lattice(
    sim: &mut Sim,
    origin: Vec3,
    counts: [u32; 3],
    radius: f32,
    template: ParticleDesc,
    jitter: f32,
) -> Vec<u32> {
    let [nx, ny, nz] = dims(sim, counts);
    let s = 2.0 * radius;
    let mut out = Vec::with_capacity((nx * ny * nz) as usize);
    let planar = sim.config.dim == Dim::D2;
    for z in 0..nz {
        for y in 0..ny {
            for x in 0..nx {
                let mut pos = origin + Vec3::new(x as f32, y as f32, z as f32) * s;
                if jitter > 0.0 {
                    let jx = sim.rng.range_f32(-1.0, 1.0);
                    let jy = sim.rng.range_f32(-1.0, 1.0);
                    let jz = if planar {
                        0.0
                    } else {
                        sim.rng.range_f32(-1.0, 1.0)
                    };
                    pos += Vec3::new(jx, jy, jz) * (jitter * radius);
                }
                out.push(sim.spawn_particle(ParticleDesc {
                    pos,
                    radius,
                    ..template
                }));
            }
        }
    }
    out
}

/// Índice linear na rede.
fn lin(d: [u32; 3], x: u32, y: u32, z: u32) -> usize {
    (z * d[1] * d[0] + y * d[0] + x) as usize
}

/// Liga vizinhos da rede (faces, arestas e, em 3D, diagonais do cubo) com restrições de
/// distância. Devolve a faixa criada.
fn bond_lattice(
    sim: &mut Sim,
    parts: &[u32],
    d: [u32; 3],
    compliance: f32,
    break_strain: f32,
    kind: DistanceKind,
) -> std::ops::Range<usize> {
    let start = sim.constraints.distance.len();
    let offsets: &[[i32; 3]] = &[
        [1, 0, 0],
        [0, 1, 0],
        [0, 0, 1],
        [1, 1, 0],
        [1, -1, 0],
        [1, 0, 1],
        [1, 0, -1],
        [0, 1, 1],
        [0, 1, -1],
        [1, 1, 1],
        [1, 1, -1],
        [1, -1, 1],
        [1, -1, -1],
    ];
    for z in 0..d[2] {
        for y in 0..d[1] {
            for x in 0..d[0] {
                let a = parts[lin(d, x, y, z)];
                for o in offsets {
                    let (bx, by, bz) = (x as i32 + o[0], y as i32 + o[1], z as i32 + o[2]);
                    if bx < 0
                        || by < 0
                        || bz < 0
                        || bx >= d[0] as i32
                        || by >= d[1] as i32
                        || bz >= d[2] as i32
                    {
                        continue;
                    }
                    let b = parts[lin(d, bx as u32, by as u32, bz as u32)];
                    let rest =
                        (sim.particles.pos[a as usize] - sim.particles.pos[b as usize]).length();
                    sim.constraints.distance.push(
                        DistanceConstraint::new(a, b, rest, compliance)
                            .with_break_strain(break_strain)
                            .with_kind(kind),
                    );
                }
            }
        }
    }
    sim.invalidate_topology();
    start..sim.constraints.distance.len()
}

/// Bloco rígido (pedra, madeira, osso): rede + grupo de shape matching com `stiffness`. Com
/// `fracture = Some((compliance, break_strain))`, liga os vizinhos com restrições estruturais
/// quebráveis e permite a divisão do grupo.
pub fn spawn_rigid_block(
    sim: &mut Sim,
    origin: Vec3,
    counts: [u32; 3],
    radius: f32,
    template: ParticleDesc,
    stiffness: f32,
    fracture: Option<(f32, f32)>,
) -> Built {
    let parts = spawn_lattice(sim, origin, counts, radius, template, 0.0);
    let d = dims(sim, counts);
    let distance = match fracture {
        Some((compliance, strain)) => {
            bond_lattice(sim, &parts, d, compliance, strain, DistanceKind::Structural)
        }
        None => sim.constraints.distance.len()..sim.constraints.distance.len(),
    };
    let group = sim.add_shape_group(&parts, stiffness, fracture.is_some());
    Built {
        particles: parts,
        group: Some(group),
        distance,
    }
}

/// Corpo mole (carne, gordura): rede ligada por distância com `compliance` e, com
/// `volume_compliance`, restrições de volume (5 tetraedros por cubo em 3D, 2 triângulos por
/// quadrado em 2D).
pub fn spawn_soft_block(
    sim: &mut Sim,
    origin: Vec3,
    counts: [u32; 3],
    radius: f32,
    template: ParticleDesc,
    compliance: f32,
    volume_compliance: Option<f32>,
) -> Built {
    let parts = spawn_lattice(sim, origin, counts, radius, template, 0.0);
    let d = dims(sim, counts);
    let distance = bond_lattice(
        sim,
        &parts,
        d,
        compliance,
        f32::INFINITY,
        DistanceKind::Structural,
    );
    if let Some(vc) = volume_compliance {
        let planar = sim.config.dim == Dim::D2;
        let zmax = if planar { 1 } else { d[2] - 1 };
        for z in 0..zmax {
            for y in 0..d[1].saturating_sub(1) {
                for x in 0..d[0].saturating_sub(1) {
                    if planar {
                        let p00 = parts[lin(d, x, y, 0)];
                        let p10 = parts[lin(d, x + 1, y, 0)];
                        let p01 = parts[lin(d, x, y + 1, 0)];
                        let p11 = parts[lin(d, x + 1, y + 1, 0)];
                        sim.add_volume([p00, p10, p11, NONE_INDEX], vc);
                        sim.add_volume([p00, p11, p01, NONE_INDEX], vc);
                    } else {
                        let c = |dx: u32, dy: u32, dz: u32| parts[lin(d, x + dx, y + dy, z + dz)];
                        let (v0, v1, v2, v3) = (c(0, 0, 0), c(1, 0, 0), c(0, 1, 0), c(1, 1, 0));
                        let (v4, v5, v6, v7) = (c(0, 0, 1), c(1, 0, 1), c(0, 1, 1), c(1, 1, 1));
                        // decomposição em 5 tetraedros (orientação positiva)
                        for t in [
                            [v0, v1, v2, v4],
                            [v1, v3, v2, v7],
                            [v1, v5, v7, v4],
                            [v2, v7, v6, v4],
                            [v1, v2, v7, v4],
                        ] {
                            sim.add_volume(t, vc);
                        }
                    }
                }
            }
        }
    }
    Built {
        particles: parts,
        group: None,
        distance,
    }
}

/// Parâmetros de um tecido.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClothDesc {
    /// Canto inicial (primeira partícula).
    pub origin: Vec3,
    /// Eixo das colunas (passo entre partículas, m).
    pub u: Vec3,
    /// Eixo das linhas (passo entre partículas, m).
    pub v: Vec3,
    /// Partículas ao longo de `u` e `v`.
    pub size: (u32, u32),
    /// Compliance das ligações estruturais e de cisalhamento.
    pub stretch_compliance: f32,
    /// Compliance das ligações de dobra (dois passos).
    pub bend_compliance: f32,
    /// Deformação de rasgo das ligações estruturais (`INFINITY` = não rasga).
    pub tear_strain: f32,
    /// Coeficientes aerodinâmicos (arrasto, sustentação); `None` = sem faces.
    pub aero: Option<(f32, f32)>,
    /// Densidade de área do tecido, kg/m² (≈ 0,1–0,4); define a massa de cada partícula
    /// (`densidade × |u| × |v|`). 0 = massa pelo material e raio.
    pub areal_density: f32,
}

/// Tecido em malha: estrutural + cisalhamento + dobra e faces aerodinâmicas. As partículas
/// recebem `NO_SELF_COLLIDE` (use um `BodyId` próprio no modelo).
pub fn spawn_cloth(sim: &mut Sim, c: &ClothDesc, radius: f32, template: ParticleDesc) -> Built {
    let (nu, nv) = (c.size.0.max(2), c.size.1.max(2));
    let mut parts = Vec::with_capacity((nu * nv) as usize);
    let mass = if c.areal_density > 0.0 {
        c.areal_density * c.u.length() * c.v.length()
    } else {
        template.mass
    };
    let flags = template.flags.with(ParticleFlags::NO_SELF_COLLIDE);
    for j in 0..nv {
        for i in 0..nu {
            let pos = c.origin + c.u * i as f32 + c.v * j as f32;
            parts.push(sim.spawn_particle(ParticleDesc {
                pos,
                radius,
                flags,
                mass,
                ..template
            }));
        }
    }
    let id = |i: u32, j: u32| parts[(j * nu + i) as usize];
    let start = sim.constraints.distance.len();
    let link = |sim: &mut Sim, a: u32, b: u32, comp: f32, strain: f32, kind: DistanceKind| {
        let rest = (sim.particles.pos[a as usize] - sim.particles.pos[b as usize]).length();
        sim.constraints.distance.push(
            DistanceConstraint::new(a, b, rest, comp)
                .with_break_strain(strain)
                .with_kind(kind),
        );
    };
    for j in 0..nv {
        for i in 0..nu {
            if i + 1 < nu {
                link(
                    sim,
                    id(i, j),
                    id(i + 1, j),
                    c.stretch_compliance,
                    c.tear_strain,
                    DistanceKind::Structural,
                );
            }
            if j + 1 < nv {
                link(
                    sim,
                    id(i, j),
                    id(i, j + 1),
                    c.stretch_compliance,
                    c.tear_strain,
                    DistanceKind::Structural,
                );
            }
            if i + 1 < nu && j + 1 < nv {
                link(
                    sim,
                    id(i, j),
                    id(i + 1, j + 1),
                    c.stretch_compliance * 2.0,
                    c.tear_strain * 1.5,
                    DistanceKind::Structural,
                );
                link(
                    sim,
                    id(i + 1, j),
                    id(i, j + 1),
                    c.stretch_compliance * 2.0,
                    c.tear_strain * 1.5,
                    DistanceKind::Structural,
                );
            }
            if i + 2 < nu {
                link(
                    sim,
                    id(i, j),
                    id(i + 2, j),
                    c.bend_compliance,
                    f32::INFINITY,
                    DistanceKind::Bend,
                );
            }
            if j + 2 < nv {
                link(
                    sim,
                    id(i, j),
                    id(i, j + 2),
                    c.bend_compliance,
                    f32::INFINITY,
                    DistanceKind::Bend,
                );
            }
        }
    }
    let end = sim.constraints.distance.len();
    if let Some((drag, lift)) = c.aero {
        for j in 0..nv - 1 {
            for i in 0..nu - 1 {
                sim.add_aero_face([id(i, j), id(i + 1, j), id(i + 1, j + 1)], drag, lift);
                sim.add_aero_face([id(i, j), id(i + 1, j + 1), id(i, j + 1)], drag, lift);
            }
        }
    }
    sim.invalidate_topology();
    Built {
        particles: parts,
        group: None,
        distance: start..end,
    }
}

/// Corda de `a` a `b` com `segments` segmentos: distância (com compliance) + dobra.
/// `tether` faz as ligações só resistirem à tração (cabo frouxo).
pub fn spawn_rope(
    sim: &mut Sim,
    a: Vec3,
    b: Vec3,
    segments: u32,
    radius: f32,
    template: ParticleDesc,
    compliance: f32,
    bend_compliance: f32,
    tether: bool,
) -> Built {
    let n = segments.max(1) + 1;
    let flags = template.flags.with(ParticleFlags::NO_SELF_COLLIDE);
    let parts: Vec<u32> = (0..n)
        .map(|k| {
            let t = k as f32 / (n - 1) as f32;
            sim.spawn_particle(ParticleDesc {
                pos: a.lerp(b, t),
                radius,
                flags,
                ..template
            })
        })
        .collect();
    let start = sim.constraints.distance.len();
    let kind = if tether {
        DistanceKind::Tether
    } else {
        DistanceKind::Structural
    };
    for k in 0..parts.len() - 1 {
        let (p, q) = (parts[k], parts[k + 1]);
        let rest = (sim.particles.pos[p as usize] - sim.particles.pos[q as usize]).length();
        sim.constraints
            .distance
            .push(DistanceConstraint::new(p, q, rest, compliance).with_kind(kind));
    }
    for k in 0..parts.len().saturating_sub(2) {
        let (p, q) = (parts[k], parts[k + 2]);
        let rest = (sim.particles.pos[p as usize] - sim.particles.pos[q as usize]).length();
        sim.constraints.distance.push(
            DistanceConstraint::new(p, q, rest, bend_compliance).with_kind(DistanceKind::Bend),
        );
    }
    sim.invalidate_topology();
    Built {
        particles: parts,
        group: None,
        distance: start..sim.constraints.distance.len(),
    }
}

/// Modelo de partícula com o material, a fase padrão dele e o corpo dados.
pub fn particle_of(sim: &Sim, material: crate::material::MaterialId, body: BodyId) -> ParticleDesc {
    ParticleDesc {
        material,
        phase: sim.materials.get(material).default_phase,
        body,
        temperature: sim.config.ambient_temperature,
        ..Default::default()
    }
}

/// Restrições de alcance longo ("long range attachments"): liga cada partícula de `particles` à
/// âncora mais próxima de `anchors` com um cabo (`DistanceKind::Tether`, só tração) de
/// comprimento `distância atual × (1 + folga)`. Impede que tecidos e cordas presos estiquem
/// demais com poucos subpassos (o Gauss-Seidel propaga a correção devagar em cadeias longas).
/// Devolve quantas restrições foram criadas.
pub fn add_tethers(sim: &mut Sim, anchors: &[u32], particles: &[u32], slack: f32) -> usize {
    let mut count = 0;
    for &p in particles {
        if anchors.contains(&p) || !sim.particles.is_alive(p) {
            continue;
        }
        let xp = sim.particles.pos[p as usize];
        let mut best: Option<(f32, u32)> = None;
        for &a in anchors {
            if !sim.particles.is_alive(a) {
                continue;
            }
            let d = (sim.particles.pos[a as usize] - xp).length();
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, a));
            }
        }
        if let Some((d, a)) = best {
            sim.constraints.distance.push(
                DistanceConstraint::new(a, p, d * (1.0 + slack.max(0.0)), 0.0)
                    .with_kind(DistanceKind::Tether),
            );
            count += 1;
        }
    }
    if count > 0 {
        sim.invalidate_topology();
    }
    count
}
