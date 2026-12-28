//! Estruturas `#[repr(C)]` espelhando as do WGSL (`common.wgsl`) e o empacotamento do estado
//! de uma [`Sim`] para os buffers da GPU.

use crate::collider::Collider;
use crate::grid::table_size_for;
use crate::material::Phase;
use crate::sim::{Dim, ForceField, Sim};
use crate::solver::fluid::FluidNorm;
use crate::solver::levels::{Levels, level_cell};
use crate::solver::{K_GRID, K_KINEMATIC, K_LIQUID, K_NOSELF, K_RAPIDA, K_SLEEP, Sobra, is_fixed};
use bytemuck::{Pod, Zeroable};

/// Parâmetros constantes de uma execução (uniform).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Params {
    pub n: u32,
    pub table_mask: u32,
    pub n_groups: u32,
    pub n_colliders: u32,
    pub n_winds: u32,
    pub n_blasts: u32,
    pub dim2: u32,
    pub opts: u32,
    pub dt: f32,
    pub cell: f32,
    pub inv_cell: f32,
    pub plane_z: f32,
    pub gravity: [f32; 4],
    pub wind: [f32; 4],
    pub ambient: [f32; 4],
    pub sub: [u32; 4],
    pub fluid: [f32; 4],
    pub bmin: [f32; 4],
    pub bmax: [f32; 4],
    pub lam_off: [u32; 4],
    pub counts: [u32; 4],
    pub counts2: [u32; 4],
    pub counts3: [u32; 4],
    /// Níveis da grade por raio (`solver::levels`): limiares de raio.
    pub lv_thr: [f32; 4],
    /// Lado da célula de cada nível.
    pub lv_cell: [f32; 4],
    /// Maior raio de cada nível.
    pub lv_rmax: [f32; 4],
    /// x quantidade de níveis, y máscara de níveis com líquido.
    pub lv_info: [u32; 4],
    /// x colisores móveis, y taxa fixa, z subpassos pedidos, w há partículas rápidas.
    pub extra: [u32; 4],
    /// Caixa de células ocupadas de cada nível.
    pub lv_lo: [[i32; 4]; 4],
    pub lv_hi: [[i32; 4]; 4],
    /// Centro das posições locais de cada sala (ver [`crate::salas`]).
    pub salas: [[f32; 4]; crate::salas::MAX_SALAS],
}

/// Estado de controle do passo (storage).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Ctrl {
    pub vmax_bits: u32,
    pub vmaxr_bits: u32,
    pub n_sub: u32,
    pub taxa: u32,
    pub sub_index: u32,
    pub live: u32,
    pub h: f32,
    pub hl: f32,
    pub completo: u32,
    pub step: u32,
    pub blast: u32,
    pub moved: u32,
    pub grid_builds: u32,
    pub contatos: u32,
    pub estouro: u32,
    pub estouro_agora: u32,
    pub nan: u32,
    pub dens_soma: u32,
    pub dens_n: u32,
    pub dens_max: u32,
    pub t: f32,
    pub extra_total: u32,
    pub internas: u32,
    pub pad: u32,
}

/// Atributos de partícula.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct PData {
    pub inv_mass: f32,
    pub radius: f32,
    pub temperature: f32,
    pub moisture: f32,
    pub damage: f32,
    pub material: u32,
    pub phase: u32,
    pub flags: u32,
    pub body: u32,
    pub rapida: u32,
    pub solta: u32,
    pub sala: u32,
}

/// Material.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Mat {
    pub density: f32,
    pub friction: f32,
    pub cohesion: f32,
    pub wet_cohesion: f32,
    pub viscosity: f32,
    pub conductivity: f32,
    pub specific_heat: f32,
    pub absorption: f32,
    pub restitution: f32,
    pub granular: u32,
    /// Pontos da curva de reologia em uso.
    pub rheo_n: u32,
    pub adhesion: f32,
    /// Curva de reologia, um componente por ponto (`Rheology`).
    pub rheo_sat: [f32; 4],
    pub rheo_coh: [f32; 4],
    pub rheo_visc: [f32; 4],
    pub rheo_fluid: [f32; 4],
    pub rheo_elast: [f32; 4],
    pub rheo_yield: [f32; 4],
    pub wettability: f32,
    pub pad: [f32; 3],
}

/// Colisor.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Col {
    pub kind: u32,
    pub material: u32,
    pub hf_off: u32,
    pub hf_nx: u32,
    pub hf_nz: u32,
    pub ny: u32,
    pub pe: u32,
    pub sala: u32,
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub q: [f32; 4],
    pub lo: [f32; 4],
    pub hi: [f32; 4],
    pub centro: [f32; 4],
    pub vel: [f32; 4],
    pub ang: [f32; 4],
}

/// Região de vento.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Wind {
    pub lo: [f32; 4],
    pub hi: [f32; 4],
    pub vel: [f32; 4],
}

/// Explosão.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Blast {
    pub center: [f32; 4],
    pub strength: [f32; 4],
}

/// Restrição de distância.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Dist {
    pub a: u32,
    pub b: u32,
    pub kind: u32,
    pub broken: u32,
    pub rest: f32,
    pub compliance: f32,
    pub break_strain: f32,
    pub partes: u32,
}

/// Volume/área.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Vol {
    pub p: [u32; 4],
    pub rest: f32,
    pub compliance: f32,
    pub pad: [f32; 2],
}

/// Limite de ângulo.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Angle {
    pub a: u32,
    pub b: u32,
    pub c: u32,
    pub pad: u32,
    pub min_angle: f32,
    pub max_angle: f32,
    pub compliance: f32,
    pub pad1: f32,
}

/// Pino.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Pin {
    pub particle: u32,
    pub pad: [u32; 3],
    pub tgt: [f32; 4],
}

