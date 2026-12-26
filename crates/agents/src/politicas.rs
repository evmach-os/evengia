//! Políticas treinadas executadas dentro da engine: "políticas treinadas exportadas em ONNX e
//! executadas dentro da engine no jogo final".
//!
//! [`PolicyExtension`] é uma extensão do mundo (`"politicas"`) que, a cada passo, lê os sensores
//! dos corpos controlados por IA, roda as políticas em lote (GPU com [`crate::gpu::BatchPolicy`]
//! quando há muitos corpos, senão CPU) e escreve as excitações dos músculos para o passo
//! seguinte — exatamente o laço do treino ([`crate::corpo::CorpoAgente`]: observação depois do
//! passo, ação aplicada antes do próximo).
//!
//! Quem é controlado:
//! - entidades da cena com `Corpo(..., controlador: Some("ia:<arquivo.onnx>"))` (caminho relativo
//!   ao projeto), descobertas ao montar o mundo; ou
//! - corpos acrescentados por código ([`PolicyExtension::control`]).
//!
//! O arquivo ONNX traz a configuração do agente (modo de ação, faixas do CPG, sentidos) nos
//! metadados (`evengia.corpo`, JSON), gravados por [`save_policy`].
//!
//! Determinismo: na mesma máquina, o mesmo mundo e as mesmas políticas dão o mesmo resultado
//! (a CPU é bit a bit; a GPU repete o mesmo shader na mesma ordem). O estado do CPG de cada corpo
//! vai no snapshot do mundo e no hash.

use crate::corpo::{CorpoAgente, CorpoConfig, EstadoCorpo};
use crate::onnx::{ExportOptions, OnnxError};
use crate::policy::{BatchScratch, Mlp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use world::{BodyControl, EntityKind, SceneGame, World, WorldExtension, WorldResult};

/// Nome da extensão (chave do blob no snapshot).
pub const NAME: &str = "politicas";
/// Chave dos metadados ONNX com a configuração do agente.
pub const META_CORPO: &str = "evengia.corpo";

/// Grava a política em ONNX com a configuração do agente nos metadados.
pub fn save_policy(path: &Path, mlp: &Mlp, config: &CorpoConfig) -> Result<(), OnnxError> {
    let mut opts = ExportOptions::default();
    let json = serde_json::to_string(config)
        .map_err(|e| OnnxError::Invalid(format!("configuração do agente: {e}")))?;
    opts.metadata.insert(META_CORPO.into(), json);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, crate::onnx::export_with(mlp, &opts))?;
    Ok(())
}

/// Lê uma política ONNX e a configuração do agente (padrão se o arquivo não tiver).
pub fn load_policy(path: &Path) -> Result<(Mlp, CorpoConfig), OnnxError> {
    let (mlp, meta) = crate::onnx::import_with_metadata(&std::fs::read(path)?)?;
    let config = match meta.get(META_CORPO) {
        Some(j) => serde_json::from_str(j)
            .map_err(|e| OnnxError::Invalid(format!("metadado {META_CORPO}: {e}")))?,
        None => CorpoConfig::default(),
    };
    Ok((mlp, config))
}

/// Fábrica de extensões para os executáveis (editor, runtime, `evengia`): uma
/// [`PolicyExtension`] nova, que descobre os corpos `ia:<arquivo.onnx>` da cena, em cada mundo
/// montado ou refeito. Com `G = game::GameRules` é o `api::ExtensionFactory` do
/// `api::EngineConfig` (a `api` não depende do `agents`: a composição é no executável).
#[allow(clippy::type_complexity)]
pub fn fabrica<G: SceneGame>()
-> std::sync::Arc<dyn Fn() -> Vec<Box<dyn WorldExtension<G>>> + Send + Sync> {
    std::sync::Arc::new(|| vec![Box::new(PolicyExtension::new()) as Box<dyn WorldExtension<G>>])
}

