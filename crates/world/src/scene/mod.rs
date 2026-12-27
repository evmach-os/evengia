//! Cena autoral (`*.scene.ron`): o que foi montado no compositor — assets, geradores, condições
//! iniciais, fontes de clima, câmeras, prefabs e regras de jogo. Texto legível e versionável.
//!
//! A seção de regras de jogo é genérica ([`SceneGame`]) e tipada no crate `game`. Partes cujo
//! tipo ainda é definido por outros crates (parâmetros de gerador, forma SDF, corpo) usam
//! [`Value`].
//!
//! Exemplo mínimo:
//!
//! ```ron
//! (
//!     version: 2,
//!     nome: "Vale",
//!     dim: D3,
//!     seed: 42,
//!     entidades: [
//!         (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
//!         (
//!             id: "casa1",
//!             transform: (translation: (10.0, 0.0, 4.0)),
//!             kind: Prefab(caminho: "prefabs/casa.prefab.ron", params: {"material": "pedra"}),
//!         ),
//!         (id: "cam", kind: Camera((id: "cam", name: "Principal", mode: Free(position: (0.0, 5.0, 20.0), yaw: 0.0, pitch: -10.0), fov_deg: 60.0, near: 0.05, far: 2000.0))),
//!     ],
//!     camera_ativa: Some("cam"),
//! )
//! ```

pub mod colocacao;
pub mod hibrido;
mod io;
pub(crate) mod migracao;
mod validate;

pub use hibrido::{
    AnimacaoDef, DanoVeiculoDef, EmissorDef, FisicaDef, FormaColisor, JuntaModeloDef, ModeloDef,
    ParteSoltaDef, PersonagemDef, PesDef, RigidosConfig, RodaDef, SpriteDef, SuperficieModelo,
    TipoCorpo, TipoJuntaDef, VeiculoDef,
};

pub use io::{SceneV0, migrate_scene_text, read_scene_version};
pub use validate::{ValidationContext, validate_scene, validate_scene_text};

use crate::camera::{CameraDef, CameraMode, OrbitCenter, RailLook};
use crate::climate::ClimateConfig;
use crate::value::{Value, ValueMap};
use glam::{Vec2, Vec3};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Dim, SimConfig, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

/// Versão atual do formato de cena (e de prefab).
pub const SCENE_FORMAT_VERSION: u32 = 2;

/// Etiqueta que a migração põe numa entidade de prefab escrita no formato 1, quando um GLB voxelizado
/// olhava para +Z, com o arquivo escolhido por parâmetro (`"${modelo}"`). Ao expandir, já com o
/// arquivo de verdade, um GLB ou glTF ganha meia volta; a etiqueta sai.
pub const TAG_FRENTE_ANTIGA: &str = "formato1:frente";

/// Separador entre o id de uma instância (prefab ou região referenciada) e o id local da
/// entidade expandida: `casa1/porta`.
pub const ID_SEPARATOR: char = '/';

// ---------------------------------------------------------------------------------------------
// Seção de jogo
// ---------------------------------------------------------------------------------------------

/// Seção de regras de jogo de uma cena ou prefab (gatilhos, spawns, objetivos...). O tipo
/// concreto vem do crate `game`; o `world` só a guarda, combina e repassa operações.
pub trait SceneGame:
    Default + Clone + Debug + Serialize + DeserializeOwned + Send + Sync + 'static
{
    /// Cópia desta seção para uma instância de prefab ou região: ids ganham o prefixo
    /// (`prefixo_id/...`) e posições passam pela transformação.
    fn instantiate(&self, prefixo_id: &str, transform: &Transform) -> Self;

    /// Como [`SceneGame::instantiate`], com os valores resolvidos dos parâmetros da instância
    /// de prefab (para trocar `${param}` nos textos da seção de jogo). A expansão de prefabs
    /// chama este; o padrão ignora os parâmetros.
    fn instantiate_with_params(
        &self,
        prefixo_id: &str,
        transform: &Transform,
        params: &ValueMap,
    ) -> Self {
        let _ = params;
        self.instantiate(prefixo_id, transform)
    }

    /// Junta outra seção nesta (prefabs e regiões colocados na cena).
    fn merge(&mut self, outro: Self);

    /// Aplica uma operação de jogo (JSON definido pelo crate `game`) e devolve a operação
    /// inversa (para desfazer).
    fn apply_op(&mut self, op: &serde_json::Value) -> Result<serde_json::Value, String>;

    /// Distância entre duas pisadas que a cena fixa para todos, m (0 = a de cada personagem).
    fn passada(&self) -> f32 {
        0.0
    }

    /// Seção vazia (não é escrita no arquivo).
    fn is_empty(&self) -> bool {
        false
    }

    /// Validação própria (ex.: gatilhos que apontam para entidades inexistentes). Recebe os ids
    /// de entidade da cena; devolve mensagens de erro.
    fn validate(&self, entity_ids: &BTreeSet<String>) -> Vec<String> {
        let _ = entity_ids;
        Vec::new()
    }

    /// Como [`SceneGame::validate`], recebendo também os ids das entidades de dentro das
    /// instâncias de prefab e das regiões (`casa1/porta`, quando o validador tem a biblioteca
    /// de prefabs). O validador de cena chama este; o padrão junta os dois conjuntos e chama
    /// `validate`.
    fn validate_with_nested(
        &self,
        entity_ids: &BTreeSet<String>,
        nested_ids: &BTreeSet<String>,
    ) -> Vec<String> {
        if nested_ids.is_empty() {
            return self.validate(entity_ids);
        }
        let todos: BTreeSet<String> = entity_ids.union(nested_ids).cloned().collect();
        self.validate(&todos)
    }

    /// Recursos do projeto em `raiz` citados por esta seção que não existem (áudios, clipes de
    /// animação, expressões faciais, estados de música...): pares (texto citado, mensagem). O
    /// validador de cena mostra cada um como aviso na posição do texto citado. O padrão não
    /// confere nada.
    fn check_resources(&self, raiz: &std::path::Path) -> Vec<(String, String)> {
        let _ = raiz;
        Vec::new()
    }

    /// Lugares por onde a seção manda personagens andarem, no espaço do mundo, para o validador
    /// conferir se cabem neles ([`colocacao`]). O padrão não tem nenhum.
    fn rotas(&self) -> Vec<Rota> {
        Vec::new()
    }
}

