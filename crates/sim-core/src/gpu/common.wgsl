// sim-core / GPU: definições comuns (estruturas, ligações, utilitários).
// O cabeçalho de constantes (params.rs::wgsl_constants) é inserido antes deste arquivo.
// Cada kernel replica uma função do solver de referência na CPU (src/solver/*.rs).

struct Params {
    n: u32,
    table_mask: u32,
    n_groups: u32,
    n_colliders: u32,
    n_winds: u32,
    n_blasts: u32,
    dim2: u32,
    opts: u32,
    dt: f32,
    cell: f32,
    inv_cell: f32,
    plane_z: f32,
    gravity: vec4<f32>,   // w = velocidade máxima
    wind: vec4<f32>,      // w = densidade do ar
    ambient: vec4<f32>,   // x T ambiente, y troca, z umidade, w velocidade de acordar
    sub: vec4<u32>,       // x subpassos, y teto, z iterações, w ligações de fratura
    fluid: vec4<f32>,     // x s1, y g1, z limiar de impacto, w limiar do sono
    bmin: vec4<f32>,
    bmax: vec4<f32>,
    lam_off: vec4<u32>,   // x volume, y ângulo, z pino, w músculo (distância começa em 0)
    counts: vec4<u32>,    // x distância, y faces, z músculos, w partículas em grupos
    counts2: vec4<u32>,   // x materiais, y tabela, z lambdas, w pinos
    counts3: vec4<u32>,   // x classes de despacho indireto
    lv_thr: vec4<f32>,    // níveis da grade por raio (solver/levels.rs): limiares de raio
    lv_cell: vec4<f32>,   // lado da célula de cada nível
    lv_rmax: vec4<f32>,   // maior raio de cada nível
    lv_info: vec4<u32>,   // x quantidade de níveis, y máscara de níveis com líquido, z na grade, w folga mínima (bits de f32)
    extra: vec4<u32>,     // x colisores móveis, y taxa fixa (0 = calculada), z subpassos pedidos, w há rápidas
    lv_lo: array<vec4<i32>, 4>, // caixa de células ocupadas de cada nível
    lv_hi: array<vec4<i32>, 4>,
    salas: array<vec4<f32>, 32>, // centro das posições locais de cada sala (salas.rs)
}

struct Ctrl {
    vmax_bits: atomic<u32>,  // maior velocidade/raio das partículas lentas
    vmaxr_bits: atomic<u32>, // idem, das rápidas
    n_sub: u32,              // subpassos das lentas
    taxa: u32,               // subpassos das rápidas por subpasso das lentas
    sub_index: u32,
    live: u32,
    h: f32,                  // subpasso das rápidas
    hl: f32,                 // subpasso das lentas
    completo: u32,           // as lentas participam deste subpasso
    step: u32,
    blast: u32,
    moved: atomic<u32>,
    grid_builds: u32,
    contatos: atomic<u32>,
    estouro: atomic<u32>,
    estouro_agora: atomic<u32>,
    nan: atomic<u32>,
    dens_soma: atomic<u32>,
    dens_n: atomic<u32>,
    dens_max: atomic<u32>,
    t: f32,                  // tempo do passo no começo do subpasso
    extra_total: atomic<u32>, // vizinhas excedentes na última construção
    internas: u32,            // listas do calor: com as do próprio corpo e as das fixas
    grupos: atomic<u32>,      // grupos rígidos que não dormem neste passo
}

struct PData {
    inv_mass: f32,
    radius: f32,
    temperature: f32,
    moisture: f32,
    damage: f32,
    material: u32,
    phase: u32,
    flags: u32,
    body: u32,
    rapida: u32, // ilha com mais subpassos (ou em volta dela)
    solta: u32,  // bit 0: grão sem restrição nenhuma; bit 1: montada dentro de uma vizinha (Topology::encavalada)
    sala: u32,
}

