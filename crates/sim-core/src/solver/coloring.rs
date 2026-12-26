//! Coloração gulosa determinística do grafo de restrições.
//!
//! Restrições são visitadas em ordem fixa (tipo, depois índice); cada uma recebe a menor cor
//! ainda não usada por nenhuma das suas partículas. Restrições da mesma cor não compartilham
//! partículas, então podem ser resolvidas em qualquer ordem (ou em paralelo na GPU) com o mesmo
//! resultado: é o Gauss-Seidel por cores que a CPU e a GPU rodam.
//!
//! Partículas fixas (massa infinita, nunca escritas) não geram conflito: uma âncora com muitas
//! restrições não multiplica as cores. Mudar quem é fixo muda a chave de topologia.
//!
//! O número de cores é pelo menos o maior número de restrições numa partícula. Uma partícula-polo (a
//! estação do osso em que cem partículas de carne se prendem) pediria cem cores quase vazias, cada
//! uma um despacho na GPU. As ligações que passam do teto formam uma **sobra** ([`Sobra`]), resolvida
//! de uma vez por Jacobi com divisão de massa: cada partícula é repartida entre as suas restrições da
//! sobra, o que é estável com qualquer quantidade. Juntas, limites de ângulo, pinos e volumes nunca vão
//! para a sobra e são coloridos primeiro.
//!
//! A coloração é recalculada só quando a topologia muda (spawn/despawn, restrição nova,
//! compactação, fratura). Restrições quebradas entram na coloração como as outras e são puladas pelo
//! solver até a compactação: se ficassem de fora, a coloração refeita ao abrir um snapshot seria
//! outra que a de quem continuou.

use crate::constraint::{Constraints, DistanceConstraint, DistanceKind, NONE_INDEX};

/// Teto de cores das ligações da carne no osso ([`DistanceKind::Attachment`]) e das que tocam um polo.
pub const CORES_LIGACAO: usize = 16;
/// Teto de cores das distâncias dentro de um mesmo grupo de shape matching rígido (o reforço dos
/// ossos): o grupo já garante a forma, elas só a acompanham.
pub const CORES_REFORCO: usize = 8;
/// Rigidez a partir da qual um grupo de shape matching garante a própria forma.
const GRUPO_RIGIDO: f32 = 0.99;

/// Vez do reforço na coloração.
const REFORCO: u8 = 3;

/// O grupo garante a própria forma.
#[inline]
pub(crate) fn grupo_rigido(stiffness: f32) -> bool {
    stiffness >= GRUPO_RIGIDO
}

/// Restrições numa partícula a partir das quais ela é um polo.
pub const GRAU_POLO: u32 = 64;
/// Teto de cores dos músculos.
pub const CORES_MUSCULO: usize = 8;
/// Cores do fim com menos restrições que isto (e só distâncias que não são juntas) vão para a sobra.
const COR_PEQUENA: usize = 32;
/// Cores que nunca são juntadas à sobra por serem pequenas.
const CORES_MANTIDAS: usize = 8;

/// Restrições de uma cor, por tipo (índices crescentes). As cores das restrições rígidas
/// (compliance até [`STIFF_COMPLIANCE`]) vêm primeiro e as das moles depois; `stiff` diz
/// quantas restrições de cada lista (distância, volume, ângulo, pino) são rígidas — a lista
/// inteira numa cor rígida, zero numa mole. A ordem dentro da cor não muda o resultado (as
/// restrições da cor são independentes).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorBatch {
    /// Índices em `Constraints::distance`.
    pub distance: Vec<u32>,
    /// Índices em `Constraints::volume`.
    pub volume: Vec<u32>,
    /// Índices em `Constraints::angle`.
    pub angle: Vec<u32>,
    /// Índices em `Constraints::pins`.
    pub pin: Vec<u32>,
    /// Quantas restrições rígidas abrem cada lista (distância, volume, ângulo, pino).
    pub stiff: [u32; 4],
    /// Quantas distâncias do começo da lista entram nas iterações extras (as que vêm depois são o
    /// reforço de grupos rígidos, que o shape matching já garante a cada iteração).
    pub nucleo: u32,
}

