//! Cenas de referência por fenômeno, em 2D e 3D. Usadas pelos exemplos, pelo benchmark e,
//! na Fase 10, pelos testes de aceite. Cada cena devolve a simulação pronta e os grupos de
//! partículas de interesse (por nome) para medir.

use crate::builders::{self, ClothDesc, particle_of};
use crate::collider::{Collider, StaticCollider};
use crate::constraint::MuscleConstraint;
use crate::material::{MaterialId, MaterialParams, MaterialTable, Phase};
use crate::particle::{BodyId, ParticleDesc, ParticleFlags};
use crate::sim::{Dim, Sim, SimConfig};
use glam::Vec3;
use std::collections::BTreeMap;

/// Materiais das cenas de referência.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefMaterials {
    /// Chão e paredes.
    pub ground: MaterialId,
    /// Pedra (rígida, quebradiça).
    pub stone: MaterialId,
    /// Madeira.
    pub wood: MaterialId,
    /// Carne (corpo mole).
    pub flesh: MaterialId,
    /// Tecido.
    pub cloth: MaterialId,
    /// Corda.
    pub rope: MaterialId,
    /// Água.
    pub water: MaterialId,
    /// Areia (granular).
    pub sand: MaterialId,
    /// Terra (granular, gruda quando molhada).
    pub soil: MaterialId,
    /// Fumaça (gás).
    pub smoke: MaterialId,
    /// Chama (gás muito quente).
    pub flame: MaterialId,
    /// Metal (bom condutor de calor).
    pub metal: MaterialId,
}

/// Tabela de materiais de referência (valores SI plausíveis).
pub fn reference_materials() -> (MaterialTable, RefMaterials) {
    let mut t = MaterialTable::default();
    let base = MaterialParams::default();
    let ground = t.push(MaterialParams {
        density: 2500.0,
        friction: 0.6,
        restitution: 0.2,
        thermal_conductivity: 1.0,
        specific_heat: 800.0,
        ..base
    });
    let stone = t.push(MaterialParams {
        density: 2600.0,
        stiffness: 1.0,
        friction: 0.6,
        restitution: 0.15,
        thermal_conductivity: 2.5,
        specific_heat: 800.0,
        tear_resistance: 0.12,
        ..base
    });
    let wood = t.push(MaterialParams {
        density: 600.0,
        stiffness: 0.9,
        friction: 0.5,
        restitution: 0.25,
        thermal_conductivity: 0.15,
        specific_heat: 1700.0,
        ignition_point: 300.0,
        water_absorption: 0.3,
        ..base
    });
    let flesh = t.push(MaterialParams {
        density: 1050.0,
        stiffness: 0.2,
        friction: 0.6,
        restitution: 0.05,
        thermal_conductivity: 0.5,
        specific_heat: 3500.0,
        water_absorption: 0.1,
        ..base
    });
    let cloth = t.push(MaterialParams {
        density: 300.0,
        stiffness: 0.3,
        friction: 0.5,
        restitution: 0.0,
        thermal_conductivity: 0.05,
        specific_heat: 1300.0,
        ignition_point: 250.0,
        water_absorption: 0.6,
        tear_resistance: 0.6,
        ..base
    });
    let rope = t.push(MaterialParams {
        density: 500.0,
        friction: 0.6,
        restitution: 0.05,
        thermal_conductivity: 0.1,
        specific_heat: 1500.0,
        ..base
    });
    let water = t.push(MaterialParams {
        density: 1000.0,
        friction: 0.02,
        cohesion: 0.1,
        viscosity: 0.05,
        thermal_conductivity: 0.6,
        specific_heat: 4186.0,
        restitution: 0.0,
        default_phase: Phase::Liquid,
        ..base
    });
    let sand = t.push(MaterialParams {
        density: 1600.0,
        friction: 0.6,
        cohesion: 0.0,
        wet_cohesion: 0.6,
        water_absorption: 0.3,
        restitution: 0.05,
        thermal_conductivity: 0.3,
        specific_heat: 830.0,
        granular: true,
        ..base
    });
    let soil = t.push(MaterialParams {
        density: 1500.0,
        friction: 0.7,
        cohesion: 0.05,
        wet_cohesion: 0.9,
        water_absorption: 0.4,
        restitution: 0.02,
        thermal_conductivity: 0.5,
        specific_heat: 1000.0,
        granular: true,
        ..base
    });
    let smoke = t.push(MaterialParams {
        density: 1.2,
        friction: 0.0,
        restitution: 0.0,
        thermal_conductivity: 0.03,
        specific_heat: 1000.0,
        default_phase: Phase::Gas,
        ..base
    });
    let flame = t.push(MaterialParams {
        density: 1.0,
        friction: 0.0,
        restitution: 0.0,
        thermal_conductivity: 0.08,
        specific_heat: 1100.0,
        default_phase: Phase::Gas,
        ..base
    });
    let metal = t.push(MaterialParams {
        density: 7800.0,
        stiffness: 1.0,
        friction: 0.4,
        restitution: 0.3,
        thermal_conductivity: 50.0,
        specific_heat: 450.0,
        ..base
    });
    (
        t,
        RefMaterials {
            ground,
            stone,
            wood,
            flesh,
            cloth,
            rope,
            water,
            sand,
            soil,
            smoke,
            flame,
            metal,
        },
    )
}

