//! Solver XPBD de referência na CPU.
//!
//! Ordem de um passo (docs/CONTRACTS.md §3), igual na GPU:
//!
//! 1. início do passo: alvos cinemáticos, explosões, escolha dos subpassos (CFL adaptativo);
//! 2. por subpasso: forças aerodinâmicas → predição (gravidade, empuxo de gás, vento, arrasto)
//!    → grade espacial (counting sort) → restrições por cor (distância, volume, ângulo, pino)
//!    → contatos (gather) e colisores → PBF dos líquidos (e colisores) → shape matching (+ fratura)
//!    → músculos por cor → velocidades (restituição, XSPH, limite);
//! 3. fim do passo: calor e umidade, alvos cinemáticos, acordar, fratura dos grupos, eventos,
//!    limites do mundo e compactação periódica.
//!
//! **Duas taxas de subpasso**: ilhas de restrições que pedem mais subpassos ([`Sim::definir_subpassos`])
//! e as partículas soltas em volta delas rodam em todo subpasso (`h`); o resto, a cada `taxa`
//! subpassos, com um passo `taxa` vezes maior. Nos subpassos parciais quem não participa é obstáculo
//! parado (o empurrão de lá só volta no próximo subpasso completo).
//!
//! Toda fase "por partícula" é um *gather*: cada partícula lê o estado anterior e acumula suas
//! correções em ordem fixa (vizinhos em ordem de grade), sem escrita concorrente; por isso as
//! fases rodam em paralelo com `rayon` sem mudar o resultado. Restrições usam Gauss-Seidel por
//! cores (coloração gulosa determinística): restrições da mesma cor não compartilham partículas.

pub(crate) mod coloring;
pub(crate) mod contact;
pub(crate) mod distance;
pub(crate) mod equipe;
pub(crate) mod events;
pub(crate) mod fluid;
pub(crate) mod flutuacao;
pub(crate) mod forces;
pub(crate) mod granular;
pub mod levels;
pub(crate) mod lote;
pub(crate) mod muscle;
pub mod params;
pub(crate) mod shape;
pub(crate) mod thermal;
pub(crate) mod view;
pub mod voo;

use crate::constraint::{Constraints, NONE_INDEX};
use crate::material::Phase;
use crate::particle::{BodyId, ParticleFlags, Particles};
use crate::sim::{Dim, Sim};
pub use coloring::{ColorBatch, STIFF_COMPLIANCE, Sobra, is_stiff};
use glam::Vec3;
use params::*;

/// Mínimo de itens por tarefa do rayon.
pub(crate) const PAR_MIN: usize = 512;

/// Itens a partir dos quais uma fase "pesada" (gather sobre vizinhos) roda em paralelo. Abrir uma
/// região paralela custa dezenas de microssegundos (acordar as threads), então fases pequenas
/// rodam em sequência — o resultado é idêntico nos dois caminhos.
pub(crate) const PAR_HEAVY: usize = 1000;

/// Itens a partir dos quais uma fase "leve" (laço simples por partícula) roda em paralelo.
pub(crate) const PAR_LIGHT: usize = 4000;

/// Bit de classe: líquido.
pub(crate) const K_LIQUID: u8 = 1;
/// Bit de classe: gás.
pub(crate) const K_GAS: u8 = 2;
/// Bit de classe: granular (sólido com `MaterialParams::granular`).
pub(crate) const K_GRANULAR: u8 = 4;
/// Bit de classe: está na grade (viva e colidível).
pub(crate) const K_GRID: u8 = 8;
/// Bit de classe: não colide com o mesmo corpo.
pub(crate) const K_NOSELF: u8 = 16;
/// Bit de classe: dormindo.
pub(crate) const K_SLEEP: u8 = 32;
/// Bit de classe: cinemática.
pub(crate) const K_KINEMATIC: u8 = 64;

/// Bit de classe: participa de todos os subpassos (ilha que pediu mais, ou o que está em volta dela).
pub(crate) const K_RAPIDA: u8 = 128;

/// Tipo de par: sem interação.
pub(crate) const PAIR_NONE: u8 = 0;
/// Tipo de par: contato com atrito (e coesão granular).
pub(crate) const PAIR_CONTACT: u8 = 1;
/// Tipo de par: repulsão suave gás-gás.
pub(crate) const PAIR_GAS: u8 = 2;

/// Classe de um par de partículas (mesma regra no WGSL).
#[inline]
pub(crate) fn pair_kind(ki: u8, kj: u8, bi: BodyId, bj: BodyId) -> u8 {
    if bi == bj && bi.is_some() && (ki | kj) & K_NOSELF != 0 {
        return PAIR_NONE;
    }
    let li = ki & K_LIQUID != 0;
    let lj = kj & K_LIQUID != 0;
    let gi = ki & K_GAS != 0;
    let gj = kj & K_GAS != 0;
    if li && lj {
        return PAIR_NONE;
    }
    if gi && gj {
        return PAIR_GAS;
    }
    if (gi && lj) || (li && gj) {
        return PAIR_NONE;
    }
    PAIR_CONTACT
}

/// Inverso de massa efetivo: 0 para mortas, fixas, cinemáticas e dormindo.
#[inline]
pub(crate) fn effective_inv_mass(flags: ParticleFlags, inv_mass: f32) -> f32 {
    const STATIC: u32 = ParticleFlags::DEAD.0
        | ParticleFlags::FIXED.0
        | ParticleFlags::KINEMATIC.0
        | ParticleFlags::SLEEPING.0;
    if flags.0 & STATIC != 0 { 0.0 } else { inv_mass }
}

/// Partícula fixa para a coloração: nunca é escrita pelas restrições (marcador `FIXED`, massa
/// infinita ou morta). Restrições não escrevem dano nem pedido de acordar nela.
#[inline]
pub(crate) fn is_fixed(flags: ParticleFlags, inv_mass: f32) -> bool {
    inv_mass <= 0.0 || flags.contains(ParticleFlags::FIXED) || flags.contains(ParticleFlags::DEAD)
}

/// Massa "térmica" de uma partícula: a massa real, ou densidade × volume se for fixa.
#[inline]
pub(crate) fn thermal_mass(inv_mass: f32, radius: f32, density: f32) -> f32 {
    if inv_mass > 0.0 {
        1.0 / inv_mass
    } else {
        (density * 4.0 / 3.0 * std::f32::consts::PI * radius * radius * radius).max(1e-6)
    }
}

/// Normal de desempate para partículas coincidentes (determinística pela ordem dos índices).
#[inline]
pub(crate) fn fallback_normal(i: usize, j: usize) -> Vec3 {
    if i < j { Vec3::Y } else { Vec3::NEG_Y }
}

/// Registro de impacto mais forte de uma partícula no passo.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ImpactRec {
    /// Impulso normal, N·s.
    pub impulse: f32,
    /// Material do outro lado (+1; 0 = nenhum).
    pub other: u32,
    /// Velocidade de aproximação de líquido (respingo), m/s.
    pub splash: f32,
    /// Material do líquido do respingo (+1; 0 = nenhum).
    pub splash_material: u32,
}

/// Estatísticas do último passo (alimentam [`crate::SimMetrics`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StepStats {
    /// Subpassos usados.
    pub substeps: u32,
    /// Contatos partícula-partícula no último subpasso.
    pub contacts: u32,
    /// Erro médio de densidade dos líquidos (compressão relativa média).
    pub density_error: f32,
    /// Densidade relativa máxima dos líquidos.
    pub density_max: f32,
    /// Cores da coloração das restrições.
    pub colors: u32,
    /// Restrições quebradas no passo.
    pub breaks: u32,
    /// Reconstruções da grade e das listas de vizinhos no passo.
    pub grid_builds: u32,
    /// Motor que rodou o passo.
    pub motor: crate::motor::Motor,
    /// Partículas cuja lista de vizinhos encheu.
    pub estouro_vizinhos: u32,
    /// Partículas com valores não finitos corrigidas.
    pub nan_corrigidos: u32,
    /// Subpassos das ilhas que pediram mais.
    pub subpassos_ilhas: u32,
    /// Colisores parados conferidos por laço, somados sobre as partículas (o custo deles por subpasso).
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub colisores_vistos: u32,
}

/// Cache do solver (não serializado): coloração, listas derivadas da topologia, buffers de
/// trabalho e estatísticas. Recalculado quando a topologia muda.
#[derive(Clone, Debug, Default)]
pub struct SolverCache {
    pub(crate) topo_key: u64,
    /// Chave só das partículas ligadas ([`chave_das_ligadas`]).
    topo_ligadas: u64,
    pub(crate) topo_valid: bool,
    pub(crate) colors: Vec<ColorBatch>,
    pub(crate) muscle_colors: Vec<Vec<u32>>,
    /// Grupo de shape matching de cada partícula (`u32::MAX` = nenhum).
    pub(crate) group_of: Vec<u32>,
    /// Ligações estruturais internas de grupos fraturáveis: (restrição, grupo).
    pub(crate) fracture_bonds: Vec<(u32, u32)>,
    /// Faces aerodinâmicas por partícula (CSR).
    pub(crate) aero_offsets: Vec<u32>,
    pub(crate) aero_list: Vec<u32>,
    // --- dados por passo ---
    pub(crate) w: Vec<f32>,
    pub(crate) kind: Vec<u8>,
    pub(crate) fluid: fluid::FluidNorm,
    pub(crate) has_liquid: bool,
    /// Comportamento de cada partícula no passo (curva de reologia do material na umidade dela).
    pub(crate) rheo: Vec<crate::material::RheologyPoint>,
    // --- buffers de trabalho ---
    pub(crate) delta: Vec<Vec3>,
    pub(crate) goal: Vec<Vec3>,
    /// Atrito estático que sobrou a cada partícula apoiada em colisor parado, m, na direção da normal.
    pub(crate) firme: Vec<Vec3>,
    pub(crate) aero_force: Vec<Vec3>,
    pub(crate) face_force: Vec<Vec3>,
    pub(crate) pbf_lambda: Vec<f32>,
    pub(crate) density: Vec<f32>,
    pub(crate) lambda_dist: Vec<f32>,
    pub(crate) lambda_vol: Vec<f32>,
    pub(crate) lambda_angle: Vec<f32>,
    pub(crate) lambda_pin: Vec<f32>,
    pub(crate) lambda_muscle: Vec<f32>,
    pub(crate) wake: Vec<bool>,
    /// Sobras da coloração no mundo todo: rígidas, moles e músculos.
    pub(crate) sobras: [Sobra; 3],
    /// Correções da sobra em resolução: das duas pontas e o dano, por restrição.
    pub(crate) sobra_out: Vec<distance::SaidaSobra>,
    /// Restrições por ilhas independentes.
    pub(crate) lotes: Vec<Lote>,
    /// Partículas de ilhas de restrições (as demais são soltas) e se a ilha pediu mais subpassos.
    pub(crate) presa: Vec<u8>,
    /// Montadas dentro de uma vizinha do mesmo grupo rígido ([`Topology::encavalada`]).
    pub(crate) encavalada: Vec<bool>,
    /// Ilha de cada partícula pelas ligações inteiras (a menor partícula móvel dela; a solta é a própria), e a
    /// topologia e as quebras de que ela saiu.
    pub(crate) ilha_de: Vec<u32>,
    pub(crate) ilha_chave: Option<(u64, u64)>,
    /// Inverso de massa do passo sem a máscara dos subpassos parciais.
    pub(crate) w_cheio: Vec<f32>,
    /// A máscara em vigor em `w` e `info` é a de um subpasso parcial.
    pub(crate) mascara: bool,
    /// Colisores (parados e móveis) no subpasso atual: para as partículas lentas e as rápidas.
    pub(crate) cols: [Vec<contact::ColPasso>; 2],
    /// Impulsos dos colisores móveis em ponto fixo (7 por colisor).
    pub(crate) acum: Vec<i64>,
    /// Lista de vizinhos cheia (havia mais do que cabe).
    pub(crate) cheia: Vec<u8>,
    /// Listas inteiras de quem tem mais vizinhas do que cabe na base (`cheia`): início e quantidade em
    /// `ext`, por partícula (vazio se nenhuma encheu).
    pub(crate) ext_faixa: Vec<(u32, u32)>,
    pub(crate) ext: Vec<u32>,
    /// Quantas da lista são pares de contato (vêm primeiro; o resto é líquido com líquido).
    pub(crate) nbr_contato: Vec<u32>,
    /// Do que as listas dependem além das posições: classe, raio, corpo e o que mais as invalida.
    pub(crate) listas_de: Vec<(u8, u32, u32)>,
    pub(crate) listas_chave: Option<(Option<u64>, bool)>,
    /// Colisores parados perto de cada partícula.
    pub(crate) perto: contact::Perto,
    pub(crate) ids_nbr: Vec<u32>,
    /// Partículas que participam dos subpassos parciais.
    pub(crate) rapidas: Vec<u32>,
    /// Partículas que podem se mover no passo (acordadas e cinemáticas), se são menos da metade: os laços dos
    /// subpassos só passam por elas.
    pub(crate) acordadas: Option<Vec<u32>>,
    /// Grade das partículas paradas (fixas e dormindo), refeita só quando elas mudam.
    pub(crate) egrid: levels::LevelGrid,
    pub(crate) egrid_chave: Option<u64>,
    pub(crate) impact: Vec<ImpactRec>,
    pub(crate) new_breaks: Vec<u32>,
    pub(crate) stats: StepStats,
    /// Listas de vizinhos (`MAX_NEIGHBORS` por partícula) e contagens.
    pub(crate) nbr: Vec<u32>,
    pub(crate) nbr_count: Vec<u32>,
    /// Níveis por raio do passo e a grade em níveis das listas de vizinhos.
    pub(crate) levels: levels::Levels,
    pub(crate) lgrid: levels::LevelGrid,
    /// Posições na última construção da grade (para decidir quando refazer).
    pub(crate) build_pos: Vec<Vec3>,
    /// Dados de partícula do passo para os gathers.
    pub(crate) info: Vec<PInfo>,
    /// Saídas da fase de velocidades (buffer reaproveitado).
    pub(crate) vel_out: Vec<contact::VelOut>,
    /// Trocas de calor e umidade do passo (buffer reaproveitado).
    pub(crate) therm_out: Vec<(f32, f32)>,
    /// Referenciais dos grupos de shape matching (subpasso atual).
    pub(crate) frames: Vec<shape::Frame>,
    /// Grupos que não dormem neste passo, em ordem, e se são de ilha rápida.
    pub(crate) grupos: Vec<(u32, bool)>,
    /// Ligações de fratura por grupo (CSR sobre `group_bonds`).
    pub(crate) group_bond_off: Vec<u32>,
    pub(crate) group_bonds: Vec<u32>,
    /// Quebras por impacto na última passada de shape matching.
    pub(crate) bond_out: Vec<u8>,
    /// Resultado (quebrou) de cada restrição de distância na última passada colorida.
    pub(crate) dist_out: Vec<u8>,
    /// Contatos ativos por partícula na última passada de contatos (escala de Jacobi).
    pub(crate) ccount: Vec<u32>,
    /// Colisores vistos no último passo e quantas vezes mudaram (envio para a GPU).
    pub(crate) colisores_vistos: Option<Vec<crate::collider::StaticCollider>>,
    pub(crate) revisao_colisores: u64,
    /// Posições locais do passo atual e os colisores delas.
    pub(crate) salas: crate::salas::Salas,
    pub(crate) salas_guardadas: crate::salas::Guardados,
    /// Grade das ilhas do sono.
    pub(crate) grade_sono: levels::LevelGrid,
    /// Volume dos campos de distância por direção (empuxo).
    pub(crate) boias: flutuacao::Boias,
    /// Solver da GPU deste mundo.
    #[cfg(feature = "gpu")]
    pub(crate) gpu: crate::gpu::Vaga,
    /// Partículas com valores não finitos corrigidas no começo do passo.
    pub(crate) nan: u32,
    /// Subpassos pedidos pelas partículas rápidas do passo (0 = não há).
    pub(crate) pedido: u32,
}

