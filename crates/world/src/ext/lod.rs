//! Extensão `"lod"`: níveis de detalhe do `sim-lod` no mundo.
//!
//! Cada região da grade ([`sim_lod::RegionGrid`], colunas de `tamanho_regiao` m em 3D, faixas
//! em 2D, alinhada aos limites da simulação por [`region_grid`]) fica num de três níveis ([`LodLevel`]) pela distância aos focos — câmera ativa,
//! entidades com etiqueta `jogador`/`player` e focos extras ([`World::lod_set_focus`]) — com a
//! histerese da [`LodPolicy`]:
//!
//! - **ativo**: partículas no `Sim` principal;
//! - **reduzido**: partículas soltas fundidas num `Sim` próprio da região
//!   ([`sim_lod::ReducedRegion`]) que avança a cada `k` passos com `dt × k`, com as transições
//!   de material aplicadas (motor próprio por região, mesmas regras da extensão `materiais`) e a
//!   temperatura ambiente do clima da região; os corpos importantes (construções, árvores e
//!   rochas; os articulados, só com todas as partículas abaixo de 1 m/s) ficam **congelados** fora do `Sim`
//!   da região (não custam passo; voltam idênticos ao subir e entram guardados no resumo ao agregar). Se um
//!   deles ainda se mexe, a região espera ativa até ele parar, por no máximo [`ESPERA_PASSOS`]; se está em chamas,
//!   até o fogo acabar, por no máximo [`FOGO_PASSOS`], e depois segue queimando no `Sim` da região, sem congelar;
//! - **agregado**: números por região ([`sim_lod::RegionSummary`]) evoluindo no
//!   [`sim_lod::AggregateWorld`] com o clima do mundo ([`WorldClimateSource`]) e o terreno dos
//!   colisores ([`ColliderTerrain`]).
//!
//! Corpos com espécie (extensão `corpos`, sem etiqueta de jogador ou `importante`) viram
//! população no agregado e voltam como corpos novos ([`sim_lod::PopulationHooks`]); objetos
//! com forma (assets ligados, corpos importantes) são preservados inteiros e voltam com o mesmo
//! `BodyId`. Regiões agregadas longe dos focos vão para o disco ([`sim_lod::RegionStore`] em
//! `<projeto>/.evengia/regioes/<cena>/<instância>/`; sem projeto, ficam numa área de memória)
//! e voltam quando os focos se aproximam.
//!
//! **O mundo nasce no nível certo** ([`LodConfig::adiar_longe`]): ao montar o mundo, as
//! entidades com partículas (geradores de forma, SDF, assets, corpos) em regiões que não seriam
//! ativas pelos focos da cena (câmera ativa e jogador, nas transformações autorais) ficam
//! **adormecidas** — na lista de entidades com definição e transformação, sem partículas, corpo
//! nem filhos ([`crate::WorldExtension::defer_entities`]). Uma região só com adormecidas conta
//! como "em disco" (o conteúdo dela está no arquivo da cena). Quando a região sobe para
//! reduzido ou ativo, as entidades são construídas como na montagem
//! ([`World::build_deferred`]) e a região segue o caminho normal (reduzida: as partículas vão
//! para o `Sim` da região). Antes de uma era, as regiões adormecidas são construídas e
//! agregadas uma a uma. Terreno e colisores estáticos sempre são construídos.
//!
//! **Construção distribuída** ([`LodConfig::orcamento_construcao`]): as entidades adormecidas
//! de geradores e SDF (casas, árvores, rochas, água) das regiões agregadas a menos de
//! `politica.reduced_radius + margem_construcao` dos focos entram numa fila e são construídas
//! poucas por passo (as mais perto primeiro, até o orçamento de partículas, pelo menos uma) e
//! guardadas logo no resumo da região, como numa região agregada com construções. A região só
//! sobe para reduzido quando não sobra nada dela na fila, e a subida fica barata (as guardadas
//! paradas viram congeladas sem passar pelo `Sim` principal). Uma região que sobe direto para
//! reduzido com entidades adormecidas que não vão na fila (corpos) as constrói e as leva para
//! a região reduzida (paradas congeladas, o resto no `Sim` dela), sem passar pelo nível ativo;
//! só uma região que precisa ficar ativa constrói tudo na hora.
//!
//! **Fora do passo**: codificar, gravar e ler regiões e gerar a forma das entidades da fila correm
//! em tarefas ([`crate::Tarefa`]); o passo em que cada resultado entra é marcado no pedido
//! ([`ATRASO_DISCO`], [`ATRASO_PREPARO`]) e vai no snapshot. As regiões reduzidas avançam em
//! paralelo numa tarefa, entre dois passos marcados; cada uma vê a água das
//! vizinhas junto da divisa, e a que cruza passa para a outra. As que têm tudo dormindo não custam
//! passo até chover, o ar mudar de temperatura ou chegar partícula. A câmera e os outros focos só escolhem níveis: não acordam ninguém.
//!
//! **Volta da água**: uma região que sobe de reduzido para ativo entra logo com os corpos, as construções e os
//! grãos que não saíram do lugar. O resto do material solto precisa ser separado e assentado
//! ([`sim_lod::Volta`]): a conta corre numa tarefa e ele entra num passo marcado pela quantidade de partículas
//! ([`atraso_da_volta`]). Até lá aparece como estava no nível reduzido, parado. A subida começa
//! [`ANTECEDENCIA_VOLTA`] m antes do raio do nível ativo. O save guarda o resultado da conta.
//!
//! **Streaming incremental**: cada passo faz no máximo [`LodConfig::orcamento_subidas`] subidas
//! de nível (as regiões mais perto dos focos primeiro), [`LodConfig::orcamento_descidas`]
//! descidas (as mais longe primeiro) e [`LodConfig::orcamento_disco`] leituras e gravações de
//! região; o que sobra fica para o passo seguinte, que decide de novo (também decide quando
//! um foco pula mais de meia região). Um projeto escolhe tamanho de região, raios e orçamentos
//! em `configuracoes.lod` do `projeto.evengia.ron` ([`project_lod_config`]).
//!
//! O gerenciador é uma versão serializável do [`sim_lod::LodManager`] montada com as mesmas
//! peças públicas do `sim-lod` (agregação, desagregação, regiões reduzidas, contabilidade e
//! política): o `LodManager` não expõe o estado interno para o snapshot nem os `Sim` reduzidos
//! para as transições de material. Tudo — níveis, regiões reduzidas, motores de transição,
//! agregado, população pendente, regiões em disco (embutidas no blob), sorteios — vai no
//! snapshot e no hash do mundo.
//!
//! Eras ([`crate::eras`]): `on_fast_forward` agrega tudo e avança o agregado; de tempos em
//! tempos uma região sobe para o nível ativo e é simulada de verdade
//! ([`LodExtension::begin_sample`]/[`LodExtension::end_sample`]) para recalibrar os tempos de
//! relaxamento do modelo agregado.

use crate::WorldResult;
use crate::camera::{CameraDef, CameraMode, OrbitCenter};
use crate::climate::Climate;
use crate::clock::WorldClock;
use crate::ext::assets::AssetsExtension;
use crate::ext::corpos::{BodiesExtension, PopulationTemplate, SpawnedIndividual};
use crate::ext::hash_bytes;
use crate::ext::materiais::MaterialsExtension;
use crate::scene::SceneGame;
use crate::snapshot::EstadoAdiado;
use crate::tarefa::Tarefa;
use crate::value::Value;
use crate::world::{World, WorldEvent, WorldExtension};
use glam::{Quat, Vec2, Vec3};
use materials::{MaterialRegistry, RuleSet, TransitionEngine};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{
    Aabb, BodyId, Collider, DetRng, Dim, Motor, ParticleFlags, Phase, Sim, StaticCollider,
    Transform,
};
use sim_lod::{
    AggregateOptions, AggregateWorld, ClimateSource, DisaggregateOptions, DisaggregateReport,
    Ledger, LodContext, LodLevel, LodPolicy, LodReport, PopulationGroup, PopulationHooks,
    PreservedSet, ReducedRegion, Region, RegionClimate, RegionCoord, RegionGrid, RegionStore,
    RegionSummary, SpeciesParams, TerrainHeight, TransitionRecord, Volta, aggregate,
    aggregate_loose, disaggregate, encaixar_soltas, particles_of_region, separar_soltas,
};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Nome da extensão (chave do blob no snapshot).
pub const NAME: &str = "lod";

/// Versão do blob do snapshot (a 1, sem [`Extra`], a 2, com [`ExtraV2`], a 3, com a simulação 2, a 4,
/// sem as originais das fundidas, a 5, sem as voltas em andamento, e a 6, sem as regiões que esperam, ainda
/// são lidas).
const BLOB_VERSION: u32 = 7;

/// Configuração dos níveis de detalhe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LodConfig {
    /// Lado das regiões, m.
    pub tamanho_regiao: f32,
    /// Distâncias por nível, histerese, passo do reduzido e streaming.
    pub politica: LodPolicy,
    /// Pasta das regiões em disco (`None` = `<projeto>/.evengia/regioes`; sem projeto, memória).
    pub pasta_regioes: Option<PathBuf>,
    /// Parâmetros das espécies na população agregada (nome → parâmetros).
    pub especies: BTreeMap<String, SpeciesParams>,
    /// Máximo de indivíduos recriados como corpos por região e troca de nível (o resto fica
    /// como população pendente).
    pub max_individuos_por_regiao: u32,
    /// A cada quantos passos os níveis das regiões são decididos de novo pelos focos (as
    /// partículas soltas são conferidas a cada `politica.stray_check_every`). Também decide
    /// no passo seguinte quando a decisão anterior parou no orçamento ou quando um foco pulou
    /// mais de meia região.
    pub decidir_a_cada: u32,
    /// O mundo nasce no nível certo: ao montar, as entidades com partículas que ficam em
    /// regiões que não seriam ativas ficam **adormecidas** — entram na lista de entidades
    /// (definição, transformação, etiquetas) sem partículas nem corpo, e são construídas quando
    /// a região delas sobe para reduzido ou ativo (ou antes de uma era). Sem isto, tudo é
    /// construído na abertura e as regiões longe são agregadas no primeiro passo.
    pub adiar_longe: bool,
    /// Máximo de regiões que sobem de nível por passo (desagregar, acordar entidades), as mais
    /// perto dos focos primeiro; o resto fica para os passos seguintes (0 = sem limite).
    pub orcamento_subidas: u32,
    /// Máximo de regiões que descem de nível por passo, as mais longe primeiro (0 = sem
    /// limite).
    pub orcamento_descidas: u32,
    /// Máximo de regiões lidas do disco e de regiões gravadas nele por passo (0 = sem limite).
    pub orcamento_disco: u32,
    /// Máximo de partículas soltas que uma região cria ao sair do agregado (0 = sem limite):
    /// passando disso, as soltas voltam maiores (mesma massa). Uma região que juntou décadas
    /// de água e biomassa numa era não volta com centenas de milhares de partículas.
    pub max_particulas_soltas: u32,
    /// Máximo de partículas construídas por passo pela fila de construção (entidades
    /// adormecidas de geradores e SDF das regiões agregadas perto dos focos, as mais perto
    /// primeiro, pelo menos uma por passo), guardadas no resumo da região até ela subir. 0 =
    /// desligado: as entidades de uma região são construídas todas no passo em que ela sobe.
    pub orcamento_construcao: u32,
    /// Margem além de `politica.reduced_radius` em que as entidades adormecidas já entram na
    /// fila de construção, m (construídas antes de a região precisar subir).
    pub margem_construcao: f32,
    /// Máximo de partículas de corpos parados (construções, árvores, rochas) que entram no `Sim` por
    /// passo; um corpo maior entra em fatias e só passa a valer inteiro ([`crate::entrada`]). 0 =
    /// sem limite.
    pub teto_entrada: u32,
}

impl Default for LodConfig {
    fn default() -> Self {
        Self {
            tamanho_regiao: 16.0,
            politica: LodPolicy::default(),
            pasta_regioes: None,
            especies: BTreeMap::new(),
            max_individuos_por_regiao: 4,
            decidir_a_cada: 10,
            adiar_longe: true,
            orcamento_subidas: 4,
            orcamento_descidas: 16,
            orcamento_disco: 16,
            max_particulas_soltas: 4000,
            orcamento_construcao: 20_000,
            margem_construcao: 16.0,
            teto_entrada: crate::entrada::TETO_PADRAO,
        }
    }
}

/// Chave das `configuracoes` do `projeto.evengia.ron` com a configuração dos níveis de detalhe
/// do projeto (campos de [`LodConfig`]; os que faltam ficam no padrão), por exemplo
/// `"lod": {"tamanho_regiao": 16.0, "politica": {"active_radius": 14.0, "reduced_radius": 40.0}}`.
pub const PROJECT_SETTING: &str = "lod";

/// Configuração dos níveis de detalhe de um projeto (ver [`PROJECT_SETTING`]). `None` sem
/// manifesto ou sem a chave; um valor inválido vira aviso no log (e fica o padrão).
pub fn project_lod_config(raiz: &Path) -> Option<LodConfig> {
    let arquivo = raiz.join(crate::project::MANIFEST_FILE);
    let texto = std::fs::read_to_string(&arquivo).ok()?;
    let manifesto = match crate::project::ProjectManifest::from_ron_str(&texto) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("lod: {}: {e}", arquivo.display());
            return None;
        }
    };
    let valor = manifesto.configuracoes.get(PROJECT_SETTING)?;
    match valor.deserialize_into::<LodConfig>() {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(
                "lod: configuracoes.{PROJECT_SETTING} de {} inválida ({e}); usando o padrão",
                arquivo.display()
            );
            None
        }
    }
}

/// Região para a visualização de níveis de detalhe (o `render` desenha as caixas).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LodRegionView {
    /// Coordenada.
    pub coord: RegionCoord,
    /// Caixa no mundo (em colunas, a faixa vertical vem dos limites da simulação).
    pub caixa: Aabb,
    /// Nível.
    pub nivel: LodLevel,
    /// Só em disco.
    pub em_disco: bool,
    /// Partículas (ativas: no `Sim` principal; reduzidas: no `Sim` da região; agregadas: 0).
    pub particulas: u64,
    /// Partículas originais representadas (reduzidas: fundidas contam pelo número original).
    pub representadas: u64,
    /// Massa total da região, kg (agregadas e reduzidas).
    pub massa_kg: f64,
}

/// Métricas dos níveis de detalhe.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LodMetrics {
    /// Regiões ativas.
    pub ativas: usize,
    /// Regiões reduzidas.
    pub reduzidas: usize,
    /// Regiões agregadas na memória.
    pub agregadas: usize,
    /// Regiões só em disco (inclui as que só têm entidades adormecidas, cujo conteúdo está no
    /// arquivo da cena).
    pub em_disco: usize,
    /// Partículas nos `Sim` reduzidos.
    pub particulas_reduzidas: u64,
    /// Partículas originais representadas pelas reduzidas (inclui as congeladas).
    pub representadas_reduzidas: u64,
    /// Trocas de nível desde a abertura.
    pub transicoes: u64,
    /// Maior erro relativo de massa numa troca.
    pub erro_massa_max: f64,
    /// Maior erro relativo de energia numa troca.
    pub erro_energia_max: f64,
    /// Partículas soltas levadas para regiões não ativas.
    pub soltas_absorvidas: u64,
    /// Regiões salvas em disco / carregadas.
    pub salvas: u64,
    /// Regiões carregadas do disco.
    pub carregadas: u64,
    /// Passos do gerenciador.
    pub passos: u64,
    /// Tempo do mundo agregado, anos.
    pub anos_agregado: f64,
    /// População agregada por espécie (inclui pendente).
    pub populacao: BTreeMap<String, f64>,
    /// Biomassa agregada, kg.
    pub biomassa_kg: f64,
    /// Água no agregado, kg.
    pub agua_kg: f64,
    /// Corpos recriados da população.
    pub individuos_criados: u64,
    /// Corpos absorvidos (população ou material solto).
    pub corpos_absorvidos: u64,
}

/// Resultado de uma amostragem de região durante uma era (recalibração do agregado).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    /// Região amostrada.
    pub regiao: RegionCoord,
    /// Anos do mundo no início da amostra.
    pub anos_mundo: f64,
    /// Passos de física simulados.
    pub passos: u32,
    /// Tempo simulado, s.
    pub duracao_s: f64,
    /// Partículas criadas na região.
    pub particulas: u64,
    /// Corpos recriados (população) durante a amostra.
    pub individuos: u64,
    /// Temperatura média: antes, prevista pelo agregado, observada na física, °C.
    pub temperatura: [f64; 3],
    /// Umidade média (índice): antes, prevista, observada.
    pub umidade: [f64; 3],
    /// Água na região: antes, prevista, observada, kg.
    pub agua_kg: [f64; 3],
    /// Tempo de relaxamento térmico do agregado depois da amostra, dias.
    pub relax_termico_dias: f64,
    /// Tempo de relaxamento da umidade depois da amostra, dias.
    pub relax_umidade_dias: f64,
}

/// Amostra em andamento.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Sample {
    coord: RegionCoord,
    antes: RegionSummary,
    t0_sim: f64,
    passo0: u64,
    anos: f64,
    particulas: u64,
    individuos: u64,
}

// ---------------------------------------------------------------------------------------------
// Clima e terreno do mundo para o sim-lod
// ---------------------------------------------------------------------------------------------

/// Clima do mundo por região: temperatura média com o ciclo sazonal (sem o diurno), umidade e
/// vento médios das células da região, precipitação instantânea ou a climatológica (a que
/// for maior) e estação de crescimento pela temperatura.
pub struct WorldClimateSource<'a> {
    clima: &'a Climate,
    relogio: &'a WorldClock,
    grade: &'a RegionGrid,
    chuva_base_mm_dia: f32,
}

impl<'a> WorldClimateSource<'a> {
    /// Fonte de clima para a grade de regiões.
    pub fn new(clima: &'a Climate, relogio: &'a WorldClock, grade: &'a RegionGrid) -> Self {
        let u = clima.base.umidade_base.clamp(0.0, 1.0);
        Self {
            clima,
            relogio,
            grade,
            chuva_base_mm_dia: 6.0 * u * u,
        }
    }
}

impl ClimateSource for WorldClimateSource<'_> {
    fn climate(&self, coord: RegionCoord, _time_s: f64) -> RegionClimate {
        let b = self.grade.bounds(coord);
        let centro = b.center();
        let s = self.clima.region_average(&b);
        let (media, _diurna, sazonal) = self
            .clima
            .temperature_terms(Vec2::new(centro.x, centro.z), self.relogio);
        let t = media + sazonal;
        let dia = self.relogio.day_of_year() as f32;
        let modulacao = 1.0 + 0.4 * (std::f32::consts::TAU * (dia - 30.0) / 365.0).cos();
        RegionClimate {
            air_temperature: t,
            humidity: s.umidade_relativa.clamp(0.0, 1.0),
            precipitation_mm_day: (s.precipitacao * 24.0).max(self.chuva_base_mm_dia * modulacao),
            wind: s.vento,
            growth_season: ((t - 4.0) / 12.0).clamp(0.0, 1.0),
            lightning_per_year: if t > 20.0 && s.umidade_relativa < 0.5 {
                0.15
            } else {
                0.05
            },
        }
    }
}

/// Altura do chão pelos colisores estáticos: o maior entre heightfields (dentro da área),
/// planos voltados para cima e o topo de caixas sob o ponto.
#[derive(Clone, Debug, Default)]
pub struct ColliderTerrain {
    colisores: Vec<StaticCollider>,
    padrao: f32,
}

impl ColliderTerrain {
    /// Terreno dos colisores de um `Sim` (copiados).
    pub fn from_sim(sim: &Sim) -> Self {
        Self {
            colisores: sim
                .colliders
                .iter()
                .filter(|c| {
                    matches!(
                        c.shape,
                        Collider::Heightfield(_) | Collider::Plane { .. } | Collider::Box { .. }
                    )
                })
                .cloned()
                .collect(),
            padrao: 0.0,
        }
    }
}

impl TerrainHeight for ColliderTerrain {
    fn height_at(&self, x: f32, z: f32) -> f32 {
        let mut melhor: Option<f32> = None;
        for c in &self.colisores {
            let h = match &c.shape {
                Collider::Heightfield(hf) => {
                    let x1 = hf.origin.x + (hf.nx.saturating_sub(1)) as f32 * hf.cell;
                    let z1 = hf.origin.z + (hf.nz.saturating_sub(1)) as f32 * hf.cell;
                    let dentro = x >= hf.origin.x
                        && x <= x1
                        && (hf.nz <= 1 || (z >= hf.origin.z && z <= z1));
                    dentro.then(|| hf.height_at(x, z))
                }
                Collider::Plane { normal, offset } if normal.y > 0.5 => {
                    Some((offset - normal.x * x - normal.z * z) / normal.y)
                }
                Collider::Box {
                    center,
                    half,
                    rotation,
                } => {
                    let local = rotation.conjugate() * (Vec3::new(x, center.y, z) - *center);
                    (local.x.abs() <= half.x && local.z.abs() <= half.z)
                        .then_some(center.y + half.y)
                }
                _ => None,
            };
            if let Some(h) = h
                && h.is_finite()
            {
                melhor = Some(melhor.map_or(h, |m: f32| m.max(h)));
            }
        }
        melhor.unwrap_or(self.padrao)
    }
}

