//! Montador: junta as peças de uma construção num [`ParticleAsset`], acha onde elas se tocam e
//! cria as ligações do ligante.
//!
//! - Cada peça rígida vira um grupo de shape matching (rigidez 1); peça `fixa` (fundação
//!   enterrada) vira âncora; lona vira pano (ligações estruturais e de dobra, sem grupo).
//! - Contato: duas partículas de peças diferentes com `d <= (r_a + r_b) × TOLERANCIA_CONTATO`.
//!   O conjunto dos pares de contato de duas peças é a "área de contato" delas.
//! - Ligante: decidido por par de peças (explícito, [`Montador::ligar`]) ou por par de conjuntos
//!   da montagem ([`Montador::regra`]); sem regra, as peças só se apoiam (atrito).
//! - Ligações: [`super::ligacao`] (junta distribuída pela área, ou pontos de prego).

use super::ligacao::{self, LigacaoCriada};
use super::peca::{FormaPeca, Peca, TipoPeca, VisualPeca};
use crate::asset::{AssetLink, AssetParticle, AssetShapeGroup, ParticleAsset};
use glam::Vec3;
use materials::{LiganteDef, MaterialRegistry};
use serde::{Deserialize, Serialize};
use sim_core::{DistanceKind, Phase};
use std::collections::BTreeMap;

/// Folga para considerar duas partículas de peças vizinhas em contato (múltiplo de `r_a + r_b`).
pub const TOLERANCIA_CONTATO: f32 = 1.2;

/// Abaixo desta fração de `r_a + r_b` duas partículas de peças diferentes se sobrepõem (peças
/// mal posicionadas empurrariam umas às outras ao iniciar).
pub const LIMITE_SOBREPOSICAO: f32 = 0.98;

/// Como duas peças que se tocam ficam ligadas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UsoLigante {
    /// Junta contínua pela área de contato (argamassa, cimento, cola, barro): o material do
    /// ligante (nome).
    Junta(String),
    /// Ligação em pontos (prego, parafuso, cavilha, corda): material e pontos por contato.
    Pontos(String, u32),
}

impl UsoLigante {
    /// Nome do material do ligante.
    pub fn ligante(&self) -> &str {
        match self {
            UsoLigante::Junta(n) | UsoLigante::Pontos(n, _) => n,
        }
    }
}

/// Contagens de uma construção montada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EstatisticasConstrucao {
    /// Peças por tipo.
    pub pecas: BTreeMap<String, u32>,
    /// Total de peças.
    pub total_pecas: u32,
    /// Partículas.
    pub particulas: u32,
    /// Partículas presas (fundação).
    pub fixas: u32,
    /// Pares de peças que se tocam.
    pub contatos: u32,
    /// Pares de peças ligadas por ligante.
    pub juntas: u32,
    /// Ligações por ligante (nome → quantidade).
    pub ligacoes: BTreeMap<String, u32>,
    /// Total de ligações de ligante.
    pub total_ligacoes: u32,
    /// Ligações internas de panos (lona).
    pub ligacoes_pano: u32,
    /// Ligações internas das peças de madeira (fibra: partem onde a madeira queimou).
    pub ligacoes_fibra: u32,
    /// Pares de partículas de peças diferentes sobrepostas (deveria ser 0).
    pub sobreposicoes: u32,
    /// Ligantes sem definição (usaram o padrão de argamassa).
    pub ligantes_desconhecidos: Vec<String>,
    /// Peças descartadas (fatia 2D sem partículas suficientes).
    pub descartadas: u32,
    /// Grupos rígidos (corpos compostos de peças ligadas) no spawn.
    pub corpos: u32,
}

