//! Geração de mundo em escala: relevo, mar, rios, lagos, clima, biomas, assentamentos, estradas
//! com pontes, lotes de construção (prefabs), vegetação e rochas, a partir de um seed e de
//! parâmetros ([`WorldGenParams`]).
//!
//! Etapas (todas determinísticas; paralelas só onde a ordem é fixa):
//!
//! 1. **Relevo** ([`relief`]): massa continental por ruído com mar num lado sorteado, limiar do
//!    mar pelo quantil `fracao_oceano`, montanhas por ruído com cristas no interior.
//! 2. **Hidrologia** ([`hydro`]): *priority-flood* (Barnes et al. 2014) a partir do mar dá o
//!    nível preenchido e a direção de escoamento de toda célula (sempre para um vizinho de nível
//!    menor ou igual, terminando no mar); depressões fundas viram lagos; a acumulação de fluxo
//!    define os rios, traçados das cabeceiras até o mar, um lago ou a confluência com outro rio;
//!    os leitos são escavados com perfil monotônico.
//! 3. **Clima e biomas** ([`biome`]): temperatura com gradiente adiabático (6,5 °C/km), umidade
//!    pela base, pela distância à água e pela altitude, e bioma por temperatura, umidade,
//!    altitude e inclinação.
//! 4. **Assentamentos** ([`settle`]): aptidão (plano, água perto, bioma) e tamanho pela densidade
//!    de população e pela era; só na massa de terra principal.
//! 5. **Estradas** ([`roads`]): árvore geradora mínima + atalhos entre todas as vilas, cada
//!    aresta traçada por A* com custo de inclinação e bioma; mar e lago são intransponíveis;
//!    cada travessia de rio vira uma ponte explícita.
//! 6. **Lotes** ([`settle`]): mercado no centro, casas em anéis (madeira ou pedra pela era,
//!    bioma e recursos), pontes nas travessias, acampamentos e encontros nos ermos.
//! 7. **Regiões** ([`detail`]): o mundo é dividido em regiões quadradas; cada uma recebe o seu
//!    pedaço do relevo (bordas compartilhadas), dos rios e das estradas, os lotes e as árvores e
//!    rochas sorteadas pelo seed da região (sobrescrevível em
//!    [`WorldGenParams::sementes_regiao`]).
//!
//! [`WorldPlan::validate`] confere automaticamente os critérios de rios (descem e terminam
//! bem), estradas (todas as vilas ligadas, nada sobre água sem ponte) e biomas (compatíveis com
//! temperatura e altitude).

mod biome;
mod detail;
mod geom;
mod hydro;
mod map;
mod relief;
mod roads;
mod settle;
mod validate;

pub use biome::{Biome, BiomeLimits};
pub use map::MapImage;
pub use validate::{RelatorioCriterios, Violacao};

use crate::error::GenError;
use crate::rock::RockParams;
use crate::tree::TreeParams;
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::Heightfield;
use std::collections::BTreeMap;

/// Versão do formato de [`WorldGenParams`].
pub const WORLDGEN_FORMAT_VERSION: u32 = 1;

/// Índice "nenhum" nas tabelas por célula.
pub const NONE: u32 = u32::MAX;

/// Era do mundo: muda tamanho dos assentamentos, material das casas e das estradas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Era {
    /// Antiguidade: aldeias pequenas, madeira, trilhas de terra.
    Antiga,
    /// Idade média: vilas e algumas cidades, madeira e pedra, estradas de terra batida.
    #[default]
    Medieval,
    /// Era industrial: cidades maiores, pedra e telha de barro, estradas calçadas.
    Industrial,
}