/// Músculo.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Muscle {
    pub a: u32,
    pub b: u32,
    pub partes: u32,
    pub pad: u32,
    pub optimal: f32,
    pub slack: f32,
    pub max_force: f32,
    pub max_contraction: f32,
    pub activation: f32,
    pub damping: f32,
    pub tension: f32,
    pub length: f32,
}

/// Face aerodinâmica.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Aero {
    pub p: [u32; 3],
    pub pad: u32,
    pub drag: f32,
    pub lift: f32,
    pub pad1: [f32; 2],
}

/// Grupo de shape matching.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Group {
    pub start: u32,
    pub count: u32,
    pub allow_fracture: u32,
    pub pad: u32,
    pub stiffness: f32,
    pub pad1: [f32; 3],
    pub rot: [f32; 4],
}

/// Faixa de despacho (uniform com deslocamento dinâmico).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct Range {
    /// Distância (início, quantidade).
    pub ds: u32,
    pub dc: u32,
    /// Volume.
    pub vs: u32,
    pub vc: u32,
    /// Ângulo.
    pub as_: u32,
    pub ac: u32,
    /// Pino.
    pub ps: u32,
    pub pc: u32,
}

/// Um despacho colorido (uma cor inteira, ou uma cor de músculos): faixas no buffer de faixas,
/// quantidade de threads e classe de despacho indireto.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ColorDispatch {
    pub range: u32,
    pub count: u32,
    pub class: u32,
    /// Cor de restrições rígidas (resolvida também nas iterações extras).
    pub rigida: bool,
    /// Faixa, quantidade e classe do que entra nas iterações extras (sem o reforço).
    pub nucleo: (u32, u32, u32),
}

/// Despachos de uma sobra da coloração: cálculo por restrição e soma por partícula (faixa e classe).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SobraDispatch {
    pub calc: (u32, u32),
    pub somar: (u32, u32),
    itens: u32,
    particulas: u32,
    /// Só reforço de grupos rígidos: fica fora das iterações extras.
    pub reforco: bool,
}

/// O que é preciso para levar o resultado de volta à ordem original. Só muda com a topologia; o passo
/// em voo guarda uma referência.
#[derive(Clone, Debug, Default)]
pub(crate) struct Volta {
    /// Índice interno de cada partícula original.
    pub inv: Vec<u32>,
    /// Restrição de distância original e as pontas, na ordem da GPU.
    pub dist: Vec<(u32, u32, u32)>,
    /// Músculo original e as pontas, na ordem da GPU.
    pub musculos: Vec<(u32, u32, u32)>,
    /// Primeira partícula e quantidade de cada grupo.
    pub grupos: Vec<(u32, u32)>,
}

/// Tudo o que vai para a GPU, já empacotado. A parte da topologia (ordem das partículas e das
/// restrições, faixas por cor, grupos) só é refeita quando ela muda; o resto é regravado a cada passo
/// nos mesmos vetores.
#[derive(Clone, Debug, Default)]
pub(crate) struct Packed {
    /// Chave da topologia montada, com quem dorme entre as ligadas, e passo em que a ordem foi feita.
    pub chave: Option<(u64, u64)>,
    pub ordenado_em: u64,
    pub params: Params,
    pub ctrl: Ctrl,
    pub pos: Vec<[f32; 4]>,
    pub prev: Vec<[f32; 4]>,
    pub vel: Vec<[f32; 4]>,
    pub pd: Vec<PData>,
    pub mats: Vec<Mat>,
    pub cols: Vec<Col>,
    pub n_parados: u32,
    pub alturas_paradas: usize,
    pub heights: Vec<f32>,
    pub revisao_colisores: Option<u64>,
    /// Campos de distância já na GPU: revisão, início em `campos` e último passo em que serviram.
    pub campos_em: std::collections::BTreeMap<u64, (u32, u64)>,
    pub campos: Vec<f32>,
    /// `campos` mudou desde o último envio.
    pub campos_novos: bool,
    pub winds: Vec<Wind>,
    pub blasts: Vec<Blast>,
    pub kin: Vec<[f32; 4]>,
    pub dist: Vec<Dist>,
    /// Índice original de cada restrição de distância na ordem da GPU.
    pub dist_map: Vec<u32>,
    pub vols: Vec<Vol>,
    pub vol_map: Vec<u32>,
    pub angles: Vec<Angle>,
    pub ang_map: Vec<u32>,
    pub pins: Vec<Pin>,
    pub pin_map: Vec<u32>,
    pub muscles: Vec<Muscle>,
    pub muscle_map: Vec<u32>,
    pub aeros: Vec<Aero>,
    pub aero_off: Vec<u32>,
    pub aero_list: Vec<u32>,
    pub groups: Vec<Group>,
    pub gparts: Vec<u32>,
    pub rest_off: Vec<[f32; 4]>,
    pub group_of: Vec<u32>,
    /// Ligações de fratura por grupo (CSR, índices na ordem da GPU).
    pub group_bond_off: Vec<u32>,
    pub group_bonds: Vec<u32>,
    pub ranges: Vec<Range>,
    pub color_plan: Vec<ColorDispatch>,
    /// Argumentos base dos despachos indiretos das vagas de subpasso (x, y, z por classe).
    pub ind_base: Vec<u32>,
    pub muscle_plan: Vec<ColorDispatch>,
    /// Sobras: distâncias rígidas, moles e músculos.
    pub sobra_plan: [Option<SobraDispatch>; 3],
    pub sobra_part: Vec<[u32; 4]>,
    pub sobra_ent: Vec<u32>,
    /// `partes` de cada distância e de cada músculo, na ordem da GPU.
    pub dist_partes: Vec<u32>,
    pub mus_partes: Vec<u32>,
    pub table: u32,
    pub n_lambdas: u32,
    pub has_liquid: bool,
    /// O calor precisa de listas próprias (partículas fixas ou que não colidem com o próprio corpo).
    pub listas_do_calor: bool,
    /// Índice original (CPU) de cada partícula na ordem interna da GPU (ordenada por célula).
    pub perm: Vec<u32>,
    /// Índice interno de cada partícula original.
    pub inv: Vec<u32>,
    pub volta: std::sync::Arc<Volta>,
}