/// Pontos por onde a seção de jogo manda um personagem andar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rota {
    /// Id da regra dona, para o aviso.
    pub id: String,
    /// Personagem (`None` = vários, por etiqueta: vale o tamanho padrão).
    pub entidade: Option<String>,
    /// Pontos, com a altura dos pés.
    pub pontos: Vec<Vec3>,
}

impl SceneGame for () {
    fn instantiate(&self, _prefixo_id: &str, _transform: &Transform) -> Self {}
    fn merge(&mut self, _outro: Self) {}
    fn apply_op(&mut self, _op: &serde_json::Value) -> Result<serde_json::Value, String> {
        Err("esta cena não tem seção de jogo (tipo `()`)".into())
    }
    fn is_empty(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------------------------
// Cena
// ---------------------------------------------------------------------------------------------

/// Cena autoral.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(serialize = "G: SceneGame", deserialize = "G: SceneGame")
)]
pub struct Scene<G: SceneGame = ()> {
    /// Versão do formato ([`SCENE_FORMAT_VERSION`]).
    pub version: u32,
    /// Nome para exibir.
    pub nome: String,
    /// Descrição livre.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
    /// 2D (plano travado) ou 3D.
    pub dim: Dim,
    /// Seed da cena: tudo que é sorteado deriva dele.
    pub seed: u64,
    /// Configuração da simulação.
    #[serde(default)]
    pub sim: SceneSimConfig,
    /// Ambiente: hora, estação, clima base e vento predominante.
    #[serde(default)]
    pub ambiente: Ambiente,
    /// Ajustes da física rígida (sem isto, os do projeto).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigidos: Option<RigidosConfig>,
    /// Entidades, na ordem do autor.
    #[serde(default)]
    pub entidades: Vec<SceneEntity>,
    /// Outras cenas montadas dentro desta (regiões).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub referencias: Vec<SceneReference>,
    /// Câmera ativa ao abrir (id de uma entidade `Camera`).
    #[serde(default)]
    pub camera_ativa: Option<String>,
    /// Variáveis de jogo iniciais.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variaveis: ValueMap,
    /// Regras de jogo (tipadas no crate `game`).
    #[serde(default, skip_serializing_if = "SceneGame::is_empty")]
    pub game: G,
}

impl<G: SceneGame> Scene<G> {
    /// Cena vazia.
    pub fn new(nome: &str, dim: Dim) -> Self {
        let mut sim = SceneSimConfig::default();
        if dim == Dim::D2 {
            sim.plane_z = 0.0;
        }
        Self {
            version: SCENE_FORMAT_VERSION,
            nome: nome.to_string(),
            descricao: String::new(),
            dim,
            seed: 1,
            sim,
            ambiente: Ambiente::default(),
            rigidos: None,
            entidades: Vec::new(),
            referencias: Vec::new(),
            camera_ativa: None,
            variaveis: ValueMap::new(),
            game: G::default(),
        }
    }

    /// Entidade pelo id.
    pub fn entity(&self, id: &str) -> Option<&SceneEntity> {
        self.entidades.iter().find(|e| e.id == id)
    }

    /// Entidade mutável pelo id.
    pub fn entity_mut(&mut self, id: &str) -> Option<&mut SceneEntity> {
        self.entidades.iter_mut().find(|e| e.id == id)
    }

    /// Posição da entidade na lista.
    pub fn entity_index(&self, id: &str) -> Option<usize> {
        self.entidades.iter().position(|e| e.id == id)
    }

    /// Ids de todas as entidades.
    pub fn entity_ids(&self) -> BTreeSet<String> {
        self.entidades.iter().map(|e| e.id.clone()).collect()
    }

    /// Câmeras da cena (entidades `Camera`).
    pub fn cameras(&self) -> impl Iterator<Item = &CameraDef> {
        self.entidades.iter().filter_map(|e| match &e.kind {
            EntityKind::Camera(c) => Some(c),
            _ => None,
        })
    }

    /// Configuração completa da simulação desta cena.
    pub fn sim_config(&self) -> SimConfig {
        self.sim.to_sim_config(self.dim, self.seed, &self.ambiente)
    }

    /// Id livre com o prefixo dado (`casa`, `casa_2`, `casa_3`...).
    pub fn unique_id(&self, base: &str) -> String {
        if self.entity(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|i| format!("{base}_{i}"))
            .find(|id| self.entity(id).is_none())
            .unwrap_or_else(|| base.to_string())
    }
}

impl<G: SceneGame> Default for Scene<G> {
    fn default() -> Self {
        Self::new("Cena", Dim::D3)
    }
}

