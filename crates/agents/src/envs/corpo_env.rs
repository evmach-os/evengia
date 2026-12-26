//! Ambientes de corpo sobre um `World` completo: [`Criatura`] (a cena de entrega da Fase 2,
//! criatura de quatro patas em terra que vira lama com a chuva) e [`Humano`] (o humano do MPFB
//! com os músculos do OpenSim, numa cena 2D de chão plano).
//!
//! - Observação e ação: [`CorpoAgente`] (sensores do corpo + relógio do CPG, opcionalmente visão e
//!   audição; ação por músculo ou modulação de CPG).
//! - Recompensa por passo: `peso_avanco × avanço do centro de massa na frente do corpo`
//!   `− peso_energia × média(excitação²) × dt − peso_lateral × |desvio lateral|`; queda (tronco
//!   tombado ou centro de massa baixo demais) termina o episódio com `− penalidade_queda`.
//! - Episódios: o mundo é montado uma vez, aquecido com o controlador de equilíbrio e
//!   fotografado; cada `reset` restaura esse snapshot (~1 ms), então todo episódio parte do mesmo
//!   estado (determinístico: mesma política, mesmo retorno). O `seed` só muda a fase inicial do
//!   CPG quando `fase_aleatoria` está ligada.
//! - Perfis: a cena como está (carne fina, o "perfil completo") ou com a carne mais espaçada
//!   (`espacamento_carne`, o "perfil de treino", ~3× mais rápido no sim-core atual).

use crate::corpo::{CorpoAgente, CorpoConfig, ModoAcao};
use crate::env::{ActionSpec, AgentEnv, EnvError, Info, ObservationSpec, StepOutcome};
use crate::envs::{EnvParams, ParamReader};
use crate::pool::EnvPool;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, Vec3};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use world::{BodyControl, EntityKind, Project, Scene, Snapshot, Value, World, WorldOptions};

/// Cena 2D do humano andando (gravada no projeto por [`preparar_projeto`]).
pub const CENA_HUMANO: &str = "cenas/humano_anda.scene.ron";
/// Cena da criatura na lama (do modelo de projeto).
pub const CENA_CRIATURA: &str = "cenas/criatura_lama.scene.ron";
const OSIM_CORPO: &str = include_str!("../../../../assets/samples/humano_corpo.osim");
const MHM_HUMANO: &str = include_str!("../../../../assets/samples/humano.mhm");

const CENA_HUMANO_RON: &str = r#"// Humano do MPFB (altura, massa e carne do humano.mhm) com os músculos do OpenSim
// (humano_corpo.osim: pelve, pernas e tronco do gait2392 2D, 14 músculos de Thelen), andando para +X
// (a frente do OpenSim) sobre chão plano. O modelo é sagital (sem abdução do quadril): o equilíbrio
// lateral vem da ajuda externa na orientação da pelve. Cena 3D: no modo 2D do `sim-core` a carne
// e as pernas (espaçadas em z) colapsam no plano. Cena do critério de pronto da v1.0 (crate
// `agents`, ambiente `humano`).
(
    version: 1,
    nome: "Humano anda",
    descricao: "Humano importado do MPFB com músculos do OpenSim, andando por controlador treinado.",
    dim: D3,
    seed: 5,
    sim: (
        dt: 0.016666668,
        substeps: 16,
        iterations: 3,
        gravity: (0.0, -9.81, 0.0),
        max_velocity: 60.0,
        thermal: false,
        bounds: Some((min: (-20.0, -4.0, -10.0), max: (80.0, 10.0, 10.0))),
        plane_z: 0.0,
        impact_threshold: 0.05,
    ),
    entidades: [
        (
            id: "chao",
            nome: "Chão",
            kind: Gerador(tipo: "plano", params: {"material": "terra"}),
        ),
        (
            id: "humano",
            nome: "Humano do MPFB com músculos do OpenSim",
            transform: (translation: (0.0, 0.03, 0.0)),
            tags: ["no_chao", "importante"],
            kind: Corpo(
                def: {"osim": "assets/amostras/humano_corpo.osim", "mhm": "assets/amostras/humano.mhm", "seed": 1},
                controlador: Some("equilibrio"),
            ),
        ),
    ],
)
"#;