// ---------------------------------------------------------------------------------------------
// População
// ---------------------------------------------------------------------------------------------

/// Ponte de população: espécie dos corpos (da extensão `corpos`) e recriação de indivíduos com
/// o gerador de corpos, em posições sorteadas na região sobre o terreno.
struct PopulationBridge<'a> {
    especies: BTreeMap<BodyId, String>,
    modelos: BTreeMap<String, PopulationTemplate>,
    registro: &'a MaterialRegistry,
    terreno: &'a ColliderTerrain,
    proximo: Cell<u32>,
    criados: RefCell<Vec<SpawnedIndividual>>,
    maximo: u32,
    dim: Dim,
    plano_z: f32,
}

impl PopulationHooks for PopulationBridge<'_> {
    fn species_of(&self, body: BodyId, _sim: &Sim) -> Option<String> {
        self.especies.get(&body).cloned()
    }

    fn spawn(
        &self,
        species: &str,
        count: u32,
        region: &Region,
        sim: &mut Sim,
        rng: &mut DetRng,
    ) -> u32 {
        let padrao;
        let m = match self.modelos.get(species) {
            Some(m) => m,
            None => {
                padrao = crate::ext::corpos::template_for_species(species);
                &padrao
            }
        };
        let b = region.bounds;
        let margem = ((b.max.x - b.min.x) * 0.15).min(1.5);
        let n = count.min(self.maximo);
        for _ in 0..n {
            let x = rng.range_f32(b.min.x + margem, b.max.x - margem);
            let z = if self.dim == Dim::D2 {
                self.plano_z
            } else {
                rng.range_f32(b.min.z + margem, b.max.z - margem)
            };
            let giro = if self.dim == Dim::D2 {
                0.0
            } else {
                rng.range_f32(0.0, std::f32::consts::TAU)
            };
            let y = self.terreno.height_at(x, z) + 0.02;
            let xf = Transform {
                translation: Vec3::new(x, y, z),
                rotation: Quat::from_rotation_y(giro),
                scale: Vec3::ONE,
            };
            let id = BodyId(self.proximo.get());
            self.proximo.set(self.proximo.get() + 1);
            let inst = bodies::spawn_body(&m.def, sim, self.registro, &xf, id, &m.spawn);
            self.criados.borrow_mut().push(SpawnedIndividual {
                especie: species.to_string(),
                instancia: inst,
                transform: xf,
            });
        }
        n
    }
}

// ---------------------------------------------------------------------------------------------
// Disco
// ---------------------------------------------------------------------------------------------

static INSTANCIAS: AtomicU64 = AtomicU64::new(0);

/// Passos entre pedir uma região ao disco e ela entrar no mundo: a leitura corre fora do passo e
/// o resultado entra sempre no mesmo passo, pronta ou não a leitura antes.
const ATRASO_DISCO: u64 = 6;

/// Passos entre mandar gerar a forma de uma entidade adormecida e ela ser construída.
const ATRASO_PREPARO: u64 = 6;

/// O mesmo para uma construção, que ainda assenta fora do quadro ([`crate::assento`]). Até lá ela se vê inteira,
/// como adormecida.
const ATRASO_ASSENTO: u64 = 180;

/// Distância além do raio do nível ativo em que uma região reduzida já começa a voltar, m (no máximo metade da
/// histerese, para ela não descer logo em seguida).
const ANTECEDENCIA_VOLTA: f32 = 4.0;

/// Passos entre começar a volta de `n` partículas soltas e elas entrarem no mundo.
fn atraso_da_volta(n: u64) -> u64 {
    (12 + n / 150).min(24)
}

/// Passos antes da entrada em que a volta é acertada com o que andou em redor desde que começou.
const ACERTO_DA_VOLTA: u64 = 6;

/// Entidades com a forma sendo gerada ao mesmo tempo.
const PREPAROS_MAX: usize = 6;

/// Variação da temperatura do ar que acorda uma região em repouso, °C.
const ACORDA_COM_CALOR: f32 = 2.0;

/// Abaixo disto, a água da região ao lado não acorda a que dorme, m/s.
const PARADA_AO_LADO: f32 = 0.12;

/// Alcance em que o líquido longe conta como ocupando a boca de uma nascente, m.
const BOCA_DA_NASCENTE: f32 = 1.5;

/// Bytes de regiões gravadas mantidos também na memória (comprimidos): o histórico e os
/// snapshots leem daqui, sem tocar no disco dentro do passo.
const MEMORIA_DO_DISCO: usize = 256 << 20;

/// Região codificada.
#[derive(Debug)]
struct Gravada {
    bytes: Vec<u8>,
    hash: u64,
    /// Está também em arquivo (dá para soltar da memória).
    em_arquivo: bool,
}

type Gravacao = Tarefa<Result<Gravada, String>>;
type Leitura = Tarefa<Result<Option<RegionSummary>, String>>;

/// Onde as regiões longe dos focos ficam guardadas: arquivos `region_<x>_<y>_<z>.evreg`, ou só a
/// memória (mundo sem projeto). Codificar, comprimir, gravar e ler correm em tarefas.
#[derive(Default)]
struct Disk {
    pasta: Option<RegionStore>,
    guardadas: BTreeMap<RegionCoord, Gravacao>,
    leituras: BTreeMap<RegionCoord, Leitura>,
}

impl Disk {
    /// Guarda uma região: codifica e grava fora do passo.
    fn save(&mut self, s: RegionSummary) {
        let c = s.coord;
        // a gravação anterior da mesma região termina antes: as duas escrevem o mesmo arquivo
        let anterior = self.guardadas.remove(&c);
        let arquivo = self.pasta.as_ref().map(|p| p.path_of(c));
        self.leituras.remove(&c);
        self.guardadas.insert(
            c,
            Tarefa::nova(move || {
                if let Some(t) = anterior {
                    t.esperar();
                }
                let bytes = sim_lod::encode_region(&s, 3).map_err(|e| e.to_string())?;
                let hash = hash_bytes(&bytes);
                let em_arquivo = arquivo.is_some_and(|p| match gravar_arquivo(&p, &bytes) {
                    Ok(()) => true,
                    Err(e) => {
                        tracing::warn!("lod: {e}; a região fica na memória");
                        false
                    }
                });
                Ok(Gravada {
                    bytes,
                    hash,
                    em_arquivo,
                })
            }),
        );
    }

    /// Começa a ler uma região.
    fn pedir(&mut self, c: RegionCoord) {
        if self.leituras.contains_key(&c) {
            return;
        }
        let guardada = self.guardadas.get(&c).cloned();
        let pasta = self.pasta.clone();
        self.leituras.insert(
            c,
            Tarefa::nova(move || ler_regiao(guardada.as_ref(), pasta.as_ref(), c)),
        );
    }

    /// Lê uma região agora (ou espera a leitura pedida).
    fn load(&self, c: RegionCoord) -> Result<Option<RegionSummary>, String> {
        match self.leituras.get(&c) {
            Some(t) => t
                .esperar()
                .cloned()
                .unwrap_or_else(|| Err(format!("a leitura da região {c} falhou"))),
            None => ler_regiao(self.guardadas.get(&c), self.pasta.as_ref(), c),
        }
    }

    /// A região voltou para o mundo.
    fn esquecer(&mut self, c: RegionCoord) {
        self.leituras.remove(&c);
    }

    /// Hash da região gravada, esperando a gravação se preciso.
    fn hash(&self, c: RegionCoord) -> Option<u64> {
        self.guardadas
            .get(&c)?
            .esperar()?
            .as_ref()
            .ok()
            .map(|g| g.hash)
    }

    /// Solta da memória o que já está em arquivo quando passa de [`MEMORIA_DO_DISCO`] e o que não
    /// está mais guardado.
    fn arrumar(&mut self, guardadas: &BTreeSet<RegionCoord>) {
        self.guardadas
            .retain(|c, t| guardadas.contains(c) || !t.pronta());
        let tamanho = |t: &Gravacao| match t.ver() {
            Some(Ok(g)) => g.bytes.len(),
            _ => 0,
        };
        let mut total: usize = self.guardadas.values().map(tamanho).sum();
        if total <= MEMORIA_DO_DISCO {
            return;
        }
        self.guardadas.retain(|_, t| {
            let solta = total > MEMORIA_DO_DISCO && matches!(t.ver(), Some(Ok(g)) if g.em_arquivo);
            if solta {
                total -= tamanho(t);
            }
            !solta
        });
    }

    fn bytes(&self, c: RegionCoord) -> Option<Vec<u8>> {
        bytes_da_regiao(self.guardadas.get(&c), self.pasta.as_ref(), c)
    }

    fn put_bytes(&mut self, c: RegionCoord, b: &[u8]) -> Result<(), String> {
        let em_arquivo = match &self.pasta {
            Some(p) => {
                gravar_arquivo(&p.path_of(c), b)?;
                true
            }
            None => false,
        };
        self.guardadas.insert(
            c,
            Tarefa::feita(Ok(Gravada {
                bytes: b.to_vec(),
                hash: hash_bytes(b),
                em_arquivo,
            })),
        );
        Ok(())
    }

    /// Espera as gravações em andamento.
    fn terminar(&self) {
        for t in self.guardadas.values() {
            t.esperar();
        }
    }

    fn clear(&mut self) {
        self.terminar();
        self.guardadas.clear();
        self.leituras.clear();
        if let Some(st) = &self.pasta
            && let Ok(l) = st.list()
        {
            for c in l {
                let _ = st.remove(c);
            }
        }
    }

    fn dir(&self) -> Option<&Path> {
        self.pasta.as_ref().map(RegionStore::dir)
    }
}

/// Grava num temporário e renomeia (nunca fica arquivo pela metade).
fn gravar_arquivo(p: &Path, b: &[u8]) -> Result<(), String> {
    let tmp = p.with_extension("evreg.tmp");
    std::fs::write(&tmp, b)
        .and_then(|()| std::fs::rename(&tmp, p))
        .map_err(|e| format!("{}: {e}", p.display()))
}

fn bytes_da_regiao(
    guardada: Option<&Gravacao>,
    pasta: Option<&RegionStore>,
    c: RegionCoord,
) -> Option<Vec<u8>> {
    if let Some(Ok(g)) = guardada.and_then(Tarefa::esperar) {
        return Some(g.bytes.clone());
    }
    std::fs::read(pasta?.path_of(c)).ok()
}

fn ler_regiao(
    guardada: Option<&Gravacao>,
    pasta: Option<&RegionStore>,
    c: RegionCoord,
) -> Result<Option<RegionSummary>, String> {
    if let Some(Ok(g)) = guardada.and_then(Tarefa::esperar) {
        return sim_lod::decode_region(&g.bytes)
            .map(Some)
            .map_err(|e| e.to_string());
    }
    match pasta {
        Some(p) => p.load(c).map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------------------------
// Gerenciador
// ---------------------------------------------------------------------------------------------

/// Saída de uma atualização (fora do estado salvo).
#[derive(Default)]
struct Saida {
    rep: LodReport,
    /// Partículas que voltaram a ser simuladas e se não estão onde estavam ao sair, a separar quando todas
    /// estiverem de volta.
    voltaram: Vec<(u32, bool)>,
    /// Material solto que volta por uma tarefa, na região reduzida de onde saiu.
    voltam: Vec<ReducedRegion>,
    retornados: BTreeMap<BodyId, Vec<u32>>,
    absorvidos: BTreeSet<BodyId>,
    /// Corpos parados que entram no `Sim` em fatias.
    entradas: Vec<PreservedSet>,
}

/// Material solto de regiões que já estão ativas, a caminho do `Sim` principal.
#[derive(Clone, Debug)]
struct EmVolta {
    /// Passo (do gerenciador) em que entra.
    passo: u64,
    /// Já foi pedido o acerto de [`ACERTO_DA_VOLTA`].
    acertada: bool,
    /// Como estava ao começar: é o que se vê até ele entrar.
    regioes: Vec<ReducedRegion>,
    tarefa: Tarefa<PreservedSet>,
}

/// Avanço das regiões reduzidas, calculado entre dois passos marcados.
#[derive(Clone, Debug)]
struct Avanco {
    /// Passo (do gerenciador) em que entra.
    entra: u64,
    /// As regiões de que partiu. A que não é mais a mesma foi mexida: o avanço dela não vale.
    partida: BTreeMap<RegionCoord, Arc<ReducedRegion>>,
    tarefa: Tarefa<Vec<Andou>>,
}

impl Avanco {
    /// Regiões que continuam como estavam na partida.
    fn valem<'a>(
        &'a self,
        agora: &'a BTreeMap<RegionCoord, Arc<ReducedRegion>>,
    ) -> impl Iterator<Item = RegionCoord> + 'a {
        (self.partida.iter())
            .filter(|(c, r)| agora.get(c).is_some_and(|a| Arc::ptr_eq(a, r)))
            .map(|(c, _)| *c)
    }
}

/// Região depois de avançar.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Andou {
    red: Arc<ReducedRegion>,
    motor: Option<TransitionEngine>,
    /// Tudo nela dorme: temperatura do ar ao parar, °C.
    parou: Option<f32>,
    /// Partículas que passaram para outra região reduzida.
    cruzaram: BTreeMap<RegionCoord, Vec<u32>>,
}

/// Sétimo item do blob, desde a versão 6: passo de entrada, regiões que valem e o avanço delas, com as originais
/// das fundidas.
type AvancoGravado = Option<(
    u64,
    Vec<RegionCoord>,
    Vec<(Andou, BTreeMap<u32, sim_lod::Originais>)>,
)>;

/// Sexto item do blob, desde a versão 6: passo, se foi acertada, regiões e resultado de cada volta.
type VoltasGravadas = Vec<(u64, bool, Vec<ReducedRegion>, PreservedSet)>;

/// Estado completo do gerenciador (vai no snapshot).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Estado {
    grid: RegionGrid,
    policy: LodPolicy,
    aggregate: AggregateWorld,
    levels: BTreeMap<RegionCoord, LodLevel>,
    reduced: BTreeMap<RegionCoord, Arc<ReducedRegion>>,
    engines: BTreeMap<RegionCoord, TransitionEngine>,
    rules: RuleSet,
    pending_population: BTreeMap<RegionCoord, BTreeMap<String, PopulationGroup>>,
    on_disk: BTreeSet<RegionCoord>,
    disk_hashes: BTreeMap<RegionCoord, u64>,
    step: u64,
    rng: DetRng,
    pending_dt: f64,
    focos_extras: BTreeMap<String, Vec3>,
    em_era: bool,
    amostra: Option<Sample>,
    metricas: LodMetrics,
    calibracoes: Vec<Calibration>,
    relax_base: (f64, f64),
    max_individuos: u32,
    decidir_a_cada: u32,
    /// Fora do corpo postcard do `Estado` (vai como quarto item do blob, desde a versão 2).
    #[serde(skip)]
    extra: Extra,
    /// Voltas em andamento, na ordem de entrada (sexto item do blob).
    #[serde(skip)]
    voltas: Vec<EmVolta>,
    /// Avanço das regiões reduzidas em andamento (sétimo item do blob).
    #[serde(skip)]
    avanco: Option<Avanco>,
    /// Partículas que ainda podem entrar inteiras neste passo (`None` = sem teto).
    #[serde(skip)]
    resta_entrada: Option<usize>,
    /// Corpos articulados: voltam ao `Sim` inteiros.
    #[serde(skip)]
    articulados: BTreeSet<BodyId>,
    /// [`LodConfig::max_particulas_soltas`] (da configuração, fora do snapshot).
    #[serde(skip)]
    max_soltas: u32,
}

/// Estado acrescentado na versão 2 do blob.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Extra {
    /// Entidades adormecidas (ainda não construídas) → região onde estão.
    adormecidas: BTreeMap<String, RegionCoord>,
    /// A última decisão parou no orçamento: decide de novo no passo seguinte.
    pendente: bool,
    /// Focos da última decisão (um foco que pula mais de meia região antecipa a próxima).
    ultimos_focos: Vec<Vec3>,
    /// Corpos importantes parados das regiões reduzidas (construções, árvores), guardados
    /// fora do `Sim` da região: não custam passo e voltam idênticos.
    congelados: BTreeMap<RegionCoord, PreservedSet>,
    /// Regiões sendo lidas do disco → passo (do gerenciador) em que entram.
    carregando: BTreeMap<RegionCoord, u64>,
    /// Entidades com a forma sendo gerada → passo em que podem ser construídas.
    em_preparo: BTreeMap<String, u64>,
    /// Regiões reduzidas em que tudo dorme → temperatura do ar quando pararam, °C. Não custam
    /// passo até um evento: partícula que chega, chuva, ar mais quente ou mais frio.
    repouso: BTreeMap<RegionCoord, f32>,
    /// Regiões ativas que já deviam descer e esperam um corpo parar ou apagar, e reduzidas à espera de apagar → [`Espera`].
    /// Último item do blob, desde a versão 7.
    #[serde(skip)]
    esperando: BTreeMap<RegionCoord, Espera>,
}

/// Estado extra da versão 2 do blob.
#[derive(Deserialize)]
struct ExtraV2 {
    adormecidas: BTreeMap<String, RegionCoord>,
    pendente: bool,
    ultimos_focos: Vec<Vec3>,
    congelados: BTreeMap<RegionCoord, PreservedSet>,
}

impl From<ExtraV2> for Extra {
    fn from(e: ExtraV2) -> Self {
        Self {
            adormecidas: e.adormecidas,
            pendente: e.pendente,
            ultimos_focos: e.ultimos_focos,
            congelados: e.congelados,
            ..Self::default()
        }
    }
}

/// Velocidade a partir da qual uma partícula conta como em movimento, m/s (uma construção de pé treme a poucos
/// cm/s).
const PARADO_MS: f32 = 1.0;

/// Passos que uma região ativa espera um corpo importante parar antes de descer de nível: uma árvore cai em menos
/// que isto. O que nunca para (roda-d'água, pêndulo) congela na pose em que estiver.
const ESPERA_PASSOS: u64 = 360;

/// O mesmo para o corpo em chamas: três minutos. Depois disto ele vai para o `Sim` da região reduzida e continua
/// queimando lá, e a região reduzida já pode ser agregada (o fogo só para aí, e recomeça na volta).
const FOGO_PASSOS: u64 = 10_800;

/// Passos seguidos sem movimento para o corpo contar como parado: o que sobe para no alto antes de cair.
const CALMA_PASSOS: u64 = 30;

/// Em que passo a região começou a esperar e até qual ela espera se nada mais se mexer nem queimar nela.
type Espera = (u64, u64);

/// Regiões ativas que esperam ao mesmo tempo; as outras descem na hora, com os corpos congelados na pose e os em
/// chamas no `Sim` da região.
const ESPERA_MAX: usize = 8;

/// Está em chamas, ou quente o bastante para pegar fogo.
fn em_chamas(flags: ParticleFlags, temperatura: f32, m: &sim_core::MaterialParams) -> bool {
    flags.contains(ParticleFlags::BURNING)
        || (m.heat_value > 0.0 && temperatura >= m.ignition_point)
}

/// Corpos com alguma partícula [`em_chamas`].
fn corpos_em_chamas(sim: &Sim, ids: impl Iterator<Item = u32>) -> BTreeSet<BodyId> {
    let p = &sim.particles;
    ids.map(|i| i as usize)
        .filter(|&k| p.body[k].is_some())
        .filter(|&k| {
            em_chamas(
                p.flags[k],
                p.temperature[k],
                sim.materials.get(p.material[k]),
            )
        })
        .map(|k| p.body[k])
        .collect()
}

/// Separa as partículas `ids` em (corpos importantes que congelam na pose, resto), em ordem crescente. Construção,
/// árvore ou rocha congela mesmo em movimento: no `Sim` da região ela perderia a forma no desenho. Corpo articulado
/// só congela parado, e corpo em chamas não congela: o fogo segue no `Sim` da região.
fn split_resting(
    sim: &Sim,
    ids: &[u32],
    importantes: &[BodyId],
    articulados: &BTreeSet<BodyId>,
) -> (Vec<u32>, Vec<u32>) {
    let imp: BTreeSet<BodyId> = importantes.iter().copied().collect();
    let p = &sim.particles;
    let mut ficam: BTreeSet<BodyId> = (ids.iter())
        .filter(|&&i| p.vel[i as usize].length() >= PARADO_MS)
        .map(|&i| p.body[i as usize])
        .filter(|b| articulados.contains(b))
        .collect();
    ficam.extend(corpos_em_chamas(sim, ids.iter().copied()));
    ids.iter().partition(|&&i| {
        let b = p.body[i as usize];
        b.is_some() && imp.contains(&b) && !ficam.contains(&b)
    })
}