/// Configuração de simulação guardada na cena (subconjunto serializável de [`SimConfig`]; a
/// dimensão e o seed ficam no topo da cena, e a temperatura ambiente e o vento vêm do clima).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SceneSimConfig {
    /// Passo fixo, s.
    pub dt: f32,
    /// Subpassos por passo.
    pub substeps: u32,
    /// Iterações do solver por subpasso.
    pub iterations: u32,
    /// Gravidade, m/s².
    pub gravity: Vec3,
    /// Limite de velocidade, m/s.
    pub max_velocity: f32,
    /// Liga calor e umidade.
    pub thermal: bool,
    /// Limites do mundo (partículas que saem são removidas); também é a área ativa do clima.
    pub bounds: Option<Aabb>,
    /// Profundidade fixa no modo 2D.
    pub plane_z: f32,
    /// Impulso mínimo para evento de impacto, N·s.
    pub impact_threshold: f32,
    /// Em quantas das iterações também rodam contatos e líquidos (as demais só refinam as
    /// restrições rígidas: juntas, ossos). Omitido no arquivo quando é o padrão (1).
    #[serde(skip_serializing_if = "is_one")]
    pub collision_iterations: u32,
    /// As iterações extras também refinam as restrições moles (carne). Omitido quando falso.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub soft_extra_iterations: bool,
    /// Subpassos adaptativos (CFL). Omitido quando verdadeiro (padrão); corpos com músculos
    /// desligam sozinhos.
    #[serde(skip_serializing_if = "is_true")]
    pub adaptive_substeps: bool,
}

fn is_one(v: &u32) -> bool {
    *v == 1
}

fn is_true(v: &bool) -> bool {
    *v
}

impl Default for SceneSimConfig {
    fn default() -> Self {
        Self::from_sim_config(&SimConfig::default())
    }
}

impl SceneSimConfig {
    /// Copia os campos de uma [`SimConfig`].
    pub fn from_sim_config(c: &SimConfig) -> Self {
        Self {
            dt: c.dt,
            substeps: c.substeps,
            iterations: c.iterations,
            gravity: c.gravity,
            max_velocity: c.max_velocity,
            thermal: c.thermal,
            bounds: c.bounds,
            plane_z: c.plane_z,
            impact_threshold: c.impact_threshold,
            collision_iterations: c.collision_iterations,
            soft_extra_iterations: c.soft_extra_iterations,
            adaptive_substeps: c.adaptive_substeps,
        }
    }

    /// Monta a [`SimConfig`] completa.
    pub fn to_sim_config(&self, dim: Dim, seed: u64, ambiente: &Ambiente) -> SimConfig {
        SimConfig {
            dim,
            dt: self.dt,
            substeps: self.substeps,
            iterations: self.iterations,
            gravity: self.gravity,
            max_velocity: self.max_velocity,
            seed,
            thermal: self.thermal,
            ambient_temperature: ambiente.temperatura_media,
            wind: ambiente.vento.direcao.normalize_or_zero() * ambiente.vento.velocidade,
            bounds: self.bounds,
            plane_z: self.plane_z,
            impact_threshold: self.impact_threshold,
            collision_iterations: self.collision_iterations.max(1),
            soft_extra_iterations: self.soft_extra_iterations,
            adaptive_substeps: self.adaptive_substeps,
            ..SimConfig::default()
        }
    }

    /// Copia estes campos para uma configuração existente (os demais ficam como estão).
    pub fn apply_to(&self, c: &mut SimConfig) {
        c.dt = self.dt;
        c.substeps = self.substeps;
        c.iterations = self.iterations;
        c.gravity = self.gravity;
        c.max_velocity = self.max_velocity;
        c.thermal = self.thermal;
        c.bounds = self.bounds;
        c.plane_z = self.plane_z;
        c.impact_threshold = self.impact_threshold;
        c.collision_iterations = self.collision_iterations.max(1);
        c.soft_extra_iterations = self.soft_extra_iterations;
        c.adaptive_substeps = self.adaptive_substeps;
    }
}

/// Tipo de clima base (predefinições do compositor).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoClima {
    /// Quatro estações moderadas.
    #[default]
    Temperado,
    /// Quente e úmido, pouca variação sazonal.
    Tropical,
    /// Seco, grande amplitude diária.
    Arido,
    /// Invernos frios.
    Frio,
    /// Gelo quase o ano todo.
    Polar,
}

/// Vento predominante.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VentoPredominante {
    /// Direção para onde sopra (normalizada no uso; Y ignorado).
    pub direcao: Vec3,
    /// Velocidade média, m/s.
    pub velocidade: f32,
    /// Amplitude das rajadas, m/s.
    pub rajada: f32,
}

impl Default for VentoPredominante {
    fn default() -> Self {
        Self {
            direcao: Vec3::X,
            velocidade: 2.0,
            rajada: 1.0,
        }
    }
}

/// Chão visual além do fim da cena (só desenho: nada colide com ele).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Horizonte {
    /// Continua o terreno ou, sem ele, uma planície abaixo de tudo. Não aparece em cena suspensa nem
    /// quando o chão da cena já vai até longe.
    #[default]
    Automatico,
    /// Planície nesta altura, m.
    Altura(f32),
    /// Só o céu.
    Desligado,
}

impl Horizonte {
    fn automatico(&self) -> bool {
        *self == Self::Automatico
    }
}

/// Espécie do gramado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EspecieGrama {
    /// Campo com manchas de capim alto; mais seco no clima seco.
    #[default]
    Automatica,
    /// Baixa e fechada.
    Gramado,
    /// Capim de campo, na altura da canela.
    Campo,
    /// Capim alto, em touceiras.
    Alto,
    /// Palha.
    Seco,
}