fn trava_projeto() -> &'static Mutex<()> {
    static M: OnceLock<Mutex<()>> = OnceLock::new();
    M.get_or_init(|| Mutex::new(()))
}

/// Pasta padrão do projeto dos ambientes (pasta temporária do sistema).
pub fn projeto_padrao() -> PathBuf {
    std::env::temp_dir().join("evengia-agents").join("projeto")
}

/// Garante um projeto em `dir` (cria do modelo embutido da engine se não houver manifesto) com a
/// cena do humano e as amostras `humano_corpo.osim` e `humano.mhm` em `assets/amostras/`.
pub fn preparar_projeto(dir: &Path) -> Result<PathBuf, EnvError> {
    let _g = trava_projeto().lock().unwrap_or_else(|e| e.into_inner());
    let io = |e: std::io::Error| EnvError::Mundo(format!("projeto {}: {e}", dir.display()));
    if !dir.join("projeto.evengia.ron").is_file() {
        Project::create(dir, "Agentes").map_err(|e| EnvError::Mundo(e.to_string()))?;
    }
    let amostras = dir.join("assets").join("amostras");
    std::fs::create_dir_all(&amostras).map_err(io)?;
    for (nome, texto) in [
        ("humano_corpo.osim", OSIM_CORPO),
        ("humano.mhm", MHM_HUMANO),
    ] {
        let p = amostras.join(nome);
        if std::fs::read_to_string(&p).ok().as_deref() != Some(texto) {
            std::fs::write(&p, texto).map_err(io)?;
        }
    }
    let cena = dir.join(CENA_HUMANO);
    if std::fs::read_to_string(&cena).ok().as_deref() != Some(CENA_HUMANO_RON) {
        std::fs::create_dir_all(cena.parent().unwrap_or(dir)).map_err(io)?;
        std::fs::write(&cena, CENA_HUMANO_RON).map_err(io)?;
    }
    Ok(dir.to_path_buf())
}

/// Configuração de um ambiente de corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoEnvConfig {
    /// Nome registrado (`criatura`, `humano`).
    pub nome: String,
    /// Pasta do projeto (`None` = [`projeto_padrao`]).
    pub projeto: Option<PathBuf>,
    /// Cena, relativa ao projeto.
    pub cena: String,
    /// Entidade com o corpo.
    pub entidade: String,
    /// Espaçamento da carne do corpo (`None` = o da cena).
    pub espacamento_carne: Option<f32>,
    /// Definição do corpo no lugar da da cena (mapa de `BodyParams`, ou `BodyDef` com `bones`
    /// — ex.: `bodies::generate_from_genome` de um genoma das eras).
    pub def_corpo: Option<Value>,
    /// Observação e ação.
    pub corpo: CorpoConfig,
    /// Duração do episódio, s.
    pub segundos: f32,
    /// Passos com o controlador de equilíbrio antes do snapshot base.
    pub aquecimento: u32,
    /// Peso do avanço (por metro).
    pub peso_avanco: f32,
    /// Peso da energia.
    pub peso_energia: f32,
    /// Peso do desvio lateral (por metro).
    pub peso_lateral: f32,
    /// Penalidade da queda.
    pub penalidade_queda: f32,
    /// Bônus por passo vivo (sem cair).
    pub bonus_vivo: f32,
    /// Tronco tombado: componente vertical do "para cima" do tronco abaixo disto.
    pub queda_cima: f32,
    /// Centro de massa abaixo desta fração da sua altura inicial sobre a sola dos pés.
    pub queda_altura: f32,
    /// O `seed` sorteia a fase inicial do CPG.
    pub fase_aleatoria: bool,
    /// Solo dos terrenos da cena trocado por (espaçamento dos grãos, espessura da camada), m.
    /// Na cena da lama o solo é de grãos de 0,2 m numa camada de 0,4 m: a criatura de 0,5 m
    /// afunda entre os grãos até a barriga ("piscina de bolinhas"); `Some((0.1, 0.1))` dá um solo
    /// mais fino e raso com o mesmo número de partículas.
    #[serde(default)]
    pub solo: Option<(f32, f32)>,
}