impl Era {
    /// Valor do parâmetro `era` dos prefabs do projeto (`antiga`, `medieval`, `moderna`).
    pub fn prefab_era(self) -> &'static str {
        match self {
            Era::Antiga => "antiga",
            Era::Medieval => "medieval",
            Era::Industrial => "moderna",
        }
    }

    /// Fator de tamanho dos assentamentos.
    pub fn size_factor(self) -> f32 {
        match self {
            Era::Antiga => 0.6,
            Era::Medieval => 1.0,
            Era::Industrial => 1.6,
        }
    }

    /// Largura das estradas, m.
    pub fn road_width(self) -> f32 {
        match self {
            Era::Antiga => 2.5,
            Era::Medieval => 3.5,
            Era::Industrial => 5.0,
        }
    }

    /// Material das estradas (terra batida ou calçamento de pedra).
    pub fn road_material(self) -> &'static str {
        match self {
            Era::Antiga | Era::Medieval => "terra",
            Era::Industrial => "pedra",
        }
    }
}

/// Clima base do mundo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClimateParams {
    /// Temperatura média anual no nível do mar, °C.
    pub temperatura_media: f32,
    /// Umidade média, 0..1.
    pub umidade: f32,
    /// Latitude, graus (vai para o ambiente da cena).
    pub latitude: f32,
}

impl Default for ClimateParams {
    fn default() -> Self {
        Self {
            temperatura_media: 11.0,
            umidade: 0.55,
            latitude: 45.0,
        }
    }
}

/// Parâmetros do gerador de mundo (RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorldGenParams {
    /// Versão do formato.
    pub versao: u32,
    /// Seed do mundo.
    pub seed: u64,
    /// Lado do mundo quadrado, m (4000 = 16 km²).
    pub tamanho_m: f32,
    /// Lado da célula da grade, m.
    pub resolucao: f32,
    /// Clima base.
    pub clima: ClimateParams,
    /// Altura do nível do mar, m.
    pub nivel_do_mar: f32,
    /// Altitude máxima acima do mar, m.
    pub altura_max: f32,
    /// Profundidade máxima do mar, m.
    pub profundidade_mar: f32,
    /// Fração da área coberta pelo mar, 0..0,9.
    pub fracao_oceano: f32,
    /// Densidade de população, 0 (deserto) a 1 (densa).
    pub densidade_populacao: f32,
    /// Era.
    pub era: Era,
    /// Lado de uma região, m.
    pub tamanho_regiao_m: f32,
    /// Árvores por hectare na floresta mais densa (as outras se escalam por bioma).
    pub densidade_arvores: f32,
    /// Rochas por hectare em terreno rochoso.
    pub densidade_rochas: f32,
    /// Bacia mínima para virar rio, km².
    pub area_minima_rio_km2: f32,
    /// Seeds de detalhe por região (`"x_z"` → seed): sorteiam de novo árvores e rochas da
    /// região sem mexer no relevo, nos rios, nas estradas nem nas vilas.
    pub sementes_regiao: BTreeMap<String, u64>,
}

impl Default for WorldGenParams {
    fn default() -> Self {
        Self {
            versao: WORLDGEN_FORMAT_VERSION,
            seed: 1,
            tamanho_m: 4000.0,
            resolucao: 8.0,
            clima: ClimateParams::default(),
            nivel_do_mar: 0.0,
            altura_max: 1700.0,
            profundidade_mar: 60.0,
            fracao_oceano: 0.22,
            densidade_populacao: 0.5,
            era: Era::Medieval,
            tamanho_regiao_m: 500.0,
            densidade_arvores: 5.0,
            densidade_rochas: 1.5,
            area_minima_rio_km2: 0.15,
            sementes_regiao: BTreeMap::new(),
        }
    }
}

