//! Árvores procedurais: crescimento determinístico por regras (estilo L-system com afinamento)
//! e conversão para partículas.
//!
//! 1. Curvas de crescimento por espécie dão altura `H(idade) = Hmax · (1 − e^(−k·idade))^p` e
//!    diâmetro à altura do peito `DAP(idade) = Dmax · (1 − e^(−kd·idade))`.
//! 2. O tronco cresce em internós; espécies excurrentes (pinheiro, bétula) mantêm um líder até o
//!    topo com galhos em verticilos/espiral cujo comprimento segue a silhueta da copa (cone no
//!    pinheiro, ovoide na bétula); o carvalho (decurrente) abre em pernadas a partir do fuste.
//! 3. Cada galho repete a regra com ordem + 1 até a ordem máxima da idade, afinando o raio pelo
//!    modelo do tubo (raio do filho = fração do raio do pai) e curvando por tropismo.
//! 4. Os segmentos (cones truncados) são rasterizados numa retícula: profundidade = distância à
//!    superfície do galho, casca na camada externa e cerne dentro; galhos finos viram cadeias de
//!    partículas. Folhas são aglomerados moles nas pontas.
//! 5. Ligações madeira-madeira são quebráveis (galhos quebram com vento forte ou impacto),
//!    ligações com folhas são moles; a base do tronco vira âncora.
//! 6. A madeira, com a base presa, é um grupo de shape matching quase rígido que se divide onde as
//!    ligações quebram ([`TreeGrouping`]).

use crate::asset::{AssetShapeGroup, ParticleAsset};
use crate::error::GenError;
use crate::fill::{DepthLayers, LatticeBuilder, LatticeCell, LinkSpec, Neighborhood};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, DistanceKind, Phase};
use std::collections::BTreeMap;

const TAG_WOOD: u8 = 0;
const TAG_LEAF: u8 = 1;
/// Parte da altura da árvore presa ao chão, e o teto dela, m. Um anel só de partículas segura o peso,
/// mas não o tombo: a bétula, alta e fina, caía sozinha.
const ALTURA_DO_PE: f32 = 0.05;
const ALTURA_MAX_DO_PE: f32 = 0.5;
const MIN_TWIG_RADIUS: f32 = 0.004;

/// Espécie de árvore.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TreeSpecies {
    /// Carvalho (Quercus robur): copa larga, decurrente.
    #[default]
    Carvalho,
    /// Pinheiro (Pinus sylvestris): cônico, verticilos anuais.
    Pinheiro,
    /// Bétula (Betula pendula): esguia, galhos pendentes.
    Betula,
    /// Coqueiro (Cocos nucifera): estipe curvo sem galhos e uma coroa de folhas longas. Só como
    /// `arvore_cenario`: não tem forma em partículas.
    Coqueiro,
    /// Samambaia: coroa de frondes arqueadas que sai do chão, de 40 a 60 cm.
    Samambaia,
    /// Azaleia (Rhododendron simsii): arbusto baixo e largo, coberto de flores, de 1 a 1,4 m.
    Azaleia,
    /// Aveleira (Corylus avellana): muitas varas de uma cepa só, de 2,5 a 3,8 m.
    Aveleira,
    /// Lavanda (Lavandula angustifolia): almofada de hastes com espigas roxas, de 45 a 60 cm.
    Lavanda,
    /// Cotoneáster rasteiro (Cotoneaster horizontalis): varas deitadas com frutos vermelhos, até 40 cm.
    Cotoneaster,
    /// Buxo (Buxus sempervirens): fechado, de folha miúda, cerca de 1 m.
    Buxo,
    /// Alecrim-do-campo (Baccharis dracunculifolia): seco e fino, de campo, cerca de 1,5 m.
    AlecrimDoCampo,
    /// Hibisco (Hibiscus rosa-sinensis): em vaso, com flores grandes, de 2 a 2,6 m.
    Hibisco,
    /// Sabugueiro (Sambucus nigra): moita fechada de beira de mata, com flores em prato, cerca de 3 m.
    Sabugueiro,
    /// Bambu de touceira (Bambusa textilis gracilis): colmos finos juntos, cerca de 3,5 m.
    Bambu,
}

/// Parâmetros da árvore (RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TreeParams {
    /// Versão do formato.
    pub versao: u32,
    /// Espécie.
    pub especie: TreeSpecies,
    /// Idade, anos.
    pub idade_anos: f32,
    /// Seed.
    pub seed: u64,
    /// Espaçamento das partículas, m (0 = automático: DAP / 5, entre 3 e 15 cm).
    pub espacamento: f32,
    /// Gera folhas.
    pub folhas: bool,
    /// Partículas de folha por ponta de galho.
    pub folhas_por_ponta: u32,
    /// Modo 2D: árvore plana em `z = plano_z`.
    pub plano_z: Option<f32>,
    /// Material da casca (padrão `casca`).
    pub material_casca: Option<String>,
    /// Material do cerne (padrão por espécie: `carvalho`, `pinho`, `madeira` na bétula).
    pub material_cerne: Option<String>,
    /// Material das folhas (padrão `folha`).
    pub material_folha: Option<String>,
    /// Limite de segmentos de galho (proteção).
    pub max_segmentos: usize,
    /// Como a madeira é dividida em grupos de shape matching.
    pub agrupamento: TreeGrouping,
    /// Rigidez dos grupos de shape matching, 0..1.
    pub rigidez_grupos: f32,
    /// Os grupos se dividem quando ligações internas quebram; o que está preso ao chão sempre se
    /// divide (falso = o galho só se solta nas
    /// junções com outros grupos, mais estável com poucas iterações do solver).
    pub fratura_grupos: bool,
    /// Deformação de quebra das ligações de madeira (`None` = padrão da espécie).
    pub deformacao_quebra: Option<f32>,
    /// Viço, 0..1 (só arbustos): menos viço, menos galhos e folhas, e mais folha seca.
    pub vico: f32,
    /// Floração, 0..1 (só arbustos): quanto há de flor ou de fruto.
    pub floracao: f32,
}