/// Corpos articulados do mundo.
fn corpos_articulados<G: SceneGame>(world: &World<G>) -> BTreeSet<BodyId> {
    let Some(b) = world.bodies_extension() else {
        return BTreeSet::new();
    };
    let ids = b.entities();
    let corpos = ids.iter().filter_map(|id| b.body(id));
    corpos.map(|r| r.instancia.id).collect()
}

/// Corpo deixado para trás só volta a ser guardado quando todas as partículas dele estão abaixo disto, m/s.
const DEIXADO_MS: f32 = 0.1;

/// Todas as partículas do `Sim` dormem (ou não há nenhuma).
fn em_repouso(sim: &Sim) -> bool {
    use sim_core::ParticleFlags as F;
    sim.particles
        .flags
        .iter()
        .all(|f| f.0 & (F::DEAD.0 | F::SLEEPING.0) != 0 && !f.contains(F::BURNING))
}

/// Orçamento de trocas por passo (0 = sem limite).
#[derive(Clone, Copy, Debug)]
struct Orcamento {
    subidas: u32,
    descidas: u32,
    disco: u32,
}

impl Orcamento {
    fn of(cfg: &LodConfig) -> Self {
        Self {
            subidas: cfg.orcamento_subidas,
            descidas: cfg.orcamento_descidas,
            disco: cfg.orcamento_disco,
        }
    }

    fn limite(n: u32) -> usize {
        if n == 0 { usize::MAX } else { n as usize }
    }
}

/// Troca planejada para uma região.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Troca {
    coord: RegionCoord,
    para: LodLevel,
    /// Distância ao foco mais próximo, m.
    dist: f32,
    /// A região tem entidades adormecidas a construir.
    acordar: bool,
}

/// O tipo de entidade cria partículas (geradores de forma, SDF, assets, corpos): pode nascer
/// adormecida. Terreno e colisores estáticos (`plano`, `chao`, `caixa_estatica`,
/// `mapa_alturas`, `terreno`) são sempre construídos: são o chão do mundo inteiro. A árvore de cenário
/// também: é só o tronco parado. A água de cenário não cria nada.
fn deferrable(e: &crate::scene::SceneEntity) -> bool {
    use crate::scene::EntityKind;
    if e.tags.iter().any(|t| PLAYER_TAGS.contains(&t.as_str())) {
        return false;
    }
    match &e.kind {
        EntityKind::Gerador { tipo, .. } => !matches!(
            tipo.as_str(),
            "plano"
                | "chao"
                | "caixa_estatica"
                | "mapa_alturas"
                | "terreno"
                | "arvore_cenario"
                | "mata"
                | "agua_cenario"
        ),
        EntityKind::Sdf { .. } | EntityKind::Asset { .. } | EntityKind::Corpo { .. } => true,
        _ => false,
    }
}

/// A entidade adormecida vai na fila de construção (geradores e SDF: construções, árvores,
/// rochas, água); corpos e assets acordam com a região.
fn na_fila(e: &crate::scene::SceneEntity) -> bool {
    use crate::scene::EntityKind;
    matches!(e.kind, EntityKind::Gerador { .. } | EntityKind::Sdf { .. })
}

/// Operação além das trocas de nível, feita no contexto de [`LodExtension::run_transitions`].
enum OpExtra {
    /// Guarda as partículas (recém-construídas pela fila) no resumo da região agregada.
    Estacionar(RegionCoord, Vec<u32>),
    /// Leva partículas do `Sim` principal (entidades acordadas) para a região reduzida:
    /// corpos importantes parados congelados, o resto no `Sim` da região.
    Reduzir(RegionCoord, Vec<u32>),
    /// Guarda um objeto recém-construído, que não passou pelo `Sim`.
    Guardar(RegionCoord, PreservedSet),
}

/// [`disaggregate`] que não assenta nada quando o resumo não tem material solto: sem material, o
/// do `sim-lod` monta as colunas da região com células de 1 mm (64 milhões numa região de 8 m,
/// uns 12 s) para não pôr partícula nenhuma. Resumos só com construções guardadas (os da fila
/// de construção) caem aqui: as guardadas voltam e a população é recriada (ou fica pendente).
fn desagregar(
    s: &RegionSummary,
    region: &Region,
    sim: &mut Sim,
    registry: &MaterialRegistry,
    rng: &mut DetRng,
    opts: &DisaggregateOptions,
) -> DisaggregateReport {
    if s.materials.values().any(|a| a.mass > 0.0) {
        return disaggregate(s, sim, registry, rng, opts);
    }
    let mut rep = DisaggregateReport {
        preserved: s.preserved.restore(sim, registry),
        ..DisaggregateReport::default()
    };
    for (sp, g) in &s.population {
        let n = g.count.round().max(0.0) as u32;
        match opts.population {
            Some(h) if n > 0 => {
                let feitos = h.spawn(sp, n, region, sim, rng);
                if feitos < n {
                    let mut resto = g.clone();
                    resto.count = (n - feitos) as f64;
                    rep.pending_population.insert(sp.clone(), resto);
                }
            }
            _ => {
                if g.count > 0.0 {
                    rep.pending_population.insert(sp.clone(), g.clone());
                }
            }
        }
    }
    rep
}

/// Grade de regiões alinhada aos limites da simulação: com limites, o lado é ajustado para a
/// largura (no menor eixo horizontal) ser um número inteiro de regiões e a origem fica no canto
/// mínimo — assim a desagregação nunca põe partículas fora do mundo.
pub fn region_grid(cfg: &LodConfig, sim: &sim_core::SimConfig) -> RegionGrid {
    let alvo = cfg.tamanho_regiao.max(1.0);
    match sim.bounds {
        Some(b) => {
            let ext = if sim.dim == Dim::D2 {
                b.max.x - b.min.x
            } else {
                (b.max.x - b.min.x).min(b.max.z - b.min.z)
            };
            let n = (ext / alvo).round().max(1.0);
            let lado = if ext > 0.0 { ext / n } else { alvo };
            let mut g = RegionGrid::for_dim(sim.dim, lado).with_origin(b.min);
            g.vertical = (b.min.y, b.max.y);
            if sim.dim == Dim::D2 {
                g.origin.z = sim.plane_z;
            }
            g
        }
        None => RegionGrid::for_dim(sim.dim, alvo),
    }
}

/// Configuração mais barata dos `Sim` reduzidos: no máximo 4 subpassos e 1 iteração (as
/// partículas maiores e o passo `k × dt` já trocam precisão por custo; sem controladores de
/// corpo lá, as iterações extras dos corpos não servem).
fn reduced_sim_config(c: &mut sim_core::SimConfig) {
    c.substeps = c.substeps.clamp(1, 4);
    c.iterations = 1;
    c.collision_iterations = 1;
}

/// Centro de massa das partículas (a média simples se nenhuma tem massa), como a agregação do
/// `sim-lod` acha a região de um corpo.
fn mass_center(sim: &Sim, ids: &[u32]) -> Vec3 {
    let p = &sim.particles;
    let (mut wp, mut m, mut sp) = (Vec3::ZERO, 0.0f32, Vec3::ZERO);
    for &i in ids {
        let k = i as usize;
        let mi = if p.inv_mass[k] > 0.0 {
            1.0 / p.inv_mass[k]
        } else {
            0.0
        };
        wp += p.pos[k] * mi;
        m += mi;
        sp += p.pos[k];
    }
    if m > 0.0 {
        wp / m
    } else {
        sp / ids.len().max(1) as f32
    }
}

fn bodies_of(sim: &Sim, ids: &[u32]) -> BTreeSet<BodyId> {
    ids.iter()
        .map(|&i| sim.particles.body[i as usize])
        .filter(|b| b.is_some())
        .collect()
}

fn by_body(sim: &Sim, ids: &[u32], out: &mut BTreeMap<BodyId, Vec<u32>>) {
    for &i in ids {
        let b = sim.particles.body[i as usize];
        if b.is_some() {
            out.entry(b).or_default().push(i);
        }
    }
}

impl Estado {
    fn new(
        cfg: &LodConfig,
        sim: &sim_core::SimConfig,
        registry: &MaterialRegistry,
        seed: u64,
        rules: RuleSet,
    ) -> Self {
        let grid = region_grid(cfg, sim);
        let mut aggregate = AggregateWorld::new(grid.clone(), registry);
        aggregate.params.seed = seed;
        aggregate.params.species.extend(cfg.especies.clone());
        let relax_base = (
            aggregate.params.thermal_relax_days,
            aggregate.params.moisture_relax_days,
        );
        Self {
            grid,
            policy: cfg.politica.clone(),
            aggregate,
            levels: BTreeMap::new(),
            reduced: BTreeMap::new(),
            engines: BTreeMap::new(),
            rules,
            pending_population: BTreeMap::new(),
            on_disk: BTreeSet::new(),
            disk_hashes: BTreeMap::new(),
            step: 0,
            rng: DetRng::new(seed).fork(0x004C_4F44),
            pending_dt: 0.0,
            focos_extras: BTreeMap::new(),
            em_era: false,
            amostra: None,
            metricas: LodMetrics::default(),
            calibracoes: Vec::new(),
            relax_base,
            max_individuos: cfg.max_individuos_por_regiao,
            decidir_a_cada: cfg.decidir_a_cada,
            extra: Extra::default(),
            voltas: Vec::new(),
            avanco: None,
            max_soltas: cfg.max_particulas_soltas,
            resta_entrada: None,
            articulados: BTreeSet::new(),
        }
    }

    /// Separa de um conjunto que vai para o `Sim` os corpos parados que não cabem no teto do passo:
    /// vão para a fila de entrada. Devolve o que entra agora e a contabilidade do que fica na fila.
    fn separar_entradas(
        &mut self,
        set: PreservedSet,
        out: &mut Saida,
    ) -> (PreservedSet, Ledger, u64) {
        let vazio = |s| (s, Ledger::default(), 0);
        let Some(resta) = self.resta_entrada.filter(|_| !self.em_era) else {
            return vazio(set);
        };
        if set.len() <= resta {
            self.resta_entrada = Some(resta - set.len());
            return vazio(set);
        }
        let mut agitados = self.articulados.clone();
        for p in &set.particles {
            if p.body.is_some() && p.vel.length() >= PARADO_MS {
                agitados.insert(p.body);
            }
        }
        let (agora, depois) = set.partir(&|b| !agitados.contains(&b));
        self.resta_entrada = Some(resta.saturating_sub(agora.len()));
        let mut l = Ledger::default();
        let mut n = 0;
        for s in &depois {
            l.add(&s.ledger());
            n += s.len() as u64;
        }
        out.entradas.extend(depois);
        (agora, l, n)
    }

    /// Manda calcular a volta do material solto de `regioes` e marca o passo em que ele entra.
    fn comecar_volta(
        &mut self,
        sim: &Sim,
        registry: &MaterialRegistry,
        regioes: Vec<ReducedRegion>,
    ) {
        if regioes.is_empty() {
            return;
        }
        let n = regioes.iter().map(ReducedRegion::represented_count).sum();
        // uma entrada por passo, na ordem em que começaram: cada volta conta com as anteriores no lugar
        let depois = self.voltas.last().map_or(0, |v| v.passo + 1);
        let passo = (self.step + atraso_da_volta(n)).max(depois);
        let antes: Vec<_> = self.voltas.iter().map(|v| v.tarefa.clone()).collect();
        let volta = Volta::nova(sim, registry, regioes.clone(), 0.0);
        self.voltas.push(EmVolta {
            passo,
            acertada: false,
            regioes,
            tarefa: Tarefa::nova(move || volta.calcular(antes.iter().filter_map(Tarefa::esperar))),
        });
    }

    /// Pede o acerto das voltas que entram daqui a [`ACERTO_DA_VOLTA`] passos.
    fn acertar_voltas(&mut self, sim: &Sim, registry: &MaterialRegistry) {
        for k in 0..self.voltas.len() {
            let v = &self.voltas[k];
            if v.acertada || v.passo > self.step + ACERTO_DA_VOLTA {
                continue;
            }
            let adiante = v.passo.saturating_sub(self.step) as f32 * sim.config.dt;
            let volta = Volta::nova(sim, registry, v.regioes.clone(), adiante);
            let antes: Vec<_> = self.voltas[..k].iter().map(|v| v.tarefa.clone()).collect();
            let conta = v.tarefa.clone();
            let v = &mut self.voltas[k];
            v.acertada = true;
            v.tarefa = Tarefa::nova(move || {
                let antes = antes.iter().filter_map(Tarefa::esperar);
                let set = conta.esperar().expect("a conta da volta falhou");
                volta.acertar(antes, set)
            });
        }
    }

    /// Põe no `Sim` o material solto cujo passo chegou, ou `todo` ele, esperando a conta se preciso.
    fn receber_voltas(&mut self, sim: &mut Sim, registry: &MaterialRegistry, todo: bool) {
        let passo = self.step;
        let n = self.voltas.partition_point(|v| todo || v.passo <= passo);
        for v in self.voltas.drain(..n) {
            let ids = match v.tarefa.esperar() {
                Some(set) => set.restore(sim, registry),
                // a conta falhou: a massa volta assim mesmo
                None => (v.regioes.into_iter())
                    .flat_map(|r| r.into_captured(registry).0.restore(sim, registry))
                    .collect(),
            };
            encaixar_soltas(sim, &ids);
        }
    }

    fn level(&self, c: RegionCoord) -> LodLevel {
        self.levels.get(&c).copied().unwrap_or(LodLevel::Agregado)
    }

    fn adopt_sim(&mut self, sim: &Sim) {
        for i in sim.particles.alive() {
            let c = self.grid.coord_of(sim.particles.pos[i as usize]);
            self.levels.entry(c).or_insert(LodLevel::Ativo);
        }
    }

    fn agg_opts<'a>(&'a self, ctx: &LodContext<'a>, whole_sim: bool) -> AggregateOptions<'a> {
        AggregateOptions {
            important_bodies: ctx.important_bodies,
            classes: &self.aggregate.classes,
            terrain: Some(ctx.terrain),
            population: ctx.population,
            time_s: self.aggregate.time_s,
            whole_sim,
            area_m2: self.grid.area(),
        }
    }

    fn take_summary(&mut self, c: RegionCoord, ctx: &LodContext, disk: &Disk) -> RegionSummary {
        if let Some(s) = self.aggregate.remove(c) {
            return s;
        }
        if self.on_disk.contains(&c)
            && let Ok(Some(mut s)) = disk.load(c)
        {
            self.on_disk.remove(&c);
            self.disk_hashes.remove(&c);
            self.aggregate.catch_up(&mut s, ctx.climate);
            return s;
        }
        let b = self.grid.bounds(c);
        let mut s = RegionSummary::new(c, b, self.grid.area());
        s.time_s = self.aggregate.time_s;
        s
    }

    fn add_pending(&mut self, c: RegionCoord, s: &mut RegionSummary) {
        if let Some(pop) = self.pending_population.remove(&c) {
            for (sp, g) in pop {
                s.population.entry(sp).or_default().merge(&g);
            }
        }
    }

    /// Recria como corpos a população pendente (até o máximo por região).
    fn spawn_pending(
        pop: &mut BTreeMap<String, PopulationGroup>,
        region: &Region,
        sim: &mut Sim,
        ctx: &LodContext,
        rng: &mut DetRng,
    ) {
        let Some(h) = ctx.population else {
            return;
        };
        for (sp, g) in pop.iter_mut() {
            let n = g.count.floor().max(0.0) as u32;
            if n == 0 {
                continue;
            }
            let feitos = h.spawn(sp, n, region, sim, rng);
            g.count -= feitos as f64;
        }
        pop.retain(|_, g| g.count > 1e-9);
    }