impl WorldGenParams {
    /// Confere os parâmetros (e a versão).
    pub fn check(&self) -> Result<(), GenError> {
        crate::spec::migrate_version(self.versao)?;
        let bad = |m: &str| Err(GenError::InvalidParam(m.to_string()));
        if !(self.tamanho_m.is_finite() && self.tamanho_m >= 100.0) {
            return bad("tamanho_m precisa ser pelo menos 100 m");
        }
        if !(self.resolucao.is_finite() && self.resolucao >= 1.0) {
            return bad("resolucao precisa ser pelo menos 1 m");
        }
        if self.tamanho_m / self.resolucao > 4096.0 {
            return bad("grade grande demais: tamanho_m / resolucao passa de 4096");
        }
        if self.tamanho_regiao_m.is_nan() || self.tamanho_regiao_m < self.resolucao * 4.0 {
            return bad("tamanho_regiao_m precisa ter pelo menos 4 células");
        }
        if !(0.0..=0.9).contains(&self.fracao_oceano) {
            return bad("fracao_oceano fora de 0..0,9");
        }
        if !(self.altura_max > 1.0 && self.profundidade_mar > 0.5) {
            return bad("altura_max e profundidade_mar precisam ser positivas");
        }
        if !(0.0..=1.0).contains(&self.densidade_populacao) {
            return bad("densidade_populacao fora de 0..1");
        }
        Ok(())
    }

    /// Lê de RON (conferindo versão).
    pub fn from_ron(text: &str) -> Result<Self, GenError> {
        let mut p: Self = ron::from_str(text).map_err(|e| GenError::Ron(e.to_string()))?;
        p.versao = crate::spec::migrate_version(p.versao)?;
        Ok(p)
    }

    /// Escreve em RON legível.
    pub fn to_ron(&self) -> Result<String, GenError> {
        crate::spec::to_ron_pretty(self)
    }

    /// Seed de detalhe da região (sobrescrito ou derivado do seed do mundo).
    pub fn region_seed(&self, c: RegionCoord) -> u64 {
        match self.sementes_regiao.get(&c.key()) {
            Some(s) => *s,
            None => mix_seed(self.seed, ((c.x as u64) << 32) | c.z as u64),
        }
    }
}

/// Mistura determinística de seeds (SplitMix64).
pub fn mix_seed(a: u64, b: u64) -> u64 {
    let mut z = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Coordenada de região (`x` cresce em +X, `z` em +Z).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RegionCoord {
    /// Coluna.
    pub x: u32,
    /// Linha.
    pub z: u32,
}

impl RegionCoord {
    /// Nova coordenada.
    pub fn new(x: u32, z: u32) -> Self {
        Self { x, z }
    }

    /// Id da região na cena (`r_<x>_<z>`).
    pub fn id(&self) -> String {
        format!("r_{}_{}", self.x, self.z)
    }

    /// Chave em [`WorldGenParams::sementes_regiao`] (`"<x>_<z>"`).
    pub fn key(&self) -> String {
        format!("{}_{}", self.x, self.z)
    }

    /// Lê `r_<x>_<z>` (ou `<x>_<z>`).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.strip_prefix("r_").unwrap_or(s);
        let (a, b) = s.split_once('_')?;
        Some(Self::new(a.parse().ok()?, b.parse().ok()?))
    }
}

/// Grade do mundo: amostras nos vértices, `n × n`, de `(0, 0)` a `(tamanho, tamanho)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldGrid {
    /// Amostras por lado.
    pub n: usize,
    /// Lado da célula, m.
    pub celula: f32,
    /// Lado do mundo, m.
    pub tamanho: f32,
    /// Células por lado de região.
    pub celulas_por_regiao: usize,
    /// Regiões por lado.
    pub regioes: u32,
}

impl WorldGrid {
    /// Grade dos parâmetros.
    pub fn new(p: &WorldGenParams) -> Self {
        let cells = (p.tamanho_m / p.resolucao).round().max(4.0) as usize;
        let celula = p.tamanho_m / cells as f32;
        let k = (p.tamanho_regiao_m / celula).round().max(4.0) as usize;
        Self {
            n: cells + 1,
            celula,
            tamanho: p.tamanho_m,
            celulas_por_regiao: k,
            regioes: cells.div_ceil(k) as u32,
        }
    }

    /// Total de amostras.
    pub fn len(&self) -> usize {
        self.n * self.n
    }

