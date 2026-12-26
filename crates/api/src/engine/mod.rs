//! [`Engine`]: o núcleo em processo. Abre o projeto e a cena, monta o `World<GameRules>` com o
//! runtime de jogo, as extensões padrão do `world` e a extensão `api`, e oferece tudo o que os
//! clientes fazem (editor, runtime, scripts, MCP, IA), sempre pelo mesmo caminho:
//!
//! - **Tudo que muda o mundo** passa por `InputEvent` (ações, músculos, variáveis, eventos de
//!   jogo, operações de cena, comandos `api.*`), gravado no replay e no anel de voltar no tempo;
//!   o passo é fixo (`sim.dt`).
//! - **Cena autoral × mundo vivo**: o [`SceneEditor`] guarda a cena autoral (o que é salvo no
//!   disco), com desfazer/refazer e histórico por autor; o mundo tem a cena viva, que começa
//!   igual e muda com o jogo (spawns, mortes). Cada `SceneOp` aplicada pela API vale nas duas;
//!   desfazer/refazer também refletem no mundo vivo.
//! - **Execução**: tocando/pausado, velocidade, acumulador de tempo com limite de recuperação
//!   ([`Engine::advance`]); a thread do [`crate::EngineHandle`] chama isso em tempo real.
//!
//! Os métodos estão divididos por assunto nos submódulos (`cena`, `entidades`, `jogo`, `tempo`,
//! `midia`); todos são de `Engine`.

mod cena;
mod entidades;
mod jogo;
mod locomocao;
mod midia;
mod mundo_vivo;
mod projetos;
pub mod ritmo;
mod tempo;
mod tipos;

pub use cena::{PassoDesfeito, parse_author};
pub use entidades::ActionInput;
pub use locomocao::{FollowOptions, LookTarget, MoveOptions};
pub use midia::SHM_REL_PATH;
pub use projetos::{ModeloDeJogo, ProjetoCriado, criar_projeto, modelos_de_jogo};
pub use ritmo::{
    Andamento, AutoSave, AutoSaveStatus, GovernorConfig, InputQueue, RateGovernor, RhythmMetrics,
    Ritmo,
};
pub use tempo::{REPLAYS_DIR, SNAPSHOTS_DIR, SnapshotCapturado};
pub use tipos::*;

use crate::config::{
    AudioTap, EngineConfig, EngineMode, ExtensionFactory, FrameCapture, ScriptHostMode,
};
use crate::error::{ApiError, ApiResult};
use crate::events::{EventHub, EventSubscription, SubscribeOptions};
use crate::ext::ApiExtension;
use crate::logs::{ALVO_JA_REGISTRADO, LogBuffer, LogLevel, LogLine};
use crate::navegacao::{NavExtension, NavSettings};
use crate::scripts::{ScriptHostProcess, ScriptStatus};
use crate::shm::SharedMemoryWriter;
use game::{GameRules, GameRuntime};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use world::edit::SceneEditor;
use world::{
    DefaultExtensions, InputEvent, Project, ReplayRecorder, RewindBuffer, Scene, Value, World,
    WorldExtension, WorldOptions,
};

/// Gravação de replay em andamento.
pub(crate) struct Gravacao {
    pub(crate) recorder: ReplayRecorder,
    pub(crate) caminho: PathBuf,
    pub(crate) inicio: u64,
}

/// Estado de execução.
#[derive(Clone, Debug)]
pub(crate) struct Execucao {
    pub(crate) tocando: bool,
    pub(crate) velocidade: f32,
    pub(crate) acumulador_s: f64,
    /// Fração do tempo real que a máquina acompanha (ver `Engine::ajustar_andamento`).
    pub(crate) andamento: ritmo::Andamento,
    pub(crate) passos_max: u32,
    pub(crate) descartados: u64,
}

/// Tempo dos passos.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tempos {
    pub(crate) ultimo_ms: f64,
    pub(crate) medio_ms: f64,
    pub(crate) passos: u64,
}