/// Compliance até a qual uma restrição é "rígida": as iterações extras do subpasso (além de
/// `SimConfig::collision_iterations`) só refinam essas (juntas, ossos, cabos, limites).
pub const STIFF_COMPLIANCE: f32 = 1.0e-6;

/// A compliance conta como rígida.
#[inline]
pub fn is_stiff(compliance: f32) -> bool {
    compliance <= STIFF_COMPLIANCE
}

impl ColorBatch {
    /// Total de restrições na cor.
    pub fn len(&self) -> usize {
        self.distance.len() + self.volume.len() + self.angle.len() + self.pin.len()
    }

    /// Cor vazia.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Conjunto de cores usadas por partícula (bitset com camadas de 64 cores que crescem sob
/// demanda).
struct UsedColors {
    layers: usize,
    bits: Vec<u64>,
    n: usize,
}

impl UsedColors {
    fn new(n: usize) -> Self {
        Self {
            layers: 1,
            bits: vec![0; n],
            n,
        }
    }

    fn grow(&mut self) {
        let old = self.layers;
        let new = old + 1;
        let mut bits = vec![0u64; self.n * new];
        for p in 0..self.n {
            bits[p * new..p * new + old].copy_from_slice(&self.bits[p * old..p * old + old]);
        }
        self.bits = bits;
        self.layers = new;
    }

    /// Menor cor livre para todas as partículas dadas (ignora `NONE_INDEX` e fora da faixa).
    fn first_free(&mut self, parts: &[u32], fixed: &[bool]) -> usize {
        loop {
            for layer in 0..self.layers {
                let mut mask = 0u64;
                for &p in parts {
                    if p != NONE_INDEX && (p as usize) < self.n && !fixed[p as usize] {
                        mask |= self.bits[p as usize * self.layers + layer];
                    }
                }
                if mask != u64::MAX {
                    return layer * 64 + (!mask).trailing_zeros() as usize;
                }
            }
            self.grow();
        }
    }

    fn mark(&mut self, parts: &[u32], fixed: &[bool], color: usize) {
        let (layer, bit) = (color / 64, color % 64);
        for &p in parts {
            if p != NONE_INDEX && (p as usize) < self.n && !fixed[p as usize] {
                self.bits[p as usize * self.layers + layer] |= 1u64 << bit;
            }
        }
    }
}

fn batch(colors: &mut Vec<ColorBatch>, c: usize) -> &mut ColorBatch {
    if colors.len() <= c {
        colors.resize_with(c + 1, ColorBatch::default);
    }
    &mut colors[c]
}

/// Restrições de duas partículas que passaram do teto de cores, resolvidas juntas por Jacobi com
/// divisão de massa, e onde cada partícula acha as suas correções.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sobra {
    /// Índices das restrições, crescentes.
    pub itens: Vec<u32>,
    /// Em quantas restrições da sobra estão as pontas A e B de cada item.
    pub partes: Vec<[u32; 2]>,
    /// Partículas tocadas (crescentes) e a faixa delas em `entradas`: (partícula, início, fim).
    pub particulas: Vec<[u32; 3]>,
    /// `item × 2 + ponta`, em ordem de item.
    pub entradas: Vec<u32>,
    /// Só tem reforço de grupos rígidos (fica fora das iterações extras).
    pub reforco: bool,
}