impl SolverCache {
    /// `i` é solta e pode andar, e `j` é um sólido preso a outras por restrições.
    #[inline]
    pub(crate) fn solta_em_ligada(&self, i: usize, j: usize) -> bool {
        self.presa[i] == 0
            && self.w_cheio[i] > 0.0
            && self.presa[j] != 0
            && self.kind[j] & (K_LIQUID | K_GAS | K_GRANULAR) == 0
    }

    /// Força a recoloração e a reconstrução das listas derivadas no próximo passo.
    pub fn invalidate(&mut self) {
        self.topo_valid = false;
    }

    /// Estatísticas do último passo.
    pub fn stats(&self) -> StepStats {
        self.stats
    }

    /// Lotes de cores das restrições (distância, volume, ângulo, pino).
    pub fn color_batches(&self) -> &[ColorBatch] {
        &self.colors
    }

    /// Restrições além do teto de cores: distâncias rígidas, distâncias moles e músculos.
    pub fn sobras(&self) -> &[Sobra; 3] {
        &self.sobras
    }

    /// Cores dos músculos (índices por cor).
    pub fn muscle_colors(&self) -> &[Vec<u32>] {
        &self.muscle_colors
    }
}

/// Chave de topologia: muda quando qualquer restrição muda de partículas, de papel ou de rigidez,
/// quando muda quem é fixo e quando mudam os subpassos pedidos.
pub(crate) fn topology_key(
    p: &Particles,
    c: &Constraints,
    sub: &std::collections::BTreeMap<BodyId, u32>,
) -> u64 {
    let mut h = crate::hash::HashRapido::default();
    h.u64(p.len() as u64);
    h.u64(chave_das_restricoes(c));
    // partículas fixas não geram conflito na coloração: mudar quem é fixo muda a topologia
    for (f, w) in p.flags.chunks(64).zip(p.inv_mass.chunks(64)) {
        let mut word = 0u64;
        for (k, (f, w)) in f.iter().zip(w).enumerate() {
            word |= (is_fixed(*f, *w) as u64) << k;
        }
        h.u64(word);
    }
    if !sub.is_empty() {
        for b in sub.keys() {
            h.u64(b.0 as u64);
        }
        for q in p.body.chunks(2) {
            h.par(q[0].0, q.get(1).map_or(0, |b| b.0));
        }
    }
    h.finish()
}

/// A parte de [`topology_key`] que só depende das restrições.
fn chave_das_restricoes(c: &Constraints) -> u64 {
    let mut h = crate::hash::HashRapido::default();
    h.u64(c.distance.len() as u64);
    for d in &c.distance {
        h.par(d.a, d.b);
        h.u64((d.kind.code() | (is_stiff(d.compliance) as u32) << 8) as u64);
    }
    h.u64(c.volume.len() as u64);
    for v in &c.volume {
        h.par(v.p[0], v.p[1]);
        h.par(v.p[2], v.p[3]);
        h.u64(is_stiff(v.compliance) as u64);
    }
    h.u64(c.angle.len() as u64);
    for a in &c.angle {
        h.par(a.a, a.b);
        h.par(a.c, is_stiff(a.compliance) as u32);
    }
    h.u64(c.pins.len() as u64);
    for pin in &c.pins {
        h.par(pin.particle, is_stiff(pin.compliance) as u32);
    }
    h.u64(c.muscle.len() as u64);
    for m in &c.muscle {
        h.par(m.a, m.b);
    }
    h.u64(c.shape.len() as u64);
    for g in &c.shape {
        h.par(
            g.particles.len() as u32,
            g.allow_fracture as u32 | (coloring::grupo_rigido(g.stiffness) as u32) << 1,
        );
        for q in g.particles.chunks(2) {
            h.par(q[0], q.get(1).copied().unwrap_or(NONE_INDEX));
        }
    }
    h.u64(c.aero.len() as u64);
    for f in &c.aero {
        h.par(f.p[0], f.p[1]);
        h.u64(f.p[2] as u64);
    }
    h.finish()
}

/// Como [`topology_key`], só com quem tem alguma restrição, que marca em `ligada`: quem é solto não muda cor nem
/// lote. `None` = alguma restrição aponta para fora da lista de partículas.
fn chave_das_ligadas(
    p: &Particles,
    c: &Constraints,
    sub: &std::collections::BTreeMap<BodyId, u32>,
    ligada: &mut Vec<bool>,
) -> Option<u64> {
    ligada.clear();
    ligada.resize(p.len(), false);
    let mut fora = false;
    let mut ver = |ids: &[u32]| {
        for &i in ids {
            match ligada.get_mut(i as usize) {
                Some(l) => *l = true,
                None => fora |= i != NONE_INDEX,
            }
        }
    };
    c.distance.iter().for_each(|d| ver(&[d.a, d.b]));
    c.volume.iter().for_each(|v| ver(&v.p));
    c.angle.iter().for_each(|a| ver(&[a.a, a.b, a.c]));
    c.pins.iter().for_each(|q| ver(&[q.particle]));
    c.muscle.iter().for_each(|m| ver(&[m.a, m.b]));
    c.shape.iter().for_each(|g| ver(&g.particles));
    c.aero.iter().for_each(|f| ver(&f.p));
    if fora {
        return None;
    }
    let mut h = crate::hash::HashRapido::default();
    for (i, _) in ligada.iter().enumerate().filter(|(_, l)| **l) {
        let corpo = if sub.is_empty() { 0 } else { p.body[i].0 };
        h.par(i as u32, corpo);
        h.u64(is_fixed(p.flags[i], p.inv_mass[i]) as u64);
    }
    sub.keys().for_each(|b| h.u64(b.0 as u64));
    h.u64(chave_das_restricoes(c));
    Some(h.finish())
}

/// Restrições de um conjunto de ilhas independentes das outras (nenhuma partícula não fixa em
/// comum): os lotes rodam em paralelo, cada um percorrendo as próprias cores em ordem, com o mesmo
/// resultado da resolução sequencial.
#[derive(Clone, Debug, Default)]
pub(crate) struct Lote {
    /// Alguma ilha do lote roda em todos os subpassos (recalculado a cada passo).
    pub rapida: bool,
    /// E outra, só nos completos.
    pub mista: bool,
    /// Tudo no lote dorme (recalculado a cada passo).
    pub dorme: bool,
    /// Cores (distância, volume, ângulo, pino).
    pub cores: Vec<ColorBatch>,
    /// Cores dos músculos.
    pub musculos: Vec<Vec<u32>>,
    /// Distâncias além do teto de cores: rígidas (antes das cores rígidas) e moles (antes das moles).
    pub sobras: [Sobra; 2],
    /// Músculos além do teto (antes das cores deles).
    pub sobra_musculos: Sobra,
    /// Restrições no lote.
    pub total: usize,
}

impl Lote {
    /// Se há no lote partícula acordada em ilha rápida, e se há também em ilha lenta.
    fn taxas(&self, c: &Constraints, kind: &[u8], acordada: &impl Fn(u32) -> bool) -> (bool, bool) {
        let mut ha = [false; 2];
        let mut ver = |ids: &[u32]| {
            for &i in ids.iter().filter(|&&i| acordada(i)) {
                ha[(kind[i as usize] & K_RAPIDA != 0) as usize] = true;
            }
            ha == [true; 2]
        };
        let dist = |k: u32| [c.distance[k as usize].a, c.distance[k as usize].b];
        let mus = |k: u32| [c.muscle[k as usize].a, c.muscle[k as usize].b];
        let _ = self.cores.iter().any(|b| {
            b.distance.iter().any(|&k| ver(&dist(k)))
                || b.volume.iter().any(|&k| ver(&c.volume[k as usize].p))
                || b.angle.iter().any(|&k| {
                    let a = &c.angle[k as usize];
                    ver(&[a.a, a.b, a.c])
                })
                || (b.pin.iter()).any(|&k| ver(&[c.pins[k as usize].particle]))
        }) || (self.sobras.iter().flat_map(|s| &s.itens)).any(|&k| ver(&dist(k)))
            || (self.musculos.iter().flatten())
                .chain(&self.sobra_musculos.itens)
                .any(|&k| ver(&mus(k)));
        (ha[1], ha == [true; 2])
    }
}

/// Restrições mínimas de um lote (ilhas pequenas são juntadas).
const LOTE_MIN: usize = 256;