/// Cena pronta: simulação, materiais e grupos de partículas por nome.
#[derive(Clone, Debug)]
pub struct Scene {
    /// Simulação.
    pub sim: Sim,
    /// Materiais.
    pub mats: RefMaterials,
    /// Partículas de interesse por nome.
    pub tags: BTreeMap<&'static str, Vec<u32>>,
}

/// Nova cena vazia com materiais de referência.
pub fn empty(dim: Dim, seed: u64) -> Scene {
    let (table, mats) = reference_materials();
    let mut sim = Sim::new(SimConfig {
        dim,
        seed,
        ..Default::default()
    });
    sim.materials = table;
    Scene {
        sim,
        mats,
        tags: BTreeMap::new(),
    }
}

/// Acrescenta chão (y = 0) e, se `half_width > 0`, paredes em ±x (e ±z em 3D).
pub fn add_box(sim: &mut Sim, mat: MaterialId, half_width: f32) {
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: mat,
    });
    if half_width > 0.0 {
        let mut walls = vec![Vec3::X, Vec3::NEG_X];
        if sim.config.dim == Dim::D3 {
            walls.push(Vec3::Z);
            walls.push(Vec3::NEG_Z);
        }
        for n in walls {
            sim.colliders.push(StaticCollider {
                shape: Collider::Plane {
                    normal: n,
                    offset: -half_width,
                },
                material: mat,
            });
        }
    }
}

fn z0(dim: Dim, v: f32) -> f32 {
    if dim == Dim::D2 { 0.0 } else { v }
}

/// Pilha: partículas soltas caindo numa caixa.
pub fn pile(dim: Dim, n_side: u32) -> Scene {
    let mut s = empty(dim, 7);
    let r = 0.05;
    add_box(&mut s.sim, s.mats.ground, n_side as f32 * r * 1.2);
    let t = particle_of(&s.sim, s.mats.stone, BodyId::NONE);
    let w = n_side as f32 * 2.0 * r;
    let o = Vec3::new(-w * 0.5 + r, 0.5, z0(dim, -w * 0.5 + r));
    let parts = builders::spawn_lattice(&mut s.sim, o, [n_side, n_side, n_side], r, t, 0.3);
    s.tags.insert("pile", parts);
    s
}