impl Default for CorpoEnvConfig {
    fn default() -> Self {
        Self::criatura()
    }
}

impl CorpoEnvConfig {
    /// A criatura na lama (Fase 2): 15 s, correção residual sobre a marcha à mão (trote por
    /// cinemática inversa), com a ajuda que sobra no rolamento (0,25: as patas em dobradiça não
    /// corrigem o tombo de lado no trote).
    pub fn criatura() -> Self {
        Self {
            nome: "criatura".into(),
            projeto: None,
            cena: CENA_CRIATURA.into(),
            entidade: "criatura".into(),
            espacamento_carne: None,
            def_corpo: None,
            corpo: CorpoConfig {
                modo: ModoAcao::Residual,
                ajuda: 0.25,
                ..CorpoConfig::default()
            },
            segundos: 15.0,
            aquecimento: 30,
            peso_avanco: 10.0,
            peso_energia: 0.5,
            peso_lateral: 2.0,
            penalidade_queda: 5.0,
            bonus_vivo: 0.0,
            queda_cima: 0.3,
            queda_altura: 0.4,
            fase_aleatoria: false,
            solo: None,
        }
    }

    /// O humano do MPFB com músculos do OpenSim (critério da v1.0): 10 s, CPG, com ajuda externa
    /// (reduzida ao longo do treino pelo exemplo `humano_anda`). O modo residual sobre a marcha
    /// bípede à mão (`modo = 2`, ajuda só de lado) está em estágio alpha: com os músculos importados do
    /// OpenSim a pose de repouso não é alcançável pelo modelo λ (ver docs/IA-LOCOMOCAO.md) e o
    /// humano cai em ~1,6 s.
    pub fn humano() -> Self {
        Self {
            nome: "humano".into(),
            cena: CENA_HUMANO.into(),
            entidade: "humano".into(),
            corpo: CorpoConfig {
                modo: ModoAcao::Cpg,
                cpg: crate::corpo::CpgConfig {
                    frequencia: 0.9,
                    amp_quadril: 0.5,
                    vies_quadril: 0.2,
                    amp_joelho: 0.7,
                    vies_joelho: 0.2,
                    ..crate::corpo::CpgConfig::default()
                },
                ajuda: 1.0,
                frente: Some(Vec3::X),
                ..CorpoConfig::default()
            },
            segundos: 10.0,
            aquecimento: 30,
            peso_avanco: 10.0,
            peso_energia: 0.2,
            peso_lateral: 0.0,
            penalidade_queda: 10.0,
            bonus_vivo: 0.02,
            queda_cima: 0.5,
            queda_altura: 0.6,
            ..Self::criatura()
        }
    }

    /// Lê os parâmetros do registro sobre a base dada: `segundos`, `carne` (espaçamento),
    /// `modo` (0 = CPG, 1 = músculos, 2 = residual sobre a marcha à mão), `ajuda`, `visao` (1 liga
    /// 32×24), `audicao` (1 liga), `fase_aleatoria` (0/1).
    pub fn from_params(mut base: Self, p: &EnvParams) -> Result<Self, EnvError> {
        let mut r = ParamReader::new(p);
        r.positive("segundos", &mut base.segundos)?;
        let mut carne = 0.0f32;
        r.non_negative("carne", &mut carne)?;
        if carne > 0.0 {
            base.espacamento_carne = Some(carne);
        }
        let mut modo = 0.0f32;
        r.non_negative("modo", &mut modo)?;
        if modo >= 1.5 {
            base.corpo.modo = ModoAcao::Residual;
        } else if modo >= 0.5 {
            base.corpo.modo = ModoAcao::Musculos;
        }
        r.non_negative("ajuda", &mut base.corpo.ajuda)?;
        let mut visao = 0.0f32;
        r.non_negative("visao", &mut visao)?;
        if visao >= 0.5 {
            base.corpo.visao = Some(world::VisionConfig::default());
        }
        let mut audicao = 0.0f32;
        r.non_negative("audicao", &mut audicao)?;
        if audicao >= 0.5 {
            base.corpo.audicao = Some(world::HearingConfig::default());
        }
        let mut fase = 0.0f32;
        r.non_negative("fase_aleatoria", &mut fase)?;
        base.fase_aleatoria = fase >= 0.5;
        r.finish()?;
        Ok(base)
    }
}