struct Mat {
    density: f32,
    friction: f32,
    cohesion: f32,
    wet_cohesion: f32,
    viscosity: f32,
    conductivity: f32,
    specific_heat: f32,
    absorption: f32,
    restitution: f32,
    granular: u32,
    rheo_n: u32,
    adhesion: f32,
    // curva de reologia (material.rs::Rheology), um componente por ponto
    rheo_sat: vec4<f32>,
    rheo_coh: vec4<f32>,
    rheo_visc: vec4<f32>,
    rheo_fluid: vec4<f32>,
    rheo_elast: vec4<f32>,
    rheo_yield: vec4<f32>,
    wettability: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

struct Col {
    kind: u32,
    material: u32,
    hf_off: u32,
    hf_nx: u32,
    hf_nz: u32,
    ny: u32,            // campo de distância: nós em Y (X e Z em hf_nx e hf_nz)
    pe: u32,            // móveis: é um pé (ColisorMovel::pe)
    sala: u32,
    a: vec4<f32>,
    b: vec4<f32>,
    q: vec4<f32>,
    lo: vec4<f32>,      // caixa (parados)
    hi: vec4<f32>,
    centro: vec4<f32>,  // móveis: centro, velocidade e velocidade angular no começo do passo
    vel: vec4<f32>,
    ang: vec4<f32>,
}

struct Wind {
    lo: vec4<f32>,
    hi: vec4<f32>,
    vel: vec4<f32>,
}

struct Blast {
    center: vec4<f32>,   // w = raio
    strength: vec4<f32>, // x = intensidade
}

struct Dist {
    a: u32,
    b: u32,
    kind: u32,
    broken: u32,
    rest: f32,
    compliance: f32,
    break_strain: f32,
    partes: u32, // restrições da sobra em que estão as pontas A (16 bits baixos) e B
}

struct Vol {
    p: vec4<u32>,
    rest: f32,
    compliance: f32,
    pad0: f32,
    pad1: f32,
}

struct Angle {
    a: u32,
    b: u32,
    c: u32,
    pad: u32,
    min_angle: f32,
    max_angle: f32,
    compliance: f32,
    pad1: f32,
}

struct Pin {
    particle: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    tgt: vec4<f32>, // w = compliance
}

struct Muscle {
    a: u32,
    b: u32,
    partes: u32,
    pad1: u32,
    optimal: f32,
    slack: f32,
    max_force: f32,
    max_contraction: f32,
    activation: f32,
    damping: f32,
    tension: f32,
    length: f32,
}

struct Aero {
    p0: u32,
    p1: u32,
    p2: u32,
    pad: u32,
    drag: f32,
    lift: f32,
    pad1: f32,
    pad2: f32,
}

struct Group {
    start: u32,
    count: u32,
    allow_fracture: u32,
    pad: u32,
    stiffness: f32,
    pad1: f32,
    pad2: f32,
    pad3: f32,
    rot: vec4<f32>,
}

// excedente da lista de vizinhos de uma partícula
struct Ext {
    n: atomic<u32>,
    cur: atomic<u32>,
    off: u32,
    pad: u32,
}

struct Frame {
    origin: vec4<f32>,
    c: vec4<f32>,
    r: vec4<f32>,
    mu: vec4<f32>, // w = massa
    // lista dos grupos que não dormem (`k_grupos`): o grupo da posição, e a classe do grupo deste índice
    lista: u32,
    classe: u32,
    pad0: u32,
    pad1: u32,
}

// faixas de um despacho colorido: (início, quantidade) de distância, volume, ângulo e pino
// (os músculos usam só a primeira)
struct Range {
    ds: u32,
    dc: u32,
    vs: u32,
    vc: u32,
    as_: u32,
    ac: u32,
    ps: u32,
    pc: u32,
}

@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> ctrl: Ctrl;
@group(0) @binding(2) var<storage, read_write> pos: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> prev: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> vel: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> pd: array<PData>;
@group(0) @binding(6) var<storage, read_write> wbuf: array<f32>;
@group(0) @binding(7) var<storage, read_write> kindb: array<u32>;
@group(0) @binding(8) var<storage, read_write> delta: array<vec4<f32>>;
@group(0) @binding(10) var<storage, read_write> goal: array<vec4<f32>>;
@group(0) @binding(11) var<storage, read_write> aero_force: array<vec4<f32>>;
@group(0) @binding(12) var<storage, read_write> pbf_lambda: array<f32>;
@group(0) @binding(13) var<storage, read_write> density: array<f32>;
@group(0) @binding(14) var<storage, read_write> ccount: array<u32>;
@group(0) @binding(15) var<storage, read_write> wake: array<atomic<u32>>;
@group(0) @binding(16) var<storage, read_write> impact: array<vec4<f32>>;
@group(0) @binding(17) var<storage, read_write> therm: array<vec2<f32>>;
@group(0) @binding(18) var<storage, read_write> cell_count: array<atomic<u32>>;
@group(0) @binding(19) var<storage, read_write> cell_start: array<u32>;
@group(0) @binding(20) var<storage, read_write> cell_cursor: array<atomic<u32>>;
@group(0) @binding(21) var<storage, read_write> sorted: array<u32>;
@group(0) @binding(22) var<storage, read_write> sorted_cell: array<vec4<i32>>;
@group(0) @binding(23) var<storage, read_write> pcell: array<vec4<i32>>;
@group(0) @binding(24) var<storage, read_write> sorted_pos: array<vec4<f32>>;
@group(0) @binding(25) var<storage, read_write> block_sums: array<u32>;
@group(0) @binding(26) var<storage, read_write> nbr: array<u32>;
@group(0) @binding(27) var<storage, read_write> nbr_count: array<u32>;
@group(0) @binding(28) var<storage, read> mats: array<Mat>;
@group(0) @binding(29) var<storage, read> cols: array<Col>;
@group(0) @binding(30) var<storage, read> heights: array<f32>;
@group(0) @binding(31) var<storage, read> winds: array<Wind>;
@group(0) @binding(32) var<storage, read> blasts: array<Blast>;
@group(0) @binding(33) var<storage, read_write> kin: array<vec4<f32>>;
@group(0) @binding(34) var<storage, read_write> dist: array<Dist>;
@group(0) @binding(35) var<storage, read_write> lambdas: array<f32>;
@group(0) @binding(36) var<storage, read> vols: array<Vol>;
@group(0) @binding(37) var<storage, read> angles: array<Angle>;
@group(0) @binding(38) var<storage, read> pins: array<Pin>;
@group(0) @binding(39) var<storage, read_write> muscles: array<Muscle>;
@group(0) @binding(40) var<storage, read> aeros: array<Aero>;
@group(0) @binding(41) var<storage, read_write> face_force: array<vec4<f32>>;
@group(0) @binding(42) var<storage, read> aero_off: array<u32>;
@group(0) @binding(43) var<storage, read> aero_list: array<u32>;
@group(0) @binding(44) var<storage, read_write> groups: array<Group>;
@group(0) @binding(45) var<storage, read> gparts: array<u32>;
@group(0) @binding(47) var<storage, read> rest_off: array<vec4<f32>>;
@group(0) @binding(48) var<storage, read> group_of: array<u32>;
@group(0) @binding(49) var<storage, read_write> frames: array<Frame>;
// lista de vizinhos cheia
@group(0) @binding(51) var<storage, read_write> cheia: array<u32>;
// restrições de distância quebradas no passo (um bit cada)
@group(0) @binding(58) var<storage, read_write> quebras: array<atomic<u32>>;
// impulsos dos colisores móveis: 7 inteiros de 64 bits (baixo, alto) por colisor
@group(0) @binding(59) var<storage, read_write> acum: array<atomic<u32>>;
@group(0) @binding(53) var<storage, read_write> build_pos: array<vec4<f32>>;
@group(0) @binding(54) var<storage, read_write> ext: array<Ext>;
@group(0) @binding(64) var<storage, read_write> extra: array<u32>;
// sobra da coloração: correções das duas pontas (w = dano), partículas (id, início, fim) e entradas
@group(0) @binding(65) var<storage, read_write> sobra_out: array<vec4<f32>>;
@group(0) @binding(66) var<storage, read> sobra_part: array<vec4<u32>>;
@group(0) @binding(67) var<storage, read> sobra_ent: array<u32>;
@group(0) @binding(55) var<storage, read> group_bond_off: array<u32>;
@group(0) @binding(56) var<storage, read> group_bonds: array<u32>;
// índice original (CPU) de cada partícula na ordem interna (ordem por célula)
@group(0) @binding(57) var<storage, read> oid: array<u32>;
// distâncias dos campos em grade, um depois do outro
@group(0) @binding(63) var<storage, read> campos: array<f32>;
// posição e raio na ordem dos índices da `Sim`, para o render (raio 0 = morta)
@group(0) @binding(62) var<storage, read_write> saida: array<vec4<f32>>;
@group(0) @binding(61) var<storage, read_write> ind: array<u32>;
@group(0) @binding(52) var<storage, read> ind_base: array<u32>;

@group(0) @binding(60) var<uniform> R: Range;

// ---- marcadores e classes (iguais a ParticleFlags e solver::K_*) ----
const F_DEAD: u32 = 1u;
const F_FIXED: u32 = 2u;
const F_KINEMATIC: u32 = 4u;
const F_NO_SELF: u32 = 16u;
const F_SLEEPING: u32 = 32u;
const F_NO_COLLIDE: u32 = 128u;
const F_FLUIDA: u32 = 256u;
const F_POSTA: u32 = 0xFFF00000u;
const F_SAINDO: u32 = 20u;
// só dentro da fase de velocidades: marcada e ainda dentro de um colisor parado
const F_DENTRO: u32 = 0x80000u;
// posta dentro de outro corpo sólido (ParticleFlags::ENTRE)
const F_ENTRE: u32 = 0x40000u;

const K_LIQUID: u32 = 1u;
const K_GAS: u32 = 2u;
const K_GRANULAR: u32 = 4u;
const K_GRID: u32 = 8u;
const K_NOSELF: u32 = 16u;
const K_SLEEP: u32 = 32u;
const K_KINEMATIC: u32 = 64u;
const K_RAPIDA: u32 = 128u;

const PAIR_NONE: u32 = 0u;
const PAIR_CONTACT: u32 = 1u;
const PAIR_GAS: u32 = 2u;

const PHASE_LIQUID: u32 = 1u;
const PHASE_GAS: u32 = 2u;

const DK_BEND: u32 = 1u;
const DK_TETHER: u32 = 4u;
const DK_STRUCTURAL: u32 = 0u;
// ligante entre peças (DistanceKind::Ligante): só quebra por tração
const DK_LIGANTE: u32 = 5u;

const NONE_U: u32 = 0xffffffffu;
const NO_CELL: i32 = -2147483648;
const PI: f32 = 3.14159265358979;
const BIG: f32 = 3.0e38;

const OPT_THERMAL: u32 = 1u;
const OPT_ADAPTIVE: u32 = 2u;
const OPT_BOUNDS: u32 = 16u;

fn is_live() -> bool {
    return ctrl.live != 0u;
}

// ---- duas taxas de subpasso (solver/mod.rs::Sub) ----
// inverso de massa no subpasso: quem não participa é obstáculo parado
fn wa(i: u32) -> f32 {
    if (ctrl.completo == 0u && (kindb[i] & K_RAPIDA) == 0u) { return 0.0; }
    return wbuf[i];
}

fn h_de(k: u32) -> f32 {
    if ((k & K_RAPIDA) != 0u) { return ctrl.h; }
    return ctrl.hl;
}

// a restrição (pelas classes das pontas juntas) participa do subpasso
fn restricao_ativa(k: u32) -> bool {
    return ctrl.completo != 0u || (k & K_RAPIDA) != 0u;
}

// infinito ou NaN, pelos bits (o compilador pode supor que NaN não existe)
fn ruim(v: vec3<f32>) -> bool {
    let e = bitcast<vec3<u32>>(v) & vec3<u32>(0x7f800000u);
    return any(e == vec3<u32>(0x7f800000u));
}

fn lin_id(gid: vec3<u32>, nwg: vec3<u32>) -> u32 {
    // despachos 2D sempre usam 65535 grupos em x (ver gpu::layout::groups_for); não depende de
    // `num_workgroups`, que vale 0 em despachos indiretos sem validação no D3D12
    return gid.x + gid.y * DISPATCH_X * WG;
}

fn mat_of(id: u32) -> Mat {
    if (id < P.counts2.x) {
        return mats[id];
    }
    return mats[0];
}

fn is_dead(i: u32) -> bool {
    return (pd[i].flags & F_DEAD) != 0u;
}

fn is_fixed(i: u32) -> bool {
    let f = pd[i].flags;
    return pd[i].inv_mass <= 0.0 || (f & F_FIXED) != 0u || (f & F_DEAD) != 0u;
}

fn effective_w(flags: u32, inv_mass: f32) -> f32 {
    if ((flags & (F_DEAD | F_FIXED | F_KINEMATIC | F_SLEEPING)) != 0u) {
        return 0.0;
    }
    return inv_mass;
}

fn kind_of(flags: u32, phase: u32, granular: bool, fluid: bool) -> u32 {
    if ((flags & F_DEAD) != 0u) {
        return 0u;
    }
    var k = 0u;
    if (phase == PHASE_LIQUID) {
        k = k | K_LIQUID;
    } else if (phase == PHASE_GAS) {
        k = k | K_GAS;
    } else if (granular) {
        k = k | K_GRANULAR;
        // lama e lodo: o granular escoa como líquido (solver/mod.rs::particle_kind)
        if (fluid) { k = k | K_LIQUID; }
    }
    if ((flags & F_NO_COLLIDE) == 0u) { k = k | K_GRID; }
    if ((flags & F_NO_SELF) != 0u) { k = k | K_NOSELF; }
    if ((flags & F_SLEEPING) != 0u) { k = k | K_SLEEP; }
    if ((flags & F_KINEMATIC) != 0u) { k = k | K_KINEMATIC; }
    return k;
}

fn pair_kind(ki: u32, kj: u32, bi: u32, bj: u32) -> u32 {
    if (bi == bj && bi != 0u && ((ki | kj) & K_NOSELF) != 0u) {
        return PAIR_NONE;
    }
    let li = (ki & K_LIQUID) != 0u;
    let lj = (kj & K_LIQUID) != 0u;
    let gi = (ki & K_GAS) != 0u;
    let gj = (kj & K_GAS) != 0u;
    if (li && lj) { return PAIR_NONE; }
    if (gi && gj) { return PAIR_GAS; }
    if ((gi && lj) || (li && gj)) { return PAIR_NONE; }
    return PAIR_CONTACT;
}

fn fallback_normal(i: u32, j: u32) -> vec3<f32> {
    if (oid[i] < oid[j]) { return vec3<f32>(0.0, 1.0, 0.0); }
    return vec3<f32>(0.0, -1.0, 0.0);
}

fn thermal_mass(inv_mass: f32, radius: f32, dens: f32) -> f32 {
    if (inv_mass > 0.0) {
        return 1.0 / inv_mass;
    }
    return max(dens * 4.0 / 3.0 * PI * radius * radius * radius, 1e-6);
}

fn neighbors_start(i: u32) -> u32 {
    return i * MAX_NEIGHBORS;
}

// Vizinha `q` de uma partícula: as `c0` da lista base e depois o excedente. `eo` = início do excedente
// menos `c0` (solver/mod.rs::Listas).
fn vizinha(base: u32, c0: u32, eo: u32, q: u32) -> u32 {
    if (q < c0) { return nbr[base + q]; }
    return extra[eo + q];
}

// ---- grade em níveis por raio (solver/levels.rs) ----
fn level_of(r: f32) -> u32 {
    var l = 0u;
    loop {
        if (l + 1u >= P.lv_info.x || r < P.lv_thr[l]) { break; }
        l = l + 1u;
    }
    return l;
}

fn level_liquid(m: u32) -> bool {
    return ((P.lv_info.y >> m) & 1u) != 0u;
}

// maior raio de lista entre uma partícula de raio `ri` e as do nível `m`
fn level_reach(ri: f32, liquid_i: bool, m: u32) -> f32 {
    let rs = ri + P.lv_rmax[m];
    var f = INTERACTION_FACTOR;
    if (liquid_i || level_liquid(m)) { f = max(INTERACTION_FACTOR, FLUID_KERNEL_FACTOR * 0.5); }
    let folga = bitcast<f32>(P.lv_info.w);
    return rs * f + max(NEIGHBOR_MARGIN * ri, folga) + max(NEIGHBOR_MARGIN * P.lv_rmax[m], folga);
}

fn level_cell(p: vec3<f32>, m: u32) -> vec3<i32> {
    let c = clamp(floor(p / P.lv_cell[m]), vec3<f32>(-1.0e9), vec3<f32>(1.0e9));
    return vec3<i32>(c);
}

fn hash_cell(c: vec3<i32>, m: u32) -> u32 {
    return ((bitcast<u32>(c.x) * 73856093u) ^ (bitcast<u32>(c.y) * 19349663u)
        ^ (bitcast<u32>(c.z) * 83492791u) ^ (m * 2654435761u)) & P.table_mask;
}

// ---- hash e ruído (forces.rs) ----
fn hash_u32(x0: u32) -> u32 {
    var x = x0;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}

fn noise3(i: u32, seed: u32) -> vec3<f32> {
    let a = hash_u32((i * 3u + 0u) ^ seed);
    let b = hash_u32((i * 3u + 1u) ^ seed);
    let c = hash_u32((i * 3u + 2u) ^ seed);
    let s = 2.0 / 16777216.0;
    return vec3<f32>(f32(a >> 8u) * s - 1.0, f32(b >> 8u) * s - 1.0, f32(c >> 8u) * s - 1.0);
}

fn step_seed(step: u32) -> u32 {
    return hash_u32((step * 0x9E3779B9u) ^ 0x5bd1e995u);
}

fn wind_at(p: vec3<f32>) -> vec3<f32> {
    var w = P.wind.xyz;
    for (var k = 0u; k < P.n_winds; k = k + 1u) {
        let f = winds[k];
        if (all(p >= f.lo.xyz) && all(p <= f.hi.xyz)) {
            w = w + f.vel.xyz;
        }
    }
    return w;
}

// ---- quatérnios (mesmas fórmulas do glam) ----
fn quat_mul(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(
        a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
        a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
        a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    );
}

fn quat_rotate(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let b = q.xyz;
    let b2 = dot(b, b);
    return v * (q.w * q.w - b2) + b * (dot(v, b) * 2.0) + cross(b, v) * (q.w * 2.0);
}

fn quat_normalize(q: vec4<f32>) -> vec4<f32> {
    let l = length(q);
    if (l > 0.0) { return q / l; }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0);
}