/// Montador de construções.
#[derive(Clone, Debug, Default)]
pub struct Montador {
    /// Nome do asset.
    pub nome: String,
    pecas: Vec<Peca>,
    regras: BTreeMap<(u32, u32), UsoLigante>,
    separadas: std::collections::BTreeSet<(u32, u32)>,
    explicitas: BTreeMap<(usize, usize), Option<UsoLigante>>,
    /// Fatia 2D: só as partículas no plano `z` (achatadas nele).
    pub plano_z: Option<f32>,
    /// Cada peça com o próprio grupo rígido desde o início (em vez do corpo composto). Com o
    /// solver padrão (8 subpassos, 1 iteração) estruturas altas e telhados não convergem e
    /// cedem; use só com 16 subpassos × 3 iterações ou para peças soltas.
    pub pecas_soltas: bool,
    proximo_conjunto: u32,
}

impl Montador {
    /// Montador vazio.
    pub fn new(nome: &str) -> Self {
        Self {
            nome: nome.to_string(),
            proximo_conjunto: 1,
            ..Self::default()
        }
    }

    /// Novo identificador de conjunto (parede, telhado, ponte...).
    pub fn novo_conjunto(&mut self) -> u32 {
        let c = self.proximo_conjunto;
        self.proximo_conjunto += 1;
        c
    }

    /// Acrescenta uma peça e devolve o índice.
    pub fn add(&mut self, mut p: Peca) -> usize {
        if p.semente == 0 {
            p.semente = (self.pecas.len() as u32)
                .wrapping_mul(0x9E37_79B9)
                .wrapping_add(0x7F4A_7C15)
                | 1;
        }
        self.pecas.push(p);
        self.pecas.len() - 1
    }

    /// Peças até agora.
    pub fn pecas(&self) -> &[Peca] {
        &self.pecas
    }

    /// Peça pelo índice (para ajustes depois de criada).
    pub fn peca_mut(&mut self, i: usize) -> Option<&mut Peca> {
        self.pecas.get_mut(i)
    }

    /// Remove as peças marcadas por `tirar` (ex.: ponte quebrada), mantendo a ordem das outras.
    pub fn remover(&mut self, mut tirar: impl FnMut(usize, &Peca) -> bool) {
        let mut novo_indice = vec![usize::MAX; self.pecas.len()];
        let mut kept = Vec::with_capacity(self.pecas.len());
        for (i, p) in self.pecas.drain(..).enumerate() {
            if !tirar(i, &p) {
                novo_indice[i] = kept.len();
                kept.push(p);
            }
        }
        self.pecas = kept;
        let antigas = std::mem::take(&mut self.explicitas);
        for ((a, b), u) in antigas {
            let (na, nb) = (novo_indice[a], novo_indice[b]);
            if na != usize::MAX && nb != usize::MAX {
                self.explicitas.insert((na.min(nb), na.max(nb)), u);
            }
        }
    }

    /// Regra de ligante entre dois conjuntos (vale nos dois sentidos; `a == b` liga as peças
    /// do mesmo conjunto entre si). As peças ligadas por ela ficam no mesmo corpo rígido
    /// composto.
    pub fn regra(&mut self, a: u32, b: u32, uso: UsoLigante) {
        self.regras.insert((a.min(b), a.max(b)), uso);
        self.separadas.remove(&(a.min(b), a.max(b)));
    }

    /// Como [`Montador::regra`], mas as peças ligadas por ela ficam em corpos compostos
    /// diferentes (a ligação une dois corpos — parede com parede no canto, telhado com parede):
    /// um impacto numa parede derruba a parede, não a casa inteira de uma vez.
    pub fn regra_separada(&mut self, a: u32, b: u32, uso: UsoLigante) {
        self.regras.insert((a.min(b), a.max(b)), uso);
        self.separadas.insert((a.min(b), a.max(b)));
    }

    /// Liga explicitamente as peças `a` e `b` (sobrepõe a regra dos conjuntos); `None` = só
    /// apoio, mesmo que a regra diga outra coisa.
    pub fn ligar(&mut self, a: usize, b: usize, uso: Option<UsoLigante>) {
        self.explicitas.insert((a.min(b), a.max(b)), uso);
    }