impl Tempos {
    pub(crate) fn registrar(&mut self, ms: f64) {
        self.ultimo_ms = ms;
        self.medio_ms = if self.passos == 0 {
            ms
        } else {
            self.medio_ms * 0.95 + ms * 0.05
        };
        self.passos += 1;
    }
}

/// Núcleo da engine em processo (ver o módulo).
pub struct Engine {
    pub(crate) projeto: Project,
    pub(crate) modo: EngineMode,
    pub(crate) world: World<GameRules>,
    pub(crate) editor: SceneEditor<GameRules>,
    pub(crate) cena_caminho: String,
    pub(crate) seed: Option<u64>,
    pub(crate) exec: Execucao,
    pub(crate) tempos: Tempos,
    pub(crate) tempos_scripts: Tempos,
    /// Tempo dos scripts nos últimos passos, ms.
    pub(crate) scripts_recentes: std::collections::VecDeque<f64>,
    pub(crate) rewind: Option<RewindBuffer>,
    pub(crate) rewind_cfg: Option<(usize, u64)>,
    /// Operações de cena autorais aplicadas no mundo vivo (passo, entrada), desde o snapshot
    /// mais antigo do anel: voltar no tempo as reaplica (ver [`Engine::rewind`]).
    pub(crate) edicoes_autorais: Vec<(u64, InputEvent)>,
    pub(crate) gravacao: Option<Gravacao>,
    pub(crate) hub: EventHub,
    pub(crate) logs: LogBuffer,
    pub(crate) scripts: ScriptStatus,
    pub(crate) host: Option<ScriptHostProcess>,
    /// Scripts no processo.
    pub(crate) camada: Option<crate::scripts::Camada>,
    /// Sem scripts ligados por falta de arquivos (`Some(None)`) ou por linguagens misturadas (o erro).
    pub(crate) scripts_a_procurar: Option<Option<String>>,
    /// Pasta dos scripts ligados.
    pub(crate) scripts_pasta: Option<PathBuf>,
    pub(crate) host_modo: ScriptHostMode,
    pub(crate) shm: Option<SharedMemoryWriter>,
    pub(crate) shm_ativa: bool,
    pub(crate) captura: Option<Box<dyn FrameCapture>>,
    /// Fica com o [`crate::EngineHandle`] quando ele assume a engine.
    pub(crate) audio: Option<Box<dyn AudioTap>>,
    pub(crate) fabrica: Option<ExtensionFactory>,
    pub(crate) padrao: DefaultExtensions,
    pub(crate) recarga: bool,
    pub(crate) replay_intervalo: u32,
    pub(crate) navegacao: Option<NavSettings>,
    pub(crate) revisao: u64,
    pub(crate) cache_hash: Cell<(u64, u64)>,
    pub(crate) fechada: bool,
    pub(crate) ritmo: ritmo::EstadoRitmo,
    pub(crate) publicacao: Option<crate::quadro::Publicacao>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("projeto", &self.projeto.manifesto.nome)
            .field("cena", &self.cena_caminho)
            .field("modo", &self.modo)
            .field("passo", &self.world.sim.step_index)
            .field("tocando", &self.exec.tocando)
            .finish()
    }
}

/// Monta um mundo da cena com as extensões da engine (runtime de jogo, `api`) e as extras.
pub(crate) fn build_world(
    raiz: &Path,
    mut cena: Scene<GameRules>,
    cena_caminho: &str,
    seed: Option<u64>,
    padrao: DefaultExtensions,
    recarga: bool,
    navegacao: Option<&NavSettings>,
    extras: Vec<Box<dyn WorldExtension<GameRules>>>,
) -> ApiResult<World<GameRules>> {
    if let Some(s) = seed {
        cena.seed = s;
    }
    let mut opts = WorldOptions::for_project(raiz);
    opts.cena_caminho = Some(cena_caminho.replace('\\', "/"));
    opts.padrao = padrao;
    opts.recarga_a_quente = recarga;
    opts.extensoes = vec![GameRuntime::boxed(), ApiExtension::boxed()];
    if let Some(n) = navegacao {
        opts.extensoes.push(NavExtension::boxed(n.clone()));
    }
    opts.extensoes.extend(extras);
    Ok(World::from_scene(cena, opts)?)
}