    /// Sem amostras (nunca).
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// Índice linear de `(i, j)`.
    pub fn idx(&self, i: usize, j: usize) -> usize {
        j * self.n + i
    }

    /// `(i, j)` de um índice.
    pub fn ij(&self, k: usize) -> (usize, usize) {
        (k % self.n, k / self.n)
    }

    /// Posição (x, z) da amostra.
    pub fn pos(&self, i: usize, j: usize) -> Vec2 {
        Vec2::new(i as f32 * self.celula, j as f32 * self.celula)
    }

    /// Posição (x, z) do índice.
    pub fn pos_k(&self, k: usize) -> Vec2 {
        let (i, j) = self.ij(k);
        self.pos(i, j)
    }

    /// Amostra mais próxima de (x, z).
    pub fn nearest(&self, x: f32, z: f32) -> usize {
        let i = (x / self.celula).round().clamp(0.0, (self.n - 1) as f32) as usize;
        let j = (z / self.celula).round().clamp(0.0, (self.n - 1) as f32) as usize;
        self.idx(i, j)
    }

    /// Lado de uma região, m.
    pub fn region_size(&self) -> f32 {
        self.celulas_por_regiao as f32 * self.celula
    }

    /// Região que contém o ponto (x, z).
    pub fn region_of(&self, x: f32, z: f32) -> RegionCoord {
        let r = self.region_size();
        let m = self.regioes.saturating_sub(1) as f32;
        RegionCoord::new(
            (x / r).floor().clamp(0.0, m) as u32,
            (z / r).floor().clamp(0.0, m) as u32,
        )
    }

    /// Faixa de amostras da região (inclusiva, bordas compartilhadas com as vizinhas).
    pub fn region_samples(&self, c: RegionCoord) -> (usize, usize, usize, usize) {
        let k = self.celulas_por_regiao;
        let last = self.n - 1;
        let i0 = (c.x as usize * k).min(last);
        let j0 = (c.z as usize * k).min(last);
        (
            i0,
            ((c.x as usize + 1) * k).min(last),
            j0,
            ((c.z as usize + 1) * k).min(last),
        )
    }

    /// Cantos mínimo e máximo (x, z) da região.
    pub fn region_bounds(&self, c: RegionCoord) -> (Vec2, Vec2) {
        let (i0, i1, j0, j1) = self.region_samples(c);
        (self.pos(i0, j0), self.pos(i1, j1))
    }

    /// Todas as regiões, em ordem (z, x).
    pub fn all_regions(&self) -> Vec<RegionCoord> {
        let mut v = Vec::with_capacity((self.regioes * self.regioes) as usize);
        for z in 0..self.regioes {
            for x in 0..self.regioes {
                v.push(RegionCoord::new(x, z));
            }
        }
        v
    }

    /// Vizinhos (8) de um índice, em ordem fixa, com a distância em m.
    pub fn neighbors8(&self, k: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        const D: [(i64, i64); 8] = [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ];
        let (i, j) = self.ij(k);
        let n = self.n as i64;
        let c = self.celula;
        D.iter().filter_map(move |&(di, dj)| {
            let (a, b) = (i as i64 + di, j as i64 + dj);
            (a >= 0 && b >= 0 && a < n && b < n).then(|| {
                let d = if di != 0 && dj != 0 {
                    c * std::f32::consts::SQRT_2
                } else {
                    c
                };
                (b as usize * self.n + a as usize, d)
            })
        })
    }
}

/// Como termina um rio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiverEnd {
    /// Desemboca no mar.
    Mar,
    /// Termina num lago (id).
    Lago(usize),
    /// Encontra outro rio (id).
    Confluencia(usize),
}