    /// Move a peça `i` na direção `dir` em passos de `passo` (m) até nenhuma partícula dela
    /// sobrepor as das peças `0..i` (assenta peças inclinadas — caibros, ripas, telhas — em cima
    /// das que já estão lá, encostando sem invadir). Para em `max` m. Devolve o deslocamento.
    pub fn assentar(&mut self, i: usize, dir: Vec3, passo: f32, max: f32) -> f32 {
        let dir = dir.normalize_or_zero();
        if i >= self.pecas.len() || dir == Vec3::ZERO || passo.is_nan() || passo <= 0.0 {
            return 0.0;
        }
        let raio_env = |p: &Peca| p.meia_fisica().length() + p.raio;
        let alvo = &self.pecas[i];
        let r_i = alvo.raio;
        let env_i = raio_env(alvo) + max;
        let mut vizinhas: Vec<(Vec3, f32)> = Vec::new();
        for p in &self.pecas[..i] {
            if (p.centro - alvo.centro).length() > env_i + raio_env(p) + r_i {
                continue;
            }
            let r = p.raio;
            vizinhas.extend(p.posicoes().into_iter().map(|x| (x, r)));
        }
        let mut pos = alvo.posicoes();
        let mut total = 0.0;
        loop {
            let invade = pos.iter().any(|x| {
                vizinhas
                    .iter()
                    .any(|(y, r)| (*x - *y).length() < (r_i + r) * LIMITE_SOBREPOSICAO * 1.01)
            });
            if !invade || total >= max {
                break;
            }
            total += passo;
            for x in &mut pos {
                *x += dir * passo;
            }
        }
        self.pecas[i].centro += dir * total;
        total
    }

    /// Move a peça `i` na direção `dir` em passos de `passo` até a vez seguinte a fazer
    /// sobrepor alguma peça de `0..i` (aproxima até encostar). Para em `max` m. Devolve o
    /// deslocamento.
    pub fn encostar(&mut self, i: usize, dir: Vec3, passo: f32, max: f32) -> f32 {
        let dir = dir.normalize_or_zero();
        if i >= self.pecas.len() || dir == Vec3::ZERO || passo.is_nan() || passo <= 0.0 {
            return 0.0;
        }
        let raio_env = |p: &Peca| p.meia_fisica().length() + p.raio;
        let alvo = &self.pecas[i];
        let r_i = alvo.raio;
        let env_i = raio_env(alvo) + max;
        let mut vizinhas: Vec<(Vec3, f32)> = Vec::new();
        for p in &self.pecas[..i] {
            if (p.centro - alvo.centro).length() > env_i + raio_env(p) + r_i {
                continue;
            }
            let r = p.raio;
            vizinhas.extend(p.posicoes().into_iter().map(|x| (x, r)));
        }
        let pos = alvo.posicoes();
        let invade = |off: Vec3| {
            pos.iter().any(|x| {
                vizinhas
                    .iter()
                    .any(|(y, r)| (*x + off - *y).length() < (r_i + r) * LIMITE_SOBREPOSICAO * 1.01)
            })
        };
        let mut total = 0.0f32;
        while total + passo <= max && !invade(dir * (total + passo)) {
            total += passo;
        }
        self.pecas[i].centro += dir * total;
        total
    }