/// Estado gravado por [`AgentEnv::save_state`].
#[derive(Serialize, Deserialize)]
struct EstadoEnv {
    mundo: Vec<u8>,
    corpo: crate::corpo::EstadoCorpo,
    passos: u32,
    inicio: [f32; 3],
    anterior: [f32; 3],
    energia: f32,
}

/// Ambiente de corpo sobre um `World` (ver o módulo).
pub struct CorpoEnv {
    config: CorpoEnvConfig,
    raiz: PathBuf,
    mundo: World,
    base: Arc<Snapshot>,
    agente: CorpoAgente,
    obs_spec: ObservationSpec,
    act_spec: ActionSpec,
    passos: u32,
    max_passos: u32,
    inicio: Vec3,
    anterior: Vec3,
    altura0: f32,
    energia: f32,
    ultimo_avanco: f32,
    caiu: bool,
}

/// A criatura na lama (Fase 2).
pub type Criatura = CorpoEnv;
/// O humano do MPFB com músculos do OpenSim (v1.0).
pub type Humano = CorpoEnv;

impl std::fmt::Debug for CorpoEnv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CorpoEnv")
            .field("nome", &self.config.nome)
            .field("passos", &self.passos)
            .finish()
    }
}

fn erro_mundo(e: impl std::fmt::Display) -> EnvError {
    EnvError::Mundo(e.to_string())
}

/// Troca o solo dos geradores de terreno da cena: espaçamento dos grãos e espessura das camadas.
fn trocar_solo(cena: &mut Scene, espacamento: f32, espessura: f32) {
    for e in &mut cena.entidades {
        let EntityKind::Gerador { tipo, params } = &mut e.kind else {
            continue;
        };
        let Some(params) = params.as_map_mut().filter(|_| tipo == "terreno") else {
            continue;
        };
        params.insert("espacamento_solo".into(), Value::Float(espacamento as f64));
        if let Some(Value::Map(p)) = params.get_mut("parametros")
            && let Some(Value::List(camadas)) = p.get_mut("camadas")
        {
            for c in camadas.iter_mut() {
                if let Some(m) = c.as_map_mut() {
                    m.insert("espessura".into(), Value::Float(espessura as f64));
                }
            }
        }
    }
}

/// Sobe o corpo da entidade até a superfície do solo de partículas em volta, se ele nasceu
/// enterrado. A etiqueta `no_chao` mede o chão com um raio fino, que passa entre os grãos do solo
/// granular (0,2 m na cena da lama) e acha a rocha embaixo: a criatura nascia com as patas e a
/// barriga dentro de 0,2 m de terra solta e não saía do lugar (o platô de ~0,2 m das versões
/// anteriores). Devolve quanto subiu, m.
pub fn assentar_no_solo(mundo: &mut World, entidade: &str) -> f32 {
    let Some(inst) = mundo
        .bodies_extension()
        .and_then(|b| b.body(entidade))
        .map(|r| r.instancia.clone())
    else {
        return 0.0;
    };
    let p = &mundo.sim.particles;
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut baixo = f32::INFINITY;
    for &i in &inst.particles {
        let k = i as usize;
        lo = lo.min(p.pos[k]);
        hi = hi.max(p.pos[k]);
        baixo = baixo.min(p.pos[k].y - p.radius[k]);
    }
    if !baixo.is_finite() {
        return 0.0;
    }
    // topo do solo (partículas de outros corpos ou soltas) embaixo da pegada do corpo
    let mut topo = f32::NEG_INFINITY;
    for i in p.alive() {
        let k = i as usize;
        if p.body[k] == inst.id || p.flags[k].contains(sim_core::ParticleFlags::NO_COLLIDE) {
            continue;
        }
        let x = p.pos[k];
        if x.x >= lo.x && x.x <= hi.x && x.z >= lo.z && x.z <= hi.z && x.y <= hi.y {
            topo = topo.max(x.y + p.radius[k]);
        }
    }
    let dy = topo + 0.01 - baixo;
    if !dy.is_finite() || dy <= 0.0 {
        return 0.0;
    }
    let p = &mut mundo.sim.particles;
    for &i in &inst.particles {
        let k = i as usize;
        p.pos[k].y += dy;
        p.prev[k].y += dy;
    }
    dy
}

