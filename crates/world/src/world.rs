//! Mundo em execução: monta-se de uma [`Scene`] (mais o projeto) e guarda tudo o que se salva
//! num snapshot — simulação, materiais, variáveis, relógio, clima, entidades vivas, câmeras e o
//! estado das extensões.
//!
//! **Escolha de projeto**: `World<G>` é genérico na seção de regras de jogo *autoral* da cena
//! (`G`, tipada no crate `game`), que fica disponível em [`World::game`] já combinada com a dos
//! prefabs e regiões. O estado de jogo *em execução* (gatilhos disparados, objetivos, roteiro) é
//! de uma [`WorldExtension`] do `game` e vai no snapshot como blob nomeado (`save_state` /
//! `load_state`), assim como o estado do `sim-lod` e dos corpos. Assim o `world` não depende de
//! quem vem acima dele e a API não muda quando essas extensões forem ligadas.
//!
//! Ordem de um passo ([`World::step`]): clima → extensões (`before_step`, depois
//! `antes_da_fisica`) → `Sim::step` → extensões (`depois_da_fisica`) → relógio → extensões (`on_step`) → reconstruções pedidas ([`World::request_rebuild`]) →
//! eventos (clima, física, jogo) → limpeza do mapa de partículas das entidades.
//!
//! O mundo instala sozinho as extensões padrão ([`crate::ext`]): `materiais` (biblioteca,
//! transições, recarga a quente), `assets` (geradores, importadores, marcadores, observador de
//! arquivos), `corpos` (corpos articulados, controladores, sensores) e `lod` (níveis de
//! detalhe, streaming e eras), nessa ordem e antes das extensões do usuário. Cada uma pode ser
//! desligada em [`WorldOptions::padrao`]. Durante um gancho, só a extensão corrente sai da
//! lista: as outras continuam acessíveis por [`World::extension`] e
//! [`World::with_extension`].

use crate::build::{self, Built, FormaPronta};
use crate::camera::{CameraDef, CameraTransition};
use crate::climate::{Climate, ClimateSample, SourceList};
use crate::clock::WorldClock;
use crate::diag::Diagnostic;
use crate::edit::{OpOutcome, SceneOp, apply_op};
use crate::entrada::Entrada;
use crate::error::{WorldError, WorldResult};
use crate::ext::{DefaultExtensions, lod::LodConfig};
use crate::prefab::{PrefabLibrary, resolve_scene};
use crate::replay::InputEvent;
use crate::scene::{EntityKind, ID_SEPARATOR, Scene, SceneEntity, SceneGame, inverse_apply};
use crate::snapshot::{Captura, Checkpoint, EstadoAdiado, Snapshot};
use crate::value::{Value, ValueMap};
use crate::vars::Vars;
use glam::{Mat4, Vec2, Vec3};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, Sim, SimEvent, StaticCollider, Transform};
use sim_lod::PreservedSet;
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};

/// Etiqueta que assenta a entidade no chão ao construir: a altura da transformação vira um
/// deslocamento sobre o que estiver embaixo (terreno, solo, outras entidades já construídas).
/// Vale também quando uma operação de cena move a entidade no mundo vivo (mover, desfazer,
/// refazer, replays): o chão é medido sem a própria entidade na posição nova. A transformação
/// viva (e a definição viva) guarda a altura já assentada; a cena autoral guarda o deslocamento.
pub const TAG_NO_CHAO: &str = "no_chao";

/// Entidade viva no mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveEntity {
    /// Id (com prefixo de instância/região quando expandida).
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Tipo (`asset`, `gerador`, `sdf`, `corpo`, `prefab`, `regiao`, `camera`, `fonte`,
    /// `pintura`, `marcador`, `luz`).
    pub tipo: String,
    /// Etiquetas.
    pub tags: Vec<String>,
    /// Transformação de origem.
    pub transform: Transform,
    /// Corpo dono das partículas (`BodyId::NONE` sem partículas).
    pub corpo: BodyId,
    /// Partículas vivas da entidade.
    pub particulas: Vec<u32>,
    /// Colisores estáticos que a entidade pôs na simulação.
    pub colisores: Vec<StaticCollider>,
    /// Instância ou região dona (id de topo), se veio de prefab ou referência.
    pub grupo: Option<String>,
    /// Entidades filhas (instâncias e regiões).
    pub filhos: Vec<String>,
    /// Viva (as extensões de jogo marcam mortes).
    pub vivo: bool,
    /// Propriedades de jogo livres (vida, dono...).
    pub props: ValueMap,
}

/// Câmera ativa e transição.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CameraState {
    /// Câmera ativa.
    pub ativa: Option<String>,
    /// Transição em curso para a ativa.
    pub transicao: CameraTransition,
    /// Tempo de simulação em que a transição começou, s.
    pub desde_s: f64,
}

/// Estado corrente de uma ação nomeada de uma entidade (último valor recebido).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionState {
    /// Botão (0/1) ou eixo (-1..1).
    pub valor: f32,
    /// Eixo 2D.
    pub eixo: Vec2,
    /// Parâmetros extras.
    pub params: ValueMap,
    /// Passo em que chegou.
    pub passo: u64,
}

/// Evento do mundo (física, clima, jogo, variáveis, entradas). Mesmos campos da mensagem
/// `GameEvent` do proto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldEvent {
    /// Tipo estável (`physics.impact`, `climate.rain_start`, `game.objetivo`, `var.changed`...).
    pub tipo: String,
    /// Passo.
    pub passo: u64,
    /// Tempo de simulação, s.
    pub tempo_s: f64,
    /// Origem.
    pub origem: String,
    /// Alvo.
    pub alvo: String,
    /// Dados.
    pub dados: ValueMap,
    /// Evento físico original, quando é de física.
    pub fisica: Option<SimEvent>,
}

impl WorldEvent {
    /// Evento simples.
    pub fn new(tipo: &str, origem: &str, alvo: &str) -> Self {
        Self {
            tipo: tipo.to_string(),
            passo: 0,
            tempo_s: 0.0,
            origem: origem.to_string(),
            alvo: alvo.to_string(),
            dados: ValueMap::new(),
            fisica: None,
        }
    }

    /// Com um dado.
    pub fn with(mut self, chave: &str, valor: impl Into<Value>) -> Self {
        self.dados.insert(chave.to_string(), valor.into());
        self
    }
}

/// Registro dos eventos dos últimos passos.
#[derive(Clone, Debug, Default)]
pub struct EventLog {
    passos: VecDeque<(u64, Vec<WorldEvent>)>,
    capacidade: usize,
}

impl EventLog {
    /// Guarda os eventos dos últimos `capacidade` passos com evento.
    pub fn new(capacidade: usize) -> Self {
        Self {
            passos: VecDeque::new(),
            capacidade,
        }
    }

    fn push(&mut self, passo: u64, eventos: &[WorldEvent]) {
        if eventos.is_empty() || self.capacidade == 0 {
            return;
        }
        self.passos.push_back((passo, eventos.to_vec()));
        while self.passos.len() > self.capacidade {
            self.passos.pop_front();
        }
    }

    /// Passos guardados (passo, eventos), do mais antigo ao mais novo.
    pub fn steps(&self) -> impl Iterator<Item = &(u64, Vec<WorldEvent>)> {
        self.passos.iter()
    }

    /// Eventos cujo tipo começa com o prefixo, do mais antigo ao mais novo.
    pub fn filter<'a>(&'a self, prefixo: &'a str) -> impl Iterator<Item = &'a WorldEvent> + 'a {
        self.passos
            .iter()
            .flat_map(|(_, e)| e.iter())
            .filter(move |e| e.tipo.starts_with(prefixo))
    }

    /// Esvazia.
    pub fn clear(&mut self) {
        self.passos.clear();
    }
}

/// Extensão do mundo: lod, corpos, transições de material, jogo, IA. Recebe o mundo inteiro
/// nos ganchos (o `World` se tira da lista durante a chamada, então a extensão pode mexer em
/// tudo, inclusive acrescentar extensões).
pub trait WorldExtension<G: SceneGame = ()>: Any + Send {
    /// Nome estável (chave do blob no snapshot: `lod`, `corpos`, `jogo`...).
    fn name(&self) -> &str;

    /// Primeira chance de construir uma entidade. `Some(Ok(partículas))` = tratada.
    fn build_entity(
        &mut self,
        world: &mut World<G>,
        entidade: &SceneEntity,
    ) -> Option<WorldResult<Vec<u32>>> {
        let _ = (world, entidade);
        None
    }

    /// Como [`WorldExtension::build_entity`], devolvendo a construção completa (partículas,
    /// colisores, corpo, marcadores e entidades filhas). O padrão chama `build_entity`; as
    /// extensões padrão do `world` implementam este.
    fn build_entity_full(
        &mut self,
        world: &mut World<G>,
        entidade: &SceneEntity,
    ) -> Option<WorldResult<Built>> {
        self.build_entity(world, entidade).map(|r| {
            r.map(|particulas| Built {
                particulas,
                ..Built::default()
            })
        })
    }

    /// Ao montar o mundo, antes de construir as entidades (resolvidas, prefabs expandidos):
    /// ids das que devem nascer **adormecidas** — na lista de entidades vivas, com definição e
    /// transformação, mas sem partículas, colisores nem corpo; a extensão as constrói depois
    /// com [`World::build_deferred`]. A extensão `lod` adia as que ficam longe dos focos.
    fn defer_entities(&mut self, world: &World<G>, entidades: &[SceneEntity]) -> Vec<String> {
        let _ = (world, entidades);
        Vec::new()
    }

    /// Depois de montar o mundo.
    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        let _ = world;
        Ok(())
    }

    /// Antes de `Sim::step` (depois do clima).
    fn before_step(&mut self, world: &mut World<G>) {
        let _ = world;
    }

    /// Imediatamente antes de `Sim::step`, depois do `before_step` de todas as extensões: quem
    /// simula em paralelo com o `Sim` põe aqui os colisores do passo.
    fn antes_da_fisica(&mut self, world: &mut World<G>) {
        let _ = world;
    }

    /// Imediatamente depois de `Sim::step`, antes do relógio e do `on_step` de todas: hora de
    /// ler os impulsos do passo e avançar a física própria com o mesmo `sim.config.dt`.
    fn depois_da_fisica(&mut self, world: &mut World<G>) {
        let _ = world;
    }

    /// Completa o quadro publicado (poses, matrizes de pele, sprites). O básico já está
    /// preenchido e as extensões rodam em ordem. Só leitura: não muda o mundo.
    fn publicar(&self, world: &World<G>, quadro: &mut crate::quadro::QuadroMundo) {
        let _ = (world, quadro);
    }

    /// Depois de `Sim::step` e do relógio.
    fn on_step(&mut self, world: &mut World<G>) {
        let _ = world;
    }

    /// Entrada recebida (já aplicada no mundo). `true` = consumida (não passa às seguintes).
    fn on_input(&mut self, world: &mut World<G>, entrada: &InputEvent) -> bool {
        let _ = (world, entrada);
        false
    }

    /// Avanço rápido do tempo do mundo (eras), sem física.
    fn on_fast_forward(&mut self, world: &mut World<G>, dt_mundo: f64) {
        let _ = (world, dt_mundo);
    }

    /// Depois de o mundo ser reaberto ou restaurado de um snapshot (o estado de todas as
    /// extensões já foi carregado): refaz caches de execução.
    fn on_restore(&mut self, world: &mut World<G>) {
        let _ = world;
    }

    /// No fim do passo, com todos os eventos do passo (clima, física, jogo, entradas). O que a
    /// extensão quiser fazer com eles deve ir para o próprio estado (snapshot) e ser aplicado
    /// no passo seguinte.
    fn on_events(&mut self, world: &mut World<G>, eventos: &[WorldEvent]) {
        let _ = (world, eventos);
    }

    /// Estado para o snapshot.
    fn save_state(&self) -> Result<Vec<u8>, String> {
        Ok(Vec::new())
    }

    /// Restaura o estado de um snapshot.
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let _ = bytes;
        Ok(())
    }

    /// Cópia do estado para serializar **fora do passo** (histórico, salvamento automático,
    /// checkpoints). O padrão serializa na hora; extensões com estado grande devolvem um
    /// [`EstadoAdiado::depois`] com uma cópia barata.
    fn capturar(&self) -> EstadoAdiado {
        EstadoAdiado::pronto(self.save_state(), self.state_hash())
    }

    /// Hash do estado (entra no hash do mundo, para replays).
    fn state_hash(&self) -> Option<u64> {
        None
    }
}