fn quat_axis_angle(axis: vec3<f32>, angle: f32) -> vec4<f32> {
    let s = sin(angle * 0.5);
    let c = cos(angle * 0.5);
    return vec4<f32>(axis * s, c);
}

fn quat_to_mat(q: vec4<f32>) -> mat3x3<f32> {
    let x2 = q.x + q.x;
    let y2 = q.y + q.y;
    let z2 = q.z + q.z;
    let xx = q.x * x2;
    let xy = q.x * y2;
    let xz = q.x * z2;
    let yy = q.y * y2;
    let yz = q.y * z2;
    let zz = q.z * z2;
    let wx = q.w * x2;
    let wy = q.w * y2;
    let wz = q.w * z2;
    return mat3x3<f32>(
        vec3<f32>(1.0 - (yy + zz), xy + wz, xz - wy),
        vec3<f32>(xy - wz, 1.0 - (xx + zz), yz + wx),
        vec3<f32>(xz + wy, yz - wx, 1.0 - (xx + yy)),
    );
}

// ---- kernels do PBF (fluid.rs) ----
fn poly6(r2: f32, hk: f32) -> f32 {
    let h2 = hk * hk;
    if (r2 >= h2) { return 0.0; }
    let d = h2 - r2;
    let d3 = d * d * d;
    if (P.dim2 != 0u) {
        let h4 = h2 * h2;
        return 4.0 / (PI * h4 * h4) * d3;
    }
    let h3 = h2 * hk;
    return 315.0 / (64.0 * PI * h3 * h3 * h3) * d3;
}