    /// Troca o nível de uma região (porta de `LodManager::set_level`, com motores de transição
    /// nas reduzidas, corpos devolvidos e absorvidos registrados na saída).
    fn set_level(
        &mut self,
        c: RegionCoord,
        to: LodLevel,
        sim: &mut Sim,
        ctx: &LodContext,
        disk: &Disk,
        out: &mut Saida,
    ) -> Option<TransitionRecord> {
        let from = self.level(c);
        if from == to {
            return None;
        }
        let region = self.grid.region(c);
        let registry = ctx.registry;
        let pending_ledger = |m: &Self| {
            m.pending_population
                .get(&c)
                .map(Ledger::of_population)
                .unwrap_or_default()
        };
        let rec = match (from, to) {
            (LodLevel::Ativo, LodLevel::Agregado) => {
                let ids = particles_of_region(&region, sim);
                let antes = bodies_of(sim, &ids);
                let n = ids.len() as u64;
                let total0 = Ledger::of_sim(sim, registry);
                let pending = pending_ledger(self);
                let opts = self.agg_opts(ctx, false);
                let mut s = aggregate(&region, sim, registry, &opts);
                self.add_pending(c, &mut s);
                s.refresh_stats(&self.aggregate.classes);
                let mut before = total0.sub(&Ledger::of_sim(sim, registry));
                before.add(&pending);
                let after = Ledger::of_summary(&s);
                let bodies = s.preserved.bodies.clone();
                for b in antes {
                    if !bodies.contains(&b) {
                        out.absorvidos.insert(b);
                    }
                }
                self.aggregate.insert(s);
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n,
                    particles_after: 0,
                    preserved_bodies: bodies,
                }
            }
            (LodLevel::Agregado, LodLevel::Ativo) => {
                let mut s = self.take_summary(c, ctx, disk);
                let before = Ledger::of_summary(&s);
                let corpos = s.preserved.bodies.clone();
                let guardadas = std::mem::take(&mut s.preserved);
                let (agora, na_fila, n_fila) = self.separar_entradas(guardadas, out);
                s.preserved = agora;
                let opts = DisaggregateOptions {
                    terrain: ctx.terrain,
                    radius_scale: 1.0,
                    population: ctx.population,
                    max_loose: self.max_soltas,
                    ..DisaggregateOptions::default()
                };
                let rep = desagregar(&s, &region, sim, registry, &mut self.rng, &opts);
                by_body(sim, &rep.preserved, &mut out.retornados);
                let (liquidas, outras): (Vec<u32>, Vec<u32>) = (rep.loose.iter().map(|l| l.1))
                    .partition(|&i| sim.particles.phase[i as usize] == Phase::Liquid);
                out.voltaram.extend(outras.into_iter().map(|i| (i, true)));
                let ids = rep.all_indices();
                let mut after = Ledger::of_particles(sim, registry, ids.iter().copied());
                after.add(&Ledger::of_population(&rep.pending_population));
                after.add(&na_fila);
                if !liquidas.is_empty() {
                    let mut red = ReducedRegion::empty(c, sim, self.policy.reduced_every);
                    PreservedSet::capture(sim, registry, &liquidas).restore(&mut red.sim, registry);
                    sim.despawn_particles(&liquidas);
                    out.voltam.push(red);
                }
                if !rep.pending_population.is_empty() {
                    self.pending_population.insert(c, rep.pending_population);
                }
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: 0,
                    particles_after: ids.len() as u64 + n_fila,
                    preserved_bodies: corpos,
                }
            }
            (LodLevel::Ativo, LodLevel::Reduzido) => {
                let ids = particles_of_region(&region, sim);
                let mut before = Ledger::of_particles(sim, registry, ids.iter().copied());
                before.add(&pending_ledger(self));
                // corpos importantes parados (construções, árvores) ficam congelados
                let (parados, soltos) =
                    split_resting(sim, &ids, ctx.important_bodies, &self.articulados);
                let congelado = PreservedSet::capture(sim, registry, &parados);
                let captured = PreservedSet::capture(sim, registry, &soltos);
                sim.despawn_particles(&ids);
                let mut red = ReducedRegion::from_captured(
                    c,
                    sim,
                    &captured,
                    registry,
                    self.policy.reduced_every,
                    self.policy.merge_factor,
                );
                red.pending_population = self.pending_population.remove(&c).unwrap_or_default();
                let mut after = Ledger::of_sim(&red.sim, registry);
                after.add(&Ledger::of_population(&red.pending_population));
                after.add(&congelado.ledger());
                let mut corpos = captured.bodies.clone();
                corpos.extend(congelado.bodies.iter().copied());
                corpos.sort_unstable();
                let rec = TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: ids.len() as u64,
                    particles_after: (red.sim.particles.alive_count() + congelado.len()) as u64,
                    preserved_bodies: corpos,
                };
                if !congelado.is_empty() {
                    self.extra.congelados.insert(c, congelado);
                }
                reduced_sim_config(&mut red.sim.config);
                self.reduced.insert(c, Arc::new(red));
                self.engines
                    .insert(c, TransitionEngine::new(self.rules.clone()));
                rec
            }
            (LodLevel::Reduzido, LodLevel::Ativo) => {
                self.engines.remove(&c);
                let congelado = self.extra.congelados.remove(&c).unwrap_or_default();
                let corpos_congelados = congelado.bodies.clone();
                let ledger_congelado = congelado.ledger();
                let n_congelado = congelado.len();
                let (congelado, na_fila, n_fila) = self.separar_entradas(congelado, out);
                let Some(mut red) = self.reduced.remove(&c).map(Arc::unwrap_or_clone) else {
                    let ids = congelado.restore(sim, registry);
                    by_body(sim, &ids, &mut out.retornados);
                    self.levels.insert(c, to);
                    return None;
                };
                let mut before = Ledger::of_sim(&red.sim, registry);
                before.add(&Ledger::of_population(&red.pending_population));
                before.add(&ledger_congelado);
                let n0 = (red.sim.particles.alive_count() + n_congelado) as u64;
                let mut set = red.tirar_prontas(registry);
                let mut ids = set.restore(sim, registry);
                ids.extend(congelado.restore(sim, registry));
                set.bodies.extend(corpos_congelados);
                set.bodies.sort_unstable();
                by_body(sim, &ids, &mut out.retornados);
                let mut after = Ledger::of_particles(sim, registry, ids.iter().copied());
                Self::spawn_pending(
                    &mut red.pending_population,
                    &region,
                    sim,
                    ctx,
                    &mut self.rng,
                );
                let pendente = std::mem::take(&mut red.pending_population);
                after.add(&Ledger::of_population(&pendente));
                after.add(&na_fila);
                if !pendente.is_empty() {
                    self.pending_population.insert(c, pendente);
                }
                let n_volta = red.represented_count();
                if n_volta > 0 {
                    after.add(&Ledger::of_sim(&red.sim, registry));
                    out.voltam.push(red);
                }
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n0,
                    particles_after: ids.len() as u64 + n_fila + n_volta,
                    preserved_bodies: set.bodies,
                }
            }
            (LodLevel::Reduzido, LodLevel::Agregado) => {
                self.engines.remove(&c);
                let Some(mut red) = self.reduced.remove(&c).map(Arc::unwrap_or_clone) else {
                    if let Some(congelado) = self.extra.congelados.remove(&c) {
                        let mut s = self.take_summary(c, ctx, disk);
                        let mut parte = RegionSummary::new(c, region.bounds, self.grid.area());
                        parte.time_s = s.time_s;
                        parte.preserved = congelado;
                        s.merge(parte, &self.aggregate.classes);
                        self.aggregate.insert(s);
                    }
                    self.levels.insert(c, to);
                    return None;
                };
                let todos: Vec<u32> = red.sim.particles.alive().collect();
                let antes = bodies_of(&red.sim, &todos);
                let mut before = Ledger::of_sim(&red.sim, registry);
                before.add(&Ledger::of_population(&red.pending_population));
                let n0 = red.sim.particles.alive_count() as u64;
                red.split_in_place();
                let opts = self.agg_opts(ctx, true);
                let mut s = aggregate(&region, &mut red.sim, registry, &opts);
                for (sp, g) in std::mem::take(&mut red.pending_population) {
                    s.population.entry(sp).or_default().merge(&g);
                }
                if let Some(congelado) = self.extra.congelados.remove(&c) {
                    before.add(&congelado.ledger());
                    let mut parte = RegionSummary::new(c, region.bounds, self.grid.area());
                    parte.time_s = s.time_s;
                    parte.preserved = congelado;
                    s.merge(parte, &self.aggregate.classes);
                }
                s.refresh_stats(&self.aggregate.classes);
                let after = Ledger::of_summary(&s);
                let bodies = s.preserved.bodies.clone();
                for b in antes {
                    if !bodies.contains(&b) {
                        out.absorvidos.insert(b);
                    }
                }
                self.aggregate.insert(s);
                TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: n0,
                    particles_after: 0,
                    preserved_bodies: bodies,
                }
            }
            (LodLevel::Agregado, LodLevel::Reduzido) => {
                let mut s = self.take_summary(c, ctx, disk);
                let before = Ledger::of_summary(&s);
                // construções, árvores e o que está parado ficam congelados, fora do `Sim`
                let guardadas = std::mem::take(&mut s.preserved);
                // o material da guardada é a posição na lista de nomes dela
                let materiais: Vec<_> = (guardadas.palette.iter())
                    .map(|m| sim.materials.get(registry.id(&m.name)))
                    .collect();
                let quentes: BTreeSet<BodyId> = (guardadas.particles.iter())
                    .filter(|q| q.body.is_some())
                    .filter(|q| em_chamas(q.flags, q.temperature, materiais[q.material as usize]))
                    .map(|q| q.body)
                    .collect();
                let congelados = if guardadas.is_empty() {
                    Vec::new()
                } else if quentes.is_empty()
                    && !(guardadas.particles.iter()).any(|q| {
                        q.vel.length() >= PARADO_MS
                            && (!q.body.is_some() || self.articulados.contains(&q.body))
                    })
                {
                    vec![guardadas]
                } else {
                    let (resto, partes) = guardadas
                        .partir(&|b| !self.articulados.contains(&b) && !quentes.contains(&b));
                    s.preserved = resto;
                    partes
                };
                let mut red = ReducedRegion::empty(c, sim, self.policy.reduced_every);
                let scale = self.policy.merge_factor.max(1.0);
                let opts = DisaggregateOptions {
                    terrain: ctx.terrain,
                    radius_scale: scale,
                    population: None,
                    max_loose: self.max_soltas,
                    ..DisaggregateOptions::default()
                };
                let rep = desagregar(&s, &region, &mut red.sim, registry, &mut self.rng, &opts);
                red.mark_scaled(&rep.loose, scale);
                red.pending_population = rep.pending_population;
                let mut after = Ledger::of_sim(&red.sim, registry);
                after.add(&Ledger::of_population(&red.pending_population));
                congelados.iter().for_each(|x| after.add(&x.ledger()));
                let mut corpos = s.preserved.bodies.clone();
                corpos.extend(congelados.iter().flat_map(|x| &x.bodies).copied());
                corpos.sort_unstable();
                let rec = TransitionRecord {
                    coord: c,
                    from,
                    to,
                    before,
                    after,
                    particles_before: 0,
                    particles_after: (red.sim.particles.alive_count()
                        + congelados.iter().map(PreservedSet::len).sum::<usize>())
                        as u64,
                    preserved_bodies: corpos,
                };
                for x in congelados {
                    self.merge_frozen(c, x);
                }
                reduced_sim_config(&mut red.sim.config);
                self.reduced.insert(c, Arc::new(red));
                self.engines
                    .insert(c, TransitionEngine::new(self.rules.clone()));
                rec
            }
            _ => return None,
        };
        self.levels.insert(c, to);
        let d = rec.diff();
        self.metricas.transicoes += 1;
        self.metricas.erro_massa_max = self.metricas.erro_massa_max.max(d.mass_rel_error.abs());
        self.metricas.erro_energia_max =
            self.metricas.erro_energia_max.max(d.energy_rel_error.abs());
        Some(rec)
    }

    /// Procura partículas soltas do `Sim` principal em regiões reduzidas ou agregadas, sem
    /// mexer nelas. Regiões ainda sem nível com partículas: perto dos focos da última decisão
    /// (ou sem focos) passam a ser ativas; longe, as soltas delas entram na lista (vão para o
    /// agregado) e o resto as deixa ativas.
    fn scan_strays(&mut self, sim: &Sim) -> BTreeMap<RegionCoord, Vec<u32>> {
        // regiões ainda sem nível: perto dos focos (ou sem focos) viram ativas; longe, material
        // solto que chegou lá (chuva, água que escorreu) vai para o agregado em vez de acordar
        // a região
        let focos = self.extra.ultimos_focos.clone();
        let longe = |e: &Self, c: RegionCoord| {
            !focos.is_empty()
                && e.policy
                    .desired(e.grid.distance_to_foci(c, &focos), LodLevel::Agregado)
                    == LodLevel::Agregado
        };
        let tem_inativas = self.levels.values().any(|l| *l != LodLevel::Ativo)
            || !focos.is_empty()
            || !self.extra.adormecidas.is_empty();
        let mask = if tem_inativas {
            sim_lod::reduced::loose_mask(sim)
        } else {
            Vec::new()
        };
        let mut by: BTreeMap<RegionCoord, Vec<u32>> = BTreeMap::new();
        let mut ultima: Option<(RegionCoord, LodLevel)> = None;
        let mut novas_longe: BTreeSet<RegionCoord> = BTreeSet::new();
        for i in sim.particles.alive() {
            if sim.particles.flags[i as usize].contains(ParticleFlags::MANTIDA) {
                continue;
            }
            let c = self.grid.coord_of(sim.particles.pos[i as usize]);
            let nivel = match ultima {
                Some((uc, l)) if uc == c => Some(l),
                _ => {
                    let l = self.levels.get(&c).copied();
                    if let Some(l) = l {
                        ultima = Some((c, l));
                    }
                    l
                }
            };
            let solta = mask.get(i as usize).copied().unwrap_or(false);
            match nivel {
                None if solta && (novas_longe.contains(&c) || longe(self, c)) => {
                    novas_longe.insert(c);
                    by.entry(c).or_default().push(i);
                }
                None => {
                    self.levels.insert(c, LodLevel::Ativo);
                    ultima = Some((c, LodLevel::Ativo));
                }
                Some(LodLevel::Ativo) => {}
                Some(_) if solta => by.entry(c).or_default().push(i),
                Some(_) => {}
            }
        }
        by
    }

    /// Objetos parados no `Sim` cujo centro está numa região que não é ativa. Um corpo desce de nível com a região do
    /// centro dele: o que passa a divisa um fio de cabelo depois de a outra ter descido ficaria acordado para sempre.
    fn deixados(&self, sim: &Sim) -> BTreeMap<BodyId, (RegionCoord, Vec<u32>)> {
        if self.levels.values().all(|l| *l == LodLevel::Ativo) {
            return BTreeMap::new();
        }
        let p = &sim.particles;
        let mut corpos: BTreeMap<BodyId, (bool, Vec<u32>)> = BTreeMap::new();
        for i in p.alive() {
            let k = i as usize;
            if !p.body[k].is_some() {
                continue;
            }
            let c = corpos.entry(p.body[k]).or_insert((true, Vec::new()));
            c.0 &= !p.flags[k].contains(ParticleFlags::MANTIDA) && p.vel[k].length() < DEIXADO_MS;
            c.1.push(i);
        }
        corpos
            .into_iter()
            .filter(|(_, (parado, _))| *parado)
            .filter_map(|(b, (_, ids))| {
                let soma: Vec3 = ids.iter().map(|&i| p.pos[i as usize]).sum();
                let c = self.grid.coord_of(soma / ids.len() as f32);
                let fora = self.levels.get(&c).is_some_and(|l| *l != LodLevel::Ativo);
                let livre = self.amostra.as_ref().is_none_or(|a| a.coord != c);
                (fora && livre).then_some((b, (c, ids)))
            })
            .collect()
    }

    /// Leva para as regiões não ativas as partículas achadas por [`Estado::scan_strays`].
    fn absorb_strays(
        &mut self,
        by: BTreeMap<RegionCoord, Vec<u32>>,
        sim: &mut Sim,
        ctx: &LodContext,
        disk: &Disk,
    ) -> usize {
        let mut n = 0;
        for (c, ids) in by {
            if self.amostra.as_ref().is_some_and(|a| a.coord == c) {
                continue;
            }
            n += ids.len();
            match self.level(c) {
                LodLevel::Agregado => {
                    let region = self.grid.region(c);
                    let mini = aggregate_loose(
                        &region,
                        sim,
                        ctx.registry,
                        &ids,
                        self.grid.area(),
                        &self.aggregate.classes,
                        self.aggregate.time_s,
                    );
                    let mut s = self.take_summary(c, ctx, disk);
                    s.merge(mini, &self.aggregate.classes);
                    self.aggregate.insert(s);
                }
                LodLevel::Reduzido => {
                    let Some(red) = self.reduced.get_mut(&c).map(Arc::make_mut) else {
                        n -= ids.len();
                        continue;
                    };
                    let set = PreservedSet::capture(sim, ctx.registry, &ids);
                    sim.despawn_particles(&ids);
                    let new_ids = set.restore(&mut red.sim, ctx.registry);
                    for k in new_ids {
                        red.merged.remove(&k);
                    }
                }
                LodLevel::Ativo => {}
            }
        }
        n
    }

    /// Guarda um conjunto parado na região: congelado, na reduzida; no resumo, na agregada.
    fn guardar_conjunto(
        &mut self,
        c: RegionCoord,
        set: PreservedSet,
        ctx: &LodContext,
        disk: &Disk,
    ) {
        if self.level(c) != LodLevel::Agregado {
            self.merge_frozen(c, set);
            return;
        }
        let mut parte = RegionSummary::new(c, self.grid.bounds(c), self.grid.area());
        parte.preserved = set;
        let mut s = self.take_summary(c, ctx, disk);
        self.add_pending(c, &mut s);
        parte.time_s = s.time_s;
        s.merge(parte, &self.aggregate.classes);
        self.aggregate.insert(s);
    }

    /// Junta um conjunto aos congelados da região.
    fn merge_frozen(&mut self, c: RegionCoord, novo: PreservedSet) {
        if novo.is_empty() {
            return;
        }
        let atual = match self.extra.congelados.remove(&c) {
            Some(a) => a,
            None => {
                self.extra.congelados.insert(c, novo);
                return;
            }
        };
        let b = self.grid.bounds(c);
        let mut s = RegionSummary::new(c, b, self.grid.area());
        s.preserved = atual;
        let mut parte = RegionSummary::new(c, b, self.grid.area());
        parte.preserved = novo;
        s.merge(parte, &self.aggregate.classes);
        self.extra.congelados.insert(c, s.preserved);
    }

    /// Guarda no resumo da região agregada `c` as partículas `ids` de entidades recém-construídas
    /// pela fila de construção: corpos preservados inteiros (como numa região agregada que já
    /// tinha construções), material solto em totais. Trabalha com as partículas dadas, não com
    /// a classificação por região (a do `sim-lod` usa a média simples num lugar e o centro de
    /// massa no outro, e um corpo bem na borda de duas regiões ficaria de fora das duas).
    fn park_in_summary(
        &mut self,
        c: RegionCoord,
        ids: &[u32],
        sim: &mut Sim,
        ctx: &LodContext,
        disk: &Disk,
    ) {
        let mut ids: Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&i| sim.particles.is_alive(i))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return;
        }
        let (corpos, soltas): (Vec<u32>, Vec<u32>) = ids
            .iter()
            .partition(|&&i| sim.particles.body[i as usize].is_some());
        let region = self.grid.region(c);
        let mut parte = aggregate_loose(
            &region,
            sim,
            ctx.registry,
            &soltas,
            self.grid.area(),
            &self.aggregate.classes,
            self.aggregate.time_s,
        );
        if !corpos.is_empty() {
            parte.preserved = PreservedSet::capture(sim, ctx.registry, &corpos);
            sim.despawn_particles(&corpos);
        }
        let mut s = self.take_summary(c, ctx, disk);
        self.add_pending(c, &mut s);
        s.merge(parte, &self.aggregate.classes);
        self.aggregate.insert(s);
    }

    /// Leva as partículas `ids` do `Sim` principal para a região reduzida `c` (entidades
    /// acordadas numa região que subiu direto para reduzido): corpos importantes parados
    /// congelados, o resto no `Sim` da região.
    fn absorb_into_reduced(
        &mut self,
        c: RegionCoord,
        ids: &[u32],
        sim: &mut Sim,
        ctx: &LodContext,
    ) {
        let mut ids: Vec<u32> = ids
            .iter()
            .copied()
            .filter(|&i| sim.particles.is_alive(i))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return;
        }
        let (parados, soltos) = split_resting(sim, &ids, ctx.important_bodies, &self.articulados);
        let congelado = PreservedSet::capture(sim, ctx.registry, &parados);
        let captured = PreservedSet::capture(sim, ctx.registry, &soltos);
        sim.despawn_particles(&ids);
        match self.reduced.get_mut(&c).map(Arc::make_mut) {
            Some(red) => {
                for k in captured.restore(&mut red.sim, ctx.registry) {
                    red.merged.remove(&k);
                }
            }
            // sem o `Sim` da região (não deveria acontecer): ficam congeladas
            None => self.merge_frozen(c, captured),
        }
        self.merge_frozen(c, congelado);
    }

    fn wants_stream_in(&self, foci: &[Vec3]) -> bool {
        self.on_disk.iter().any(|&c| {
            !self.extra.carregando.contains_key(&c)
                && self
                    .policy
                    .wants_loaded(self.grid.distance_to_foci(c, foci), false)
        })
    }

    /// Pede ao disco as regiões a menos de `load_radius` dos focos, as mais perto primeiro e no
    /// máximo `limite` (o resto fica para o passo seguinte). Entram [`ATRASO_DISCO`] passos
    /// depois ([`Self::receber`]).
    fn stream_in(&mut self, foci: &[Vec3], disk: &mut Disk, limite: usize) {
        let mut near: Vec<(f32, RegionCoord)> = self
            .on_disk
            .iter()
            .filter(|c| !self.extra.carregando.contains_key(c))
            .map(|&c| (self.grid.distance_to_foci(c, foci), c))
            .filter(|&(d, _)| self.policy.wants_loaded(d, false))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if near.len() > limite {
            near.truncate(limite);
            self.extra.pendente = true;
        }
        for (_, c) in near {
            disk.pedir(c);
            self.extra.carregando.insert(c, self.step + ATRASO_DISCO);
        }
    }

    /// Põe no agregado as regiões lidas cujo passo chegou.
    fn receber(&mut self, clima: &dyn ClimateSource, disk: &mut Disk, out: &mut Saida) {
        let agora: Vec<RegionCoord> = self
            .extra
            .carregando
            .iter()
            .filter(|(_, p)| **p <= self.step)
            .map(|(c, _)| *c)
            .collect();
        for c in agora {
            self.extra.carregando.remove(&c);
            // subiu de nível antes: já foi lida
            if self.on_disk.contains(&c) {
                match disk.load(c) {
                    Ok(Some(mut s)) => {
                        self.aggregate.catch_up(&mut s, clima);
                        self.aggregate.insert(s);
                        self.on_disk.remove(&c);
                        self.disk_hashes.remove(&c);
                        out.rep.loaded.push(c);
                    }
                    Ok(None) => {
                        self.on_disk.remove(&c);
                        self.disk_hashes.remove(&c);
                    }
                    Err(e) => out.rep.errors.push(e),
                }
            }
            disk.esquecer(c);
        }
    }

    /// Manda para o disco (e tira da memória) as regiões agregadas além de `unload_radius`, as
    /// mais longe primeiro e no máximo `limite` (o resto fica para o passo seguinte). Codificar e
    /// gravar correm fora do passo.
    fn stream_out(&mut self, foci: &[Vec3], disk: &mut Disk, out: &mut Saida, limite: usize) {
        if foci.is_empty() {
            return;
        }
        let mut far: Vec<(f32, RegionCoord)> = self
            .aggregate
            .regions
            .keys()
            .map(|&c| (self.grid.distance_to_foci(c, foci), c))
            .filter(|&(d, c)| {
                self.level(c) == LodLevel::Agregado && !self.policy.wants_loaded(d, true)
            })
            .collect();
        far.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        if far.len() > limite {
            far.truncate(limite);
            self.extra.pendente = true;
        }
        for (_, c) in far {
            let Some(s) = self.aggregate.remove(c) else {
                continue;
            };
            disk.save(s);
            self.on_disk.insert(c);
            self.disk_hashes.remove(&c);
            out.rep.saved.push(c);
        }
        disk.arrumar(&self.on_disk);
    }

    /// Trocas de nível desejadas pelos focos (sem executar), dentro do orçamento do passo:
    /// subidas (inclusive regiões com entidades adormecidas a construir) das mais perto para
    /// as mais longe, descidas das mais longe para as mais perto. Uma região agregada que iria
    /// para reduzido com entidades na fila de construção (`na_fila`) espera a fila. Sobrando troca para depois,
    /// marca `extra.pendente` (o próximo passo decide de novo). Descidas vêm primeiro na lista
    /// (liberam partículas antes de outras serem criadas).
    fn plan(
        &mut self,
        foci: &[Vec3],
        orc: Orcamento,
        na_fila: &BTreeSet<RegionCoord>,
        agitadas: &BTreeSet<RegionCoord>,
        fogo: &BTreeSet<RegionCoord>,
    ) -> Vec<Troca> {
        let dormentes: BTreeSet<RegionCoord> = self.extra.adormecidas.values().copied().collect();
        let mut cands: BTreeSet<RegionCoord> = self.levels.keys().copied().collect();
        let reach = self.policy.reduced_radius + self.policy.hysteresis;
        for c in self.grid.regions_near(foci, reach) {
            if self.aggregate.regions.contains_key(&c)
                || self.on_disk.contains(&c)
                || dormentes.contains(&c)
            {
                cands.insert(c);
            }
        }
        let mut subidas = Vec::new();
        let mut descidas = Vec::new();
        for c in cands {
            if self.amostra.as_ref().is_some_and(|a| a.coord == c) {
                continue;
            }
            let cur = self.level(c);
            let dist = self.grid.distance_to_foci(c, foci);
            let mut para = self.policy.desired(dist, cur);
            let cedo = ANTECEDENCIA_VOLTA.min(0.5 * self.policy.hysteresis.max(0.0));
            if (cur, para) == (LodLevel::Reduzido, LodLevel::Reduzido)
                && dist <= self.policy.active_radius + cedo
            {
                para = LodLevel::Ativo;
            }
            let acordar = para != LodLevel::Agregado && dormentes.contains(&c);
            if para == cur && !acordar {
                continue;
            }
            if acordar
                && cur == LodLevel::Agregado
                && para == LodLevel::Reduzido
                && na_fila.contains(&c)
            {
                // a fila de construção ainda tem entidades da região: sobe quando acabar
                self.extra.pendente = true;
                continue;
            }
            let t = Troca {
                coord: c,
                para,
                dist,
                acordar,
            };
            if acordar || para.detail() > cur.detail() {
                subidas.push(t);
            } else {
                descidas.push(t);
            }
        }
        self.esperar_parar(&mut descidas, agitadas, fogo);
        subidas.sort_by(|a, b| a.dist.total_cmp(&b.dist).then(a.coord.cmp(&b.coord)));
        descidas.sort_by(|a, b| b.dist.total_cmp(&a.dist).then(a.coord.cmp(&b.coord)));
        let (ls, ld) = (
            Orcamento::limite(orc.subidas),
            Orcamento::limite(orc.descidas),
        );
        if subidas.len() > ls || descidas.len() > ld {
            self.extra.pendente = true;
        }
        subidas.truncate(ls);
        descidas.truncate(ld);
        descidas.extend(subidas);
        descidas
    }

    /// Regiões com construção, árvore ou rocha em chamas: das ativas que vão descer (`descem`) e das reduzidas que
    /// os focos já mandam agregar.
    fn com_fogo(
        &self,
        descem: &BTreeSet<RegionCoord>,
        foci: &[Vec3],
        sim: &Sim,
        importantes: &[BodyId],
    ) -> BTreeSet<RegionCoord> {
        let mut r = BTreeSet::new();
        if !descem.is_empty() {
            let mut quentes = corpos_em_chamas(sim, sim.particles.alive());
            quentes.retain(|b| importantes.contains(b));
            r = self.regioes_dos_corpos(sim, &quentes);
            r.retain(|c| descem.contains(c));
        }
        for (c, red) in &self.reduced {
            let d = self.grid.distance_to_foci(*c, foci);
            if self.policy.desired(d, LodLevel::Reduzido) == LodLevel::Agregado
                && corpos_em_chamas(&red.sim, red.sim.particles.alive())
                    .iter()
                    .any(|b| importantes.contains(b))
            {
                r.insert(*c);
            }
        }
        r
    }

    /// Regiões do centro de cada corpo.
    fn regioes_dos_corpos(&self, sim: &Sim, corpos: &BTreeSet<BodyId>) -> BTreeSet<RegionCoord> {
        if corpos.is_empty() {
            return BTreeSet::new();
        }
        let p = &sim.particles;
        let mut soma: BTreeMap<BodyId, (Vec3, u32)> = BTreeMap::new();
        for i in p.alive() {
            let k = i as usize;
            if corpos.contains(&p.body[k]) {
                let e = soma.entry(p.body[k]).or_default();
                e.0 += p.pos[k];
                e.1 += 1;
            }
        }
        (soma.values())
            .map(|(s, n)| self.grid.coord_of(*s / *n as f32))
            .collect()
    }

    /// Regiões ativas que os focos já mandam descer.
    fn vao_descer(&self, foci: &[Vec3]) -> BTreeSet<RegionCoord> {
        let desce = |c: RegionCoord| {
            let d = self.grid.distance_to_foci(c, foci);
            self.policy.desired(d, LodLevel::Ativo) != LodLevel::Ativo
        };
        (self.levels.iter())
            .filter(|(c, l)| **l == LodLevel::Ativo && desce(**c))
            .map(|(c, _)| *c)
            .collect()
    }

    /// Das regiões dadas, as que têm construção, árvore ou rocha se mexendo.
    fn com_movimento(
        &self,
        regioes: &BTreeSet<RegionCoord>,
        sim: &Sim,
        importantes: &[BodyId],
        articulados: &BTreeSet<BodyId>,
    ) -> BTreeSet<RegionCoord> {
        let p = &sim.particles;
        let mut corpos: BTreeMap<BodyId, (Vec3, u32, bool)> = (importantes.iter())
            .filter(|b| !articulados.contains(b))
            .map(|b| (*b, (Vec3::ZERO, 0, false)))
            .collect();
        for i in p.alive() {
            let k = i as usize;
            if p.body[k].is_some()
                && let Some(e) = corpos.get_mut(&p.body[k])
            {
                e.0 += p.pos[k];
                e.1 += 1;
                e.2 |= p.vel[k].length() >= PARADO_MS;
            }
        }
        (corpos.values())
            .filter(|(_, n, anda)| *anda && *n > 0)
            .map(|(s, n, _)| self.grid.coord_of(*s / *n as f32))
            .filter(|c| regioes.contains(c))
            .collect()
    }

    /// Tira das descidas as regiões que esperam um corpo parar ou o fogo dele acabar: das ativas, no máximo
    /// [`ESPERA_MAX`], as mais perto dos focos primeiro. Cada uma espera até [`CALMA_PASSOS`] sem movimento nem
    /// fogo, ou [`ESPERA_PASSOS`] ([`FOGO_PASSOS`] com fogo) desde que devia ter descido. A ativa em chamas que não
    /// coube na espera desce só até reduzida.
    fn esperar_parar(
        &mut self,
        descidas: &mut Vec<Troca>,
        agitadas: &BTreeSet<RegionCoord>,
        fogo: &BTreeSet<RegionCoord>,
    ) {
        let querem: BTreeSet<RegionCoord> = descidas.iter().map(|t| t.coord).collect();
        self.extra.esperando.retain(|c, _| querem.contains(c));
        let ativa = |c: &RegionCoord| self.levels.get(c) == Some(&LodLevel::Ativo);
        let mut vagas =
            ESPERA_MAX.saturating_sub(self.extra.esperando.keys().filter(|c| ativa(c)).count());
        let mut novas: Vec<(f32, RegionCoord)> = (descidas.iter())
            .filter(|t| agitadas.contains(&t.coord) || fogo.contains(&t.coord))
            .filter(|t| !self.extra.esperando.contains_key(&t.coord))
            .map(|t| (t.dist, t.coord))
            .collect();
        novas.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        for (_, c) in novas {
            if ativa(&c) {
                if vagas == 0 {
                    continue;
                }
                vagas -= 1;
            }
            self.extra.esperando.insert(c, (self.step, 0));
        }
        for (c, e) in &mut self.extra.esperando {
            if agitadas.contains(c) || fogo.contains(c) {
                e.1 = self.step + CALMA_PASSOS;
            }
        }
        for t in descidas.iter_mut() {
            if ativa(&t.coord)
                && fogo.contains(&t.coord)
                && !self.extra.esperando.contains_key(&t.coord)
            {
                t.para = LodLevel::Reduzido;
            }
        }
        let espera = &self.extra.esperando;
        descidas.retain(|t| {
            espera.get(&t.coord).is_none_or(|&(desde, calma)| {
                let teto = if fogo.contains(&t.coord) {
                    FOGO_PASSOS
                } else {
                    ESPERA_PASSOS
                };
                self.step >= calma.min(desde + teto)
            })
        });
    }

    /// Regiões que só têm entidades adormecidas (nenhum outro estado: nem partículas, nem
    /// resumo, nem disco). Contam como "em disco": o conteúdo delas está no arquivo da cena.
    fn dormant_only_regions(&self) -> BTreeSet<RegionCoord> {
        self.extra
            .adormecidas
            .values()
            .copied()
            .filter(|c| {
                !self.aggregate.regions.contains_key(c)
                    && !self.on_disk.contains(c)
                    && self.levels.get(c).is_none_or(|l| *l == LodLevel::Agregado)
            })
            .collect()
    }

    /// Os `Sim` reduzidos avançam neste passo: o avanço pedido no passo marcado anterior entra e o próximo sai.
    fn passo_das_reduzidas(&self) -> bool {
        let cada = u64::from(self.policy.reduced_every.max(1));
        self.step.is_multiple_of(cada)
    }

    /// Manda avançar, fora do passo, os `Sim` reduzidos (com a temperatura ambiente do clima da região) e
    /// aplicar as transições de material neles. O passo deles acompanha o passo atual do mundo (`dt × every`,
    /// que o governador de ritmo pode trocar), com os subpassos subindo para o subpasso não passar de 2× o da
    /// configuração reduzida no passo base da cena. O resultado entra em [`Self::receber_avanco`].
    fn avancar_reduzidas(
        &mut self,
        sim: &Sim,
        registry: &MaterialRegistry,
        clima: &Climate,
        base: (f32, u32),
    ) {
        if !self.passo_das_reduzidas() || self.reduced.is_empty() {
            return;
        }
        let ares: Vec<_> = (self.reduced.keys())
            .map(|c| clima.region_average(&self.grid.bounds(*c)))
            .collect();
        let dt_mundo = sim.config.dt;
        let ativas: BTreeSet<RegionCoord> = (self.levels.iter())
            .filter(|(_, l)| **l == LodLevel::Ativo)
            .map(|(c, _)| *c)
            .collect();
        // o líquido do `Sim` principal junto da divisa também segura o de longe
        let caixas: Vec<Aabb> = self.reduced.keys().map(|c| self.grid.bounds(*c)).collect();
        let p = &sim.particles;
        let do_mundo: Vec<_> = (p.alive())
            .filter(|&i| {
                let k = i as usize;
                p.phase[k] == Phase::Liquid
                    && (caixas.iter())
                        .any(|b| sim_lod::reduced::ao_alcance(b, p.pos[k], p.radius[k]))
            })
            .map(|i| sim_lod::reduced::copia(sim, i))
            .collect();
        let (grade, registro) = (self.grid.clone(), registry.clone());
        let (partida, motores) = (self.reduced.clone(), self.engines.clone());
        let repouso = self.extra.repouso.clone();
        let regioes = partida.clone();
        let tarefa = Tarefa::nova(move || {
            let lista: Vec<_> = regioes.iter().zip(ares).collect();
            let passo = |((c, antes), ar): &((&RegionCoord, &Arc<ReducedRegion>), _)| {
                let ar: &crate::climate::ClimateSample = ar;
                // todas partem do mesmo instante: a ordem entre elas não muda nada
                let caixa = grade.bounds(**c);
                let vizinhas: Vec<_> = (regioes.iter())
                    .filter(|(outra, _)| outra != c)
                    .flat_map(|(_, r)| r.perto_de(&caixa))
                    .chain(
                        (do_mundo.iter().copied())
                            .filter(|v| sim_lod::reduced::ao_alcance(&caixa, v.pos, v.radius)),
                    )
                    .collect();
                if let Some(t) = repouso.get(c)
                    && (t - ar.temperatura).abs() < ACORDA_COM_CALOR
                    && ar.precipitacao <= 0.0
                    && vizinhas.iter().all(|v| v.vel.length() < PARADA_AO_LADO)
                    && em_repouso(&antes.sim)
                {
                    return None;
                }
                let mut red = ReducedRegion::clone(antes);
                red.sim.config.ambient_temperature = ar.temperatura;
                let every = red.every.max(1) as f32;
                let dt = dt_mundo * every;
                if (red.sim.config.dt - dt).abs() > 1e-7 {
                    let n_base = base.1.clamp(1, 4);
                    let dt_base = base.0 * every;
                    let h_base = dt_base / n_base as f32;
                    red.sim.config.dt = dt;
                    red.sim.config.substeps = if dt <= dt_base * (1.0 + 1e-4) {
                        ((dt / h_base - 1e-4).ceil() as u32).clamp(1, n_base)
                    } else {
                        ((dt / (h_base * 2.0) - 1e-4).ceil() as u32).clamp(n_base, 16)
                    };
                }
                red.avancar(&vizinhas);
                let mut motor = motores.get(c).cloned();
                if let Some(e) = &mut motor {
                    e.apply(&mut red.sim, &registro, dt);
                }
                let mut cruzaram: BTreeMap<RegionCoord, Vec<u32>> = BTreeMap::new();
                let p = &red.sim.particles;
                let fora: Vec<(u32, RegionCoord)> = (p.alive())
                    .map(|i| (i, grade.coord_of(p.pos[i as usize])))
                    .filter(|&(i, onde)| {
                        // para o `Sim` principal só passa inteira: as partes dela não voltam para cá
                        let inteira =
                            || grade.distance(**c, p.pos[i as usize]) > p.radius[i as usize];
                        onde != **c
                            && (regioes.contains_key(&onde) || ativas.contains(&onde) && inteira())
                    })
                    .collect();
                if !fora.is_empty() {
                    let soltas = sim_lod::reduced::loose_mask(&red.sim);
                    for (i, onde) in fora.into_iter().filter(|(i, _)| soltas[*i as usize]) {
                        cruzaram.entry(onde).or_default().push(i);
                    }
                }
                Some(Andou {
                    parou: em_repouso(&red.sim).then_some(ar.temperatura),
                    red: Arc::new(red),
                    motor,
                    cruzaram,
                })
            };
            lista.par_iter().filter_map(passo).collect()
        });
        self.avanco = Some(Avanco {
            entra: self.step + u64::from(self.policy.reduced_every.max(1)),
            partida,
            tarefa,
        });
    }

    /// Põe no lugar o avanço cujo passo chegou, esperando por ele se preciso, e entrega às vizinhas o que cruzou
    /// a divisa (ou ao `Sim` principal, se a região ao lado é ativa). Região mexida ou que trocou de nível nesse
    /// meio-tempo fica como está. Devolve quantas avançaram.
    fn receber_avanco(&mut self, sim: &mut Sim, registry: &MaterialRegistry) -> u32 {
        let Some(a) = self.avanco.take_if(|a| a.entra <= self.step) else {
            return 0;
        };
        let feitos = a.tarefa.esperar().cloned().unwrap_or_default();
        let valem: BTreeSet<RegionCoord> = (a.valem(&self.reduced)).collect();
        // sem outro dono, trocar partículas entre elas não copia a região
        drop(a);
        let mut trocas = Vec::new();
        let mut n = 0;
        for f in feitos {
            let c = f.red.coord;
            if !valem.contains(&c) {
                continue;
            }
            n += 1;
            match f.parou {
                Some(t) => self.extra.repouso.insert(c, t),
                None => self.extra.repouso.remove(&c),
            };
            if let Some(m) = f.motor {
                self.engines.insert(c, m);
            }
            self.reduced.insert(c, f.red);
            trocas.extend(f.cruzaram.into_iter().map(|(para, ids)| (c, para, ids)));
        }
        for (de, para, ids) in trocas {
            if let Some(mut sai) = self.reduced.remove(&de) {
                if let Some(entra) = self.reduced.get_mut(&para) {
                    Arc::make_mut(&mut sai).passar(&ids, Arc::make_mut(entra), registry);
                } else if self.level(para) == LodLevel::Ativo {
                    let set = Arc::make_mut(&mut sai).soltar(&ids, registry);
                    let ids = set.restore(sim, registry);
                    encaixar_soltas(sim, &ids);
                }
                self.reduced.insert(de, sai);
            }
        }
        let reduced = &self.reduced;
        self.extra.repouso.retain(|c, _| reduced.contains_key(c));
        n
    }

    /// Métricas: contadores acumulados mais o estado atual (calculado na hora).
    fn computed_metrics(&self) -> LodMetrics {
        let mut m = self.metricas.clone();
        m.ativas = self
            .levels
            .values()
            .filter(|l| **l == LodLevel::Ativo)
            .count();
        m.reduzidas = self.reduced.len();
        m.agregadas = self.aggregate.regions.len();
        m.em_disco = self.on_disk.len() + self.dormant_only_regions().len();
        let reduzidas = || {
            (self.reduced.values().map(|r| &**r)).chain(self.voltas.iter().flat_map(|v| &v.regioes))
        };
        m.particulas_reduzidas = reduzidas()
            .map(|r| r.sim.particles.alive_count() as u64)
            .sum();
        m.representadas_reduzidas = reduzidas()
            .map(ReducedRegion::represented_count)
            .sum::<u64>()
            + self
                .extra
                .congelados
                .values()
                .map(|s| s.len() as u64)
                .sum::<u64>();
        m.passos = self.step;
        m.anos_agregado = self.aggregate.time_s / sim_lod::YEAR_S;
        let mut pop: BTreeMap<String, f64> = BTreeMap::new();
        for s in self.aggregate.regions.values() {
            for (k, g) in &s.population {
                *pop.entry(k.clone()).or_default() += g.count;
            }
        }
        for p in self.pending_population.values() {
            for (k, g) in p {
                *pop.entry(k.clone()).or_default() += g.count;
            }
        }
        for r in self.reduced.values() {
            for (k, g) in &r.pending_population {
                *pop.entry(k.clone()).or_default() += g.count;
            }
        }
        m.populacao = pop;
        m.biomassa_kg = self.aggregate.regions.values().map(|s| s.biomass).sum();
        m.agua_kg = self.aggregate.regions.values().map(|s| s.water_mass).sum();
        m
    }
}