/// Separa as cores em lotes de ilhas independentes. Devolve os lotes e, por partícula, 0 (solta),
/// 1 (presa a uma ilha) ou 2 (ilha que pediu mais subpassos).
fn separar_lotes(
    p: &Particles,
    c: &Constraints,
    fixed: &[bool],
    sub: &std::collections::BTreeMap<BodyId, u32>,
    cor: &coloring::Coloracao,
    muscles: &[Vec<u32>],
    sobra_mus: &[u32],
) -> (Vec<Lote>, Vec<u8>) {
    let n = p.len();
    let colors = &cor.cores;
    let mut pai: Vec<u32> = (0..n as u32).collect();
    let mut presa = vec![0u8; n];
    let movel = |k: u32| (k as usize) < n && !fixed[k as usize];
    let mut ligar = |ids: &[u32]| {
        let mut a = None;
        for &k in ids.iter().filter(|&&k| movel(k)) {
            presa[k as usize] = 1;
            match a {
                None => a = Some(k),
                Some(a) => crate::sono::unir(&mut pai, a, k),
            }
        }
    };
    for d in &c.distance {
        ligar(&[d.a, d.b]);
    }
    for v in &c.volume {
        ligar(&v.p);
    }
    for a in &c.angle {
        ligar(&[a.a, a.b, a.c]);
    }
    for q in &c.pins {
        ligar(&[q.particle]);
    }
    for m in &c.muscle {
        ligar(&[m.a, m.b]);
    }
    for g in &c.shape {
        ligar(&g.particles);
    }
    for f in &c.aero {
        ligar(&f.p);
    }
    let raizes: Vec<u32> = (0..n as u32)
        .map(|i| crate::sono::raiz(&mut pai, i))
        .collect();
    let mut rapida = vec![false; n];
    if !sub.is_empty() {
        for i in 0..n {
            if !fixed[i] && sub.contains_key(&p.body[i]) {
                rapida[raizes[i] as usize] = true;
            }
        }
        for i in 0..n {
            if !fixed[i] && rapida[raizes[i] as usize] {
                presa[i] = 2;
            }
        }
    }
    // restrições por ilha (`u32::MAX`: só partículas fixas)
    let dona = |ids: &[u32]| -> u32 {
        ids.iter()
            .find(|&&k| movel(k))
            .map_or(u32::MAX, |&k| raizes[k as usize])
    };
    let mut quantas = std::collections::BTreeMap::<u32, usize>::new();
    let d_dona = |k: u32| dona(&[c.distance[k as usize].a, c.distance[k as usize].b]);
    let v_dona = |k: u32| dona(&c.volume[k as usize].p);
    let a_dona = |k: u32| {
        let a = &c.angle[k as usize];
        dona(&[a.a, a.b, a.c])
    };
    let p_dona = |k: u32| dona(&[c.pins[k as usize].particle]);
    let m_dona = |k: u32| dona(&[c.muscle[k as usize].a, c.muscle[k as usize].b]);
    for b in colors {
        for r in b
            .distance
            .iter()
            .map(|&k| d_dona(k))
            .chain(b.volume.iter().map(|&k| v_dona(k)))
            .chain(b.angle.iter().map(|&k| a_dona(k)))
            .chain(b.pin.iter().map(|&k| p_dona(k)))
        {
            *quantas.entry(r).or_default() += 1;
        }
    }
    for &k in cor.sobras.iter().flatten() {
        *quantas.entry(d_dona(k)).or_default() += 1;
    }
    for &k in muscles.iter().flatten().chain(sobra_mus) {
        *quantas.entry(m_dona(k)).or_default() += 1;
    }
    let mut lotes: Vec<Lote> = Vec::new();
    let mut aberto = [None::<usize>; 2];
    let mut lote_de = std::collections::BTreeMap::<u32, usize>::new();
    for (&r, &q) in &quantas {
        let rap = r != u32::MAX && rapida[r as usize];
        let l = match aberto[rap as usize] {
            Some(l) if lotes[l].total < LOTE_MIN => l,
            _ => {
                lotes.push(Lote {
                    rapida: rap,
                    ..Default::default()
                });
                aberto[rap as usize] = Some(lotes.len() - 1);
                lotes.len() - 1
            }
        };
        lotes[l].total += q;
        lote_de.insert(r, l);
    }
    for b in colors {
        let ini: Vec<usize> = lotes.iter().map(|l| l.cores.len()).collect();
        // abre a cor no lote só se ele tiver alguma restrição dela
        let cor = |lotes: &mut Vec<Lote>, l: usize| -> usize {
            if lotes[l].cores.len() == ini[l] {
                lotes[l].cores.push(ColorBatch::default());
            }
            ini[l]
        };
        for (q, &k) in b.distance.iter().enumerate() {
            let l = lote_de[&d_dona(k)];
            let x = cor(&mut lotes, l);
            lotes[l].cores[x].distance.push(k);
            lotes[l].cores[x].stiff[0] += ((q as u32) < b.stiff[0]) as u32;
            lotes[l].cores[x].nucleo += ((q as u32) < b.nucleo) as u32;
        }
        for (q, &k) in b.volume.iter().enumerate() {
            let l = lote_de[&v_dona(k)];
            let x = cor(&mut lotes, l);
            lotes[l].cores[x].volume.push(k);
            lotes[l].cores[x].stiff[1] += ((q as u32) < b.stiff[1]) as u32;
        }
        for (q, &k) in b.angle.iter().enumerate() {
            let l = lote_de[&a_dona(k)];
            let x = cor(&mut lotes, l);
            lotes[l].cores[x].angle.push(k);
            lotes[l].cores[x].stiff[2] += ((q as u32) < b.stiff[2]) as u32;
        }
        for (q, &k) in b.pin.iter().enumerate() {
            let l = lote_de[&p_dona(k)];
            let x = cor(&mut lotes, l);
            lotes[l].cores[x].pin.push(k);
            lotes[l].cores[x].stiff[3] += ((q as u32) < b.stiff[3]) as u32;
        }
    }
    for cor in muscles {
        let ini: Vec<usize> = lotes.iter().map(|l| l.musculos.len()).collect();
        for &k in cor {
            let l = lote_de[&m_dona(k)];
            if lotes[l].musculos.len() == ini[l] {
                lotes[l].musculos.push(Vec::new());
            }
            lotes[l].musculos[ini[l]].push(k);
        }
    }
    // sobras de cada lote
    let repartir = |itens: &[u32], dono: &dyn Fn(u32) -> u32| -> Vec<Vec<u32>> {
        let mut v = vec![Vec::new(); lote_de.values().max().map_or(0, |m| m + 1)];
        for &k in itens {
            v[lote_de[&dono(k)]].push(k);
        }
        v
    };
    let dist = |k: u32| [c.distance[k as usize].a, c.distance[k as usize].b];
    for q in 0..2 {
        for (l, itens) in lotes.iter_mut().zip(repartir(&cor.sobras[q], &d_dona)) {
            l.sobras[q] = Sobra::nova(itens, fixed, dist);
            l.sobras[q].reforco = cor.so_reforco(&l.sobras[q].itens);
        }
    }
    for (l, itens) in lotes.iter_mut().zip(repartir(sobra_mus, &m_dona)) {
        l.sobra_musculos = Sobra::nova(itens, fixed, |k| {
            [c.muscle[k as usize].a, c.muscle[k as usize].b]
        });
    }
    (lotes, presa)
}

/// Dados derivados da topologia (coloração, grupos, ligações de fratura, faces por partícula).
/// Calculados na CPU e usados igualmente pelo solver de referência e pelo porte GPU.
#[derive(Clone, Debug, Default)]
pub(crate) struct Topology {
    pub colors: Vec<ColorBatch>,
    pub muscle_colors: Vec<Vec<u32>>,
    pub group_of: Vec<u32>,
    pub fracture_bonds: Vec<(u32, u32)>,
    pub aero_offsets: Vec<u32>,
    pub aero_list: Vec<u32>,
    pub group_bond_off: Vec<u32>,
    pub group_bonds: Vec<u32>,
    pub lotes: Vec<Lote>,
    pub presa: Vec<u8>,
    /// Partículas que um grupo fraturável tem ligadas a menos que a soma dos raios menos [`PECA_DENTRO`]: a escala
    /// achatou a construção, e umas nasceram dentro das outras.
    pub encavalada: Vec<bool>,
    /// Sobras do mundo todo (a GPU resolve cada uma num despacho): rígidas, moles e músculos.
    pub sobras: [Sobra; 3],
}

/// Calcula a topologia derivada das restrições atuais.
pub(crate) fn compute_topology(
    p: &Particles,
    c: &Constraints,
    sub: &std::collections::BTreeMap<BodyId, u32>,
) -> Topology {
    let n = p.len();
    let fixed: Vec<bool> = (0..n)
        .map(|i| is_fixed(p.flags[i], p.inv_mass[i]))
        .collect();
    let cor = coloring::color_constraints(c, n, &fixed);
    let (muscle_colors, sobra_mus) = coloring::color_muscles(c, n, &fixed);
    let mut t = Topology::default();
    (t.lotes, t.presa) = separar_lotes(p, c, &fixed, sub, &cor, &muscle_colors, &sobra_mus);
    let dist = |k: u32| [c.distance[k as usize].a, c.distance[k as usize].b];
    let [rigidas, moles] = [0, 1].map(|q| {
        let mut s = Sobra::nova(cor.sobras[q].clone(), &fixed, dist);
        s.reforco = cor.so_reforco(&s.itens);
        s
    });
    let mus = Sobra::nova(sobra_mus, &fixed, |k| {
        [c.muscle[k as usize].a, c.muscle[k as usize].b]
    });
    t.sobras = [rigidas, moles, mus];
    t.colors = cor.cores;
    t.muscle_colors = muscle_colors;
    // grupo de cada partícula (uma partícula pertence a no máximo um grupo; o último vence)
    t.group_of.resize(n, u32::MAX);
    for (g, grp) in c.shape.iter().enumerate() {
        for &k in &grp.particles {
            if (k as usize) < n {
                t.group_of[k as usize] = g as u32;
            }
        }
    }
    // ligações internas dos grupos fraturáveis
    t.encavalada.resize(n, false);
    for (k, d) in c.distance.iter().enumerate() {
        if !d.kind.joins_fracture_groups() {
            continue;
        }
        let (a, b) = (d.a as usize, d.b as usize);
        if a >= n || b >= n {
            continue;
        }
        let ga = t.group_of[a];
        if ga != u32::MAX && ga == t.group_of[b] && c.shape[ga as usize].allow_fracture {
            t.fracture_bonds.push((k as u32, ga));
            let (ra, rb) = (p.radius[a], p.radius[b]);
            if d.rest < ra + rb - PECA_DENTRO * ra.min(rb) {
                (t.encavalada[a], t.encavalada[b]) = (true, true);
            }
        }
    }
    // ligações de fratura por grupo (CSR, índices crescentes)
    t.group_bond_off.resize(c.shape.len() + 1, 0);
    for &(_, g) in &t.fracture_bonds {
        t.group_bond_off[g as usize + 1] += 1;
    }
    for g in 1..t.group_bond_off.len() {
        t.group_bond_off[g] += t.group_bond_off[g - 1];
    }
    t.group_bonds.resize(t.fracture_bonds.len(), 0);
    let mut gcur = t.group_bond_off[..c.shape.len()].to_vec();
    for &(k, g) in &t.fracture_bonds {
        t.group_bonds[gcur[g as usize] as usize] = k;
        gcur[g as usize] += 1;
    }
    // faces aerodinâmicas por partícula (CSR, faces em ordem crescente)
    t.aero_offsets.resize(n + 1, 0);
    for f in &c.aero {
        for &k in &f.p {
            if (k as usize) < n {
                t.aero_offsets[k as usize + 1] += 1;
            }
        }
    }
    for k in 1..=n {
        t.aero_offsets[k] += t.aero_offsets[k - 1];
    }
    t.aero_list.resize(t.aero_offsets[n] as usize, 0);
    let mut cursor = t.aero_offsets[..n].to_vec();
    for (fi, f) in c.aero.iter().enumerate() {
        for &k in &f.p {
            if (k as usize) < n {
                t.aero_list[cursor[k as usize] as usize] = fi as u32;
                cursor[k as usize] += 1;
            }
        }
    }
    t
}

/// Recalcula coloração e listas derivadas se a topologia mudou.
pub(crate) fn ensure_topology(sim: &mut Sim) {
    let key = topology_key(&sim.particles, &sim.constraints, &sim.subpassos);
    let n = sim.particles.len();
    let cache = &mut sim.cache;
    if cache.topo_valid && cache.topo_key == key && cache.group_of.len() == n {
        return;
    }
    // só nasceu ou sumiu quem não tem ligação (chuva, terra): cores e lotes são os mesmos
    let mut ligada = Vec::new();
    let ligadas = chave_das_ligadas(
        &sim.particles,
        &sim.constraints,
        &sim.subpassos,
        &mut ligada,
    );
    if cache.topo_valid && ligadas.is_some_and(|k| k == cache.topo_ligadas) {
        cache.group_of.resize(n, u32::MAX);
        cache.presa.resize(n, 0);
        cache.encavalada.resize(n, false);
        let faces = cache.aero_offsets.last().copied().unwrap_or(0);
        cache.aero_offsets.resize(n + 1, faces);
        let p = &sim.particles;
        for i in (0..n).filter(|&i| !ligada[i]) {
            let pede = !sim.subpassos.is_empty()
                && !is_fixed(p.flags[i], p.inv_mass[i])
                && sim.subpassos.contains_key(&p.body[i]);
            cache.presa[i] = 2 * u8::from(pede);
            cache.encavalada[i] = false;
        }
        cache.topo_key = key;
        return;
    }
    cache.topo_ligadas = ligadas.unwrap_or(0);
    let t = compute_topology(&sim.particles, &sim.constraints, &sim.subpassos);
    cache.colors = t.colors;
    cache.muscle_colors = t.muscle_colors;
    cache.group_of = t.group_of;
    cache.fracture_bonds = t.fracture_bonds;
    cache.aero_offsets = t.aero_offsets;
    cache.aero_list = t.aero_list;
    cache.group_bond_off = t.group_bond_off;
    cache.group_bonds = t.group_bonds;
    cache.lotes = t.lotes;
    cache.presa = t.presa;
    cache.encavalada = t.encavalada;
    cache.sobras = t.sobras;
    // cada sobra conta como uma cor (uma passada)
    let passadas = cache.sobras[..2].iter().filter(|s| !s.is_empty()).count();
    cache.stats.colors = (cache.colors.len() + passadas) as u32;
    cache.topo_key = key;
    cache.topo_valid = true;
}