/// Extensão vazia que ocupa o lugar de outra enquanto ela roda um gancho (assim a extensão
/// corrente pode consultar as demais pelo mundo).
struct Vaga;

impl<G: SceneGame> WorldExtension<G> for Vaga {
    fn name(&self) -> &str {
        ""
    }
}

/// Grupo (instância ou região) mais interno que contém o id, pelo prefixo `grupo/`.
fn parent_group(id: &str, grupos: &BTreeSet<String>) -> Option<String> {
    let mut fim = id.len();
    while let Some(i) = id[..fim].rfind(ID_SEPARATOR) {
        if grupos.contains(&id[..i]) {
            return Some(id[..i].to_string());
        }
        fim = i;
    }
    None
}

/// Filhos diretos de um grupo: entidades finais e grupos cujo grupo mais interno é ele.
fn direct_children(g: &str, folhas: &[String], grupos: &BTreeSet<String>) -> Vec<String> {
    folhas
        .iter()
        .chain(grupos.iter())
        .filter(|x| parent_group(x, grupos).as_deref() == Some(g))
        .cloned()
        .collect()
}

/// Opções de montagem do mundo.
pub struct WorldOptions<G: SceneGame = ()> {
    /// Pasta do projeto (caminhos relativos, materiais e prefabs do projeto).
    pub raiz: Option<PathBuf>,
    /// Caminho da cena, relativo ao projeto (vai no snapshot e no replay).
    pub cena_caminho: Option<String>,
    /// Materiais prontos (sem isto: básicos + biblioteca + `<projeto>/materiais`).
    pub materiais: Option<MaterialRegistry>,
    /// Biblioteca padrão de materiais da engine.
    pub biblioteca_materiais: Option<PathBuf>,
    /// Biblioteca de prefabs (sem isto: a do projeto).
    pub prefabs: Option<PrefabLibrary<G>>,
    /// Extensões (constroem entidades antes dos construtores embutidos). Vêm depois das
    /// extensões padrão ([`WorldOptions::padrao`]).
    pub extensoes: Vec<Box<dyn WorldExtension<G>>>,
    /// Passos com eventos guardados no registro.
    pub passos_no_registro: usize,
    /// Extensões padrão que o mundo instala sozinho (materiais, assets, corpos, níveis de
    /// detalhe); todas ligadas por padrão.
    pub padrao: DefaultExtensions,
    /// Configuração dos níveis de detalhe (extensão `lod`).
    pub lod: LodConfig,
    /// Recarga a quente de materiais e assets (observadores de arquivo). Desligada por padrão:
    /// replays e execução sem editor não dependem do disco mudar.
    pub recarga_a_quente: bool,
}

impl<G: SceneGame> Default for WorldOptions<G> {
    fn default() -> Self {
        Self {
            raiz: None,
            cena_caminho: None,
            materiais: None,
            biblioteca_materiais: None,
            prefabs: None,
            extensoes: Vec::new(),
            passos_no_registro: 600,
            padrao: DefaultExtensions::default(),
            lod: LodConfig::default(),
            recarga_a_quente: false,
        }
    }
}

impl<G: SceneGame> WorldOptions<G> {
    /// Opções para um projeto (com os níveis de detalhe de `configuracoes.lod` do manifesto,
    /// se houver: [`crate::ext::lod::project_lod_config`]).
    pub fn for_project(raiz: &Path) -> Self {
        Self {
            raiz: Some(raiz.to_path_buf()),
            lod: crate::ext::lod::project_lod_config(raiz).unwrap_or_default(),
            ..Self::default()
        }
    }
}

/// Mundo em execução.
pub struct World<G: SceneGame = ()> {
    /// Cena autoral viva (operações de cena em jogo mexem aqui).
    pub scene: Scene<G>,
    /// Caminho da cena no projeto.
    pub cena_caminho: Option<String>,
    /// Pasta do projeto.
    pub raiz: Option<PathBuf>,
    /// Simulação.
    pub sim: Sim,
    /// Materiais.
    pub materiais: MaterialRegistry,
    /// Variáveis de jogo.
    pub vars: Vars,
    /// Relógio do mundo.
    pub clock: WorldClock,
    /// Clima.
    pub climate: Climate,
    /// Entidades vivas, por id.
    pub entities: BTreeMap<String, LiveEntity>,
    /// Definição resolvida de cada entidade viva (prefabs expandidos).
    pub defs: BTreeMap<String, SceneEntity>,
    /// Seção de jogo combinada (cena + prefabs + regiões).
    pub game: G,
    /// Câmeras.
    pub cameras: CameraState,
    /// Ações correntes por entidade.
    pub acoes: BTreeMap<String, BTreeMap<String, ActionState>>,
    /// Eventos do último passo.
    pub events: Vec<WorldEvent>,
    /// Registro dos últimos passos.
    pub log: EventLog,
    /// Avisos da montagem (tipos sem construtor, materiais inválidos...).
    pub diagnosticos: Vec<Diagnostic>,
    prefabs: PrefabLibrary<G>,
    extensions: Vec<Box<dyn WorldExtension<G>>>,
    pendentes: Vec<WorldEvent>,
    proximo_corpo: u32,
    reconstruir: BTreeSet<String>,
    /// Quem chamou o [`World::move_entity`] em curso.
    quem_move: Option<&'static std::panic::Location<'static>>,
    /// Entidades movidas por fora da física desde o último passo, e a linha que as moveu.
    pub(crate) movidas: BTreeMap<String, &'static std::panic::Location<'static>>,
    pedidos_snapshot: Vec<String>,
    pedidos_restauracao: Vec<RestoreRequest>,
    checkpoints: BTreeMap<String, Checkpoint>,
    perfil: Option<crate::perfil::StepProfile>,
    /// Formas de entidades sendo geradas fora do passo (cache: o conteúdo é o mesmo gerado na
    /// hora).
    preparos: BTreeMap<String, Preparo>,
    /// Corpos grandes entrando no `Sim` em fatias (ver [`crate::entrada`]).
    pub(crate) entradas: Vec<Entrada>,
    /// Posições logo depois da física do passo `passo_fisica`, com a simulação na GPU: dizem se as da
    /// placa ainda valem ao publicar.
    pub(crate) pos_fisica: Vec<Vec3>,
    pub(crate) passo_fisica: Option<u64>,
    /// Partículas que entram por passo, no máximo (0 = sem teto).
    pub(crate) teto_entrada: u32,
    /// Montado: construções novas podem entrar em fatias (na montagem, tudo entra de uma vez).
    em_jogo: bool,
    /// Entidade `no_chao` sendo reconstruída, com a altura já assentada.
    ja_assentada: Option<String>,
    /// `Some`: os níveis de detalhe estão construindo e ficam com os conjuntos, em vez do `Sim`.
    pub(crate) conjuntos_guardados: Option<Vec<PreservedSet>>,
}

/// Forma de uma entidade em geração, com a definição de que saiu.
struct Preparo {
    def: SceneEntity,
    pinturas: Vec<SceneEntity>,
    forma: crate::tarefa::Tarefa<Option<FormaPronta>>,
}

/// Chave do blob com os snapshots nomeados em memória (checkpoints) dentro de um snapshot.
pub const CHECKPOINTS_BLOB: &str = "mundo.checkpoints";

/// Chave do blob com os corpos entrando em fatias.
pub(crate) const ENTRADAS_BLOB: &str = "mundo.entradas";

/// Chave do blob com a deformação e a superfície dos materiais. Estados de antes delas não o têm.
pub(crate) const MARCAS_BLOB: &str = "mundo.marcas_dos_materiais";

fn repor_marcas(
    r: &mut MaterialRegistry,
    m: &BTreeMap<String, Vec<u8>>,
    biblioteca: &MaterialRegistry,
) -> WorldResult<()> {
    if let Some(b) = m.get(MARCAS_BLOB) {
        let v: Vec<_> = postcard::from_bytes(b)
            .map_err(|e| WorldError::Formato(format!("marcas dos materiais: {e}")))?;
        r.repor_marcas(&v);
    } else {
        r.completar_marcas(biblioteca);
    }
    r.completar_chama(biblioteca);
    r.completar_queima(biblioteca);
    r.completar_respingo(biblioteca);
    Ok(())
}

fn decode_entradas(m: &BTreeMap<String, Vec<u8>>) -> WorldResult<Vec<Entrada>> {
    m.get(ENTRADAS_BLOB).map_or(Ok(Vec::new()), |b| {
        postcard::from_bytes(b).map_err(|e| WorldError::Formato(format!("entradas: {e}")))
    })
}

/// Pedido de restauração feito de dentro de um gancho ([`World::request_restore`]),
/// aplicado no fim do passo.
#[derive(Clone, Debug)]
pub enum RestoreRequest {
    /// Snapshot nomeado em memória ([`World::request_snapshot`] / [`World::store_snapshot`]).
    Nome(String),
    /// Snapshot dado.
    Snapshot(Box<Snapshot>),
}