fn v4(v: glam::Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

/// Classes fixas de despacho indireto (as faixas coloridas vêm depois).
pub(crate) const C_PART: u32 = 0;
/// Faces aerodinâmicas.
pub(crate) const C_AERO: u32 = 4;
/// Multiplicadores λ.
pub(crate) const C_LAMBDA: u32 = 5;
/// Grupos (um workgroup cada).
pub(crate) const C_GROUPS: u32 = 6;
// 7 e 8: reservadas (partículas em grupos, ligações de fratura).
/// Classes da grade (zeradas por `k_grid_decide` quando a grade não é refeita): partículas,
/// baldes, blocos da soma de prefixo e um workgroup.
pub(crate) const C_GPART: u32 = 9;
/// Baldes (grade).
pub(crate) const C_GTABLE: u32 = 10;
/// Blocos da soma de prefixo (grade).
pub(crate) const C_GSCAN: u32 = 11;
/// Um workgroup (grade).
pub(crate) const C_GONE: u32 = 12;

/// Grupos em x de um despacho 2D (os kernels usam a mesma constante para o índice linear).
pub(crate) const DISPATCH_X: u32 = 65_535;

/// Grupos de despacho (x, y) para `items` itens com workgroups de `wg` (2D se passar de
/// `DISPATCH_X`; nesse caso x é sempre `DISPATCH_X`).
pub(crate) fn groups_for(items: u32, wg: u32) -> (u32, u32) {
    let g = items.div_ceil(wg.max(1));
    if g <= DISPATCH_X {
        (g, 1)
    } else {
        (DISPATCH_X, g.div_ceil(DISPATCH_X))
    }
}

/// Infinito vira o maior f32 (o WGSL trata `>= 3e38` como "nunca").
fn fin(x: f32) -> f32 {
    if x.is_finite() { x } else { f32::MAX }
}

/// `partes` de uma restrição resolvida numa cor: cada ponta inteira.
const PARTES_COR: u32 = 1 | 1 << 16;

/// Passos entre duas reordenações das partículas por célula com a mesma topologia (a coerência de
/// memória cai devagar; o resultado não depende da ordem).
const REORDENAR: u64 = 256;

/// Preenche `out` em paralelo com `f(k)` para `k` em `0..n`, sem alocar em regime.
fn encher<T: Send + Clone + Default>(
    out: &mut Vec<T>,
    n: usize,
    f: impl Fn(usize) -> T + Sync + Send,
) {
    out.resize(n, T::default());
    crate::solver::par_fill(out, crate::solver::PAR_LIGHT, f);
}

fn forma(shape: &Collider, material: u32, heights: &mut Vec<f32>) -> Col {
    let mut col = Col {
        material,
        ..Default::default()
    };
    match shape {
        Collider::Plane { normal, offset } => {
            col.kind = 0;
            col.a = v4(*normal, 0.0);
            col.b = [*offset, 0.0, 0.0, 0.0];
        }
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            col.kind = 1;
            col.a = v4(*center, 0.0);
            col.b = v4(*half, 0.0);
            col.q = rotation.to_array();
        }
        Collider::Sphere { center, radius } => {
            col.kind = 2;
            col.a = v4(*center, 0.0);
            col.b = [*radius, 0.0, 0.0, 0.0];
        }
        Collider::Capsule { a, b, radius } => {
            col.kind = 3;
            col.a = v4(*a, 0.0);
            col.b = v4(*b, 0.0);
            col.q = [*radius, 0.0, 0.0, 0.0];
        }
        Collider::Heightfield(h) => {
            col.kind = 4;
            col.a = v4(h.origin, 0.0);
            col.b = [h.cell, 0.0, 0.0, 0.0];
            col.hf_off = heights.len() as u32;
            col.hf_nx = h.nx.max(1);
            col.hf_nz = h.nz.max(1);
            let need = (col.hf_nx * col.hf_nz) as usize;
            heights.extend((0..need).map(|i| h.heights.get(i).copied().unwrap_or(0.0)));
        }
    }
    let c = shape.aabb();
    col.lo = v4(c.min, 0.0);
    col.hi = v4(c.max, 0.0);
    col
}

/// Resumo de quem dorme entre as partículas ligadas (0 = ninguém). Muda só quando uma ilha adormece ou acorda.
fn ligadas_que_dormem(sim: &Sim) -> u64 {
    let mut h = crate::hash::HashRapido::default();
    let mut alguma = false;
    for (i, (&k, &presa)) in sim.cache.kind.iter().zip(&sim.cache.presa).enumerate() {
        if presa != 0 && k & K_SLEEP != 0 {
            h.u64(i as u64);
            alguma = true;
        }
    }
    if alguma { h.finish() | 1 } else { 0 }
}