/// Divisão da madeira em grupos de shape matching. Cada partícula fica em no máximo um grupo;
/// grupos vizinhos se prendem pelas ligações quebráveis, e um grupo se divide quando as
/// ligações internas quebram (fratura).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TreeGrouping {
    /// Sem grupos: só ligações (mais mole; precisa de muitas iterações do solver).
    Nenhum,
    /// Tronco e pernadas (galhos de 1ª ordem) num grupo rígido; cada galho menor no seu
    /// próprio grupo, que se solta pelas ligações da junção (galho quebrado cai inteiro). As
    /// ligações da junção levam o peso do galho: com poucos subpassos, os galhos caem sozinhos.
    Estrutura,
    /// Um grupo por galho (tronco incluído): cada galho se solta do pai pelas ligações da
    /// junção.
    PorGalho,
    /// Um grupo por pernada (galho de 1ª ordem com todos os seus ramos) e um para o tronco.
    PorPernada,
    /// A madeira inteira num grupo, rígida até fraturar: fica de pé com qualquer quantidade de
    /// subpassos, e o corte ou a batida soltam o pedaço de cima, que cai inteiro.
    #[default]
    Unico,
}

impl Default for TreeParams {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            especie: TreeSpecies::Carvalho,
            idade_anos: 30.0,
            seed: 1,
            espacamento: 0.0,
            folhas: true,
            folhas_por_ponta: 6,
            plano_z: None,
            material_casca: None,
            material_cerne: None,
            material_folha: None,
            max_segmentos: 60_000,
            agrupamento: TreeGrouping::Unico,
            rigidez_grupos: 0.9,
            fratura_grupos: false,
            deformacao_quebra: None,
            vico: 1.0,
            floracao: 0.5,
        }
    }
}

/// Características de crescimento por espécie.
#[derive(Clone, Copy, Debug)]
struct Traits {
    h_max: f32,
    k_h: f32,
    p_h: f32,
    d_max: f32,
    k_d: f32,
    excurrent: bool,
    crown_base: f32,
    crown_ratio: f32,
    branch_angle: f32,
    whorl: u32,
    divergence: f32,
    internode: f32,
    radius_ratio: f32,
    length_ratio: f32,
    tropism: f32,
    max_order: u32,
    years_per_order: f32,
    bark_min: f32,
    bark_frac: f32,
    wood: &'static str,
    break_strain: f32,
}

impl Traits {
    /// Altura adulta (m), quanto dela cresce por ano e diâmetro dos caules maiores (m).
    fn de_arbusto(h_max: f32, k_h: f32, d_max: f32) -> Self {
        Self {
            h_max,
            k_h,
            p_h: 1.0,
            d_max,
            k_d: k_h,
            excurrent: false,
            crown_base: 0.0,
            crown_ratio: 0.0,
            branch_angle: 0.0,
            whorl: 0,
            divergence: 137.5,
            internode: 0.2,
            radius_ratio: 0.0,
            length_ratio: 0.0,
            tropism: 0.0,
            max_order: 0,
            years_per_order: 1.0,
            bark_min: 0.001,
            bark_frac: 0.08,
            wood: "madeira",
            // Ramo verde: verga até longe do pé e volta. Na planta alta o raminho que se prende em quem passa
            // precisa ceder antes de tombar a touceira; na baixa, quem passa pisa nela inteira.
            break_strain: if h_max > 1.4 { 30.0 } else { 60.0 },
        }
    }
}

impl TreeSpecies {
    fn traits(self) -> Traits {
        match self {
            TreeSpecies::Carvalho => Traits {
                h_max: 28.0,
                k_h: 0.03,
                p_h: 1.3,
                d_max: 1.6,
                k_d: 0.012,
                excurrent: false,
                crown_base: 0.3,
                crown_ratio: 0.42,
                branch_angle: 50.0,
                whorl: 1,
                divergence: 137.5,
                internode: 0.6,
                radius_ratio: 0.62,
                length_ratio: 0.55,
                tropism: 0.10,
                max_order: 4,
                years_per_order: 7.0,
                bark_min: 0.003,
                bark_frac: 0.08,
                wood: "carvalho",
                break_strain: 0.6,
            },
            TreeSpecies::Pinheiro => Traits {
                h_max: 30.0,
                k_h: 0.035,
                p_h: 1.4,
                d_max: 0.9,
                k_d: 0.012,
                excurrent: true,
                crown_base: 0.25,
                crown_ratio: 0.22,
                branch_angle: 78.0,
                whorl: 5,
                divergence: 36.0,
                internode: 0.4,
                radius_ratio: 0.45,
                length_ratio: 0.45,
                tropism: 0.06,
                max_order: 3,
                years_per_order: 5.0,
                bark_min: 0.002,
                bark_frac: 0.1,
                wood: "pinho",
                break_strain: 0.6,
            },
            TreeSpecies::Betula => Traits {
                h_max: 25.0,
                k_h: 0.06,
                p_h: 1.2,
                d_max: 0.6,
                k_d: 0.02,
                excurrent: true,
                crown_base: 0.35,
                crown_ratio: 0.25,
                branch_angle: 45.0,
                whorl: 1,
                divergence: 137.5,
                internode: 0.35,
                radius_ratio: 0.5,
                length_ratio: 0.5,
                tropism: -0.15,
                max_order: 3,
                years_per_order: 6.0,
                bark_min: 0.001,
                bark_frac: 0.06,
                wood: "madeira",
                break_strain: 0.6,
            },
            // só a altura, a grossura e a casca contam: o estipe não se divide
            TreeSpecies::Coqueiro => Traits {
                h_max: 20.0,
                k_h: 0.045,
                p_h: 1.2,
                d_max: 0.32,
                k_d: 0.2,
                excurrent: true,
                crown_base: 1.0,
                crown_ratio: 0.0,
                branch_angle: 0.0,
                whorl: 0,
                divergence: 137.5,
                internode: 0.6,
                radius_ratio: 0.0,
                length_ratio: 0.0,
                tropism: 0.0,
                max_order: 0,
                years_per_order: 1.0,
                bark_min: 0.002,
                bark_frac: 0.05,
                wood: "madeira",
                break_strain: 0.6,
            },
            // nos arbustos só a altura, a grossura dos caules e a casca contam: a forma é a de `arbusto`
            TreeSpecies::Samambaia => Traits::de_arbusto(0.5, 0.6, 0.012),
            TreeSpecies::Azaleia => Traits::de_arbusto(1.2, 0.18, 0.024),
            TreeSpecies::Aveleira => Traits::de_arbusto(3.3, 0.16, 0.055),
            TreeSpecies::Lavanda => Traits::de_arbusto(0.55, 0.7, 0.012),
            TreeSpecies::Cotoneaster => Traits::de_arbusto(0.38, 0.4, 0.014),
            TreeSpecies::Buxo => Traits::de_arbusto(1.05, 0.12, 0.026),
            TreeSpecies::AlecrimDoCampo => Traits::de_arbusto(1.5, 0.35, 0.018),
            TreeSpecies::Hibisco => Traits::de_arbusto(2.3, 0.25, 0.034),
            TreeSpecies::Sabugueiro => Traits::de_arbusto(3.0, 0.25, 0.045),
            TreeSpecies::Bambu => Traits::de_arbusto(3.5, 0.5, 0.026),
        }
    }