/// Foco de uma câmera (posição dela ou do alvo, com a posição de cada entidade dada por
/// `pos`).
fn camera_focus_with(c: &CameraDef, pos: &dyn Fn(&str) -> Option<Vec3>) -> Option<Vec3> {
    match &c.mode {
        CameraMode::Free { position, .. }
        | CameraMode::Fixed { position, .. }
        | CameraMode::FixedLookAt { position, .. } => Some(*position),
        CameraMode::Head { entity }
        | CameraMode::ThirdPerson { target: entity, .. }
        | CameraMode::Side2D { target: entity, .. }
        | CameraMode::Top2D { target: entity, .. } => pos(entity),
        CameraMode::Orbit { center, .. } => match center {
            OrbitCenter::Point(p) => Some(*p),
            OrbitCenter::Entity(e) => pos(e),
        },
        CameraMode::Rail { points, .. } => points.first().copied(),
    }
}

/// Foco de uma câmera do mundo vivo.
fn camera_focus<G: SceneGame>(world: &World<G>, c: &CameraDef) -> Option<Vec3> {
    camera_focus_with(c, &|id| world.entity_position(id))
}

/// Focos pelas definições da cena, antes de construir o mundo (câmera ativa e entidades com
/// etiqueta de jogador, nas transformações autorais).
fn scene_focus_points<G: SceneGame>(
    world: &World<G>,
    entidades: &[crate::scene::SceneEntity],
) -> Vec<Vec3> {
    use crate::scene::EntityKind;
    let pos = |id: &str| {
        entidades
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.transform.translation)
    };
    let mut v = Vec::new();
    if let Some(ativa) = world.cameras.ativa.as_deref()
        && let Some(EntityKind::Camera(c)) =
            entidades.iter().find(|e| e.id == ativa).map(|e| &e.kind)
        && let Some(p) = camera_focus_with(c, &pos)
    {
        v.push(p);
    }
    for e in entidades {
        if e.tags.iter().any(|t| PLAYER_TAGS.contains(&t.as_str())) {
            v.push(e.transform.translation);
        }
    }
    v.retain(|p| p.is_finite());
    v
}

/// Etiquetas que fazem de uma entidade um foco (e um corpo importante).
pub const PLAYER_TAGS: [&str; 2] = ["jogador", "player"];

/// Focos dos níveis de detalhe: câmera ativa, entidades com etiqueta de jogador e extras.
pub fn focus_points<G: SceneGame>(world: &World<G>, extras: &BTreeMap<String, Vec3>) -> Vec<Vec3> {
    let mut v = Vec::new();
    if let Some(c) = world.active_camera()
        && let Some(p) = camera_focus(world, c)
        && p.is_finite()
    {
        v.push(p);
    }
    v.extend(sim_foci(world, extras));
    v
}

/// Os focos que não dependem de onde se olha: jogadores e extras.
fn sim_foci<G: SceneGame>(world: &World<G>, extras: &BTreeMap<String, Vec3>) -> Vec<Vec3> {
    let mut v = Vec::new();
    for e in world.entities.values() {
        if e.vivo
            && e.tags.iter().any(|t| PLAYER_TAGS.contains(&t.as_str()))
            && let Some(p) = world.entity_position(&e.id)
        {
            v.push(p);
        }
    }
    v.extend(extras.values().copied());
    v.retain(|p| p.is_finite());
    v
}