/// Sólidos rígidos: um bloco caindo de pouca altura (fica inteiro) e outro de muito alto
/// (fratura em pedaços). Também um bloco de madeira não fraturável para comparação.
pub fn rigid_fracture(dim: Dim) -> Scene {
    let mut s = empty(dim, 11);
    let r = 0.05;
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let n = [6, 4, 4];
    let comp = 1e-7;
    let strain = s.sim.materials.get(s.mats.stone).tear_resistance;
    let tpl_low = particle_of(&s.sim, s.mats.stone, BodyId(1));
    let low = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-1.5, 0.3, z0(dim, -0.15)),
        n,
        r,
        tpl_low,
        1.0,
        Some((comp, strain)),
    );
    let tpl_high = particle_of(&s.sim, s.mats.stone, BodyId(2));
    let high = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(0.5, 8.0, z0(dim, -0.15)),
        n,
        r,
        tpl_high,
        1.0,
        Some((comp, strain)),
    );
    let tpl_wood = particle_of(&s.sim, s.mats.wood, BodyId(3));
    let wood = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-0.5, 2.0, z0(dim, -0.15)),
        n,
        r,
        tpl_wood,
        1.0,
        None,
    );
    s.tags.insert("pedra_baixa", low.particles);
    s.tags.insert("pedra_alta", high.particles);
    s.tags.insert("madeira", wood.particles);
    s
}

/// Corpo mole de carne caindo no chão (distância + volume com rigidez baixa).
pub fn soft_body(dim: Dim) -> Scene {
    let mut s = empty(dim, 13);
    let r = 0.04;
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let tpl_b = particle_of(&s.sim, s.mats.flesh, BodyId(1));
    let b = builders::spawn_soft_block(
        &mut s.sim,
        Vec3::new(-0.2, 1.0, z0(dim, -0.12)),
        [8, 6, 5],
        r,
        tpl_b,
        2e-5,
        Some(1e-7),
    );
    s.tags.insert("carne", b.particles);
    s
}

/// Bandeira: tecido preso pela borda esquerda num mastro, com vento.
pub fn flag(dim: Dim) -> Scene {
    let mut s = empty(dim, 17);
    s.sim.config.wind = Vec3::new(8.0, 0.0, if dim == Dim::D3 { 1.0 } else { 0.0 });
    let r = 0.025;
    let step = 0.05;
    let (nu, nv) = (24u32, 16u32);
    // no plano XY nos dois modos (em 2D vira um lençol pendurado no plano travado)
    let (v_axis, origin) = (Vec3::new(0.0, -step, 0.0), Vec3::new(0.0, 3.0, 0.0));
    let c = ClothDesc {
        origin,
        u: Vec3::new(step, 0.0, 0.0),
        v: v_axis,
        size: (nu, nv),
        stretch_compliance: 1e-7,
        bend_compliance: 2e-3,
        tear_strain: f32::INFINITY,
        aero: Some((1.0, 0.2)),
        areal_density: 0.2,
    };
    let t = particle_of(&s.sim, s.mats.cloth, BodyId(1));
    let b = builders::spawn_cloth(&mut s.sim, &c, r, t);
    // borda esquerda presa no mastro
    let mut pole = Vec::new();
    for j in 0..nv {
        let i = b.particles[(j * nu) as usize];
        s.sim.particles.flags[i as usize].insert(ParticleFlags::FIXED);
        s.sim.particles.inv_mass[i as usize] = 0.0;
        pole.push(i);
    }
    builders::add_tethers(&mut s.sim, &pole, &b.particles, 0.02);
    s.tags.insert("pano", b.particles.clone());
    s.tags.insert("mastro", pole);
    let tip: Vec<u32> = (0..nv)
        .map(|j| b.particles[(j * nu + nu - 1) as usize])
        .collect();
    s.tags.insert("ponta", tip);
    s
}