/// Monta a parte que só depende da topologia e de quem dorme (`sim.cache` com `ensure_topology` e
/// `classificar` em dia). Uma ligação sem ninguém acordado fica fora das faixas: não custa nada no subpasso. Se
/// alguém acorda no meio do passo, só se move no seguinte, já com a montagem refeita; com vários passos por envio
/// ela não seria refeita, e então todas entram (`todas`).
fn montar(sim: &Sim, k: &mut Packed, cell: f32, todas: bool) {
    let p = &sim.particles;
    let c = &sim.constraints;
    let topo = &sim.cache;
    let n = p.len();
    ordenar(k, p, cell);
    let kind = &topo.kind;
    let fixa = |i: u32| {
        let i = i as usize;
        i >= n || is_fixed(p.flags[i], p.inv_mass[i])
    };
    // mesma regra de `solver::distance::calc_distance` e de `Lote::dorme`
    let dorme = |ids: &[u32]| {
        let sono = |i: u32| kind.get(i as usize).is_some_and(|k| k & K_SLEEP != 0);
        !todas && ids.iter().any(|&i| sono(i)) && ids.iter().all(|&i| sono(i) || fixa(i))
    };
    let pontas = |ci: u32| [c.distance[ci as usize].a, c.distance[ci as usize].b];
    k.ranges.clear();
    k.ranges.push(Range::default());
    k.color_plan.clear();
    k.muscle_plan.clear();
    for m in [
        &mut k.dist_map,
        &mut k.vol_map,
        &mut k.ang_map,
        &mut k.pin_map,
        &mut k.muscle_map,
    ] {
        m.clear();
    }
    let mut dist_gpu_of = vec![u32::MAX; c.distance.len()];
    for batch in &topo.colors {
        let fim = |m: &Vec<u32>| m.len() as u32;
        let mut full = Range {
            ds: fim(&k.dist_map),
            vs: fim(&k.vol_map),
            as_: fim(&k.ang_map),
            ps: fim(&k.pin_map),
            ..Default::default()
        };
        let mut nucleo = 0;
        for (q, &ci) in batch.distance.iter().enumerate() {
            if !dorme(&pontas(ci)) {
                dist_gpu_of[ci as usize] = k.dist_map.len() as u32;
                k.dist_map.push(ci);
                nucleo += ((q as u32) < batch.nucleo) as u32;
            }
        }
        k.vol_map
            .extend((batch.volume.iter()).filter(|&&q| !dorme(&c.volume[q as usize].p)));
        k.ang_map.extend(batch.angle.iter().filter(|&&q| {
            let a = &c.angle[q as usize];
            !dorme(&[a.a, a.b, a.c])
        }));
        k.pin_map
            .extend((batch.pin.iter()).filter(|&&q| !dorme(&[c.pins[q as usize].particle])));
        (full.dc, full.vc) = (fim(&k.dist_map) - full.ds, fim(&k.vol_map) - full.vs);
        (full.ac, full.pc) = (fim(&k.ang_map) - full.as_, fim(&k.pin_map) - full.ps);
        let count = full.dc + full.vc + full.ac + full.pc;
        if count == 0 {
            continue;
        }
        let r = k.ranges.len() as u32;
        k.ranges.push(full);
        // tudo menos o reforço dos grupos rígidos, que vem no fim das distâncias
        k.ranges.push(Range { dc: nucleo, ..full });
        k.color_plan.push(ColorDispatch {
            range: r,
            count,
            class: 0,
            rigida: batch.stiff != [0; 4],
            nucleo: (r + 1, count - full.dc + nucleo, 0),
        });
    }
    // sobras: as distâncias em seguida às das cores; os músculos, mais abaixo
    k.sobra_plan = [None; 3];
    k.sobra_part.clear();
    k.sobra_ent.clear();
    let inv = &k.inv;
    let mut sobra = |s: &crate::solver::Sobra,
                     mapa: &mut Vec<u32>,
                     partes: &mut Vec<u32>,
                     ranges: &mut Vec<Range>|
     -> Option<SobraDispatch> {
        if s.is_empty() {
            return None;
        }
        let ini = mapa.len() as u32;
        partes.resize(mapa.len(), PARTES_COR);
        mapa.extend_from_slice(&s.itens);
        partes.extend(
            s.partes
                .iter()
                .map(|p| p[0].min(0xffff) | p[1].min(0xffff) << 16),
        );
        let (p0, e0) = (k.sobra_part.len() as u32, k.sobra_ent.len() as u32);
        k.sobra_part.extend(
            s.particulas
                .iter()
                .map(|&[p, a, b]| [inv[p as usize], e0 + a, e0 + b, 0]),
        );
        k.sobra_ent.extend(s.entradas.iter().map(|e| ini * 2 + e));
        let r = ranges.len() as u32;
        let (itens, particulas) = (s.itens.len() as u32, s.particulas.len() as u32);
        ranges.push(Range {
            ds: ini,
            dc: itens,
            ..Default::default()
        });
        ranges.push(Range {
            ds: p0,
            dc: particulas,
            ..Default::default()
        });
        Some(SobraDispatch {
            calc: (r, 0),
            somar: (r + 1, 0),
            itens,
            particulas,
            reforco: s.reforco,
        })
    };
    k.dist_partes.clear();
    k.mus_partes.clear();
    let fixas: Vec<bool> = if topo.sobras[..2].iter().all(Sobra::is_empty) {
        Vec::new()
    } else {
        (0..n as u32).map(fixa).collect()
    };
    for q in 0..2 {
        let ini = k.dist_map.len();
        let toda = &topo.sobras[q];
        // quem está acordado só tem ligações acordadas: a repartição da massa dele não muda
        let acordadas: Vec<u32> = (toda.itens.iter().copied())
            .filter(|&ci| !dorme(&pontas(ci)))
            .collect();
        let parte = (acordadas.len() < toda.itens.len()).then(|| {
            let mut s = Sobra::nova(acordadas, &fixas, pontas);
            s.reforco = toda.reforco;
            s
        });
        k.sobra_plan[q] = sobra(
            parte.as_ref().unwrap_or(toda),
            &mut k.dist_map,
            &mut k.dist_partes,
            &mut k.ranges,
        );
        for (g, &ci) in k.dist_map.iter().enumerate().skip(ini) {
            dist_gpu_of[ci as usize] = g as u32;
        }
    }
    // restrições quebradas ou dormindo ficam fora das faixas; vão no fim (puladas pelo solver)
    for (ci, g) in dist_gpu_of.iter_mut().enumerate() {
        if *g == u32::MAX {
            *g = k.dist_map.len() as u32;
            k.dist_map.push(ci as u32);
        }
    }
    k.dist_partes.resize(k.dist_map.len(), PARTES_COR);
    for color in topo.muscle_colors.iter().filter(|c| !c.is_empty()) {
        let r = k.ranges.len() as u32;
        let cnt = color.len() as u32;
        k.ranges.push(Range {
            ds: k.muscle_map.len() as u32,
            dc: cnt,
            ..Default::default()
        });
        k.muscle_map.extend_from_slice(color);
        k.muscle_plan.push(ColorDispatch {
            range: r,
            count: cnt,
            class: 0,
            rigida: false,
            nucleo: (r, 0, 0),
        });
    }
    k.sobra_plan[2] = sobra(
        &topo.sobras[2],
        &mut k.muscle_map,
        &mut k.mus_partes,
        &mut k.ranges,
    );
    k.mus_partes.resize(k.muscle_map.len(), PARTES_COR);
    // grupos
    let map = |i: u32| inv.get(i as usize).copied().unwrap_or(i);
    k.gparts.clear();
    for g in &c.shape {
        let cnt = g.particles.len().min(g.rest_offsets.len());
        k.gparts.extend(g.particles[..cnt].iter().map(|&i| map(i)));
    }
    k.group_of.clear();
    k.group_of
        .extend(k.perm.iter().map(|&i| topo.group_of[i as usize]));
    k.group_bond_off.clone_from(&topo.group_bond_off);
    k.group_bonds.clear();
    k.group_bonds
        .extend(topo.group_bonds.iter().map(|&ci| dist_gpu_of[ci as usize]));
    // faces por partícula (CSR) na ordem interna, faces em ordem crescente
    k.aero_off.clear();
    k.aero_off.push(0);
    k.aero_list.clear();
    for &i in &k.perm {
        let (a, b) = (
            topo.aero_offsets[i as usize],
            topo.aero_offsets[i as usize + 1],
        );
        k.aero_list
            .extend_from_slice(&topo.aero_list[a as usize..b as usize]);
        k.aero_off.push(k.aero_list.len() as u32);
    }
    k.volta = std::sync::Arc::new(Volta {
        inv: k.inv.clone(),
        dist: k
            .dist_map
            .iter()
            .map(|&ci| {
                let d = &c.distance[ci as usize];
                (ci, d.a, d.b)
            })
            .collect(),
        musculos: k
            .muscle_map
            .iter()
            .map(|&mi| {
                let m = &c.muscle[mi as usize];
                (mi, m.a, m.b)
            })
            .collect(),
        grupos: c
            .shape
            .iter()
            .map(|g| {
                let p = g.particles.first().copied().unwrap_or(u32::MAX);
                (p, g.particles.len() as u32)
            })
            .collect(),
    });
    k.n_lambdas = (k.dist_map.len()
        + k.vol_map.len()
        + k.ang_map.len()
        + k.pin_map.len()
        + k.muscle_map.len()) as u32;
    // argumentos base dos despachos indiretos das vagas de subpasso
    let wg = crate::solver::params::WG;
    let ind = &mut k.ind_base;
    ind.clear();
    let mut add = |items: u32, per: u32| {
        let (x, y) = if items == 0 {
            (0, 1)
        } else {
            groups_for(items, per)
        };
        ind.extend_from_slice(&[x, y, 1]);
    };
    k.table = table_size_for(n);
    add(n as u32, wg); // C_PART
    for _ in 1..=3 {
        add(0, 1); // reservadas
    }
    add(c.aero.len() as u32, wg); // C_AERO
    add(k.n_lambdas, wg); // C_LAMBDA
    add(c.shape.len() as u32, 1); // C_GROUPS
    add(0, 1);
    add(0, 1);
    add(n as u32, wg); // C_GPART
    add(k.table, wg); // C_GTABLE
    add(k.table.div_ceil(1024), 1); // C_GSCAN
    add(1, 1); // C_GONE
    let mut class = C_GONE + 1;
    for c in k.color_plan.iter_mut().chain(k.muscle_plan.iter_mut()) {
        c.class = class;
        add(c.count, wg);
        c.nucleo.2 = class + 1;
        add(c.nucleo.1, wg);
        class += 2;
    }
    for s in k.sobra_plan.iter_mut().flatten() {
        s.calc.1 = class;
        add(s.itens, wg);
        s.somar.1 = class + 1;
        add(s.particulas, wg);
        class += 2;
    }
}