impl CorpoEnv {
    /// Monta o mundo da cena, aquece com o equilíbrio e tira o snapshot base.
    pub fn new(config: CorpoEnvConfig) -> Result<Self, EnvError> {
        let raiz = preparar_projeto(&config.projeto.clone().unwrap_or_else(projeto_padrao))?;
        let mut cena: Scene = Scene::load(&raiz.join(&config.cena)).map_err(erro_mundo)?;
        if let Some((esp, espessura)) = config.solo {
            trocar_solo(&mut cena, esp, espessura);
        }
        for e in &mut cena.entidades {
            if e.id != config.entidade {
                continue;
            }
            if let EntityKind::Corpo { def, .. } = &mut e.kind {
                if let Some(novo) = &config.def_corpo {
                    let mut novo = novo.clone();
                    // mantém as chaves de spawn da cena (espécie, seed...) que o novo não tiver
                    if let (Some(m), Some(velho)) = (novo.as_map_mut(), def.as_map()) {
                        for k in ["especie", "seed", "carne", "importante"] {
                            if let Some(v) = velho.get(k)
                                && !m.contains_key(k)
                            {
                                m.insert(k.into(), v.clone());
                            }
                        }
                    }
                    *def = novo;
                }
                if let Some(esp) = config.espacamento_carne
                    && let Some(m) = def.as_map_mut()
                {
                    m.insert("espacamento_carne".into(), Value::Float(esp as f64));
                }
            }
        }
        let mut opts = WorldOptions::for_project(&raiz);
        opts.cena_caminho = Some(config.cena.clone());
        let mut mundo = World::from_scene(cena, opts).map_err(erro_mundo)?;
        assentar_no_solo(&mut mundo, &config.entidade);
        mundo.set_body_control(&config.entidade, BodyControl::Equilibrio);
        mundo.step_n(config.aquecimento);
        let base = Arc::new(mundo.snapshot("agents:base").map_err(erro_mundo)?);
        Self::with_world(config, raiz, mundo, base)
    }

    /// Outra instância a partir do snapshot base de uma existente (barato: ~6 ms).
    pub fn sibling(&self) -> Result<Self, EnvError> {
        Self::from_base(self.config.clone(), self.raiz.clone(), self.base.clone())
    }

    /// Instância reaberta de um snapshot base (ver [`CorpoEnv::base_snapshot`]).
    pub fn from_base(
        config: CorpoEnvConfig,
        raiz: PathBuf,
        base: Arc<Snapshot>,
    ) -> Result<Self, EnvError> {
        let mundo =
            World::from_snapshot(&base, WorldOptions::for_project(&raiz)).map_err(erro_mundo)?;
        Self::with_world(config, raiz, mundo, base)
    }

    /// Pool de `n` instâncias (a primeira monta a cena; as outras reabrem o snapshot base).
    pub fn pool(config: CorpoEnvConfig, n: usize) -> Result<EnvPool<CorpoEnv>, EnvError> {
        let primeira = Self::new(config)?;
        let (cfg, raiz, base) = (
            primeira.config.clone(),
            primeira.raiz.clone(),
            primeira.base.clone(),
        );
        let outras: Vec<Result<CorpoEnv, EnvError>> = (1..n.max(1))
            .into_par_iter()
            .map(|_| Self::from_base(cfg.clone(), raiz.clone(), base.clone()))
            .collect();
        let mut v = vec![primeira];
        for o in outras {
            v.push(o?);
        }
        Ok(EnvPool::new(v))
    }

    fn with_world(
        config: CorpoEnvConfig,
        raiz: PathBuf,
        mundo: World,
        base: Arc<Snapshot>,
    ) -> Result<Self, EnvError> {
        let agente =
            CorpoAgente::new(&mundo, &config.entidade, config.corpo.clone()).map_err(erro_mundo)?;
        let obs_spec = agente.observation_spec();
        let act_spec = agente.action_spec();
        let max_passos = (config.segundos / mundo.sim.config.dt).round().max(1.0) as u32;
        let com = agente.center_of_mass(&mundo);
        Ok(Self {
            config,
            raiz,
            mundo,
            base,
            agente,
            obs_spec,
            act_spec,
            passos: 0,
            max_passos,
            inicio: com,
            anterior: com,
            altura0: com.y,
            energia: 0.0,
            ultimo_avanco: 0.0,
            caiu: false,
        })
    }