/// Gramado da cena. Nasce onde o material do terreno cria grama; aqui se diz qual.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GramaDef {
    /// Espécie.
    pub especie: EspecieGrama,
    /// Altura média, m. Ausente = a da espécie.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub altura: Option<f32>,
    /// Multiplica a quantidade de folhas (0 = sem folhas, só a cor do chão).
    pub densidade: f32,
    /// Cor das folhas vivas, linear. Ausente = a da espécie.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cor: Option<[f32; 3]>,
}

impl Default for GramaDef {
    fn default() -> Self {
        Self {
            especie: EspecieGrama::default(),
            altura: None,
            densidade: 1.0,
            cor: None,
        }
    }
}

/// Ambiente da cena: hora e estação iniciais, clima base, vento e grade do clima.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ambiente {
    /// Hora do dia ao abrir, 0..24.
    pub hora_inicial: f32,
    /// Dia do ano ao abrir, 0..365.
    pub dia_do_ano: f32,
    /// Ano inicial (eras).
    pub ano_inicial: i32,
    /// Latitude, graus (negativa = hemisfério sul: estações invertidas).
    pub latitude: f32,
    /// Tipo de clima base.
    pub clima: TipoClima,
    /// Temperatura média anual do ar, °C.
    pub temperatura_media: f32,
    /// Meia amplitude do ciclo diurno, °C.
    pub amplitude_diaria: f32,
    /// Meia amplitude do ciclo sazonal, °C.
    pub amplitude_sazonal: f32,
    /// Umidade relativa média, 0..1.
    pub umidade_base: f32,
    /// Vento predominante.
    pub vento: VentoPredominante,
    /// Aceleração do relógio do mundo (1 = tempo real; 60 = um minuto por segundo simulado).
    pub aceleracao_tempo: f64,
    /// Chão visual além do fim da cena.
    #[serde(skip_serializing_if = "Horizonte::automatico")]
    pub horizonte: Horizonte,
    /// A que distância da chuva o céu começa a se fechar, m. Ausente = 45 m, ou mais numa chuva muito
    /// grande. Só o desenho lê.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beira_do_ceu: Option<f32>,
    /// Gramado. Ausente = automático.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grama: Option<GramaDef>,
    /// Grade grossa do clima (omitida no arquivo quando é a padrão).
    #[serde(skip_serializing_if = "is_default_climate")]
    pub grade_clima: ClimateConfig,
}

fn is_default_climate(c: &ClimateConfig) -> bool {
    *c == ClimateConfig::default()
}

impl Default for Ambiente {
    fn default() -> Self {
        Self::preset(TipoClima::Temperado, -23.5)
    }
}