/// Corda presa no alto com um peso na ponta, balançando.
pub fn rope(dim: Dim) -> Scene {
    let mut s = empty(dim, 19);
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let t = particle_of(&s.sim, s.mats.rope, BodyId(1));
    let b = builders::spawn_rope(
        &mut s.sim,
        Vec3::new(0.0, 3.0, 0.0),
        Vec3::new(1.5, 3.0, 0.0),
        30,
        0.025,
        t,
        1e-7,
        1e-3,
        false,
    );
    let top = b.particles[0];
    s.sim.particles.flags[top as usize].insert(ParticleFlags::FIXED);
    s.sim.particles.inv_mass[top as usize] = 0.0;
    // peso na ponta
    let end = *b.particles.last().unwrap_or(&top);
    s.sim.particles.inv_mass[end as usize] = 1.0 / 2.0;
    builders::add_tethers(&mut s.sim, &[top], &b.particles, 0.01);
    s.tags.insert("corda", b.particles);
    s.tags.insert("ponta", vec![end]);
    s
}

/// Líquido numa caixa (PBF): bloco de água que desaba e assenta.
pub fn liquid_box(dim: Dim, n_side: u32) -> Scene {
    let mut s = empty(dim, 23);
    let r = 0.04;
    let half = n_side as f32 * r * 1.6;
    add_box(&mut s.sim, s.mats.ground, half);
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let t = ParticleDesc { moisture: 1.0, ..t };
    let nz = if dim == Dim::D3 { n_side } else { 1 };
    let o = Vec3::new(-half + r, r, z0(dim, -half + r));
    let parts = builders::spawn_lattice(&mut s.sim, o, [n_side, n_side * 2, nz], r, t, 0.05);
    s.tags.insert("agua", parts);
    s
}

/// Coluna granular que desaba (seca escorre; molhada mantém a forma).
pub fn granular_column(dim: Dim, wet: bool) -> Scene {
    let mut s = empty(dim, 29);
    let r = 0.03;
    add_box(&mut s.sim, s.mats.ground, 3.0);
    let mut t = particle_of(&s.sim, s.mats.soil, BodyId::NONE);
    if wet {
        t.moisture = s.sim.materials.get(s.mats.soil).water_absorption;
    }
    let (nx, ny, nz) = if dim == Dim::D3 {
        (8, 24, 8)
    } else {
        (10, 30, 1)
    };
    let o = Vec3::new(
        -(nx as f32) * r + r,
        r * 1.05,
        z0(dim, -(nz as f32) * r + r),
    );
    let parts = builders::spawn_lattice(&mut s.sim, o, [nx, ny, nz], r * 1.02, t, 0.05);
    s.tags.insert("terra", parts);
    s
}

/// Gás quente subindo: bolha de fumaça quente perto do chão.
pub fn hot_gas(dim: Dim) -> Scene {
    let mut s = empty(dim, 31);
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let r = 0.05;
    let mut t = particle_of(&s.sim, s.mats.smoke, BodyId::NONE);
    t.temperature = 400.0;
    let n = if dim == Dim::D3 {
        [6, 6, 6]
    } else {
        [10, 10, 1]
    };
    let o = Vec3::new(-0.3, 0.3, z0(dim, -0.3));
    let parts = builders::spawn_lattice(&mut s.sim, o, n, r * 1.1, t, 0.2);
    s.tags.insert("fumaca", parts);
    s
}

/// Músculo contraindo: dois blocos rígidos no chão ligados por um músculo.
pub fn muscle(dim: Dim) -> Scene {
    let mut s = empty(dim, 37);
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let r = 0.04;
    let n = [3, 3, 3];
    let tpl_a = particle_of(&s.sim, s.mats.wood, BodyId(1));
    let a = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-0.8, r, z0(dim, -0.04)),
        n,
        r,
        tpl_a,
        1.0,
        None,
    );
    let tpl_b = particle_of(&s.sim, s.mats.wood, BodyId(2));
    let b = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(0.6, r, z0(dim, -0.04)),
        n,
        r,
        tpl_b,
        1.0,
        None,
    );
    // inserções: partícula central de cada bloco, na face voltada para o outro
    let ia = a.particles[if dim == Dim::D3 { 14 } else { 5 }];
    let ib = b.particles[if dim == Dim::D3 { 12 } else { 3 }];
    let l = (s.sim.particles.pos[ia as usize] - s.sim.particles.pos[ib as usize]).length();
    let mut m = MuscleConstraint::new(ia, ib, l, 150.0);
    m.max_contraction = 0.5;
    m.tendon_slack = 0.2 * l;
    m.damping = 40.0;
    s.sim.add_muscle(m);
    s.tags.insert("bloco_a", a.particles);
    s.tags.insert("bloco_b", b.particles);
    s
}