/// Rio: polilinha da cabeceira à foz, com nível da água sempre não crescente.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct River {
    /// Id.
    pub id: usize,
    /// Pontos (x, nível da água, z), da cabeceira à foz.
    pub pontos: Vec<Vec3>,
    /// Largura em cada ponto, m.
    pub larguras: Vec<f32>,
    /// Vazão em cada ponto, m³/s.
    pub vazoes: Vec<f32>,
    /// Fim.
    pub fim: RiverEnd,
    /// Lago onde nasce (sangradouro), se for o caso.
    pub nasce_em_lago: Option<usize>,
    /// Células da grade percorridas (da cabeceira à foz, incluindo a célula de chegada).
    pub celulas: Vec<u32>,
}

/// Lago: área plana de água no nível de transbordo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lake {
    /// Id.
    pub id: usize,
    /// Nível da água, m.
    pub nivel: f32,
    /// Células cobertas (índices crescentes).
    pub celulas: Vec<u32>,
    /// Contorno externo (x, z), anti-horário, simplificado.
    pub contorno: Vec<Vec2>,
    /// Área, m².
    pub area_m2: f32,
    /// Centro (média das células).
    pub centro: Vec2,
    /// Profundidade máxima, m.
    pub profundidade_max: f32,
    /// Fundo mais baixo, m.
    pub fundo: f32,
}

/// Tipo de assentamento.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettlementKind {
    /// Vila.
    Vila,
    /// Cidade.
    Cidade,
}

/// Vila ou cidade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settlement {
    /// Id.
    pub id: usize,
    /// Nome (`vila_3`, `cidade_0`).
    pub nome: String,
    /// Tipo.
    pub tipo: SettlementKind,
    /// Centro (praça).
    pub centro: Vec3,
    /// Casas planejadas.
    pub casas: u32,
    /// Bioma do centro.
    pub bioma: Biome,
    /// Material das casas (`madeira` ou `pedra`).
    pub material: String,
    /// Raio ocupado, m.
    pub raio: f32,
}

/// Ponte de estrada sobre um rio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bridge {
    /// Id.
    pub id: usize,
    /// Estrada que a criou.
    pub estrada: usize,
    /// Rio atravessado.
    pub rio: Option<usize>,
    /// Centro do vão (no nível das margens).
    pub centro: Vec3,
    /// Direção da travessia no plano (x, z), unitária.
    pub direcao: Vec2,
    /// Vão entre as margens secas, m.
    pub vao: f32,
    /// Margem de entrada.
    pub inicio: Vec3,
    /// Margem de saída.
    pub fim: Vec3,
}

/// Estrada entre dois assentamentos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Road {
    /// Id.
    pub id: usize,
    /// Assentamento de origem.
    pub a: usize,
    /// Assentamento de destino.
    pub b: usize,
    /// Traçado (simplificado, sem cortar água).
    pub pontos: Vec<Vec3>,
    /// Largura, m.
    pub largura: f32,
    /// Material do leito.
    pub material: String,
    /// Pontes desta estrada.
    pub pontes: Vec<usize>,
    /// Comprimento, m.
    pub comprimento: f32,
    /// Células do caminho do A* (da origem ao destino).
    pub celulas: Vec<u32>,
}

/// Valor de parâmetro de prefab.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LotParam {
    /// Texto.
    Texto(String),
    /// Inteiro.
    Inteiro(i64),
    /// Real.
    Real(f64),
    /// Booleano.
    Bool(bool),
}

/// Lote de construção: um prefab da biblioteca com parâmetros e posição.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    /// Id local (único no mundo, sem `/`).
    pub id: String,
    /// Nome do prefab (`casa`, `mercado`, `acampamento`, `ponte`, `encontro_inimigos`).
    pub prefab: String,
    /// Parâmetros.
    pub params: BTreeMap<String, LotParam>,
    /// Posição.
    pub pos: Vec3,
    /// Rotação em torno de Y, rad.
    pub rot_y: f32,
    /// Escala.
    pub escala: Vec3,
    /// Assentamento dono.
    pub assentamento: Option<usize>,
    /// Bioma do lugar.
    pub bioma: Biome,
}