impl Ambiente {
    /// Predefinição por tipo de clima e latitude.
    pub fn preset(clima: TipoClima, latitude: f32) -> Self {
        let (media, diaria, sazonal, umidade) = match clima {
            TipoClima::Temperado => (18.0, 6.0, 6.0, 0.65),
            TipoClima::Tropical => (26.0, 4.0, 2.0, 0.8),
            TipoClima::Arido => (24.0, 12.0, 8.0, 0.25),
            TipoClima::Frio => (4.0, 5.0, 12.0, 0.7),
            TipoClima::Polar => (-15.0, 3.0, 15.0, 0.75),
        };
        Self {
            hora_inicial: 8.0,
            dia_do_ano: 80.0,
            ano_inicial: 0,
            latitude,
            clima,
            temperatura_media: media,
            amplitude_diaria: diaria,
            amplitude_sazonal: sazonal,
            umidade_base: umidade,
            vento: VentoPredominante::default(),
            aceleracao_tempo: 1.0,
            horizonte: Horizonte::default(),
            beira_do_ceu: None,
            grama: None,
            grade_clima: ClimateConfig::default(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Entidades
// ---------------------------------------------------------------------------------------------

fn is_identity(t: &Transform) -> bool {
    *t == Transform::IDENTITY
}

/// Entidade da cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneEntity {
    /// Id único na cena (sem `/`, que separa instância e entidade expandida).
    pub id: String,
    /// Nome para exibir.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Posição, rotação e escala.
    #[serde(default, skip_serializing_if = "is_identity")]
    pub transform: Transform,
    /// Etiquetas livres (filtros, regras de jogo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// O que a entidade é.
    pub kind: EntityKind,
    /// Só em prefabs: condição sobre os parâmetros para a entidade existir
    /// (`"quebrada == true"`, `"material == 'pedra' and not ruina"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quando: Option<String>,
    /// Só em prefabs: probabilidade (0..1) de a entidade existir, sorteada pelo seed da instância.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chance: Option<f32>,
}

impl SceneEntity {
    /// O arquivo desta entidade é um GLB ou glTF voxelizado.
    fn e_gltf(&self) -> bool {
        matches!(&self.kind, EntityKind::Asset { caminho, .. } if migracao::e_gltf(caminho))
    }

    /// Resolve a etiqueta [`TAG_FRENTE_ANTIGA`]; o caminho já precisa ser o de verdade.
    pub(crate) fn converter_frente(&mut self) {
        let antes = self.tags.len();
        self.tags.retain(|t| t != TAG_FRENTE_ANTIGA);
        if self.tags.len() < antes && self.e_gltf() {
            self.transform.rotation = migracao::meia_volta(self.transform.rotation);
        }
    }

    /// Nova entidade na origem.
    pub fn new(id: &str, kind: EntityKind) -> Self {
        Self {
            id: id.to_string(),
            nome: String::new(),
            transform: Transform::IDENTITY,
            tags: Vec::new(),
            kind,
            quando: None,
            chance: None,
        }
    }

    /// Com nome.
    pub fn named(mut self, nome: &str) -> Self {
        self.nome = nome.to_string();
        self
    }

    /// Com posição.
    pub fn at(mut self, pos: Vec3) -> Self {
        self.transform.translation = pos;
        self
    }

    /// Com transformação.
    pub fn with_transform(mut self, t: Transform) -> Self {
        self.transform = t;
        self
    }

    /// Com etiquetas.
    pub fn with_tags(mut self, tags: &[&str]) -> Self {
        self.tags = tags.iter().map(|t| t.to_string()).collect();
        self
    }

    /// Nome do tipo ("asset", "gerador", "sdf", "corpo", "prefab", "camera", "fonte",
    /// "pintura", "marcador", "luz").
    pub fn kind_name(&self) -> &'static str {
        self.kind.name()
    }

    /// Valor de uma propriedade pelo caminho (`"nome"`, `"transform.translation"`,
    /// `"kind.params.altura"`). O nome da variante do tipo pode ser omitido no caminho.
    pub fn get_property(&self, caminho: &str) -> Option<Value> {
        let v = Value::from_serialize(self).ok()?;
        get_with_variant_skip(&v, caminho)
    }

    /// Define (ou remove, com `None`) uma propriedade pelo caminho e devolve o valor anterior.
    /// O resultado precisa continuar sendo uma entidade válida.
    pub fn set_property(
        &mut self,
        caminho: &str,
        valor: Option<Value>,
    ) -> Result<Option<Value>, String> {
        let mut v = Value::from_serialize(self).map_err(|e| e.to_string())?;
        let real = resolve_variant_path(&v, caminho);
        let antes = v.set_path(&real, valor).map_err(|e| e.to_string())?;
        let novo: SceneEntity = v
            .deserialize_into()
            .map_err(|e| format!("propriedade '{caminho}' inválida: {e}"))?;
        *self = novo;
        Ok(antes)
    }
}

/// Lê um caminho num valor, pulando o nome de variante de enum quando omitido.
pub(crate) fn get_with_variant_skip(v: &Value, caminho: &str) -> Option<Value> {
    v.get_path(&resolve_variant_path(v, caminho))
}

/// Reescreve o caminho inserindo nomes de variante omitidos: `kind.params.x` vira
/// `kind.Gerador.params.x` quando `kind` é `{"Gerador": {...}}`.
pub(crate) fn resolve_variant_path(raiz: &Value, caminho: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut atual = Some(raiz.clone());
    for seg in caminho.split('.').filter(|s| !s.is_empty()) {
        let mut no = atual.take();
        if let Some(Value::Map(m)) = &no
            && !m.contains_key(seg)
            && m.len() == 1
        {
            let (variante, dentro) = m
                .iter()
                .next()
                .map(|(k, v)| (k.clone(), v.clone()))
                .unwrap_or_default();
            let variante_eh_nome = variante.chars().next().is_some_and(char::is_uppercase);
            if variante_eh_nome && matches!(&dentro, Value::Map(_)) {
                out.push(variante);
                no = Some(dentro);
            }
        }
        out.push(seg.to_string());
        atual = no.and_then(|n| match n {
            Value::Map(m) => m.get(seg).cloned(),
            Value::List(l) => seg.parse::<usize>().ok().and_then(|i| l.get(i).cloned()),
            _ => None,
        });
    }
    out.join(".")
}

/// O que uma entidade é.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum EntityKind {
    /// Asset importado ou de partículas (`assets/pedra.asset.ron`, `assets/arvore.glb`).
    Asset {
        /// Caminho relativo ao projeto.
        caminho: String,
        /// Troca de materiais: nome no asset → nome a usar.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        materiais: BTreeMap<String, String>,
    },
    /// Gerador procedural (terreno, árvore, rocha, bloco...). Os parâmetros são do gerador.
    Gerador {
        /// Tipo do gerador (`plano`, `bloco`, `mapa_alturas`, `terreno`, `arvore`...).
        tipo: String,
        /// Parâmetros.
        #[serde(default)]
        params: Value,
    },
    /// Forma por campo de distância (árvore SDF), preenchida de partículas.
    Sdf {
        /// Forma (árvore de primitivas e operações; ver `generators`).
        forma: Value,
        /// Material.
        material: String,
    },
    /// Corpo articulado (definição completa ou parâmetros do gerador de corpos).
    Corpo {
        /// Definição ou parâmetros.
        def: Value,
        /// Controlador (`jogador`, `ia:<arquivo>`, `roteiro`...).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controlador: Option<String>,
    },
    /// Instância de prefab.
    Prefab {
        /// Caminho do `*.prefab.ron` (relativo ao projeto) ou nome na biblioteca.
        caminho: String,
        /// Valores dos parâmetros (os demais ficam no padrão).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: ValueMap,
        /// Sobrescritas por id de entidade do prefab (só o que foi alterado nesta instância).
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        overrides: BTreeMap<String, EntityOverride>,
    },
    /// Câmera.
    Camera(CameraDef),
    /// Fonte ou condição de clima.
    Fonte(SourceDef),
    /// Pintura de material numa região (terreno e partículas sólidas dentro dela).
    PinturaMaterial {
        /// Região, no espaço local da entidade.
        regiao: Region,
        /// Material novo.
        material: String,
        /// Só troca partículas deste material (vazio = todas as sólidas).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        apenas: Option<String>,
    },
    /// Marcador de jogo (spawn, checkpoint, ponto de interesse).
    Marcador {
        /// Tipo livre (`spawn`, `checkpoint`, `gatilho`...).
        tipo: String,
        /// Propriedades.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        props: ValueMap,
    },
    /// Luz.
    Luz(LightDef),
    /// Modelo com malha e textura (não vira partículas).
    Modelo(Box<ModeloDef>),
    /// Imagem num plano.
    Sprite(Box<SpriteDef>),
    /// Emissor de efeito visual.
    Emissor(Box<EmissorDef>),
}

impl EntityKind {
    /// Nome estável do tipo.
    pub fn name(&self) -> &'static str {
        match self {
            EntityKind::Asset { .. } => "asset",
            EntityKind::Gerador { .. } => "gerador",
            EntityKind::Sdf { .. } => "sdf",
            EntityKind::Corpo { .. } => "corpo",
            EntityKind::Prefab { .. } => "prefab",
            EntityKind::Camera(_) => "camera",
            EntityKind::Fonte(_) => "fonte",
            EntityKind::PinturaMaterial { .. } => "pintura",
            EntityKind::Marcador { .. } => "marcador",
            EntityKind::Luz(_) => "luz",
            EntityKind::Modelo(_) => "modelo",
            EntityKind::Sprite(_) => "sprite",
            EntityKind::Emissor(_) => "emissor",
        }
    }
}

