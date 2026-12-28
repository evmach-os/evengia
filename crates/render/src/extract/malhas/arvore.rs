//! Desenho de uma árvore a partir do esqueleto e das partículas do gerador, sem mudar nenhuma delas.
//!
//! - **Madeira**: cada galho é um tubo contínuo; cada segmento leva as suas duas pontas (duas poses), então
//!   um galho partido some só onde partiu. O tronco alarga no pé e tem raízes.
//! - **Copa**: cartões com ramos de folhas, espalhados pelos galhos finos e por brotos que só existem no
//!   desenho. Cada cartão pertence a uma partícula de folha: ela some, ele some; ela queima, ele queima.
//! - **Distância**: os cartões têm uma ordem de saída; o shader encolhe os que saem e aumenta os que ficam, e
//!   a malha só troca por uma menor depois que os que faltam nela já sumiram.

mod arbusto;
pub(super) mod coqueiro;

use super::fnv;
use crate::extract::geometria::hash01;
use crate::scene::{Juntas, Pose, VisualMesh, VisualMeshKind, VisualVertex};
use generators::tree::{TreeVisual, tree_visual};
use generators::{GeneratedTree, TreeParams, TreeSpecies};
use glam::{Mat4, Quat, Vec3};
use sim_core::{Aabb, DetRng, Transform};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// Ordens de saída guardadas em cada nível da copa.
const CORTES: [f32; 5] = [1.0, 0.6, 0.35, 0.2, 0.1];

/// Quantos níveis, no máximo, uma árvore pode descer quando o orçamento aperta.
pub(super) const MAIS_SIMPLES: usize = CORTES.len() - 1;

/// Distâncias de troca da madeira, m. Na troca, o que muda tem menos de um pixel.
const MADEIRA: [f32; 2] = [14.0, 45.0];

/// Máximo de cartões de uma copa.
const CARTOES_MAX: usize = 16000;

/// Quanto a folha pode se afastar do galho dela, m, antes de contar como solta.
const SOLTA: f32 = 0.35;

/// Tempo que o balanço leva para acompanhar uma troca de vento, s.
const VENTO_S: f32 = 1.2;

/// Fração dos cartões que fica a esta distância. A mesma conta de `fracao_da_copa` em `arvore.wgsl`.
fn fracao_da_copa(d: f32) -> f32 {
    (10.0 / d.max(0.1)).powf(0.8).clamp(0.04, 1.0)
}

/// Nível da copa a esta distância: o menor que ainda tem todos os cartões que o shader mostra.
fn nivel_da_copa(d: f32) -> usize {
    // o shader mede até cada ramo, aqui até a caixa: a folga cobre a diferença
    let precisa = fracao_da_copa(d - 1.5) * 1.3;
    CORTES.iter().rposition(|&c| c >= precisa).unwrap_or(0)
}

fn nivel_da_madeira(d: f32) -> usize {
    MADEIRA.iter().filter(|&&m| d > m).count()
}

/// Numa mata, além disto a copa rareia mais depressa, m: são centenas de árvores por tela.
const NA_MATA: f32 = 25.0;

/// Cartões que sobram numa árvore da mata vista de muito longe.
const CARTOES_MIN: f32 = 28.0;

/// Fração dos cartões de uma árvore da mata a esta distância. A mesma conta de `fracao_na_mata` em `arvore.wgsl`.
fn fracao_na_mata(d: f32, piso: f32) -> f32 {
    let f = fracao_da_copa(d.min(NA_MATA)) * (NA_MATA / d.max(NA_MATA)).powf(1.55);
    // o piso cai pela metade de 500 m a 1 km: lá a árvore já tem poucos pixels
    f.max(piso * (500.0 / d.max(500.0)).max(0.5))
}

/// Forma de uma mata: as malhas da árvore e as mais ralas, para longe.
pub(super) struct NaMata {
    madeira: [Arc<VisualMesh>; 3],
    /// Só o tronco e as pernadas, em poucos lados.
    tronco: Arc<VisualMesh>,
    /// A copa inteira. Os cartões vêm na ordem de saída: de longe só o começo é desenhado.
    pub copa: Arc<VisualMesh>,
    pub limites: Aabb,
    /// Maior distância do tronco à ponta da copa, m.
    pub raio: f32,
    /// Menor fração dos cartões que aparece.
    pub piso: f32,
    /// Quanto um cartão pode crescer; -1 = é arbusto, que tem conta própria e abre passagem.
    pub cresce: f32,
    rareia: Option<Rareia>,
}

impl NaMata {
    /// Além disto o tronco tem menos de um pixel, m.
    const SEM_TRONCO: f32 = 380.0;

    /// Quantos índices da copa pedir a esta distância: os cartões que o shader mostra, em degraus de um oitavo.
    pub(super) fn cartoes(&self, d: f32) -> u32 {
        if let Some(r) = self.rareia {
            if d > Rareia::ATE_NA_MATA {
                return 0;
            }
            let precisa = fracao_no_arbusto(d - 0.5, r.inteiro).max(r.piso) * 1.3;
            let degrau = precisa.min(1.0).log(0.88).floor();
            let ate = 0.88f32.powf(degrau);
            let cartoes = self.copa.vertices().as_chunks::<4>().0;
            return cartoes.partition_point(|c| c[0].params[2] < ate) as u32 * 6;
        }
        let todos = self.copa.indices().len() as u32 / 6;
        // o shader mede até cada ramo, aqui até a caixa: a folga cobre a diferença
        let precisa = fracao_na_mata((d - 1.5).max(0.0), self.piso) * 1.3;
        let degrau = precisa.min(1.0).log(0.88).floor();
        let n = (todos as f32 * 0.88f32.powf(degrau)).ceil() as u32 + 1;
        n.min(todos) * 6
    }

    /// Todas as malhas, para subirem à placa antes de alguém chegar perto.
    pub(super) fn todas(&self) -> impl Iterator<Item = &Arc<VisualMesh>> {
        self.madeira.iter().chain([&self.tronco, &self.copa])
    }

    pub(super) fn tronco(&self, d: f32) -> Option<&Arc<VisualMesh>> {
        if let Some(r) = self.rareia {
            return (d < Rareia::ATE_NA_MATA * 0.5).then(|| &self.madeira[r.nivel_da_madeira(d)]);
        }
        if d > Self::SEM_TRONCO {
            None
        } else if d > UMA_LINHA {
            Some(&self.tronco)
        } else {
            Some(&self.madeira[nivel_da_madeira(d)])
        }
    }
}

/// Como um arbusto fica mais simples com a distância. A mesma tabela de `rareia` em `arvore.wgsl`. Um arbusto de
/// 1 m a 30 m tem 45 pixels de alto: na conta das árvores ele levaria até lá um terço das folhas.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rareia {
    /// Até esta distância está inteiro, m.
    inteiro: f32,
    /// Menor fração da folhagem que aparece.
    piso: f32,
}

/// Ordens de saída guardadas em cada nível de um arbusto.
const CORTES_DO_ARBUSTO: [f32; 9] = [1.0, 0.7, 0.45, 0.28, 0.17, 0.1, 0.058, 0.033, 0.02];

/// Fração da folhagem do arbusto que fica a esta distância. A mesma conta de `fracao_no_arbusto` em `arvore.wgsl`.
fn fracao_no_arbusto(d: f32, inteiro: f32) -> f32 {
    // a mesma quantidade de folhas por pixel, a qualquer distância
    (inteiro / d.max(0.1)).powi(2).clamp(0.015, 1.0)
}

impl Rareia {
    /// Numa mata, além disto o arbusto não aparece, m: tem poucos pixels, e a copa das árvores está na frente.
    const ATE_NA_MATA: f32 = 90.0;

    /// `None` = árvore.
    fn de(e: TreeSpecies) -> Option<Self> {
        let (inteiro, piso) = match e {
            // poucas frondes, e grandes: tirar muitas mudaria a silhueta
            TreeSpecies::Samambaia => (4.0, 0.4),
            TreeSpecies::Lavanda | TreeSpecies::Cotoneaster => (4.0, 0.0),
            TreeSpecies::Azaleia | TreeSpecies::Buxo | TreeSpecies::AlecrimDoCampo => (4.5, 0.0),
            TreeSpecies::Hibisco
            | TreeSpecies::Aveleira
            | TreeSpecies::Sabugueiro
            | TreeSpecies::Bambu => (7.0, 0.0),
            _ => return None,
        };
        Some(Self { inteiro, piso })
    }

    fn nivel_da_copa(self, d: f32) -> usize {
        // a caixa está sempre mais perto que o ramo: o nível nunca tem folha de menos
        let precisa = fracao_no_arbusto(d - 0.2, self.inteiro) * 1.3;
        let nivel = CORTES_DO_ARBUSTO.iter().rposition(|&c| c >= precisa);
        nivel.unwrap_or(0)
    }

    fn nivel_da_madeira(self, d: f32) -> usize {
        usize::from(d > self.inteiro) + usize::from(d > self.inteiro * 2.6)
    }

    /// Lados de um galho no nível `n`; `None` = não aparece.
    fn lados(n: usize, ordem: u32, r: f32) -> Option<u32> {
        match n {
            // mais fino que isto tem menos de um pixel
            1 if r > 0.0035 => Some(if r > 0.012 { 4 } else { 3 }),
            // haste de folha tem uma fração de pixel
            2 if ordem == 0 && r > 0.005 => Some(3),
            _ => None,
        }
    }
}

/// Além disto o tronco e os galhos são poucos pixels, m.
const UMA_LINHA: f32 = 80.0;

/// Segmento no desenho.
struct Segmento {
    ancoras: [u32; 2],
    a: Vec3,
    b: Vec3,
    /// Segmento de onde ele sai (o anterior no galho, ou o do galho pai).
    pai: Option<u32>,
    /// O seguinte no mesmo galho.
    prox: Option<u32>,
    /// Partícula que dá a cor: casca, ou a âncora onde o gerador não pôs casca.
    casca: u32,
    /// O gerador só pôs madeira de dentro neste trecho (partículas largas para o tronco): ele é desenhado
    /// com a cor da casca. A casca que sai durante o jogo é outra coisa, e mostra a madeira.
    sem_casca: bool,
    tom: Vec3,
}

impl Segmento {
    /// Multiplicador da cor da partícula que veste o trecho com a casca.
    fn tom_da_casca(&self, razao: Vec3) -> Vec3 {
        if self.sem_casca {
            self.tom * razao
        } else {
            self.tom
        }
    }
}

/// Árvore montada no repouso (coordenadas do mundo).
pub(super) struct Arvore {
    madeira: [Arc<VisualMesh>; 3],
    copa: Vec<Arc<VisualMesh>>,
    /// Tronco e pernadas grossas em poucos lados, para a mata ao longe.
    vara: Arc<VisualMesh>,
    segmentos: Vec<Segmento>,
    /// Partícula de folha, segmento que a leva e multiplicador da cor.
    folhas: Vec<(u32, u32, Vec3)>,
    /// Nomes dos materiais da casca e da madeira de dentro.
    materiais: [String; 2],
    pub repouso: Vec<Vec3>,
    /// Espaçamento das partículas, m; também a menor distância entre âncoras que diz a direção de um segmento.
    pub passo: f32,
    limites: Aabb,
    /// Galhos de poucos centímetros: a diferença de uma partícula não conta como galho partido.
    miudo: bool,
    /// `None` = a curva das árvores.
    rareia: Option<Rareia>,
}