fn spiky_grad(r: f32, hk: f32) -> f32 {
    if (r >= hk) { return 0.0; }
    let d = hk - r;
    if (P.dim2 != 0u) {
        let h5 = hk * hk * hk * hk * hk;
        return -30.0 / (PI * h5) * d * d;
    }
    let h6 = hk * hk * hk * hk * hk * hk;
    return -45.0 / (PI * h6) * d * d;
}

fn fluid_rest(r: f32) -> f32 {
    if (P.dim2 != 0u) { return P.fluid.x / (r * r); }
    return P.fluid.x / (r * r * r);
}

fn fluid_grad_scale(r: f32) -> f32 {
    return P.fluid.y / (r * r);
}

fn pair_kernel(ri: f32, rj: f32) -> f32 {
    return FLUID_KERNEL_FACTOR * 0.5 * (ri + rj);
}

fn pmass(inv_mass: f32) -> f32 {
    if (inv_mass > 0.0) { return 1.0 / inv_mass; }
    return 1.0;
}

// ---- granular.rs ----
// Ponto k da curva de reologia: (coesão, viscosidade, fluidez, elasticidade).
fn rheo_point(m: Mat, k: u32) -> vec4<f32> {
    return vec4<f32>(m.rheo_coh[k], m.rheo_visc[k], m.rheo_fluid[k], m.rheo_elast[k]);
}