/// Corpos cuja identidade é preservada nas trocas: objetos com forma (assets e geradores
/// ligados), entidades `importante`/jogador e corpos articulados sem espécie de população.
fn important_bodies<G: SceneGame>(
    world: &World<G>,
    especies: &BTreeMap<BodyId, String>,
) -> Vec<BodyId> {
    let assets = world.extension::<AssetsExtension>();
    let mut v: BTreeSet<BodyId> = BTreeSet::new();
    for e in world.entities.values() {
        if !e.corpo.is_some() {
            continue;
        }
        let marcado = e
            .tags
            .iter()
            .any(|t| t == "importante" || PLAYER_TAGS.contains(&t.as_str()));
        let corpo_articulado = e.tipo == "corpo";
        let importante = if corpo_articulado {
            marcado || !especies.contains_key(&e.corpo)
        } else {
            marcado || assets.is_none_or(|a| a.is_structured(&e.id))
        };
        if importante {
            v.insert(e.corpo);
        }
    }
    v.into_iter().collect()
}

/// Dados da extensão `corpos` para a população.
fn population_data<G: SceneGame>(
    world: &World<G>,
) -> (
    BTreeMap<BodyId, String>,
    BTreeMap<String, PopulationTemplate>,
) {
    match world.extension::<BodiesExtension>() {
        Some(b) => (b.population_species(), b.population_templates()),
        None => (BTreeMap::new(), BTreeMap::new()),
    }
}

/// Extensão de níveis de detalhe.
pub struct LodExtension {
    cfg: LodConfig,
    estado: Option<Estado>,
    disco: Disk,
    ultimo: Vec<TransitionRecord>,
    pasta_base: Option<PathBuf>,
}

impl std::fmt::Debug for LodExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LodExtension")
            .field("regiao_m", &self.cfg.tamanho_regiao)
            .field("disco", &self.disco.dir())
            .field("metricas", &self.estado.as_ref().map(|e| &e.metricas))
            .finish()
    }
}

impl Drop for LodExtension {
    fn drop(&mut self) {
        self.disco.terminar();
        if let Some(d) = self.disco.dir() {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

impl LodExtension {
    /// Extensão com a configuração dada; regiões em disco sob `raiz` (ou na memória).
    pub fn new(cfg: LodConfig, raiz: Option<&Path>) -> Self {
        let pasta_base = cfg
            .pasta_regioes
            .clone()
            .or_else(|| raiz.map(|r| r.join(".evengia").join("regioes")));
        Self {
            cfg,
            estado: None,
            disco: Disk::default(),
            ultimo: Vec::new(),
            pasta_base,
        }
    }

    fn open_disk(&mut self, cena: &str) {
        let Some(base) = &self.pasta_base else {
            return;
        };
        let slug: String = cena
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        let inst = format!(
            "{}-{}",
            std::process::id(),
            INSTANCIAS.fetch_add(1, Ordering::Relaxed)
        );
        let dir = base
            .join(if slug.is_empty() { "cena".into() } else { slug })
            .join(inst);
        match RegionStore::new(&dir) {
            Ok(st) => {
                self.disco = Disk {
                    pasta: Some(st),
                    ..Disk::default()
                }
            }
            Err(e) => tracing::warn!("lod: pasta de regiões indisponível ({e}); usando memória"),
        }
    }

    fn ensure_state<G: SceneGame>(&mut self, world: &World<G>) {
        if self.estado.is_none() {
            let regras = world
                .extension::<MaterialsExtension>()
                .map(|m| m.library().rules().clone())
                .unwrap_or_default();
            self.estado = Some(Estado::new(
                &self.cfg,
                &world.sim.config,
                &world.materiais,
                world.scene.seed,
                regras,
            ));
        }
    }

    /// Nível de uma região.
    pub fn level(&self, c: RegionCoord) -> LodLevel {
        self.estado.as_ref().map_or(LodLevel::Ativo, |e| e.level(c))
    }

    /// Raios dos níveis.
    pub fn politica(&self) -> Option<&LodPolicy> {
        self.estado.as_ref().map(|e| &e.policy)
    }

    /// Grade de regiões.
    pub fn grid(&self) -> Option<&RegionGrid> {
        self.estado.as_ref().map(|e| &e.grid)
    }

    /// Mundo agregado.
    pub fn aggregate(&self) -> Option<&AggregateWorld> {
        self.estado.as_ref().map(|e| &e.aggregate)
    }

    /// Região reduzida (com o `Sim` dela).
    pub fn reduced(&self, c: RegionCoord) -> Option<&ReducedRegion> {
        self.estado
            .as_ref()
            .and_then(|e| e.reduced.get(&c).map(|r| &**r))
    }

    /// Trocas de nível do último passo.
    pub fn last_transitions(&self) -> &[TransitionRecord] {
        &self.ultimo
    }

    /// Recalibrações feitas pelas amostragens das eras.
    pub fn calibrations(&self) -> &[Calibration] {
        self.estado
            .as_ref()
            .map_or(&[], |e| e.calibracoes.as_slice())
    }

    /// Pasta das regiões em disco (`None` = memória).
    pub fn disk_dir(&self) -> Option<&Path> {
        self.disco.dir()
    }

    /// Métricas atuais.
    pub fn metrics(&self) -> LodMetrics {
        self.estado
            .as_ref()
            .map(Estado::computed_metrics)
            .unwrap_or_default()
    }

    /// Regiões conhecidas e o nível de cada uma, em ordem de coordenada. Barato; massas e contagens,
    /// que percorrem as partículas guardadas, só em [`LodExtension::region_views`].
    pub fn niveis(&self) -> Vec<(RegionCoord, LodLevel)> {
        let Some(e) = &self.estado else {
            return Vec::new();
        };
        let mut todas: BTreeSet<RegionCoord> = e.levels.keys().copied().collect();
        todas.extend(e.aggregate.regions.keys().copied());
        todas.extend(e.on_disk.iter().copied());
        todas.extend(e.dormant_only_regions());
        todas.into_iter().map(|c| (c, e.level(c))).collect()
    }

    /// Caixas e níveis de todas as regiões conhecidas (para a visualização de LOD).
    /// `vertical` = faixa Y desenhada nas colunas (ex.: os limites da simulação).
    pub fn region_views(&self, vertical: (f32, f32)) -> Vec<LodRegionView> {
        let Some(e) = &self.estado else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let so_adormecidas = e.dormant_only_regions();
        for (c, _) in self.niveis() {
            let mut caixa = e.grid.bounds(c);
            if e.grid.layout != sim_lod::RegionLayout::Cells {
                caixa.min.y = vertical.0;
                caixa.max.y = vertical.1;
            }
            let nivel = e.level(c);
            let (particulas, representadas, massa) = match nivel {
                LodLevel::Reduzido => {
                    let (n_cong, m_cong) = e
                        .extra
                        .congelados
                        .get(&c)
                        .map_or((0, 0.0), |s| (s.len() as u64, s.ledger().total_mass));
                    e.reduced.get(&c).map_or((0, n_cong, m_cong), |r| {
                        (
                            r.sim.particles.alive_count() as u64,
                            r.represented_count() + n_cong,
                            m_cong
                                + r.sim
                                    .particles
                                    .alive()
                                    .map(|i| {
                                        let w = r.sim.particles.inv_mass[i as usize];
                                        if w > 0.0 { 1.0 / w as f64 } else { 0.0 }
                                    })
                                    .sum::<f64>(),
                        )
                    })
                }
                LodLevel::Agregado => (
                    0,
                    0,
                    e.aggregate
                        .regions
                        .get(&c)
                        .map_or(0.0, RegionSummary::total_mass),
                ),
                LodLevel::Ativo => (0, 0, 0.0),
            };
            out.push(LodRegionView {
                coord: c,
                caixa,
                nivel,
                em_disco: e.on_disk.contains(&c) || so_adormecidas.contains(&c),
                particulas,
                representadas,
                massa_kg: massa,
            });
        }
        out
    }

    /// Define (ou move) um foco extra com nome (ex.: câmera do editor, ponto de interesse).
    pub fn set_focus(&mut self, nome: &str, pos: Vec3) {
        if let Some(e) = &mut self.estado {
            e.focos_extras.insert(nome.to_string(), pos);
        }
    }

    /// Tira um foco extra.
    pub fn remove_focus(&mut self, nome: &str) -> bool {
        self.estado
            .as_mut()
            .is_some_and(|e| e.focos_extras.remove(nome).is_some())
    }

    /// Focos extras.
    pub fn extra_foci(&self) -> BTreeMap<String, Vec3> {
        self.estado
            .as_ref()
            .map(|e| e.focos_extras.clone())
            .unwrap_or_default()
    }

    /// Leva a tabela de materiais nova aos `Sim` reduzidos (recarga a quente).
    pub fn sync_materials(&mut self, registry: &MaterialRegistry) {
        if let Some(e) = &mut self.estado {
            let t = registry.table();
            let voltando = e.voltas.iter_mut().flat_map(|v| &mut v.regioes);
            for r in (e.reduced.values_mut().map(Arc::make_mut)).chain(voltando) {
                r.sim.materials = t.clone();
            }
            let props = AggregateWorld::new(e.grid.clone(), registry).props;
            e.aggregate.props = props;
        }
    }

    /// Troca as regras de transição dos motores das regiões reduzidas.
    pub fn set_rules(&mut self, regras: &RuleSet) {
        if let Some(e) = &mut self.estado {
            e.rules = regras.clone();
            // o avanço em andamento usa as antigas: sai de novo no próximo passo marcado
            e.avanco = None;
            for m in e.engines.values_mut() {
                m.set_rules(regras.clone());
            }
        }
    }

    /// Liga o modo era (as trocas de nível pelos focos ficam suspensas; ver [`crate::eras`]).
    pub fn set_era_mode(&mut self, ligado: bool) {
        if let Some(e) = &mut self.estado {
            e.em_era = ligado;
        }
    }

    /// Executa trocas de nível com o contexto montado do mundo e aplica os efeitos (corpos
    /// devolvidos, absorvidos, população nova, mapa de partículas das entidades, eventos). As
    /// operações `extras` (entidades recém-construídas) vêm antes das trocas.
    fn run_transitions<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        foci: &[Vec3],
        plano: &[(RegionCoord, LodLevel)],
        soltas: Option<BTreeMap<RegionCoord, Vec<u32>>>,
        extras: Vec<OpExtra>,
    ) -> Saida {
        let mut saida = Saida::default();
        let Some(est) = self.estado.as_mut() else {
            return saida;
        };
        // corpos que ainda entravam em regiões que saem do nível ativo voltam inteiros para elas
        let saem: BTreeSet<RegionCoord> = plano
            .iter()
            .filter(|(_, l)| *l != LodLevel::Ativo)
            .map(|(c, _)| *c)
            .collect();
        // e o material solto que ainda voltava entra antes, para sair com o resto
        if (est.voltas.iter().flat_map(|v| &v.regioes)).any(|r| saem.contains(&r.coord)) {
            est.receber_voltas(&mut world.sim, &world.materiais, true);
        }
        let recolhidas = if saem.is_empty() {
            Vec::new()
        } else {
            world.recolher_entradas(|e| saem.contains(&est.grid.coord_of(e.centro())))
        };
        est.articulados = corpos_articulados(world);
        if !saem.is_empty() || !extras.is_empty() {
            world.anotar_pecas();
        }
        let (especies, modelos) = population_data(world);
        let importantes = important_bodies(world, &especies);
        let terreno = ColliderTerrain::from_sim(&world.sim);
        let proximo0 = world.peek_body().0;
        let criados;
        let proximo;
        let mut mexeu = false;
        {
            let ponte = PopulationBridge {
                especies,
                modelos,
                registro: &world.materiais,
                terreno: &terreno,
                proximo: Cell::new(proximo0),
                criados: RefCell::new(Vec::new()),
                maximo: est.max_individuos,
                dim: world.sim.config.dim,
                plano_z: world.sim.config.plane_z,
            };
            let grade = est.grid.clone();
            let clima = WorldClimateSource::new(&world.climate, &world.clock, &grade);
            let ctx = LodContext {
                registry: &world.materiais,
                terrain: &terreno,
                climate: &clima,
                important_bodies: &importantes,
                population: Some(&ponte),
            };
            if !foci.is_empty() {
                let limite = Orcamento::limite(self.cfg.orcamento_disco);
                est.stream_in(foci, &mut self.disco, limite);
            }
            for op in extras {
                mexeu = true;
                match op {
                    OpExtra::Guardar(c, set) => est.guardar_conjunto(c, set, &ctx, &self.disco),
                    OpExtra::Estacionar(c, ids) => {
                        est.park_in_summary(c, &ids, &mut world.sim, &ctx, &self.disco)
                    }
                    OpExtra::Reduzir(c, ids) => {
                        est.absorb_into_reduced(c, &ids, &mut world.sim, &ctx)
                    }
                }
            }
            for &(c, want) in plano {
                if let Some(r) =
                    est.set_level(c, want, &mut world.sim, &ctx, &self.disco, &mut saida)
                {
                    saida.rep.transitions.push(r);
                }
            }
            separar_soltas(&mut world.sim, &saida.voltaram);
            let voltam = std::mem::take(&mut saida.voltam);
            est.comecar_volta(&world.sim, &world.materiais, voltam);
            if est.em_era {
                est.receber_voltas(&mut world.sim, &world.materiais, true);
            }
            for set in recolhidas {
                let c = est.grid.coord_of(set.centro());
                est.guardar_conjunto(c, set, &ctx, &self.disco);
            }
            if let Some(by) = soltas {
                saida.rep.strays_absorbed =
                    est.absorb_strays(by, &mut world.sim, &ctx, &self.disco);
            }
            criados = ponte.criados.take();
            proximo = ponte.proximo.get();
        }
        world.reserve_bodies_until(proximo);
        for set in std::mem::take(&mut saida.entradas) {
            world.enfileirar_entrada(set, false);
        }
        est.metricas.soltas_absorvidas += saida.rep.strays_absorbed as u64;
        est.metricas.individuos_criados += criados.len() as u64;
        est.metricas.corpos_absorvidos += saida.absorvidos.len() as u64;
        if mexeu || !saida.rep.transitions.is_empty() {
            world.refresh_entity_particles();
        }
        let retornados = std::mem::take(&mut saida.retornados);
        let absorvidos = saida.absorvidos.clone();
        if !retornados.is_empty() || !absorvidos.is_empty() || !criados.is_empty() {
            world.with_extension::<BodiesExtension, _>(|b, w| {
                b.bodies_absorbed(w, &absorvidos);
                b.bodies_returned(w, &retornados);
                b.adopt_population(w, criados);
            });
        }
        for r in &saida.rep.transitions {
            let d = r.diff();
            world.emit(
                WorldEvent::new("lod.transition", NAME, &r.coord.to_string())
                    .with("de", r.from.label())
                    .with("para", r.to.label())
                    .with("particulas_antes", r.particles_before as i64)
                    .with("particulas_depois", r.particles_after as i64)
                    .with("erro_massa", d.mass_rel_error)
                    .with("erro_energia", d.energy_rel_error),
            );
        }
        saida
    }

    /// Executa as trocas planejadas. Região com entidades adormecidas que vai para reduzido:
    /// sobe direto (o resumo, se tiver, vira o `Sim` da região e os congelados), as entidades
    /// são construídas no `Sim` principal e levadas para a região reduzida. Que vai para ativo:
    /// sobe antes para ativa (desagregando o resumo), as entidades são construídas e só então
    /// vêm as trocas restantes.
    fn apply_plan<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        foci: &[Vec3],
        trocas: &[Troca],
        soltas: Option<BTreeMap<RegionCoord, Vec<u32>>>,
    ) -> Saida {
        let Some(est) = self.estado.as_mut() else {
            return Saida::default();
        };
        let mut antes: Vec<(RegionCoord, LodLevel)> = Vec::new();
        let mut acordar: Vec<RegionCoord> = Vec::new();
        let mut depois: Vec<(RegionCoord, LodLevel)> = Vec::new();
        let mut reduzir: Vec<RegionCoord> = Vec::new();
        for t in trocas {
            if !t.acordar {
                depois.push((t.coord, t.para));
                continue;
            }
            let cur = est.level(t.coord);
            if t.para == LodLevel::Reduzido && cur != LodLevel::Ativo {
                // sobe direto para reduzido (o resumo vira o `Sim` da região e os congelados);
                // as adormecidas são construídas e levadas para lá, sem passar pelo ativo
                if cur == LodLevel::Agregado {
                    antes.push((t.coord, LodLevel::Reduzido));
                }
                acordar.push(t.coord);
                reduzir.push(t.coord);
                continue;
            }
            if cur == LodLevel::Agregado {
                if est.aggregate.regions.contains_key(&t.coord) || est.on_disk.contains(&t.coord) {
                    antes.push((t.coord, LodLevel::Ativo));
                } else {
                    est.levels.insert(t.coord, LodLevel::Ativo);
                }
            }
            acordar.push(t.coord);
            let apos = if cur == LodLevel::Agregado {
                LodLevel::Ativo
            } else {
                cur
            };
            if apos != t.para {
                depois.push((t.coord, t.para));
            }
        }
        let mut saida = if !antes.is_empty() || soltas.is_some() || !foci.is_empty() {
            self.run_transitions(world, foci, &antes, soltas, Vec::new())
        } else {
            Saida::default()
        };
        let (acordadas, novos) = if acordar.is_empty() {
            Default::default()
        } else {
            self.wake_regions(world, &acordar)
        };
        // acordadas das regiões que subiram direto para reduzido: vão para a região reduzida
        let mut extras = Vec::new();
        for (c, set) in novos {
            if reduzir.contains(&c) {
                extras.push(OpExtra::Guardar(c, set));
            } else {
                world.enfileirar_entrada(set, true);
            }
        }
        for c in reduzir {
            let ids: Vec<u32> = acordadas
                .iter()
                .filter(|(_, r)| *r == c)
                .flat_map(|(id, _)| world.entity_particles(id))
                .collect();
            if !ids.is_empty() {
                extras.push(OpExtra::Reduzir(c, ids));
            }
        }
        if !depois.is_empty() || !extras.is_empty() {
            let s = self.run_transitions(world, &[], &depois, None, extras);
            saida.rep.transitions.extend(s.rep.transitions);
            saida.rep.errors.extend(s.rep.errors);
        }
        saida
    }

    /// Constrói as entidades adormecidas das regiões dadas (mesma construção da montagem do
    /// mundo). Devolve as construídas, com a região de cada uma, e os objetos com forma, que ainda não
    /// entraram no `Sim`.
    fn wake_regions<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        regioes: &[RegionCoord],
    ) -> (Vec<(String, RegionCoord)>, Vec<(RegionCoord, PreservedSet)>) {
        let Some(est) = self.estado.as_mut() else {
            return Default::default();
        };
        let alvo: BTreeSet<RegionCoord> = regioes.iter().copied().collect();
        let ids: Vec<(String, RegionCoord)> = est
            .extra
            .adormecidas
            .iter()
            .filter(|(_, c)| alvo.contains(c))
            .map(|(id, c)| (id.clone(), *c))
            .collect();
        for (id, _) in &ids {
            est.extra.adormecidas.remove(id);
        }
        let mut feitas = Vec::new();
        let mut novos = Vec::new();
        for (id, c) in &ids {
            // pode ter saído do mundo ou sido construída por outro caminho (reconstrução)
            let dormindo = world.entities.get(id).is_some_and(|e| {
                e.particulas.is_empty() && !e.corpo.is_some() && e.filhos.is_empty()
            });
            if !dormindo {
                continue;
            }
            world.conjuntos_guardados = Some(Vec::new());
            let r = world.build_deferred(id);
            for set in world.conjuntos_guardados.take().unwrap_or_default() {
                novos.push((*c, set));
            }
            match r {
                Ok(()) => feitas.push((id.clone(), *c)),
                Err(e) => world.diagnosticos.push(crate::diag::Diagnostic::aviso(
                    "lod",
                    (0, 0),
                    "acordar",
                    format!("'{id}': {e}"),
                )),
            }
        }
        if !feitas.is_empty() {
            world.emit(
                WorldEvent::new("lod.wake", NAME, "")
                    .with("entidades", feitas.len() as i64)
                    .with("regioes", alvo.len() as i64),
            );
        }
        (feitas, novos)
    }