/// O que a copa e a casca têm de próprio em cada espécie.
struct Jeito {
    camada: u32,
    /// Alargamento do pé.
    pe: f32,
    /// Multiplicadores da cor do material padrão: casca embaixo, em cima, galho fino e folha.
    casca: [Vec3; 3],
    folha: Vec3,
    cartao: f32,
    /// Arco dos galhos entre as juntas, fração do comprimento do trecho.
    arco: f32,
}

fn jeito(e: TreeSpecies) -> Jeito {
    let v = Vec3::new;
    match e {
        TreeSpecies::Carvalho => Jeito {
            camada: 0,
            pe: 0.6,
            casca: [v(2.1, 2.7, 3.7), v(2.0, 2.6, 3.5), v(1.5, 1.9, 2.4)],
            folha: v(1.35, 0.46, 0.9),
            cartao: 0.36,
            arco: 0.05,
        },
        TreeSpecies::Pinheiro => Jeito {
            camada: 1,
            pe: 0.4,
            casca: [v(1.9, 2.1, 2.4), v(3.0, 2.7, 2.5), v(2.1, 2.1, 2.1)],
            folha: v(1.45, 0.52, 1.6),
            cartao: 0.33,
            arco: 0.03,
        },
        // o coqueiro não passa por aqui: tem montagem própria
        TreeSpecies::Betula | TreeSpecies::Coqueiro => Jeito {
            camada: 2,
            pe: 0.35,
            casca: [v(6.2, 10.4, 18.0), v(6.4, 10.8, 18.8), v(1.6, 1.6, 2.1)],
            folha: v(1.65, 0.72, 1.3),
            cartao: 0.25,
            arco: 0.1,
        },
        e => arbusto::jeito(e),
    }
}

/// Camada de flor, fruto ou fronde seca. A mesma `e_flor` de `arvore.wgsl`.
fn e_flor(camada: f32) -> bool {
    use crate::gpu::arvores::{CAMADA_ARBUSTOS, arbustos::POR_ESPECIE};
    (camada as u32)
        .checked_sub(CAMADA_ARBUSTOS)
        .is_some_and(|k| k % POR_ESPECIE == POR_ESPECIE - 1)
}

/// Malha em montagem.
#[derive(Default)]
struct Massa {
    v: Vec<VisualVertex>,
    j: Vec<Juntas>,
    t: Vec<u32>,
}

impl Massa {
    fn pronta(self, kind: VisualMeshKind) -> Arc<VisualMesh> {
        Arc::new(VisualMesh::nova(kind, self.v, self.j, self.t))
    }
}

/// Grade para achar a partícula mais perto.
struct Perto<'a> {
    cel: f32,
    grade: BTreeMap<[i32; 3], Vec<u32>>,
    pos: &'a [Vec3],
}

impl<'a> Perto<'a> {
    fn nova(pos: &'a [Vec3], quais: impl Iterator<Item = u32>, cel: f32) -> Self {
        let mut grade: BTreeMap<[i32; 3], Vec<u32>> = BTreeMap::new();
        for k in quais {
            let c = (pos[k as usize] / cel).floor().as_ivec3().to_array();
            grade.entry(c).or_default().push(k);
        }
        Self { cel, grade, pos }
    }

    /// A mais perto até `raio` células.
    fn achar(&self, p: Vec3, raio: i32) -> Option<u32> {
        let c = (p / self.cel).floor().as_ivec3();
        let mut melhor: Option<(f32, u32)> = None;
        for r in 0..=raio {
            if melhor.is_some_and(|m| m.0.sqrt() <= (r - 1) as f32 * self.cel) {
                break;
            }
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                            continue;
                        }
                        let chave = [c.x + dx, c.y + dy, c.z + dz];
                        for &k in self.grade.get(&chave).into_iter().flatten() {
                            let d = self.pos[k as usize].distance_squared(p);
                            if melhor.is_none_or(|m| (d, k) < m) {
                                melhor = Some((d, k));
                            }
                        }
                    }
                }
            }
        }
        melhor.map(|m| m.1)
    }
}

fn perpendicular(d: Vec3) -> Vec3 {
    let h = if d.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    d.cross(h).normalize_or(Vec3::X)
}

/// Tubo de um galho: pontos, raios e o que muda de galho para galho.
struct Tubo<'a> {
    pontos: &'a [Vec3],
    raios: &'a [f32],
    /// Segmento de cada trecho.
    segs: &'a [u32],
    tronco: bool,
    pe: f32,
    /// Quanto o meio de cada trecho arqueia, fração do comprimento.
    arco: f32,
    camada: u32,
    semente: u32,
    lados: u32,
    aneis: u32,
    chao: f32,
    alto: f32,
    /// Haste fina ou verde: sem o musgo que o tronco tem no pé.
    limpa: bool,
    /// Caule de arbusto.
    arbusto: bool,
}

/// Quanto o ponto a esta altura balança ([`arvore.wgsl`], `balanco`).
fn quanto_balanca(h: f32, alto: f32) -> f32 {
    h.max(0.0).powf(1.5) / alto.max(0.5).sqrt()
}

impl Tubo<'_> {
    /// Raio na direção `ang`, a `s` metros do começo, onde o raio liso é `r`.
    fn raio(&self, ang: f32, s: f32, r: f32) -> f32 {
        let r0 = self.raios[0].max(0.004);
        if self.tronco {
            let h = s.max(0.0);
            let fase = hash01(self.semente, 3) * TAU;
            // quinas que nascem no tronco, engrossam até o chão e seguem para dentro dele: a raiz é o
            // próprio tronco que se abre, cada uma de um tamanho
            let raiz = (0.5 + 0.5 * (ang * 5.0 + fase + 0.9 * (ang * 2.0 + fase).sin()).cos())
                .powi(2)
                * (0.7 + 0.45 * (ang + fase * 1.7).sin());
            let ondas =
                0.035 * (ang * 3.0 + s * 1.7 + fase).sin() + 0.025 * (ang * 7.0 - s * 2.9).sin();
            r * (1.0
                + ondas
                + self.pe * (-h / (2.4 * r0)).exp()
                + 2.3 * self.pe * raiz * (-h / (1.1 * r0)).exp()
                + 0.5 * self.pe * raiz * (-h / (4.0 * r0)).exp())
        } else {
            // colar onde sai do galho pai
            r * (1.0 + 0.55 * (-(s - 1.4 * r0).max(0.0) / (1.6 * r0)).exp())
        }
    }

    fn montar(&self, m: &mut Massa) {
        let n = self.segs.len();
        let p = self.pontos;
        let tang = |i: usize| -> Vec3 {
            let a = p[i.saturating_sub(1)];
            let b = p[(i + 1).min(n)];
            (b - a).normalize_or(Vec3::Y)
        };
        let r0 = self.raios[0].max(0.004);
        let voltas = (TAU * r0 / 0.32).round().max(1.0);
        let ladrilho = TAU * r0 / voltas;
        let mut u = perpendicular(tang(0));
        let mut s0 = 0.0;
        for i in 0..n {
            let (a, b) = (p[i], p[i + 1]);
            let l = a.distance(b);
            let (ta, tb) = (tang(i) * l, tang(i + 1) * l);
            let mut ts: Vec<f32> = (0..=self.aneis)
                .map(|k| k as f32 / self.aneis as f32)
                .collect();
            if self.tronco && i == 0 {
                // enterra um palmo e refina onde o pé alarga
                let mut pe: Vec<f32> = [-1.2, 0.0, 0.3, 0.65, 1.1, 1.7, 2.5, 3.5, 5.0]
                    .iter()
                    .map(|k| k * r0 / l)
                    .filter(|t| *t < 0.9)
                    .collect();
                let fim = pe.last().copied().unwrap_or(0.0);
                pe.extend(ts.iter().copied().filter(|t| *t > fim + 0.05));
                ts = pe;
            }
            // entre as juntas o galho faz um arco, para cima e para um lado; nas juntas ele não sai do lugar
            let acaso = self.segs[i].wrapping_mul(0x9E37);
            let lado = (b - a).cross(Vec3::Y).normalize_or(Vec3::X);
            let arco = (Vec3::Y * (0.35 + 0.65 * hash01(acaso, 5))
                + lado * (hash01(acaso, 6) * 2.4 - 1.2))
                * (self.arco * l);
            let base = m.v.len() as u32;
            for &t in &ts {
                // Hermite; abaixo do pé, reto
                let (c, d) = if t < 0.0 {
                    (a + ta * t, ta)
                } else {
                    let (t2, t3) = (t * t, t * t * t);
                    (
                        a * (2.0 * t3 - 3.0 * t2 + 1.0)
                            + ta * (t3 - 2.0 * t2 + t)
                            + b * (3.0 * t2 - 2.0 * t3)
                            + tb * (t3 - t2),
                        a * (6.0 * t2 - 6.0 * t)
                            + ta * (3.0 * t2 - 4.0 * t + 1.0)
                            + b * (6.0 * t - 6.0 * t2)
                            + tb * (3.0 * t2 - 2.0 * t),
                    )
                };
                let onda = (PI * t.clamp(0.0, 1.0)).sin();
                let c = c + arco * (onda * onda);
                let d = d + arco * (PI * (TAU * t.clamp(0.0, 1.0)).sin());
                let d = d.normalize_or(Vec3::Y);
                u = (u - d * d.dot(u)).normalize_or(perpendicular(d));
                let w = d.cross(u);
                let s = s0 + t * l;
                let r = self.raios[i] + (self.raios[i + 1] - self.raios[i]) * t.max(0.0);
                let q = t.clamp(0.0, 1.0);
                let j = Juntas::novas(
                    [self.segs[i] as u16 * 2, self.segs[i] as u16 * 2 + 1, 0, 0],
                    [1.0 - q, q, 0.0, 0.0],
                );
                for k in 0..=self.lados {
                    let ang = TAU * (k % self.lados) as f32 / self.lados as f32;
                    let fora = u * ang.cos() + w * ang.sin();
                    let raio = self.raio(ang, s, r);
                    let da = (self.raio(ang + 0.05, s, r) - self.raio(ang - 0.05, s, r)) / 0.1;
                    let ds = (self.raio(ang, s + 0.01, r) - self.raio(ang, s - 0.01, r)) / 0.02;
                    let volta = w * ang.cos() - u * ang.sin();
                    let normal = fora - volta * (da / raio.max(1e-4)) - d * ds;
                    let pos = c + fora * raio;
                    let sobre_o_pe = pos.y - self.chao;
                    let sem_musgo = if self.limpa && sobre_o_pe > 0.02 {
                        10.0
                    } else {
                        0.0
                    };
                    m.v.push(VisualVertex {
                        position: pos.to_array(),
                        normal: normal.normalize_or(fora).to_array(),
                        local: [
                            voltas * k as f32 / self.lados as f32,
                            s / ladrilho,
                            quanto_balanca(pos.y - self.chao, self.alto),
                        ],
                        color: [1.0, 1.0, 1.0, sobre_o_pe + sem_musgo],
                        params: [
                            1.0,
                            f32::from(u8::from(self.arbusto)),
                            0.0,
                            self.camada as f32,
                        ],
                        state: [0.0; 2],
                    });
                    m.j.push(j);
                }
            }
            let l1 = self.lados + 1;
            for a in 0..ts.len() as u32 - 1 {
                for k in 0..self.lados {
                    let q = base + a * l1 + k;
                    m.t.extend([q, q + l1, q + l1 + 1, q, q + l1 + 1, q + 1]);
                }
            }
            s0 += l;
        }
    }
}