impl<G: SceneGame> std::fmt::Debug for World<G> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World")
            .field("cena", &self.scene.nome)
            .field("passo", &self.sim.step_index)
            .field("particulas", &self.sim.particles.alive_count())
            .field("entidades", &self.entities.len())
            .field(
                "extensoes",
                &self
                    .extensions
                    .iter()
                    .map(|e| e.name().to_string())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl<G: SceneGame> World<G> {
    /// Monta o mundo de uma cena.
    pub fn from_scene(mut scene: Scene<G>, opts: WorldOptions<G>) -> WorldResult<Self> {
        let mut diagnosticos = Vec::new();
        let biblioteca = crate::ext::materiais::load_library(
            opts.raiz.as_deref(),
            opts.biblioteca_materiais.as_deref(),
        );
        diagnosticos.extend(crate::ext::materiais::library_diagnostics(
            &biblioteca,
            opts.raiz.as_deref(),
        ));
        let mut materiais = match opts.materiais {
            Some(m) => m,
            None => biblioteca.registry().clone(),
        };
        if opts.padrao.corpos {
            bodies::ensure_body_materials(&mut materiais);
        }
        let padrao = crate::ext::default_extensions::<G>(
            &opts.padrao,
            biblioteca,
            opts.raiz.as_deref(),
            &opts.lod,
            opts.recarga_a_quente,
        );
        let mut extensoes = padrao;
        extensoes.extend(opts.extensoes);
        let mut prefabs = opts
            .prefabs
            .unwrap_or_else(|| PrefabLibrary::new(opts.raiz.as_deref()));
        prefabs.converter_frentes(&mut scene);
        let resolvida = resolve_scene(&scene, &mut prefabs)?;
        let mut sim = Sim::new(scene.sim_config());
        sim.materials = materiais.table();
        let clock = WorldClock::from_ambiente(&scene.ambiente);
        let climate = Climate::new(
            &scene.ambiente,
            scene.sim.bounds,
            scene.dim,
            scene.sim.plane_z,
            scene.seed,
            &clock,
            &materiais,
        );
        let mut w = World {
            cameras: CameraState {
                ativa: scene.camera_ativa.clone(),
                ..CameraState::default()
            },
            scene,
            cena_caminho: opts.cena_caminho,
            raiz: opts.raiz,
            sim,
            materiais,
            vars: Vars::from_map(resolvida.variaveis.clone()),
            clock,
            climate,
            entities: BTreeMap::new(),
            defs: BTreeMap::new(),
            game: resolvida.game.clone(),
            acoes: BTreeMap::new(),
            events: Vec::new(),
            log: EventLog::new(opts.passos_no_registro),
            diagnosticos,
            prefabs,
            extensions: extensoes,
            pendentes: Vec::new(),
            proximo_corpo: 1,
            reconstruir: BTreeSet::new(),
            quem_move: None,
            movidas: BTreeMap::new(),
            pedidos_snapshot: Vec::new(),
            pedidos_restauracao: Vec::new(),
            checkpoints: BTreeMap::new(),
            perfil: None,
            preparos: BTreeMap::new(),
            entradas: Vec::new(),
            teto_entrada: opts.lod.teto_entrada,
            pos_fisica: Vec::new(),
            passo_fisica: None,
            em_jogo: false,
            ja_assentada: None,
            conjuntos_guardados: None,
        };
        let grupos: BTreeSet<String> = resolvida.grupos.keys().cloned().collect();
        // o mundo nasce no nível certo: o que uma extensão adia (níveis de detalhe: longe dos
        // focos) entra sem ser construído
        let mut adiadas: BTreeSet<String> = BTreeSet::new();
        {
            let ents = &resolvida.entidades;
            w.run_extensions(|ext, w| adiadas.extend(ext.defer_entities(w, ents)));
        }
        for e in &resolvida.entidades {
            let grupo = parent_group(&e.id, &grupos);
            if adiadas.contains(&e.id) {
                w.spawn_dormant(e.clone(), grupo);
            } else {
                w.spawn_entity(e.clone(), grupo)?;
            }
        }
        let folhas: Vec<String> = resolvida.entidades.iter().map(|e| e.id.clone()).collect();
        for g in &grupos {
            let inst = resolvida.instancias.get(g);
            let viva = LiveEntity {
                id: g.clone(),
                nome: inst.map(|i| i.nome.clone()).unwrap_or_default(),
                tipo: if inst.is_some() {
                    "prefab".into()
                } else {
                    "regiao".into()
                },
                tags: inst.map(|i| i.tags.clone()).unwrap_or_default(),
                transform: inst
                    .map(|i| i.transform)
                    .or_else(|| resolvida.regioes.get(g).copied())
                    .unwrap_or_default(),
                corpo: BodyId::NONE,
                particulas: Vec::new(),
                colisores: Vec::new(),
                grupo: parent_group(g, &grupos),
                filhos: direct_children(g, &folhas, &grupos),
                vivo: true,
                props: ValueMap::new(),
            };
            if let Some(i) = inst {
                w.defs.insert(g.clone(), i.clone());
            }
            w.entities.insert(g.clone(), viva);
        }
        let pinturas: Vec<SceneEntity> = w
            .defs
            .values()
            .filter(|d| matches!(d.kind, EntityKind::PinturaMaterial { .. }))
            .cloned()
            .collect();
        for p in &pinturas {
            build::apply_painting(&mut w.sim, &w.materiais, p, None);
        }
        // o terreno pode ter entrado depois da construção: a que encosta nele assenta à vista
        let assentadas: Vec<Vec<u32>> = (w.entities.values())
            .filter(|e| w.defs.get(&e.id).is_some_and(crate::assento::assenta))
            .map(|e| e.particulas.clone())
            .collect();
        for ids in assentadas {
            w.continuar_repouso(&ids);
        }
        w.sync_sources();
        w.run_extensions_result(|ext, w| ext.on_build(w))?;
        w.em_jogo = true;
        Ok(w)
    }

    /// Monta o mundo de um arquivo de cena do projeto.
    pub fn from_project_scene(
        raiz: &Path,
        cena: &str,
        extensoes: Vec<Box<dyn WorldExtension<G>>>,
    ) -> WorldResult<Self> {
        let arquivo = crate::project::paths::ProjectPaths::new(raiz).resolve(cena)?;
        let s = Scene::<G>::load(&arquivo)?;
        let mut opts = WorldOptions::for_project(raiz);
        opts.cena_caminho = Some(cena.replace('\\', "/"));
        opts.extensoes = extensoes;
        Self::from_scene(s, opts)
    }

    /// Reabre um mundo a partir de um snapshot (sem precisar dos arquivos da cena).
    pub fn from_snapshot(snap: &Snapshot, opts: WorldOptions<G>) -> WorldResult<Self> {
        let scene: Scene<G> = crate::format::from_ron_str(&snap.dados.cena_ron, "snapshot:cena")?;
        let biblioteca = crate::ext::materiais::load_library(
            opts.raiz.as_deref(),
            opts.biblioteca_materiais.as_deref(),
        );
        let do_projeto = biblioteca.registry().clone();
        let mut extensoes = crate::ext::default_extensions::<G>(
            &opts.padrao,
            biblioteca,
            opts.raiz.as_deref(),
            &opts.lod,
            opts.recarga_a_quente,
        );
        extensoes.extend(opts.extensoes);
        let mut w = World {
            cameras: snap.dados.cameras.clone(),
            scene,
            cena_caminho: snap.dados.cena_caminho.clone(),
            raiz: opts.raiz.clone(),
            sim: snap.dados.sim.clone(),
            materiais: snap.dados.materiais.clone(),
            vars: snap.dados.vars.clone(),
            clock: snap.dados.relogio.clone(),
            climate: snap.dados.clima.clone(),
            entities: snap.dados.entidades.clone(),
            defs: snap.dados.defs.clone(),
            game: crate::format::from_ron_str(&snap.dados.game_ron, "snapshot:jogo")?,
            acoes: snap.dados.acoes.clone(),
            events: Vec::new(),
            log: EventLog::new(opts.passos_no_registro),
            diagnosticos: Vec::new(),
            prefabs: opts
                .prefabs
                .unwrap_or_else(|| PrefabLibrary::new(opts.raiz.as_deref())),
            extensions: extensoes,
            pendentes: Vec::new(),
            proximo_corpo: snap.dados.proximo_corpo,
            reconstruir: BTreeSet::new(),
            quem_move: None,
            movidas: BTreeMap::new(),
            pedidos_snapshot: Vec::new(),
            pedidos_restauracao: Vec::new(),
            checkpoints: BTreeMap::new(),
            perfil: None,
            preparos: BTreeMap::new(),
            entradas: Vec::new(),
            teto_entrada: opts.lod.teto_entrada,
            pos_fisica: Vec::new(),
            passo_fisica: None,
            em_jogo: false,
            ja_assentada: None,
            conjuntos_guardados: None,
        };
        w.em_jogo = true;
        if let Some(b) = snap.dados.extensoes.get(CHECKPOINTS_BLOB) {
            w.checkpoints = decode_checkpoints(b)?;
        }
        w.entradas = decode_entradas(&snap.dados.extensoes)?;
        repor_marcas(&mut w.materiais, &snap.dados.extensoes, &do_projeto)?;
        let avisos = w.load_extension_blobs(&snap.dados.extensoes);
        w.diagnosticos.extend(
            avisos
                .into_iter()
                .map(|m| Diagnostic::aviso("snapshot", (0, 0), "extensao", m)),
        );
        w.run_extensions(|e, w| e.on_restore(w));
        Ok(w)
    }

    // -----------------------------------------------------------------------------------------
    // Extensões
    // -----------------------------------------------------------------------------------------

    /// Acrescenta uma extensão (chama `on_build` nela).
    pub fn add_extension(&mut self, mut ext: Box<dyn WorldExtension<G>>) -> WorldResult<()> {
        ext.on_build(self)?;
        self.extensions.push(ext);
        Ok(())
    }

    /// Nomes das extensões, em ordem.
    pub fn extension_names(&self) -> Vec<String> {
        self.extensions
            .iter()
            .map(|e| e.name().to_string())
            .filter(|n| !n.is_empty())
            .collect()
    }

    /// Roda `f` com a extensão do tipo `T` e o mundo ao mesmo tempo (a extensão sai da lista
    /// durante a chamada). `None` se não houver extensão desse tipo (ou se ela estiver rodando
    /// um gancho neste momento).
    pub fn with_extension<T: WorldExtension<G>, R>(
        &mut self,
        f: impl FnOnce(&mut T, &mut World<G>) -> R,
    ) -> Option<R> {
        let i = self.extensions.iter().position(|e| {
            let any: &dyn Any = e.as_ref();
            any.is::<T>()
        })?;
        let mut ext = std::mem::replace(&mut self.extensions[i], Box::new(Vaga));
        let r = {
            let any: &mut dyn Any = ext.as_mut();
            any.downcast_mut::<T>().map(|t| f(t, self))
        };
        self.extensions[i] = ext;
        r
    }

    /// Extensão pelo tipo concreto.
    pub fn extension<T: WorldExtension<G>>(&self) -> Option<&T> {
        self.extensions.iter().find_map(|e| {
            let any: &dyn Any = e.as_ref();
            any.downcast_ref::<T>()
        })
    }

    /// Extensão mutável pelo tipo concreto.
    pub fn extension_mut<T: WorldExtension<G>>(&mut self) -> Option<&mut T> {
        self.extensions.iter_mut().find_map(|e| {
            let any: &mut dyn Any = e.as_mut();
            any.downcast_mut::<T>()
        })
    }

    /// Roda `f` em cada extensão, em ordem. A extensão corrente sai da lista durante a chamada
    /// (as outras continuam acessíveis pelo mundo); extensões acrescentadas durante a passada
    /// só rodam na próxima.
    fn run_extensions(&mut self, mut f: impl FnMut(&mut dyn WorldExtension<G>, &mut World<G>)) {
        let n = self.extensions.len();
        for i in 0..n {
            if i >= self.extensions.len() {
                break;
            }
            let mut ext = std::mem::replace(&mut self.extensions[i], Box::new(Vaga));
            f(ext.as_mut(), self);
            self.extensions[i] = ext;
        }
    }

    /// Como [`Self::run_extensions`], medindo cada extensão em `perfil` (`<fase>:<nome>`).
    fn run_extensions_timed(
        &mut self,
        fase: &str,
        perfil: &mut Option<crate::perfil::StepProfile>,
        mut f: impl FnMut(&mut dyn WorldExtension<G>, &mut World<G>),
    ) {
        let Some(p) = perfil else {
            self.run_extensions(f);
            return;
        };
        let n = self.extensions.len();
        for i in 0..n {
            if i >= self.extensions.len() {
                break;
            }
            let mut ext = std::mem::replace(&mut self.extensions[i], Box::new(Vaga));
            let t = std::time::Instant::now();
            f(ext.as_mut(), self);
            p.add(
                &format!("{fase}:{}", ext.name()),
                t.elapsed().as_secs_f64() * 1000.0,
            );
            self.extensions[i] = ext;
        }
    }

    /// Como [`Self::run_extensions`], parando no primeiro erro.
    fn run_extensions_result(
        &mut self,
        mut f: impl FnMut(&mut dyn WorldExtension<G>, &mut World<G>) -> WorldResult<()>,
    ) -> WorldResult<()> {
        let n = self.extensions.len();
        for i in 0..n {
            if i >= self.extensions.len() {
                break;
            }
            let mut ext = std::mem::replace(&mut self.extensions[i], Box::new(Vaga));
            let r = f(ext.as_mut(), self);
            self.extensions[i] = ext;
            r?;
        }
        Ok(())
    }

    /// Como [`Self::run_extensions`], parando na primeira extensão que devolve `Some`.
    fn first_extension<R>(
        &mut self,
        mut f: impl FnMut(&mut dyn WorldExtension<G>, &mut World<G>) -> Option<R>,
    ) -> Option<R> {
        let n = self.extensions.len();
        for i in 0..n {
            if i >= self.extensions.len() {
                break;
            }
            let mut ext = std::mem::replace(&mut self.extensions[i], Box::new(Vaga));
            let r = f(ext.as_mut(), self);
            self.extensions[i] = ext;
            if r.is_some() {
                return r;
            }
        }
        None
    }

    /// As extensões completam o quadro que está sendo publicado.
    pub(crate) fn publicar_extensoes(&self, quadro: &mut crate::quadro::QuadroMundo) {
        for e in &self.extensions {
            e.publicar(self, quadro);
        }
    }

    fn load_extension_blobs(&mut self, blobs: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
        let mut avisos = Vec::new();
        for e in self.extensions.iter_mut() {
            let nome = e.name().to_string();
            if nome.is_empty() {
                continue;
            }
            match blobs.get(&nome) {
                Some(b) => {
                    if let Err(m) = e.load_state(b) {
                        avisos.push(format!("extensão '{nome}': {m}"));
                    }
                }
                None => avisos.push(format!("snapshot sem estado da extensão '{nome}'")),
            }
        }
        avisos
    }

    // -----------------------------------------------------------------------------------------
    // Entidades
    // -----------------------------------------------------------------------------------------

    /// Reserva um `BodyId` novo (entidades com partículas e corpos articulados).
    pub fn alloc_body(&mut self) -> BodyId {
        let b = BodyId(self.proximo_corpo);
        self.proximo_corpo += 1;
        b
    }

    /// Próximo `BodyId` que [`World::alloc_body`] vai devolver (sem reservar).
    pub fn peek_body(&self) -> BodyId {
        BodyId(self.proximo_corpo)
    }

    /// Avança o contador de corpos até `proximo` (corpos criados fora do mundo, como os da
    /// população dos níveis de detalhe, que reservam ids em lote).
    pub fn reserve_bodies_until(&mut self, proximo: u32) {
        self.proximo_corpo = self.proximo_corpo.max(proximo);
    }

    /// Refaz a lista de partículas de cada entidade com corpo pelo `BodyId` (depois que os
    /// níveis de detalhe tiraram e devolveram partículas ao `Sim` com índices novos).
    /// Entidades de material solto sem corpo (água gerada) deixam de listar partículas.
    pub fn refresh_entity_particles(&mut self) {
        let mut por_corpo: BTreeMap<BodyId, Vec<u32>> = BTreeMap::new();
        let p = &self.sim.particles;
        for i in p.alive() {
            let b = p.body[i as usize];
            if b.is_some() {
                por_corpo.entry(b).or_default().push(i);
            }
        }
        for e in self.entities.values_mut() {
            if e.corpo.is_some() {
                e.particulas = por_corpo.get(&e.corpo).cloned().unwrap_or_default();
            } else {
                // material solto sem corpo (água, chuva): os índices antigos não valem mais
                e.particulas.clear();
            }
        }
    }

    /// Pede a reconstrução de uma entidade no fim do passo corrente (assets recarregados,
    /// geradores alterados). Ids repetidos contam uma vez.
    pub fn request_rebuild(&mut self, id: &str) {
        self.reconstruir.insert(id.to_string());
    }

    /// Reconstrói já uma entidade a partir da definição viva: tira partículas, colisores e
    /// filhos e constrói de novo (props de jogo e o estado vivo são mantidos).
    pub fn rebuild_entity(&mut self, id: &str) -> WorldResult<()> {
        self.rebuild_inner(id)?;
        self.pendentes
            .push(WorldEvent::new("scene.entity_rebuilt", id, id));
        Ok(())
    }

    /// Constrói agora uma entidade adormecida (ver [`WorldExtension::defer_entities`]): a mesma
    /// construção da montagem do mundo (com `no_chao`, assentada no chão de agora; pinturas
    /// aplicadas às partículas novas), mantendo props, ações correntes e o grupo.
    pub fn build_deferred(&mut self, id: &str) -> WorldResult<()> {
        let acoes = self.acoes.get(id).cloned();
        self.rebuild_inner(id)?;
        if let Some(a) = acoes {
            self.acoes.insert(id.to_string(), a);
        }
        Ok(())
    }

    /// Manda gerar a forma de uma entidade adormecida fora do passo. [`World::build_deferred`] usa
    /// o resultado; sem ele (ou se a definição mudar), gera na hora com o mesmo resultado.
    pub(crate) fn preparar_entidade(&mut self, id: &str) {
        let Some(def) = self.defs.get(id).cloned() else {
            return;
        };
        let g = self.gerador_de_forma(&def);
        self.preparos.insert(
            id.to_string(),
            Preparo {
                def,
                pinturas: self.pinturas(),
                forma: crate::tarefa::Tarefa::nova(g),
            },
        );
    }

    fn pinturas(&self) -> Vec<SceneEntity> {
        self.defs
            .values()
            .filter(|d| matches!(d.kind, EntityKind::PinturaMaterial { .. }))
            .cloned()
            .collect()
    }

    pub(crate) fn gerador_de_forma(
        &self,
        def: &SceneEntity,
    ) -> impl FnOnce() -> Option<FormaPronta> + Send + 'static {
        let config = self.sim.config.clone();
        let registro = self.materiais.clone();
        let raiz = self.raiz.clone();
        let compostos = self
            .materials_extension()
            .map(|m| m.composites().clone())
            .unwrap_or_default();
        let (d, pinturas) = (def.clone(), self.pinturas());
        move || {
            build::gerar_forma(
                config,
                &registro,
                raiz.as_deref(),
                &compostos,
                &d,
                &pinturas,
            )
        }
    }

    /// A forma de `e`: a que foi pedida, se a definição é exatamente a mesma, ou gerada agora com o
    /// mesmo resultado. `None` na montagem do mundo e para o que não tem forma separável.
    pub(crate) fn tomar_forma(&mut self, e: &SceneEntity) -> Option<FormaPronta> {
        let pedido = self.preparos.remove(&e.id);
        // na montagem do mundo, só a construção, que nasce assentada; as pinturas da cena vêm depois
        if self.sim.config.dim != sim_core::Dim::D3
            || !build::forma_separavel(e)
            || !(self.em_jogo || crate::assento::assenta(e))
        {
            return None;
        }
        if let Some(p) = pedido
            && p.def.kind == e.kind
            && p.def.transform == e.transform
            && p.pinturas == self.pinturas()
        {
            return p.forma.tomar()?;
        }
        self.gerador_de_forma(e)()
    }

    /// Dá destino a um objeto com forma recém-construído: os níveis de detalhe, se foram eles que
    /// pediram; o `Sim`, agora (devolve os índices); ou o `Sim` em fatias, se passa do teto.
    pub(crate) fn receber_conjunto(&mut self, set: PreservedSet) -> Option<Vec<u32>> {
        if let Some(g) = &mut self.conjuntos_guardados {
            g.push(set);
            return None;
        }
        if self.em_jogo && self.teto_entrada > 0 && set.len() > self.teto_entrada as usize {
            self.enfileirar_entrada(set, true);
            return None;
        }
        let ids = set.restore(&mut self.sim, &self.materiais);
        self.continuar_repouso(&ids);
        Some(ids)
    }

    /// Esquece as formas em geração (os materiais mudaram).
    pub(crate) fn descartar_preparos(&mut self) {
        self.preparos.clear();
    }

    /// Registra uma entidade sem construí-la (adormecida): entra nas entidades vivas e nas
    /// definições com a transformação (assentada no chão com `no_chao`, como na construção),
    /// sem partículas, colisores, corpo nem filhos.
    fn spawn_dormant(&mut self, mut e: SceneEntity, grupo: Option<String>) {
        if e.tags.iter().any(|t| t == TAG_NO_CHAO) {
            let t = e.transform.translation;
            if let Some(h) = self.ground_height(t.x, t.z) {
                e.transform.translation.y += h;
            }
        }
        let viva = LiveEntity {
            id: e.id.clone(),
            nome: e.nome.clone(),
            tipo: e.kind_name().to_string(),
            tags: e.tags.clone(),
            transform: e.transform,
            corpo: BodyId::NONE,
            particulas: Vec::new(),
            colisores: Vec::new(),
            grupo,
            filhos: Vec::new(),
            vivo: true,
            props: ValueMap::new(),
        };
        self.entities.insert(e.id.clone(), viva);
        self.defs.insert(e.id.clone(), e);
    }

    fn rebuild_inner(&mut self, id: &str) -> WorldResult<()> {
        let Some(def) = self.defs.get(id).cloned() else {
            return Err(WorldError::Mundo(format!(
                "entidade '{id}' não está no mundo"
            )));
        };
        let (grupo, props, vivo) = self
            .entities
            .get(id)
            .map(|e| (e.grupo.clone(), e.props.clone(), e.vivo))
            .unwrap_or((None, ValueMap::new(), true));
        self.despawn_entity(id);
        // A definição viva de uma entidade `no_chao` já tem a altura assentada: a construção de novo
        // não a assenta outra vez.
        self.ja_assentada = (!matches!(def.kind, EntityKind::Prefab { .. })
            && def.tags.iter().any(|t| t == TAG_NO_CHAO))
        .then(|| id.to_string());
        let r = self.construir_de_novo(id, def, grupo);
        self.ja_assentada = None;
        r?;
        if let Some(e) = self.entities.get_mut(id) {
            e.props = props;
            e.vivo = vivo;
        }
        Ok(())
    }

    fn construir_de_novo(
        &mut self,
        id: &str,
        def: SceneEntity,
        grupo: Option<String>,
    ) -> WorldResult<()> {
        if grupo.is_none() && self.scene.entity(id).is_some() {
            self.spawn_top_level(def)?;
        } else {
            self.spawn_entity(def.clone(), grupo.clone())?;
            let novas = self.entity_particles(id);
            let pinturas: Vec<SceneEntity> = self
                .defs
                .values()
                .filter(|d| matches!(d.kind, EntityKind::PinturaMaterial { .. }))
                .cloned()
                .collect();
            for p in &pinturas {
                if !novas.is_empty() {
                    build::apply_painting(&mut self.sim, &self.materiais, p, Some(&novas));
                }
            }
            if let Some(g) = &grupo
                && let Some(pai) = self.entities.get_mut(g)
                && !pai.filhos.iter().any(|f| f == id)
            {
                pai.filhos.push(id.to_string());
            }
        }
        Ok(())
    }

    /// Reconstrói as entidades pedidas por [`World::request_rebuild`]. Devolve os ids.
    pub fn process_rebuilds(&mut self) -> Vec<String> {
        let ids: Vec<String> = std::mem::take(&mut self.reconstruir).into_iter().collect();
        let mut feitos = Vec::new();
        for id in ids {
            match self.rebuild_entity(&id) {
                Ok(()) => feitos.push(id),
                Err(e) => self.diagnosticos.push(Diagnostic::aviso(
                    "mundo",
                    (0, 0),
                    "reconstrucao",
                    format!("'{id}': {e}"),
                )),
            }
        }
        feitos
    }

    /// Entidade viva.
    pub fn entity(&self, id: &str) -> Option<&LiveEntity> {
        self.entities.get(id)
    }

    /// Entidade viva, mutável (props de jogo, vivo).
    pub fn entity_mut(&mut self, id: &str) -> Option<&mut LiveEntity> {
        self.entities.get_mut(id)
    }

    /// Partículas vivas de uma entidade (de um grupo: de todos os filhos).
    pub fn entity_particles(&self, id: &str) -> Vec<u32> {
        let Some(e) = self.entities.get(id) else {
            return Vec::new();
        };
        let mut out = e.particulas.clone();
        for f in &e.filhos {
            out.extend(self.entity_particles(f));
        }
        out
    }

    /// Centro de massa aproximado (média das posições) de uma entidade com partículas, ou a
    /// posição da transformação.
    pub fn entity_position(&self, id: &str) -> Option<Vec3> {
        let e = self.entities.get(id)?;
        let ps = self.entity_particles(id);
        if ps.is_empty() {
            return Some(e.transform.translation);
        }
        Some(
            ps.iter()
                .map(|&i| self.sim.particles.pos[i as usize])
                .sum::<Vec3>()
                / ps.len() as f32,
        )
    }

    /// Id de material pelo nome.
    pub fn material_id(&self, nome: &str) -> sim_core::MaterialId {
        self.materiais.id(nome)
    }

    /// Altura do que está embaixo de (x, z): o primeiro acerto de um raio vertical vindo de
    /// cima (partículas ou colisores), ou `None`. Como o raio fino passa entre as esferas de uma
    /// rede de partículas (num chão de partículas de raio `r` e espaçamento `2r`, a diagonal entre
    /// quatro centros fica a `r·√2` deles), o topo das partículas com o centro a até ~`r·√2` da
    /// coluna também conta como chão.
    pub fn ground_height(&self, x: f32, z: f32) -> Option<f32> {
        self.chao_na_coluna(x, z, BodyId::NONE, &BTreeSet::new())
    }

    /// Chão na coluna vertical (x, z) sem as partículas do corpo `corpo` nem as de `ignorar`
    /// (ver [`World::ground_height`]).
    fn chao_na_coluna(
        &self,
        x: f32,
        z: f32,
        corpo: BodyId,
        ignorar: &BTreeSet<u32>,
    ) -> Option<f32> {
        let (topo, fundo) = self
            .sim
            .config
            .bounds
            .map_or((1000.0, -1000.0), |b| (b.max.y, b.min.y));
        let p = &self.sim.particles;
        // raio fino (colisores e partículas), seguindo por baixo das partículas ignoradas
        let mut y = topo + 0.5;
        let mut chao: Option<f32> = None;
        for _ in 0..64 {
            let alcance = y - (fundo - 0.5);
            if alcance <= 0.0 {
                break;
            }
            let Some(h) = self
                .sim
                .raycast_ignoring(Vec3::new(x, y, z), -Vec3::Y, alcance, corpo)
            else {
                break;
            };
            match h.target {
                sim_core::RayTarget::Particle(i) if ignorar.contains(&i) => {
                    y = p.pos[i as usize].y - p.radius[i as usize] - 1e-3;
                }
                _ => {
                    chao = Some(h.point.y);
                    break;
                }
            }
        }
        // partículas perto da coluna (as frestas da rede que o raio fino atravessa)
        for i in p.alive() {
            let k = i as usize;
            if p.flags[k].contains(sim_core::ParticleFlags::NO_COLLIDE)
                || (corpo.is_some() && p.body[k] == corpo)
                || ignorar.contains(&i)
            {
                continue;
            }
            let (c, r) = (p.pos[k], p.radius[k]);
            let d2 = (c.x - x) * (c.x - x) + (c.z - z) * (c.z - z);
            let alto = c.y + r;
            // r·√2 com 5% de folga (a fresta exata da rede fica bem na borda)
            if d2 <= 2.2 * r * r && alto <= topo + 0.5 && chao.is_none_or(|h| alto > h) {
                chao = Some(alto);
            }
        }
        chao
    }

    /// Como [`World::ground_height`], sem contar a própria entidade `id` (partículas, filhos e
    /// colisores): o chão embaixo dela, para assentar um movimento ao vivo de uma entidade
    /// `no_chao` cuja posição nova se sobrepõe à atual. Os colisores dela saem da lista só
    /// durante a consulta e voltam na mesma ordem.
    pub fn ground_height_excluding(&mut self, x: f32, z: f32, id: &str) -> Option<f32> {
        let mut ids = vec![id.to_string()];
        let mut k = 0;
        while k < ids.len() {
            if let Some(e) = self.entities.get(&ids[k]) {
                ids.extend(e.filhos.iter().cloned());
            }
            k += 1;
        }
        let corpo = self.entities.get(id).map_or(BodyId::NONE, |e| e.corpo);
        let proprias: BTreeSet<u32> = self.entity_particles(id).into_iter().collect();
        let mut tirados: Vec<(usize, StaticCollider)> = Vec::new();
        for i in &ids {
            let Some(e) = self.entities.get(i) else {
                continue;
            };
            for c in &e.colisores {
                if let Some(k) = self.sim.colliders.iter().position(|x| x == c) {
                    tirados.push((k, self.sim.colliders.remove(k)));
                }
            }
        }
        let chao = self.chao_na_coluna(x, z, corpo, &proprias);
        for (k, c) in tirados.into_iter().rev() {
            self.sim.colliders.insert(k, c);
        }
        chao
    }

    /// Transformação viva de uma entidade da cena: com a etiqueta `no_chao`, a altura da
    /// transformação autoral é um deslocamento sobre o chão embaixo da posição nova (como na
    /// montagem do mundo). Usada quando uma operação de cena move uma entidade que já existe
    /// (mover, desfazer, refazer, replays).
    fn live_transform(&mut self, id: &str, def: &SceneEntity) -> Transform {
        let mut t = def.transform;
        // a instância de prefab não se assenta; as entidades de dentro, sim
        if matches!(def.kind, EntityKind::Prefab { .. }) {
            return t;
        }
        if def.tags.iter().any(|x| x == TAG_NO_CHAO)
            && let Some(h) = self.ground_height_excluding(t.translation.x, t.translation.z, id)
        {
            t.translation.y += h;
        }
        t
    }

    fn spawn_entity(&mut self, mut e: SceneEntity, grupo: Option<String>) -> WorldResult<()> {
        if e.tags.iter().any(|t| t == TAG_NO_CHAO)
            && self.ja_assentada.as_deref() != Some(e.id.as_str())
        {
            let t = e.transform.translation;
            if let Some(h) = self.ground_height(t.x, t.z) {
                e.transform.translation.y += h;
            }
        }
        let tratado = self.first_extension(|ext, w| ext.build_entity_full(w, &e));
        let mut built = match tratado {
            Some(r) => r?,
            None => {
                let corpo = if matches!(
                    e.kind,
                    EntityKind::Gerador { .. } | EntityKind::Sdf { .. } | EntityKind::Asset { .. }
                ) {
                    BodyId(self.proximo_corpo)
                } else {
                    BodyId::NONE
                };
                let mut ctx = build::BuildContext::new(
                    &mut self.sim,
                    &self.materiais,
                    self.raiz.as_deref(),
                    corpo,
                );
                let b = build::build_entity(&mut ctx, &e)?;
                if b.corpo.is_some() {
                    self.proximo_corpo += 1;
                }
                b
            }
        };
        if let Some(a) = &built.aviso {
            self.diagnosticos.push(Diagnostic::aviso(
                "mundo",
                (0, 0),
                "construcao",
                format!("'{}': {a}", e.id),
            ));
        }
        let corpo = if built.corpo.is_some() {
            built.corpo
        } else {
            built
                .particulas
                .first()
                .map_or(BodyId::NONE, |&i| self.sim.particles.body[i as usize])
        };
        self.sim.colliders.extend(built.colisores.iter().cloned());
        let filhos_extras = std::mem::take(&mut built.filhos);
        let viva = LiveEntity {
            id: e.id.clone(),
            nome: e.nome.clone(),
            tipo: e.kind_name().to_string(),
            tags: e.tags.clone(),
            transform: e.transform,
            corpo,
            particulas: built.particulas,
            colisores: built.colisores,
            grupo,
            filhos: Vec::new(),
            vivo: true,
            props: ValueMap::new(),
        };
        let id = e.id.clone();
        self.entities.insert(id.clone(), viva);
        self.defs.insert(id.clone(), e);
        for f in filhos_extras {
            let fid = f.id.clone();
            if self.entities.contains_key(&fid) {
                continue;
            }
            self.spawn_entity(f, Some(id.clone()))?;
            if let Some(pai) = self.entities.get_mut(&id) {
                pai.filhos.push(fid);
            }
        }
        Ok(())
    }

    /// Coloca uma entidade de topo (expande prefab) com pinturas aplicadas às partículas novas.
    fn spawn_top_level(&mut self, e: SceneEntity) -> WorldResult<()> {
        if matches!(e.kind, EntityKind::Prefab { .. }) {
            let exp = self.prefabs.expand(&e, &self.scene)?;
            let mut grupos: BTreeSet<String> = exp.grupos.keys().cloned().collect();
            grupos.insert(e.id.clone());
            let folhas: Vec<String> = exp.entidades.iter().map(|x| x.id.clone()).collect();
            for x in exp.entidades {
                let dono = parent_group(&x.id, &grupos);
                self.spawn_entity(x, dono)?;
            }
            for g in &grupos {
                let inst = if *g == e.id {
                    Some(&e)
                } else {
                    exp.instancias.get(g)
                };
                self.entities.insert(
                    g.clone(),
                    LiveEntity {
                        id: g.clone(),
                        nome: inst.map(|i| i.nome.clone()).unwrap_or_default(),
                        tipo: "prefab".into(),
                        tags: inst.map(|i| i.tags.clone()).unwrap_or_default(),
                        transform: inst.map(|i| i.transform).unwrap_or_default(),
                        corpo: BodyId::NONE,
                        particulas: Vec::new(),
                        colisores: Vec::new(),
                        grupo: parent_group(g, &grupos),
                        filhos: direct_children(g, &folhas, &grupos),
                        vivo: true,
                        props: ValueMap::new(),
                    },
                );
                if let Some(i) = inst {
                    self.defs.insert(g.clone(), i.clone());
                }
            }
            self.game.merge(exp.game);
        } else {
            self.spawn_entity(e.clone(), None)?;
        }
        let novas = self.entity_particles(&e.id);
        let pinturas: Vec<SceneEntity> = self
            .defs
            .values()
            .filter(|d| matches!(d.kind, EntityKind::PinturaMaterial { .. }))
            .cloned()
            .collect();
        for p in &pinturas {
            if p.id == e.id {
                build::apply_painting(&mut self.sim, &self.materiais, p, None);
            } else if !novas.is_empty() {
                build::apply_painting(&mut self.sim, &self.materiais, p, Some(&novas));
            }
        }
        Ok(())
    }

    /// Tira uma entidade (e os filhos) do mundo: partículas, colisores, definição.
    pub fn despawn_entity(&mut self, id: &str) {
        // ainda entrando no `Sim`: sozinho, sai da fila; ligado a outros corpos, entra e sai
        if let Some(corpo) = self
            .entities
            .get(id)
            .map(|e| e.corpo)
            .filter(|c| c.is_some())
        {
            self.recolher_entradas(|e| e.corpos() == [corpo]);
            self.concluir_entrada_de(corpo);
        }
        let Some(e) = self.entities.remove(id) else {
            return;
        };
        self.defs.remove(id);
        for f in &e.filhos {
            self.despawn_entity(f);
        }
        for &i in &e.particulas {
            if self.sim.particles.is_alive(i) && self.sim.particles.body[i as usize] == e.corpo {
                self.sim.despawn_particle(i);
            }
        }
        for c in &e.colisores {
            if let Some(k) = self.sim.colliders.iter().position(|x| x == c) {
                self.sim.colliders.remove(k);
            }
        }
        self.acoes.remove(id);
    }

    /// Move uma entidade (e os filhos) para uma transformação nova: partículas são levadas
    /// rigidamente (mantêm velocidade relativa e estado); colisores são refeitos. O
    /// deslocamento parte da pose viva ([`World::live_pose`]): um corpo articulado vai de onde
    /// a física o deixou (não de onde nasceu) para `nova`. Uma entidade com partículas e
    /// `no_chao` é reassentada: a altura pedida dá lugar à do chão embaixo da posição nova
    /// mais a folga que ela tem agora sobre o chão (continua apoiada).
    #[track_caller]
    pub fn move_entity(&mut self, id: &str, nova: Transform) -> WorldResult<()> {
        self.move_entity_with(id, nova, true)
    }

    #[track_caller]
    fn move_entity_with(
        &mut self,
        id: &str,
        mut nova: Transform,
        reassentar: bool,
    ) -> WorldResult<()> {
        self.quem_move = Some(std::panic::Location::caller());
        let Some(e) = self.entities.get(id).cloned() else {
            return Err(WorldError::Mundo(format!(
                "entidade '{id}' não está no mundo"
            )));
        };
        self.concluir_entradas_de(id);
        let e = self.entities.get(id).cloned().unwrap_or(e);
        let atual = self.live_pose(id).unwrap_or(e.transform);
        // quem não tem partículas mas ocupa lugar (modelo, sprite) também fica sobre o chão;
        // marcadores, câmeras e luzes vão para onde foram mandados
        let assenta = !e.particulas.is_empty()
            || matches!(
                self.defs.get(id).map(|d| &d.kind),
                Some(EntityKind::Modelo(_) | EntityKind::Sprite(_))
            );
        if reassentar && assenta && e.tags.iter().any(|t| t == TAG_NO_CHAO) {
            let (a, n) = (atual.translation, nova.translation);
            if let Some(h0) = self.ground_height_excluding(a.x, a.z, id)
                && let Some(h1) = self.ground_height_excluding(n.x, n.z, id)
            {
                nova.translation.y = h1 + (a.y - h0).max(0.0);
            }
        }
        let delta = nova.matrix() * atual.matrix().inverse();
        let ids = self.entity_particles(id);
        self.acordar_em_volta(&ids);
        self.apply_delta(id, &delta, nova)?;
        self.acordar_em_volta(&ids);
        Ok(())
    }

    /// Termina as entradas da entidade e das filhas (vão ser mexidas).
    fn concluir_entradas_de(&mut self, id: &str) {
        if self.entradas.is_empty() {
            return;
        }
        let Some((corpo, filhos)) = self.entities.get(id).map(|e| (e.corpo, e.filhos.clone()))
        else {
            return;
        };
        self.concluir_entrada_de(corpo);
        for f in filhos {
            self.concluir_entradas_de(&f);
        }
    }

    /// Acorda as partículas dadas e o que encosta nelas: uma edição é um evento, e quem estava
    /// apoiado no que se mexeu precisa sentir.
    fn acordar_em_volta(&mut self, ids: &[u32]) {
        let p = &self.sim.particles;
        let mut caixa = sim_core::Aabb::EMPTY;
        let mut r = 0.0f32;
        for &i in ids.iter().filter(|&&i| p.is_alive(i)) {
            caixa.grow(p.pos[i as usize]);
            r = r.max(p.radius[i as usize]);
        }
        if caixa.min.x > caixa.max.x {
            return;
        }
        let folga = Vec3::splat(3.0 * r);
        self.sim
            .acordar_regiao(sim_core::Aabb::new(caixa.min - folga, caixa.max + folga));
    }

    /// Entidades `no_chao` de uma instância de prefab que se moveu inteira: cada uma volta a ficar
    /// sobre o chão de onde caiu, como na montagem do mundo.
    fn reassentar_filhos(&mut self, inst: &SceneEntity) -> WorldResult<()> {
        let filhos: Vec<SceneEntity> = self
            .prefabs
            .expand(inst, &self.scene)?
            .entidades
            .into_iter()
            .filter(|x| x.tags.iter().any(|t| t == TAG_NO_CHAO))
            .collect();
        for f in &filhos {
            if self.entities.contains_key(&f.id) {
                let destino = self.live_transform(&f.id, f);
                self.move_entity_with(&f.id, destino, false)?;
            }
        }
        Ok(())
    }

    /// Pose viva de uma entidade: a transformação que leva o espaço local dela até onde ela
    /// está agora. Corpo articulado com as partículas no `Sim` principal: o referencial atual
    /// do osso raiz levado à origem do corpo (andou, caiu ou foi empurrado desde o spawn, e a
    /// transformação guardada é a do spawn ou do último movimento). As outras entidades: a
    /// transformação guardada.
    pub fn live_pose(&self, id: &str) -> Option<Transform> {
        let e = self.entities.get(id)?;
        if let Some(r) = self
            .extension::<crate::ext::corpos::BodiesExtension>()
            .and_then(|b| b.body(id))
            && r.ativo
            && r.instancia.root < r.instancia.bones.len()
            && r.instancia.bones[r.instancia.root].frame_count() > 0
        {
            let inst = &r.instancia;
            let n = self.sim.particles.len() as u32;
            let raiz = &inst.bones[inst.root];
            if raiz.particles.iter().all(|&i| i < n) {
                let f = inst.bone_frame(&self.sim, inst.root);
                let origem = f.to_world(raiz, Vec3::ZERO);
                if origem.is_finite() && f.rotation.is_finite() {
                    return Some(Transform {
                        translation: origem,
                        rotation: f.rotation,
                        scale: e.transform.scale,
                    });
                }
            }
        }
        Some(e.transform)
    }

    fn apply_delta(&mut self, id: &str, delta: &Mat4, nova: Transform) -> WorldResult<()> {
        let Some(e) = self.entities.get(id).cloned() else {
            return Ok(());
        };
        for f in &e.filhos {
            let tf = self.live_pose(f).unwrap_or_default();
            let (s, r, t) = (*delta * tf.matrix()).to_scale_rotation_translation();
            // só andar não muda o tamanho: o arredondamento da conta mandava refazer a peça, que perdia a velocidade
            let s = if s.abs_diff_eq(tf.scale, 1e-5 * tf.scale.abs().max_element()) {
                tf.scale
            } else {
                s
            };
            self.apply_delta(
                f,
                delta,
                Transform {
                    translation: t,
                    rotation: r,
                    scale: s,
                },
            )?;
        }
        let atual = self.live_pose(id).unwrap_or(e.transform);
        let rot = nova.rotation * atual.rotation.conjugate();
        for &i in &e.particulas {
            let k = i as usize;
            if !self.sim.particles.is_alive(i) {
                continue;
            }
            let local = inverse_apply(&atual, self.sim.particles.pos[k]);
            let p = nova.apply(local);
            self.sim.particles.pos[k] = p;
            self.sim.particles.prev[k] = p;
            self.sim.particles.vel[k] = rot * self.sim.particles.vel[k];
            self.sim.particles.flags[k].insert(sim_core::ParticleFlags::POSTA);
        }
        if !e.colisores.is_empty()
            && let Some(mut def) = self.defs.get(id).cloned()
        {
            for c in &e.colisores {
                if let Some(k) = self.sim.colliders.iter().position(|x| x == c) {
                    self.sim.colliders.remove(k);
                }
            }
            def.transform = nova;
            let mut ctx = build::BuildContext::new(
                &mut self.sim,
                &self.materiais,
                self.raiz.as_deref(),
                BodyId::NONE,
            );
            ctx.so_colisores = true;
            let b = build::build_entity(&mut ctx, &def)?;
            self.sim.colliders.extend(b.colisores.iter().cloned());
            if let Some(viva) = self.entities.get_mut(id) {
                viva.colisores = b.colisores;
            }
            self.defs.insert(id.to_string(), def);
        } else if let Some(d) = self.defs.get_mut(id) {
            d.transform = nova;
        }
        if let Some(viva) = self.entities.get_mut(id) {
            viva.transform = nova;
        }
        if let Some(q) = self.quem_move {
            self.movidas.insert(id.to_string(), q);
        }
        Ok(())
    }

    fn sync_sources(&mut self) {
        let fontes: SourceList = self
            .defs
            .values()
            .filter_map(|d| match &d.kind {
                EntityKind::Fonte(f) => Some((d.id.clone(), f.clone(), d.transform)),
                _ => None,
            })
            .collect();
        self.climate.set_sources(&fontes, &self.materiais);
    }

    fn sync_scene_level(&mut self) {
        self.scene.sim.apply_to(&mut self.sim.config);
        let a = self.scene.ambiente.clone();
        if a.grade_clima.celula != self.climate.config.celula
            || a.grade_clima.area != self.climate.config.area
        {
            self.climate = Climate::new(
                &a,
                self.scene.sim.bounds,
                self.scene.dim,
                self.scene.sim.plane_z,
                self.scene.seed,
                &self.clock,
                &self.materiais,
            );
        } else {
            self.climate.set_ambiente(&a);
        }
        self.clock.aceleracao = a.aceleracao_tempo;
        self.clock.latitude = a.latitude;
        if self.cameras.ativa != self.scene.camera_ativa {
            self.cameras.ativa = self.scene.camera_ativa.clone();
            self.cameras.desde_s = self.sim.time;
        }
    }

    /// Biblioteca de prefabs do mundo (para invalidar, inserir prefabs em memória ou listar).
    pub fn prefab_library(&mut self) -> &mut PrefabLibrary<G> {
        &mut self.prefabs
    }

    /// Herança viva no mundo em execução: reexpande as instâncias de prefab da cena e reconstrói
    /// só as que mudaram (o original foi editado). Devolve os ids reconstruídos.
    pub fn refresh_prefabs(&mut self) -> WorldResult<Vec<String>> {
        let instancias: Vec<SceneEntity> = self
            .scene
            .entidades
            .iter()
            .filter(|e| matches!(e.kind, EntityKind::Prefab { .. }))
            .cloned()
            .collect();
        let mut mudadas = Vec::new();
        for inst in instancias {
            let exp = self.prefabs.expand(&inst, &self.scene)?;
            let prefixo = format!("{}{ID_SEPARATOR}", inst.id);
            let atuais: BTreeMap<&String, &SceneEntity> = self
                .defs
                .range(prefixo.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefixo))
                .filter(|(_, d)| !matches!(d.kind, EntityKind::Prefab { .. }))
                .collect();
            let iguais = atuais.len() == exp.entidades.len()
                && exp.entidades.iter().all(|x| atuais.get(&x.id) == Some(&x));
            if !iguais {
                self.despawn_entity(&inst.id);
                self.spawn_top_level(inst.clone())?;
                mudadas.push(inst.id);
            }
        }
        if !mudadas.is_empty() {
            self.game = resolve_scene(&self.scene, &mut self.prefabs)?.game;
            self.sync_sources();
            let lista = Value::List(mudadas.iter().map(|s| Value::Text(s.clone())).collect());
            self.pendentes
                .push(WorldEvent::new("scene.prefabs_refreshed", "cena", "").with("ids", lista));
        }
        Ok(mudadas)
    }

    /// Aplica uma operação de cena no mundo em execução (compositor ao vivo, replays, jogo):
    /// muda a cena viva e reconstrói só as entidades afetadas.
    pub fn apply_scene_op(&mut self, op: &SceneOp) -> WorldResult<OpOutcome> {
        let dt_cena_antes = self.scene.sim.dt;
        let dt_atual = self.sim.config.dt;
        let antes: BTreeMap<String, SceneEntity> = self
            .scene
            .entidades
            .iter()
            .map(|e| (e.id.clone(), e.clone()))
            .collect();
        let out = apply_op(&mut self.scene, op)?;
        let mut vistos = BTreeSet::new();
        for id in &out.ids {
            if !vistos.insert(id.clone()) {
                continue;
            }
            let depois = self.scene.entity(id).cloned();
            match (antes.get(id), depois) {
                (Some(_), None) => self.despawn_entity(id),
                (None, Some(d)) => self.spawn_top_level(d)?,
                (Some(a), Some(d)) if *a != d => {
                    let mut a_mesma = a.clone();
                    a_mesma.transform = d.transform;
                    if a_mesma == d && self.entities.contains_key(id) {
                        // a altura já vem assentada pela definição (deslocamento sobre o chão)
                        let destino = self.live_transform(id, &d);
                        self.move_entity_with(id, destino, false)?;
                        if matches!(d.kind, EntityKind::Prefab { .. }) {
                            self.reassentar_filhos(&d)?;
                        }
                    } else {
                        self.despawn_entity(id);
                        self.spawn_top_level(d)?;
                    }
                }
                _ => {}
            }
        }
        if out.nivel_cena {
            self.sync_scene_level();
            // passo trocado pelo governador de ritmo continua valendo (a menos que a operação
            // tenha mudado o passo da própria cena)
            if self.scene.sim.dt == dt_cena_antes && dt_atual != dt_cena_antes {
                self.set_step_dt(dt_atual);
            }
        }
        if out.jogo
            || out.ids.iter().any(|id| {
                antes
                    .get(id)
                    .is_some_and(|e| matches!(e.kind, EntityKind::Prefab { .. }))
            })
        {
            self.game = resolve_scene(&self.scene, &mut self.prefabs)?.game;
        }
        self.sync_sources();
        let mut ev =
            WorldEvent::new("scene.op", "cena", "").with("descricao", out.descricao.clone());
        ev.dados.insert(
            "ids".into(),
            Value::List(out.ids.iter().map(|s| Value::Text(s.clone())).collect()),
        );
        self.pendentes.push(ev);
        Ok(out)
    }

    // -----------------------------------------------------------------------------------------
    // Passo, entradas, eventos
    // -----------------------------------------------------------------------------------------

    /// Emite um evento (vai para o passo corrente ou o próximo).
    pub fn emit(&mut self, evento: WorldEvent) {
        self.pendentes.push(evento);
    }

    /// Define (ou apaga, com `None`) uma variável de jogo e emite `var.changed`.
    pub fn set_var(&mut self, nome: &str, valor: Option<Value>) -> Option<Value> {
        let antes = match &valor {
            Some(v) => self.vars.set(nome, v.clone()),
            None => self.vars.remove(nome),
        };
        if antes != valor {
            let mut ev = WorldEvent::new("var.changed", nome, "");
            if let Some(a) = &antes {
                ev.dados.insert("antes".into(), a.clone());
            }
            if let Some(d) = &valor {
                ev.dados.insert("depois".into(), d.clone());
            }
            self.pendentes.push(ev);
        }
        antes
    }

    /// Aplica uma entrada (ação, músculos, operação de cena, evento de jogo, variável) e a
    /// repassa às extensões.
    pub fn apply_input(&mut self, entrada: &InputEvent) -> WorldResult<()> {
        let passo = self.sim.step_index;
        match entrada {
            InputEvent::Acao {
                entidade,
                acao,
                valor,
                eixo,
                params,
            } => {
                self.acoes.entry(entidade.clone()).or_default().insert(
                    acao.clone(),
                    ActionState {
                        valor: *valor,
                        eixo: *eixo,
                        params: params.clone(),
                        passo,
                    },
                );
                self.pendentes.push(
                    WorldEvent::new("input.action", entidade, entidade)
                        .with("acao", acao.as_str())
                        .with("valor", *valor),
                );
            }
            InputEvent::Musculos {
                entidade,
                ativacoes,
            } => {
                let corpo = self
                    .entities
                    .get(entidade)
                    .map(|e| e.corpo)
                    .ok_or_else(|| {
                        WorldError::Mundo(format!("entidade '{entidade}' não existe"))
                    })?;
                if !corpo.is_some() {
                    return Err(WorldError::Mundo(format!("'{entidade}' não tem corpo")));
                }
                let musculos = self
                    .sim
                    .constraints
                    .muscle
                    .iter_mut()
                    .filter(|m| m.body == corpo);
                for (m, a) in musculos.zip(ativacoes) {
                    m.activation = a.clamp(0.0, 1.0);
                }
            }
            InputEvent::Cena { op_json } => {
                let op = SceneOp::from_json(op_json)?;
                self.apply_scene_op(&op)?;
            }
            InputEvent::Jogo {
                tipo,
                origem,
                alvo,
                dados,
            } => {
                let tipo = if tipo.contains('.') {
                    tipo.clone()
                } else {
                    format!("game.{tipo}")
                };
                let mut ev = WorldEvent::new(&tipo, origem, alvo);
                ev.dados = dados.clone();
                self.pendentes.push(ev);
            }
            InputEvent::Variavel { nome, valor } => {
                self.set_var(nome, valor.clone());
            }
            InputEvent::Sistema { dt_ms } => {
                let antes = self.sim.config.dt;
                let dt = self.set_step_dt(dt_ms / 1000.0);
                if dt != antes {
                    self.pendentes.push(
                        WorldEvent::new("world.step_dt", "mundo", "")
                            .with("dt_ms", dt * 1000.0)
                            .with("antes_ms", antes * 1000.0)
                            .with("subpassos", self.sim.config.substeps as i64),
                    );
                }
            }
        }
        self.first_extension(|e, w| e.on_input(w, entrada).then_some(()));
        Ok(())
    }

    /// Avança um passo. Devolve os eventos do passo.
    pub fn step(&mut self) -> &[WorldEvent] {
        crate::perfil::marcar("início");
        let mut perfil = self.perfil.take();
        let mut t = std::time::Instant::now();
        let passo = self.sim.step_index;
        self.avancar_entradas();
        let nascentes: Vec<Vec3> = self.climate.nascentes.iter().map(|n| n.pos).collect();
        let longe = (self.lod_extension()).map_or_else(Vec::new, |l| l.liquido_perto(&nascentes));
        self.climate.step_com(&mut self.sim, &self.clock, &longe);
        if let Some(p) = &mut perfil {
            p.lap(&mut t, "clima");
        }
        self.run_extensions_timed("before_step", &mut perfil, |e, w| e.before_step(w));
        self.run_extensions_timed("antes_da_fisica", &mut perfil, |e, w| e.antes_da_fisica(w));
        match &mut perfil {
            Some(p) => {
                let mut ultimo: Option<(sim_core::StepPhase, std::time::Instant)> = None;
                self.sim.step_observed(&mut |fase| {
                    let agora = std::time::Instant::now();
                    if let Some((f, t0)) = ultimo {
                        p.add(&format!("sim:{f:?}"), (agora - t0).as_secs_f64() * 1000.0);
                    }
                    ultimo = Some((fase, agora));
                });
            }
            None => self.sim.step(),
        }
        crate::perfil::marcar("física");
        self.passo_fisica = self.sim.posicoes_gpu(self.sim.step_index).map(|p| p.passo);
        if self.passo_fisica.is_some() {
            self.pos_fisica.clone_from(&self.sim.particles.pos);
        }
        self.run_extensions_timed("depois_da_fisica", &mut perfil, |e, w| {
            e.depois_da_fisica(w)
        });
        self.clock.advance(self.sim.config.dt as f64);
        self.run_extensions_timed("on_step", &mut perfil, |e, w| e.on_step(w));
        crate::perfil::marcar("regras");
        t = std::time::Instant::now();
        if !self.reconstruir.is_empty() {
            self.process_rebuilds();
        }
        if let Some(p) = &mut perfil {
            p.lap(&mut t, "reconstrucoes");
        }

        let tempo = self.sim.time;
        let mut eventos = Vec::with_capacity(
            self.climate.eventos.len() + self.sim.events.len() + self.pendentes.len(),
        );
        for c in &self.climate.eventos {
            let mut ev = WorldEvent::new(c.kind(), c.source(), "");
            match c {
                crate::climate::ClimateEvent::ChuvaComecou { pos, .. }
                | crate::climate::ClimateEvent::ChuvaParou { pos, .. } => {
                    ev.dados.insert("pos".into(), Value::Vec3(*pos));
                }
                crate::climate::ClimateEvent::Ignicao {
                    pos, particulas, ..
                } => {
                    ev.dados.insert("pos".into(), Value::Vec3(*pos));
                    ev.dados
                        .insert("particulas".into(), Value::Int(*particulas as i64));
                }
            }
            eventos.push(ev);
        }
        for s in &self.sim.events {
            let mut ev = WorldEvent::new(s.kind(), "sim", "");
            ev.dados.insert("pos".into(), Value::Vec3(s.pos()));
            if let sim_core::SimEvent::Splash {
                speed, material, ..
            } = s
            {
                let nome = self.materiais.name(*material);
                ev = ev.with("velocidade", *speed).with("material", nome);
            }
            ev.fisica = Some(s.clone());
            eventos.push(ev);
        }
        for a in &self.sim.avisos {
            eventos.push(
                WorldEvent::new(sim_core::AvisoMotor::EVENTO, "sim", "")
                    .with("de", format!("{:?}", a.de).to_lowercase().as_str())
                    .with("para", format!("{:?}", a.para).to_lowercase().as_str())
                    .with("causa", a.causa.as_str()),
            );
        }
        eventos.append(&mut self.pendentes);
        for e in &mut eventos {
            e.passo = passo;
            e.tempo_s = tempo;
        }
        if let Some(p) = &mut perfil {
            p.lap(&mut t, "eventos");
        }
        self.prune_particles();
        if let Some(p) = &mut perfil {
            p.lap(&mut t, "limpeza");
        }
        self.run_extensions_timed("on_events", &mut perfil, |e, w| e.on_events(w, &eventos));
        t = std::time::Instant::now();
        self.log.push(passo, &eventos);
        self.events = eventos;
        if let Some(p) = &mut perfil {
            p.lap(&mut t, "registro");
        }
        if !self.pedidos_snapshot.is_empty() || !self.pedidos_restauracao.is_empty() {
            let eventos = std::mem::take(&mut self.events);
            self.process_requests();
            self.events = eventos;
            if let Some(p) = &mut perfil {
                p.lap(&mut t, "pedidos");
            }
        }
        if let Some(mut p) = perfil {
            p.passos += 1;
            self.perfil = Some(p);
        }
        &self.events
    }

    /// Troca o passo da simulação agora (`dt_s`, preso a 2..100 ms) e ajusta os subpassos pela
    /// política de [`crate::ritmo`]; devolve o passo aplicado. Para ficar no replay, use a
    /// entrada [`InputEvent::Sistema`] (que chama isto).
    pub fn set_step_dt(&mut self, dt_s: f32) -> f32 {
        let dt = crate::ritmo::clamp_dt_s(dt_s);
        self.sim.config.dt = dt;
        self.sim.config.substeps = self.substeps_for_dt(dt);
        dt
    }

    /// Subpassos que a política de ritmo usa para o passo `dt_s` (a partir da configuração da
    /// cena). O que um corpo articulado pede a mais vale só na ilha dele
    /// ([`crate::ext::corpos::body_substeps`]).
    pub fn substeps_for_dt(&self, dt_s: f32) -> u32 {
        crate::ritmo::substeps_for(dt_s, self.scene.sim.dt, self.scene.sim.substeps)
    }

    /// Passo atual da simulação, ms.
    pub fn step_dt_ms(&self) -> f32 {
        self.sim.config.dt * 1000.0
    }

    /// Liga ou desliga a medição do custo por fase de [`World::step`] (zera ao ligar).
    pub fn set_profiling(&mut self, ligado: bool) {
        self.perfil = ligado.then(crate::perfil::StepProfile::new);
    }

    /// Medição por fase dos passos desde que foi ligada.
    pub fn profile(&self) -> Option<&crate::perfil::StepProfile> {
        self.perfil.as_ref()
    }

    /// Soma ao perfil uma fase do passo que corre fora do mundo (os scripts). Sem medição ligada, nada.
    pub fn somar_fase(&mut self, fase: &str, ms: f64) {
        if let Some(p) = &mut self.perfil {
            p.add(fase, ms);
        }
    }

    /// Zera a medição (continua ligada).
    pub fn reset_profile(&mut self) {
        if let Some(p) = &mut self.perfil {
            p.reset();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Snapshots e restaurações pedidos de dentro dos ganchos (checkpoints, respawn)
    // -----------------------------------------------------------------------------------------

    /// Pede um snapshot completo com nome (todas as extensões: corpos, níveis de detalhe,
    /// materiais, jogo), tirado no fim do passo corrente, fora do laço das extensões, e
    /// guardado em memória ([`World::named_snapshot`]). Serve de dentro de um gancho.
    pub fn request_snapshot(&mut self, nome: &str) {
        self.pedidos_snapshot.push(nome.to_string());
    }

    /// Pede a restauração de um snapshot nomeado em memória no fim do passo corrente.
    pub fn request_restore(&mut self, nome: &str) {
        self.pedidos_restauracao
            .push(RestoreRequest::Nome(nome.to_string()));
    }

    /// Pede a restauração de um snapshot dado no fim do passo corrente.
    pub fn request_restore_snapshot(&mut self, snap: Snapshot) {
        self.pedidos_restauracao
            .push(RestoreRequest::Snapshot(Box::new(snap)));
    }

    /// Tira agora um snapshot e o guarda em memória com o nome (fora de ganchos). Aqui só se
    /// copia o estado; hash e texto da cena saem numa tarefa.
    pub fn store_snapshot(&mut self, nome: &str) -> WorldResult<()> {
        let c = self.capturar_com(nome, false);
        self.checkpoints
            .insert(nome.to_string(), Checkpoint::nova(c));
        self.pendentes
            .push(WorldEvent::new("world.snapshot_taken", "mundo", nome).with("nome", nome));
        Ok(())
    }

    /// Snapshot nomeado em memória.
    pub fn named_snapshot(&self, nome: &str) -> Option<&Snapshot> {
        self.checkpoints.get(nome)?.snapshot()
    }

    /// Tira (remove e devolve) um snapshot nomeado da memória.
    pub fn take_snapshot_result(&mut self, nome: &str) -> Option<Snapshot> {
        self.checkpoints.remove(nome)?.snapshot().cloned()
    }

    /// Nomes dos snapshots em memória, em ordem.
    pub fn named_snapshot_names(&self) -> Vec<String> {
        self.checkpoints.keys().cloned().collect()
    }

    /// Apaga um snapshot nomeado da memória.
    pub fn remove_named_snapshot(&mut self, nome: &str) -> bool {
        self.checkpoints.remove(nome).is_some()
    }

    /// Processa agora os pedidos de snapshot e de restauração (o `step` chama no fim).
    /// Snapshots primeiro, depois restaurações (vale a última). Devolve o que foi feito.
    pub fn process_requests(&mut self) -> Vec<String> {
        let mut feitos = Vec::new();
        for nome in std::mem::take(&mut self.pedidos_snapshot) {
            match self.store_snapshot(&nome) {
                Ok(()) => feitos.push(format!("snapshot '{nome}'")),
                Err(e) => {
                    self.diagnosticos.push(Diagnostic::aviso(
                        "mundo",
                        (0, 0),
                        "snapshot",
                        format!("'{nome}': {e}"),
                    ));
                    self.pendentes.push(
                        WorldEvent::new("world.snapshot_failed", "mundo", &nome)
                            .with("erro", e.to_string()),
                    );
                }
            }
        }
        let pedidos = std::mem::take(&mut self.pedidos_restauracao);
        if let Some(p) = pedidos.into_iter().last() {
            let (nome, snap) = match p {
                RestoreRequest::Nome(n) => {
                    let s = self.named_snapshot(&n).cloned();
                    (n, s)
                }
                RestoreRequest::Snapshot(s) => (s.cabecalho.nome.clone(), Some(*s)),
            };
            match snap {
                Some(s) => match self.restore(&s) {
                    Ok(_) => feitos.push(format!("restaurado '{nome}'")),
                    Err(e) => self.pendentes.push(
                        WorldEvent::new("world.restore_failed", "mundo", &nome)
                            .with("erro", e.to_string()),
                    ),
                },
                None => self.pendentes.push(
                    WorldEvent::new("world.restore_failed", "mundo", &nome)
                        .with("erro", format!("snapshot '{nome}' não existe")),
                ),
            }
        }
        feitos
    }

    /// Avança `n` passos.
    pub fn step_n(&mut self, n: u32) {
        for _ in 0..n {
            self.step();
        }
    }

    /// Tira do mapa de cada entidade as partículas que morreram ou mudaram de dono.
    fn prune_particles(&mut self) {
        let p = &self.sim.particles;
        for e in self.entities.values_mut() {
            if e.particulas.is_empty() {
                continue;
            }
            let corpo = e.corpo;
            e.particulas.retain(|&i| {
                p.is_alive(i) && (corpo == BodyId::NONE || p.body[i as usize] == corpo)
            });
        }
    }

    /// Avança o tempo do mundo sem física (eras): clima e extensões (agregado do `sim-lod`).
    pub fn fast_forward(&mut self, dt_mundo: f64) {
        self.fast_forward_stepped(dt_mundo, 3600.0);
    }

    /// Como [`World::fast_forward`], com o passo máximo do clima escolhido (s do mundo; as eras
    /// usam passos de horas para atravessar décadas rápido).
    pub fn fast_forward_stepped(&mut self, dt_mundo: f64, passo_clima_s: f64) {
        self.climate
            .fast_forward_with_step(dt_mundo, passo_clima_s, &mut self.clock);
        self.run_extensions(|e, w| e.on_fast_forward(w, dt_mundo));
        self.pendentes
            .push(WorldEvent::new("world.fast_forward", "mundo", "").with("segundos", dt_mundo));
    }

    /// Avança anos do mundo (eras) com as opções padrão de [`crate::eras::EraOptions`]: clima,
    /// mundo agregado e amostragens periódicas no nível ativo. Sem linha do tempo (para gravar
    /// snapshots por era use [`World::fast_forward_era`]).
    pub fn fast_forward_years(&mut self, anos: f64) -> crate::eras::EraReport {
        let opts = crate::eras::EraOptions::years(anos);
        match self.fast_forward_era(&opts, None) {
            Ok(r) => r,
            Err(e) => {
                self.diagnosticos
                    .push(Diagnostic::aviso("mundo", (0, 0), "eras", e.to_string()));
                crate::eras::EraReport::default()
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Câmeras e consultas
    // -----------------------------------------------------------------------------------------

    /// Câmera viva pelo id.
    pub fn camera(&self, id: &str) -> Option<&CameraDef> {
        match &self.defs.get(id)?.kind {
            EntityKind::Camera(c) => Some(c),
            _ => None,
        }
    }

    /// Câmeras vivas, em ordem de id.
    pub fn camera_list(&self) -> Vec<&CameraDef> {
        self.defs
            .values()
            .filter_map(|d| match &d.kind {
                EntityKind::Camera(c) => Some(c),
                _ => None,
            })
            .collect()
    }

    /// Câmera ativa.
    pub fn active_camera(&self) -> Option<&CameraDef> {
        self.cameras.ativa.as_deref().and_then(|id| self.camera(id))
    }

    /// Troca a câmera ativa no jogo (não mexe na cena autoral).
    pub fn set_active_camera(
        &mut self,
        id: Option<&str>,
        transicao: CameraTransition,
    ) -> WorldResult<()> {
        if let Some(id) = id
            && self.camera(id).is_none()
        {
            return Err(WorldError::Mundo(format!("câmera '{id}' não existe")));
        }
        self.cameras = CameraState {
            ativa: id.map(str::to_string),
            transicao,
            desde_s: self.sim.time,
        };
        Ok(())
    }

    /// Clima num ponto.
    pub fn climate_at(&self, p: Vec3) -> ClimateSample {
        self.climate.sample(p)
    }

    // -----------------------------------------------------------------------------------------
    // Estado: hash, snapshot, restauração
    // -----------------------------------------------------------------------------------------

    /// Hash do estado do mundo (simulação, variáveis, relógio, clima, ações e extensões).
    pub fn state_hash(&self) -> u64 {
        juntar_hash(
            &PartesDoHash {
                sim: &self.sim,
                vars: &self.vars,
                clock: &self.clock,
                climate: &self.climate,
                acoes: &self.acoes,
                entidades: self.entities.len(),
                checkpoints: &self.checkpoints,
                entradas: &self.entradas,
            },
            self.extensions
                .iter()
                .filter(|e| !e.name().is_empty())
                .filter_map(|e| Some((e.name(), e.state_hash()?))),
        )
    }

    /// Hash blake3 da cena autoral (identifica a cena num replay).
    pub fn scene_hash(&self) -> WorldResult<[u8; 32]> {
        self.scene.content_hash()
    }

    /// Fotografia completa do estado (com os snapshots nomeados em memória).
    pub fn snapshot(&self, nome: &str) -> WorldResult<Snapshot> {
        self.snapshot_inner(nome, true)
    }

    /// Cópia do estado, sem calcular hash, texto nem compressão: é o que cabe dentro de um passo.
    /// [`Captura::finalizar`] faz o resto em qualquer thread.
    pub fn capturar(&self, nome: &str) -> Captura<G> {
        self.capturar_com(nome, true)
    }

    fn capturar_com(&self, nome: &str, com_checkpoints: bool) -> Captura<G> {
        Captura {
            nome: nome.to_string(),
            scene: self.scene.clone(),
            cena_caminho: self.cena_caminho.clone(),
            game: self.game.clone(),
            sim: self.sim.clone(),
            materiais: self.materiais.clone(),
            vars: self.vars.clone(),
            clock: self.clock.clone(),
            climate: self.climate.clone(),
            entities: self.entities.clone(),
            defs: self.defs.clone(),
            cameras: self.cameras.clone(),
            acoes: self.acoes.clone(),
            proximo_corpo: self.proximo_corpo,
            checkpoints: self.checkpoints.clone(),
            entradas: self.entradas.clone(),
            com_checkpoints,
            extensoes: self
                .extensions
                .iter()
                .filter(|e| !e.name().is_empty())
                .map(|e| (e.name().to_string(), e.capturar()))
                .collect(),
        }
    }

    fn snapshot_inner(&self, nome: &str, com_checkpoints: bool) -> WorldResult<Snapshot> {
        self.capturar_com(nome, com_checkpoints).finalizar()
    }

    /// Volta ao estado de um snapshot (a cena autoral também volta). Devolve avisos de
    /// extensões sem estado no snapshot.
    pub fn restore(&mut self, snap: &Snapshot) -> WorldResult<Vec<String>> {
        let d = &snap.dados;
        self.scene = crate::format::from_ron_str(&d.cena_ron, "snapshot:cena")?;
        self.game = crate::format::from_ron_str(&d.game_ron, "snapshot:jogo")?;
        self.cena_caminho = d.cena_caminho.clone();
        self.sim = d.sim.clone();
        // sem a extensão de materiais, os que já estavam no mundo são os do projeto
        let do_projeto = self
            .materials_extension()
            .map_or(&self.materiais, |x| x.library().registry())
            .clone();
        self.materiais = d.materiais.clone();
        self.vars = d.vars.clone();
        self.clock = d.relogio.clone();
        self.climate = d.clima.clone();
        self.entities = d.entidades.clone();
        self.defs = d.defs.clone();
        self.cameras = d.cameras.clone();
        self.acoes = d.acoes.clone();
        self.proximo_corpo = d.proximo_corpo;
        self.events.clear();
        self.pendentes.clear();
        self.reconstruir.clear();
        self.preparos.clear();
        self.passo_fisica = None;
        if let Some(b) = d.extensoes.get(CHECKPOINTS_BLOB) {
            self.checkpoints = decode_checkpoints(b)?;
        }
        self.entradas = decode_entradas(&d.extensoes)?;
        repor_marcas(&mut self.materiais, &d.extensoes, &do_projeto)?;
        let avisos = self.load_extension_blobs(&d.extensoes);
        self.run_extensions(|e, w| e.on_restore(w));
        self.pendentes.push(
            WorldEvent::new("world.restored", "mundo", "")
                .with("snapshot", snap.cabecalho.nome.as_str())
                .with("passo", snap.cabecalho.passo as i64),
        );
        Ok(avisos)
    }

    /// Hash curto (16 dígitos hexadecimais) do estado, para logs.
    pub fn state_hash_hex(&self) -> String {
        format!("{:016x}", self.state_hash())
    }
}

/// Partes do mundo que entram no hash.
pub(crate) struct PartesDoHash<'a> {
    pub(crate) sim: &'a Sim,
    pub(crate) vars: &'a Vars,
    pub(crate) clock: &'a WorldClock,
    pub(crate) climate: &'a Climate,
    pub(crate) acoes: &'a BTreeMap<String, BTreeMap<String, ActionState>>,
    pub(crate) entidades: usize,
    pub(crate) checkpoints: &'a BTreeMap<String, Checkpoint>,
    pub(crate) entradas: &'a [Entrada],
}

/// Hash do mundo a partir das partes e do hash de cada extensão, em ordem de instalação.
pub(crate) fn juntar_hash<'a>(
    p: &PartesDoHash<'_>,
    extensoes: impl Iterator<Item = (&'a str, u64)>,
) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(&p.sim.state_hash().to_le_bytes());
    h.update(&p.vars.state_hash().to_le_bytes());
    h.update(&p.clock.tempo_s.to_bits().to_le_bytes());
    h.update(&p.climate.state_hash().to_le_bytes());
    h.update(&postcard::to_allocvec(p.acoes).unwrap_or_default());
    h.update(&(p.entidades as u64).to_le_bytes());
    for (nome, c) in p.checkpoints {
        h.update(nome.as_bytes());
        if let Some(s) = c.snapshot() {
            h.update(&s.cabecalho.hash_estado.to_le_bytes());
        }
    }
    if !p.entradas.is_empty() {
        h.update(&postcard::to_allocvec(p.entradas).unwrap_or_default());
    }
    for (nome, x) in extensoes {
        h.update(nome.as_bytes());
        h.update(&x.to_le_bytes());
    }
    let b = h.finalize();
    let b = b.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Snapshots nomeados → bytes (cada um como `.evsnap` de compressão rápida).
pub(crate) fn encode_checkpoints(m: &BTreeMap<String, Checkpoint>) -> WorldResult<Vec<u8>> {
    let mut v: Vec<(&str, &[u8])> = Vec::with_capacity(m.len());
    for (k, c) in m {
        v.push((k, c.bytes()?));
    }
    postcard::to_allocvec(&v).map_err(|e| WorldError::Formato(e.to_string()))
}

/// Bytes → snapshots nomeados.
fn decode_checkpoints(b: &[u8]) -> WorldResult<BTreeMap<String, Checkpoint>> {
    let v: Vec<(String, Vec<u8>)> =
        postcard::from_bytes(b).map_err(|e| WorldError::Formato(e.to_string()))?;
    let mut m = BTreeMap::new();
    for (k, bytes) in v {
        m.insert(k, Checkpoint::pronto(Snapshot::from_bytes(&bytes)?));
    }
    Ok(m)
}