/// Prepara o passo da simulação na GPU noutra thread (uma vez por processo), a menos que `EVENGIA_SIM_GPU=0`.
/// Sem GPU compatível, fica na CPU. O resultado na GPU é determinístico na mesma máquina, mas não
/// igual bit a bit ao da CPU.
fn ligar_gpu_da_simulacao() {
    static FEITO: std::sync::Once = std::sync::Once::new();
    FEITO.call_once(|| {
        if std::env::var("EVENGIA_SIM_GPU").is_ok_and(|v| v.trim() == "0") {
            tracing::info!("simulação na CPU (EVENGIA_SIM_GPU=0)");
            return;
        }
        let t0 = Instant::now();
        sim_core::gpu::preparar_em_fundo(move |r| match r {
            Ok(nome) => tracing::info!(
                "simulação na GPU pronta em {:.1} s: {nome}",
                t0.elapsed().as_secs_f32()
            ),
            Err(e) => tracing::warn!("simulação na CPU (GPU indisponível: {e})"),
        });
    });
}

impl Engine {
    /// Abre o projeto e a cena e monta o mundo.
    pub fn open(cfg: EngineConfig) -> ApiResult<Engine> {
        ligar_gpu_da_simulacao();
        let (projeto, avisos) = Project::open(&cfg.projeto)?;
        for a in &avisos {
            tracing::warn!("projeto: {a:?}");
        }
        let cena_caminho = cfg
            .cena
            .clone()
            .unwrap_or_else(|| projeto.manifesto.cena_inicial.clone())
            .replace('\\', "/");
        let arquivo = projeto
            .resolve(&cena_caminho)
            .map_err(|e| ApiError::denied(e.to_string()))?;
        let cena: Scene<GameRules> = Scene::load(&arquivo)?;
        let recarga = cfg
            .recarga_a_quente
            .unwrap_or(cfg.modo == EngineMode::Editor);
        let world = build_world(
            &projeto.raiz,
            cena.clone(),
            &cena_caminho,
            cfg.seed,
            cfg.padrao,
            recarga,
            cfg.navegacao.as_ref(),
            cfg.extensoes,
        )?;
        let editor = SceneEditor::new(cena)
            .with_prefabs(projeto.prefab_library())
            .with_files(&projeto.raiz);
        let rewind_cfg = cfg.voltar_no_tempo.or(match cfg.modo {
            EngineMode::Editor => Some((120, 30)),
            _ => None,
        });
        let tocando = cfg.tocando.unwrap_or(cfg.modo == EngineMode::Runtime);
        let mut e = Engine {
            modo: cfg.modo,
            world,
            editor,
            cena_caminho,
            seed: cfg.seed,
            exec: Execucao {
                tocando,
                velocidade: 1.0,
                acumulador_s: 0.0,
                andamento: Default::default(),
                passos_max: cfg.passos_max_por_avanco.max(1),
                descartados: 0,
            },
            tempos: Tempos::default(),
            tempos_scripts: Tempos::default(),
            scripts_recentes: Default::default(),
            rewind: None,
            rewind_cfg,
            edicoes_autorais: Vec::new(),
            gravacao: None,
            hub: EventHub::new(),
            logs: cfg.logs.unwrap_or_else(LogBuffer::global),
            scripts: ScriptStatus::default(),
            host: None,
            camada: None,
            scripts_a_procurar: None,
            scripts_pasta: None,
            host_modo: cfg.scripts,
            shm: None,
            shm_ativa: cfg.memoria_compartilhada,
            captura: cfg.captura,
            audio: cfg.audio,
            fabrica: cfg.fabrica_extensoes,
            padrao: cfg.padrao,
            recarga,
            replay_intervalo: cfg.replay_intervalo.max(1),
            navegacao: cfg.navegacao,
            revisao: 0,
            cache_hash: Cell::new((u64::MAX, 0)),
            fechada: false,
            ritmo: ritmo::EstadoRitmo::new(
                // a linha de comando vence o projeto; sem janela, o passo é sempre o da cena
                cfg.ritmo
                    .or_else(|| {
                        (cfg.modo != EngineMode::Headless)
                            .then(|| Ritmo::do_projeto(&projeto.manifesto))
                            .flatten()
                    })
                    .unwrap_or(Ritmo::default_for(cfg.modo)),
                cfg.salvamento_automatico,
            ),
            publicacao: None,
            projeto,
        };
        e.after_world_rebuilt();
        tracing::info!(
            "engine aberta: projeto \"{}\", cena \"{}\", modo {}, {} partículas, {} entidades",
            e.projeto.manifesto.nome,
            e.cena_caminho,
            e.modo.as_str(),
            e.world.sim.particles.alive_count(),
            e.world.entities.len()
        );
        Ok(e)
    }