/// Classe (bits `K_*`) de uma partícula. `fluid`: a reologia do material com a umidade da
/// partícula a faz escoar ([`crate::FLUIDITY_LIQUID`]): um granular assim (lama, lodo) entra no
/// PBF como líquido e continua granular (gruda nos grãos secos em volta).
#[inline]
pub(crate) fn particle_kind(flags: ParticleFlags, phase: Phase, granular: bool, fluid: bool) -> u8 {
    if flags.contains(ParticleFlags::DEAD) {
        return 0;
    }
    let mut k = 0u8;
    match phase {
        Phase::Liquid => k |= K_LIQUID,
        Phase::Gas => k |= K_GAS,
        Phase::Solid => {
            if granular {
                k |= K_GRANULAR;
                if fluid {
                    k |= K_LIQUID;
                }
            }
        }
    }
    if !flags.contains(ParticleFlags::NO_COLLIDE) {
        k |= K_GRID;
    }
    if flags.contains(ParticleFlags::NO_SELF_COLLIDE) {
        k |= K_NOSELF;
    }
    if flags.contains(ParticleFlags::SLEEPING) {
        k |= K_SLEEP;
    }
    if flags.contains(ParticleFlags::KINEMATIC) {
        k |= K_KINEMATIC;
    }
    k
}

/// Vizinhas de cada partícula. A ordem é sempre a mesma para o mesmo conjunto (contatos por índice, depois
/// líquidos por índice), então o resultado não depende de quando a lista foi feita.
#[derive(Clone, Copy)]
pub(crate) struct Listas<'a> {
    pub nbr: &'a [u32],
    pub count: &'a [u32],
    pub contato: &'a [u32],
    pub cheia: &'a [u8],
    pub ext_faixa: &'a [(u32, u32)],
    pub ext: &'a [u32],
}

impl<'a> Listas<'a> {
    /// Todas as vizinhas de `i`.
    #[inline]
    pub(crate) fn de(self, i: usize) -> &'a [u32] {
        if self.cheia[i] != 0 {
            let (a, n) = self.ext_faixa[i];
            &self.ext[a as usize..(a + n) as usize]
        } else {
            let s = i * MAX_NEIGHBORS;
            &self.nbr[s..s + self.count[i] as usize]
        }
    }

    /// As vizinhas que podem encostar (todas menos os pares de líquido com líquido).
    #[inline]
    pub(crate) fn contatos(self, i: usize) -> &'a [u32] {
        &self.de(i)[..self.contato[i] as usize]
    }

    /// O resto da lista: os pares de líquido com líquido, inclusive os que dormem.
    #[inline]
    pub(crate) fn liquidos(self, i: usize) -> &'a [u32] {
        &self.de(i)[self.contato[i] as usize..]
    }
}

/// Chama `f(j)`, em ordem, para as vizinhas da lista em que `testa(j)` vale. Os testes de um bloco vêm antes
/// e sem desvio: no meio da conta, o processador erraria a previsão em quase toda vizinha fora do alcance.
#[inline(always)]
pub(crate) fn cada_perto(lista: &[u32], testa: impl Fn(usize) -> bool, mut f: impl FnMut(usize)) {
    for bloco in lista.chunks(64) {
        let mut m = 0u64;
        for (k, &j) in bloco.iter().enumerate() {
            m |= (testa(j as usize) as u64) << k;
        }
        while m != 0 {
            let k = m.trailing_zeros() as usize;
            m &= m - 1;
            f(bloco[k] as usize);
        }
    }
}

impl SolverCache {
    /// Listas de vizinhos em vigor.
    #[inline]
    pub(crate) fn listas(&self) -> Listas<'_> {
        Listas {
            nbr: &self.nbr,
            count: &self.nbr_count,
            contato: &self.nbr_contato,
            cheia: &self.cheia,
            ext_faixa: &self.ext_faixa,
            ext: &self.ext,
        }
    }
}

/// Raio da lista de vizinhos de um par: o maior alcance de interação do par (kernel do PBF se
/// houver líquido, senão contato/coesão/calor) mais a folga `NEIGHBOR_MARGIN`. Mesma regra no
/// WGSL.
#[inline]
pub(crate) fn neighbor_cutoff(ri: f32, rj: f32, ki: u8, kj: u8) -> f32 {
    let reach = if (ki | kj) & K_LIQUID != 0 {
        (FLUID_KERNEL_FACTOR * 0.5 * (ri + rj)).max((ri + rj) * INTERACTION_FACTOR)
    } else {
        (ri + rj) * INTERACTION_FACTOR
    };
    reach + margem(ri, ki) + margem(rj, kj)
}

/// Quanto uma partícula pode andar antes de as listas em volta dela serem refeitas.
#[inline]
pub(crate) fn margem(r: f32, k: u8) -> f32 {
    let m = NEIGHBOR_MARGIN * r;
    if k & K_NOSELF != 0 {
        m.max(BODY_MARGIN)
    } else {
        m
    }
}

/// Monta a lista de vizinhos das partículas dadas (cada uma aparece uma vez): as que estão dentro do
/// raio do par ([`neighbor_cutoff`], posições de referência). `menores`: inclui as de níveis
/// menores da grade móvel (senão elas entram depois, pelo lado da menor). `internas`: inclui as do
/// próprio corpo que não colidem com ela (só o calor as usa; na carne são quase todas).
fn montar_listas(sim: &mut Sim, ids: &[u32], menores: bool, internas: bool) {
    let p = &sim.particles;
    let cache = &mut sim.cache;
    let kind = &cache.kind;
    let lv = cache.levels;
    let busca = Busca {
        mgrid: &cache.lgrid,
        egrid: &cache.egrid,
        kind,
        radius: &p.radius,
        corpo: &p.body,
        pos: &cache.build_pos,
        salas: &cache.salas,
        internas,
    };
    let nbr = view::SlicePtr::new(&mut cache.nbr);
    let cnt = view::SlicePtr::new(&mut cache.nbr_count);
    let cheia = view::SlicePtr::new(&mut cache.cheia);
    // na ordem da grade, vizinhas consecutivas usam os mesmos baldes (memória quente)
    equipe::cada(ids.len(), PAR_HEAVY, 16, |k| {
        let i = ids[k] as usize;
        // SAFETY: cada partícula aparece uma vez em `ids`; só esta tarefa escreve o que é dela.
        let list = unsafe { nbr.slice(i * MAX_NEIGHBORS, MAX_NEIGHBORS) };
        let mut c = 0usize;
        busca.vizinhas(i, menores, |j| {
            if c < MAX_NEIGHBORS {
                list[c] = j;
            }
            c += 1;
        });
        // SAFETY: idem.
        unsafe {
            *cnt.get(i) = c.min(MAX_NEIGHBORS) as u32;
            *cheia.get(i) = (c > MAX_NEIGHBORS) as u8;
        }
    });
    // pares com uma partícula móvel de nível maior entram também na lista dela
    if !menores && lv.count > 1 {
        let (nbr, cnt) = (&cache.nbr, &cache.nbr_count);
        let (radius, movel) = (&p.radius, &cache.lgrid);
        let maior = |i: usize, j: u32| {
            lv.level_of(radius[j as usize]) > lv.level_of(radius[i]) && movel.level(j) >= 0
        };
        let pares: Vec<(u32, u32)> = equipe::juntar(ids.len(), PAR_HEAVY, 256, |r, o| {
            for &i in &ids[r] {
                let k = i as usize;
                if cache.cheia[k] != 0 {
                    busca.vizinhas(k, false, |j| {
                        if maior(k, j) {
                            o.push((j, i));
                        }
                    });
                } else {
                    let s = k * MAX_NEIGHBORS;
                    let l = &nbr[s..s + cnt[k] as usize];
                    o.extend(l.iter().filter(|&&j| maior(k, j)).map(|&j| (j, i)));
                }
            }
        });
        for (j, i) in pares {
            let j = j as usize;
            let c = cache.nbr_count[j] as usize;
            if c < MAX_NEIGHBORS {
                cache.nbr[j * MAX_NEIGHBORS + c] = i;
                cache.nbr_count[j] = c as u32 + 1;
            } else {
                cache.cheia[j] = 1;
            }
        }
    }
    // quem encheu (uma pedra tem centenas de grãos encostados) ganha a lista inteira à parte
    let busca = Busca {
        mgrid: &cache.lgrid,
        egrid: &cache.egrid,
        kind,
        radius: &p.radius,
        corpo: &p.body,
        pos: &cache.build_pos,
        salas: &cache.salas,
        internas,
    };
    let cheias: Vec<u32> = (ids.iter().copied())
        .filter(|&i| cache.cheia[i as usize] != 0)
        .collect();
    if !cheias.is_empty() {
        cache.ext_faixa.resize(p.len(), (0, 0));
        let listas: Vec<(u32, Vec<u32>)> = equipe::juntar(cheias.len(), 32, 1, |r, o| {
            for &i in &cheias[r] {
                let mut v = Vec::new();
                busca.vizinhas(i as usize, true, |j| v.push(j));
                o.push((i, v));
            }
        });
        for (i, v) in listas {
            cache.ext_faixa[i as usize] = (cache.ext.len() as u32, v.len() as u32);
            cache.ext.extend(v);
        }
    }
    // ordem fixa: contatos e depois líquido com líquido, por índice
    let nbr = view::SlicePtr::new(&mut cache.nbr);
    let ext = view::SlicePtr::new(&mut cache.ext);
    let contato = view::SlicePtr::new(&mut cache.nbr_contato);
    let (cnt, cheia, faixa) = (&cache.nbr_count, &cache.cheia, &cache.ext_faixa);
    equipe::cada(ids.len(), PAR_HEAVY, 32, |k| {
        let i = ids[k] as usize;
        // SAFETY: as faixas de partículas diferentes não se cruzam.
        let l = unsafe {
            if cheia[i] != 0 {
                ext.slice(faixa[i].0 as usize, faixa[i].1 as usize)
            } else {
                nbr.slice(i * MAX_NEIGHBORS, cnt[i] as usize)
            }
        };
        const LIQ: u32 = 1 << 31;
        let mut n = l.len();
        if kind[i] & K_LIQUID != 0 {
            for j in l.iter_mut() {
                if kind[*j as usize] & K_LIQUID != 0 {
                    *j |= LIQ;
                    n -= 1;
                }
            }
        }
        l.sort_unstable();
        for j in &mut l[n..] {
            *j &= !LIQ;
        }
        // SAFETY: cada partícula uma vez.
        unsafe { *contato.get(i) = n as u32 };
    });
    contar_cheias(cache);
}

/// Registra quantas listas estão cheias (o maior valor do passo).
fn contar_cheias(cache: &mut SolverCache) {
    let estouro = cache.cheia.iter().filter(|&&c| c != 0).count() as u32;
    cache.stats.estouro_vizinhos = cache.stats.estouro_vizinhos.max(estouro);
}

/// Busca de vizinhas nas grades do passo.
struct Busca<'a> {
    mgrid: &'a levels::LevelGrid,
    egrid: &'a levels::LevelGrid,
    kind: &'a [u8],
    radius: &'a [f32],
    corpo: &'a [BodyId],
    pos: &'a [Vec3],
    salas: &'a crate::salas::Salas,
    internas: bool,
}