/// Sobrescrita de uma entidade dentro de uma instância de prefab.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EntityOverride {
    /// Transformação local nova.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transform: Option<Transform>,
    /// Nome novo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nome: Option<String>,
    /// Etiquetas novas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
    /// Propriedades por caminho (`"kind.material"`, `"kind.params.altura"`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub props: ValueMap,
    /// A entidade foi apagada nesta instância.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removida: bool,
    /// Escrita no formato 1, quando um GLB voxelizado olhava para +Z: se a entidade for um desses, a
    /// rotação ganha meia volta ao aplicar. A migração marca; abrir a cena com os prefabs à mão
    /// converte e tira a marca ([`crate::PrefabLibrary::converter_frentes`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub frente_antiga: bool,
}

impl EntityOverride {
    /// Não sobrescreve nada.
    pub fn is_empty(&self) -> bool {
        self.transform.is_none()
            && self.nome.is_none()
            && self.tags.is_none()
            && self.props.is_empty()
            && !self.removida
    }

    /// A mesma sobrescrita sem a marca [`EntityOverride::frente_antiga`], para a entidade `base` do
    /// prefab (já no formato atual).
    pub fn convertida(&self, base: &SceneEntity) -> Result<Self, String> {
        let mut o = Self {
            frente_antiga: false,
            ..self.clone()
        };
        if !self.frente_antiga {
            return Ok(o);
        }
        let gltf = SceneEntity::e_gltf;
        let mut depois = base.clone();
        o.apply(&mut depois)?;
        let por_prop = |c: &str| c == "transform" || c == "transform.rotation";
        let trocou = o.transform.is_some() || o.props.keys().any(|c| por_prop(c));
        // rotação própria: era a do formato antigo; rotação herdada: a base já foi convertida, e só
        // está errada se a sobrescrita trocou o tipo de arquivo
        let gira = if trocou {
            gltf(&depois)
        } else {
            gltf(base) != gltf(&depois)
        };
        if !gira {
            return Ok(o);
        }
        let mut t = depois.transform;
        t.rotation = migracao::meia_volta(t.rotation);
        o.transform = Some(t);
        o.props.retain(|c, _| !por_prop(c));
        Ok(o)
    }

    /// Aplica numa entidade (antes do prefixo e da transformação da instância).
    pub fn apply(&self, e: &mut SceneEntity) -> Result<(), String> {
        if self.frente_antiga {
            return self.convertida(e)?.apply(e);
        }
        if let Some(t) = self.transform {
            e.transform = t;
        }
        if let Some(n) = &self.nome {
            e.nome = n.clone();
        }
        if let Some(t) = &self.tags {
            e.tags = t.clone();
        }
        for (caminho, v) in &self.props {
            e.set_property(caminho, Some(v.clone()))?;
        }
        Ok(())
    }
}

/// Referência a outra cena montada dentro desta (região).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneReference {
    /// Id da região (prefixo dos ids das entidades dela).
    pub id: String,
    /// Caminho do `*.scene.ron`, relativo ao projeto.
    pub caminho: String,
    /// Onde a região é colocada.
    #[serde(default, skip_serializing_if = "is_identity")]
    pub transform: Transform,
}

/// Região no espaço local de uma entidade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Region {
    /// Caixa.
    Caixa {
        /// Canto mínimo.
        min: Vec3,
        /// Canto máximo.
        max: Vec3,
    },
    /// Esfera.
    Esfera {
        /// Centro.
        centro: Vec3,
        /// Raio, m.
        raio: f32,
    },
    /// Prisma vertical sobre um polígono no plano XZ (em 2D, use X e ignore Z).
    Poligono {
        /// Vértices (x, z).
        pontos: Vec<Vec2>,
        /// Altura mínima.
        y_min: f32,
        /// Altura máxima.
        y_max: f32,
    },
}

impl Region {
    /// Contém o ponto (espaço local).
    pub fn contains(&self, p: Vec3) -> bool {
        match self {
            Region::Caixa { min, max } => p.cmpge(*min).all() && p.cmple(*max).all(),
            Region::Esfera { centro, raio } => p.distance_squared(*centro) <= raio * raio,
            Region::Poligono {
                pontos,
                y_min,
                y_max,
            } => {
                if p.y < *y_min || p.y > *y_max || pontos.len() < 3 {
                    return false;
                }
                point_in_polygon(Vec2::new(p.x, p.z), pontos)
            }
        }
    }