    /// Depois de montar (ou remontar) o mundo: avisos, anel de voltar no tempo, memória
    /// compartilhada.
    pub(crate) fn after_world_rebuilt(&mut self) {
        for d in &self.world.diagnosticos {
            tracing::warn!("mundo: {d}");
        }
        self.rhythm_after_rebuild();
        // CPU ou GPU: decidido uma vez, ao abrir, pelo custo medido; vai no snapshot
        let m = self.world.sim.escolher_motor();
        tracing::info!(
            "simulação: {:?} (CPU {:.1} ms, GPU {:.1} ms)",
            m.motor,
            m.custo_cpu_ms,
            m.custo_gpu_ms
        );
        self.rewind = self.rewind_cfg.map(|(n, a)| RewindBuffer::new(n, a));
        self.edicoes_autorais.clear();
        self.capture_rewind();
        self.revisao += 1;
        self.exec.acumulador_s = 0.0;
        self.saltar_publicacao();
        self.hub.reset_ticks(self.world.sim.time);
        self.write_shm();
    }

    /// Grava um snapshot no anel de voltar no tempo (se ligado).
    pub(crate) fn capture_rewind(&mut self) {
        if let Some(rb) = &mut self.rewind
            && let Err(e) = rb.capture(&self.world)
        {
            tracing::warn!("voltar no tempo: não foi possível gravar o snapshot: {e}");
        }
    }