    /// Tem vários caules saindo do chão, sem tronco.
    pub fn arbusto(self) -> bool {
        self as u32 >= TreeSpecies::Samambaia as u32
    }

    /// Tem forma em partículas (gerador `arvore`); sem ela, só serve de `arvore_cenario`.
    pub fn tem_particulas(self) -> bool {
        self != TreeSpecies::Coqueiro
    }

    /// Erro de quem pede em partículas uma espécie que só tem desenho.
    pub fn exigir_particulas(self) -> Result<(), GenError> {
        if self.tem_particulas() {
            return Ok(());
        }
        Err(GenError::InvalidParam(format!(
            "a espécie {self:?} só existe como árvore de cenário: use o gerador `arvore_cenario`"
        )))
    }

    /// Altura esperada (m) na idade dada.
    pub fn height_at_age(self, age: f32) -> f32 {
        let t = self.traits();
        t.h_max * (1.0 - (-t.k_h * age.max(0.0)).exp()).powf(t.p_h)
    }

    /// Diâmetro à altura do peito (1,3 m) esperado, m.
    pub fn dbh_at_age(self, age: f32) -> f32 {
        let t = self.traits();
        t.d_max * (1.0 - (-t.k_d * age.max(0.0)).exp())
    }

    /// Material padrão do cerne.
    pub fn default_wood(self) -> &'static str {
        self.traits().wood
    }
}

/// Segmento de galho (cone truncado do ponto `a` ao `b`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreeSegment {
    /// Início.
    pub a: Vec3,
    /// Fim.
    pub b: Vec3,
    /// Raio no início, m.
    pub ra: f32,
    /// Raio no fim, m.
    pub rb: f32,
    /// Ordem (0 = tronco).
    pub order: u32,
    /// Galho dono (0 = tronco).
    pub branch: u32,
    /// Pernada (galho de 1ª ordem) de que o galho faz parte (0 = tronco).
    pub limb: u32,
}

/// Esqueleto da árvore (antes de virar partículas).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TreeSkeleton {
    /// Segmentos.
    pub segments: Vec<TreeSegment>,
    /// Pontas de galho que recebem folhas.
    pub leaf_tips: Vec<Vec3>,
    /// Altura alvo pela curva de crescimento, m.
    pub target_height: f32,
    /// Diâmetro à altura do peito, m.
    pub dbh: f32,
    /// Galhos (sem contar o tronco).
    pub branch_count: usize,
}

impl TreeSkeleton {
    /// Altura real (maior y dos segmentos, com raio), m.
    pub fn height(&self) -> f32 {
        self.segments
            .iter()
            .map(|s| (s.a.y + s.ra).max(s.b.y + s.rb))
            .fold(0.0, f32::max)
    }

    /// Raio da copa (maior distância horizontal ao eixo vertical), m.
    pub fn crown_radius(&self) -> f32 {
        self.segments
            .iter()
            .map(|s| (s.b.x * s.b.x + s.b.z * s.b.z).sqrt())
            .fold(0.0, f32::max)
    }
}

/// Árvore gerada.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedTree {
    /// Asset de partículas (base do tronco na origem).
    pub asset: ParticleAsset,
    /// Esqueleto usado.
    pub skeleton: TreeSkeleton,
    /// Espaçamento das partículas, m.
    pub spacing: f32,
    /// Camadas casca/cerne usadas no tronco.
    pub layers: DepthLayers,
}

struct Grower<'a> {
    t: Traits,
    rng: DetRng,
    plane: bool,
    max_order: u32,
    max_segments: usize,
    out: &'a mut TreeSkeleton,
    node_counter: u32,
}

fn perpendicular_basis(d: Vec3) -> (Vec3, Vec3) {
    let helper = if d.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = d.cross(helper).normalize_or(Vec3::X);
    let v = d.cross(u).normalize_or(Vec3::Z);
    (u, v)
}