/// Um galho: segmentos na ordem.
struct Galho {
    ordem: u32,
    segs: Vec<u32>,
    pontos: Vec<Vec3>,
    raios: Vec<f32>,
}

fn galhos_de(vis: &TreeVisual, xf: &Transform, escala: f32) -> Vec<Galho> {
    let mut por: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    // duas poses por segmento cabem no índice de 16 bits
    for (k, s) in vis.segments.iter().take(32_000).enumerate() {
        por.entry(s.branch).or_default().push(k as u32);
    }
    por.into_values()
        .map(|segs| {
            let s = |k: u32| &vis.segments[k as usize];
            let mut pontos = vec![xf.apply(s(segs[0]).a)];
            let mut raios = vec![s(segs[0]).ra * escala];
            for &k in &segs {
                pontos.push(xf.apply(s(k).b));
                raios.push(s(k).rb * escala);
            }
            Galho {
                ordem: s(segs[0]).order,
                segs,
                pontos,
                raios,
            }
        })
        .collect()
}

/// Lados e anéis por segmento de um galho de raio `r` no nível `n`; `None` = não aparece.
fn detalhe(n: usize, ordem: u32, r: f32, muitos: bool) -> Option<(u32, u32)> {
    let lados = match (n, r) {
        (0, r) if r > 0.08 => 30,
        (0, r) if r > 0.03 => 14,
        (0, r) if r > 0.012 => 8,
        (0, _) => 5,
        (1, r) if r > 0.08 => 11,
        (1, r) if r > 0.03 => 8,
        (1, r) if r > 0.012 => 5,
        (1, _) => 3,
        (_, r) if r > 0.08 => 7,
        (_, r) if r > 0.012 => 4,
        _ if ordem <= 1 => 3,
        _ => return None,
    };
    let aneis = match (n, ordem) {
        _ if muitos && ordem > 1 => 1,
        (0, 0) => 4,
        (0, 1) => 4,
        (0, _) => 3,
        (1, 0) => 2,
        _ => 1,
    };
    Some((lados, aneis))
}

/// Broto: ramo só do desenho, com cartões ao longo dele.
struct Broto {
    pe: Vec3,
    dir: Vec3,
    comp: f32,
    seg: u32,
    /// Partícula de folha dona, na lista de folhas.
    folha: u32,
}

/// Sorteio do desenho: cada lugar tem a sua árvore, mesmo com a mesma semente.
fn semente_de(seed: u64, pe: Vec3) -> u64 {
    let mut semente = 0xcbf2_9ce4_8422_2325u64;
    for v in [seed, pe.x.to_bits().into(), pe.z.to_bits().into()] {
        fnv(&mut semente, v);
    }
    semente
}

/// Multiplicador da cor da copa: nenhuma árvore tem o verde da vizinha.
fn tom_da_copa(semente: u64) -> Vec3 {
    let h = |k| hash01(semente as u32, k) - 0.5;
    Vec3::new(1.0 + 0.3 * h(1), 1.0 + 0.16 * h(2), 1.0 + 0.2 * h(3)) * (1.0 + 0.16 * h(4))
}

/// Monta a árvore de uma definição.
pub(super) fn montar(t: &GeneratedTree, p: &TreeParams, xf: &Transform) -> Option<Arvore> {
    montar_com(t, p, xf, true).map(|a| a.0)
}

/// `desviar` = as folhas dos arbustos dão lugar às flores. Devolve também as tiras da copa deles.
fn montar_com(
    t: &GeneratedTree,
    p: &TreeParams,
    xf: &Transform,
    desviar: bool,
) -> Option<(Arvore, Vec<arbusto::Tira>)> {
    crate::gpu::arvores::preparar_especies(&[p.especie]);
    let vis = tree_visual(t, p);
    if vis.segments.is_empty() {
        return None;
    }
    let escala = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
    let repouso: Vec<Vec3> = t.asset.particles.iter().map(|q| xf.apply(q.pos)).collect();
    let passo = t.spacing * escala;
    let jeito = jeito(p.especie);
    let semente = semente_de(p.seed, xf.translation);
    let mut galhos = galhos_de(&vis, xf, escala);
    let e_arbusto = p.especie.arbusto();
    let rareia = Rareia::de(p.especie);
    let tronco = galhos.first()?;
    let chao = tronco.pontos[0].y;
    let topo = galhos
        .iter()
        .flat_map(|g| &g.pontos)
        .fold(chao, |m, q| m.max(q.y));
    let alto = (topo - chao).max(0.3);
    let raio_do_tronco = tronco.raios[0];
    if e_arbusto {
        arbusto::enterrar(&mut galhos);
    }

    // ---- segmentos: de onde saem, casca que dá a cor
    let nome_casca = p.material_casca.as_deref().unwrap_or("casca");
    let i_casca = t.asset.materials.iter().position(|m| m == nome_casca);
    let cascas = Perto::nova(
        &repouso,
        (0..repouso.len() as u32)
            .filter(|&k| Some(t.asset.particles[k as usize].material as usize) == i_casca),
        passo * 2.0,
    );
    let total = vis.segments.len().min(32_000);
    let mut segmentos: Vec<Option<Segmento>> = (0..total).map(|_| None).collect();
    // onde cada segmento termina, para achar o pai de cada galho
    let mut fins: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    let chave = |q: Vec3| q.to_array().map(f32::to_bits);
    for (k, s) in vis.segments.iter().take(total).enumerate() {
        fins.entry(chave(s.b)).or_insert(k as u32);
    }
    for g in &galhos {
        for (n, &k) in g.segs.iter().enumerate() {
            let s = &vis.segments[k as usize];
            let (a, b) = (g.pontos[n], g.pontos[n + 1]);
            let pai = if n > 0 {
                Some(g.segs[n - 1])
            } else {
                fins.get(&chave(s.a)).copied().filter(|&q| q < k)
            };
            let sobe = (((a.y + b.y) * 0.5 - chao) / alto).clamp(0.0, 1.0);
            let r = (g.raios[n] + g.raios[n + 1]) * 0.5;
            let grosso = ((r - 0.008) / 0.012).clamp(0.0, 1.0);
            // a casca do próprio trecho, e não a do galho vizinho
            let meio = (a + b) * 0.5;
            let casca = cascas
                .achar(meio, 4)
                .filter(|&k| repouso[k as usize].distance(meio) <= r + passo * 1.5);
            let da_ancora = Some(t.asset.particles[s.anchor_a as usize].material as usize);
            let tom = if p.material_casca.is_none() {
                let [baixo, cima, fino] = jeito.casca;
                fino.lerp(baixo.lerp(cima, (sobe * 1.6 - 0.4).clamp(0.0, 1.0)), grosso)
            } else {
                Vec3::ONE
            };
            segmentos[k as usize] = Some(Segmento {
                ancoras: [s.anchor_a, s.anchor_b],
                a,
                b,
                pai,
                prox: g.segs.get(n + 1).copied(),
                casca: casca.unwrap_or(s.anchor_a),
                sem_casca: casca.is_none() && da_ancora != i_casca,
                tom,
            });
        }
    }
    let segmentos: Vec<Segmento> = segmentos.into_iter().collect::<Option<_>>()?;

    // ---- copa
    // o cartão leva o índice da folha em 16 bits; árvore maior usa as primeiras
    let vagas = usize::from(u16::MAX) - total * 2;
    let ids: Vec<u32> = vis.leaves.iter().copied().take(vagas).collect();
    let mut folhas = Vec::new();
    let mut brotos = Vec::new();
    let mut cartoes = Vec::new();
    let mut tiras = Vec::new();
    let mut extras = Vec::new();
    if !ids.is_empty() {
        let nas = Perto::nova(&repouso, ids.iter().copied(), passo * 3.0);
        let indice: BTreeMap<u32, u32> = ids
            .iter()
            .enumerate()
            .map(|(n, &k)| (k, n as u32))
            .collect();
        let meios: Vec<Vec3> = segmentos.iter().map(|s| (s.a + s.b) * 0.5).collect();
        let perto_seg = Perto::nova(&meios, 0..total as u32, (0.4 * escala).max(passo * 2.0));
        let tom_arvore = tom_da_copa(semente);
        let cor = if p.material_folha.is_none() {
            jeito.folha
        } else {
            Vec3::ONE
        } * tom_arvore;
        folhas.extend(ids.iter().map(|&k| {
            let s = perto_seg.achar(repouso[k as usize], 6).unwrap_or(0);
            (k, s, cor)
        }));
        let dona = |q: Vec3| nas.achar(q, 12).and_then(|k| indice.get(&k).copied());
        let mut g = DetRng::new(semente ^ 0xC09A);
        if e_arbusto {
            tiras = arbusto::copa(p, &galhos, (chao, alto), &mut g, dona, desviar);
            extras = arbusto::aneis(p.especie, &galhos);
        } else {
            brotar(
                p.especie,
                &galhos,
                &segmentos,
                (chao, alto),
                &mut g,
                dona,
                &mut brotos,
            );
            if p.especie == TreeSpecies::Carvalho && alto < ALTO_DO_NOVO {
                extras = erguer(&galhos, (chao, alto), &mut g, dona, &mut brotos);
            }
            cartoes = encartar(
                p.especie,
                &jeito,
                &mut brotos,
                &repouso,
                &folhas,
                (chao, alto),
                &mut g,
            );
        }
    }
    let copa = if !tiras.is_empty() {
        let piso = rareia.map_or(0.0, |r| r.piso * 1.3);
        CORTES_DO_ARBUSTO
            .iter()
            .enumerate()
            .map(|(n, &corte)| arbusto::malha(&tiras, corte.max(piso), n, total as u32 * 2))
            .collect()
    } else if cartoes.is_empty() {
        Vec::new()
    } else {
        CORTES
            .iter()
            .map(|&corte| malha_da_copa(&cartoes, corte, total as u32 * 2))
            .collect()
    };

    let limpa = jeito.camada == crate::gpu::arvores::CAMADA_LISA;
    // ---- madeira
    let muitos = total > 4000;
    let madeira = std::array::from_fn(|n| {
        let mut m = Massa::default();
        for g in galhos.iter().chain(&extras) {
            let base = detalhe(if e_arbusto { 0 } else { n }, g.ordem, g.raios[0], muitos);
            let Some((lados, aneis)) = base else {
                continue;
            };
            // galho de poucos centímetros não precisa de arco
            let aneis = if e_arbusto && g.ordem > 1 { 1 } else { aneis };
            let (lados, aneis) = match rareia {
                Some(_) if n > 0 => match Rareia::lados(n, g.ordem, g.raios[0]) {
                    Some(l) => (l, 1),
                    None => continue,
                },
                _ => (lados, aneis),
            };
            Tubo {
                pontos: &g.pontos,
                raios: &g.raios,
                segs: &g.segs[..arbusto::trechos_com_haste(p.especie, g.segs.len())],
                tronco: g.ordem == 0 && !e_arbusto,
                arco: if g.ordem == 0 { 0.0 } else { jeito.arco },
                pe: jeito.pe,
                camada: jeito.camada,
                semente: semente as u32,
                lados,
                aneis,
                chao,
                alto,
                limpa,
                arbusto: e_arbusto,
            }
            .montar(&mut m);
        }
        if n == 0 {
            // a haste dos brotos
            for b in &brotos {
                let pontos = [b.pe, b.pe + b.dir * b.comp];
                Tubo {
                    pontos: &pontos,
                    raios: &(if p.especie == TreeSpecies::Betula {
                        [0.0024 * escala.max(0.5), 0.0009]
                    } else {
                        [0.0045 * escala.max(0.5), 0.0015]
                    }),
                    segs: &[b.seg],
                    tronco: false,
                    arco: 0.0,
                    pe: 0.0,
                    camada: jeito.camada,
                    semente: 0,
                    lados: 3,
                    aneis: 1,
                    chao,
                    alto,
                    limpa,
                    arbusto: e_arbusto,
                }
                .montar(&mut m);
            }
        }
        m.pronta(VisualMeshKind::Tronco)
    });
    let mut vara = Massa::default();
    let grosso = raio_do_tronco * 0.3;
    // os anéis do bambu somem de longe
    let nos = |g: &&Galho| !(e_arbusto && g.ordem > 1);
    for g in (galhos.iter().chain(&extras))
        .filter(nos)
        .filter(|g| g.ordem == 0 || g.raios[0] > grosso)
    {
        Tubo {
            pontos: &g.pontos,
            raios: &g.raios,
            segs: &g.segs,
            tronco: false,
            arco: 0.0,
            pe: 0.0,
            camada: jeito.camada,
            semente: 0,
            lados: 3,
            aneis: 1,
            chao,
            alto,
            limpa,
            arbusto: e_arbusto,
        }
        .montar(&mut vara);
    }
    let vara = vara.pronta(VisualMeshKind::Tronco);
    let mut limites = Aabb::EMPTY;
    for m in std::iter::once(&madeira[0]).chain(copa.first()) {
        if let Some(b) = m.limites() {
            limites.grow(b.min);
            limites.grow(b.max);
        }
    }
    let arvore = Arvore {
        madeira,
        copa,
        vara,
        segmentos,
        folhas,
        materiais: [
            nome_casca.into(),
            (p.material_cerne.as_deref())
                .unwrap_or(p.especie.default_wood())
                .into(),
        ],
        repouso,
        passo,
        limites,
        miudo: e_arbusto,
        rareia,
    };
    Some((arvore, tiras))
}