    /// Guarda na região em que estão os objetos achados por [`Estado::deixados`].
    fn guardar_deixados<G: SceneGame>(&mut self, world: &mut World<G>) {
        let Some(est) = self.estado.as_ref().filter(|e| !e.em_era) else {
            return;
        };
        let achados = est.deixados(&world.sim);
        if achados.is_empty() {
            return;
        }
        let objetos: BTreeSet<BodyId> = important_bodies(world, &population_data(world).0)
            .into_iter()
            .collect();
        // jogador e corpos articulados são de quem os move
        let de_alguem = |b: BodyId| {
            world.entities.values().any(|e| {
                e.corpo == b
                    && (e.tipo == "corpo"
                        || e.tags.iter().any(|t| PLAYER_TAGS.contains(&t.as_str())))
            })
        };
        let extras: Vec<OpExtra> = achados
            .into_iter()
            .filter(|(b, _)| objetos.contains(b) && !de_alguem(*b))
            .map(|(_, (c, ids))| match est.level(c) {
                LodLevel::Agregado => OpExtra::Estacionar(c, ids),
                _ => OpExtra::Reduzir(c, ids),
            })
            .collect();
        if !extras.is_empty() {
            self.run_transitions(world, &[], &[], None, extras);
        }
    }

    /// Fila de construção ([`LodConfig::orcamento_construcao`]): constrói as entidades
    /// adormecidas de geradores e SDF das regiões agregadas a menos de
    /// `politica.reduced_radius + margem_construcao` dos focos, das mais perto para as mais
    /// longe, até o orçamento de partículas do passo (pelo menos uma), e guarda as partículas
    /// no resumo da região (construções paradas preservadas inteiras). Devolve quantas
    /// construiu. Com `agora`, constrói sem esperar a geração em tarefa.
    fn build_queue<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        foci: &[Vec3],
        agora: bool,
    ) -> usize {
        let orc = self.cfg.orcamento_construcao as usize;
        let margem = self.cfg.margem_construcao.max(0.0);
        let Some(est) = self.estado.as_mut() else {
            return 0;
        };
        if orc == 0 || foci.is_empty() || est.em_era {
            return 0;
        }
        let alcance = est.policy.reduced_radius + margem;
        let mut fila: Vec<(f32, String, RegionCoord)> = Vec::new();
        for (id, &c) in &est.extra.adormecidas {
            if est.level(c) != LodLevel::Agregado
                || est.amostra.as_ref().is_some_and(|a| a.coord == c)
                || est.grid.distance_to_foci(c, foci) > alcance
            {
                continue;
            }
            let Some(def) = world.defs.get(id).filter(|d| na_fila(d)) else {
                continue;
            };
            let p = def.transform.translation;
            let d = foci
                .iter()
                .map(|f| f.distance(p))
                .fold(f32::INFINITY, f32::min);
            fila.push((d, id.clone(), c));
        }
        if fila.is_empty() {
            return 0;
        }
        fila.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        if !agora {
            // a forma (a parte cara) é gerada fora do passo; a entidade é construída num passo
            // marcado aqui, com a forma pronta ou esperando por ela
            est.extra
                .em_preparo
                .retain(|id, _| fila.iter().any(|(_, f, _)| f == id));
            for (_, id, _) in &fila {
                if est.extra.em_preparo.len() >= PREPAROS_MAX {
                    break;
                }
                if !est.extra.em_preparo.contains_key(id) {
                    let atraso = match world.defs.get(id) {
                        Some(d) if crate::assento::assenta(d) => ATRASO_ASSENTO,
                        _ => ATRASO_PREPARO,
                    };
                    est.extra.em_preparo.insert(id.clone(), est.step + atraso);
                    world.preparar_entidade(id);
                }
            }
            let (passo, preparo) = (est.step, &est.extra.em_preparo);
            fila.retain(|(_, id, _)| preparo.get(id).is_some_and(|p| *p <= passo));
            est.extra.pendente = true;
            if fila.is_empty() {
                return 0;
            }
        }
        let mut feitas = 0usize;
        let mut particulas = 0usize;
        let mut n_objetos = 0usize;
        let mut regioes: BTreeMap<RegionCoord, Vec<u32>> = BTreeMap::new();
        let mut extras: Vec<OpExtra> = Vec::new();
        for (_, id, _) in &fila {
            if feitas > 0 && particulas >= orc {
                // o resto fica para os próximos passos (e as regiões esperam: decide de novo)
                est.extra.pendente = true;
                break;
            }
            est.extra.adormecidas.remove(id);
            est.extra.em_preparo.remove(id);
            let dormindo = world.entities.get(id).is_some_and(|e| {
                e.particulas.is_empty() && !e.corpo.is_some() && e.filhos.is_empty()
            });
            if !dormindo {
                continue;
            }
            world.conjuntos_guardados = Some(Vec::new());
            let r = world.build_deferred(id);
            for set in world.conjuntos_guardados.take().unwrap_or_default() {
                particulas += set.len();
                let cr = est.grid.coord_of(set.centro());
                if est.level(cr) == LodLevel::Ativo {
                    world.enfileirar_entrada(set, true);
                } else {
                    n_objetos += 1;
                    extras.push(OpExtra::Guardar(cr, set));
                }
            }
            match r {
                Ok(()) => {
                    // a região é a do centro de massa das partículas (a agregação leva cada
                    // corpo inteiro para a região do centro de massa dele)
                    let ids = world.entity_particles(id);
                    particulas += ids.len();
                    feitas += 1;
                    if ids.is_empty() {
                        continue;
                    }
                    let cr = est.grid.coord_of(mass_center(&world.sim, &ids));
                    match est.level(cr) {
                        LodLevel::Agregado => regioes.entry(cr).or_default().extend(ids),
                        LodLevel::Reduzido => extras.push(OpExtra::Reduzir(cr, ids)),
                        // região ativa: fica no `Sim` principal
                        LodLevel::Ativo => {}
                    }
                }
                Err(e) => world.diagnosticos.push(crate::diag::Diagnostic::aviso(
                    "lod",
                    (0, 0),
                    "construir",
                    format!("'{id}': {e}"),
                )),
            }
        }
        if feitas == 0 {
            return 0;
        }
        let n_regioes = regioes.len() + n_objetos;
        extras.extend(
            regioes
                .into_iter()
                .map(|(c, ids)| OpExtra::Estacionar(c, ids)),
        );
        if !extras.is_empty() {
            self.run_transitions(world, &[], &[], None, extras);
        }
        world.emit(
            WorldEvent::new("lod.wake", NAME, "fila")
                .with("entidades", feitas as i64)
                .with("regioes", n_regioes as i64)
                .with("particulas", particulas as i64),
        );
        feitas
    }

    /// Regiões com entidades adormecidas, em ordem.
    fn dormant_regions(&self) -> Vec<RegionCoord> {
        self.estado
            .as_ref()
            .map(|e| {
                let s: BTreeSet<RegionCoord> = e.extra.adormecidas.values().copied().collect();
                s.into_iter().collect()
            })
            .unwrap_or_default()
    }

    /// Entidades adormecidas (ainda não construídas), por id, com a região de cada uma.
    pub fn dormant_entities(&self) -> BTreeMap<String, RegionCoord> {
        self.estado
            .as_ref()
            .map(|e| e.extra.adormecidas.clone())
            .unwrap_or_default()
    }

    /// A entidade ainda não foi construída.
    pub fn adormecida(&self, id: &str) -> bool {
        (self.estado.as_ref()).is_some_and(|e| e.extra.adormecidas.contains_key(id))
    }

    /// O conjunto na memória, fora de qualquer `Sim`, que tem o corpo.
    pub(crate) fn guardado(&self, corpo: BodyId) -> Option<&PreservedSet> {
        self.guarded_sets()
            .map(|(_, s)| s)
            .find(|s| s.bodies.binary_search(&corpo).is_ok())
    }

    /// Lê do disco, agora, o conjunto que tem o corpo: a região de `perto` ou uma vizinha.
    pub(crate) fn ler_guardado(&self, corpo: BodyId, perto: Vec3) -> Option<PreservedSet> {
        let e = self.estado.as_ref()?;
        let c = e.grid.coord_of(perto);
        let longe = |r: &RegionCoord| (r.x - c.x).abs().max((r.z - c.z).abs());
        let mut v: Vec<RegionCoord> = (e.on_disk.iter().copied())
            .filter(|r| longe(r) <= 1)
            .collect();
        v.sort_by_key(|r| (longe(r), *r));
        v.into_iter().find_map(|r| {
            let s = self.disco.load(r).ok()??.preserved;
            s.bodies.binary_search(&corpo).is_ok().then_some(s)
        })
    }

    /// Corpos importantes parados (construções, árvores, rochas) congelados fora de qualquer
    /// `Sim` nas regiões reduzidas, por região (o `render` desenha pela pose congelada).
    pub fn frozen_sets(&self) -> impl Iterator<Item = (RegionCoord, &PreservedSet)> + '_ {
        self.estado
            .iter()
            .flat_map(|e| e.extra.congelados.iter().map(|(c, s)| (*c, s)))
    }

    /// Regiões reduzidas, com o `Sim` próprio de cada uma (material solto e corpos que se
    /// mexem), em ordem de coordenada.
    pub fn reduced_regions(&self) -> impl Iterator<Item = (RegionCoord, &ReducedRegion)> + '_ {
        self.estado
            .iter()
            .flat_map(|e| e.reduced.iter().map(|(c, r)| (*c, &**r)))
    }

    /// Regiões já ativas com material solto a caminho do `Sim` principal, como ele estava ao começar a volta.
    pub fn regioes_voltando(&self) -> impl Iterator<Item = (RegionCoord, &ReducedRegion)> + '_ {
        (self.estado.iter())
            .flat_map(|e| e.voltas.iter().flat_map(|v| &v.regioes))
            .map(|r| (r.coord, r))
    }

    /// Líquido fora do `Sim` principal (posição e raio) junto de algum dos `pontos`.
    pub(crate) fn liquido_perto(&self, pontos: &[Vec3]) -> Vec<(Vec3, f32)> {
        if pontos.is_empty() {
            return Vec::new();
        }
        (self.reduced_regions().chain(self.regioes_voltando()))
            .flat_map(|(_, r)| {
                let p = &r.sim.particles;
                (p.alive().map(|i| i as usize))
                    .filter(|&k| p.phase[k] == Phase::Liquid)
                    .map(|k| (p.pos[k], p.radius[k]))
            })
            .filter(|(x, _)| (pontos.iter()).any(|q| q.distance(*x) < BOCA_DA_NASCENTE))
            .collect()
    }

    /// A região está gravada no disco (o conteúdo dela não está na memória).
    pub fn is_on_disk(&self, c: RegionCoord) -> bool {
        self.estado.as_ref().is_some_and(|e| e.on_disk.contains(&c))
    }

    /// Conjuntos de partículas guardadas fora de qualquer `Sim` na memória: os congelados das
    /// regiões reduzidas e os preservados nos resumos das agregadas.
    fn guarded_sets(&self) -> impl Iterator<Item = (RegionCoord, &PreservedSet)> + '_ {
        self.frozen_sets().chain(self.estado.iter().flat_map(|e| {
            e.aggregate
                .regions
                .iter()
                .filter(|(_, s)| !s.preserved.is_empty())
                .map(|(c, s)| (*c, &s.preserved))
        }))
    }

    /// Assinatura barata dos corpos guardados fora de qualquer `Sim` (ver
    /// [`LodExtension::guarded_bodies`]): muda quando algum conjunto muda.
    pub fn guarded_signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut f = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        for (c, s) in self.guarded_sets() {
            f(c.x as i64 as u64);
            f(c.y as i64 as u64);
            f(c.z as i64 as u64);
            f(s.len() as u64);
            if let Some(q) = s.particles.first() {
                f(q.pos.x.to_bits() as u64);
                f(q.pos.z.to_bits() as u64);
            }
        }
        h
    }

    /// Assinatura do que está fora do `Sim` principal: corpos guardados, regiões em disco e
    /// entidades adormecidas.
    pub fn fora_signature(&self) -> u64 {
        let mut h = self.guarded_signature();
        let mut f = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        if let Some(e) = &self.estado {
            for c in &e.on_disk {
                f(c.x as i64 as u64);
                f(c.y as i64 as u64);
                f(c.z as i64 as u64);
            }
            f(u64::MAX);
            for id in e.extra.adormecidas.keys() {
                id.bytes().for_each(|b| f(b as u64));
                f(u64::MAX);
            }
        }
        h
    }

    /// Partículas guardadas fora de qualquer `Sim` na memória, por corpo: congeladas nas
    /// regiões reduzidas e preservadas nos resumos das agregadas (as regiões em disco não
    /// entram; ver [`LodExtension::is_on_disk`]).
    pub fn guarded_bodies(&self) -> BTreeMap<BodyId, u32> {
        let mut out = BTreeMap::new();
        for (_, s) in self.guarded_sets() {
            for q in &s.particles {
                if q.body.is_some() {
                    *out.entry(q.body).or_insert(0) += 1;
                }
            }
        }
        out
    }

    /// Posições guardadas (congeladas ou preservadas nos resumos em memória) das partículas
    /// de um corpo.
    pub fn guarded_positions(&self, corpo: BodyId) -> Vec<Vec3> {
        let mut v = Vec::new();
        for (_, s) in self.guarded_sets() {
            if s.bodies.binary_search(&corpo).is_ok() {
                v.extend(
                    s.particles
                        .iter()
                        .filter(|q| q.body == corpo)
                        .map(|q| q.pos),
                );
            }
        }
        v
    }

    /// Partículas congeladas nas regiões reduzidas (corpos importantes parados, fora de
    /// qualquer `Sim`).
    pub fn frozen_particles(&self) -> u64 {
        self.estado.as_ref().map_or(0, |e| {
            e.extra.congelados.values().map(|s| s.len() as u64).sum()
        })
    }

    /// Leva as regiões em volta dos focos (câmeras, jogador) ao nível que elas querem agora, sem
    /// passo da simulação e sem orçamento por passo, e constrói as entidades adormecidas da
    /// fila de construção que estão perto. Usado no fim de uma era (o mundo inteiro estava
    /// agregado) e por quem precisa do mundo pronto parado (editor pausado): sem isto, terra,
    /// corpos e construções só voltavam quando a simulação tocasse. Devolve as trocas feitas.
    pub fn settle<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        rodadas: usize,
    ) -> Vec<TransitionRecord> {
        self.ensure_state(world);
        let mut feitas = Vec::new();
        for _ in 0..rodadas.max(1) {
            let Some(est) = self.estado.as_mut() else {
                break;
            };
            est.resta_entrada = None;
            if est.em_era {
                break;
            }
            let foci = focus_points(world, &est.focos_extras);
            if foci.is_empty() {
                break;
            }
            let sem_limite = Orcamento {
                subidas: 0,
                descidas: 0,
                disco: 0,
            };
            // aqui o nível certo vale na hora: ninguém espera corpo parar
            let plano = est.plan(
                &foci,
                sem_limite,
                &BTreeSet::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
            );
            let construidas = self.build_queue(world, &foci, true);
            if plano.is_empty() && construidas == 0 {
                break;
            }
            if !plano.is_empty() {
                let s = self.apply_plan(world, &foci, &plano, None);
                for e in &s.rep.errors {
                    tracing::warn!("lod: {e}");
                }
                feitas.extend(s.rep.transitions);
            }
        }
        world.concluir_entradas();
        if let Some(est) = &mut self.estado {
            est.receber_voltas(&mut world.sim, &world.materiais, true);
        }
        if !feitas.is_empty() {
            tracing::info!(
                "lod: {} região(ões) assentadas em volta dos focos",
                feitas.len()
            );
        }
        feitas
    }

    /// Leva todas as regiões ativas e reduzidas ao agregado (antes de um avanço de eras). As
    /// regiões com entidades adormecidas são construídas e agregadas uma a uma (o agregado
    /// precisa do conteúdo delas; uma por vez, o `Sim` principal fica pequeno).
    pub fn aggregate_all<G: SceneGame>(&mut self, world: &mut World<G>) -> Vec<TransitionRecord> {
        self.ensure_state(world);
        world.concluir_entradas();
        let mut feitas = self.aggregate_present(world);
        for c in self.dormant_regions() {
            let t = Troca {
                coord: c,
                para: LodLevel::Ativo,
                dist: 0.0,
                acordar: true,
            };
            let s = self.apply_plan(world, &[], &[t], None);
            feitas.extend(s.rep.transitions);
            // o que as entidades construídas espalharam por regiões ainda sem nível
            if let Some(est) = self.estado.as_mut() {
                est.adopt_sim(&world.sim);
            }
            feitas.extend(self.aggregate_present(world));
        }
        feitas
    }

    /// Leva ao agregado as regiões que estão ativas ou reduzidas agora (menos a amostra).
    fn aggregate_present<G: SceneGame>(&mut self, world: &mut World<G>) -> Vec<TransitionRecord> {
        let plano: Vec<(RegionCoord, LodLevel)> = self
            .estado
            .as_ref()
            .map(|e| {
                e.levels
                    .iter()
                    .filter(|(c, l)| {
                        **l != LodLevel::Agregado
                            && e.amostra.as_ref().is_none_or(|a| a.coord != **c)
                    })
                    .map(|(c, _)| (*c, LodLevel::Agregado))
                    .collect()
            })
            .unwrap_or_default();
        // nas eras isto roda a cada bloco: sem troca nenhuma, não monta o contexto (cópia do
        // terreno, modelos de população)
        if plano.is_empty() {
            return Vec::new();
        }
        let s = self.run_transitions(world, &[], &plano, None, Vec::new());
        s.rep.transitions
    }

    /// Começa a amostragem de uma região durante uma era: escolhe uma região agregada com
    /// conteúdo (rodízio pelo índice `k`, em ordem de coordenada), guarda o resumo e a leva ao
    /// nível ativo (partículas e corpos de verdade no `Sim` principal). Devolve a região.
    pub fn begin_sample<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        k: usize,
    ) -> Option<RegionCoord> {
        self.ensure_state(world);
        let est = self.estado.as_ref()?;
        if est.amostra.is_some() {
            return None;
        }
        let cands: Vec<RegionCoord> = est
            .aggregate
            .regions
            .iter()
            .filter(|(_, s)| s.total_mass() > 0.0)
            .map(|(c, _)| *c)
            .collect();
        if cands.is_empty() {
            return None;
        }
        let c = cands[k % cands.len()];
        let antes = est.aggregate.regions.get(&c)?.clone();
        let anos = world.clock.world_years();
        let s = self.run_transitions(world, &[], &[(c, LodLevel::Ativo)], None, Vec::new());
        let particulas = s.rep.transitions.first().map_or(0, |r| r.particles_after);
        let est = self.estado.as_mut()?;
        est.amostra = Some(Sample {
            coord: c,
            antes,
            t0_sim: world.sim.time,
            passo0: world.sim.step_index,
            anos,
            particulas,
            individuos: est.metricas.individuos_criados,
        });
        Some(c)
    }

    /// Termina a amostragem: agrega de novo a região, compara a física observada com a
    /// previsão do modelo agregado para o mesmo intervalo e recalibra os tempos de
    /// relaxamento térmico e de umidade (passo limitado a ×0,5..×2 por amostra e a
    /// 0,1×..10× do valor original). Devolve a calibração.
    pub fn end_sample<G: SceneGame>(&mut self, world: &mut World<G>) -> Option<Calibration> {
        let amostra = self.estado.as_mut()?.amostra.take()?;
        let c = amostra.coord;
        let individuos = self.estado.as_ref()?.metricas.individuos_criados - amostra.individuos;
        self.run_transitions(world, &[], &[(c, LodLevel::Agregado)], None, Vec::new());
        let est = self.estado.as_mut()?;
        let depois = est.aggregate.regions.get(&c)?.clone();
        // amostra vazia (tudo saiu da região): nada a comparar
        let valida = depois.total_mass() > 0.0 && amostra.antes.total_mass() > 0.0;
        let dt = (world.sim.time - amostra.t0_sim).max(1e-6);
        // previsão do agregado para o mesmo intervalo, só com processos locais
        let mut tmp = AggregateWorld::new(est.grid.clone(), &world.materiais);
        tmp.params = est.aggregate.params.clone();
        tmp.classes = est.aggregate.classes.clone();
        let mut previsto = amostra.antes.clone();
        tmp.time_s = previsto.time_s + dt;
        {
            let clima = WorldClimateSource::new(&world.climate, &world.clock, &est.grid);
            tmp.catch_up(&mut previsto, &clima);
        }
        let ajuste = |antes: f64, prev: f64, obs: f64| -> f64 {
            let dp = prev - antes;
            let dobs = obs - antes;
            if !valida || dp.abs() < 1e-9 || dobs.abs() < 1e-9 || dp.signum() != dobs.signum() {
                1.0
            } else {
                (dobs / dp).sqrt().clamp(0.5, 2.0)
            }
        };
        let ft = ajuste(
            amostra.antes.mean_temperature,
            previsto.mean_temperature,
            depois.mean_temperature,
        );
        let fu = ajuste(
            amostra.antes.mean_moisture,
            previsto.mean_moisture,
            depois.mean_moisture,
        );
        let (bt, bu) = est.relax_base;
        let p = &mut est.aggregate.params;
        p.thermal_relax_days = (p.thermal_relax_days / ft).clamp(bt * 0.1, bt * 10.0);
        p.moisture_relax_days = (p.moisture_relax_days / fu).clamp(bu * 0.1, bu * 10.0);
        let cal = Calibration {
            regiao: c,
            anos_mundo: amostra.anos,
            passos: (world.sim.step_index - amostra.passo0) as u32,
            duracao_s: dt,
            particulas: amostra.particulas,
            individuos,
            temperatura: [
                amostra.antes.mean_temperature,
                previsto.mean_temperature,
                depois.mean_temperature,
            ],
            umidade: [
                amostra.antes.mean_moisture,
                previsto.mean_moisture,
                depois.mean_moisture,
            ],
            agua_kg: [
                amostra.antes.water_mass,
                previsto.water_mass,
                depois.water_mass,
            ],
            relax_termico_dias: p.thermal_relax_days,
            relax_umidade_dias: p.moisture_relax_days,
        };
        est.calibracoes.push(cal.clone());
        world.emit(
            WorldEvent::new("lod.calibration", NAME, &c.to_string())
                .with("relax_termico_dias", cal.relax_termico_dias)
                .with("relax_umidade_dias", cal.relax_umidade_dias),
        );
        Some(cal)
    }

    fn blob(&self) -> Result<Vec<u8>, String> {
        let Some(e) = &self.estado else {
            return serializar(None, Vec::new());
        };
        let mut disco = Vec::new();
        for &c in &e.on_disk {
            match self.disco.bytes(c) {
                Some(b) => disco.push((c, b)),
                None => return Err(format!("região {c} sumiu do disco")),
            }
        }
        let mut e = e.clone();
        e.disk_hashes = hashes(&disco);
        serializar(Some(&e), disco)
    }
}