impl Busca<'_> {
    /// Chama `f(j)` para as vizinhas de `i` (ver [`montar_listas`]).
    #[inline(always)]
    fn vizinhas(&self, i: usize, menores: bool, mut f: impl FnMut(u32)) {
        let (ri, ki, bi) = (self.radius[i], self.kind[i], self.corpo[i]);
        let com_corpo = !self.internas && bi.is_some();
        let xi = self.pos[i];
        let mut ver = |j: u32, xj: Vec3, reach: f32| {
            let ju = j as usize;
            let d2 = (xi - xj).length_squared();
            // rejeição barata antes de ler raio e classe do vizinho
            if ju != i && d2 < reach * reach {
                let kj = self.kind[ju];
                let cut = neighbor_cutoff(ri, self.radius[ju], ki, kj);
                let interna = || com_corpo && self.corpo[ju] == bi && (ki | kj) & K_NOSELF != 0;
                let outra = || self.salas.sala(i) != self.salas.sala(ju);
                if d2 < cut * cut && !interna() && !outra() {
                    f(j);
                }
            }
        };
        let liq = ki & K_LIQUID != 0;
        let pular = if com_corpo && ki & K_NOSELF != 0 {
            bi.0
        } else {
            levels::SEM_DONO
        };
        let de = if menores {
            0
        } else {
            self.mgrid.levels.level_of(ri)
        };
        self.mgrid.candidatas(xi, ri, liq, de, pular, &mut ver);
        self.egrid.for_each_candidate(xi, ri, liq, 0, &mut ver);
    }
}

/// Listas de vizinhos das partículas móveis da grade, com os pares completos dos dois lados. `quem`: só
/// estas mudaram (as outras listas continuam valendo).
pub(crate) fn build_neighbors(sim: &mut Sim, quem: Option<&[u32]>) {
    if let Some(ids) = quem {
        montar_listas(sim, ids, true, false);
        return;
    }
    let n = sim.particles.len();
    let cache = &mut sim.cache;
    if cache.nbr.len() != n * MAX_NEIGHBORS {
        cache.nbr.clear();
        cache.nbr.resize(n * MAX_NEIGHBORS, 0);
    }
    for v in [&mut cache.nbr_count, &mut cache.nbr_contato] {
        v.clear();
        v.resize(n, 0);
    }
    cache.cheia.clear();
    cache.cheia.resize(n, 0);
    cache.ext_faixa.clear();
    cache.ext.clear();
    let mut ids = std::mem::take(&mut cache.ids_nbr);
    ids.clear();
    ids.extend_from_slice(cache.lgrid.sorted());
    montar_listas(sim, &ids, false, false);
    sim.cache.ids_nbr = ids;
}

/// Listas de vizinhos que só o calor usa, uma vez por passo: as das partículas fixas e as completas das
/// que não colidem com o próprio corpo.
pub(crate) fn listas_do_calor(sim: &mut Sim) {
    let cache = &sim.cache;
    let na_grade = |k: u8| k & (K_GRID | K_SLEEP) == K_GRID;
    let ids: Vec<u32> = (cache.kind.iter().enumerate())
        .filter(|&(i, &k)| {
            let fixa = k & K_KINEMATIC == 0 && cache.w_cheio[i] <= 0.0;
            na_grade(k) && (fixa || k & K_NOSELF != 0)
        })
        .map(|(i, _)| i as u32)
        .collect();
    if ids.is_empty() {
        return;
    }
    // estas listas não servem ao próximo passo
    sim.cache.listas_chave = None;
    montar_listas(sim, &ids, true, true);
}

/// Classe, reologia e inverso de massa de cada partícula no passo, com a histerese da fluidez
/// (comum à CPU e ao envio para a GPU).
pub(crate) fn classificar(sim: &mut Sim) {
    let n = sim.particles.len();
    let p = &mut sim.particles;
    let mats = &sim.materials;
    let cache = &mut sim.cache;
    cache.kind.resize(n, 0);
    cache.rheo.resize(n, Default::default());
    cache.w_cheio.resize(n, 0.0);
    let (material, moisture, phase, inv_mass) = (&p.material, &p.moisture, &p.phase, &p.inv_mass);
    let f = view::SlicePtr::new(&mut p.flags);
    let k = view::SlicePtr::new(&mut cache.kind);
    let r = view::SlicePtr::new(&mut cache.rheo);
    let w = view::SlicePtr::new(&mut cache.w_cheio);
    equipe::cada(n, PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        let (f, k, rh, w) = unsafe { (f.get(i), k.get(i), r.get(i), w.get(i)) };
        let m = mats.get(material[i]);
        *rh = m.rheology_at(moisture[i]);
        let granular = m.granular && phase[i] == Phase::Solid;
        atualizar_fluidez(f, granular, rh.fluidity);
        let fluid = f.contains(ParticleFlags::FLUIDA);
        *k = particle_kind(*f, phase[i], m.granular, fluid);
        *w = effective_inv_mass(*f, inv_mass[i]);
    });
    cache.has_liquid = cache.kind.iter().any(|&k| k & K_LIQUID != 0);
}

/// Histerese da fluidez: o granular passa a escoar em [`crate::FLUIDITY_LIQUID`] e só volta a ser
/// sólido abaixo de [`crate::material::FLUIDITY_SOLID`].
#[inline]
pub(crate) fn atualizar_fluidez(f: &mut ParticleFlags, granular: bool, fluidez: f32) {
    let lim = if f.contains(ParticleFlags::FLUIDA) {
        crate::material::FLUIDITY_SOLID
    } else {
        crate::material::FLUIDITY_LIQUID
    };
    if granular && fluidez >= lim && !f.contains(ParticleFlags::DEAD) {
        f.insert(ParticleFlags::FLUIDA);
    } else {
        f.remove(ParticleFlags::FLUIDA);
    }
}

/// Corpos soltos pesados apoiados em grãos bem menores: devolve (centro, alcance) do que precisa de mais
/// subpassos e quantos. Os grãos sustentam o corpo com a própria massa, então ele afunda na proporção de
/// `(M / m) · h²`: uma pedra de meia tonelada sobre areia pede mais subpassos só ali.
fn carga(sim: &mut Sim) -> (Vec<(Vec3, f32)>, u32) {
    let p = &sim.particles;
    let cache = &mut sim.cache;
    // grãos e pedras soltos e acordados
    let entra = |i: usize| {
        cache.presa[i] == 0
            && cache.w_cheio[i] > 0.0
            && cache.kind[i] & (K_GRID | K_LIQUID | K_GAS) == K_GRID
    };
    let (mut menor, mut maior) = (f32::INFINITY, 0.0f32);
    for i in (0..p.len()).filter(|&i| entra(i)) {
        menor = menor.min(p.radius[i]);
        maior = maior.max(p.radius[i]);
    }
    let g = sim.config.gravity;
    if maior < LOAD_RATIO * menor || g == Vec3::ZERO {
        return (Vec::new(), 0);
    }
    let grandes: Vec<usize> = (0..p.len())
        .filter(|&i| entra(i) && p.radius[i] >= LOAD_RATIO * menor)
        .collect();
    let classe: Vec<u8> = (0..p.len()).map(|i| entra(i) as u8 * K_GRID).collect();
    let lv = levels::Levels::compute(&p.radius, &classe);
    let mut grade = std::mem::take(&mut cache.grade_sono);
    grade.build(&p.pos, &p.radius, lv, sim.config.dim == Dim::D2, |i| {
        classe[i] != 0
    });
    let achar = |i: usize| {
        let (x, r, m) = (p.pos[i], p.radius[i], 1.0 / p.inv_mass[i]);
        // o apoio mais fraco: maior massa sustentada por grão
        let mut pior = 0.0f32;
        let mut grao = 0.0f32;
        grade.for_each_candidate(x, r, false, 0, |j, xj, _| {
            let j = j as usize;
            let rj = p.radius[j];
            let d = xj - x;
            if r >= LOAD_RATIO * rj && d.dot(g) > 0.0 && d.length() < r + 2.0 * rj {
                let q = m * p.inv_mass[j] / (r / rj) / rj;
                if q > pior {
                    (pior, grao) = (q, rj);
                }
            }
        });
        // pen / r = K · (M / m) / (R / r) · g h² / r  →  h
        let h2 = LOAD_PENETRATION / (LOAD_K * g.length() * pior);
        (pior > 0.0).then(|| (x, r + FAST_HALO.min(10.0 * grao), sim.config.dt / h2.sqrt()))
    };
    let achados: Vec<(Vec3, f32, f32)> = equipe::juntar(grandes.len(), 64, 8, |r, o| {
        o.extend(grandes[r].iter().filter_map(|&i| achar(i)));
    });
    cache.grade_sono = grade;
    let base = sim.config.substeps.max(1) as f32;
    let n = achados.iter().map(|a| a.2).fold(0.0f32, f32::max);
    let zonas = achados
        .into_iter()
        .filter(|a| a.2 > base)
        .map(|a| (a.0, a.1))
        .collect();
    (zonas, (n.ceil() as u32).min(LOAD_MAX_SUBSTEPS))
}

/// Marca as partículas rápidas (bit [`K_RAPIDA`]): as ilhas que pediram mais subpassos, os corpos
/// pesados sobre grãos ([`carga`]) e as soltas em volta; depois, as que andam depressa demais para os subpassos do
/// mundo ([`marcar_ilhas_velozes`]). Grava em `cache.pedido` os subpassos pedidos.
pub(crate) fn marcar_rapidas(sim: &mut Sim) {
    marcar_pedidas(sim);
    let velozes = marcar_ilhas_velozes(sim);
    sim.cache.pedido = sim.cache.pedido.max(velozes);
}

impl Sim {
    /// Quantas partículas e quantas ilhas rodam com mais subpassos que o mundo no último passo preparado. As soltas
    /// contam uma ilha cada.
    pub fn ilhas_rapidas(&self) -> (u32, u32) {
        let c = &self.cache;
        let mut ilhas: Vec<u32> = (c.kind.iter().zip(&c.w_cheio).enumerate())
            .filter(|(_, (k, w))| **k & K_RAPIDA != 0 && **w > 0.0)
            .map(|(i, _)| c.ilha_de.get(i).copied().unwrap_or(i as u32))
            .collect();
        let n = ilhas.len() as u32;
        ilhas.sort_unstable();
        ilhas.dedup();
        (n, ilhas.len() as u32)
    }
}

/// Refaz `cache.ilha_de` se a topologia mudou ou alguma ligação quebrou: o caco que se solta de uma casa deixa de
/// ser da ilha dela no mesmo passo.
fn separar_ilhas(sim: &mut Sim) {
    let c = &sim.constraints;
    let mut h = crate::hash::HashRapido::default();
    for (k, _) in c.distance.iter().enumerate().filter(|(_, d)| d.broken) {
        h.u64(k as u64);
    }
    let chave = Some((sim.cache.topo_key, h.finish()));
    let n = sim.particles.len();
    if sim.cache.ilha_chave == chave && sim.cache.ilha_de.len() == n {
        return;
    }
    let p = &sim.particles;
    let movel = |k: u32| {
        let i = k as usize;
        i < n && !is_fixed(p.flags[i], p.inv_mass[i])
    };
    let mut pai: Vec<u32> = (0..n as u32).collect();
    let mut ligar = |ids: &[u32]| {
        let mut a = None;
        for &k in ids.iter().filter(|&&k| movel(k)) {
            match a {
                None => a = Some(k),
                Some(a) => crate::sono::unir(&mut pai, a, k),
            }
        }
    };
    for d in c.distance.iter().filter(|d| !d.broken) {
        ligar(&[d.a, d.b]);
    }
    for v in &c.volume {
        ligar(&v.p);
    }
    for a in &c.angle {
        ligar(&[a.a, a.b, a.c]);
    }
    for m in &c.muscle {
        ligar(&[m.a, m.b]);
    }
    for g in &c.shape {
        ligar(&g.particles);
    }
    for f in &c.aero {
        ligar(&f.p);
    }
    sim.cache.ilha_de = (0..n as u32)
        .map(|i| crate::sono::raiz(&mut pai, i))
        .collect();
    sim.cache.ilha_chave = chave;
}