/// Árvore posicionada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TreePlacement {
    /// Base do tronco.
    pub pos: Vec3,
    /// Rotação em Y, rad.
    pub rot_y: f32,
    /// Parâmetros do gerador de árvore.
    pub params: TreeParams,
    /// Bioma.
    pub bioma: Biome,
}

/// Rocha posicionada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RockPlacement {
    /// Centro da base.
    pub pos: Vec3,
    /// Rotação em Y, rad.
    pub rot_y: f32,
    /// Parâmetros do gerador de rocha.
    pub params: RockParams,
    /// Bioma.
    pub bioma: Biome,
}

/// Nascente de rio.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Spring {
    /// Rio.
    pub rio: usize,
    /// Posição (na água).
    pub pos: Vec3,
    /// Vazão inicial, L/s.
    pub vazao_l_s: f32,
}

/// Pedaço de polilinha (rio ou estrada) dentro de uma região.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PolylinePiece {
    /// Rio ou estrada de origem.
    pub origem: usize,
    /// Pontos.
    pub pontos: Vec<Vec3>,
    /// Largura em cada ponto, m.
    pub larguras: Vec<f32>,
    /// Material (água ou leito da estrada).
    pub material: String,
}

/// Conteúdo de uma região.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RegionPlan {
    /// Coordenada.
    pub coord: RegionCoord,
    /// Canto mínimo (x, z).
    pub min: Vec2,
    /// Canto máximo (x, z).
    pub max: Vec2,
    /// Seed de detalhe usado.
    pub seed: u64,
    /// Relevo da região (bordas iguais às das vizinhas). `origin` = canto mínimo.
    pub relevo: Heightfield,
    /// Bioma mais comum.
    pub bioma_dominante: Biome,
    /// Células por bioma.
    pub biomas: BTreeMap<Biome, u32>,
    /// Material de superfície do terreno.
    pub material_terreno: String,
    /// Árvores.
    pub arvores: Vec<TreePlacement>,
    /// Rochas.
    pub rochas: Vec<RockPlacement>,
    /// Lotes (casas, mercados, pontes, acampamentos, encontros).
    pub lotes: Vec<Lot>,
    /// Pedaços de rio.
    pub rios: Vec<PolylinePiece>,
    /// Pedaços de estrada.
    pub estradas: Vec<PolylinePiece>,
    /// Lagos cujo centro está na região.
    pub lagos: Vec<usize>,
    /// Nascentes.
    pub nascentes: Vec<Spring>,
}

/// Plano do mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldPlan {
    /// Parâmetros usados.
    pub params: WorldGenParams,
    /// Grade.
    pub grade: WorldGrid,
    /// Alturas finais (com leitos escavados), m.
    pub alturas: Vec<f32>,
    /// Temperatura média anual por célula, °C.
    pub temperatura: Vec<f32>,
    /// Umidade por célula, 0..1.
    pub umidade: Vec<f32>,
    /// Inclinação por célula, graus.
    pub inclinacao: Vec<f32>,
    /// Bioma por célula.
    pub biomas: Vec<Biome>,
    /// Rio que ocupa a célula (ou [`NONE`]).
    pub rio_em: Vec<u32>,
    /// Lago que cobre a célula (ou [`NONE`]).
    pub lago_em: Vec<u32>,
    /// Célula de mar.
    pub mar: Vec<bool>,
    /// Rios.
    pub rios: Vec<River>,
    /// Lagos.
    pub lagos: Vec<Lake>,
    /// Assentamentos.
    pub assentamentos: Vec<Settlement>,
    /// Estradas.
    pub estradas: Vec<Road>,
    /// Pontes.
    pub pontes: Vec<Bridge>,
    /// Lotes de todo o mundo.
    pub lotes: Vec<Lot>,
    /// Regiões (vazio num plano parcial de [`generate_region`]).
    pub regioes: Vec<RegionPlan>,
}