/// Passos sem uso até um campo de distância poder sair da GPU.
const CAMPO_GUARDA: u64 = 600;

/// Garante em `k.campos` os campos dos colisores móveis. Cada um entra uma vez por revisão; os que
/// ninguém usa há tempo só saem quando outro precisa entrar.
fn guardar_campos(sim: &Sim, k: &mut Packed) {
    let agora = sim.step_index;
    let mut faltam = false;
    for c in sim.moveis.iter().filter_map(|m| m.campo.as_ref()) {
        match k.campos_em.get_mut(&c.campo.revisao()) {
            Some(e) => e.1 = agora,
            None => faltam = true,
        }
    }
    if !faltam {
        return;
    }
    k.campos_novos = true;
    if k.campos_em
        .values()
        .any(|e| agora.wrapping_sub(e.1) > CAMPO_GUARDA)
    {
        // refaz com os que estão em uso
        k.campos_em.clear();
        k.campos.clear();
    }
    for c in sim.moveis.iter().filter_map(|m| m.campo.as_ref()) {
        k.campos_em.entry(c.campo.revisao()).or_insert_with(|| {
            let em = k.campos.len() as u32;
            k.campos.extend_from_slice(c.campo.distancias());
            (em, agora)
        });
    }
}

/// Atualiza `k` com o estado de `sim`, já preparado para o passo (`ensure_topology`,
/// `forces::begin_step`, `sono::inicio`, `classificar`, `marcar_rapidas`). `fixos`: subpassos das
/// lentas e taxa das rápidas já escolhidos (um passo por envio); sem eles a GPU escolhe a cada passo.
pub(crate) fn atualizar(sim: &Sim, k: &mut Packed, fixos: Option<(u32, u32)>) {
    let p = &sim.particles;
    let c = &sim.constraints;
    let cfg = &sim.config;
    let kind = &sim.cache.kind;
    let n = p.len();
    let planar = cfg.dim == Dim::D2;
    let levels = Levels::compute(&p.radius, kind);
    let um_passo = fixos.is_some();
    let dormem = if um_passo { ligadas_que_dormem(sim) } else { 0 };
    let chave = Some((sim.cache.topo_key, dormem));
    if k.chave != chave
        || k.perm.len() != n
        || sim.step_index.wrapping_sub(k.ordenado_em) >= REORDENAR
    {
        let cell = levels.cell[levels.count.max(1) as usize - 1];
        montar(sim, k, cell, !um_passo);
        k.chave = chave;
        k.ordenado_em = sim.step_index;
    }
    let mut perm = std::mem::take(&mut k.perm);
    let mut inv = std::mem::take(&mut k.inv);
    let at = |g: usize| perm[g] as usize;
    let map = |i: u32| inv.get(i as usize).copied().unwrap_or(i);
    encher(&mut k.pos, n, |g| v4(p.pos[at(g)], 0.0));
    encher(&mut k.prev, n, |g| v4(p.prev[at(g)], 0.0));
    encher(&mut k.vel, n, |g| v4(p.vel[at(g)], 0.0));
    encher(&mut k.pd, n, |g| {
        let i = at(g);
        PData {
            inv_mass: p.inv_mass[i],
            radius: p.radius[i],
            temperature: p.temperature[i],
            moisture: p.moisture[i],
            damage: p.damage[i],
            material: p.material[i].0 as u32,
            phase: match p.phase[i] {
                Phase::Solid => 0,
                Phase::Liquid => 1,
                Phase::Gas => 2,
            },
            flags: p.flags[i].0,
            body: p.body[i].0,
            rapida: (kind[i] & K_RAPIDA != 0) as u32,
            solta: (sim.cache.presa[i] == 0) as u32 | (sim.cache.encavalada[i] as u32) << 1,
            sala: sim.cache.salas.sala(i) as u32,
        }
    });
    k.kin.clear();
    k.kin.resize(n, [0.0; 4]);
    for (&i, &t) in &sim.kinematic_targets {
        if p.is_alive(i) {
            k.kin[map(i) as usize] = v4(t, 1.0);
        }
    }
    k.listas_do_calor = (0..n).any(|i| {
        let x = kind[i];
        x & K_GRID != 0
            && (x & K_NOSELF != 0 || (sim.cache.w_cheio[i] <= 0.0 && x & K_KINEMATIC == 0))
    });
    k.has_liquid = kind.iter().any(|&x| x & K_LIQUID != 0);
    k.mats.clear();
    k.mats.extend(sim.materials.params.iter().map(|m| {
        let mut mat = Mat {
            density: m.density,
            friction: m.friction,
            cohesion: m.cohesion,
            wet_cohesion: m.wet_cohesion,
            viscosity: m.viscosity,
            conductivity: m.thermal_conductivity,
            specific_heat: m.specific_heat,
            absorption: m.water_absorption,
            restitution: m.restitution,
            granular: m.granular as u32,
            rheo_n: m.rheology.points().len() as u32,
            adhesion: m.adhesion,
            wettability: m.wettability,
            ..Default::default()
        };
        for (k, q) in m.rheology.points().iter().enumerate() {
            mat.rheo_sat[k] = q.saturation;
            mat.rheo_coh[k] = q.cohesion;
            mat.rheo_visc[k] = q.viscosity;
            mat.rheo_fluid[k] = q.fluidity;
            mat.rheo_elast[k] = q.elasticity;
            mat.rheo_yield[k] = q.yield_stress;
        }
        mat
    }));
    // colisores: os parados só quando mudam; os móveis (e as alturas deles) sempre
    if k.revisao_colisores != Some(sim.cache.revisao_colisores) {
        k.cols.clear();
        k.heights.clear();
        for (q, sc) in sim.colliders.iter().enumerate() {
            let mut col = forma(&sc.shape, sc.material.0 as u32, &mut k.heights);
            col.sala = sim.cache.salas.cols.get(q).map_or(0, |&s| s as u32);
            k.cols.push(col);
        }
        k.n_parados = k.cols.len() as u32;
        k.alturas_paradas = k.heights.len();
        k.revisao_colisores = Some(sim.cache.revisao_colisores);
    }
    k.cols.truncate(k.n_parados as usize);
    k.heights.truncate(k.alturas_paradas);
    guardar_campos(sim, k);
    for (q, m) in sim.moveis.iter().enumerate() {
        let mut col = match &m.campo {
            Some(c) => {
                let (campo, em) = (&c.campo, k.campos_em[&c.campo.revisao()].0);
                let [nx, ny, nz] = campo.dims();
                Col {
                    kind: 5,
                    material: m.material.0 as u32,
                    hf_off: em,
                    hf_nx: nx,
                    hf_nz: nz,
                    ny,
                    a: v4(c.posicao, 0.0),
                    b: v4(campo.origem(), campo.celula()),
                    q: c.rotacao.to_array(),
                    ..Default::default()
                }
            }
            None => forma(&m.shape, m.material.0 as u32, &mut k.heights),
        };
        col.centro = v4(m.centro, 0.0);
        col.vel = v4(m.velocidade, 0.0);
        col.ang = v4(m.angular, 0.0);
        col.pe = u32::from(m.pe);
        col.sala = sim.cache.salas.do_movel(q) as u32;
        k.cols.push(col);
    }
    // campos de força
    k.winds.clear();
    k.blasts.clear();
    for f in &sim.force_fields {
        match *f {
            ForceField::Wind { region, velocity } => k.winds.push(Wind {
                lo: v4(region.min, 0.0),
                hi: v4(region.max, 0.0),
                vel: v4(velocity, 0.0),
            }),
            ForceField::Blast {
                center,
                radius,
                strength,
            } => k.blasts.push(Blast {
                center: v4(center, radius),
                strength: [strength, 0.0, 0.0, 0.0],
            }),
        }
    }
    // restrições, na ordem das cores
    let (dm, dp) = (&k.dist_map, &k.dist_partes);
    encher(&mut k.dist, dm.len(), |g| {
        let d = &c.distance[dm[g] as usize];
        Dist {
            a: map(d.a),
            b: map(d.b),
            kind: d.kind.code(),
            broken: d.broken as u32,
            rest: d.rest,
            compliance: fin(d.compliance),
            break_strain: fin(d.break_strain),
            partes: dp[g],
        }
    });
    let vm = &k.vol_map;
    encher(&mut k.vols, vm.len(), |g| {
        let v = &c.volume[vm[g] as usize];
        Vol {
            p: v.p.map(map),
            rest: v.rest,
            compliance: fin(v.compliance),
            pad: [0.0; 2],
        }
    });
    let am = &k.ang_map;
    encher(&mut k.angles, am.len(), |g| {
        let a = &c.angle[am[g] as usize];
        Angle {
            a: map(a.a),
            b: map(a.b),
            c: map(a.c),
            pad: 0,
            min_angle: a.min_angle,
            max_angle: a.max_angle,
            compliance: fin(a.compliance),
            pad1: 0.0,
        }
    });
    let pm = &k.pin_map;
    encher(&mut k.pins, pm.len(), |g| {
        let q = &c.pins[pm[g] as usize];
        Pin {
            particle: map(q.particle),
            pad: [0; 3],
            tgt: v4(q.target, fin(q.compliance)),
        }
    });
    let (mm, mp) = (&k.muscle_map, &k.mus_partes);
    encher(&mut k.muscles, mm.len(), |g| {
        let m = &c.muscle[mm[g] as usize];
        Muscle {
            a: map(m.a),
            b: map(m.b),
            partes: mp[g],
            pad: 0,
            optimal: m.optimal_length,
            slack: m.tendon_slack,
            max_force: m.max_force,
            max_contraction: m.max_contraction,
            activation: m.activation,
            damping: m.damping,
            tension: m.tension,
            length: m.length,
        }
    });
    encher(&mut k.aeros, c.aero.len(), |g| {
        let f = &c.aero[g];
        Aero {
            p: f.p.map(map),
            pad: 0,
            drag: f.drag,
            lift: f.lift,
            pad1: [0.0; 2],
        }
    });
    k.groups.clear();
    k.rest_off.clear();
    for (gi, g) in c.shape.iter().enumerate() {
        let cnt = g.particles.len().min(g.rest_offsets.len());
        let rot = sim.shape_rotations.get(gi).copied();
        k.groups.push(Group {
            start: k.rest_off.len() as u32,
            count: cnt as u32,
            allow_fracture: g.allow_fracture as u32,
            pad: 0,
            stiffness: g.stiffness,
            pad1: [0.0; 3],
            rot: rot.unwrap_or(glam::Quat::IDENTITY).to_array(),
        });
        k.rest_off
            .extend(g.rest_offsets[..cnt].iter().map(|o| v4(*o, 0.0)));
    }
    // λ: [distância | volume | ângulo | pino | músculo]
    let off_vol = k.dist.len() as u32;
    let off_ang = off_vol + k.vols.len() as u32;
    let off_pin = off_ang + k.angles.len() as u32;
    let off_mus = off_pin + k.pins.len() as u32;
    // caixa de células de cada nível, com o que se pode andar até a última construção do passo
    let (mut lo, mut hi) = ([[i32::MIN; 4]; 4], [[i32::MAX; 4]; 4]);
    if fixos.is_some() {
        let folga = 1.5 * cfg.max_velocity * cfg.dt;
        let mut cx = [crate::math::Aabb::EMPTY; 4];
        for i in 0..n {
            if kind[i] & K_GRID != 0 {
                cx[levels.level_of(p.radius[i])].grow(p.pos[i]);
            }
        }
        for m in 0..levels.count as usize {
            if cx[m].min.x > cx[m].max.x {
                continue;
            }
            let f = glam::Vec3::splat(folga);
            let a = level_cell(cx[m].min - f, &levels, m);
            let b = level_cell(cx[m].max + f, &levels, m);
            lo[m] = [a[0], a[1], a[2], 0];
            hi[m] = [b[0], b[1], b[2], 0];
        }
    } else {
        // células extremas possíveis: longe do limite de i32 para as contas do WGSL
        lo = [[-1_000_000_000; 4]; 4];
        hi = [[1_000_000_000; 4]; 4];
    }
    let na_grade = kind.iter().filter(|&&x| x & K_GRID != 0).count() as u32;
    let norm = FluidNorm::new(planar);
    let ha_rapidas = kind.iter().any(|x| x & K_RAPIDA != 0);
    let (bmin, bmax) = cfg
        .bounds
        .map_or(([0.0; 4], [0.0; 4]), |b| (v4(b.min, 0.0), v4(b.max, 0.0)));
    let opts = cfg.thermal as u32
        | ((cfg.adaptive_substeps && fixos.is_none()) as u32) << 1
        | (k.has_liquid as u32) << 2
        | (!c.aero.is_empty() as u32) << 3
        | (cfg.bounds.is_some() as u32) << 4;
    let base = fixos.map_or(cfg.substeps.max(1), |f| f.0);
    let pedido = sim.cache.pedido;
    // sem adaptação, a taxa é a mesma conta da CPU
    let taxa = fixos.map_or(
        if ha_rapidas {
            pedido.max(base).div_ceil(base)
        } else {
            1
        },
        |f| f.1,
    );
    let wake = cfg.wake_speed;
    k.params = Params {
        n: n as u32,
        table_mask: k.table - 1,
        n_groups: k.groups.len() as u32,
        n_colliders: k.n_parados,
        n_winds: k.winds.len() as u32,
        n_blasts: k.blasts.len() as u32,
        dim2: planar as u32,
        opts,
        dt: cfg.dt,
        cell: levels.cell[0],
        inv_cell: 1.0 / levels.cell[0].max(1e-6),
        plane_z: cfg.plane_z,
        gravity: v4(cfg.gravity, cfg.max_velocity),
        wind: v4(cfg.wind, cfg.air_density),
        ambient: [
            cfg.ambient_temperature,
            cfg.ambient_exchange,
            cfg.ambient_humidity,
            wake,
        ],
        sub: [base, cfg.max_substeps.max(base), cfg.iterations.max(1), 0],
        fluid: [norm.s1, norm.g1, cfg.impact_threshold, cfg.limiar_sono],
        bmin,
        bmax,
        lam_off: [off_vol, off_ang, off_pin, off_mus],
        counts: [
            k.dist.len() as u32,
            k.aeros.len() as u32,
            k.muscles.len() as u32,
            k.gparts.len() as u32,
        ],
        counts2: [
            k.mats.len() as u32,
            k.table,
            k.n_lambdas,
            k.pins.len() as u32,
        ],
        counts3: [
            k.ind_base.len() as u32 / 3,
            cfg.collision_iterations.clamp(1, cfg.iterations.max(1)),
            cfg.soft_extra_iterations as u32,
            // contatos depois do shape matching e dos músculos (ver `ContactOrder`)
            crate::solver::contacts_last(cfg, !k.muscles.is_empty()) as u32,
        ],
        lv_thr: levels.thr,
        lv_cell: levels.cell,
        lv_rmax: levels.rmax,
        lv_info: [
            levels.count,
            levels
                .liquid
                .iter()
                .enumerate()
                .fold(0, |m, (l, &q)| m | ((q as u32) << l)),
            na_grade,
            levels.folga.to_bits(),
        ],
        extra: [sim.moveis.len() as u32, taxa, pedido, ha_rapidas as u32],
        lv_lo: lo,
        lv_hi: hi,
        salas: std::array::from_fn(|s| {
            v4(
                sim.cache.salas.centros.get(s).copied().unwrap_or_default(),
                0.0,
            )
        }),
    };
    k.ctrl = Ctrl {
        n_sub: base,
        taxa,
        step: sim.step_index as u32,
        blast: (!k.blasts.is_empty()) as u32,
        ..Default::default()
    };
    k.perm = std::mem::take(&mut perm);
    k.inv = std::mem::take(&mut inv);
}