    /// Desce as peças de `de` em diante, juntas, até a primeira partícula delas encostar numa das outras
    /// (no máximo `max` m) e devolve quanto desceram. Partículas de raios diferentes não se empilham pela
    /// soma dos raios: a grande cai no vão entre as pequenas, e a construção nasceria no ar.
    pub fn descer_ate_encostar(&mut self, de: usize, max: f32) -> f32 {
        let de = de.min(self.pecas.len());
        let raio = self.pecas.iter().map(|p| p.raio).fold(1e-3f32, f32::max);
        let lado = 2.0 * raio;
        let celula = |x: Vec3| ((x.x / lado).floor() as i32, (x.z / lado).floor() as i32);
        let mut embaixo: BTreeMap<(i32, i32), Vec<(Vec3, f32)>> = BTreeMap::new();
        for p in &self.pecas[..de] {
            for x in p.posicoes() {
                embaixo.entry(celula(x)).or_default().push((x, p.raio));
            }
        }
        let mut queda = max;
        for p in &self.pecas[de..] {
            for x in p.posicoes() {
                let c = celula(x);
                for (dx, dz) in (-1..=1).flat_map(|a| (-1..=1).map(move |b| (a, b))) {
                    for (y, r) in embaixo.get(&(c.0 + dx, c.1 + dz)).into_iter().flatten() {
                        let soma = p.raio + r;
                        let ao_lado = Vec3::new(x.x - y.x, 0.0, x.z - y.z).length_squared();
                        if x.y > y.y && ao_lado < soma * soma {
                            queda = queda.min(x.y - y.y - (soma * soma - ao_lado).sqrt());
                        }
                    }
                }
            }
        }
        let queda = queda.max(0.0);
        for p in &mut self.pecas[de..] {
            p.centro.y -= queda;
        }
        queda
    }

    fn uso_para(&self, a: usize, b: usize) -> Option<UsoLigante> {
        if let Some(u) = self.explicitas.get(&(a.min(b), a.max(b))) {
            return u.clone();
        }
        let (ca, cb) = (self.pecas[a].conjunto, self.pecas[b].conjunto);
        self.regras.get(&(ca.min(cb), ca.max(cb))).cloned()
    }