impl Sobra {
    /// Monta a sobra das restrições `itens`; `pontas` dá as partículas de cada uma. Partículas fixas não
    /// recebem correção.
    pub(crate) fn nova(
        mut itens: Vec<u32>,
        fixed: &[bool],
        pontas: impl Fn(u32) -> [u32; 2],
    ) -> Self {
        itens.sort_unstable();
        let mut lados: Vec<(u32, u32)> = Vec::with_capacity(itens.len() * 2);
        for (k, &c) in itens.iter().enumerate() {
            for (lado, p) in pontas(c).into_iter().enumerate() {
                if fixed.get(p as usize) == Some(&false) {
                    lados.push((p, k as u32 * 2 + lado as u32));
                }
            }
        }
        lados.sort_unstable();
        let mut s = Self {
            partes: vec![[1; 2]; itens.len()],
            itens,
            ..Default::default()
        };
        for faixa in lados.chunk_by(|a, b| a.0 == b.0) {
            let ini = s.entradas.len() as u32;
            for &(_, e) in faixa {
                s.partes[e as usize / 2][e as usize % 2] = faixa.len() as u32;
                s.entradas.push(e);
            }
            s.particulas
                .push([faixa[0].0, ini, s.entradas.len() as u32]);
        }
        s
    }

    /// Sem restrições.
    pub fn is_empty(&self) -> bool {
        self.itens.is_empty()
    }
}

/// Resultado da coloração das restrições.
#[derive(Clone, Debug, Default)]
pub struct Coloracao {
    /// Cores: as das rígidas e depois as das moles.
    pub cores: Vec<ColorBatch>,
    /// Distâncias que passaram do teto: rígidas e moles.
    pub sobras: [Vec<u32>; 2],
    /// A distância é reforço de um grupo rígido.
    reforco: Vec<bool>,
}

impl Coloracao {
    /// Todas as distâncias dadas são reforço de grupos rígidos.
    pub(crate) fn so_reforco(&self, itens: &[u32]) -> bool {
        itens.iter().all(|&k| self.reforco[k as usize])
    }
}

/// Colore as restrições: primeiro as rígidas (cores próprias), depois as moles. As iterações extras
/// percorrem só as cores rígidas (menos passadas, menos despachos na GPU).
pub fn color_constraints(c: &Constraints, n_particles: usize, fixed: &[bool]) -> Coloracao {
    // restrições por partícula, para achar os polos
    let mut grau = vec![0u32; n_particles];
    let mut conta = |ps: &[u32]| {
        for &p in ps {
            if let Some(g) = grau.get_mut(p as usize) {
                *g += 1;
            }
        }
    };
    for d in &c.distance {
        conta(&[d.a, d.b]);
    }
    c.volume.iter().for_each(|v| conta(&v.p));
    c.angle.iter().for_each(|a| conta(&[a.a, a.b, a.c]));
    c.pins.iter().for_each(|p| conta(&[p.particle]));
    // grupo rígido de cada partícula
    let mut grupo = vec![u32::MAX; n_particles];
    for (g, s) in c.shape.iter().enumerate() {
        if !grupo_rigido(s.stiffness) {
            continue;
        }
        for &p in &s.particles {
            if let Some(x) = grupo.get_mut(p as usize) {
                *x = g as u32;
            }
        }
    }
    // (ordem, teto de cores) de cada distância: juntas primeiro; por último, o que pode passar do teto
    let classe = |d: &DistanceConstraint| -> (u8, usize) {
        let g = |p: u32| grupo.get(p as usize).copied().unwrap_or(u32::MAX);
        let polo = |p: u32| {
            fixed.get(p as usize) == Some(&false)
                && grau.get(p as usize).is_some_and(|&g| g > GRAU_POLO)
        };
        match d.kind {
            DistanceKind::Joint => (0, usize::MAX),
            DistanceKind::Attachment => (4, CORES_LIGACAO),
            _ if g(d.a) != u32::MAX && g(d.a) == g(d.b) => (REFORCO, CORES_REFORCO),
            _ if polo(d.a) || polo(d.b) => (2, CORES_LIGACAO),
            _ => (1, usize::MAX),
        }
    };
    let (mut cores, rigidas) = color_set(c, n_particles, fixed, &classe, true);
    let (moles, sobra) = color_set(c, n_particles, fixed, &classe, false);
    for b in &mut cores {
        b.stiff = [
            b.distance.len() as u32,
            b.volume.len() as u32,
            b.angle.len() as u32,
            b.pin.len() as u32,
        ];
    }
    cores.extend(moles);
    Coloracao {
        cores,
        sobras: [rigidas, sobra],
        reforco: c.distance.iter().map(|d| classe(d).0 == REFORCO).collect(),
    }
}