/// Vagas de subpasso a codificar: as usadas, se já escolhidas; senão o teto.
pub(crate) fn vagas(k: &Packed) -> u32 {
    let p = &k.params;
    if p.opts & 2 == 0 {
        return p.sub[0] * p.extra[1];
    }
    if p.extra[3] == 0 {
        return p.sub[1];
    }
    // lentas `n` em [base, teto], rápidas até max(teto, pedido, n) arredondadas para múltiplo de n
    (p.sub[0]..=p.sub[1])
        .map(|n| n * p.sub[1].max(p.extra[2]).max(n).div_ceil(n))
        .max()
        .unwrap_or(p.sub[1])
}

/// Código de Morton (21 bits por eixo) de uma célula.
fn morton(c: [i32; 3]) -> u64 {
    fn spread(v: i32) -> u64 {
        let mut x = ((v as i64 + (1 << 20)) as u64) & 0x1f_ffff;
        x = (x | (x << 32)) & 0x001f_0000_0000_ffff;
        x = (x | (x << 16)) & 0x001f_0000_ff00_00ff;
        x = (x | (x << 8)) & 0x100f_00f0_0f00_f00f;
        x = (x | (x << 4)) & 0x10c3_0c30_c30c_30c3;
        x = (x | (x << 2)) & 0x1249_2492_4924_9249;
        x
    }
    spread(c[0]) | (spread(c[1]) << 1) | (spread(c[2]) << 2)
}