impl Grower<'_> {
    fn flatten(&self, d: Vec3) -> Vec3 {
        if self.plane {
            Vec3::new(d.x, d.y, 0.0).normalize_or(Vec3::Y)
        } else {
            d.normalize_or(Vec3::Y)
        }
    }

    /// Direção de um filho: desvia `angle` graus do eixo `d`, no azimute `phi` graus.
    fn child_dir(&mut self, d: Vec3, angle_deg: f32, phi_deg: f32) -> Vec3 {
        let th = (angle_deg + self.rng.range_f32(-8.0, 8.0)).to_radians();
        let w = if self.plane {
            let side = if phi_deg.to_radians().cos() >= 0.0 {
                1.0
            } else {
                -1.0
            };
            d.cross(Vec3::Z).normalize_or(Vec3::X) * side
        } else {
            let (u, v) = perpendicular_basis(d);
            let phi = phi_deg.to_radians();
            u * phi.cos() + v * phi.sin()
        };
        self.flatten(d * th.cos() + w * th.sin())
    }

    fn jitter(&mut self, d: Vec3, amount: f32) -> Vec3 {
        let r = Vec3::new(
            self.rng.range_f32(-1.0, 1.0),
            self.rng.range_f32(-1.0, 1.0),
            self.rng.range_f32(-1.0, 1.0),
        );
        self.flatten(d + r * amount)
    }

    fn push(&mut self, a: Vec3, b: Vec3, ra: f32, rb: f32, order: u32, id: (u32, u32)) -> bool {
        if self.out.segments.len() >= self.max_segments {
            return false;
        }
        self.out.segments.push(TreeSegment {
            a,
            b,
            ra: ra.max(MIN_TWIG_RADIUS),
            rb: rb.max(MIN_TWIG_RADIUS),
            order,
            branch: id.0,
            limb: id.1,
        });
        true
    }

    fn grow_branch(
        &mut self,
        start: Vec3,
        dir: Vec3,
        length: f32,
        r0: f32,
        order: u32,
        limb: Option<u32>,
    ) {
        if length <= 0.05 || self.out.segments.len() >= self.max_segments {
            return;
        }
        self.out.branch_count += 1;
        let branch = self.out.branch_count as u32;
        let limb = limb.unwrap_or(branch);
        let n = (length / self.t.internode).ceil().max(1.0) as u32;
        let seg = length / n as f32;
        let r_tip = (r0 * 0.15).max(MIN_TWIG_RADIUS);
        let mut pos = start;
        let mut d = dir;
        for i in 0..n {
            let t0 = i as f32 / n as f32;
            let t1 = (i + 1) as f32 / n as f32;
            let ra = r0 + (r_tip - r0) * t0.powf(0.9);
            let rb = r0 + (r_tip - r0) * t1.powf(0.9);
            d = self.flatten(d + Vec3::Y * self.t.tropism * seg);
            d = self.jitter(d, 0.08);
            let b = pos + d * seg;
            if !self.push(pos, b, ra, rb, order, (branch, limb)) {
                return;
            }
            if order < self.max_order && i + 1 < n {
                self.node_counter += 1;
                let phi = self.node_counter as f32 * self.t.divergence;
                let remaining = length * (1.0 - t1);
                let child_len = remaining * self.t.length_ratio * self.rng.range_f32(0.8, 1.2);
                let child_r = rb * self.t.radius_ratio;
                if child_len > 0.15 && child_r >= MIN_TWIG_RADIUS * 0.8 {
                    let cd = self.child_dir(d, self.t.branch_angle, phi);
                    self.grow_branch(b, cd, child_len, child_r, order + 1, Some(limb));
                }
            }
            if order >= self.max_order.saturating_sub(1) && i + 1 < n && i % 2 == 1 {
                self.out.leaf_tips.push(b);
            }
            pos = b;
        }
        self.out.leaf_tips.push(pos);
    }
}