    /// Contém o ponto do mundo, com a região posicionada por `t`.
    pub fn contains_world(&self, t: &Transform, p: Vec3) -> bool {
        self.contains(inverse_apply(t, p))
    }

    /// Caixa envolvente no espaço local.
    pub fn local_aabb(&self) -> Aabb {
        match self {
            Region::Caixa { min, max } => Aabb::new(*min, *max),
            Region::Esfera { centro, raio } => {
                Aabb::new(*centro - Vec3::splat(*raio), *centro + Vec3::splat(*raio))
            }
            Region::Poligono {
                pontos,
                y_min,
                y_max,
            } => {
                let mut b = Aabb::EMPTY;
                for q in pontos {
                    b.grow(Vec3::new(q.x, *y_min, q.y));
                    b.grow(Vec3::new(q.x, *y_max, q.y));
                }
                b
            }
        }
    }

    /// Caixa envolvente no mundo, com a região posicionada por `t`.
    pub fn world_aabb(&self, t: &Transform) -> Aabb {
        let l = self.local_aabb();
        let mut b = Aabb::EMPTY;
        for i in 0..8 {
            let c = Vec3::new(
                if i & 1 == 0 { l.min.x } else { l.max.x },
                if i & 2 == 0 { l.min.y } else { l.max.y },
                if i & 4 == 0 { l.min.z } else { l.max.z },
            );
            b.grow(t.apply(c));
        }
        b
    }
}

fn point_in_polygon(p: Vec2, pts: &[Vec2]) -> bool {
    let mut dentro = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            dentro = !dentro;
        }
        j = i;
    }
    dentro
}

/// Leva um ponto do mundo para o espaço local de `t` (inverso de [`Transform::apply`]).
pub fn inverse_apply(t: &Transform, p: Vec3) -> Vec3 {
    let local = t.rotation.conjugate() * (p - t.translation);
    let s = Vec3::new(
        if t.scale.x.abs() > 1e-12 {
            t.scale.x
        } else {
            1.0
        },
        if t.scale.y.abs() > 1e-12 {
            t.scale.y
        } else {
            1.0
        },
        if t.scale.z.abs() > 1e-12 {
            t.scale.z
        } else {
            1.0
        },
    );
    local / s
}

/// Tipo de luz.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightKind {
    /// Luz direcional do sol (segue a hora do dia quando `acompanha_sol`).
    #[default]
    Sol,
    /// Ponto (lâmpada, fogueira).
    Ponto,
    /// Holofote (cone).
    Holofote,
    /// Luz ambiente uniforme.
    Ambiente,
}

/// Luz de cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LightDef {
    /// Tipo.
    pub tipo: LightKind,
    /// Cor (linear, 0..1).
    pub cor: [f32; 3],
    /// Intensidade (lux para sol; candela para ponto/holofote).
    pub intensidade: f32,
    /// Alcance, m (ponto e holofote).
    pub alcance: f32,
    /// Abertura do cone, graus (holofote).
    pub angulo_deg: f32,
    /// Projeta sombras.
    pub sombras: bool,
    /// O sol acompanha a hora do dia do relógio do mundo.
    pub acompanha_sol: bool,
}

impl Default for LightDef {
    fn default() -> Self {
        Self {
            tipo: LightKind::Sol,
            cor: [1.0, 0.97, 0.9],
            intensidade: 1.0,
            alcance: 10.0,
            angulo_deg: 45.0,
            sombras: true,
            acompanha_sol: true,
        }
    }
}

fn padrao_agua() -> String {
    "agua".to_string()
}

fn padrao_true() -> bool {
    true
}

fn padrao_raio_ignicao() -> f32 {
    0.5
}

/// Fonte ou condição de clima colocada no compositor. Vetores e posições são locais à
/// entidade (passam pela transformação dela).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SourceDef {
    /// Nuvem: reservatório de água que chove sobre a área ativa.
    Nuvem {
        /// Saturação inicial, 0..1 (1 = carregada).
        umidade: f32,
        /// Altitude da base sobre a posição da entidade, m.
        altitude: f32,
        /// Meias dimensões horizontais (x, z), m.
        area: Vec2,
        /// Intensidade máxima de chuva, mm/h.
        taxa: f32,
        /// A nuvem é levada pelo vento.
        #[serde(default = "padrao_true")]
        deriva: bool,
    },
    /// Nascente: brota líquido na posição da entidade.
    Nascente {
        /// Vazão, litros por segundo.
        taxa: f32,
        /// Material do líquido.
        #[serde(default = "padrao_agua")]
        material: String,
        /// Velocidade inicial (local), m/s.
        #[serde(default)]
        velocidade: Vec3,
    },
    /// Vento regional (ou global, sem área).
    Vento {
        /// Direção para onde sopra (local).
        direcao: Vec3,
        /// Velocidade, m/s.
        velocidade: f32,
        /// Amplitude das rajadas, m/s.
        #[serde(default)]
        rajada: f32,
        /// Meias dimensões da região em torno da entidade (ausente = vento global).
        #[serde(default)]
        area: Option<Vec3>,
    },
    /// Ponto de ignição: aquece partículas próximas num instante.
    Ignicao {
        /// Posição local.
        #[serde(default)]
        pos: Vec3,
        /// Temperatura imposta, °C.
        temperatura: f32,
        /// Raio, m.
        #[serde(default = "padrao_raio_ignicao")]
        raio: f32,
        /// Instante, s de simulação.
        #[serde(default)]
        instante: f32,
    },
    /// Temperatura do ar por hora do dia e estação (global ou regional).
    Temperatura {
        /// Curva.
        curva: TemperatureCurve,
        /// Meias dimensões da região (ausente = global).
        #[serde(default)]
        area: Option<Vec3>,
    },
}