/// Ordena as partículas na GPU pela curva de Morton das células, com as que dormem no fim (vizinhas
/// ficam perto na memória: os gathers leem dados coerentes). Os índices externos não mudam: `perm`
/// leva da ordem interna à original, e os kernels usam o índice original (`oid`) onde a ordem importa
/// (ordem dentro do balde, desempates, ruído), então o resultado é o mesmo da ordem original.
fn ordenar(k: &mut Packed, p: &crate::particle::Particles, cell: f32) {
    use rayon::prelude::*;
    let n = p.len();
    let inv_cell = 1.0 / cell.max(1e-6);
    let mut keys: Vec<(u64, u32)> = (0..n as u32)
        .into_par_iter()
        .with_min_len(4096)
        .map(|i| {
            let key = if p.is_alive(i) {
                let dorme = p.flags[i as usize].contains(crate::ParticleFlags::SLEEPING);
                morton(crate::grid::cell_coord(p.pos[i as usize], inv_cell)) | (dorme as u64) << 63
            } else {
                u64::MAX
            };
            (key, i)
        })
        .collect();
    keys.par_sort_unstable();
    k.perm.clear();
    k.perm.extend(keys.iter().map(|&(_, i)| i));
    k.inv.clear();
    k.inv.resize(n, 0);
    for (g, &i) in k.perm.iter().enumerate() {
        k.inv[i as usize] = g as u32;
    }
}