    /// Monta o asset. `registry` dá as propriedades dos ligantes (sem ele, ou sem o ligante
    /// nele, vale a biblioteca embutida).
    pub fn montar(
        &self,
        registry: Option<&MaterialRegistry>,
    ) -> (ParticleAsset, EstatisticasConstrucao) {
        let mut asset = ParticleAsset::new(&self.nome);
        let mut st = EstatisticasConstrucao::default();
        // 1) partículas de cada peça (fatia 2D se pedida)
        let mut dono: Vec<u32> = Vec::new(); // peça de cada partícula
        let mut faixa: Vec<std::ops::Range<u32>> = Vec::with_capacity(self.pecas.len());
        let mut rigida = vec![false; self.pecas.len()];
        let mut visual_de: Vec<Option<usize>> = vec![None; self.pecas.len()];
        for (pi, p) in self.pecas.iter().enumerate() {
            let mat = asset.material_index(&p.material);
            let locais = p.posicoes_locais();
            let mut pos: Vec<(Vec3, f32)> = locais
                .iter()
                .map(|l| (p.centro + p.rotacao * *l, profundidade(p, *l)))
                .collect();
            // encaixe: some o que invade as peças que recortam esta
            if !p.recortada_por.is_empty() {
                let outras: Vec<(Vec3, f32)> = p
                    .recortada_por
                    .iter()
                    .filter_map(|&j| self.pecas.get(j))
                    .flat_map(|o| o.posicoes().into_iter().map(move |x| (x, o.raio)))
                    .collect();
                pos.retain(|(x, _)| {
                    outras
                        .iter()
                        .all(|(y, r)| (*x - *y).length() >= (p.raio + r) * LIMITE_SOBREPOSICAO)
                });
            }
            if let Some(z) = self.plano_z {
                // faixa meio aberta: com quantidade par de partículas em z, as duas fileiras
                // a ±r do plano não viram duas partículas no mesmo ponto
                pos.retain(|(x, _)| x.z - z >= -p.raio * 1.01 && x.z - z < p.raio * 0.99);
                for (x, _) in &mut pos {
                    x.z = z;
                }
            }
            let minimo = if p.fixa { 1 } else { 2 };
            let i0 = asset.particles.len() as u32;
            if pos.len() < minimo {
                st.descartadas += 1;
                faixa.push(i0..i0);
                continue;
            }
            for (x, d) in pos {
                asset.particles.push(AssetParticle {
                    pos: x,
                    radius: p.raio,
                    material: mat,
                    phase: Phase::Solid,
                    depth: d,
                });
                dono.push(pi as u32);
            }
            let i1 = asset.particles.len() as u32;
            faixa.push(i0..i1);
            let particulas: Vec<u32> = (i0..i1).collect();
            let grupo = None;
            if p.fixa {
                asset.anchors.extend(particulas.iter().copied());
                st.fixas += i1 - i0;
            } else if let FormaPeca::Pano { nx, nz, .. } = p.forma {
                if self.plano_z.is_none() {
                    st.ligacoes_pano += pano_ligacoes(&mut asset, i0, nx.max(2), nz.max(2));
                } else {
                    // fatia 2D de um pano: uma linha de partículas encadeadas
                    for k in i0..i1.saturating_sub(1) {
                        asset.push_link(k, k + 1, 0.6, 0.3);
                        st.ligacoes_pano += 1;
                    }
                }
            } else {
                // a peça é inteira: ligações rígidas internas mantêm as partículas dela no mesmo
                // componente quando o corpo composto se divide. Material com seção `ligante`
                // (a fibra da madeira) → ligações entre vizinhas com o papel de ligante dele: a
                // peça parte onde a madeira queimou por `queima_da_peca_s`; senão (pedra,
                // tijolo, telha) → cadeia estrutural inquebrável
                let fibra = registry
                    .and_then(|r| r.ligante_por_nome(&p.material))
                    .or_else(|| materials::builtin_ligante(&p.material));
                match fibra {
                    Some(def) => {
                        let kind = DistanceKind::Ligante(sim_core::MaterialId(mat));
                        let lim = (2.0 * p.raio * 1.05).powi(2);
                        for a in i0..i1 {
                            for b in a + 1..i1 {
                                let d = asset.particles[a as usize].pos
                                    - asset.particles[b as usize].pos;
                                if d.length_squared() <= lim {
                                    asset.links.push(AssetLink {
                                        a,
                                        b,
                                        kind,
                                        stiffness: 1.0,
                                        break_strain: def.deformacao_ruptura,
                                    });
                                    st.ligacoes_fibra += 1;
                                }
                            }
                        }
                    }
                    None => {
                        for k in i0..i1.saturating_sub(1) {
                            asset.push_link(k, k + 1, 1.0, f32::INFINITY);
                        }
                    }
                }
                rigida[pi] = true;
            }
            visual_de[pi] = Some(asset.pecas.len());
            asset.pecas.push(VisualPeca {
                tipo: p.tipo,
                forma: p.forma,
                material: mat,
                centro: {
                    let c = p.centro + p.rotacao * p.desloc_visual;
                    match self.plano_z {
                        Some(z) => Vec3::new(c.x, c.y, z),
                        None => c,
                    }
                },
                rotacao: p.rotacao,
                particulas,
                grupo,
                fixa: p.fixa,
                semente: p.semente,
                irregular: p.irregular,
            });
            *st.pecas.entry(p.tipo.nome().to_string()).or_insert(0) += 1;
            st.total_pecas += 1;
        }
        st.particulas = asset.particles.len() as u32;
        // 2) contatos entre peças
        let contatos = achar_contatos(&asset.particles, &dono, &mut st);
        st.contatos = contatos.len() as u32;
        // 3) ligações pelo ligante de cada par
        let mut defs: BTreeMap<String, LiganteDef> = BTreeMap::new();
        let mut pai: Vec<usize> = (0..self.pecas.len()).collect();
        fn raiz(pai: &mut [usize], mut x: usize) -> usize {
            while pai[x] != x {
                pai[x] = pai[pai[x]];
                x = pai[x];
            }
            x
        }
        for (&(pa, pb), pares) in &contatos {
            let Some(uso) = self.uso_para(pa as usize, pb as usize) else {
                continue;
            };
            let nome = uso.ligante().to_string();
            let def = *defs.entry(nome.clone()).or_insert_with(|| {
                registry
                    .and_then(|r| r.ligante_por_nome(&nome))
                    .or_else(|| materials::builtin_ligante(&nome))
                    .unwrap_or_else(|| {
                        st.ligantes_desconhecidos.push(nome.clone());
                        LiganteDef::default()
                    })
            });
            let idx = asset.material_index(&nome);
            let kind = DistanceKind::Ligante(sim_core::MaterialId(idx));
            let criadas: Vec<LigacaoCriada> = match &uso {
                UsoLigante::Junta(_) => ligacao::junta(&asset.particles, pares, &def),
                UsoLigante::Pontos(_, n) => ligacao::pontos(
                    &asset.particles,
                    pares,
                    &faixa[pa as usize],
                    &faixa[pb as usize],
                    (*n).max(1),
                    &def,
                ),
            };
            if criadas.is_empty() {
                continue;
            }
            let (ca, cb) = (
                self.pecas[pa as usize].conjunto,
                self.pecas[pb as usize].conjunto,
            );
            let separa = self.separadas.contains(&(ca.min(cb), ca.max(cb)))
                && !self.explicitas.contains_key(&(pa as usize, pb as usize));
            if rigida[pa as usize] && rigida[pb as usize] && !separa {
                let (ra, rb) = (raiz(&mut pai, pa as usize), raiz(&mut pai, pb as usize));
                if ra != rb {
                    pai[ra.max(rb)] = ra.min(rb);
                }
            }
            st.juntas += 1;
            *st.ligacoes.entry(nome).or_insert(0) += criadas.len() as u32;
            st.total_ligacoes += criadas.len() as u32;
            for c in criadas {
                asset.links.push(AssetLink {
                    a: c.a,
                    b: c.b,
                    kind,
                    stiffness: c.rigidez,
                    break_strain: c.deformacao,
                });
            }
        }
        // 4) grupos rígidos: um por componente de peças unidas por ligante (corpo composto que
        // se parte nas juntas rompidas), ou um por peça com `pecas_soltas`
        let mut grupo_da_raiz: BTreeMap<usize, usize> = BTreeMap::new();
        for pi in 0..self.pecas.len() {
            if !rigida[pi] {
                continue;
            }
            let chave = if self.pecas_soltas {
                pi
            } else {
                raiz(&mut pai, pi)
            };
            let g = *grupo_da_raiz.entry(chave).or_insert_with(|| {
                asset.shape_groups.push(AssetShapeGroup {
                    particles: Vec::new(),
                    stiffness: 1.0,
                    fracture: !self.pecas_soltas,
                });
                asset.shape_groups.len() - 1
            });
            asset.shape_groups[g].particles.extend(faixa[pi].clone());
            if let Some(v) = visual_de[pi] {
                asset.pecas[v].grupo = Some(g as u32);
            }
        }
        st.corpos = asset.shape_groups.len() as u32;
        st.ligantes_desconhecidos.sort();
        st.ligantes_desconhecidos.dedup();
        (asset, st)
    }
}