impl SourceDef {
    /// Nome estável do tipo de fonte.
    pub fn name(&self) -> &'static str {
        match self {
            SourceDef::Nuvem { .. } => "nuvem",
            SourceDef::Nascente { .. } => "nascente",
            SourceDef::Vento { .. } => "vento",
            SourceDef::Ignicao { .. } => "ignicao",
            SourceDef::Temperatura { .. } => "temperatura",
        }
    }
}

/// Curva de temperatura do ar: média e deslocamentos por hora e por dia do ano, interpolados
/// linearmente e de forma cíclica.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TemperatureCurve {
    /// Média, °C (ausente = a do ambiente).
    pub base: Option<f32>,
    /// Pontos (hora 0..24, deslocamento °C). Vazio = ciclo diurno padrão.
    pub por_hora: Vec<(f32, f32)>,
    /// Pontos (dia do ano 0..365, deslocamento °C). Vazio = ciclo sazonal padrão.
    pub por_estacao: Vec<(f32, f32)>,
}

impl TemperatureCurve {
    /// Interpola uma lista de pontos cíclica com período `periodo`.
    pub fn sample_cyclic(pontos: &[(f32, f32)], x: f32, periodo: f32) -> Option<f32> {
        if pontos.is_empty() {
            return None;
        }
        if pontos.len() == 1 {
            return Some(pontos[0].1);
        }
        let mut p: Vec<(f32, f32)> = pontos
            .iter()
            .map(|&(a, b)| (a.rem_euclid(periodo), b))
            .collect();
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        let x = x.rem_euclid(periodo);
        let n = p.len();
        for i in 0..n {
            let (x0, y0) = p[i];
            let (x1, y1) = if i + 1 < n {
                p[i + 1]
            } else {
                (p[0].0 + periodo, p[0].1)
            };
            let xx = if x < p[0].0 { x + periodo } else { x };
            if xx >= x0 && xx <= x1 {
                let t = if x1 > x0 { (xx - x0) / (x1 - x0) } else { 0.0 };
                return Some(y0 + (y1 - y0) * t);
            }
        }
        Some(p[n - 1].1)
    }
}

// ---------------------------------------------------------------------------------------------
// Utilidades de câmera nas expansões
// ---------------------------------------------------------------------------------------------

/// Câmera reposicionada por uma transformação e com referências a entidades renomeadas por
/// `renomear` (usado ao expandir prefabs e regiões).
pub fn transform_camera(
    c: &CameraDef,
    t: &Transform,
    renomear: &dyn Fn(&str) -> String,
) -> CameraDef {
    let mut c = c.clone();
    c.mode = match c.mode {
        CameraMode::Head { entity } => CameraMode::Head {
            entity: renomear(&entity),
        },
        CameraMode::ThirdPerson {
            target,
            distance,
            height,
            min_distance,
            spring,
            yaw,
            pitch,
        } => CameraMode::ThirdPerson {
            target: renomear(&target),
            distance,
            height,
            min_distance,
            spring,
            yaw,
            pitch,
        },
        CameraMode::FixedLookAt { position, target } => CameraMode::FixedLookAt {
            position: t.apply(position),
            target: renomear(&target),
        },
        CameraMode::Fixed { position, rotation } => CameraMode::Fixed {
            position: t.apply(position),
            rotation: t.rotation * rotation,
        },
        CameraMode::Orbit {
            center,
            radius,
            height,
            speed_deg_s,
        } => CameraMode::Orbit {
            center: match center {
                OrbitCenter::Point(p) => OrbitCenter::Point(t.apply(p)),
                OrbitCenter::Entity(e) => OrbitCenter::Entity(renomear(&e)),
            },
            radius,
            height,
            speed_deg_s,
        },
        CameraMode::Rail {
            points,
            look,
            duration_s,
            looped,
        } => CameraMode::Rail {
            points: points.into_iter().map(|p| t.apply(p)).collect(),
            look: match look {
                RailLook::Forward => RailLook::Forward,
                RailLook::Entity(e) => RailLook::Entity(renomear(&e)),
                RailLook::Point(p) => RailLook::Point(t.apply(p)),
            },
            duration_s,
            looped,
        },
        CameraMode::Free {
            position,
            yaw,
            pitch,
        } => CameraMode::Free {
            position: t.apply(position),
            yaw,
            pitch,
        },
        CameraMode::Side2D {
            target,
            half_height,
            bounds,
        } => CameraMode::Side2D {
            target: renomear(&target),
            half_height,
            bounds,
        },
        CameraMode::Top2D {
            target,
            half_height,
            bounds,
        } => CameraMode::Top2D {
            target: renomear(&target),
            half_height,
            bounds,
        },
    };
    c
}

/// Ids de entidades citados por uma câmera (alvos, centros, olhar).
pub fn camera_entity_refs(c: &CameraDef) -> Vec<&str> {
    match &c.mode {
        CameraMode::Head { entity } => vec![entity],
        CameraMode::ThirdPerson { target, .. }
        | CameraMode::FixedLookAt { target, .. }
        | CameraMode::Side2D { target, .. }
        | CameraMode::Top2D { target, .. } => vec![target],
        CameraMode::Orbit {
            center: OrbitCenter::Entity(e),
            ..
        } => vec![e],
        CameraMode::Rail {
            look: RailLook::Entity(e),
            ..
        } => vec![e],
        _ => Vec::new(),
    }
}