/// Resumo dos corpos controlados por política no mundo (`'arquivo.onnx' → corpo, ...`), para o
/// log e os painéis dos executáveis; `None` sem a extensão ou sem corpos de IA.
pub fn resumo<G: SceneGame>(world: &World<G>) -> Option<String> {
    let c = world.extension::<PolicyExtension>()?.controlled();
    if c.is_empty() {
        return None;
    }
    Some(
        c.iter()
            .map(|(arq, corpos)| format!("'{arq}' → {}", corpos.join(", ")))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

/// Onde as políticas rodam.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Inferencia {
    /// Sempre na CPU (bit a bit determinística entre execuções).
    Cpu,
    /// Na GPU (com recuo para a CPU se não houver).
    Gpu,
    /// GPU a partir de `limiar` corpos com a mesma política; CPU abaixo disso.
    #[default]
    Auto,
}

/// Política carregada e os corpos que ela controla.
struct Grupo {
    nome: String,
    mlp: Mlp,
    config: CorpoConfig,
    corpos: Vec<CorpoAgente>,
    spec: crate::env::ActionSpec,
    #[cfg(feature = "gpu")]
    gpu: Option<crate::gpu::BatchPolicy>,
    scratch: BatchScratch,
    obs: Vec<f32>,
    acoes: Vec<f32>,
}

/// Extensão que executa políticas ONNX nos corpos de IA (ver o módulo).
pub struct PolicyExtension {
    grupos: Vec<Grupo>,
    pendentes: Vec<(String, String, Mlp, CorpoConfig)>,
    inferencia: Inferencia,
    limiar: usize,
    estados_carregados: BTreeMap<String, EstadoCorpo>,
    descobrir: bool,
}

impl std::fmt::Debug for PolicyExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolicyExtension")
            .field(
                "grupos",
                &self
                    .grupos
                    .iter()
                    .map(|g| (g.nome.clone(), g.corpos.len()))
                    .collect::<Vec<_>>(),
            )
            .field("inferencia", &self.inferencia)
            .finish()
    }
}

impl Default for PolicyExtension {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyExtension {
    /// Extensão que descobre as entidades `ia:<arquivo.onnx>` ao montar o mundo.
    pub fn new() -> Self {
        Self {
            grupos: Vec::new(),
            pendentes: Vec::new(),
            inferencia: Inferencia::Auto,
            limiar: 256,
            estados_carregados: BTreeMap::new(),
            descobrir: true,
        }
    }

    /// Escolhe onde as políticas rodam (e o limiar do modo automático).
    pub fn with_inference(mut self, inferencia: Inferencia, limiar: usize) -> Self {
        self.inferencia = inferencia;
        self.limiar = limiar.max(1);
        self
    }

    /// Não procura entidades `ia:` na cena (só as dadas por [`PolicyExtension::control`]).
    pub fn without_discovery(mut self) -> Self {
        self.descobrir = false;
        self
    }

    /// Põe a entidade sob a política `nome` (aplicado no próximo passo do mundo).
    pub fn control(mut self, entidade: &str, nome: &str, mlp: Mlp, config: CorpoConfig) -> Self {
        self.pendentes
            .push((entidade.into(), nome.into(), mlp, config));
        self
    }

    /// Corpos controlados, por política.
    pub fn controlled(&self) -> Vec<(String, Vec<String>)> {
        self.grupos
            .iter()
            .map(|g| {
                (
                    g.nome.clone(),
                    g.corpos.iter().map(|c| c.entidade.clone()).collect(),
                )
            })
            .collect()
    }

    /// Onde cada política está rodando (texto para relatório).
    pub fn backends(&self) -> Vec<(String, String)> {
        self.grupos
            .iter()
            .map(|g| {
                #[cfg(feature = "gpu")]
                let b = g.gpu.as_ref().map_or("CPU".to_string(), |p| p.backend());
                #[cfg(not(feature = "gpu"))]
                let b = "CPU".to_string();
                (g.nome.clone(), b)
            })
            .collect()
    }

    fn attach<G: SceneGame>(
        &mut self,
        world: &World<G>,
        entidade: &str,
        nome: &str,
        mlp: Mlp,
        config: CorpoConfig,
    ) {
        let mut agente = match CorpoAgente::new(world, entidade, config.clone()) {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!("política '{nome}' sem corpo: {e}");
                return;
            }
        };
        if agente.obs_len() != mlp.inputs() || agente.action_len() != mlp.outputs() {
            tracing::warn!(
                "política '{nome}' ({} → {}) não serve para o corpo de '{entidade}' ({} → {})",
                mlp.inputs(),
                mlp.outputs(),
                agente.obs_len(),
                agente.action_len()
            );
            return;
        }
        if let Some(e) = self.estados_carregados.remove(entidade) {
            agente.estado = e;
        }
        if let Some(g) = self
            .grupos
            .iter_mut()
            .find(|g| g.nome == nome && g.mlp == mlp && g.config == config)
        {
            g.corpos.push(agente);
            return;
        }
        let spec = agente.action_spec();
        self.grupos.push(Grupo {
            nome: nome.into(),
            mlp,
            config,
            spec,
            corpos: vec![agente],
            #[cfg(feature = "gpu")]
            gpu: None,
            scratch: BatchScratch::default(),
            obs: Vec::new(),
            acoes: Vec::new(),
        });
    }