/// Cena mista: chama (gás muito quente) sob um tecido preso, água caindo em cima e um bloco de
/// madeira. Serve para verificar estabilidade (sem explosão numérica).
pub fn mixed(dim: Dim) -> Scene {
    let mut s = empty(dim, 41);
    add_box(&mut s.sim, s.mats.ground, 1.5);
    // tecido preso pelos dois cantos de cima
    let step = 0.06;
    let (nu, nv) = (16u32, 12u32);
    let c = ClothDesc {
        origin: Vec3::new(-0.45, 1.6, z0(dim, -0.3)),
        u: Vec3::new(step, 0.0, 0.0),
        v: if dim == Dim::D3 {
            Vec3::new(0.0, 0.0, step * 0.8)
        } else {
            Vec3::new(0.0, -step, 0.0)
        },
        size: (nu, nv),
        stretch_compliance: 1e-6,
        bend_compliance: 5e-3,
        tear_strain: 0.8,
        aero: Some((1.0, 0.1)),
        areal_density: 0.3,
    };
    let tpl_cloth = particle_of(&s.sim, s.mats.cloth, BodyId(1));
    let cloth = builders::spawn_cloth(&mut s.sim, &c, 0.03, tpl_cloth);
    // 2D: cortina presa pelos cantos de cima; 3D: rede presa pelos quatro cantos
    let mut corner_idx = vec![0usize, (nu - 1) as usize];
    if dim == Dim::D3 {
        corner_idx.push(((nv - 1) * nu) as usize);
        corner_idx.push((nv * nu - 1) as usize);
    }
    let corners: Vec<u32> = corner_idx.iter().map(|&k| cloth.particles[k]).collect();
    for &i in &corners {
        s.sim.particles.flags[i as usize].insert(ParticleFlags::FIXED);
        s.sim.particles.inv_mass[i as usize] = 0.0;
    }
    builders::add_tethers(&mut s.sim, &corners, &cloth.particles, 0.05);
    // chama: gás muito quente perto do chão
    let mut fl = particle_of(&s.sim, s.mats.flame, BodyId::NONE);
    fl.temperature = 900.0;
    let tpl_wood = particle_of(&s.sim, s.mats.wood, BodyId(2));
    let flame = builders::spawn_lattice(
        &mut s.sim,
        Vec3::new(-0.2, 0.1, z0(dim, -0.1)),
        if dim == Dim::D3 { [5, 3, 5] } else { [8, 4, 1] },
        0.05,
        fl,
        0.2,
    );
    // água caindo
    let mut wt = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    wt.moisture = 1.0;
    let water = builders::spawn_lattice(
        &mut s.sim,
        Vec3::new(-0.2, 2.4, z0(dim, -0.1)),
        if dim == Dim::D3 { [5, 5, 5] } else { [8, 8, 1] },
        0.03,
        wt,
        0.05,
    );
    // bloco de madeira
    let wood = builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(0.6, 0.5, z0(dim, -0.1)),
        [3, 3, 3],
        0.05,
        tpl_wood,
        1.0,
        None,
    );
    s.tags.insert("pano", cloth.particles);
    s.tags.insert("chama", flame);
    s.tags.insert("agua", water);
    s.tags.insert("madeira", wood.particles);
    s
}