/// Profundidade de uma partícula local a partir da superfície física da peça.
fn profundidade(p: &Peca, l: Vec3) -> f32 {
    let m = p.meia_fisica();
    let d = (m - l.abs()).max(Vec3::ZERO);
    match p.forma {
        FormaPeca::Cilindro { raio, .. } => {
            let rad = (raio - Vec3::new(l.x, 0.0, l.z).length()).max(0.0);
            rad.min(d.y)
        }
        FormaPeca::Pano { .. } => 0.0,
        FormaPeca::Caixa { .. } => d.x.min(d.y).min(d.z),
    }
    .max(0.0)
}

/// Ligações de um pano `nx × nz` a partir da partícula `i0`: estruturais entre vizinhas (com
/// diagonais) e de dobra a dois passos. Devolve quantas.
fn pano_ligacoes(asset: &mut ParticleAsset, i0: u32, nx: u32, nz: u32) -> u32 {
    let id = |i: u32, k: u32| i0 + k * nx + i;
    let mut n = 0;
    // rasga por volta de 30% de alongamento; rigidez de lona grossa
    let (rig, rasgo) = (0.55, 0.3);
    for k in 0..nz {
        for i in 0..nx {
            if i + 1 < nx {
                asset.push_link(id(i, k), id(i + 1, k), rig, rasgo);
                n += 1;
            }
            if k + 1 < nz {
                asset.push_link(id(i, k), id(i, k + 1), rig, rasgo);
                n += 1;
            }
            if i + 1 < nx && k + 1 < nz {
                asset.push_link(id(i, k), id(i + 1, k + 1), rig * 0.8, rasgo * 1.5);
                n += 1;
            }
            for (di, dk) in [(2u32, 0u32), (0, 2)] {
                if i + di < nx && k + dk < nz {
                    asset.links.push(AssetLink {
                        a: id(i, k),
                        b: id(i + di, k + dk),
                        kind: DistanceKind::Bend,
                        stiffness: 0.2,
                        break_strain: f32::INFINITY,
                    });
                    n += 1;
                }
            }
        }
    }
    n
}