    fn discover<G: SceneGame>(&mut self, world: &World<G>) {
        let Some(raiz) = world.raiz.clone() else {
            return;
        };
        let alvos: Vec<(String, String)> = world
            .defs
            .iter()
            .filter_map(|(id, d)| match &d.kind {
                EntityKind::Corpo {
                    controlador: Some(c),
                    ..
                } => {
                    let c = c.trim();
                    let arq = c.strip_prefix("ia:").or_else(|| c.strip_prefix("IA:"))?;
                    arq.ends_with(".onnx")
                        .then(|| (id.clone(), arq.trim().to_string()))
                }
                _ => None,
            })
            .collect();
        for (id, arq) in alvos {
            match load_policy(&raiz.join(&arq)) {
                Ok((mlp, cfg)) => self.attach(world, &id, &arq, mlp, cfg),
                Err(e) => tracing::warn!("política '{arq}' de '{id}': {e}"),
            }
        }
    }

    fn run_group<G: SceneGame>(
        g: &mut Grupo,
        world: &mut World<G>,
        inferencia: Inferencia,
        limiar: usize,
    ) {
        g.corpos.retain(|c| {
            world
                .bodies_extension()
                .and_then(|b| b.body(&c.entidade))
                .is_some_and(|r| r.ativo)
        });
        let n = g.corpos.len();
        if n == 0 {
            return;
        }
        let (ni, no) = (g.mlp.inputs(), g.mlp.outputs());
        g.obs.resize(n * ni, 0.0);
        g.acoes.resize(n * no, 0.0);
        for (c, o) in g.corpos.iter().zip(g.obs.chunks_mut(ni)) {
            c.observe(world, o);
        }
        let usar_gpu = match inferencia {
            Inferencia::Cpu => false,
            Inferencia::Gpu => true,
            Inferencia::Auto => n >= limiar,
        };
        let mut feito = false;
        #[cfg(feature = "gpu")]
        if usar_gpu {
            let p = g
                .gpu
                .get_or_insert_with(|| crate::gpu::BatchPolicy::new(&g.mlp, n.max(64)));
            feito = p.run(&g.obs, &mut g.acoes).is_ok();
        }
        #[cfg(not(feature = "gpu"))]
        let _ = usar_gpu;
        if !feito {
            g.mlp.forward_batch(&g.obs, &mut g.acoes, &mut g.scratch);
        }
        let dt = world.sim.config.dt;
        let mut acao = vec![0.0; no];
        for (c, a) in g.corpos.iter_mut().zip(g.acoes.chunks(no)) {
            g.spec.from_unit(a, &mut acao);
            let ex = c.excitations(world, &acao, dt).to_vec();
            let nm = c.muscles();
            if let Some(b) = world.extension_mut::<world::BodiesExtension>() {
                b.set_excitations(&c.entidade, &ex);
                // modo residual: força e postura (2n valores) chegam inteiras ao corpo
                // (`set_excitations` guarda uma excitação por músculo)
                if ex.len() > nm
                    && let Some(r) = b.body_mut(&c.entidade)
                {
                    r.externas = ex;
                }
            }
            c.assist(world);
        }
    }
}

impl<G: SceneGame> WorldExtension<G> for PolicyExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        if self.descobrir {
            self.discover(world);
        }
        Ok(())
    }

    fn on_step(&mut self, world: &mut World<G>) {
        for (ent, nome, mlp, cfg) in std::mem::take(&mut self.pendentes) {
            world.set_body_control(&ent, BodyControl::Externo);
            self.attach(world, &ent, &nome, mlp, cfg);
        }
        let (inf, lim) = (self.inferencia, self.limiar);
        for g in &mut self.grupos {
            Self::run_group(g, world, inf, lim);
        }
    }

    fn on_restore(&mut self, world: &mut World<G>) {
        for g in &mut self.grupos {
            for c in &mut g.corpos {
                if let Some(e) = self.estados_carregados.remove(&c.entidade) {
                    c.estado = e;
                }
                let _ = c.refresh(world);
            }
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        let m: BTreeMap<String, EstadoCorpo> = self
            .grupos
            .iter()
            .flat_map(|g| {
                g.corpos
                    .iter()
                    .map(|c| (c.entidade.clone(), c.estado.clone()))
            })
            .collect();
        postcard::to_allocvec(&m).map_err(|e| e.to_string())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        let m: BTreeMap<String, EstadoCorpo> =
            postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        self.estados_carregados = m;
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        // Sem corpo de IA a extensão não tem estado: fica fora do hash, e o mundo de uma cena
        // sem políticas tem o mesmo hash com ou sem ela (os executáveis a instalam sempre).
        if self.grupos.is_empty() && self.pendentes.is_empty() {
            return None;
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for g in &self.grupos {
            for c in &g.corpos {
                for v in std::iter::once(c.estado.fase).chain(c.estado.excitacoes.iter().copied()) {
                    h = (h ^ v.to_bits() as u64).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        Some(h)
    }
}