/// Difusão de calor em sistema isolado (sem gravidade, sem troca com o ambiente): bloco de
/// metal quente encostado num bloco frio.
pub fn heat_diffusion(dim: Dim) -> Scene {
    let mut s = empty(dim, 43);
    s.sim.config.gravity = Vec3::ZERO;
    s.sim.config.ambient_exchange = 0.0;
    s.sim.config.air_density = 0.0;
    let r = 0.05;
    let mut hot = particle_of(&s.sim, s.mats.metal, BodyId(1));
    hot.temperature = 500.0;
    let mut cold = particle_of(&s.sim, s.mats.stone, BodyId(2));
    cold.temperature = 20.0;
    let n = if dim == Dim::D3 { [4, 4, 4] } else { [6, 6, 1] };
    let a =
        builders::spawn_rigid_block(&mut s.sim, Vec3::new(-0.4, 1.0, 0.0), n, r, hot, 1.0, None);
    let x0 = -0.4 + n[0] as f32 * 2.0 * r;
    let b = builders::spawn_rigid_block(&mut s.sim, Vec3::new(x0, 1.0, 0.0), n, r, cold, 1.0, None);
    s.tags.insert("quente", a.particles);
    s.tags.insert("frio", b.particles);
    s
}

/// Cena de benchmark: `n` partículas (aprox.) de areia e água caindo numa caixa 3D.
/// `liquid_fraction` de 0 a 1 decide quanto é água.
pub fn bench(n: u32, liquid_fraction: f32) -> Scene {
    let mut s = empty(Dim::D3, 53);
    s.sim.config.thermal = true;
    let r = 0.05;
    let side = (n as f32).cbrt().ceil().max(2.0) as u32;
    let half = side as f32 * r * 1.5;
    add_box(&mut s.sim, s.mats.ground, half);
    let n_liq = ((side as f32) * liquid_fraction.clamp(0.0, 1.0)).round() as u32;
    let sand = particle_of(&s.sim, s.mats.sand, BodyId::NONE);
    let mut water = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    water.moisture = 1.0;
    let o = Vec3::new(-(side as f32) * r + r, r * 1.1, -(side as f32) * r + r);
    if n_liq < side {
        let p = builders::spawn_lattice(
            &mut s.sim,
            o + Vec3::Y * (n_liq as f32 * 2.0 * r),
            [side, side - n_liq, side],
            r,
            sand,
            0.1,
        );
        s.tags.insert("areia", p);
    }
    if n_liq > 0 {
        let p = builders::spawn_lattice(&mut s.sim, o, [side, n_liq, side], r, water, 0.05);
        s.tags.insert("agua", p);
    }
    s
}

/// Colisores: partículas soltas caindo sobre um terreno (heightfield), uma caixa girada, uma
/// esfera e uma cápsula, dentro de limites do mundo (quem sai é removido).
pub fn colliders(dim: Dim) -> Scene {
    let mut s = empty(dim, 71);
    let g = s.mats.ground;
    let nx = 32u32;
    let nz = 32u32;
    let cell = 0.25;
    let mut heights = Vec::with_capacity((nx * nz) as usize);
    for z in 0..nz {
        for x in 0..nx {
            let fx = x as f32 * cell;
            let fz = z as f32 * cell;
            heights.push(0.3 * (fx * 1.3).sin() * (fz * 0.9).cos());
        }
    }
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Heightfield(crate::collider::Heightfield {
            origin: Vec3::new(-4.0, 0.0, -4.0),
            cell,
            nx,
            nz,
            heights,
        }),
        material: g,
    });
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center: Vec3::new(-1.0, 1.0, 0.0),
            half: Vec3::new(0.5, 0.1, 0.5),
            rotation: glam::Quat::from_rotation_z(0.4),
        },
        material: g,
    });
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Sphere {
            center: Vec3::new(0.3, 0.9, 0.0),
            radius: 0.35,
        },
        material: g,
    });
    s.sim.colliders.push(StaticCollider {
        shape: Collider::Capsule {
            a: Vec3::new(1.2, 1.0, -0.4),
            b: Vec3::new(1.8, 1.2, 0.4),
            radius: 0.15,
        },
        material: g,
    });
    s.sim.config.bounds = Some(crate::math::Aabb::new(
        Vec3::new(-3.0, -2.0, -3.0),
        Vec3::new(3.0, 10.0, 3.0),
    ));
    let t = particle_of(&s.sim, s.mats.stone, BodyId::NONE);
    let counts = if dim == Dim::D3 {
        [24, 3, 4]
    } else {
        [40, 4, 1]
    };
    let parts = builders::spawn_lattice(
        &mut s.sim,
        Vec3::new(-1.6, 2.0, z0(dim, -0.15)),
        counts,
        0.05,
        t,
        0.3,
    );
    s.tags.insert("pedras", parts);
    s
}