/// Marca como rápida a ilha com alguma partícula que andaria mais que [`CFL_FACTOR`] do raio num subpasso do
/// mundo, e o que ela toca: as soltas em volta e as ilhas vizinhas inteiras. Sem isso, um caco voando levava o
/// mundo todo ao teto de subpassos. Devolve os subpassos de que precisam (0 = nenhuma).
///
/// Líquido e grão soltos seguem a regra do mundo ([`params::CFL_OUTLIERS`]): marcar a gota rápida no meio da água
/// lenta desequilibraria a pressão entre elas.
///
/// O corpo rígido tocado guarda os subpassos da batida por mais [`BATIDA_TEMPO`] enquanto se move
/// ([`ParticleFlags::BATIDA`]). Quem bateu se afasta no passo seguinte, e devolvido ali mesmo aos subpassos do mundo o
/// corpo ainda dava o tranco da batida com a base mais presa do que devia: um muro alto balançava o dobro e tombava.
fn marcar_ilhas_velozes(sim: &mut Sim) -> u32 {
    let cfg = &sim.config;
    let base = cfg.substeps.max(1);
    let teto = cfg.max_substeps.max(base);
    if !cfg.adaptive_substeps || teto == base {
        return 0;
    }
    let (dt, vmax) = (cfg.dt, cfg.max_velocity);
    let solta =
        |c: &SolverCache, i: usize| c.presa[i] == 0 && c.kind[i] & (K_LIQUID | K_GRANULAR) != 0;
    // quem precisa de mais que o mundo
    let mut velozes: Vec<(u32, u32)> = Vec::new();
    // quem levou uma batida há pouco
    let mut batidas: Vec<u32> = Vec::new();
    {
        let (p, c) = (&sim.particles, &sim.cache);
        for i in 0..p.len() {
            if p.flags[i].0 & ParticleFlags::BATIDA.0 != 0 {
                batidas.push(i as u32);
            }
            if c.w_cheio[i] <= 0.0 || c.kind[i] & (K_RAPIDA | K_KINEMATIC) != 0 || solta(c, i) {
                continue;
            }
            let n = forces::subpassos_pedidos(p, i, vmax, dt);
            if n > base {
                velozes.push((i as u32, n));
            }
        }
    }
    if velozes.is_empty() && batidas.is_empty() {
        return 0;
    }
    separar_ilhas(sim);
    let lembrado = lembrar_batidas(sim, &batidas);
    let Some(pedido) = velozes.iter().map(|v| v.1).max() else {
        return lembrado.min(teto);
    };
    let pedido = pedido.min(teto);
    let (p, cache) = (&sim.particles, &mut sim.cache);
    let n = p.len();
    let mut ilha = vec![false; n];
    for &(i, _) in &velozes {
        ilha[cache.ilha_de[i as usize] as usize] = true;
    }
    // células por onde elas passam no passo
    let rmax = (0..n)
        .filter(|&i| cache.w_cheio[i] > 0.0)
        .fold(0.0f32, |r, i| r.max(p.radius[i]));
    let lado = (2.0 * rmax).max(FAST_HALO);
    let inv = 1.0 / lado;
    let mut celulas: Vec<[i32; 3]> = Vec::new();
    let mut caixa = crate::math::Aabb::EMPTY;
    for i in 0..n {
        if cache.w_cheio[i] <= 0.0 || !ilha[cache.ilha_de[i] as usize] {
            continue;
        }
        let v = p.vel[i].clamp_length_max(vmax) * dt;
        let passos = (v.length() * inv).ceil().clamp(1.0, 64.0) as u32;
        for k in 0..=passos {
            let x = p.pos[i] + v * (k as f32 / passos as f32);
            caixa.grow(x);
            let c = crate::grid::cell_coord(x, inv);
            if celulas.last() != Some(&c) {
                celulas.push(c);
            }
        }
    }
    celulas.sort_unstable();
    celulas.dedup();
    let balde = |c: [i32; 3]| {
        let h = (c[0] as u32).wrapping_mul(73_856_093)
            ^ (c[1] as u32).wrapping_mul(19_349_663)
            ^ (c[2] as u32).wrapping_mul(83_492_791);
        (h ^ h >> 15) as usize
    };
    let mascara = (celulas.len() * 32).next_power_of_two() - 1;
    let mut tabela = vec![false; mascara + 1];
    for &c in &celulas {
        tabela[balde(c) & mascara] = true;
    }
    let folga = Vec3::splat(lado);
    let (lo, hi) = (caixa.min - folga, caixa.max + folga);
    let perto = |x: Vec3| {
        if !(x.cmpge(lo).all() && x.cmple(hi).all()) {
            return false;
        }
        let c = crate::grid::cell_coord(x, inv);
        (-1..=1).any(|dz| {
            (-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let q = [c[0] + dx, c[1] + dy, c[2] + dz];
                    tabela[balde(q) & mascara] && celulas.binary_search(&q).is_ok()
                })
            })
        })
    };
    let (w, ilha_de, veloz) = (&cache.w_cheio, &cache.ilha_de, &ilha);
    let mut tocadas: Vec<u32> = equipe::juntar(n, PAR_LIGHT, 256, |r, v| {
        v.extend(
            r.filter(|&i| w[i] > 0.0 && !veloz[ilha_de[i] as usize] && perto(p.pos[i]))
                .map(|i| i as u32),
        );
    });
    for &i in &tocadas {
        ilha[cache.ilha_de[i as usize] as usize] = true;
    }
    for i in 0..n {
        if cache.w_cheio[i] > 0.0 && ilha[cache.ilha_de[i] as usize] {
            cache.kind[i] |= K_RAPIDA;
        }
    }
    // as ilhas de corpo rígido tocadas guardam a batida
    tocadas.retain(|&i| cache.group_of[i as usize] != u32::MAX);
    if !tocadas.is_empty() {
        let mut batida = vec![false; n];
        for &i in &tocadas {
            batida[cache.ilha_de[i as usize] as usize] = true;
        }
        let passos = ((BATIDA_TEMPO / dt).round() as u32).clamp(1, 15);
        let marca = passos | pedido.div_ceil(4).min(15) << 4;
        for i in 0..n {
            if cache.w_cheio[i] > 0.0 && batida[cache.ilha_de[i] as usize] {
                // quem bateu continua encostado enquanto se afasta, já mais devagar: vale a batida mais forte
                let f = &mut sim.particles.flags[i];
                let tem = (f.0 & ParticleFlags::BATIDA.0) >> ParticleFlags::BATIDA_EM;
                if tem >> 4 <= marca >> 4 {
                    f.remove(ParticleFlags::BATIDA);
                    f.insert(ParticleFlags(marca << ParticleFlags::BATIDA_EM));
                }
            }
        }
    }
    pedido.max(lembrado).min(teto)
}

/// Mantém rápidas as ilhas que levaram uma batida há pouco e ainda se movem, e gasta um passo da marca delas; tira a das
/// outras. `batidas`: as partículas marcadas. Devolve os subpassos de que precisam (0 = nenhuma).
fn lembrar_batidas(sim: &mut Sim, batidas: &[u32]) -> u32 {
    let (p, cache) = (&mut sim.particles, &mut sim.cache);
    let lim = 2.0 * sim.config.limiar_sono;
    let mut mexe: Vec<u32> = (batidas.iter())
        .map(|&i| i as usize)
        .filter(|&i| cache.w_cheio[i] > 0.0 && p.vel[i].length_squared() > lim * lim)
        .map(|i| cache.ilha_de[i])
        .collect();
    mexe.sort_unstable();
    mexe.dedup();
    let (mut pedido, mut segue) = (0, vec![false; p.len()]);
    for &i in batidas {
        let i = i as usize;
        let marca = (p.flags[i].0 & ParticleFlags::BATIDA.0) >> ParticleFlags::BATIDA_EM;
        let (falta, n) = (marca & 15, (marca >> 4) * 4);
        p.flags[i].remove(ParticleFlags::BATIDA);
        if falta == 0 || cache.w_cheio[i] <= 0.0 || mexe.binary_search(&cache.ilha_de[i]).is_err() {
            continue;
        }
        segue[cache.ilha_de[i] as usize] = true;
        pedido = pedido.max(n);
        if falta > 1 {
            p.flags[i].insert(ParticleFlags((marca - 1) << ParticleFlags::BATIDA_EM));
        }
    }
    if pedido > 0 {
        // a ilha inteira, com quem se ligou a ela depois da batida
        for (i, k) in cache.kind.iter_mut().enumerate() {
            if cache.w_cheio[i] > 0.0 && segue[cache.ilha_de[i] as usize] {
                *k |= K_RAPIDA;
            }
        }
    }
    pedido
}

/// Os subpassos pedidos por corpo e pela carga sobre grãos (ver [`marcar_rapidas`]).
fn marcar_pedidas(sim: &mut Sim) {
    let (zonas, pela_carga) = carga(sim);
    sim.cache.pedido = 0;
    if sim.subpassos.is_empty() && zonas.is_empty() {
        return;
    }
    let p = &sim.particles;
    let cache = &mut sim.cache;
    // caixa de cada corpo que pediu, com o que ele anda no passo
    let mut caixas = std::collections::BTreeMap::<BodyId, crate::math::Aabb>::new();
    for i in 0..p.len() {
        if cache.presa[i] == 2 && cache.w_cheio[i] > 0.0 {
            cache.kind[i] |= K_RAPIDA;
            let m = Vec3::splat(FAST_HALO + p.radius[i]) + p.vel[i].abs() * sim.config.dt;
            let c = caixas.entry(p.body[i]).or_default();
            c.grow(p.pos[i] - m);
            c.grow(p.pos[i] + m);
        }
    }
    if !caixas.is_empty() {
        cache.pedido = sim.subpassos.values().copied().max().unwrap_or(0);
    }
    if !zonas.is_empty() {
        cache.pedido = cache.pedido.max(pela_carga);
    }
    if cache.pedido == 0 {
        return;
    }
    let caixas: Vec<crate::math::Aabb> = caixas.into_values().collect();
    let (presa, w) = (&cache.presa, &cache.w_cheio);
    let n = cache.kind.len();
    let kinds = view::SlicePtr::new(&mut cache.kind);
    equipe::cada(n, PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        let k = unsafe { kinds.get(i) };
        let x = p.pos[i];
        if presa[i] == 0
            && w[i] > 0.0
            && (caixas.iter().any(|c| c.contains(x))
                || zonas.iter().any(|z| (x - z.0).length_squared() < z.1 * z.1))
        {
            *k |= K_RAPIDA;
        }
    });
}

/// Prepara os dados por passo (grade, buffers), depois de [`classificar`] e [`marcar_rapidas`].
pub(crate) fn prepare_step(sim: &mut Sim) {
    let n = sim.particles.len();
    let p = &sim.particles;
    let mats = &sim.materials;
    let cache = &mut sim.cache;
    cache.rapidas.clear();
    if cache.pedido > 0 {
        let r = (cache.kind.iter().enumerate())
            .filter(|(_, k)| *k & (K_RAPIDA | K_KINEMATIC) != 0)
            .map(|(i, _)| i as u32);
        cache.rapidas.extend(r);
    }
    cache.w.clear();
    cache.w.extend_from_slice(&cache.w_cheio);
    cache.mascara = false;
    let lv = levels::Levels::compute(&p.radius, &cache.kind);
    cache.levels = lv;
    cache.info.resize(n, PInfo::default());
    {
        let (rheo, w, kind) = (&cache.rheo, &cache.w, &cache.kind);
        par_fill(&mut cache.info, PAR_LIGHT, |i| {
            let m = mats.get(p.material[i]);
            let rh = rheo[i];
            // granular plástico: o atrito cai com a fluidez (terra de chuva escorre devagar)
            let mu = if m.granular {
                m.friction * (1.0 - rh.fluidity.clamp(0.0, 1.0))
            } else {
                m.friction
            };
            PInfo {
                radius: p.radius[i],
                w: w[i],
                mu,
                coh: rh.cohesion,
                rest: m.restitution,
                body: p.body[i],
                kind: kind[i],
                mat: p.material[i].0,
            }
        });
    }
    // lotes sem ninguém acordado são pulados
    {
        let c = &sim.constraints;
        let kind = &cache.kind;
        let acordada = |i: u32| {
            kind.get(i as usize).is_some_and(|k| {
                k & K_SLEEP == 0 && !is_fixed(p.flags[i as usize], p.inv_mass[i as usize])
            })
        };
        let n = cache.lotes.len();
        let lotes = view::SlicePtr::new(&mut cache.lotes);
        equipe::cada(n, 32, 4, |q| {
            // SAFETY: cada índice uma vez.
            let l = unsafe { lotes.get(q) };
            (l.rapida, l.mista) = l.taxas(c, kind, &acordada);
            l.dorme = !l.cores.iter().any(|b| {
                b.distance.iter().any(|&k| {
                    let d = &c.distance[k as usize];
                    acordada(d.a) || acordada(d.b)
                }) || b
                    .volume
                    .iter()
                    .any(|&k| c.volume[k as usize].p.iter().any(|&i| acordada(i)))
                    || b.angle.iter().any(|&k| {
                        let a = &c.angle[k as usize];
                        acordada(a.a) || acordada(a.b) || acordada(a.c)
                    })
                    || b.pin.iter().any(|&k| acordada(c.pins[k as usize].particle))
            }) && !l.sobras.iter().flat_map(|s| &s.itens).any(|&k| {
                let d = &c.distance[k as usize];
                acordada(d.a) || acordada(d.b)
            }) && !l
                .musculos
                .iter()
                .flatten()
                .chain(&l.sobra_musculos.itens)
                .any(|&k| {
                    let m = &c.muscle[k as usize];
                    acordada(m.a) || acordada(m.b)
                });
        });
    }
    // grade das paradas: só se o conjunto, as posições ou os níveis mudaram
    let mut h = crate::hash::HashRapido::default();
    h.reais(&lv.thr);
    h.reais(&lv.cell);
    h.reais(&lv.rmax);
    h.u64(n as u64);
    for (i, &k) in cache.kind.iter().enumerate() {
        if parada(k, cache.w_cheio[i]) {
            h.par(i as u32, k as u32);
            h.reais(&p.pos[i].to_array());
        }
    }
    let chave = h.finish();
    let planar = sim.config.dim == Dim::D2;
    if cache.egrid_chave != Some(chave) {
        let (kind, w) = (&cache.kind, &cache.w_cheio);
        cache
            .egrid
            .build(&p.pos, &p.radius, lv, planar, |i| parada(kind[i], w[i]));
        cache.egrid_chave = Some(chave);
    }
    cache.fluid = fluid::FluidNorm::new(planar);
    resize(&mut cache.delta, n, Vec3::ZERO);
    resize(&mut cache.goal, n, Vec3::ZERO);
    resize(&mut cache.firme, n, Vec3::ZERO);
    cache.firme.fill(Vec3::ZERO);
    resize(&mut cache.aero_force, n, Vec3::ZERO);
    resize(&mut cache.pbf_lambda, n, 0.0);
    resize(&mut cache.density, n, 0.0);
    resize(&mut cache.wake, n, false);
    resize(&mut cache.ccount, n, 0);
    resize(&mut cache.impact, n, ImpactRec::default());
    cache.impact.fill(ImpactRec::default());
    cache.wake.fill(false);
    cache.density.fill(0.0);
    let c = &sim.constraints;
    resize(&mut cache.face_force, c.aero.len(), Vec3::ZERO);
    resize(&mut cache.lambda_dist, c.distance.len(), 0.0);
    resize(&mut cache.lambda_vol, c.volume.len(), 0.0);
    resize(&mut cache.lambda_angle, c.angle.len(), 0.0);
    resize(&mut cache.lambda_pin, c.pins.len(), 0.0);
    resize(&mut cache.lambda_muscle, c.muscle.len(), 0.0);
    cache.new_breaks.clear();
    cache.acum.clear();
    cache
        .acum
        .resize(sim.moveis.len() * contact::ACUM_POR_COLISOR, 0);
    let colors = cache.stats.colors;
    cache.stats = StepStats {
        colors,
        nan_corrigidos: cache.nan,
        ..Default::default()
    };
    // rotações persistentes do shape matching acompanham os grupos
    sim.shape_rotations
        .resize(c.shape.len(), glam::Quat::IDENTITY);
}