/// Cresce o esqueleto da árvore (determinístico pelo seed).
pub fn grow_tree(params: &TreeParams) -> Result<TreeSkeleton, GenError> {
    crate::spec::migrate_version(params.versao)?;
    if !(params.idade_anos.is_finite() && params.idade_anos > 0.0) {
        return Err(GenError::InvalidParam(format!(
            "idade {} deve ser positiva",
            params.idade_anos
        )));
    }
    let sp = params.especie;
    let t = sp.traits();
    let age = params.idade_anos;
    let h = sp
        .height_at_age(age)
        .max(if sp.arbusto() { 0.12 } else { 0.3 });
    let dbh = sp.dbh_at_age(age).max(0.01);
    let max_order = (1 + (age / t.years_per_order) as u32).min(t.max_order);
    let mut skel = TreeSkeleton {
        target_height: h,
        dbh,
        ..TreeSkeleton::default()
    };
    if sp == TreeSpecies::Coqueiro {
        estipe(&mut skel, params);
        return Ok(skel);
    }
    if sp.arbusto() {
        crate::arbusto::crescer(&mut skel, params, h);
        return Ok(skel);
    }
    let seed = params.seed ^ ((sp as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut g = Grower {
        t,
        rng: DetRng::new(seed),
        plane: params.plano_z.is_some(),
        max_order,
        max_segments: params.max_segmentos.max(16),
        out: &mut skel,
        node_counter: 0,
    };
    let crown_base = (h * t.crown_base * (age / 30.0).min(1.0)).max(h * 0.05);
    let crown_r = h * t.crown_ratio;
    let breast = 1.3f32.min(h * 0.5);

    if t.excurrent {
        // líder até o topo; afinamento r(y) = r0 (1 − y/H)^0.7 com DAP exato em 1,3 m
        let r0 = dbh * 0.5 / (1.0 - breast / h).powf(0.7);
        let step = if sp == TreeSpecies::Pinheiro {
            (h / age).clamp(0.2, 1.0)
        } else {
            (t.internode * 1.5).min(h / 4.0)
        };
        let n = (h / step).ceil().max(1.0) as u32;
        let mut pos = Vec3::ZERO;
        let mut d = Vec3::Y;
        for i in 0..n {
            let y0 = i as f32 * step;
            let y1 = ((i + 1) as f32 * step).min(h);
            let ra = r0 * (1.0 - y0 / h).max(0.0).powf(0.7);
            let rb = r0 * (1.0 - y1 / h).max(0.0).powf(0.7);
            d = g.jitter(g.flatten(d + Vec3::Y * 0.3), 0.03);
            let b = pos + d * (y1 - y0);
            if !g.push(pos, b, ra, rb, 0, (0, 0)) {
                break;
            }
            if y1 >= crown_base && y1 < h - step * 0.5 && max_order >= 1 {
                let tc = ((y1 - crown_base) / (h - crown_base).max(1e-3)).clamp(0.0, 1.0);
                let shape = if sp == TreeSpecies::Pinheiro {
                    (1.0 - tc).powf(0.9)
                } else {
                    ((1.0 - tc) * (0.3 + tc)).max(0.0).sqrt() / 0.65
                };
                let reach = crown_r * shape;
                let sin_a = t.branch_angle.to_radians().sin().max(0.2);
                let len = reach / sin_a;
                let whorl = if g.plane { t.whorl.min(2) } else { t.whorl };
                for w in 0..whorl {
                    let phi = i as f32 * t.divergence
                        + w as f32 * 360.0 / whorl as f32
                        + g.rng.range_f32(-10.0, 10.0);
                    let cr = rb.max(ra * 0.5) * t.radius_ratio * g.rng.range_f32(0.8, 1.0);
                    let cl = len * g.rng.range_f32(0.85, 1.15);
                    let cd = g.child_dir(d, t.branch_angle, phi);
                    g.grow_branch(b, cd, cl, cr.max(MIN_TWIG_RADIUS), 1, None);
                }
            }
            pos = b;
        }
        g.out.leaf_tips.push(pos);
    } else {
        // fuste até a base da copa, depois pernadas e um líder
        let bole = crown_base.max(1.5f32.min(h * 0.4));
        let r0 = dbh * 0.5 / (1.0 - 0.25 * breast / bole).max(0.5);
        let n = (bole / t.internode).ceil().max(1.0) as u32;
        let step = bole / n as f32;
        let mut pos = Vec3::ZERO;
        let mut d = Vec3::Y;
        for i in 0..n {
            let y0 = i as f32 * step;
            let y1 = (i + 1) as f32 * step;
            let ra = r0 * (1.0 - 0.25 * y0 / bole);
            let rb = r0 * (1.0 - 0.25 * y1 / bole);
            d = g.jitter(g.flatten(d + Vec3::Y * 0.3), 0.03);
            let b = pos + d * (y1 - y0);
            if !g.push(pos, b, ra, rb, 0, (0, 0)) {
                break;
            }
            pos = b;
        }
        let r_top = r0 * 0.75;
        let crown_h = (h - pos.y).max(0.5);
        if max_order >= 1 {
            let limbs = if g.plane { 2 } else { 3 + g.rng.below(2) };
            let base_phi = g.rng.range_f32(0.0, 360.0);
            for k in 0..limbs {
                let tilt = g.rng.range_f32(28.0, 45.0);
                let phi = base_phi + k as f32 * 360.0 / limbs as f32 + g.rng.range_f32(-20.0, 20.0);
                let cd = g.child_dir(Vec3::Y, tilt, phi);
                let len = crown_h / tilt.to_radians().cos() * 0.85;
                g.grow_branch(pos, cd, len, r_top * 0.6, 1, None);
            }
            let leader = g.child_dir(Vec3::Y, 6.0, base_phi + 90.0);
            g.grow_branch(pos, leader, crown_h * 0.95, r_top * 0.7, 1, None);
        } else {
            g.grow_branch(pos, Vec3::Y, crown_h, r_top, 1, None);
        }
    }
    Ok(skel)
}

/// Estipe do coqueiro: sai inclinado do chão e se apruma até a coroa, com a grossura quase igual.
fn estipe(out: &mut TreeSkeleton, params: &TreeParams) {
    const TRECHOS: u32 = 12;
    let (h, dbh) = (out.target_height, out.dbh);
    let mut rng = DetRng::new(params.seed ^ 0x00C0_C05C_0C05);
    let giro = rng.range_f32(0.0, std::f32::consts::TAU);
    let torce = rng.range_f32(-0.12, 0.12);
    let deita = rng.range_f32(0.3, 0.62);
    // plana, no modo 2D
    let (lado, torce) = if params.plano_z.is_some() {
        (Vec3::X, 0.0)
    } else {
        (Vec3::new(giro.cos(), 0.0, giro.sin()), torce)
    };
    let de_lado = lado.cross(Vec3::Y) * torce;
    // o eixo como função da altura: o topo fica exatamente em `h`
    let eixo = |t: f32| {
        let s = lado * (deita * (t - 0.62 * t * t)) + de_lado * (t * std::f32::consts::PI).sin();
        (s + Vec3::Y * t) * h
    };
    let raio = |t: f32| dbh * (0.56 - 0.2 * t);
    for k in 0..TRECHOS {
        let (a, b) = (k as f32 / TRECHOS as f32, (k + 1) as f32 / TRECHOS as f32);
        out.segments.push(TreeSegment {
            a: eixo(a),
            b: eixo(b),
            ra: raio(a),
            rb: raio(b),
            order: 0,
            branch: 0,
            limb: 0,
        });
    }
    out.leaf_tips.push(eixo(1.0));
}

/// Materiais de madeira já registrados na retícula.
#[derive(Clone, Copy)]
struct WoodMats {
    bark: u16,
    heart: u16,
    bark_min: f32,
    bark_frac: f32,
}

impl WoodMats {
    /// Espessura real da casca num galho de raio `r`.
    fn bark_at(&self, r: f32) -> f32 {
        self.bark_min + self.bark_frac * r
    }
}

/// Rasteriza um segmento (cone truncado) na retícula. Células com centro abaixo do chão
/// (`j < 0`) são ignoradas: a base do tronco fica plana e inteira na camada 0.
fn raster_segment(
    b: &mut LatticeBuilder,
    seg: &TreeSegment,
    plane: bool,
    wm: WoodMats,
    owner: &mut BTreeMap<[i32; 3], u32>,
    group_key: u32,
) {
    let s = b.spacing();
    let ab = seg.b - seg.a;
    let len2 = ab.length_squared().max(1e-12);
    let rmax = seg.ra.max(seg.rb);
    let lo = b.cell_of(seg.a.min(seg.b) - Vec3::splat(rmax + s));
    let hi = b.cell_of(seg.a.max(seg.b) + Vec3::splat(rmax + s));
    let (z0, z1) = if plane { (0, 0) } else { (lo[2], hi[2]) };
    for k in z0..=z1 {
        for j in lo[1].max(0)..=hi[1] {
            for i in lo[0]..=hi[0] {
                let c = [i, j, k];
                let p = b.center(c);
                let t = ((p - seg.a).dot(ab) / len2).clamp(0.0, 1.0);
                let r = seg.ra + (seg.rb - seg.ra) * t;
                let dist = (p - (seg.a + ab * t)).length();
                if dist <= r {
                    let depth = r - dist;
                    let material = if depth <= wm.bark_at(r) {
                        wm.bark
                    } else {
                        wm.heart
                    };
                    let written = b.set_deeper(
                        c,
                        LatticeCell {
                            depth,
                            material,
                            phase: Phase::Solid,
                            radius: s * 0.5,
                            tag: TAG_WOOD,
                        },
                    );
                    if written {
                        owner.insert(c, group_key);
                    }
                }
            }
        }
    }
    // galho fino: garante uma cadeia contínua de partículas ao longo do eixo; cada partícula
    // representa a seção inteira do galho, com o material que ocupa mais volume nela
    if rmax < s * 0.9 {
        let len = len2.sqrt();
        let steps = (len / (s * 0.5)).ceil().max(1.0) as u32;
        for q in 0..=steps {
            let t = q as f32 / steps as f32;
            let p = seg.a + ab * t;
            let c = b.cell_of(p);
            if c[1] < 0 || b.contains(c) {
                continue;
            }
            let r = seg.ra + (seg.rb - seg.ra) * t;
            let inner = (r - wm.bark_at(r)).max(0.0) / r.max(1e-6);
            let bark_fraction = 1.0 - inner * inner;
            let material = if bark_fraction > 0.5 {
                wm.bark
            } else {
                wm.heart
            };
            b.set(
                c,
                LatticeCell {
                    depth: r,
                    material,
                    phase: Phase::Solid,
                    radius: r.clamp(s * 0.2, s * 0.5),
                    tag: TAG_WOOD,
                },
            );
            owner.insert(c, group_key);
        }
    }
}

/// Gera a árvore completa (esqueleto + partículas). A base do tronco fica na origem (ou em
/// `(0, 0, plano_z)` no modo 2D), com a primeira camada de partículas apoiada em `y = 0`.
///
/// Casca por profundidade: uma célula é casca quando sua profundidade (distância à
/// superfície do galho) é menor que a espessura real da casca naquele raio
/// (`casca_min + fração · raio`); nos galhos mais finos que a retícula, a partícula representa
/// a seção inteira e recebe o material com mais volume.
pub fn generate_tree(params: &TreeParams) -> Result<GeneratedTree, GenError> {
    params.especie.exigir_particulas()?;
    let skel = grow_tree(params)?;
    let t = params.especie.traits();
    let arbusto = params.especie.arbusto();
    let spacing = if params.espacamento > 0.0 {
        params.espacamento
    } else if arbusto {
        // o buxo, de galho miúdo e cerrado, teria o dobro de partículas dos outros
        let cerrado = params.especie == TreeSpecies::Buxo;
        (skel.target_height * 0.022).clamp(0.025, 0.07) * if cerrado { 1.5 } else { 1.0 }
    } else {
        (skel.dbh / 5.0).clamp(0.03, 0.15)
    };
    let casca = params
        .material_casca
        .clone()
        .unwrap_or_else(|| "casca".into());
    let cerne = params
        .material_cerne
        .clone()
        .unwrap_or_else(|| t.wood.into());
    let folha = params
        .material_folha
        .clone()
        .unwrap_or_else(|| "folha".into());
    let trunk_bark = t.bark_min + t.bark_frac * skel.dbh * 0.5;
    let layers = DepthLayers::new()
        .with(trunk_bark, casca.clone())
        .with(1.0e6, cerne.clone());
    let plane = params.plano_z.is_some();
    let origin = Vec3::new(0.0, spacing * 0.5, params.plano_z.unwrap_or(0.0));
    let seg_off = Vec3::new(0.0, 0.0, origin.z);
    let mut b = LatticeBuilder::new(
        &format!("{:?}_{:.0}anos", params.especie, params.idade_anos).to_lowercase(),
        origin,
        spacing,
    );
    let wm = WoodMats {
        bark: b.material(&casca),
        heart: b.material(&cerne),
        bark_min: t.bark_min,
        bark_frac: t.bark_frac,
    };
    let mut owner: BTreeMap<[i32; 3], u32> = BTreeMap::new();
    for seg in &skel.segments {
        let moved = TreeSegment {
            a: seg.a + seg_off,
            b: seg.b + seg_off,
            ..*seg
        };
        let key = match params.agrupamento {
            TreeGrouping::Estrutura if seg.order <= 1 => 0,
            TreeGrouping::Estrutura | TreeGrouping::PorGalho => seg.branch,
            TreeGrouping::PorPernada => seg.limb,
            TreeGrouping::Unico | TreeGrouping::Nenhum => 0,
        };
        raster_segment(&mut b, &moved, plane, wm, &mut owner, key);
    }
    if params.folhas && params.folhas_por_ponta > 0 {
        let leaf_m = b.material(&folha);
        let mut rng = DetRng::new(params.seed ^ 0x00F0_1A5F_0F01_A500);
        let offsets: Vec<[i32; 3]> = Neighborhood::Completa
            .half_offsets()
            .into_iter()
            .flat_map(|o| [o, [-o[0], -o[1], -o[2]]])
            .filter(|o| !plane || o[2] == 0)
            .collect();
        // as pontas de um arbusto são muitas e perto umas das outras
        let por_ponta = if arbusto {
            params.folhas_por_ponta.div_ceil(3)
        } else {
            params.folhas_por_ponta
        };
        for tip in &skel.leaf_tips {
            let start = b.cell_of(*tip + seg_off);
            let mut cluster = vec![start];
            for _ in 0..por_ponta {
                for _attempt in 0..4 {
                    let base = cluster[rng.below(cluster.len() as u32) as usize];
                    let o = offsets[rng.below(offsets.len() as u32) as usize];
                    let c = [base[0] + o[0], base[1] + o[1], base[2] + o[2]];
                    if b.contains(c) || c[1] < 1 {
                        continue;
                    }
                    b.set(
                        c,
                        LatticeCell {
                            depth: 0.0,
                            material: leaf_m,
                            phase: Phase::Solid,
                            radius: spacing * 0.3,
                            tag: TAG_LEAF,
                        },
                    );
                    cluster.push(c);
                    break;
                }
            }
        }
    }
    // galho dono de cada partícula, na mesma ordem em que `finish` cria as partículas
    let particle_branch: Vec<u32> = b
        .cells()
        .map(|(c, cell)| {
            if cell.tag == TAG_WOOD {
                owner.get(c).copied().unwrap_or(0)
            } else {
                u32::MAX
            }
        })
        .collect();
    let wood_break = params.deformacao_quebra.unwrap_or(t.break_strain).max(1e-4);
    let mut asset = b.finish(
        Neighborhood::Completa,
        |x, y| {
            let (stiffness, break_strain) = match (x.tag, y.tag) {
                (TAG_WOOD, TAG_WOOD) => (0.97, wood_break),
                // o ramo do arbusto verga até quem passa sair de cima dele, com as folhas junto
                (TAG_LEAF, TAG_LEAF) if arbusto => (0.15, wood_break),
                _ if arbusto => (0.3, wood_break),
                (TAG_LEAF, TAG_LEAF) => (0.15, 0.8),
                _ => (0.3, 0.6),
            };
            Some(LinkSpec {
                kind: DistanceKind::Structural,
                stiffness,
                break_strain,
            })
        },
        None,
    );
    let alto = (asset.particles.iter())
        .map(|p| p.pos.y - origin.y)
        .fold(0.0, f32::max);
    // âncoras: o pé do tronco
    let anchor_y = origin.y + spacing * 0.25 + (ALTURA_DO_PE * alto).min(ALTURA_MAX_DO_PE);
    let leaf_idx = asset.materials.iter().position(|m| *m == folha);
    asset.anchors = asset
        .particles
        .iter()
        .enumerate()
        .filter(|(_, p)| p.pos.y <= anchor_y && Some(p.material as usize) != leaf_idx)
        .map(|(i, _)| i as u32)
        .collect();
    // grupos de shape matching. As âncoras entram no grupo do tronco e o prendem ao chão: só pelas
    // ligações do pé, poucas partículas leves seguravam a árvore inteira, e ela tombava sozinha.
    // Por isso esse grupo se divide quando o tronco é cortado; sem isso, o corte não derrubaria nada.
    if params.agrupamento != TreeGrouping::Nenhum {
        // o arbusto cede a quem passa por dentro e volta; o hibisco, de poucos galhos longos, ficaria balançando
        let cede = match params.especie {
            TreeSpecies::Hibisco => 0.63,
            e if e.arbusto() => 0.35,
            _ => 1.0,
        };
        let stiffness = params.rigidez_grupos * cede;
        let mut anchored = vec![false; asset.particles.len()];
        for &k in &asset.anchors {
            anchored[k as usize] = true;
        }
        let mut groups: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (i, &br) in particle_branch.iter().enumerate() {
            if br != u32::MAX {
                groups.entry(br).or_default().push(i as u32);
            }
        }
        for (_, particles) in groups {
            if particles.len() >= 3 {
                let presa = particles.iter().any(|&k| anchored[k as usize]);
                asset.shape_groups.push(AssetShapeGroup {
                    particles,
                    stiffness: stiffness.clamp(0.0, 1.0),
                    fracture: params.fratura_grupos || presa,
                });
            }
        }
    }
    Ok(GeneratedTree {
        asset,
        skeleton: skel,
        spacing,
        layers,
    })
}

/// Segmento de galho para o desenho: cone truncado `a → b` cujas pontas seguem as partículas
/// de madeira mais próximas (`anchor_a`, `anchor_b`, índices do asset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeVisualSegment {
    /// Início (espaço do asset).
    pub a: Vec3,
    /// Fim (espaço do asset).
    pub b: Vec3,
    /// Raio no início, m.
    pub ra: f32,
    /// Raio no fim, m.
    pub rb: f32,
    /// Partícula de madeira que leva o início.
    pub anchor_a: u32,
    /// Partícula de madeira que leva o fim.
    pub anchor_b: u32,
    /// Ordem do galho (0 = tronco).
    pub order: u32,
    /// Galho dono (0 = tronco). Os segmentos de um galho vêm em ordem, do pé para a ponta.
    pub branch: u32,
}

/// Forma visual da árvore para o `render`: troncos e galhos como cones truncados presos às
/// partículas de madeira (curvam e quebram com elas) e as partículas de folha (cada uma vira
/// um tufo de folhas).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeVisual {
    /// Segmentos de galho.
    pub segments: Vec<TreeVisualSegment>,
    /// Partículas de folha (índices do asset).
    pub leaves: Vec<u32>,
}