/// Corpo sintético equivalente a um humano do `bodies` (≈1,4k partículas): cadeia de 20
/// segmentos, cada um com um osso rígido (shape matching + travamento interno) envolto em carne
/// mole (distâncias com compliance), articulações por distâncias `Joint` de comprimento zero
/// entre âncoras coincidentes, limites de ângulo e 2–3 músculos por articulação (46 no total),
/// deitado sobre ~5k partículas de solo granular. A ativação dos músculos fica com quem roda a
/// cena (ver `muscle_wave`).
pub fn creature(dim: Dim) -> Scene {
    use crate::constraint::{DistanceConstraint, DistanceKind};
    let mut s = empty(dim, 83);
    add_box(&mut s.sim, s.mats.ground, 0.0);
    let r = 0.03;
    let sp = 2.0 * r;
    // solo granular (uma camada sobre o plano)
    let soil = particle_of(&s.sim, s.mats.soil, BodyId::NONE);
    let (sx, sz) = if dim == Dim::D3 { (82, 64) } else { (400, 1) };
    let x0 = -(sx as f32) * r;
    let ground = builders::spawn_lattice(
        &mut s.sim,
        Vec3::new(x0 + r, r, z0(dim, -(sz as f32) * r + r)),
        [sx, 1, sz],
        r,
        soil,
        0.0,
    );
    s.tags.insert("solo", ground);
    // corpo
    let body = BodyId(7);
    let mut flesh_t = particle_of(&s.sim, s.mats.flesh, body);
    flesh_t.flags = ParticleFlags::NO_SELF_COLLIDE;
    let segs = 20u32;
    let (nx, ny, nz) = if dim == Dim::D3 {
        (4u32, 4u32, 4u32)
    } else {
        (4, 4, 1)
    };
    let seg_len = nx as f32 * sp;
    let start_x = -(segs as f32) * seg_len * 0.5;
    let base_y = 2.0 * r + r * 1.05;
    let zc = z0(dim, -(nz as f32 - 1.0) * r);
    let mut seg_parts: Vec<Vec<u32>> = Vec::new();
    let mut bones: Vec<Vec<u32>> = Vec::new();
    for k in 0..segs {
        let o = Vec3::new(start_x + k as f32 * seg_len + r, base_y, zc);
        let parts = builders::spawn_lattice(&mut s.sim, o, [nx, ny, nz], r, flesh_t, 0.0);
        // osso: o miolo do segmento (x inteiro, y e z centrais)
        let mut bone = Vec::new();
        for (idx, &p) in parts.iter().enumerate() {
            let ix = idx as u32 % nx;
            let iy = (idx as u32 / nx) % ny;
            let iz = idx as u32 / (nx * ny);
            let _ = ix;
            let core_y = iy == 1 || iy == 2;
            let core_z = nz == 1 || iz == 1 || iz == 2;
            if core_y && core_z {
                bone.push(p);
            }
        }
        // carne: ligações moles entre vizinhos; osso: travamento rígido
        let mut flesh = Vec::new();
        for &p in &parts {
            if !bone.contains(&p) {
                flesh.push(p);
            }
        }
        s.sim
            .add_bonds_within(&parts, sp * 1.45, 2e-5, f32::INFINITY);
        s.sim.add_bonds_within(&bone, sp * 1.8, 0.0, f32::INFINITY);
        seg_parts.push(parts);
        bones.push(bone);
    }
    // articulações: âncoras coincidentes, uma em cada osso, ligadas por Joint de comprimento 0
    let mut anchors = Vec::new();
    for k in 0..segs - 1 {
        let jx = start_x + (k + 1) as f32 * seg_len;
        let p = Vec3::new(jx, base_y + 1.5 * sp, zc + z0(dim, (nz as f32 - 1.0) * r));
        let mut t = flesh_t;
        t.flags = t.flags.with(ParticleFlags::NO_COLLIDE);
        let a = s.sim.spawn_particle(ParticleDesc {
            pos: p,
            radius: r * 0.5,
            ..t
        });
        let c = s.sim.spawn_particle(ParticleDesc {
            pos: p,
            radius: r * 0.5,
            ..t
        });
        bones[k as usize].push(a);
        bones[k as usize + 1].push(c);
        s.sim
            .constraints
            .distance
            .push(DistanceConstraint::new(a, c, 0.0, 0.0).with_kind(DistanceKind::Joint));
        anchors.push((a, c));
    }
    for b in &bones {
        s.sim.add_shape_group(b, 1.0, false);
    }
    // limites de ângulo e músculos
    let mid = |v: &Vec<u32>| v[v.len() / 2];
    let mut n_mus = 0;
    for (k, &(a, c)) in anchors.iter().enumerate() {
        let pa = mid(&bones[k]);
        let pc = mid(&bones[k + 1]);
        s.sim.add_angle(pa, a, pc, 2.0, std::f32::consts::PI, 1e-7);
        let _ = c;
        // músculos dorsal, ventral e (em articulações pares) lateral
        let sides: &[usize] = if k % 2 == 0 { &[0, 1, 2] } else { &[0, 1] };
        for &side in sides {
            let pick = |parts: &Vec<u32>, from_end: bool| -> u32 {
                let ix_target = if from_end { nx - 1 } else { 0 };
                let iy_target = match side {
                    0 => ny - 1,
                    1 => 0,
                    _ => ny / 2,
                };
                let iz_target = if side == 2 && nz > 1 { nz - 1 } else { nz / 2 };
                parts[(iz_target * nx * ny + iy_target * nx + ix_target) as usize]
            };
            let m_a = pick(&seg_parts[k], false);
            let m_b = pick(&seg_parts[k + 1], true);
            let l =
                (s.sim.particles.pos[m_a as usize] - s.sim.particles.pos[m_b as usize]).length();
            let mut m = MuscleConstraint::new(m_a, m_b, l, 60.0);
            m.body = body;
            m.max_contraction = 0.3;
            m.damping = 2.0;
            s.sim.add_muscle(m);
            n_mus += 1;
        }
    }
    let _ = n_mus;
    let all: Vec<u32> = seg_parts.iter().flatten().copied().collect();
    s.tags.insert("corpo", all);
    s
}

/// Ativação em onda dos músculos de [`creature`] no tempo `t` (s): faz a cadeia rastejar.
pub fn muscle_wave(sim: &mut Sim, t: f32) {
    let n = sim.constraints.muscle.len().max(1) as f32;
    for (k, m) in sim.constraints.muscle.iter_mut().enumerate() {
        let phase = k as f32 / n * std::f32::consts::TAU * 2.0;
        m.activation = (0.5 + 0.5 * (t * 4.0 + phase).sin()).clamp(0.0, 1.0);
    }
}