/// Partícula da grade que não se mexe no passo (fixa ou dormindo).
#[inline]
fn parada(k: u8, w: f32) -> bool {
    k & K_GRID != 0 && k & K_KINEMATIC == 0 && w <= 0.0
}

/// Tamanhos do subpasso atual.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sub {
    /// Subpasso das partículas rápidas (e de todas, com taxa 1), s.
    pub h: f32,
    /// Subpasso das lentas, s.
    pub hl: f32,
    /// As lentas participam.
    pub completo: bool,
    /// Tempo do passo no começo deste subpasso, s.
    pub t: f32,
}

impl Sub {
    /// Subpasso de uma partícula pela classe.
    #[inline]
    pub(crate) fn de(&self, k: u8) -> f32 {
        if k & K_RAPIDA != 0 { self.h } else { self.hl }
    }

    /// A partícula participa deste subpasso.
    #[inline]
    pub(crate) fn ativa(&self, k: u8) -> bool {
        self.completo || k & (K_RAPIDA | K_KINEMATIC) != 0
    }
}

fn resize<T: Clone>(v: &mut Vec<T>, n: usize, fill: T) {
    if v.len() != n {
        v.clear();
        v.resize(n, fill);
    }
}

/// Fase do passo, informada a um observador ([`crate::Sim::step_observed`]) no início de cada
/// trecho. Serve para medir o custo de cada fase de fora da simulação (o relógio fica com quem
/// observa; o resultado do passo não muda).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StepPhase {
    /// Topologia, alvos cinemáticos, explosões, classes e escolha dos subpassos.
    Begin,
    /// Forças aerodinâmicas e predição.
    Predict,
    /// Grade espacial e listas de vizinhos.
    Grid,
    /// Restrições por cor (distância, volume, ângulo, pino).
    Constraints,
    /// Contatos e colisores.
    Contacts,
    /// Líquidos (PBF).
    Fluid,
    /// Shape matching e fratura.
    Shape,
    /// Músculos.
    Muscles,
    /// Velocidades (restituição, XSPH).
    Velocities,
    /// Calor e umidade.
    Thermal,
    /// Fim do passo (eventos, fratura dos grupos, limites, compactação).
    End,
    /// Passo concluído.
    Done,
}

/// Avança um passo completo avisando o observador no início de cada fase.
pub(crate) fn step_observed(sim: &mut Sim, obs: &mut dyn FnMut(StepPhase)) {
    obs(StepPhase::Begin);
    sim.events.clear();
    ensure_topology(sim);
    forces::begin_step(sim);
    crate::sono::inicio(sim);
    classificar(sim);
    marcar_rapidas(sim);
    let volta = crate::salas::entrar(sim);
    prepare_step(sim);
    let (base, taxa) = forces::choose_substeps(sim);
    let n_sub = base * taxa;
    let h = sim.config.dt / n_sub as f32;
    sim.cache.stats.substeps = base;
    sim.cache.stats.subpassos_ilhas = n_sub;
    contact::achar_perto(sim);
    shape::listar_grupos(sim);
    let ativas = (sim.cache.w_cheio.iter()).filter(|w| **w > 0.0).count();
    listar_acordadas(sim);
    // ninguém se move: um subpasso basta para deixar todos parados no lugar. Com colisor móvel ainda se conta o
    // empuxo que ele recebe
    let ninguem = ativas == 0
        && sim.moveis.is_empty()
        && !(sim.cache.kind.iter()).any(|k| k & K_KINEMATIC != 0);
    let (n_sub, taxa, h) = if ninguem {
        (1, 1, sim.config.dt)
    } else {
        (n_sub, taxa, h)
    };
    equipe::com(ativas, || {
        for s in 0..n_sub {
            let sub = Sub {
                h,
                hl: h * taxa as f32,
                completo: s % taxa == 0,
                t: s as f32 * h,
            };
            substep(sim, sub, s == 0, obs);
        }
    });
    if sim.config.thermal {
        obs(StepPhase::Thermal);
        thermal::step(sim, sim.config.dt);
    }
    obs(StepPhase::End);
    crate::salas::sair(sim, volta);
    flutuacao::recolher(sim);
    events::finish_step(sim);
    build_public_grid(sim);
    obs(StepPhase::Done);
}

/// Preenche [`SolverCache::acordadas`]. Quem fica de fora não se move no passo, não conta contatos e tem λ zero.
fn listar_acordadas(sim: &mut Sim) {
    let cache = &mut sim.cache;
    let mut v = cache.acordadas.take().unwrap_or_default();
    v.clear();
    let (kind, w) = (&cache.kind, &cache.w_cheio);
    v.extend(
        (0..w.len()).filter_map(|i| (w[i] > 0.0 || kind[i] & K_KINEMATIC != 0).then_some(i as u32)),
    );
    cache.acordadas = (v.len() * 2 < w.len()).then_some(v);
    if cache.acordadas.is_some() {
        cache.ccount.fill(0);
        cache.pbf_lambda.fill(0.0);
    }
}

/// Prepara a grade pública ([`Sim::grid`], usada pelas consultas de vizinhos e raios) com as posições
/// finais do passo. Ela só é montada de fato na primeira consulta.
pub(crate) fn build_public_grid(sim: &mut Sim) {
    let p = &sim.particles;
    let mut r_max = 0.0f32;
    for (r, f) in p.radius.iter().zip(&p.flags) {
        if !f.contains(ParticleFlags::DEAD) {
            r_max = r_max.max(*r);
        }
    }
    let cell = (2.0 * r_max * INTERACTION_FACTOR).max(1e-3);
    if sim.grid.cell != cell {
        sim.grid.set_cell(cell);
    }
    sim.grid.set_planar(sim.config.dim == Dim::D2);
    sim.grid.versao = p.versao;
    sim.grid.adiar(
        &p.pos,
        p.flags
            .iter()
            .map(|f| f.0 & (ParticleFlags::NO_COLLIDE.0 | ParticleFlags::DEAD.0) == 0),
    );
}

/// Põe em vigor a máscara do subpasso: nos parciais, quem não participa tem massa infinita.
fn aplicar_mascara(sim: &mut Sim, parcial: bool) {
    let cache = &mut sim.cache;
    if cache.mascara == parcial {
        return;
    }
    cache.mascara = parcial;
    let (cheio, kind) = (&cache.w_cheio, &cache.kind);
    par_fill(&mut cache.w, PAR_LIGHT, |i| {
        if parcial && kind[i] & K_RAPIDA == 0 {
            0.0
        } else {
            cheio[i]
        }
    });
    let w = &cache.w;
    let info = view::SlicePtr::new(&mut cache.info);
    equipe::cada(w.len(), PAR_LIGHT, 1024, |i| {
        // SAFETY: cada índice uma vez.
        unsafe { info.get(i) }.w = w[i];
    });
}

/// Um subpasso XPBD.
fn substep(sim: &mut Sim, sub: Sub, first: bool, obs: &mut dyn FnMut(StepPhase)) {
    obs(StepPhase::Predict);
    aplicar_mascara(sim, !sub.completo);
    contact::preparar_colisores(sim, sub);
    forces::aero_forces(sim);
    forces::predict(sim, sub);
    obs(StepPhase::Grid);
    refazer_listas(sim, first);
    obs(StepPhase::Constraints);
    let cache = &mut sim.cache;
    for l in [
        &mut cache.lambda_dist,
        &mut cache.lambda_vol,
        &mut cache.lambda_angle,
        &mut cache.lambda_pin,
        &mut cache.lambda_muscle,
    ] {
        l.fill(0.0);
    }
    let iterations = sim.config.iterations.max(1);
    let collide_its = sim.config.collision_iterations.clamp(1, iterations);
    let last = contacts_last(&sim.config, !sim.constraints.muscle.is_empty());
    // com os contatos por último, eles rodam nas últimas `collide_its` iterações
    let first_collide = if last { iterations - collide_its } else { 0 };
    for it in 0..iterations {
        obs(StepPhase::Constraints);
        let collide = it >= first_collide && it < first_collide + collide_its;
        // iterações extras (sem contatos) só refinam as restrições rígidas, salvo configuração
        let stiff_only = !collide && !sim.config.soft_extra_iterations;
        distance::solve_colors(sim, sub, stiff_only);
        if collide && !last {
            solve_contact_phase(sim, sub, obs);
        }
        obs(StepPhase::Shape);
        shape::solve_shapes(sim, sub);
        obs(StepPhase::Muscles);
        muscle::solve_muscles(sim, sub);
        if collide && last {
            solve_contact_phase(sim, sub, obs);
        }
    }
    obs(StepPhase::Velocities);
    contact::update_velocities(sim, sub);
}

/// Os contatos entram depois do shape matching e dos músculos (ver
/// [`crate::ContactOrder`]); `has_muscles` resolve o modo automático.
pub(crate) fn contacts_last(cfg: &crate::sim::SimConfig, has_muscles: bool) -> bool {
    match cfg.contact_order {
        crate::sim::ContactOrder::First => false,
        crate::sim::ContactOrder::Last => true,
        crate::sim::ContactOrder::Auto => has_muscles,
    }
}

/// Contatos (com atrito e colisores) e, se houver líquido, o PBF.
fn solve_contact_phase(sim: &mut Sim, sub: Sub, obs: &mut dyn FnMut(StepPhase)) {
    obs(StepPhase::Contacts);
    contact::solve_contacts(sim, sub);
    if sim.cache.has_liquid {
        obs(StepPhase::Fluid);
        fluid::solve_pbf(sim, sub);
    }
}