// Comportamento com esta umidade (material.rs::MaterialParams::rheology_at):
// (coesão, viscosidade, fluidez, elasticidade).
fn rheo_at(m: Mat, moisture: f32) -> vec4<f32> {
    var s = 0.0;
    if (m.absorption > 0.0) {
        s = clamp(moisture / m.absorption, 0.0, 1.0);
    }
    let n = min(m.rheo_n, 4u);
    if (n == 0u) {
        return vec4<f32>(clamp(m.cohesion + (m.wet_cohesion - m.cohesion) * s, 0.0, 1.0), m.viscosity, 0.0, 0.0);
    }
    if (s <= m.rheo_sat[0]) {
        return rheo_point(m, 0u);
    }
    for (var k = 1u; k < n; k = k + 1u) {
        let b = m.rheo_sat[k];
        if (s <= b) {
            let a = m.rheo_sat[k - 1u];
            let t = clamp((s - a) / max(b - a, 1e-6), 0.0, 1.0);
            return mix(rheo_point(m, k - 1u), rheo_point(m, k), t);
        }
    }
    return rheo_point(m, n - 1u);
}

// Limite de escoamento com esta umidade, Pa.
fn rheo_yield_at(m: Mat, moisture: f32) -> f32 {
    let n = min(m.rheo_n, 4u);
    if (n == 0u) { return 0.0; }
    var s = 0.0;
    if (m.absorption > 0.0) { s = clamp(moisture / m.absorption, 0.0, 1.0); }
    if (s <= m.rheo_sat[0]) { return m.rheo_yield[0]; }
    for (var k = 1u; k < n; k = k + 1u) {
        let b = m.rheo_sat[k];
        if (s <= b) {
            let a = m.rheo_sat[k - 1u];
            return mix(m.rheo_yield[k - 1u], m.rheo_yield[k], clamp((s - a) / max(b - a, 1e-6), 0.0, 1.0));
        }
    }
    return m.rheo_yield[n - 1u];
}