    /// A configuração.
    pub fn config(&self) -> &CorpoEnvConfig {
        &self.config
    }

    /// Troca a ajuda externa (currículo: reduzida ao longo do treino).
    pub fn set_assist(&mut self, ajuda: f32) {
        self.config.corpo.ajuda = ajuda.max(0.0);
        self.agente.config.ajuda = ajuda.max(0.0);
    }

    /// Troca a duração do episódio, s.
    pub fn set_seconds(&mut self, segundos: f32) {
        self.config.segundos = segundos;
        self.max_passos = (segundos / self.mundo.sim.config.dt).round().max(1.0) as u32;
    }

    /// Pasta do projeto.
    pub fn project_dir(&self) -> &Path {
        &self.raiz
    }

    /// O mundo.
    pub fn world(&self) -> &World {
        &self.mundo
    }

    /// O mundo, para escrita (cuidado: o próximo `reset` restaura o snapshot base).
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.mundo
    }

    /// O agente do corpo.
    pub fn agent(&self) -> &CorpoAgente {
        &self.agente
    }

    /// O agente do corpo, para escrita (ex.: ajustar o controlador de marcha depois do `reset`).
    pub fn agent_mut(&mut self) -> &mut CorpoAgente {
        &mut self.agente
    }

    /// O snapshot base dos episódios.
    pub fn base_snapshot(&self) -> &Snapshot {
        &self.base
    }

    /// Passos por episódio.
    pub fn max_steps(&self) -> u32 {
        self.max_passos
    }

    /// Avanço do centro de massa desde o início do episódio, na frente do corpo, m.
    pub fn distance(&self) -> f32 {
        (self.agente.center_of_mass(&self.mundo) - self.inicio).dot(self.agente.forward())
    }

    /// Desvio lateral desde o início do episódio, m.
    pub fn lateral(&self) -> f32 {
        let f = self.agente.forward();
        let lado = Vec3::Y.cross(f).normalize_or_zero();
        (self.agente.center_of_mass(&self.mundo) - self.inicio).dot(lado)
    }

    /// Caiu neste episódio.
    pub fn fallen(&self) -> bool {
        self.caiu
    }

    /// Energia muscular acumulada no episódio (Σ média(excitação²) × dt).
    pub fn energy(&self) -> f32 {
        self.energia
    }

    /// Partículas vivas de um material.
    pub fn count_material(&self, nome: &str) -> usize {
        let id = self.mundo.material_id(nome);
        let p = &self.mundo.sim.particles;
        p.alive().filter(|&i| p.material[i as usize] == id).count()
    }

    /// Aplica a ação sem avançar (o `step_into` faz isto e depois `World::step`). Devolve o
    /// evento de entrada aplicado (para gravar replay).
    pub fn apply_action(&mut self, action: &[f32]) -> Result<world::InputEvent, EnvError> {
        self.agente.act(&mut self.mundo, action).map_err(erro_mundo)
    }

    /// Avança o mundo um passo (depois de [`CorpoEnv::apply_action`]) e calcula a recompensa.
    pub fn advance(&mut self, obs: &mut [f32]) -> StepOutcome {
        self.mundo.step();
        let dt = self.mundo.sim.config.dt;
        let com = self.agente.center_of_mass(&self.mundo);
        let f = self.agente.forward();
        let lado = Vec3::Y.cross(f).normalize_or_zero();
        let d = com - self.anterior;
        self.anterior = com;
        let avanco = d.dot(f);
        let lateral = d.dot(lado).abs();
        // energia: a excitação (força) de cada músculo; no modo residual a segunda metade é o
        // comando de postura
        let nm = self.agente.muscles();
        let ex = &self.agente.estado.excitacoes;
        let ex = &ex[..ex.len().min(nm)];
        let e = if ex.is_empty() {
            0.0
        } else {
            ex.iter().map(|x| x * x).sum::<f32>() / ex.len() as f32 * dt
        };
        self.energia += e;
        self.ultimo_avanco = avanco;
        let c = &self.config;
        let mut r =
            c.peso_avanco * avanco - c.peso_energia * e - c.peso_lateral * lateral + c.bonus_vivo;
        let cima = self.agente.trunk_up(&self.mundo).y;
        let caiu = !com.is_finite()
            || cima < c.queda_cima
            || com.y - self.inicio.y < -(1.0 - c.queda_altura) * self.altura0;
        if caiu {
            r -= c.penalidade_queda;
            self.caiu = true;
        }
        self.passos += 1;
        self.agente.observe(&self.mundo, obs);
        StepOutcome {
            reward: if r.is_finite() {
                r
            } else {
                -c.penalidade_queda
            },
            terminated: caiu,
            truncated: !caiu && self.passos >= self.max_passos,
        }
    }
}