/// Executa `f(i)` para cada índice escrevendo em `out[i]`: em paralelo se houver pelo menos
/// `min_par` itens, senão em sequência (mesmo resultado).
#[inline]
pub(crate) fn par_fill<T: Send>(
    out: &mut [T],
    min_par: usize,
    f: impl Fn(usize) -> T + Sync + Send,
) {
    let n = out.len();
    let o = view::SlicePtr::new(out);
    // laços pesados (vizinhos) valem a partir de poucos itens; os leves, de alguns milhares
    let grao = if min_par <= PAR_HEAVY { 32 } else { 512 };
    equipe::cada(n, min_par, grao, |i| {
        // SAFETY: cada índice uma vez.
        unsafe { *o.get(i) = f(i) };
    });
}

/// Executa `f(i)` para as partículas que participam do subpasso: todas, ou só as rápidas num parcial.
#[inline]
pub(crate) fn por_ativa(
    cache: &SolverCache,
    n: usize,
    sub: Sub,
    min_par: usize,
    f: impl Fn(usize) + Sync + Send,
) {
    let ids = if sub.completo {
        cache.acordadas.as_deref()
    } else {
        Some(&cache.rapidas[..])
    };
    por_lista(ids, n, min_par, f);
}

/// Executa `f(i)` para os índices de `ids`, ou para todos os `n`.
#[inline]
pub(crate) fn por_lista(
    ids: Option<&[u32]>,
    n: usize,
    min_par: usize,
    f: impl Fn(usize) + Sync + Send,
) {
    let grao = if min_par <= PAR_HEAVY { 32 } else { 256 };
    match ids {
        Some(ids) => equipe::cada(ids.len(), min_par, grao, |k| f(ids[k] as usize)),
        None => equipe::cada(n, min_par, grao, f),
    }
}

/// Mantém a grade e as listas em dia. São refeitas só as listas de quem andou além da folga ([`margem`])
/// desde que a sua posição de referência foi tomada, e as de quem está ou esteve perto: nenhum par que
/// entre no alcance fica de fora. As listas atravessam os passos enquanto só as posições mudam. Como a
/// ordem delas é fixa e toda conta confere a distância real, refazer tudo daria o mesmo resultado, bit a
/// bit; ele também não depende das threads.
fn refazer_listas(sim: &mut Sim, primeiro: bool) {
    let p = &sim.particles;
    let cache = &mut sim.cache;
    let n = p.len();
    let mut tudo = false;
    if primeiro {
        let chave = Some((cache.egrid_chave, sim.config.dim == Dim::D2));
        // a taxa de subpassos não muda as listas
        let de = |i: usize| {
            let k = cache.kind[i] & !K_RAPIDA;
            let parada = parada(k, cache.w_cheio[i]);
            (k | (parada as u8) << 7, p.radius[i].to_bits(), p.body[i].0)
        };
        tudo = cache.listas_chave != chave
            || cache.listas_de.len() != n
            || (0..n).any(|i| cache.listas_de[i] != de(i));
        if tudo {
            cache.listas_de.clear();
            cache.listas_de.extend((0..n).map(de));
            cache.listas_chave = chave;
        } else {
            contar_cheias(cache);
        }
    }
    let mut andaram: Vec<u32> = Vec::new();
    if tudo {
        cache.build_pos.clear();
        cache.build_pos.extend_from_slice(&p.pos);
    } else {
        let (kind, refer) = (&cache.kind, &cache.build_pos);
        // de um passo para outro qualquer uma pode ter mudado de lugar; dentro dele, só as acordadas
        let ids = cache.acordadas.as_deref().filter(|_| !primeiro);
        andaram = equipe::juntar(ids.map_or(n, <[u32]>::len), PAR_LIGHT, 1024, |r, o| {
            o.extend(r.filter_map(|k| {
                let i = ids.map_or(k, |v| v[k] as usize);
                let lim = margem(p.radius[i], kind[i]);
                (kind[i] & (K_GRID | K_SLEEP) == K_GRID
                    && (p.pos[i] - refer[i]).length_squared() > lim * lim)
                    .then_some(i as u32)
            }));
        });
        if andaram.is_empty() {
            return;
        }
        tudo = andaram.len() > n / 4;
        if tudo {
            cache.build_pos.clear();
            cache.build_pos.extend_from_slice(&p.pos);
        }
        for &i in &andaram {
            cache.build_pos[i as usize] = p.pos[i as usize];
        }
    }
    let planar = sim.config.dim == Dim::D2;
    let (kind, w) = (&cache.kind, &cache.w_cheio);
    let refer = &cache.build_pos;
    cache
        .lgrid
        .build(refer, &p.radius, cache.levels, planar, |i| {
            kind[i] & K_GRID != 0 && !parada(kind[i], w[i])
        });
    let corpo = &p.body;
    let dono = |i: usize| {
        if kind[i] & K_NOSELF != 0 && corpo[i].is_some() {
            corpo[i].0
        } else {
            levels::SEM_DONO
        }
    };
    if cache.levels.folga > 0.0 {
        cache.lgrid.marcar_donos(dono);
    }
    cache.stats.grid_builds += 1;
    if tudo {
        build_neighbors(sim, None);
        return;
    }
    // quem pode ter (ou passar a ter) alguma delas na lista
    let grade = &cache.lgrid;
    let mut quem: Vec<u32> = equipe::juntar(andaram.len(), PAR_MIN, 16, |r, o| {
        for &i in &andaram[r] {
            let k = i as usize;
            let liq = kind[k] & K_LIQUID != 0;
            o.push(i);
            grade.em_volta(refer[k], p.radius[k], liq, dono(k), |j| o.push(j));
        }
    });
    quem.sort_unstable();
    quem.dedup();
    build_neighbors(sim, Some(&quem));
}

/// Dados de partícula usados nos gathers, juntos numa estrutura (um acesso de memória por
/// vizinho) e fixos durante o passo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PInfo {
    /// Raio.
    pub radius: f32,
    /// Inverso de massa efetivo do passo.
    pub w: f32,
    /// Atrito do material.
    pub mu: f32,
    /// Coesão efetiva (granulares; depende da umidade).
    pub coh: f32,
    /// Restituição do material.
    pub rest: f32,
    /// Corpo.
    pub body: BodyId,
    /// Classe (bits `K_*`).
    pub kind: u8,
    /// Material.
    pub mat: u16,
}

#[cfg(test)]
mod testes_ilhas {
    use super::*;
    use crate::builders::{particle_of, spawn_rigid_block};
    use crate::constraint::DistanceConstraint;
    use crate::scenes;

    /// Um caco preso à parede por uma ligação: preso, os dois são uma ilha e sobem juntos; quando ela quebra, só o
    /// caco, a não ser que ainda encoste nela.
    #[test]
    fn caco_que_se_solta_sai_da_ilha_da_casa() {
        let mut s = scenes::empty(Dim::D3, 3);
        s.sim.config.gravity = Vec3::ZERO;
        let t = particle_of(&s.sim, s.mats.wood, BodyId(1));
        let bloco = |s: &mut scenes::Scene, x: f32, n: u32| {
            spawn_rigid_block(&mut s.sim, Vec3::X * x, [n, 3, 3], 0.05, t, 1.0, None).particles
        };
        let casa = bloco(&mut s, 0.0, 8);
        let caco = bloco(&mut s, 3.0, 2);
        let l = DistanceConstraint::new(casa[0], caco[0], 3.0, 1e-6);
        s.sim.constraints.distance.push(l);
        s.sim.invalidate_topology();
        for &i in &caco {
            s.sim.particles.vel[i as usize] = Vec3::X * 20.0;
        }
        let rapidas = |sim: &mut Sim, ids: &[u32]| {
            ensure_topology(sim);
            classificar(sim);
            marcar_rapidas(sim);
            let k = &sim.cache.kind;
            ids.iter()
                .filter(|&&i| k[i as usize] & K_RAPIDA != 0)
                .count()
        };
        assert_eq!(rapidas(&mut s.sim, &caco), caco.len());
        assert_eq!(
            rapidas(&mut s.sim, &casa),
            casa.len(),
            "presos, sobem juntos"
        );
        // a conta de `forces::subpassos_pedidos`: ninguém anda mais que `CFL_FACTOR` do raio num subpasso
        let conta = (20.0 * s.sim.config.dt / (params::CFL_FACTOR * 0.05)).ceil() as u32;
        assert!(conta > s.sim.config.substeps && conta < s.sim.config.max_substeps);
        assert_eq!(s.sim.cache.pedido, conta);
        let k = s.sim.constraints.distance.len() - 1;
        s.sim.constraints.distance[k].broken = true;
        assert_eq!(rapidas(&mut s.sim, &caco), caco.len());
        assert_eq!(rapidas(&mut s.sim, &casa), 0, "solto, a casa fica na base");
        assert_eq!(forces::choose_substeps(&s.sim).0, s.sim.config.substeps);
        // encostado (0,1 m entre centros), a casa acompanha
        for &i in &caco {
            s.sim.particles.pos[i as usize] -= Vec3::X * 2.2;
        }
        assert_eq!(rapidas(&mut s.sim, &casa), casa.len(), "tocada, acompanha");
    }

    /// Dez blocos encostados em fila e um tiro no primeiro: sobem o tiro e os que ele toca, não a fila.
    #[test]
    fn encostadas_nao_sobem_em_cadeia() {
        let mut s = scenes::empty(Dim::D3, 3);
        s.sim.config.gravity = Vec3::ZERO;
        let mut fila = Vec::new();
        for k in 0..10u32 {
            let t = particle_of(&s.sim, s.mats.stone, BodyId(k + 1));
            let em = Vec3::X * (0.4 * k as f32);
            fila.push(spawn_rigid_block(&mut s.sim, em, [4, 4, 4], 0.05, t, 1.0, None).particles);
        }
        let t = particle_of(&s.sim, s.mats.wood, BodyId(20));
        let em = Vec3::new(-0.35, 0.1, 0.1);
        let tiro = spawn_rigid_block(&mut s.sim, em, [2, 2, 2], 0.05, t, 1.0, None).particles;
        for &i in &tiro {
            s.sim.particles.vel[i as usize] = Vec3::X * 20.0;
        }
        ensure_topology(&mut s.sim);
        classificar(&mut s.sim);
        marcar_rapidas(&mut s.sim);
        let k = &s.sim.cache.kind;
        let subiu = |ids: &Vec<u32>| ids.iter().any(|&i| k[i as usize] & K_RAPIDA != 0);
        let quais: Vec<bool> = fila.iter().map(subiu).collect();
        assert!(subiu(&tiro) && quais[0], "{quais:?}");
        assert!(!quais[2..].contains(&true), "subiu em cadeia: {quais:?}");
        let (_, ilhas) = s.sim.ilhas_rapidas();
        assert!((2..=3).contains(&ilhas), "{ilhas}");
    }

    /// Gota que nasce, morre ou volta no mesmo lugar não refaz as cores, e o que fica é o que a conta inteira daria.
    #[test]
    fn quem_e_solto_nao_refaz_a_topologia() {
        let mut s = scenes::empty(Dim::D3, 3);
        let t = particle_of(&s.sim, s.mats.stone, BodyId(1));
        let bloco = spawn_rigid_block(&mut s.sim, Vec3::ZERO, [4, 4, 4], 0.05, t, 1.0, None);
        s.sim.definir_subpassos(BodyId(1), 9);
        ensure_topology(&mut s.sim);
        let inteira = |sim: &Sim| {
            let t = compute_topology(&sim.particles, &sim.constraints, &sim.subpassos);
            let c = &sim.cache;
            assert_eq!(t.group_of, c.group_of);
            assert_eq!(t.presa, c.presa);
            assert_eq!(t.encavalada, c.encavalada);
            assert_eq!(t.aero_offsets, c.aero_offsets);
            assert_eq!(format!("{:?}", t.lotes), format!("{:?}", c.lotes));
        };
        let marca = s.sim.cache.topo_ligadas;
        // uma solta sem dono e uma do corpo que pediu subpassos
        let gotas = [BodyId::NONE, BodyId(1)].map(|b| {
            let mut g = particle_of(&s.sim, s.mats.water, b);
            g.pos = Vec3::Y * 3.0;
            s.sim.spawn_particle(g)
        });
        ensure_topology(&mut s.sim);
        inteira(&s.sim);
        assert_eq!(s.sim.cache.presa[gotas[1] as usize], 2);
        s.sim.despawn_particles(&gotas[..1]);
        ensure_topology(&mut s.sim);
        inteira(&s.sim);
        assert_eq!(s.sim.cache.topo_ligadas, marca, "não refez");
        // uma do bloco que fica fixa muda as cores
        s.sim.particles.flags[bloco.particles[0] as usize].insert(ParticleFlags::FIXED);
        ensure_topology(&mut s.sim);
        inteira(&s.sim);
        assert_ne!(s.sim.cache.topo_ligadas, marca);
    }
}