/// Forma visual de uma árvore gerada (determinística; mesma ordem das partículas do asset).
pub fn tree_visual(tree: &GeneratedTree, params: &TreeParams) -> TreeVisual {
    let asset = &tree.asset;
    let folha = params
        .material_folha
        .clone()
        .unwrap_or_else(|| "folha".into());
    let leaf_idx = asset.materials.iter().position(|m| *m == folha);
    let mut leaves = Vec::new();
    // grade das partículas de madeira para achar a mais próxima de cada ponta
    let cell = tree.spacing.max(1e-3) * 2.0;
    let key = |p: Vec3| {
        (
            (p.x / cell).floor() as i32,
            (p.y / cell).floor() as i32,
            (p.z / cell).floor() as i32,
        )
    };
    let mut grid: BTreeMap<(i32, i32, i32), Vec<u32>> = BTreeMap::new();
    for (i, p) in asset.particles.iter().enumerate() {
        if Some(p.material as usize) == leaf_idx {
            leaves.push(i as u32);
        } else {
            grid.entry(key(p.pos)).or_default().push(i as u32);
        }
    }
    let nearest = |p: Vec3| -> Option<u32> {
        let c = key(p);
        let mut best: Option<(f32, u32)> = None;
        for r in 0i32..6 {
            for dx in -r..=r {
                for dy in -r..=r {
                    for dz in -r..=r {
                        if dx.abs().max(dy.abs()).max(dz.abs()) != r {
                            continue;
                        }
                        if let Some(l) = grid.get(&(c.0 + dx, c.1 + dy, c.2 + dz)) {
                            for &i in l {
                                let d = (asset.particles[i as usize].pos - p).length_squared();
                                if best.is_none_or(|b| d < b.0 || (d == b.0 && i < b.1)) {
                                    best = Some((d, i));
                                }
                            }
                        }
                    }
                }
            }
            if best.is_some_and(|b| b.0.sqrt() <= r as f32 * cell) {
                break;
            }
        }
        best.map(|b| b.1)
    };
    let off = Vec3::new(0.0, 0.0, params.plano_z.unwrap_or(0.0));
    let mut segments = Vec::with_capacity(tree.skeleton.segments.len());
    for s in &tree.skeleton.segments {
        let (a, b) = (s.a + off, s.b + off);
        if let (Some(ia), Some(ib)) = (nearest(a), nearest(b)) {
            segments.push(TreeVisualSegment {
                a,
                b,
                ra: s.ra,
                rb: s.rb,
                anchor_a: ia,
                anchor_b: ib,
                order: s.order,
                branch: s.branch,
            });
        }
    }
    TreeVisual { segments, leaves }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::SpawnOptions;
    use materials::MaterialLibrary;
    use sim_core::{BodyId, Collider, Sim, SimConfig, StaticCollider, Transform};

    fn plantar(especie: TreeSpecies, idade_anos: f32) -> (Sim, Vec<u32>, Vec<Vec3>) {
        let lib = MaterialLibrary::builtin();
        let reg = lib.registry();
        let mut sim = Sim::new(SimConfig {
            substeps: 4,
            iterations: 1,
            max_velocity: 40.0,
            ..SimConfig::default()
        });
        sim.materials = reg.table();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: reg.id("terra"),
        });
        let t = generate_tree(&TreeParams {
            especie,
            idade_anos,
            seed: 21,
            folhas_por_ponta: 2,
            ..TreeParams::default()
        })
        .expect("árvore");
        let s = t.asset.spawn_with(
            &mut sim,
            reg,
            &Transform::IDENTITY,
            BodyId(1),
            &SpawnOptions::default(),
        );
        let ids = sim.constraints.shape[0].particles.clone();
        let onde = ids.iter().map(|&i| sim.particles.pos[i as usize]).collect();
        assert!(ids.len() > 200 && s.particles.len() > ids.len());
        (sim, ids, onde)
    }

    /// Quantas partículas da madeira saíram mais de 30 cm do lugar.
    fn fora(sim: &Sim, ids: &[u32], onde: &[Vec3]) -> usize {
        ids.iter()
            .zip(onde)
            .filter(|(i, x)| sim.particles.pos[**i as usize].distance(**x) > 0.3)
            .count()
    }

    /// O coqueiro só tem esqueleto: um estipe sem galhos, da altura da idade. Em partículas, é erro.
    #[test]
    fn coqueiro_e_um_estipe_so() {
        for seed in 0..8 {
            let p = TreeParams {
                especie: TreeSpecies::Coqueiro,
                idade_anos: 11.0,
                seed,
                ..TreeParams::default()
            };
            let e = grow_tree(&p).expect("esqueleto");
            assert!(e.segments.iter().all(|s| s.order == 0 && s.b.y > s.a.y));
            assert!(e.segments.windows(2).all(|w| w[0].b == w[1].a));
            let topo = e.segments.last().expect("topo").b;
            assert!((topo.y - p.especie.height_at_age(11.0)).abs() < 1e-3);
            // curvo, mas sem tombar
            let fora = Vec3::new(topo.x, 0.0, topo.z).length() / topo.y;
            assert!((0.08..0.35).contains(&fora), "{fora}");
            let erro = generate_tree(&p).expect_err("sem partículas").to_string();
            assert!(erro.contains("arvore_cenario"), "{erro}");
        }
    }

    #[test]
    fn arvore_que_ninguem_toca_fica_de_pe() {
        for (e, idade) in [
            (TreeSpecies::Carvalho, 5.0),
            (TreeSpecies::Carvalho, 8.0),
            (TreeSpecies::Pinheiro, 8.0),
            (TreeSpecies::Betula, 6.0),
        ] {
            let (mut sim, ids, onde) = plantar(e, idade);
            for _ in 0..300 {
                sim.step();
            }
            let n = fora(&sim, &ids, &onde);
            assert!(n * 50 <= ids.len(), "{e:?}: {n} de {} caíram", ids.len());
        }
    }

    #[test]
    fn tronco_cortado_cai_inteiro() {
        let (mut sim, ids, onde) = plantar(TreeSpecies::Carvalho, 5.0);
        let corte = 0.8;
        let y = |i: u32| sim.particles.pos[i as usize].y;
        let ks: Vec<usize> = (sim.constraints.distance.iter().enumerate())
            .filter(|(_, d)| (y(d.a) - corte) * (y(d.b) - corte) <= 0.0)
            .map(|(k, _)| k)
            .collect();
        assert!(sim.break_distances(&ks) > 10);
        for _ in 0..240 {
            sim.step();
        }
        let acima = onde.iter().filter(|x| x.y > corte + 0.1).count();
        let n = fora(&sim, &ids, &onde);
        assert!(n * 10 > acima * 9, "caíram {n} de {acima}");
        let maior = (sim.constraints.shape.iter())
            .filter(|g| {
                g.particles
                    .iter()
                    .all(|&i| sim.particles.inv_mass[i as usize] > 0.0)
            })
            .map(|g| g.particles.len())
            .max()
            .unwrap_or(0);
        assert!(maior * 10 > acima * 8, "maior pedaço {maior} de {acima}");
    }
}