/// Pares de contato `(a, b, d)` por par de peças `(pa < pb)`, em ordem determinística.
pub(crate) type Contatos = BTreeMap<(u32, u32), Vec<(u32, u32, f32)>>;

fn achar_contatos(
    parts: &[AssetParticle],
    dono: &[u32],
    st: &mut EstatisticasConstrucao,
) -> Contatos {
    let mut out: Contatos = BTreeMap::new();
    if parts.is_empty() {
        return out;
    }
    let rmax = parts.iter().map(|p| p.radius).fold(0.0f32, f32::max);
    let cel = (2.0 * rmax * TOLERANCIA_CONTATO).max(1e-4);
    let chave = |x: Vec3| {
        let c = (x / cel).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    };
    let mut grade: BTreeMap<(i32, i32, i32), Vec<u32>> = BTreeMap::new();
    for (i, p) in parts.iter().enumerate() {
        grade.entry(chave(p.pos)).or_default().push(i as u32);
    }
    for (i, p) in parts.iter().enumerate() {
        let (cx, cy, cz) = chave(p.pos);
        let pi = dono[i];
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let Some(lista) = grade.get(&(cx + dx, cy + dy, cz + dz)) else {
                        continue;
                    };
                    for &j in lista {
                        let j = j as usize;
                        if j <= i || dono[j] == pi {
                            continue;
                        }
                        let q = &parts[j];
                        let d = (p.pos - q.pos).length();
                        let soma = p.radius + q.radius;
                        if d <= soma * TOLERANCIA_CONTATO {
                            if d < soma * LIMITE_SOBREPOSICAO {
                                st.sobreposicoes += 1;
                            }
                            let (pa, pb) = (pi, dono[j]);
                            let (k, par) = if pa < pb {
                                ((pa, pb), (i as u32, j as u32, d))
                            } else {
                                ((pb, pa), (j as u32, i as u32, d))
                            };
                            out.entry(k).or_default().push(par);
                        }
                    }
                }
            }
        }
    }
    for v in out.values_mut() {
        v.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)));
    }
    out
}

/// Tipo de uma peça do asset pela partícula (para estatísticas e exemplos).
pub fn tipo_da_particula(asset: &ParticleAsset, particula: u32) -> Option<TipoPeca> {
    asset
        .pecas
        .iter()
        .find(|v| v.particulas.binary_search(&particula).is_ok())
        .map(|v| v.tipo)
}