    /// Instâncias novas das extensões extras (pela fábrica), para um mundo refeito.
    pub(crate) fn extras(&self) -> Vec<Box<dyn WorldExtension<GameRules>>> {
        match &self.fabrica {
            Some(f) => f(),
            None => Vec::new(),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Informações e acesso
    // -----------------------------------------------------------------------------------------

    /// Informações da sessão.
    pub fn info(&self) -> EngineInfo {
        EngineInfo {
            versao_engine: world::ENGINE_VERSION.to_string(),
            versao_api: API_VERSION,
            projeto: self.projeto.manifesto.nome.clone(),
            pasta_projeto: self.projeto.raiz.clone(),
            cena: self.cena_caminho.clone(),
            dim: match self.world.scene.dim {
                sim_core::Dim::D2 => "2d",
                sim_core::Dim::D3 => "3d",
            },
            modo: self.modo,
            capacidades: self.capabilities(),
        }
    }

    /// Capacidades desta sessão.
    pub fn capabilities(&self) -> Vec<String> {
        let mut c: Vec<&str> = vec![
            "events",
            "scene_ops",
            "undo",
            "snapshots",
            "replay",
            "eras",
            "shared_memory",
            "game",
            "perception",
        ];
        if self.rewind.is_some() {
            c.push("rewind");
        }
        if self.world.extension::<NavExtension>().is_some() {
            c.push("navigation");
        }
        if self.captura.is_some() {
            c.push("screenshot");
        }
        if self.modo != EngineMode::Headless && self.host_modo != ScriptHostMode::Off {
            c.push("scripts");
        }
        c.into_iter().map(str::to_string).collect()
    }

    /// Modo.
    pub fn mode(&self) -> EngineMode {
        self.modo
    }

    /// Projeto aberto.
    pub fn project(&self) -> &Project {
        &self.projeto
    }

    /// Mundo vivo (só leitura: mudanças passam pelos métodos da engine, que gravam o replay).
    pub fn world(&self) -> &World<GameRules> {
        &self.world
    }

    /// Cena autoral (a do editor, que é salva no disco).
    pub fn scene(&self) -> &Scene<GameRules> {
        self.editor.scene()
    }

    /// Editor da cena autoral (histórico, sujo/salvo).
    pub fn editor(&self) -> &SceneEditor<GameRules> {
        &self.editor
    }

    /// Caminho da cena aberta, relativo ao projeto.
    pub fn scene_path(&self) -> &str {
        &self.cena_caminho
    }

    /// Central de eventos (para assinar sem passar pela engine).
    pub fn event_hub(&self) -> EventHub {
        self.hub.clone()
    }

    /// Assina eventos.
    pub fn subscribe(&self, opcoes: SubscribeOptions) -> EventSubscription {
        self.hub.subscribe(opcoes, self.world.sim.time)
    }

    /// Buffer de logs.
    pub fn log_buffer(&self) -> LogBuffer {
        self.logs.clone()
    }

    /// Registra uma linha de log vinda de um cliente (script, ferramenta).
    pub fn log(&self, nivel: LogLevel, origem: &str, mensagem: &str) {
        let origem = if origem.trim().is_empty() {
            "cliente"
        } else {
            origem
        };
        self.logs.push(nivel, origem, mensagem);
        match nivel {
            LogLevel::Trace => tracing::trace!(target: ALVO_JA_REGISTRADO, "[{origem}] {mensagem}"),
            LogLevel::Debug => tracing::debug!(target: ALVO_JA_REGISTRADO, "[{origem}] {mensagem}"),
            LogLevel::Info => tracing::info!(target: ALVO_JA_REGISTRADO, "[{origem}] {mensagem}"),
            LogLevel::Warn => tracing::warn!(target: ALVO_JA_REGISTRADO, "[{origem}] {mensagem}"),
            LogLevel::Error => tracing::error!(target: ALVO_JA_REGISTRADO, "[{origem}] {mensagem}"),
        }
    }

    /// As últimas linhas de log (0 = 100) a partir do nível dado.
    pub fn logs(&self, max: usize, minimo: LogLevel) -> Vec<LogLine> {
        self.logs.lines(max, minimo)
    }

    // -----------------------------------------------------------------------------------------
    // Execução
    // -----------------------------------------------------------------------------------------

    /// Passo atual da simulação, s (ver [`ritmo`]).
    pub fn dt(&self) -> f64 {
        self.world.sim.config.dt as f64
    }

    /// Está tocando.
    pub fn is_playing(&self) -> bool {
        self.exec.tocando
    }

    /// Multiplicador de tempo.
    pub fn speed(&self) -> f32 {
        self.exec.velocidade
    }

    /// Começa a tocar (tempo real × velocidade).
    pub fn play(&mut self) -> SimState {
        if !self.exec.tocando {
            self.exec.tocando = true;
            self.exec.acumulador_s = 0.0;
            self.hub.publish(crate::events::EngineEvent::custom(
                "game.start",
                self.world.sim.step_index,
                self.world.sim.time,
                Default::default(),
            ));
        }
        self.state()
    }

    /// Pausa.
    pub fn pause(&mut self) -> SimState {
        if self.exec.tocando {
            self.exec.tocando = false;
            self.exec.acumulador_s = 0.0;
            self.hub.publish(crate::events::EngineEvent::custom(
                "game.stop",
                self.world.sim.step_index,
                self.world.sim.time,
                Default::default(),
            ));
        }
        self.state()
    }

    /// Troca o multiplicador de tempo (0 < v ≤ 1000).
    pub fn set_speed(&mut self, v: f32) -> ApiResult<SimState> {
        if !(v.is_finite() && v > 0.0 && v <= 1000.0) {
            return Err(ApiError::invalid(format!(
                "velocidade {v} fora da faixa (0, 1000]"
            )));
        }
        self.exec.velocidade = v;
        Ok(self.state())
    }

    /// Avanço em tempo real: acumula `decorrido` × velocidade e devolve quantos passos estão
    /// devidos com o passo atual (depois de uma parada longa, no máximo o limite de recuperação; o
    /// jogo continua de onde estava). Com o ritmo adaptativo o passo pode trocar no meio:
    /// prefira [`Engine::advance`].
    pub fn due_steps(&mut self, decorrido: Duration) -> u32 {
        self.accumulate(decorrido);
        let mut n = 0;
        while self.take_due_step() {
            n += 1;
        }
        n
    }

    /// Tempo de parede até o próximo passo devido (quando tocando).
    pub fn time_to_next_step(&self) -> Duration {
        let dt = self.dt();
        // o que já correu desde a última conta (o custo do passo que acabou de rodar) não se espera de
        // novo
        let correu = self
            .ritmo
            .ultimo_acumulo
            .map_or(Duration::ZERO, |t| t.elapsed());
        let falta = (dt - self.exec.acumulador_s).max(0.0)
            / (self.exec.velocidade.max(1e-6) as f64 * self.exec.andamento.fator());
        Duration::from_secs_f64(falta.min(1.0)).saturating_sub(correu)
    }

    /// Avança em tempo real (para quem dirige a engine sem o [`crate::EngineHandle`], como o
    /// laço de quadros de um editor): roda os passos devidos e devolve quantos foram.
    pub fn advance(&mut self, decorrido: Duration) -> u32 {
        self.accumulate(decorrido);
        let mut n = 0;
        while self.take_due_step() {
            self.step_once();
            n += 1;
        }
        n
    }

    /// Avança `n` passos agora (0 = 1), pausando antes (avanço quadro a quadro).
    pub fn step(&mut self, n: u32) -> SimState {
        self.pause();
        for _ in 0..n.max(1) {
            self.step_once();
        }
        self.state()
    }

    /// Um passo da simulação com tudo o que vem junto: replay, anel de voltar no tempo,
    /// eventos aos assinantes, memória compartilhada, scripts e métricas.
    pub fn step_once(&mut self) {
        let t_passo = Instant::now();
        crate::vigia::comecar_passo();
        self.rhythm_before_step();
        let antes = self.world.sim.step_index;
        let t0 = Instant::now();
        self.world.step();
        self.tempos.registrar(t0.elapsed().as_secs_f64() * 1000.0);
        self.revisao += 1;
        let passo = self.world.sim.step_index;
        // O mundo pode restaurar um snapshot dentro do passo (checkpoint, renascimento):
        // o passo volta e o tempo também.
        let pulou = passo != antes + 1;
        if pulou {
            tracing::info!("o mundo restaurou um estado dentro do passo: {antes} → {passo}");
            self.saltar_publicacao();
            self.hub.reset_ticks(self.world.sim.time);
        }
        if let Some(g) = &mut self.gravacao {
            if passo < g.inicio {
                tracing::warn!(
                    "gravação de replay descartada: o jogo voltou ao passo {passo}, antes do início da gravação ({})",
                    g.inicio
                );
                self.gravacao = None;
            } else {
                g.recorder.after_step(&self.world);
            }
        }
        if pulou && let Some(rb) = &mut self.rewind {
            // As entradas guardadas depois do ponto restaurado não valem mais.
            rb.clear();
            self.edicoes_autorais.clear();
        }
        if let Some(rb) = &mut self.rewind {
            let r = if pulou {
                rb.capture(&self.world)
            } else {
                rb.after_step(&self.world)
            };
            if let Err(e) = r {
                tracing::warn!("voltar no tempo: snapshot falhou: {e}");
            }
        }
        for e in &self.world.events {
            if e.tipo == "game.error" {
                let msg = e
                    .dados
                    .get("mensagem")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                tracing::warn!("jogo ({}): {msg}", e.origem);
            }
        }
        self.hub.publish_step(
            &self.world.events,
            self.world.sim.step_index,
            self.world.sim.time,
        );
        self.write_shm();
        crate::vigia::marcar("eventos e gravação");
        let t0 = Instant::now();
        self.rodar_scripts();
        crate::vigia::marcar("scripts");
        self.registrar_scripts(t0.elapsed().as_secs_f64() * 1000.0);
        self.rhythm_after_step(t_passo.elapsed());
        self.registrar_custo_publicacao(t_passo.elapsed());
        self.ajustar_andamento(t_passo.elapsed());
        self.publicar_mudancas();
        crate::vigia::marcar("publicação");
        crate::vigia::terminar_passo(self.world.sim.step_index);
    }

    /// Estado da simulação.
    pub fn state(&self) -> SimState {
        let w = &self.world;
        SimState {
            tocando: self.exec.tocando,
            passo: w.sim.step_index,
            tempo_s: w.sim.time,
            velocidade: self.exec.velocidade,
            particulas: w.sim.particles.alive_count() as u32,
            restricoes: w.sim.constraints.count() as u32,
            corpos: w
                .extension::<world::BodiesExtension>()
                .map_or(0, |b| b.entities().len() as u32),
            hash: self.state_hash(),
            anos_mundo: w.clock.world_years(),
            hora_do_dia: w.clock.hour_of_day() as f32,
            dia_do_ano: w.clock.day_of_year() as f32,
            dt_ms: w.sim.config.dt * 1000.0,
        }
    }

    /// Hash do estado do mundo (com cache enquanto o mundo não muda).
    pub fn state_hash(&self) -> u64 {
        let (rev, h) = self.cache_hash.get();
        if rev == self.revisao {
            return h;
        }
        let h = self.world.state_hash();
        self.cache_hash.set((self.revisao, h));
        h
    }

    // -----------------------------------------------------------------------------------------
    // Entradas (o único caminho de mudança do mundo vivo)
    // -----------------------------------------------------------------------------------------

    /// Aplica uma entrada no mundo vivo e a grava (replay e voltar no tempo).
    pub fn apply_input(&mut self, entrada: InputEvent) -> ApiResult<()> {
        let passo = self.world.sim.step_index;
        self.world.apply_input(&entrada)?;
        self.revisao += 1;
        self.record_input(passo, entrada);
        Ok(())
    }

    /// Grava uma entrada já aplicada.
    pub(crate) fn record_input(&mut self, passo: u64, entrada: InputEvent) {
        if let Some(rb) = &mut self.rewind {
            rb.record_input(passo, entrada.clone());
        }
        if let Some(g) = &mut self.gravacao {
            g.recorder.record(passo, entrada);
        }
    }

    /// Executa um comando `api.*` (extensão [`ApiExtension`], construído pelas funções
    /// `crate::ext::comando_*`) e devolve o resultado dele.
    pub fn api_command(&mut self, entrada: InputEvent) -> ApiResult<Value> {
        if let Some(x) = self.world.extension_mut::<ApiExtension>() {
            x.ultimo = None;
        }
        self.apply_input(entrada)?;
        match self
            .world
            .extension_mut::<ApiExtension>()
            .and_then(|x| x.ultimo.take())
        {
            Some(Ok(v)) => Ok(v),
            Some(Err(m)) => Err(if m.contains("não existe") {
                ApiError::not_found(m)
            } else {
                ApiError::invalid(m)
            }),
            None => Err(ApiError::internal(
                "a extensão 'api' não está no mundo (comando ignorado)",
            )),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Desligar
    // -----------------------------------------------------------------------------------------

    /// Desliga: termina e salva a gravação de replay em andamento, encerra o host de scripts e
    /// fecha a memória compartilhada. Idempotente.
    pub fn close(&mut self) {
        if self.fechada {
            return;
        }
        self.fechada = true;
        self.exec.tocando = false;
        if self.gravacao.is_some() {
            match self.stop_replay_recording() {
                Ok(r) => tracing::info!("replay salvo ao desligar: {}", r.caminho.display()),
                Err(e) => tracing::warn!("replay em andamento perdido ao desligar: {e}"),
            }
        }
        self.stop_script_host();
        self.parar_scripts();
        self.shm = None;
        self.ritmo.close();
        // o driver de vídeo não gosta de o processo sair no meio da compilação dos kernels
        sim_core::gpu::esperar_preparo();
        tracing::info!("engine desligada");
    }

    /// Já foi desligada.
    pub fn is_closed(&self) -> bool {
        self.fechada
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}