/// Colore só as restrições rígidas (`stiff`) ou só as moles: juntas, ângulos, pinos, volumes e as
/// outras distâncias na ordem de `classe`, cada tipo em ordem de índice. Devolve também a sobra.
fn color_set(
    c: &Constraints,
    n_particles: usize,
    fixed: &[bool],
    classe: &impl Fn(&DistanceConstraint) -> (u8, usize),
    stiff: bool,
) -> (Vec<ColorBatch>, Vec<u32>) {
    let mut used = UsedColors::new(n_particles);
    let mut colors: Vec<ColorBatch> = Vec::new();
    let mut sobra: Vec<u32> = Vec::new();
    for passada in 0..5u8 {
        if passada == REFORCO {
            for b in &mut colors {
                b.nucleo = b.distance.len() as u32;
            }
        }
        for (k, d) in c.distance.iter().enumerate() {
            if is_stiff(d.compliance) != stiff {
                continue;
            }
            let (vez, teto) = classe(d);
            if vez != passada {
                continue;
            }
            let parts = [d.a, d.b];
            let col = used.first_free(&parts, fixed);
            if col >= teto {
                sobra.push(k as u32);
                continue;
            }
            used.mark(&parts, fixed, col);
            batch(&mut colors, col).distance.push(k as u32);
        }
        if passada != 0 {
            continue;
        }
        for (k, a) in c.angle.iter().enumerate() {
            if is_stiff(a.compliance) != stiff {
                continue;
            }
            let parts = [a.a, a.b, a.c];
            let col = used.first_free(&parts, fixed);
            used.mark(&parts, fixed, col);
            batch(&mut colors, col).angle.push(k as u32);
        }
        for (k, p) in c.pins.iter().enumerate() {
            if is_stiff(p.compliance) != stiff {
                continue;
            }
            let parts = [p.particle];
            let col = used.first_free(&parts, fixed);
            used.mark(&parts, fixed, col);
            batch(&mut colors, col).pin.push(k as u32);
        }
        for (k, v) in c.volume.iter().enumerate() {
            if is_stiff(v.compliance) != stiff {
                continue;
            }
            let col = used.first_free(&v.p, fixed);
            used.mark(&v.p, fixed, col);
            batch(&mut colors, col).volume.push(k as u32);
        }
    }
    // rabo de cores quase vazias: numa passada só (as que não dividem partícula saem exatas)
    while colors.len() > CORES_MANTIDAS
        && let Some(b) = colors.last()
        && b.len() < COR_PEQUENA
        && b.len() == b.distance.len()
        && b.distance
            .iter()
            .all(|&k| classe(&c.distance[k as usize]).0 >= if stiff { REFORCO } else { 1 })
    {
        sobra.extend(colors.pop().unwrap_or_default().distance);
    }
    (colors, sobra)
}

/// Colore os músculos (fase própria, depois do shape matching). Os que passam de [`CORES_MUSCULO`]
/// cores vão para a sobra (segundo valor).
pub fn color_muscles(
    c: &Constraints,
    n_particles: usize,
    fixed: &[bool],
) -> (Vec<Vec<u32>>, Vec<u32>) {
    let mut used = UsedColors::new(n_particles);
    let mut colors: Vec<Vec<u32>> = Vec::new();
    let mut sobra = Vec::new();
    for (k, m) in c.muscle.iter().enumerate() {
        let parts = [m.a, m.b];
        let col = used.first_free(&parts, fixed);
        if col >= CORES_MUSCULO {
            sobra.push(k as u32);
            continue;
        }
        used.mark(&parts, fixed, col);
        if colors.len() <= col {
            colors.resize_with(col + 1, Vec::new);
        }
        colors[col].push(k as u32);
    }
    (colors, sobra)
}