// camada de líquido que faltaria do lado de dentro de um colisor (fluid.rs::camada_fantasma):
// densidade relativa e a derivada na distância
fn camada_fantasma(d: f32, r: f32) -> vec2<f32> {
    let hk = FLUID_KERNEL_FACTOR * r;
    let z = max(d, 0.0) + r;
    if (z >= hk) { return vec2<f32>(0.0); }
    let q = z / hk;
    let a2 = 1.0 - q * q;
    let s_i = fluid_rest(r);
    if (P.dim2 != 0u) {
        let k = 1.0 / (2.0 * r * s_i);
        let a = sqrt(a2);
        let l = log((a + 1.0) / q);
        let g = l - 2.0 * a + 0.5 * (a + q * q * l);
        return vec2<f32>(k * 1.1641026 / hk * a2 * a2 * a2 * a, -k * 60.0 * q / (PI * hk * hk) * g);
    }
    let k = 1.0 / (4.0 * r * r * s_i);
    let b = 1.0 - q;
    return vec2<f32>(k * 1.2304688 / hk * a2 * a2 * a2 * a2, -k * 30.0 * q * b * b * b / (hk * hk));
}

fn peso_solido(ri: f32, rj: f32) -> f32 {
    let q = rj / ri;
    var v = q * q;
    if (P.dim2 == 0u) { v = v * q; }
    return PBF_SOLID_WEIGHT * min(v, PBF_SOLID_MAX);
}

fn capilar(r: f32) -> f32 {
    let q = CAPILLARY_LENGTH / r;
    return min(q * q, 1.0);
}

fn effective_cohesion(m: Mat, moisture: f32) -> f32 {
    return rheo_at(m, moisture).x;
}

// Atrito de uma partícula: o do material; num granular, × (1 − fluidez) (plástico).
fn particle_mu(m: Mat, moisture: f32) -> f32 {
    if (m.granular != 0u) {
        return m.friction * (1.0 - clamp(rheo_at(m, moisture).z, 0.0, 1.0));
    }
    return m.friction;
}

// ---- colisores (collider.rs::signed_distance) ----
fn hf_sample(c: Col, ix: i32, iz: i32) -> f32 {
    let x = u32(clamp(ix, 0, i32(c.hf_nx) - 1));
    let z = u32(clamp(iz, 0, i32(c.hf_nz) - 1));
    return heights[c.hf_off + z * c.hf_nx + x] + c.a.y;
}

fn hf_height(c: Col, x: f32, z: f32) -> f32 {
    let cell = c.b.x;
    let fx = (x - c.a.x) / cell;
    let fz = (z - c.a.z) / cell;
    let ix = i32(floor(fx));
    let iz = i32(floor(fz));
    let tx = fx - f32(ix);
    let tz = fz - f32(iz);
    let h00 = hf_sample(c, ix, iz);
    let h10 = hf_sample(c, ix + 1, iz);
    let h01 = hf_sample(c, ix, iz + 1);
    let h11 = hf_sample(c, ix + 1, iz + 1);
    let a = h00 + (h10 - h00) * tx;
    let b = h01 + (h11 - h01) * tx;
    return a + (b - a) * tz;
}

// sinal como f32::signum (zero conta como positivo)
fn sgn(x: f32) -> f32 {
    return select(-1.0, 1.0, x >= 0.0);
}

fn sgn3(v: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(sgn(v.x), sgn(v.y), sgn(v.z));
}

fn normalize_or(v: vec3<f32>, fb: vec3<f32>) -> vec3<f32> {
    let l2 = dot(v, v);
    if (l2 > 0.0) {
        let n = v * inverseSqrt(l2);
        if (all(n == n)) { return n; }
    }
    return fb;
}

fn campo_no(c: Col, i: vec3<i32>) -> f32 {
    return campos[c.hf_off + u32(i.x) + c.hf_nx * (u32(i.y) + c.ny * u32(i.z))];
}

// campo de distância no espaço do corpo (campo.rs::CampoDistancia::distancia); `b`: origem e célula
fn campo_sdf(c: Col, p: vec3<f32>) -> vec4<f32> {
    let cel = c.b.w;
    let ultimo = vec3<i32>(i32(c.hf_nx), i32(c.ny), i32(c.hf_nz));
    let q = clamp(p, c.b.xyz, c.b.xyz + vec3<f32>(ultimo - vec3<i32>(1)) * cel);
    let g = (q - c.b.xyz) / cel;
    let i = clamp(vec3<i32>(floor(g)), vec3<i32>(0), ultimo - vec3<i32>(2));
    let t = g - vec3<f32>(i);
    let a000 = campo_no(c, i);
    let a100 = campo_no(c, i + vec3<i32>(1, 0, 0));
    let a010 = campo_no(c, i + vec3<i32>(0, 1, 0));
    let a110 = campo_no(c, i + vec3<i32>(1, 1, 0));
    let a001 = campo_no(c, i + vec3<i32>(0, 0, 1));
    let a101 = campo_no(c, i + vec3<i32>(1, 0, 1));
    let a011 = campo_no(c, i + vec3<i32>(0, 1, 1));
    let a111 = campo_no(c, i + vec3<i32>(1, 1, 1));
    let v00 = a000 + (a100 - a000) * t.x;
    let v10 = a010 + (a110 - a010) * t.x;
    let v01 = a001 + (a101 - a001) * t.x;
    let v11 = a011 + (a111 - a011) * t.x;
    let v0 = v00 + (v10 - v00) * t.y;
    let v1 = v01 + (v11 - v01) * t.y;
    let d = v0 + (v1 - v0) * t.z;
    let g0 = (a100 - a000) + ((a110 - a010) - (a100 - a000)) * t.y;
    let g1 = (a101 - a001) + ((a111 - a011) - (a101 - a001)) * t.y;
    let gy = (v10 - v00) + ((v11 - v01) - (v10 - v00)) * t.z;
    let n = normalize_or(vec3<f32>(g0 + (g1 - g0) * t.z, gy, v1 - v0), vec3<f32>(0.0, 1.0, 0.0));
    let fora = p - q;
    let f2 = dot(fora, fora);
    if (f2 <= 0.0) { return vec4<f32>(d, n); }
    let v = max(d, 0.0);
    return vec4<f32>(sqrt(f2 + v * v), normalize_or(fora + n * v, n));
}