/// Carvalho até esta altura, m, ganha o líder desenhado.
const ALTO_DO_NOVO: f32 = 8.0;

/// Carvalho novo: o tronco simulado acaba numa forquilha em V, e a copa sai em forma de coração. Só no
/// desenho, um líder segue o tronco acima dos galhos e uns ramos saem dele e do tronco em alturas
/// diferentes. Tudo preso ao último segmento do tronco: tomba e some com ele.
fn erguer(
    galhos: &[Galho],
    (chao, alto): (f32, f32),
    g: &mut DetRng,
    dona: impl Fn(Vec3) -> Option<u32>,
    brotos: &mut Vec<Broto>,
) -> Vec<Galho> {
    let tronco = &galhos[0];
    let (Some(&seg), Some(&forca)) = (tronco.segs.last(), tronco.pontos.last()) else {
        return Vec::new();
    };
    let r0 = tronco.raios.last().copied().unwrap_or(0.02);
    // o líder se inclina para o lado com menos galho
    let mut pende = Vec3::ZERO;
    for q in galhos.iter().filter(|q| q.ordem == 1) {
        let d = q.pontos[q.pontos.len() - 1] - q.pontos[0];
        pende -= Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
    }
    let pende = pende.clamp_length_max(1.0) * 0.16;
    let sobe = (chao + alto * 1.1 - forca.y).max(alto * 0.25);
    let s = g.range_f32(-0.07, 0.07) * sobe;
    let ponto = |t: f32| {
        forca
            + Vec3::Y * (sobe * t)
            + pende * (sobe * t)
            + Vec3::new(s, 0.0, -s * 0.7) * (t * TAU).sin()
    };
    let ramo = |pontos: Vec<Vec3>, r: f32| {
        let n = pontos.len() - 1;
        Galho {
            ordem: 1,
            segs: vec![seg; n],
            raios: (0..=n)
                .map(|k| r * (1.0 - 0.85 * k as f32 / n as f32))
                .collect(),
            pontos,
        }
    };
    let mut out = vec![ramo(
        (0..=5).map(|k| ponto(k as f32 / 5.0)).collect(),
        r0 * 0.62,
    )];
    let mut volta = g.range_f32(0.0, TAU);
    let mut lateral = |pe: Vec3, comp: f32, ergue: f32, r: f32, g: &mut DetRng| {
        volta += 2.399_963 + g.range_f32(-0.4, 0.4);
        let d = Vec3::new(volta.cos(), ergue, volta.sin()).normalize();
        let vira = Vec3::new(-d.z, 0.35, d.x) * g.range_f32(-0.2, 0.25);
        ramo(
            [0.0, 0.35, 0.7, 1.0]
                .iter()
                .map(|&t| pe + (d + vira * t) * (comp * t))
                .collect(),
            r,
        )
    };
    for t in [0.18, 0.34, 0.5, 0.64, 0.78] {
        let t = t + g.range_f32(-0.05, 0.05);
        let comp = sobe * g.range_f32(0.32, 0.52) * (1.15 - 0.75 * t);
        out.push(lateral(ponto(t), comp, 0.55, r0 * 0.26, g));
    }
    // abaixo da forquilha, em duas alturas
    let pe = tronco.pontos[0];
    for t in [0.72, 0.88] {
        let base = pe + (forca - pe) * (t + g.range_f32(-0.04, 0.04));
        let comp = sobe * g.range_f32(0.3, 0.42);
        out.push(lateral(base, comp, 0.4, r0 * 0.24, g));
    }
    let porte = (alto / 5.0).sqrt().clamp(0.25, 1.4);
    for b in &out {
        let n = b.pontos.len() - 1;
        for k in 0..n {
            let (a, c) = (b.pontos[k], b.pontos[k + 1]);
            let d = (c - a).normalize_or(Vec3::Y);
            let (u, w) = (perpendicular(d), d.cross(perpendicular(d)));
            for _ in 0..(a.distance(c) * 13.0 / porte + g.next_f32()) as u32 {
                let q = a + (c - a) * g.next_f32();
                let v = g.range_f32(0.0, TAU);
                let dir = d * 0.6 + u * v.cos() + w * v.sin() + Vec3::Y * 0.3;
                if let Some(folha) = dona(q) {
                    brotos.push(Broto {
                        pe: q,
                        dir: dir.normalize_or(d),
                        comp: g.range_f32(0.2, 0.42) * porte,
                        seg,
                        folha,
                    });
                }
            }
        }
    }
    out
}

/// Espalha brotos pelos galhos finos e pelo tronco dentro da copa.
fn brotar(
    especie: TreeSpecies,
    galhos: &[Galho],
    segmentos: &[Segmento],
    (chao, alto): (f32, f32),
    g: &mut DetRng,
    dona: impl Fn(Vec3) -> Option<u32>,
    brotos: &mut Vec<Broto>,
) {
    let eixo = galhos[0].pontos[0];
    // alcance da copa por altura, pelas pontas dos galhos
    let mut alcance = [0.0f32; 12];
    let mut base = f32::INFINITY;
    for q in galhos
        .iter()
        .filter(|g| g.ordem > 0)
        .flat_map(|g| &g.pontos[1..])
    {
        let n = (((q.y - chao) / alto * 12.0) as usize).min(11);
        alcance[n] = alcance[n].max(Vec3::new(q.x - eixo.x, 0.0, q.z - eixo.z).length());
        base = base.min(q.y);
    }
    let densidade = match especie {
        TreeSpecies::Carvalho => 13.0,
        TreeSpecies::Pinheiro => 21.0,
        _ => 12.0,
    };
    // galho comprido de árvore adulta: brotos maiores, não mais brotos
    let porte = (alto / 5.0).sqrt().clamp(0.25, 1.4);
    let mut volta = 0.0f32;
    for b in galhos {
        let comp: f32 = b.segs.len() as f32;
        // uns galhos vingam mais que os outros: a silhueta sai com pontas e vãos, não lisa
        let vigor = if b.ordem == 0 {
            1.0
        } else {
            g.range_f32(0.55, 1.4)
        };
        for (n, &k) in b.segs.iter().enumerate() {
            let s = &segmentos[k as usize];
            let l = s.a.distance(s.b);
            let d = (s.b - s.a).normalize_or(Vec3::Y);
            let nivel = ((((s.a.y + s.b.y) * 0.5 - chao) / alto * 12.0) as usize).min(11);
            // o tronco só brota dentro da copa; o começo da pernada fica nu
            let (peso, porte) = if b.ordem == 0 {
                if s.b.y < base + 0.05 {
                    continue;
                }
                let perto = alcance[nivel].max(alcance[(nivel + 1).min(11)]).max(0.12);
                (0.75, (perto * 0.9).clamp(0.15, 0.9 * porte) / 0.42)
            } else if b.ordem == 1 && (n as f32) < comp * 0.25 && b.raios[0] > 0.03 {
                continue;
            } else {
                (1.0, porte)
            };
            let quantos = l * densidade * peso * vigor / porte.max(0.4) + g.next_f32();
            for _ in 0..quantos as u32 {
                let t = g.next_f32();
                let pe = s.a + (s.b - s.a) * t;
                let ao_longo = (n as f32 + t) / comp;
                volta += 2.399_963 + g.range_f32(-0.5, 0.5);
                let u = perpendicular(d);
                let w = d.cross(u);
                let fora = u * volta.cos() + w * volta.sin();
                let (dir, comp) = match especie {
                    TreeSpecies::Carvalho => {
                        (d * 0.55 + fora + Vec3::Y * 0.35, g.range_f32(0.22, 0.5))
                    }
                    TreeSpecies::Pinheiro => {
                        if b.ordem == 0 {
                            let h = Vec3::new(volta.cos(), 0.15, volta.sin());
                            (h, g.range_f32(0.3, 0.45))
                        } else {
                            // para os lados, no plano do galho, e mais curtos na ponta
                            let lado =
                                d.cross(Vec3::Y).normalize_or(Vec3::X) * volta.cos().signum();
                            (
                                d * 0.8
                                    + lado * g.range_f32(0.6, 1.0)
                                    + Vec3::Y * g.range_f32(0.0, 0.3),
                                g.range_f32(0.26, 0.46) * (1.15 - 0.6 * ao_longo),
                            )
                        }
                    }
                    _ => (
                        // raminhos finos e compridos que pendem
                        d * 0.3 + fora * 0.45 - Vec3::Y * g.range_f32(0.6, 1.4),
                        g.range_f32(0.28, 0.62),
                    ),
                };
                // um ou outro passa da copa
                let sobra = if especie != TreeSpecies::Pinheiro && g.next_f32() < 0.12 {
                    1.8
                } else {
                    vigor.sqrt()
                };
                if let Some(folha) = dona(pe) {
                    brotos.push(Broto {
                        pe,
                        dir: dir.normalize_or(d),
                        comp: comp * porte * sobra,
                        seg: k,
                        folha,
                    });
                }
            }
        }
        // a ponta do galho termina em ramo, não em vara
        let (Some(&k), Some(&fim)) = (b.segs.last(), b.pontos.last()) else {
            continue;
        };
        let d = (fim - b.pontos[b.pontos.len() - 2]).normalize_or(Vec3::Y);
        for _ in 0..2 {
            let vira = Vec3::new(g.normal(), g.normal(), g.normal()) * 0.22;
            if let Some(folha) = dona(fim) {
                brotos.push(Broto {
                    pe: fim - d * 0.02,
                    dir: (d + vira).normalize_or(d),
                    comp: g.range_f32(0.22, 0.38) * porte,
                    seg: k,
                    folha,
                });
            }
        }
    }
}