impl AgentEnv for CorpoEnv {
    fn name(&self) -> &str {
        &self.config.nome
    }

    fn observation_spec(&self) -> &ObservationSpec {
        &self.obs_spec
    }

    fn action_spec(&self) -> &ActionSpec {
        &self.act_spec
    }

    fn reset_into(&mut self, seed: u64, obs: &mut [f32]) {
        if let Err(e) = self.mundo.restore(&self.base) {
            tracing::warn!("restauração do snapshot base falhou: {e}");
        }
        if let Err(e) = self.agente.refresh(&self.mundo) {
            tracing::warn!("{e}");
        }
        self.agente.reset();
        if self.config.fase_aleatoria {
            self.agente.estado.fase = DetRng::new(seed).next_f32();
        }
        let com = self.agente.center_of_mass(&self.mundo);
        self.inicio = com;
        self.anterior = com;
        let pe = self.agente.lowest_point(&self.mundo);
        self.altura0 = if pe.is_finite() {
            (com.y - pe).max(0.05)
        } else {
            0.3
        };
        self.passos = 0;
        self.energia = 0.0;
        self.ultimo_avanco = 0.0;
        self.caiu = false;
        self.agente.observe(&self.mundo, obs);
    }

    fn step_into(&mut self, action: &[f32], obs: &mut [f32]) -> StepOutcome {
        if let Err(e) = self.apply_action(action) {
            tracing::warn!("{e}");
        }
        self.advance(obs)
    }

    fn info(&self) -> Info {
        let mut i = Info::new();
        i.insert("distancia".into(), self.distance() as f64);
        i.insert("lateral".into(), self.lateral() as f64);
        i.insert("energia".into(), self.energia as f64);
        i.insert("avanco_passo".into(), self.ultimo_avanco as f64);
        i.insert("caiu".into(), self.caiu as u8 as f64);
        i.insert("passo".into(), self.passos as f64);
        i.insert("tempo".into(), self.mundo.sim.time);
        i
    }

    fn save_state(&self) -> Result<Vec<u8>, EnvError> {
        let snap = self.mundo.snapshot("agents:estado").map_err(erro_mundo)?;
        let e = EstadoEnv {
            mundo: snap.to_bytes().map_err(erro_mundo)?,
            corpo: self.agente.estado.clone(),
            passos: self.passos,
            inicio: self.inicio.to_array(),
            anterior: self.anterior.to_array(),
            energia: self.energia,
        };
        postcard::to_allocvec(&e).map_err(|e| EnvError::State(e.to_string()))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), EnvError> {
        let e: EstadoEnv =
            postcard::from_bytes(data).map_err(|e| EnvError::State(e.to_string()))?;
        let snap = Snapshot::from_bytes(&e.mundo).map_err(erro_mundo)?;
        self.mundo.restore(&snap).map_err(erro_mundo)?;
        self.agente.refresh(&self.mundo).map_err(erro_mundo)?;
        self.agente.estado = e.corpo;
        self.passos = e.passos;
        self.inicio = Vec3::from_array(e.inicio);
        self.anterior = Vec3::from_array(e.anterior);
        self.energia = e.energia;
        Ok(())
    }
}