// devolve (distância, normal)
fn collider_sdf(c: Col, p: vec3<f32>) -> vec4<f32> {
    if (c.kind == 0u) {
        let n = c.a.xyz;
        return vec4<f32>(dot(n, p) - c.b.x, n);
    }
    if (c.kind == 2u) {
        let d = p - c.a.xyz;
        let l = length(d);
        var n = vec3<f32>(0.0, 1.0, 0.0);
        if (l > 1e-9) { n = d / l; }
        return vec4<f32>(l - c.b.x, n);
    }
    if (c.kind == 3u) {
        let ab = c.b.xyz - c.a.xyz;
        let t = clamp(dot(p - c.a.xyz, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        let cp = c.a.xyz + ab * t;
        let d = p - cp;
        let l = length(d);
        var n = vec3<f32>(0.0, 1.0, 0.0);
        if (l > 1e-9) { n = d / l; }
        return vec4<f32>(l - c.q.x, n);
    }
    if (c.kind == 5u) {
        let inv = vec4<f32>(-c.q.xyz, c.q.w);
        let s = campo_sdf(c, quat_rotate(inv, p - c.a.xyz));
        return vec4<f32>(s.x, quat_rotate(c.q, s.yzw));
    }
    if (c.kind == 1u) {
        let inv = vec4<f32>(-c.q.xyz, c.q.w);
        let lp = quat_rotate(inv, p - c.a.xyz);
        let q = abs(lp) - c.b.xyz;
        let outside = max(q, vec3<f32>(0.0));
        let d = length(outside) + min(max(q.x, max(q.y, q.z)), 0.0);
        var ln: vec3<f32>;
        if (dot(outside, outside) > 0.0) {
            ln = normalize_or(outside * sgn3(lp), vec3<f32>(0.0, 1.0, 0.0));
        } else if (q.x > q.y && q.x > q.z) {
            ln = vec3<f32>(sgn(lp.x), 0.0, 0.0);
        } else if (q.y > q.z) {
            ln = vec3<f32>(0.0, sgn(lp.y), 0.0);
        } else {
            ln = vec3<f32>(0.0, 0.0, sgn(lp.z));
        }
        return vec4<f32>(d, quat_rotate(c.q, ln));
    }
    // heightfield (fora da grade não existe: Heightfield::covers)
    let m = 1e-3 * max(c.b.x, 1.0);
    let x1 = c.a.x + f32(max(c.hf_nx, 1u) - 1u) * c.b.x;
    let z1 = c.a.z + f32(max(c.hf_nz, 1u) - 1u) * c.b.x;
    let fora_z = c.hf_nz > 1u && (p.z < c.a.z - m || p.z > z1 + m);
    if (p.x < c.a.x - m || p.x > x1 + m || fora_z) {
        return vec4<f32>(1.0e30, 0.0, 1.0, 0.0);
    }
    let y = hf_height(c, p.x, p.z);
    // normal de contato: passo de 5% da célula (collider.rs::HF_CONTACT_STEP)
    let e = c.b.x * 0.05;
    let dx = hf_height(c, p.x + e, p.z) - hf_height(c, p.x - e, p.z);
    let dz = hf_height(c, p.x, p.z + e) - hf_height(c, p.x, p.z - e);
    let n = normalize_or(vec3<f32>(-dx, 2.0 * e, -dz), vec3<f32>(0.0, 1.0, 0.0));
    return vec4<f32>((p.y - y) * n.y, n);
}

// Atrito de um par: a média; com um líquido no par, o menor dos dois (ver `pair_friction`).
fn pair_friction(mu_a: f32, mu_b: f32, liquid: bool) -> f32 {
    if (liquid) { return min(mu_a, mu_b); }
    return 0.5 * (mu_a + mu_b);
}

// distância e normal de contato de um ponto que foi de `a` a `b` (collider.rs::contato)
fn collider_contact(c: Col, a: vec3<f32>, b: vec3<f32>) -> vec4<f32> {
    let fim = collider_sdf(c, b);
    if (c.kind == 0u || c.kind == 4u) { return fim; }
    let caminho = b - a;
    let l = length(caminho);
    let d0 = collider_sdf(c, a).x;
    if (d0 <= 0.0 || d0 >= l || l <= 1e-9) { return fim; }
    let dir = caminho / l;
    let perto = 1e-3 * l;
    // a interpolação da grade pode crescer um pouco mais que a distância andada
    let seguro = select(1.0, CAMPO_PASSO, c.kind == 5u);
    var t = d0 * seguro;
    for (var k = 0u; k < CCD_ITERS; k = k + 1u) {
        let q = a + dir * t;
        let s = collider_sdf(c, q);
        if (s.x <= perto) {
            if (dot(dir, s.yzw) < 0.0) {
                return vec4<f32>(s.x + dot(b - q, s.yzw), s.yzw);
            }
            return fim;
        }
        t = t + s.x * seguro;
        if (t >= l) { break; }
    }
    return fim;
}

fn giro(w: vec3<f32>, t: f32) -> vec4<f32> {
    let v = w * t;
    let l = length(v);
    if (l < 1e-12) { return vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    return quat_axis_angle(v / l, l);
}

// colisor móvel depois de `t` segundos de passo (collider.rs::ColisorMovel::em)
fn col_em(c0: Col, t: f32) -> Col {
    var c = c0;
    let d = c0.vel.xyz * t;
    if (c0.kind == 0u) {
        c.b.x = c0.b.x + dot(c0.a.xyz, d);
        return c;
    }
    if (c0.kind == 4u) {
        c.a = vec4<f32>(c0.a.xyz + d, 0.0);
        return c;
    }
    let q = giro(c0.ang.xyz, t);
    let o = c0.centro.xyz;
    c.a = vec4<f32>(o + d + quat_rotate(q, c0.a.xyz - o), 0.0);
    if (c0.kind == 3u) {
        c.b = vec4<f32>(o + d + quat_rotate(q, c0.b.xyz - o), 0.0);
    }
    if (c0.kind == 1u || c0.kind == 5u) { c.q = quat_mul(q, c0.q); }
    return c;
}

fn col_velocidade(c: Col, p: vec3<f32>, t: f32) -> vec3<f32> {
    return c.vel.xyz + cross(c.ang.xyz, p - (c.centro.xyz + c.vel.xyz * t));
}

fn col_longe(c: Col, a: vec3<f32>, b: vec3<f32>, r: f32) -> bool {
    let lo = min(a, b) - vec3<f32>(r);
    let hi = max(a, b) + vec3<f32>(r);
    return any(lo > c.hi.xyz) || hi.x < c.lo.x || hi.z < c.lo.z || (hi.y < c.lo.y && c.kind != 4u);
}

// atrito estático que sobrou na última chamada de `resolver`, m, na direção da normal
var<private> sobra_atrito: vec3<f32>;

// tira `x` de um colisor, com atrito (solver/contact.rs::resolver)
fn resolver(c: Col, x0: vec3<f32>, prevp: vec3<f32>, r: f32, mu_k: f32, sai: f32, posta: bool) -> vec3<f32> {
    sobra_atrito = vec3<f32>(0.0);
    let s = collider_contact(c, prevp, x0);
    if (s.x >= r) { return x0; }
    let n = s.yzw;
    var pen = r - s.x;
    var aperta = pen;
    if (sai < 1.0 || posta) {
        let havia = clamp(r - collider_sdf(c, prevp).x, 0.0, pen);
        pen = pen - havia * (1.0 - min(sai, 1.0));
        aperta = select(pen, aperta - havia, posta);
    }
    var x = x0 + n * pen;
    let mu_s = mu_k * STATIC_FRICTION_FACTOR;
    let dx = x - prevp;
    let dt = dx - n * dot(dx, n);
    let tl = length(dt);
    if (tl > 1e-12) {
        if (tl < mu_s * aperta) {
            x = x - dt;
        } else {
            x = x - dt * min(mu_k * aperta / tl, 1.0);
        }
    }
    if (!posta) { sobra_atrito = n * max(mu_s * aperta - tl, 0.0); }
    return x;
}

// quanto tirar da velocidade de um corpo que saiu de sobreposições a `saiu` m/s (solver/contact.rs::devolver)
fn devolver(v: vec3<f32>, antes: vec3<f32>, saiu: vec3<f32>, do_outro: f32) -> vec3<f32> {
    let s = length(saiu);
    if (s < 1e-9) { return vec3<f32>(0.0); }
    let n = saiu / s;
    return n * clamp(dot(v, n) - max(max(dot(antes, n), do_outro), 0.0), 0.0, s);
}

fn add_damage(i: u32, amount: f32) {
    if (!is_fixed(i)) {
        pd[i].damage = min(pd[i].damage + amount, 1.0);
    }
}

// raio da lista de vizinhos de um par (solver/mod.rs::neighbor_cutoff)
fn neighbor_cutoff(ri: f32, rj: f32, ki: u32, kj: u32) -> f32 {
    var reach = (ri + rj) * INTERACTION_FACTOR;
    if (((ki | kj) & K_LIQUID) != 0u) {
        reach = max(FLUID_KERNEL_FACTOR * 0.5 * (ri + rj), reach);
    }
    return reach + margem(ri, ki) + margem(rj, kj);
}

// quanto uma partícula pode andar antes de as listas serem refeitas (solver/mod.rs::margem)
fn margem(r: f32, k: u32) -> f32 {
    if ((k & K_NOSELF) != 0u) { return max(NEIGHBOR_MARGIN * r, BODY_MARGIN); }
    return NEIGHBOR_MARGIN * r;
}

// soma à posição só de partículas móveis (partículas fixas podem estar em várias restrições
// da mesma cor e nunca são escritas); o `w` guarda o atrito que sobrou (k_contact_apply)
fn add_pos(i: u32, d: vec3<f32>, w: f32) {
    if (w > 0.0) {
        pos[i] = vec4<f32>(pos[i].xyz + d, pos[i].w);
    }
}

// sólido preso a outras por restrições
fn ligada(j: u32) -> bool {
    return (pd[j].solta & 1u) == 0u && (kindb[j] & (K_LIQUID | K_GAS | K_GRANULAR)) == 0u;
}

// `i` é solta e pode andar, e `j` é um sólido preso a outras (SolverCache::solta_em_ligada)
fn solta_em_ligada(i: u32, j: u32) -> bool {
    return (pd[i].solta & 1u) != 0u && effective_w(pd[i].flags, pd[i].inv_mass) > 0.0 && ligada(j);
}