/// Cartão pronto: pé, eixos, normal da copa nos quatro cantos e aparência.
struct Cartao {
    pe: Vec3,
    sobe: Vec3,
    lado: Vec3,
    normais: [Vec3; 4],
    tom: Vec3,
    camada: u32,
    folha: u32,
    ordem: f32,
    balanca: f32,
}

fn encartar(
    especie: TreeSpecies,
    j: &Jeito,
    brotos: &mut Vec<Broto>,
    repouso: &[Vec3],
    folhas: &[(u32, u32, Vec3)],
    (chao, alto): (f32, f32),
    g: &mut DetRng,
) -> Vec<Cartao> {
    if brotos.is_empty() {
        return Vec::new();
    }
    // mais brotos que o teto: ficam alguns, com cartões maiores
    // a bétula deixa passar o céu
    let por_broto = if especie == TreeSpecies::Betula {
        3usize
    } else {
        4
    };
    let teto = CARTOES_MAX / por_broto;
    let cresce = (brotos.len() as f32 / teto as f32).max(1.0).sqrt();
    if brotos.len() > teto {
        for k in 0..teto {
            let n = (brotos.len() - k) as u32;
            let q = k + g.below(n) as usize;
            brotos.swap(k, q);
        }
        brotos.truncate(teto);
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for b in brotos.iter() {
        let p = b.pe + b.dir * b.comp;
        (lo, hi) = (lo.min(p), hi.max(p));
    }
    let centro = (lo + hi) * 0.5;
    let meia = ((hi - lo) * 0.5).max(Vec3::splat(0.15));
    // a folha da árvore grande não é maior: só o ramo cresce um pouco
    let porte = (alto / 5.0).sqrt().clamp(0.3, 1.1);
    let mut out = Vec::with_capacity(brotos.len() * por_broto);
    for b in brotos.iter() {
        let lado0 = perpendicular(b.dir);
        for k in 0..por_broto {
            let t = (k as f32 + g.range_f32(0.1, 0.7)) / por_broto as f32;
            let vira = Vec3::new(g.normal(), g.normal(), g.normal());
            let (sobe, normal) = match especie {
                TreeSpecies::Carvalho => {
                    let s = (b.dir * 0.9 + vira * 0.5).normalize_or(b.dir);
                    // a folha se deita para a luz
                    (
                        s,
                        Vec3::Y * 0.7 + Vec3::new(g.normal(), g.normal(), g.normal()) * 0.6,
                    )
                }
                TreeSpecies::Pinheiro => {
                    let s = (b.dir + vira * 0.22).normalize_or(b.dir);
                    let q = Quat::from_axis_angle(s, k as f32 * 1.2 + g.range_f32(-0.4, 0.4));
                    (s, q * lado0)
                }
                _ => {
                    let s = (b.dir * 0.6 - Vec3::Y * 0.6 + vira * 0.3).normalize_or(-Vec3::Y);
                    (s, Vec3::new(g.normal(), 0.25, g.normal()))
                }
            };
            let lado = sobe.cross(normal).normalize_or(perpendicular(sobe));
            let tam = j.cartao * porte * cresce * g.range_f32(0.75, 1.2);
            let pe = b.pe + b.dir * (b.comp * t);
            let copa = |q: Vec3| {
                let d = (q - centro) / meia;
                let r = d.length().min(1.3);
                ((d / meia).normalize_or(Vec3::Y) * r.min(1.0) + Vec3::Y * 0.3)
                    .normalize_or(Vec3::Y)
            };
            let cantos = [
                pe - lado * (tam * 0.5),
                pe + lado * (tam * 0.5),
                pe + lado * (tam * 0.5) + sobe * tam,
                pe - lado * (tam * 0.5) + sobe * tam,
            ];
            // miolo da copa mais escuro: a luz não chega lá
            let meio = (pe + sobe * (tam * 0.6) - centro) / meia;
            let fundo = meio.length().clamp(0.0, 1.0);
            let luz = (0.6 + 0.4 * fundo * fundo) * (0.88 + 0.12 * meio.y.clamp(-1.0, 1.0));
            let seco = g.range_f32(0.0, 1.0).powi(6);
            out.push(Cartao {
                pe,
                sobe: sobe * tam,
                lado: lado * tam,
                normais: cantos.map(copa),
                tom: Vec3::new(
                    g.range_f32(0.82, 1.2) + 0.7 * seco,
                    g.range_f32(0.9, 1.1),
                    g.range_f32(0.8, 1.15),
                ) * (luz * g.range_f32(0.85, 1.12)),
                camada: j.camada * crate::gpu::arvores::RAMOS + g.below(crate::gpu::arvores::RAMOS),
                folha: b.folha,
                ordem: 0.0,
                balanca: quanto_balanca(pe.y - chao, alto),
            });
        }
    }
    debug_assert!(folhas.iter().all(|f| (f.0 as usize) < repouso.len()));
    // ordem de saída sorteada: a copa rareia por igual
    for k in (1..out.len()).rev() {
        out.swap(k, g.below(k as u32 + 1) as usize);
    }
    let n = out.len() as f32;
    for (k, c) in out.iter_mut().enumerate() {
        c.ordem = k as f32 / n;
    }
    out
}

/// Os cartões que saem depois de `corte`. `poses` = onde começam as poses das folhas.
fn malha_da_copa(cartoes: &[Cartao], corte: f32, poses: u32) -> Arc<VisualMesh> {
    let mut m = Massa::default();
    for c in cartoes.iter().take_while(|c| c.ordem < corte) {
        let base = m.v.len() as u32;
        // meia folga embaixo: a textura não repete a ponta no pé
        for (k, (x, y)) in [(-0.5, 0.0), (0.5, 0.0), (0.5, 1.0), (-0.5, 1.0)]
            .into_iter()
            .enumerate()
        {
            m.v.push(VisualVertex {
                position: (c.pe + c.lado * x + c.sobe * y).to_array(),
                normal: c.normais[k].to_array(),
                local: c.pe.to_array(),
                color: [c.tom.x, c.tom.y, c.tom.z, c.balanca],
                params: [1.0, 0.0, c.ordem, c.camada as f32],
                state: [x + 0.5, 0.998 - y * 0.996],
            });
            m.j.push(Juntas::uma((poses + c.folha) as u16));
        }
        m.t.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    m.pronta(VisualMeshKind::Copa)
}

/// Balanço do vento que o mundo dá à planta, acompanhado aos poucos.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Vento {
    v: Vec3,
    em: Option<f64>,
}

impl Vento {
    /// Vento × peso agora, m/s.
    pub(super) fn seguir(&mut self, b: &world::ext::repouso::Balanco, agora: f64) -> Vec3 {
        let k = match self.em {
            Some(antes) => 1.0 - (-((agora - antes).clamp(0.0, 1.0) as f32) / VENTO_S).exp(),
            None => 1.0,
        };
        self.em = Some(agora);
        let alvo = if b.vento.is_finite() {
            b.vento
        } else {
            Vec3::ZERO
        };
        self.v += (alvo.clamp_length_max(12.0) - self.v) * k;
        // o peso já sobe e desce aos poucos
        self.v * b.peso
    }
}

/// Malhas do nível e, se faltou forma, `None`.
pub(super) struct Poses {
    pub poses: Vec<Pose>,
    /// Segmentos inteiros e esticados demais.
    pub bons: usize,
    pub ruins: usize,
    pub limites: Aabb,
}

impl Arvore {
    /// Malhas para uma câmera a `d` metros: madeira e copa.
    pub(super) fn malhas(&self, d: f32) -> impl Iterator<Item = &Arc<VisualMesh>> {
        self.malhas_simples(d, 0)
    }

    /// As de [`Self::malhas`], `menos` níveis mais simples (até [`MAIS_SIMPLES`]).
    pub(super) fn malhas_simples(
        &self,
        d: f32,
        menos: usize,
    ) -> impl Iterator<Item = &Arc<VisualMesh>> {
        let madeira = self
            .rareia
            .map_or_else(|| nivel_da_madeira(d), |r| r.nivel_da_madeira(d));
        let madeira = (madeira + menos).min(MADEIRA.len());
        let copa = (self.nivel_da_copa(d) + menos).min(match self.rareia {
            Some(_) => CORTES_DO_ARBUSTO.len() - 1,
            None => MAIS_SIMPLES,
        });
        std::iter::once(&self.madeira[madeira]).chain(self.copa.get(copa))
    }

    /// Fração dos cartões que a malha simplificada tem inteira: vai na pose (`params.w`), e o shader aumenta
    /// os que sobram para a copa não ralear.
    pub(super) fn teto_da_copa(&self, d: f32, menos: usize) -> f32 {
        let cortes: &[f32] = if self.rareia.is_some() {
            &CORTES_DO_ARBUSTO
        } else {
            &CORTES
        };
        cortes[(self.nivel_da_copa(d) + menos).min(cortes.len() - 1)] / 1.3
    }

    fn nivel_da_copa(&self, d: f32) -> usize {
        self.rareia
            .map_or_else(|| nivel_da_copa(d), |r| r.nivel_da_copa(d))
    }

    /// A forma para muitas árvores iguais: a aparência das `poses` (as de [`Self::paradas`]) vai para os
    /// vértices, e cada árvore da cena é uma pose para a madeira e outra para a copa.
    pub(super) fn partilhada(mut self, poses: &[Pose]) -> Self {
        let assar = |m: &Arc<VisualMesh>| {
            let mut v = m.vertices().to_vec();
            for (v, j) in v.iter_mut().zip(m.juntas()) {
                let p = &poses[j.juntas[0] as usize];
                // flor e fruto têm cor própria
                if m.kind() != VisualMeshKind::Copa || !e_flor(v.params[3]) {
                    for (c, k) in v.color.iter_mut().zip(p.cor).take(3) {
                        *c *= k;
                    }
                }
                v.params[0] *= p.params[0];
            }
            Arc::new(VisualMesh::nova(
                m.kind(),
                v,
                Vec::new(),
                m.indices().to_vec(),
            ))
        };
        self.madeira = std::array::from_fn(|n| assar(&self.madeira[n]));
        self.copa = self.copa.iter().map(assar).collect();
        self.vara = assar(&self.vara);
        self.segmentos = Vec::new();
        self.folhas = Vec::new();
        self.repouso = Vec::new();
        self
    }

    /// Malhas de uma forma [`Self::partilhada`] para uma mata (`None` = sem copa).
    pub(super) fn na_mata(&self) -> Option<NaMata> {
        let cheia = self.copa.first()?;
        let v = cheia.vertices();
        let quantos = (v.len() / 4) as f32;
        let piso = (CARTOES_MIN / quantos).min(1.0);
        // a silhueta da copa e o lado médio dos cartões: poucos e grandes têm de cobrir a mesma área
        let b = self.limites;
        let raio = v
            .iter()
            .fold(0.0f32, |r, v| r.max(v.position[0].hypot(v.position[2])));
        let baixo = v.iter().fold(f32::INFINITY, |y, v| y.min(v.position[1]));
        let silhueta = 1.6 * raio * (b.max.y - baixo).max(0.2);
        let area = (v.as_chunks::<4>().0.iter())
            .map(|c| {
                let p = |k: usize| Vec3::from_array(c[k].position);
                p(0).distance(p(1)) * p(1).distance(p(2))
            })
            .sum::<f32>()
            / quantos;
        let cresce = (2.6 * silhueta / (piso * quantos * area)).sqrt().max(1.0);
        Some(NaMata {
            madeira: self.madeira.clone(),
            tronco: self.vara.clone(),
            copa: cheia.clone(),
            limites: self.limites(),
            raio: raio + 0.5,
            piso,
            cresce: if self.rareia.is_some() { -1.0 } else { cresce },
            rareia: self.rareia,
        })
    }

    /// Cor da copa de uma árvore partilhada plantada em `pe`, sobre a da forma montada na origem.
    pub(super) fn tom_no_lugar(seed: u64, pe: Vec3) -> Vec3 {
        tom_da_copa(semente_de(seed, pe)) / tom_da_copa(semente_de(seed, Vec3::ZERO))
    }

    /// Partículas de que as poses dependem.
    pub(super) fn lidas(&self) -> impl Iterator<Item = u32> {
        let madeira = (self.segmentos.iter()).flat_map(|s| [s.ancoras[0], s.ancoras[1], s.casca]);
        madeira.chain(self.folhas.iter().map(|f| f.0))
    }

    pub(super) fn quantas_folhas(&self) -> usize {
        self.folhas.len()
    }

    pub(super) fn vertices(&self, d: f32, menos: usize) -> usize {
        (self.malhas_simples(d, menos))
            .map(|m| m.vertices().len())
            .sum()
    }

    /// Quem passa por dentro afasta os ramos, só no desenho (`abre_passagem` em `arvore.wgsl`).
    pub(super) fn abre_passagem(&self) -> bool {
        self.miudo
    }

    pub(super) fn limites(&self) -> Aabb {
        let f = Vec3::splat(0.5);
        Aabb::new(self.limites.min - f, self.limites.max + f)
    }

    /// Quanto multiplica a cor da madeira de dentro para dar a da casca, com a cor de cada material.
    pub(super) fn razao(&self, cor: impl Fn(&str) -> Vec3) -> Vec3 {
        let [casca, cerne] = &self.materiais;
        cor(casca) / cor(cerne).max(Vec3::splat(1e-3))
    }

    /// Poses no repouso, para a árvore fora do `Sim`. `vestir` dá à pose a cor do material da partícula;
    /// `razao` é a de [`Self::razao`].
    pub(super) fn paradas(&self, vestir: impl Fn(Pose, u32) -> Pose, razao: Vec3) -> Vec<Pose> {
        let fim = |mut p: Pose, tom: Vec3| {
            tingir(&mut p, tom);
            p
        };
        let mut out = Vec::with_capacity(self.segmentos.len() * 2 + self.folhas.len());
        for s in &self.segmentos {
            out.extend([fim(vestir(Pose::default(), s.casca), s.tom_da_casca(razao)); 2]);
        }
        out.extend(
            self.folhas
                .iter()
                .map(|&(k, _, tom)| fim(vestir(Pose::default(), k), tom)),
        );
        out
    }

    /// Poses pela posição de cada partícula do asset (`None` = ela não existe mais), venha do `Sim` ou do
    /// que ficou guardado. `vestir` dá à pose a aparência da partícula; `queimou` diz se ela já é brasa,
    /// carvão ou cinza, que aparecem com a cor própria; `razao` é a de [`Self::razao`].
    pub(super) fn poses(
        &self,
        pos: impl Fn(u32) -> Option<Vec3>,
        vestir: impl Fn(Pose, u32) -> Pose,
        queimou: impl Fn(u32) -> bool,
        razao: Vec3,
        vento: Vec3,
    ) -> Poses {
        let rep = |k: u32| self.repouso[k as usize];
        // giro e pontas de cada segmento
        let mut giros: Vec<Quat> = Vec::with_capacity(self.segmentos.len());
        let mut agora: Vec<Option<[Vec3; 2]>> = Vec::with_capacity(self.segmentos.len());
        for s in &self.segmentos {
            let pontas = match s.ancoras.map(&pos) {
                [Some(a), Some(b)] => Some([a, b]),
                _ => None,
            };
            let herdado = s
                .pai
                .and_then(|p| giros.get(p as usize).copied())
                .unwrap_or(Quat::IDENTITY);
            let q = pontas.map_or(herdado, |[a, b]| {
                let antes = rep(s.ancoras[1]) - rep(s.ancoras[0]);
                let l = antes.length();
                // âncoras coladas não dizem direção: segue o galho pai
                if l < self.passo * 0.7 || (b - a).length() < l * 0.3 {
                    return herdado;
                }
                let g = Quat::from_rotation_arc(
                    (herdado * antes).normalize_or(Vec3::Y),
                    (b - a).normalize_or(Vec3::Y),
                );
                (g * herdado).normalize()
            });
            giros.push(q);
            agora.push(pontas);
        }
        let mut out = Poses {
            poses: Vec::with_capacity(self.segmentos.len() * 2 + self.folhas.len()),
            bons: 0,
            ruins: 0,
            limites: Aabb::EMPTY,
        };
        let vestida = |p: Pose, k: u32, tom: Vec3| {
            let mut p = vestir(p, k);
            if !queimou(k) {
                tingir(&mut p, tom);
            }
            p.estado[2] = vento.x;
            p.estado[3] = vento.z;
            p
        };
        for (k, s) in self.segmentos.iter().enumerate() {
            let Some([xa, xb]) = agora[k] else {
                out.poses.extend([Pose::escondida(); 2]);
                continue;
            };
            // na junta, o giro médio dos dois segmentos: o tubo dobra sem abrir
            let do_anterior = s
                .pai
                .filter(|&p| self.segmentos[p as usize].prox == Some(k as u32));
            let ga = do_anterior.map_or(giros[k], |p| giros[p as usize].slerp(giros[k], 0.5));
            let gb = s
                .prox
                .map_or(giros[k], |p| giros[k].slerp(giros[p as usize], 0.5));
            let ta = xa - ga * rep(s.ancoras[0]);
            let tb = xb - gb * rep(s.ancoras[1]);
            let (a, b) = (ga * s.a + ta, gb * s.b + tb);
            let estica = a.distance(b) / s.a.distance(s.b).max(1e-4);
            let folga = (a.distance(b) - s.a.distance(s.b)).abs() < self.passo * 1.5;
            if !(0.4..=1.8).contains(&estica) && !(self.miudo && folga) {
                out.ruins += 1;
                out.poses.extend([Pose::escondida(); 2]);
                continue;
            }
            out.bons += 1;
            out.limites.grow(a);
            out.limites.grow(b);
            // a casca que se foi mostra a madeira de dentro
            let (de, tom) = if pos(s.casca).is_some() {
                (s.casca, s.tom_da_casca(razao))
            } else {
                (s.ancoras[0], Vec3::ONE)
            };
            for (g, t) in [(ga, ta), (gb, tb)] {
                out.poses.push(vestida(Pose::rigida(g, t), de, tom));
            }
        }
        for &(k, s, tom) in &self.folhas {
            let Some(x) = pos(k) else {
                out.poses.push(Pose::escondida());
                continue;
            };
            let g = giros[s as usize];
            let presa = agora[s as usize].is_some_and(|[a, _]| {
                let espera = a + g * (rep(k) - rep(self.segmentos[s as usize].ancoras[0]));
                espera.distance(x) < SOLTA + self.passo
            });
            // solta do galho, vira um punhado de folhas em volta da partícula
            let e = if presa { 1.0 } else { 0.4 };
            let m = Mat4::from_translation(x)
                * Mat4::from_scale_rotation_translation(Vec3::splat(e), g, Vec3::ZERO)
                * Mat4::from_translation(-rep(k));
            out.limites.grow(x);
            out.poses.push(vestida(Pose::nova(m), k, tom));
        }
        out
    }
}

/// Multiplica a cor da pose; o queimado perde o tom da espécie.
fn tingir(p: &mut Pose, tom: Vec3) {
    let t = tom.lerp(Vec3::ONE, p.estado[0].clamp(0.0, 1.0));
    for (c, t) in p.cor.iter_mut().zip(t.to_array()) {
        *c *= t;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn arvore(especie: TreeSpecies) -> Arvore {
        let p = TreeParams {
            especie,
            idade_anos: 6.0,
            folhas_por_ponta: 1,
            ..TreeParams::default()
        };
        let t = generators::generate_tree(&p).expect("árvore");
        montar(&t, &p, &Transform::IDENTITY).expect("forma")
    }

    const FILHO: &str = "extract::malhas::arvore::testes::filho_monta_muitas_juntas";

    /// Num processo novo, muitas árvores pedidas juntas antes de as texturas existirem, no meio de outras
    /// montagens que terminam aos poucos.
    #[test]
    #[ignore = "roda num processo à parte, chamado por `muitas_juntas_nao_travam`"]
    fn filho_monta_muitas_juntas() {
        let p = TreeParams {
            idade_anos: 2.0,
            folhas_por_ponta: 1,
            ..TreeParams::default()
        };
        let t = Arc::new((generators::generate_tree(&p).expect("árvore"), p));
        let (tx, rx) = std::sync::mpsc::channel();
        for k in 0..40u64 {
            let (t, tx) = (t.clone(), tx.clone());
            crate::tarefas::montar(move || {
                montar(&t.0, &t.1, &Transform::IDENTITY).expect("forma");
                let _ = tx.send(());
            });
            // quem termina outra montagem procura trabalho enquanto as texturas nascem
            crate::tarefas::montar(move || {
                std::thread::sleep(std::time::Duration::from_millis(1 + k * 3 % 17));
            });
        }
        drop(tx);
        assert_eq!(rx.iter().count(), 40);
    }

    /// Montar árvores ao mesmo tempo num processo recém-aberto não pode parar o jogo.
    #[test]
    fn muitas_juntas_nao_travam() {
        let exe = std::env::current_exe().expect("executável");
        for vez in 0..8 {
            let mut filho = std::process::Command::new(&exe)
                .args(["--exact", FILHO, "--ignored", "--nocapture"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("processo");
            let prazo = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let saida = loop {
                if let Some(s) = filho.try_wait().expect("processo") {
                    break Some(s);
                }
                if std::time::Instant::now() > prazo {
                    let _ = filho.kill();
                    let _ = filho.wait();
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            };
            let saida = saida.unwrap_or_else(|| panic!("processo {vez}: as montagens travaram"));
            assert!(saida.success(), "processo {vez}: {saida}");
        }
    }

    /// Quanto do cartão aparece a esta distância: a conta do shader.
    fn fica(d: f32, ordem: f32) -> f32 {
        let f = fracao_da_copa(d);
        ((f * 1.3 - ordem) / (f * 0.3)).clamp(0.0, 1.0)
    }

    /// A malha que entra na troca de nível tem todo cartão que o shader ainda mostra.
    #[test]
    fn troca_de_distancia_nao_tira_cartao_visivel() {
        for k in 0..4000 {
            let d = k as f32 * 0.25;
            let corte = CORTES[nivel_da_copa(d)];
            // o ramo mais perto fica no máximo na distância da caixa
            for o in 0..100 {
                let ordem = o as f32 / 100.0;
                assert!(
                    ordem < corte || fica(d, ordem) <= 0.0,
                    "a {d} m sumiu {ordem}"
                );
            }
        }
    }

    /// Nenhuma folha atravessa a flor da própria planta, de perto nem nas versões de longe.
    #[test]
    fn folha_nao_atravessa_flor() {
        let mut ruins = Vec::new();
        for e in [
            TreeSpecies::Azaleia,
            TreeSpecies::Aveleira,
            TreeSpecies::Lavanda,
            TreeSpecies::Cotoneaster,
            TreeSpecies::AlecrimDoCampo,
            TreeSpecies::Hibisco,
            TreeSpecies::Sabugueiro,
        ] {
            let r = Rareia::de(e).expect("arbusto");
            let mut soma = [[(0, 0, 0); 4]; 2];
            let mut tempo = [0.0f32; 2];
            for seed in 1..=4 {
                let p = TreeParams {
                    especie: e,
                    seed,
                    floracao: 0.6,
                    ..TreeParams::default()
                };
                let t = generators::generate_tree(&p).expect("arbusto");
                for (q, desviar) in [false, true].into_iter().enumerate() {
                    let inicio = std::time::Instant::now();
                    let (_, tiras) =
                        montar_com(&t, &p, &Transform::IDENTITY, desviar).expect("forma");
                    tempo[q] += inicio.elapsed().as_secs_f32() * 1000.0 / 4.0;
                    for (k, d) in [1.0f32, 6.0, 9.0, 14.0].into_iter().enumerate() {
                        let f = fracao_no_arbusto(d, r.inteiro);
                        let n =
                            arbusto::prova::contar(&tiras, r.nivel_da_copa(d), f, f.powf(-0.45));
                        let s = &mut soma[q][k];
                        *s = (s.0 + n.0, s.1 + n.1, s.2 + n.2);
                    }
                }
            }
            println!(
                "CRUZAM;{e:?};antes {:?};depois {:?};montar {tempo:.0?} ms",
                soma[0], soma[1]
            );
            let (antes, perto) = (soma[0][0], soma[1][0]);
            if perto.2 * 1000 > perto.1
                || perto.0 * 100 < antes.0 * 95
                || perto.1 * 100 < antes.1 * 97
            {
                ruins.push(format!("{e:?}: {antes:?} -> {perto:?}"));
            }
        }
        assert!(ruins.is_empty(), "{ruins:#?}");
    }

    /// O mesmo nos arbustos, com a curva deles; e de longe um arbusto custa pouco.
    #[test]
    fn arbusto_de_longe_custa_pouco_e_nao_perde_ramo_visivel() {
        for e in [
            TreeSpecies::Azaleia,
            TreeSpecies::Bambu,
            TreeSpecies::Lavanda,
        ] {
            let r = Rareia::de(e).expect("arbusto");
            for k in 0..4000 {
                let d = k as f32 * 0.05;
                let mostra = fracao_no_arbusto(d, r.inteiro) * 1.3;
                assert!(
                    CORTES_DO_ARBUSTO[r.nivel_da_copa(d)] >= mostra.min(1.0),
                    "{e:?} a {d} m"
                );
            }
        }
        for e in (0..10).map(|k| crate::gpu::arvores::ESPECIES[4 + k]) {
            let p = TreeParams {
                especie: e,
                folhas_por_ponta: 1,
                ..TreeParams::default()
            };
            let t = generators::generate_tree(&p).expect("arbusto");
            let a = montar(&t, &p, &Transform::IDENTITY).expect("forma");
            let v = |d: f32| {
                let m: Vec<usize> = a.malhas(d).map(|m| m.vertices().len()).collect();
                (m[0], m[1])
            };
            println!(
                "VERTICES;{e:?};2 m {:?};8 m {:?};15 m {:?};30 m {:?};60 m {:?}",
                v(2.0),
                v(8.0),
                v(15.0),
                v(30.0),
                v(60.0)
            );
            let (madeira, copa) = v(30.0);
            assert!(
                madeira + copa < 6000,
                "{e:?}: {madeira} e {copa} vértices a 30 m"
            );
        }
    }

    /// Na mata também: a malha de cada distância tem todo cartão que o shader ainda mostra.
    #[test]
    fn na_mata_a_troca_nao_tira_cartao_visivel() {
        let a = arvore(TreeSpecies::Betula);
        let poses = a.paradas(|p, _| p, Vec3::ONE);
        let m = a.partilhada(&poses).na_mata().expect("mata");
        assert!(m.cresce > 1.0, "{}", m.cresce);
        let todos = m.copa.vertices().len() / 4;
        for k in 0..8000 {
            let d = k as f32 * 0.5;
            let n = m.cartoes(d) as usize / 6;
            // o último que o shader ainda mostra
            let f = fracao_na_mata(d, m.piso);
            let mostra = ((f * 1.3).min(1.0) * todos as f32) as usize;
            assert!(n >= mostra, "a {d} m: {n} de {mostra}");
            assert!(
                d < 20.0 || n < mostra * 5 / 4 + 40,
                "a {d} m sobram: {n} de {mostra}"
            );
        }
        assert!(m.cartoes(3000.0) / 6 < 60, "{}", m.cartoes(3000.0));
    }

    /// A área da copa quase não muda com a distância.
    #[test]
    fn copa_nao_some_ao_longe() {
        for d in [5.0, 15.0, 60.0, 150.0, 400.0, 3000.0f32] {
            let g = fracao_da_copa(d).powf(-0.45);
            let area: f32 = (0..1000)
                .map(|o| (fica(d, o as f32 / 1000.0) * g).powi(2))
                .sum::<f32>()
                / 1000.0;
            assert!((0.7..1.35).contains(&area), "a {d} m a copa tem {area}");
        }
    }

    #[test]
    fn copa_cheia_e_sempre_igual() {
        for e in [
            TreeSpecies::Carvalho,
            TreeSpecies::Pinheiro,
            TreeSpecies::Betula,
        ] {
            let (a, b) = (arvore(e), arvore(e));
            let n = a.copa[0].indices().len() / 6;
            assert!(n > 200, "{e:?}: {n} cartões");
            assert_eq!(a.copa[0].vertices(), b.copa[0].vertices());
            assert_eq!(a.madeira[0].vertices(), b.madeira[0].vertices());
            for (k, m) in a.madeira.iter().chain(&a.copa).enumerate() {
                let poses = a.segmentos.len() * 2 + a.folhas.len();
                assert!(
                    m.juntas().iter().all(|j| usize::from(j.juntas[0]) < poses),
                    "{k}"
                );
                assert!(
                    m.vertices()
                        .iter()
                        .all(|v| { v.position.iter().chain(&v.normal).all(|x| x.is_finite()) })
                );
            }
        }
    }

    /// Vértices da copa que uma pose escondida apaga, e os do tronco, com as posições dadas.
    #[test]
    fn folha_some_com_a_particula_e_a_tombada_gira() {
        let a = arvore(TreeSpecies::Carvalho);
        let vestir = |p: Pose, _: u32| p;
        let perdida = a.folhas[0].0;
        let v = a.poses(
            |k| (k != perdida).then(|| a.repouso[k as usize]),
            vestir,
            |_| false,
            Vec3::ONE,
            Vec3::ZERO,
        );
        let copa = a.segmentos.len() * 2;
        for (n, f) in a.folhas.iter().enumerate() {
            let sumiu = v.poses[copa + n].linhas == Pose::escondida().linhas;
            assert_eq!(sumiu, f.0 == perdida, "folha {n}");
        }
        // tombada em volta do pé: o desenho é o de repouso girado inteiro, sem achatar
        let q = Quat::from_rotation_z(1.5);
        let v = a.poses(
            |k| Some(q * a.repouso[k as usize]),
            vestir,
            |_| false,
            Vec3::ONE,
            Vec3::ZERO,
        );
        assert_eq!((v.ruins, v.bons), (0, a.segmentos.len()));
        for (s, p) in a.segmentos.iter().zip(v.poses.chunks(2)) {
            for x in [s.a + Vec3::X * 0.05, s.a + Vec3::Z * 0.05] {
                let d = p[0].aplicar(x).distance(q * x);
                assert!(d < 0.08, "a seção saiu {d} m do lugar");
            }
        }
    }

    const ESPECIES: [TreeSpecies; 3] = [
        TreeSpecies::Carvalho,
        TreeSpecies::Pinheiro,
        TreeSpecies::Betula,
    ];

    fn com_passo(especie: TreeSpecies, espacamento: f32) -> TreeParams {
        TreeParams {
            especie,
            idade_anos: 6.0,
            folhas_por_ponta: 1,
            espacamento,
            ..TreeParams::default()
        }
    }

    fn cor_de(nome: &str) -> Vec3 {
        let mut mats = Vec::new();
        let reg = materials::MaterialRegistry::builtin();
        crate::extract::material_table(&reg, true, &mut mats);
        mats[reg.id(nome).index()].color
    }

    fn perto(a: [f32; 4], b: Vec3) -> bool {
        Vec3::new(a[0], a[1], a[2]).distance(b) < 0.02 * b.length()
    }

    /// Trecho que o gerador fez só de madeira tem a cor da casca, sem emenda com o de cima; o que perde a
    /// casca no jogo mostra a madeira.
    #[test]
    fn sem_casca_do_gerador_nao_e_casca_perdida() {
        let casca = cor_de("casca");
        let (mut so_madeira, mut trocas) = (0, 0);
        for especie in ESPECIES {
            for passo in [0.0, 0.2] {
                let p = com_passo(especie, passo);
                let t = generators::generate_tree(&p).expect("árvore");
                let a = montar(&t, &p, &Transform::IDENTITY).expect("forma");
                let vestir = |mut pose: Pose, k: u32| {
                    let m = t.asset.particles[k as usize].material as usize;
                    pose.cor = cor_de(&t.asset.materials[m]).extend(1.0).to_array();
                    pose
                };
                let razao = a.razao(cor_de);
                so_madeira += a.segmentos.iter().filter(|s| s.sem_casca).count();
                let inteira = |k: u32| Some(a.repouso[k as usize]);
                let v = a.poses(inteira, vestir, |_| false, razao, Vec3::ZERO);
                let paradas = a.paradas(vestir, razao);
                for (n, s) in a.segmentos.iter().enumerate() {
                    for q in [v.poses[n * 2].cor, paradas[n * 2].cor] {
                        assert!(perto(q, casca * s.tom), "{especie:?} {passo}, trecho {n}");
                    }
                }
                // subindo o tronco a cor muda aos poucos; a da madeira de dentro daria um salto de três vezes
                let cor = |k: usize| Vec3::from_slice(&v.poses[k * 2].cor);
                let topo = a.segmentos.iter().fold(0.0f32, |m, s| m.max(s.b.y));
                let mut n = 0;
                while let Some(q) = a.segmentos[n].prox.map(|q| q as usize) {
                    // a ponta fina tem o tom de galho
                    if a.segmentos[q].b.y > topo * 0.6 {
                        break;
                    }
                    let salto = (cor(q) / cor(n) - Vec3::ONE).abs().max_element();
                    assert!(
                        salto < 0.25,
                        "{especie:?} {passo}: {salto} no tronco, em {n}"
                    );
                    trocas += usize::from(a.segmentos[q].sem_casca != a.segmentos[n].sem_casca);
                    n = q;
                }
                // sai toda a casca
                let nome = |k: u32| {
                    let m = t.asset.particles[k as usize].material as usize;
                    t.asset.materials[m].as_str()
                };
                let v = a.poses(
                    |k| (nome(k) != "casca").then(|| a.repouso[k as usize]),
                    vestir,
                    |_| false,
                    razao,
                    Vec3::ZERO,
                );
                let madeira = cor_de(especie.default_wood());
                for (n, s) in a.segmentos.iter().enumerate() {
                    let q = &v.poses[n * 2];
                    if q.linhas == Pose::escondida().linhas {
                        continue;
                    }
                    let esperada = if s.sem_casca { casca * s.tom } else { madeira };
                    assert!(perto(q.cor, esperada), "{especie:?} {passo}, trecho {n}");
                }
            }
        }
        assert!(
            so_madeira > 0,
            "nenhum trecho sem casca: o teste não testou"
        );
        assert!(trocas > 0, "nenhum tronco com e sem casca");
    }

    /// Cores do tronco e dos galhos de cada árvore da cena.
    fn cores(w: &world::World, cache: &mut crate::ExtractCache) -> Vec<[f32; 4]> {
        let opts = crate::ExtractOptions {
            camera_position: Some(Vec3::new(2.0, 1.5, 4.0)),
            esperar: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        for _ in 0..3 {
            let c = crate::extract_scene(w, &opts, cache);
            out.clear();
            for o in &c.objetos {
                if o.malha.kind() == VisualMeshKind::Tronco {
                    let r = o.poses.start as usize..o.poses.end as usize;
                    // sem as escondidas
                    out.extend(
                        c.poses[r]
                            .iter()
                            .filter(|p| p.linhas[0] != [0.0; 4])
                            .map(|p| p.cor),
                    );
                }
            }
        }
        out
    }

    /// A árvore de cenário tem as mesmas malhas da `arvore`, e o corpo do tronco dela não aparece.
    #[test]
    fn a_de_cenario_tem_a_mesma_forma() {
        use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};
        let p = com_passo(TreeSpecies::Pinheiro, 0.1);
        let opts = crate::ExtractOptions {
            camera_position: Some(Vec3::new(2.0, 1.5, 4.0)),
            esperar: true,
            static_geometry: true,
            // mesmo com o que está longe desligado
            outside_active_area: false,
            ..Default::default()
        };
        let cena = |tipo: &str| {
            let mut c: Scene = Scene::new("cenario", sim_core::Dim::D3);
            c.entidades = vec![SceneEntity::new(
                "a",
                EntityKind::Gerador {
                    tipo: tipo.into(),
                    params: Value::from_serialize(&p).expect("parâmetros"),
                },
            )];
            let w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
            let mut cache = crate::ExtractCache::new();
            crate::extract_scene(&w, &opts, &mut cache);
            crate::extract_scene(&w, &opts, &mut cache)
        };
        let (viva, de_cenario) = (cena("arvore"), cena(world::build::ARVORE_CENARIO));
        assert_eq!(viva.objetos.len(), 2, "madeira e copa");
        assert_eq!(de_cenario.objetos.len(), 2, "madeira e copa");
        for (a, b) in viva.objetos.iter().zip(&de_cenario.objetos) {
            assert_eq!(a.malha.kind(), b.malha.kind());
            assert_eq!(a.malha.indices(), b.malha.indices());
            assert_eq!(a.malha.vertices().len(), b.malha.vertices().len());
            for (x, y) in a.malha.vertices().iter().zip(b.malha.vertices()) {
                assert_eq!(x.position, y.position);
            }
        }
        let chao = |c: &crate::RenderScene| c.terrain.as_ref().map_or(0, |t| t.vertices.len());
        assert_eq!(chao(&viva), chao(&de_cenario), "o corpo do tronco apareceu");
    }

    /// Sem orçamento a árvore fica mais simples, e não some: 300 na cena, 300 no desenho.
    #[test]
    fn mata_cheia_simplifica_e_nenhuma_some() {
        use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};
        let mut c: Scene = Scene::new("mata", sim_core::Dim::D3);
        for k in 0..300 {
            let p = TreeParams {
                idade_anos: 14.0,
                ..com_passo(TreeSpecies::Carvalho, 0.1)
            };
            c.entidades.push(
                SceneEntity::new(
                    &format!("a{k:03}"),
                    EntityKind::Gerador {
                        tipo: world::build::ARVORE_CENARIO.into(),
                        params: Value::from_serialize(&p).expect("parâmetros"),
                    },
                )
                .at(Vec3::new((k % 15) as f32 * 2.0, 0.0, (k / 15) as f32 * 2.0)),
            );
        }
        let w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
        let opts = crate::ExtractOptions {
            camera_position: Some(Vec3::new(15.0, 1.5, 10.0)),
            esperar: true,
            ..Default::default()
        };
        let mut cache = crate::ExtractCache::new();
        crate::extract_scene(&w, &opts, &mut cache);
        let q = crate::extract_scene(&w, &opts, &mut cache);
        let de = |t: VisualMeshKind| q.objetos.iter().filter(|o| o.malha.kind() == t).count();
        let vertices: usize = q.objetos.iter().map(|o| o.malha.vertices().len()).sum();
        println!("{vertices} vértices em {} objetos", q.objetos.len());
        assert_eq!(de(VisualMeshKind::Tronco), 300);
        assert_eq!(q.objetos.len(), 600, "madeira e copa de cada uma");
        assert!(vertices <= super::super::fora::VERTICES_MATA_MAX);
        // iguais, elas partilham as malhas (no máximo 3 de madeira e 5 de copa) e custam duas poses cada
        let malhas: std::collections::BTreeSet<u64> =
            q.objetos.iter().map(|o| o.malha.revisao()).collect();
        assert!(malhas.len() <= 8, "{} malhas", malhas.len());
        assert_eq!(q.poses.len(), 600);
        // a cena aperta mesmo: alguma está mais simples do que a distância pede
        assert!(q.poses.iter().any(|p| p.params[3] > 0.0));
    }

    /// O save guarda a diferença: o tronco que nunca teve casca reabre com ela, o que a perdeu mostra a madeira,
    /// e o que virou cinza, cinza.
    #[test]
    fn save_reaberto_mantem_a_casca_e_a_cinza() {
        use world::{EntityKind, Scene, SceneEntity, Snapshot, Value, World, WorldOptions};
        let casca = cor_de("casca");
        let madeira = cor_de("carvalho");
        // perde a casca por corte ou batida; queima até virar cinza
        for (passo, perde, queima) in [
            (0.2, false, false),
            (0.0, false, false),
            (0.0, true, false),
            (0.2, false, true),
            (0.0, false, true),
        ] {
            let p = com_passo(TreeSpecies::Carvalho, passo);
            let mut c: Scene = Scene::new("casca", sim_core::Dim::D3);
            c.entidades = vec![SceneEntity::new(
                "arvore",
                EntityKind::Gerador {
                    tipo: "arvore".into(),
                    params: Value::from_serialize(&p).expect("parâmetros"),
                },
            )];
            let mut w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
            w.step_n(2);
            // vista inteira antes, como no jogo
            let mut cache = crate::ExtractCache::new();
            assert!(!cores(&w, &mut cache).is_empty());
            if perde {
                let id = w.materiais.id("casca");
                let q = &w.sim.particles;
                let saem: Vec<u32> = (0..q.pos.len() as u32)
                    .filter(|&i| {
                        q.material[i as usize] == id && (0.3..0.9).contains(&q.pos[i as usize].y)
                    })
                    .collect();
                assert!(!saem.is_empty());
                w.sim.despawn_particles(&saem);
            }
            if queima {
                let id = w.materiais.id("cinza");
                let q = &mut w.sim.particles;
                for i in 0..q.pos.len() {
                    if (0.3..0.9).contains(&q.pos[i].y) {
                        q.material[i] = id;
                    }
                }
            }
            let antes = cores(&w, &mut cache);
            assert!(
                !antes.is_empty(),
                "passo {passo}, perde {perde}, queima {queima}"
            );
            let nua = |v: &[[f32; 4]]| v.iter().filter(|q| perto(**q, madeira)).count();
            assert_eq!(nua(&antes) > 0, perde, "passo {passo}");
            let cor = cor_de("cinza");
            let cinza = |v: &[[f32; 4]]| v.iter().filter(|q| perto(**q, cor)).count();
            assert_eq!(cinza(&antes) > 0, queima, "passo {passo}");
            let bytes = w
                .snapshot("casca")
                .and_then(|s| s.to_bytes())
                .expect("save");
            let s = Snapshot::from_bytes(&bytes).expect("save");
            let z: World = World::from_snapshot(&s, WorldOptions::default()).expect("reabrir");
            let depois = cores(&z, &mut crate::ExtractCache::new());
            assert_eq!(antes.len(), depois.len(), "passo {passo}");
            for (a, b) in antes.iter().zip(&depois) {
                assert!(perto(*a, Vec3::new(b[0], b[1], b[2])), "{a:?} virou {b:?}");
            }
            // o mais claro que a casca do carvalho chega
            let teto = casca * 3.0;
            if !queima && !perde {
                assert!(depois.iter().all(|q| q[0] <= teto.x), "tronco claro demais");
            }
        }
    }
}