/// Hash de cada região guardada: sai dos bytes, então não depende de a gravação já ter terminado.
fn hashes(disco: &[(RegionCoord, Vec<u8>)]) -> BTreeMap<RegionCoord, u64> {
    disco.iter().map(|(c, b)| (*c, hash_bytes(b))).collect()
}

/// Quinto item do blob, desde a versão 5.
type OriginaisDasRegioes = BTreeMap<RegionCoord, BTreeMap<u32, sim_lod::Originais>>;

fn serializar(e: Option<&Estado>, disco: Vec<(RegionCoord, Vec<u8>)>) -> Result<Vec<u8>, String> {
    let vazio = Extra::default();
    let extra = e.map_or(&vazio, |e| &e.extra);
    let originais: OriginaisDasRegioes = e.map_or_else(BTreeMap::new, |e| {
        let r = e.reduced.iter();
        r.map(|(c, r)| (*c, r.originais.clone())).collect()
    });
    let mut voltas = VoltasGravadas::new();
    for v in e.iter().flat_map(|e| &e.voltas) {
        let set = (v.tarefa.esperar()).ok_or("a conta da volta de uma região falhou")?;
        voltas.push((v.passo, v.acertada, v.regioes.clone(), set.clone()));
    }
    let mut avanco: AvancoGravado = None;
    if let Some((e, a)) = e.and_then(|e| Some((e, e.avanco.as_ref()?))) {
        let valem: Vec<RegionCoord> = a.valem(&e.reduced).collect();
        let feitos = (a.tarefa.esperar()).ok_or("o avanço das regiões reduzidas falhou")?;
        let feitos = (feitos.iter())
            .filter(|f| valem.contains(&f.red.coord))
            .map(|f| (f.clone(), f.red.originais.clone()))
            .collect();
        avanco = Some((a.entra, valem, feitos));
    }
    let tudo = (
        BLOB_VERSION,
        e,
        disco,
        extra,
        originais,
        voltas,
        avanco,
        &extra.esperando,
    );
    postcard::to_allocvec(&tudo).map_err(|e| e.to_string())
}

/// Hash do estado com os hashes das regiões em disco já resolvidos.
fn hash_do_estado(e: &Estado, disco: &BTreeMap<RegionCoord, u64>) -> u64 {
    let mut h = blake3::Hasher::new();
    for (c, l) in &e.levels {
        h.update(&c.x.to_le_bytes());
        h.update(&c.y.to_le_bytes());
        h.update(&c.z.to_le_bytes());
        h.update(&[l.detail()]);
    }
    for (c, r) in &e.reduced {
        h.update(c.to_string().as_bytes());
        h.update(&r.sim.state_hash().to_le_bytes());
        h.update(&r.counter.to_le_bytes());
    }
    for m in e.engines.values() {
        h.update(&postcard::to_allocvec(m).unwrap_or_default());
    }
    h.update(&postcard::to_allocvec(&e.aggregate).unwrap_or_default());
    h.update(&postcard::to_allocvec(&e.pending_population).unwrap_or_default());
    h.update(&postcard::to_allocvec(disco).unwrap_or_default());
    h.update(&postcard::to_allocvec(&e.rng).unwrap_or_default());
    h.update(&e.pending_dt.to_bits().to_le_bytes());
    h.update(&e.step.to_le_bytes());
    h.update(&postcard::to_allocvec(&e.focos_extras).unwrap_or_default());
    h.update(&postcard::to_allocvec(&e.extra).unwrap_or_default());
    for r in e.reduced.values() {
        h.update(&postcard::to_allocvec(&r.originais).unwrap_or_default());
    }
    if let Some(a) = &e.avanco {
        h.update(&a.entra.to_le_bytes());
        for c in a.valem(&e.reduced) {
            h.update(c.to_string().as_bytes());
        }
    }
    // o resultado da conta sai disto: não é preciso esperar por ela
    for v in &e.voltas {
        h.update(&v.passo.to_le_bytes());
        h.update(&[u8::from(v.acertada)]);
        for r in &v.regioes {
            h.update(r.coord.to_string().as_bytes());
            h.update(&r.sim.state_hash().to_le_bytes());
        }
    }
    if !e.extra.esperando.is_empty() {
        h.update(&postcard::to_allocvec(&e.extra.esperando).unwrap_or_default());
    }
    let b = h.finalize();
    let b = b.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

impl<G: SceneGame> WorldExtension<G> for LodExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        self.open_disk(&world.scene.nome);
        self.disco.clear();
        self.ensure_state(world);
        if let Some(e) = &mut self.estado {
            e.adopt_sim(&world.sim);
        }
        Ok(())
    }

    fn on_restore(&mut self, world: &mut World<G>) {
        if self.disco.pasta.is_none() && self.pasta_base.is_some() {
            // reaberto de snapshot: a pasta ainda não existe; as regiões em disco do blob já
            // estão na memória e vão para a pasta agora
            let antes = std::mem::take(&mut self.disco);
            self.open_disk(&world.scene.nome);
            for (c, t) in &antes.guardadas {
                if let Some(Ok(g)) = t.esperar()
                    && let Err(e) = self.disco.put_bytes(*c, &g.bytes)
                {
                    tracing::warn!("lod: {e}");
                }
            }
            self.disco.leituras = antes.leituras;
        }
        self.ensure_state(world);
        if let Some(e) = &mut self.estado {
            // uma era gravada no meio do avanço reabre em jogo normal
            e.em_era = false;
            e.amostra = None;
        }
    }

    fn defer_entities(
        &mut self,
        world: &World<G>,
        entidades: &[crate::scene::SceneEntity],
    ) -> Vec<String> {
        if !self.cfg.adiar_longe {
            return Vec::new();
        }
        self.ensure_state(world);
        let Some(est) = self.estado.as_mut() else {
            return Vec::new();
        };
        let foci = scene_focus_points(world, entidades);
        if foci.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for e in entidades.iter().filter(|e| deferrable(e)) {
            let c = est.grid.coord_of(e.transform.translation);
            let nivel = est
                .policy
                .desired(est.grid.distance_to_foci(c, &foci), LodLevel::Agregado);
            if nivel != LodLevel::Ativo {
                est.extra.adormecidas.insert(e.id.clone(), c);
                out.push(e.id.clone());
            }
        }
        out
    }

    fn on_step(&mut self, world: &mut World<G>) {
        self.ensure_state(world);
        self.ultimo.clear();
        let orc = Orcamento::of(&self.cfg);
        let Some(est) = self.estado.as_mut() else {
            return;
        };
        est.step += 1;
        est.resta_entrada = (self.cfg.teto_entrada > 0).then_some(self.cfg.teto_entrada as usize);
        let avancaram = est.receber_avanco(&mut world.sim, &world.materiais);
        est.receber_voltas(&mut world.sim, &world.materiais, false);
        est.acertar_voltas(&world.sim, &world.materiais);
        let mut recebidas = Saida::default();
        if !est.extra.carregando.is_empty() {
            let grade = est.grid.clone();
            let clima = WorldClimateSource::new(&world.climate, &world.clock, &grade);
            est.receber(&clima, &mut self.disco, &mut recebidas);
            est.metricas.carregadas += recebidas.rep.loaded.len() as u64;
        }
        // níveis decididos a cada `decidir_a_cada` passos (a distância aos focos muda devagar),
        // no passo seguinte a uma decisão que parou no orçamento e quando um foco pula
        let agora = focus_points(world, &est.focos_extras);
        let pulou = agora.len() != est.extra.ultimos_focos.len()
            || agora
                .iter()
                .zip(&est.extra.ultimos_focos)
                .any(|(a, b)| a.distance(*b) > est.grid.size * 0.5);
        let decidir = est.step == 1
            || est.step.is_multiple_of(est.decidir_a_cada.max(1) as u64)
            || est.extra.pendente
            || pulou;
        let foci = if decidir { agora.clone() } else { Vec::new() };
        if decidir {
            est.extra.pendente = false;
            est.extra.ultimos_focos.clone_from(&foci);
            // entidades adormecidas: região atual (podem ter sido movidas) ou fora (removidas)
            let grade = est.grid.clone();
            est.extra
                .adormecidas
                .retain(|id, c| match world.defs.get(id) {
                    Some(d) => {
                        *c = grade.coord_of(d.transform.translation);
                        true
                    }
                    None => false,
                });
        }
        let plano = if foci.is_empty() || est.em_era {
            Vec::new()
        } else {
            // regiões com entidades na fila de construção esperam por ela
            let na_fila_r: BTreeSet<RegionCoord> = if self.cfg.orcamento_construcao > 0 {
                est.extra
                    .adormecidas
                    .iter()
                    .filter(|(id, _)| world.defs.get(*id).is_some_and(na_fila))
                    .map(|(_, c)| *c)
                    .collect()
            } else {
                BTreeSet::new()
            };
            let descem = est.vao_descer(&foci);
            let (agitadas, fogo) = if descem.is_empty() && est.reduced.is_empty() {
                (descem, BTreeSet::new())
            } else {
                let imp = important_bodies(world, &population_data(world).0);
                let fogo = est.com_fogo(&descem, &foci, &world.sim, &imp);
                let agitadas = if descem.is_empty() {
                    descem
                } else {
                    est.com_movimento(&descem, &world.sim, &imp, &corpos_articulados(world))
                };
                (agitadas, fogo)
            };
            est.plan(&foci, orc, &na_fila_r, &agitadas, &fogo)
        };
        // no passo marcado, entre a chegada de um avanço e a saída do próximo: noutro, mexer na região o perderia
        let cada = u64::from(est.policy.stray_check_every);
        let desde = est
            .step
            .saturating_sub(u64::from(est.policy.reduced_every.max(1)));
        let conferir = cada > 0 && est.passo_das_reduzidas() && est.step / cada > desde / cada;
        let soltas = if conferir {
            Some(est.scan_strays(&world.sim)).filter(|b| !b.is_empty())
        } else {
            None
        };
        let entrar = !foci.is_empty() && est.wants_stream_in(&foci);
        let mut saida = if !plano.is_empty() || soltas.is_some() || entrar {
            self.apply_plan(world, &foci, &plano, soltas)
        } else {
            Saida::default()
        };
        if conferir {
            self.guardar_deixados(world);
        }
        self.build_queue(world, &agora, false);
        let Some(est) = self.estado.as_mut() else {
            return;
        };
        saida.rep.reduced_steps = avancaram;
        est.avancar_reduzidas(
            &world.sim,
            &world.materiais,
            &world.climate,
            (world.scene.sim.dt, world.scene.sim.substeps),
        );
        est.pending_dt += world.sim.config.dt as f64;
        if est.pending_dt >= est.policy.aggregate_interval_s.max(0.0) as f64 {
            let dt = std::mem::take(&mut est.pending_dt);
            let clima = WorldClimateSource::new(&world.climate, &world.clock, &est.grid);
            est.aggregate.advance(dt, &clima);
        }
        est.stream_out(
            &foci,
            &mut self.disco,
            &mut saida,
            Orcamento::limite(orc.disco),
        );
        est.metricas.salvas += saida.rep.saved.len() as u64;
        for e in recebidas.rep.errors.iter().chain(&saida.rep.errors) {
            tracing::warn!("lod: {e}");
        }
        self.ultimo = saida.rep.transitions;
    }

    fn on_fast_forward(&mut self, world: &mut World<G>, dt_mundo: f64) {
        self.aggregate_all(world);
        if let Some(est) = &mut self.estado {
            let dt = dt_mundo + std::mem::take(&mut est.pending_dt);
            let clima = WorldClimateSource::new(&world.climate, &world.clock, &est.grid);
            est.aggregate.advance(dt, &clima);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        self.blob()
    }

    fn capturar(&self) -> EstadoAdiado {
        let Some(e) = self.estado.clone() else {
            return EstadoAdiado::pronto(self.blob(), None);
        };
        // regiões ainda na memória (quase sempre todas) saem da tarefa delas; as que já só estão
        // em arquivo são lidas agora, porque o arquivo pode mudar depois
        let regioes: Vec<(RegionCoord, Gravacao)> = e
            .on_disk
            .iter()
            .map(|c| {
                let t = self.disco.guardadas.get(c).cloned().unwrap_or_else(|| {
                    Tarefa::feita(match self.disco.bytes(*c) {
                        Some(bytes) => Ok(Gravada {
                            hash: hash_bytes(&bytes),
                            bytes,
                            em_arquivo: true,
                        }),
                        None => Err(format!("região {c} sumiu do disco")),
                    })
                });
                (*c, t)
            })
            .collect();
        EstadoAdiado::depois(move || {
            let mut e = e;
            let mut disco = Vec::with_capacity(regioes.len());
            for (c, t) in &regioes {
                match t.esperar() {
                    Some(Ok(g)) => disco.push((*c, g.bytes.clone())),
                    Some(Err(m)) => return (Err(m.clone()), None),
                    None => return (Err(format!("a gravação da região {c} falhou")), None),
                }
            }
            e.disk_hashes = hashes(&disco);
            let h = hash_do_estado(&e, &e.disk_hashes);
            (serializar(Some(&e), disco), Some(h))
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        type BlobV1 = (u32, Option<Estado>, Vec<(RegionCoord, Vec<u8>)>);
        type BlobV2 = (u32, Option<Estado>, Vec<(RegionCoord, Vec<u8>)>, ExtraV2);
        type Blob = (u32, Option<Estado>, Vec<(RegionCoord, Vec<u8>)>, Extra);
        // as `Sim` das regiões reduzidas estão na versão da simulação da época
        let (versao, _) = postcard::take_from_bytes::<u32>(bytes).map_err(|e| e.to_string())?;
        let sim = if versao < 4 {
            2
        } else {
            sim_core::SIM_FORMAT_VERSION
        };
        let antigo = || match postcard::from_bytes::<BlobV2>(bytes) {
            Ok((2, e, d, x)) => Some((2, e, d, x.into())),
            _ => match postcard::from_bytes::<BlobV1>(bytes) {
                Ok((1, e, d)) => Some((1, e, d, Extra::default())),
                _ => None,
            },
        };
        let ler = || match postcard::take_from_bytes::<Blob>(bytes) {
            Ok((b, resto)) if b.0 >= 3 => Ok((b, resto)),
            Ok((b, resto)) => antigo()
                .map(|a| (a, resto))
                .ok_or_else(|| format!("estado de níveis de detalhe versão {} ilegível", b.0)),
            Err(erro) => antigo()
                .map(|a| (a, &[][..]))
                .ok_or_else(|| erro.to_string()),
        };
        let ((v, e, disco, mut extra), resto) = sim_core::formato::lendo(sim, ler)?;
        if v > BLOB_VERSION {
            return Err(format!(
                "versão {v} do estado de níveis de detalhe não suportada (esta lê até {BLOB_VERSION})"
            ));
        }
        let (mut originais, resto) = if v >= 5 {
            postcard::take_from_bytes::<OriginaisDasRegioes>(resto).map_err(|e| e.to_string())?
        } else {
            (BTreeMap::new(), resto)
        };
        let ((voltas, avanco), resto) = if v >= 6 {
            let ler = || postcard::take_from_bytes::<(VoltasGravadas, AvancoGravado)>(resto);
            sim_core::formato::lendo(sim, ler).map_err(|e| e.to_string())?
        } else {
            ((Vec::new(), None), resto)
        };
        if v >= 7 {
            extra.esperando = postcard::from_bytes(resto).map_err(|e| e.to_string())?;
        }
        self.disco.clear();
        for (c, b) in &disco {
            self.disco.put_bytes(*c, b)?;
        }
        let max_soltas = self.cfg.max_particulas_soltas;
        // leituras e gerações em andamento não vão no snapshot: começam de novo e entram nos
        // passos já marcados
        for c in extra.carregando.keys() {
            self.disco.pedir(*c);
        }
        self.estado = e.map(|mut e| {
            e.extra = extra;
            e.voltas = (voltas.into_iter())
                .map(|(passo, acertada, regioes, set)| EmVolta {
                    passo,
                    acertada,
                    regioes,
                    tarefa: Tarefa::feita(set),
                })
                .collect();
            e.max_soltas = max_soltas;
            e.resta_entrada = None;
            for (c, r) in &mut e.reduced {
                let r = Arc::make_mut(r);
                // os saves antigos guardam o motor que o relógio escolheu
                r.sim.definir_motor(Motor::Cpu);
                r.originais = originais.remove(c).unwrap_or_default();
            }
            e.avanco = avanco.map(|(entra, valem, feitos)| Avanco {
                entra,
                partida: (valem.into_iter())
                    .filter_map(|c| Some((c, e.reduced.get(&c)?.clone())))
                    .collect(),
                tarefa: Tarefa::feita(
                    (feitos.into_iter())
                        .map(|(mut f, originais)| {
                            Arc::make_mut(&mut f.red).originais = originais;
                            f
                        })
                        .collect(),
                ),
            });
            e
        });
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let e = self.estado.as_ref()?;
        let disco = e
            .on_disk
            .iter()
            .filter_map(|c| {
                let h = e.disk_hashes.get(c).copied();
                Some((*c, h.or_else(|| self.disco.hash(*c))?))
            })
            .collect();
        Some(hash_do_estado(e, &disco))
    }
}

impl<G: SceneGame> World<G> {
    /// Extensão de níveis de detalhe, se instalada.
    pub fn lod_extension(&self) -> Option<&LodExtension> {
        self.extension::<LodExtension>()
    }

    /// Caixas e níveis das regiões para a visualização de LOD (colunas com a faixa vertical
    /// dos limites da simulação, ou −2..30 m sem limites).
    pub fn lod_regions(&self) -> Vec<LodRegionView> {
        let vertical = self
            .sim
            .config
            .bounds
            .map_or((-2.0, 30.0), |b| (b.min.y, b.max.y));
        self.lod_extension()
            .map(|l| l.region_views(vertical))
            .unwrap_or_default()
    }

    /// Métricas dos níveis de detalhe (regiões ativas, reduzidas, agregadas...).
    pub fn lod_metrics(&self) -> Option<LodMetrics> {
        self.lod_extension().map(LodExtension::metrics)
    }

    /// Define (ou move) um foco extra dos níveis de detalhe.
    pub fn lod_set_focus(&mut self, nome: &str, pos: Vec3) {
        if let Some(l) = self.extension_mut::<LodExtension>() {
            l.set_focus(nome, pos);
        }
    }

    /// Tira um foco extra dos níveis de detalhe.
    pub fn lod_remove_focus(&mut self, nome: &str) -> bool {
        self.extension_mut::<LodExtension>()
            .is_some_and(|l| l.remove_focus(nome))
    }

    /// Focos atuais dos níveis de detalhe (câmera ativa, jogador, extras).
    pub fn lod_foci(&self) -> Vec<Vec3> {
        let extras = self
            .lod_extension()
            .map(LodExtension::extra_foci)
            .unwrap_or_default();
        focus_points(self, &extras)
    }

    /// Os mesmos focos sem a câmera, para o que muda a simulação: jogadores e extras.
    pub fn sim_foci(&self) -> Vec<Vec3> {
        let extras = self
            .lod_extension()
            .map(LodExtension::extra_foci)
            .unwrap_or_default();
        sim_foci(self, &extras)
    }

    /// Valor de diagnóstico com as métricas (para a `api` e o MCP).
    pub fn lod_metrics_value(&self) -> Option<Value> {
        self.lod_metrics()
            .and_then(|m| Value::from_serialize(&m).ok())
    }
}