/// Estatísticas resumidas do plano.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldStats {
    /// Células por bioma.
    pub biomas: BTreeMap<Biome, usize>,
    /// Rios.
    pub rios: usize,
    /// Comprimento total dos rios, km.
    pub rios_km: f32,
    /// Lagos.
    pub lagos: usize,
    /// Vilas.
    pub vilas: usize,
    /// Cidades.
    pub cidades: usize,
    /// Estradas.
    pub estradas: usize,
    /// Comprimento total das estradas, km.
    pub estradas_km: f32,
    /// Pontes.
    pub pontes: usize,
    /// Casas.
    pub casas: usize,
    /// Lotes por prefab.
    pub lotes: BTreeMap<String, usize>,
    /// Árvores.
    pub arvores: usize,
    /// Rochas.
    pub rochas: usize,
    /// Altitude mínima e máxima, m.
    pub altitude: (f32, f32),
}

fn polyline_len(p: &[Vec3]) -> f32 {
    p.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

impl WorldPlan {
    /// Gera o plano completo (todas as regiões, em paralelo e em ordem fixa).
    pub fn generate(params: &WorldGenParams) -> Result<WorldPlan, GenError> {
        let mut plan = Self::skeleton(params)?;
        let coords = plan.grade.all_regions();
        let aux = detail::aux(&plan);
        let regions: Vec<RegionPlan> = coords
            .par_iter()
            .map(|c| detail::region_with(&plan, &aux, *c))
            .collect();
        plan.regioes = regions;
        Ok(plan)
    }

    /// Estrutura global (relevo, água, clima, biomas, vilas, estradas, lotes) sem as regiões.
    pub fn skeleton(params: &WorldGenParams) -> Result<WorldPlan, GenError> {
        params.check()?;
        let grade = WorldGrid::new(params);
        let raw = relief::heights(params, &grade);
        let mar = relief::ocean_mask(&raw, params.nivel_do_mar, &grade);
        let h = hydro::run(params, &grade, raw, &mar);
        let clima = biome::climate(params, &grade, &h.alturas, &mar, &h.rio_em, &h.lago_em);
        let mut plan = WorldPlan {
            params: params.clone(),
            grade,
            alturas: h.alturas,
            temperatura: clima.temperatura,
            umidade: clima.umidade,
            inclinacao: clima.inclinacao,
            biomas: clima.biomas,
            rio_em: h.rio_em,
            lago_em: h.lago_em,
            mar,
            rios: h.rios,
            lagos: h.lagos,
            assentamentos: Vec::new(),
            estradas: Vec::new(),
            pontes: Vec::new(),
            lotes: Vec::new(),
            regioes: Vec::new(),
        };
        plan.assentamentos = settle::choose(&plan, &clima.dist_doce, &clima.dist_mar);
        let (estradas, pontes) = roads::build(&plan);
        plan.estradas = estradas;
        plan.pontes = pontes;
        plan.lotes = settle::layout(&plan, &clima.dist_doce);
        Ok(plan)
    }

    /// Conteúdo de uma região (mesmo resultado que a região correspondente de
    /// [`WorldPlan::generate`]).
    pub fn region_plan(&self, c: RegionCoord) -> RegionPlan {
        detail::region(self, c)
    }

    /// Região já gerada.
    pub fn region(&self, c: RegionCoord) -> Option<&RegionPlan> {
        self.regioes.iter().find(|r| r.coord == c)
    }

    /// Hash blake3 do plano inteiro (postcard), primeiros 8 bytes. Mesmo seed e mesmos
    /// parâmetros → mesmo hash.
    pub fn plan_hash(&self) -> u64 {
        let h = self.plan_hash_bytes();
        u64::from_le_bytes([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]])
    }

    /// Hash blake3 completo do plano.
    pub fn plan_hash_bytes(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        // postcard não falha com estes tipos; se falhasse, o hash ainda distinguiria pelo erro
        match postcard::to_allocvec(self) {
            Ok(bytes) => {
                hasher.update(&bytes);
            }
            Err(e) => {
                hasher.update(e.to_string().as_bytes());
            }
        }
        *hasher.finalize().as_bytes()
    }

    /// Altura bilinear no ponto (x, z).
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let g = &self.grade;
        let fx = (x / g.celula).clamp(0.0, (g.n - 1) as f32);
        let fz = (z / g.celula).clamp(0.0, (g.n - 1) as f32);
        let (i, j) = (fx.floor() as usize, fz.floor() as usize);
        let (i1, j1) = ((i + 1).min(g.n - 1), (j + 1).min(g.n - 1));
        let (tx, tz) = (fx - i as f32, fz - j as f32);
        let h = |a: usize, b: usize| self.alturas[g.idx(a, b)];
        let a = h(i, j) + (h(i1, j) - h(i, j)) * tx;
        let b = h(i, j1) + (h(i1, j1) - h(i, j1)) * tx;
        a + (b - a) * tz
    }

    /// Bioma no ponto (x, z).
    pub fn biome_at(&self, x: f32, z: f32) -> Biome {
        self.biomas[self.grade.nearest(x, z)]
    }

    /// Há água (mar, lago ou rio) na célula mais próxima de (x, z).
    pub fn is_water_at(&self, x: f32, z: f32) -> bool {
        let k = self.grade.nearest(x, z);
        self.mar[k] || self.lago_em[k] != NONE || self.rio_em[k] != NONE
    }

    /// Confere os critérios de rios, estradas e biomas.
    pub fn validate(&self) -> RelatorioCriterios {
        validate::validate(self)
    }

    /// Imagem do mapa (biomas sombreados, água, rios, estradas, pontes, vilas), `escala`
    /// pixels por célula.
    pub fn render_map(&self, escala: u32) -> MapImage {
        map::render(self, escala.max(1))
    }

    /// Estatísticas.
    pub fn stats(&self) -> WorldStats {
        let mut s = WorldStats::default();
        for b in &self.biomas {
            *s.biomas.entry(*b).or_insert(0) += 1;
        }
        s.rios = self.rios.len();
        s.rios_km = self
            .rios
            .iter()
            .map(|r| polyline_len(&r.pontos))
            .sum::<f32>()
            / 1000.0;
        s.lagos = self.lagos.len();
        s.vilas = self
            .assentamentos
            .iter()
            .filter(|a| a.tipo == SettlementKind::Vila)
            .count();
        s.cidades = self.assentamentos.len() - s.vilas;
        s.estradas = self.estradas.len();
        s.estradas_km = self.estradas.iter().map(|r| r.comprimento).sum::<f32>() / 1000.0;
        s.pontes = self.pontes.len();
        for l in &self.lotes {
            *s.lotes.entry(l.prefab.clone()).or_insert(0) += 1;
        }
        s.casas = s.lotes.get("casa").copied().unwrap_or(0);
        s.arvores = self.regioes.iter().map(|r| r.arvores.len()).sum();
        s.rochas = self.regioes.iter().map(|r| r.rochas.len()).sum();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for h in &self.alturas {
            lo = lo.min(*h);
            hi = hi.max(*h);
        }
        s.altitude = (lo, hi);
        s
    }
}

/// Gera só uma região, consistente com [`WorldPlan::generate`]: calcula a estrutura global
/// (relevo, água, vilas, estradas) e o detalhe da região pedida.
pub fn generate_region(params: &WorldGenParams, c: RegionCoord) -> Result<RegionPlan, GenError> {
    let plan = WorldPlan::skeleton(params)?;
    if c.x >= plan.grade.regioes || c.z >= plan.grade.regioes {
        return Err(GenError::InvalidParam(format!(
            "região {} fora do mundo ({} x {} regiões)",
            c.id(),
            plan.grade.regioes,
            plan.grade.regioes
        )));
    }
    Ok(plan.region_plan(c))
}
