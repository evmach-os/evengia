//! Servidor gRPC (tonic) dos serviços de `proto/evengia/v1/engine.proto` e, em `grpc_jogo`, dos de
//! `gameplay.proto`, sobre um
//! [`EngineHandle`]. Só escuta em loopback (`127.0.0.1:47960` por padrão, ou `EVENGIA_API`);
//! endereço não local é recusado. Erros viram status gRPC (`INVALID_ARGUMENT`, `NOT_FOUND`,
//! `FAILED_PRECONDITION`, `PERMISSION_DENIED`).
//!
//! O autor das operações de cena vem do campo `author` do `ApplyOps`; nas chamadas sem esse
//! campo (`Entities.Move`, `Cameras.Upsert`), do metadado `evengia-autor` (padrão `script`).

use crate::ActionInput;
use crate::chave::{Acesso, ChaveApi, Porteiro, Publicado};
use crate::config::CaptureRequest;
use crate::convert::{
    map_from_proto, map_to_proto, transform_from_proto, transform_to_proto, value_from_proto,
    value_to_proto, vec3_from_proto, vec3_to_proto,
};
use crate::engine::{
    ApplyResult, CameraView, Engine, EngineInfo, EntityView, ReplayInfo, SimMetrics, SimState,
    SnapshotInfo, parse_author,
};
use crate::error::{ApiError, ApiResult};
use crate::events::{EngineEvent, EventHub, SubscribeOptions};
use crate::handle::EngineHandle;
use crate::logs::LogLevel;
use crate::proto;
use crate::scripts::{ScriptDiagnostic, ScriptStatus};
use glam::Vec2;
use parking_lot::Mutex;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_stream::Stream;
use tonic::service::interceptor::InterceptedService;
use tonic::{Request, Response, Status};
use world::{Author, History};

/// Variável de ambiente com o endereço da API (`tcp://127.0.0.1:porta`).
pub const ENV_API: &str = "EVENGIA_API";
/// Porta padrão.
pub const PORTA_PADRAO: u16 = 47960;
/// Metadado gRPC com o autor das operações sem campo de autor.
pub const METADADO_AUTOR: &str = "evengia-autor";
/// Tamanho máximo de mensagem (lotes de partículas grandes), bytes.
pub const MAX_MENSAGEM: usize = 256 << 20;

/// Lê um endereço (`tcp://127.0.0.1:47960`, `127.0.0.1:47960`, `localhost:47960`,
/// `[::1]:47960`). Recusa (`PERMISSION_DENIED`) o que não for loopback.
pub fn parse_address(s: &str) -> ApiResult<SocketAddr> {
    let t = s.trim();
    let t = t.strip_prefix("tcp://").unwrap_or(t).trim_end_matches('/');
    let (host, porta) = t
        .rsplit_once(':')
        .ok_or_else(|| ApiError::invalid(format!("endereço '{s}' sem porta")))?;
    let porta: u16 = porta
        .parse()
        .map_err(|_| ApiError::invalid(format!("porta inválida em '{s}'")))?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let ip: IpAddr = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        host.parse()
            .map_err(|_| ApiError::invalid(format!("host inválido em '{s}'")))?
    };
    if !ip.is_loopback() {
        return Err(ApiError::denied(format!(
            "a API só escuta em loopback (127.0.0.1 ou ::1); recusado '{s}'"
        )));
    }
    Ok(SocketAddr::new(ip, porta))
}

/// Configuração do servidor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    /// Endereço (loopback). Porta 0 = escolhida pelo sistema.
    pub endereco: SocketAddr,
    /// Liga os scripts do projeto depois de abrir a porta (modos Editor e Runtime).
    pub iniciar_scripts: bool,
    /// Grava endereço e chave em `<projeto>/.evengia/api.json`, para as ferramentas do usuário. O
    /// jogo exportado e as engines auxiliares deixam desligado.
    pub publicar: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            endereco: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), PORTA_PADRAO),
            iniciar_scripts: true,
            publicar: true,
        }
    }
}

impl ServerConfig {
    /// Endereço de `EVENGIA_API` (ou o padrão).
    pub fn from_env() -> ApiResult<Self> {
        let mut c = Self::default();
        if let Ok(v) = std::env::var(ENV_API)
            && !v.trim().is_empty()
        {
            c.endereco = parse_address(&v)?;
        }
        Ok(c)
    }

    /// Em `127.0.0.1:porta`.
    pub fn with_port(porta: u16) -> Self {
        Self {
            endereco: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), porta),
            ..Self::default()
        }
    }
}

/// Servidor gRPC em execução (numa thread própria com runtime tokio). Soltar = parar.
pub struct GrpcServer {
    endereco: SocketAddr,
    parar: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    handle: EngineHandle,
    assinaturas: Assinaturas,
    host_proprio: bool,
    chave: ChaveApi,
    publicado: Option<Publicado>,
}

impl std::fmt::Debug for GrpcServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GrpcServer")
            .field("endereco", &self.endereco)
            .finish()
    }
}

impl GrpcServer {
    /// Abre a porta e serve a engine. Com `iniciar_scripts`, liga os scripts do projeto.
    pub fn start(handle: EngineHandle, cfg: ServerConfig) -> ApiResult<GrpcServer> {
        if !cfg.endereco.ip().is_loopback() {
            return Err(ApiError::denied(format!(
                "a API só escuta em loopback; recusado {}",
                cfg.endereco
            )));
        }
        let chave = ChaveApi::sortear().map_err(ApiError::internal)?;
        let porteiro = Porteiro(chave.clone());
        let ouvinte = std::net::TcpListener::bind(cfg.endereco).map_err(|e| {
            ApiError::precondition(format!("não foi possível abrir {}: {e}", cfg.endereco))
        })?;
        ouvinte
            .set_nonblocking(true)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let endereco = ouvinte
            .local_addr()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let (parar_tx, parar_rx) = oneshot::channel::<()>();
        let (pronto_tx, pronto_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let servico = Servico::new(handle.clone());
        let assinaturas = servico.assinaturas.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-grpc".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("evengia-grpc-rt")
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = pronto_tx.send(Err(e.to_string()));
                        return;
                    }
                };
                rt.block_on(async move {
                    let ouvinte = match tokio::net::TcpListener::from_std(ouvinte) {
                        Ok(o) => o,
                        Err(e) => {
                            let _ = pronto_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let entrada = tonic::transport::server::TcpIncoming::from(ouvinte)
                        .with_nodelay(Some(true));
                    let _ = pronto_tx.send(Ok(()));
                    // Desligamento gracioso: para de aceitar e espera as chamadas em curso por
                    // até 2 s; depois disso, as conexões que sobraram são fechadas.
                    let (graca_tx, graca_rx) = oneshot::channel::<()>();
                    let servidor =
                        rotas(servico, porteiro).serve_with_incoming_shutdown(entrada, async {
                            let _ = parar_rx.await;
                            let _ = graca_tx.send(());
                        });
                    tokio::pin!(servidor);
                    tokio::select! {
                        r = &mut servidor => {
                            if let Err(e) = r {
                                tracing::error!("servidor gRPC parou com erro: {e}");
                            }
                        }
                        _ = async {
                            if graca_rx.await.is_ok() {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                            } else {
                                std::future::pending::<()>().await;
                            }
                        } => {
                            tracing::debug!("gRPC: conexões ainda abertas fechadas à força");
                        }
                    }
                });
                rt.shutdown_timeout(Duration::from_millis(500));
            })
            .map_err(|e| ApiError::internal(format!("thread do gRPC: {e}")))?;
        match pronto_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(ApiError::internal(format!("servidor gRPC: {e}"))),
            Err(_) => return Err(ApiError::internal("servidor gRPC não subiu")),
        }
        tracing::info!("API gRPC em tcp://{endereco}");
        let mut s = GrpcServer {
            endereco,
            parar: Some(parar_tx),
            thread: Some(thread),
            handle: handle.clone(),
            assinaturas,
            host_proprio: false,
            chave,
            publicado: None,
        };
        if cfg.publicar {
            let projeto = handle.with(|e| e.project().raiz.clone());
            match s.acesso().publicar(&projeto) {
                Ok(p) => s.publicado = Some(p),
                Err(e) => tracing::warn!("acesso à API não gravado no projeto: {e}"),
            }
        }
        if cfg.iniciar_scripts {
            let acesso = s.acesso();
            s.host_proprio = handle.ligar_scripts(&acesso);
        }
        Ok(s)
    }

    /// Chave exigida em toda chamada.
    pub fn chave(&self) -> ChaveApi {
        self.chave.clone()
    }

    /// Endereço e chave.
    pub fn acesso(&self) -> Acesso {
        Acesso {
            endereco: self.uri(),
            chave: self.chave.clone(),
        }
    }

    /// Endereço aberto.
    pub fn local_addr(&self) -> SocketAddr {
        self.endereco
    }

    /// Endereço no formato do `EVENGIA_API` (`tcp://127.0.0.1:porta`).
    pub fn uri(&self) -> String {
        format!("tcp://{}", self.endereco)
    }

    /// Endereço HTTP para clientes tonic (`http://127.0.0.1:porta`).
    pub fn http_uri(&self) -> String {
        format!("http://{}", self.endereco)
    }

    /// Para o servidor e espera a thread terminar: encerra o host de scripts que ele subiu,
    /// fecha os fluxos de eventos e espera as chamadas em curso (até 2 s).
    pub fn stop(&mut self) {
        let Some(p) = self.parar.take() else {
            return;
        };
        self.publicado = None;
        if self.host_proprio {
            // Fora do lock da engine: o host pode estar no meio de uma chamada.
            if let Some(mut h) = self.handle.with_mut(Engine::take_script_host) {
                h.stop(Duration::from_secs(3));
            }
        }
        let hub = self.handle.events();
        let ids: Vec<u64> = std::mem::take(&mut *self.assinaturas.lock());
        for id in ids {
            hub.unsubscribe(id);
        }
        let _ = p.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
            tracing::info!("API gRPC em tcp://{} parada", self.endereco);
        }
    }
}

impl Drop for GrpcServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Roteador tonic com todos os serviços (para quem quer servir num runtime próprio), que só atende
/// quem manda a `chave`.
pub fn router(handle: EngineHandle, chave: ChaveApi) -> tonic::transport::server::Router {
    rotas(Servico::new(handle), Porteiro(chave))
}

fn rotas(s: Servico, porteiro: Porteiro) -> tonic::transport::server::Router {
    use proto::*;
    macro_rules! svc {
        ($t:ty) => {
            InterceptedService::new(
                <$t>::new(s.clone())
                    .max_decoding_message_size(MAX_MENSAGEM)
                    .max_encoding_message_size(MAX_MENSAGEM),
                porteiro.clone(),
            )
        };
    }
    tonic::transport::Server::builder()
        .tcp_nodelay(true)
        .add_service(svc!(engine_server::EngineServer<Servico>))
        .add_service(svc!(simulation_server::SimulationServer<Servico>))
        .add_service(svc!(entities_server::EntitiesServer<Servico>))
        .add_service(svc!(scene_server::SceneServer<Servico>))
        .add_service(svc!(cameras_server::CamerasServer<Servico>))
        .add_service(svc!(game_server::GameServer<Servico>))
        .add_service(svc!(snapshots_server::SnapshotsServer<Servico>))
        .add_service(svc!(media_server::MediaServer<Servico>))
        .add_service(svc!(events_server::EventsServer<Servico>))
        .add_service(svc!(scripts_server::ScriptsServer<Servico>))
        .add_service(svc!(input_server::InputServer<Servico>))
        .add_service(svc!(audio_server::AudioServer<Servico>))
        .add_service(svc!(ui_server::UiServer<Servico>))
        .add_service(svc!(gameplay_server::GameplayServer<Servico>))
        .add_service(svc!(physics_server::PhysicsServer<Servico>))
        .add_service(svc!(animation_server::AnimationServer<Servico>))
}

// ---------------------------------------------------------------------------------------------
// Conversões para o proto
// ---------------------------------------------------------------------------------------------

fn info_to_proto(i: EngineInfo) -> proto::EngineInfo {
    proto::EngineInfo {
        engine_version: i.versao_engine,
        api_version: i.versao_api,
        project_name: i.projeto,
        project_dir: i.pasta_projeto.display().to_string(),
        scene: i.cena,
        dim: i.dim.to_string(),
        mode: i.modo.as_str().to_string(),
        capabilities: i.capacidades,
    }
}

fn state_to_proto(s: SimState) -> proto::SimState {
    proto::SimState {
        playing: s.tocando,
        step: s.passo,
        time_s: s.tempo_s,
        speed: s.velocidade,
        particles: s.particulas,
        constraints: s.restricoes,
        bodies: s.corpos,
        state_hash: s.hash,
        world_years: s.anos_mundo,
        hour_of_day: s.hora_do_dia,
        day_of_year: s.dia_do_ano,
        step_dt_ms: s.dt_ms,
    }
}

fn metrics_to_proto(m: SimMetrics) -> proto::SimMetrics {
    proto::SimMetrics {
        total_mass: m.massa_total,
        kinetic_energy: m.energia_cinetica,
        potential_energy: m.energia_potencial,
        thermal_energy: m.energia_termica,
        step_ms: m.passo_ms,
        particles: m.particulas,
        active_regions: m.regioes_ativas,
        reduced_regions: m.regioes_reduzidas,
        aggregated_regions: m.regioes_agregadas,
        step_dt_ms: m.dt_ms,
        step_free: m.passo_livre,
        adaptive_rhythm: m.adaptativo,
        substeps: m.subpassos,
        step_cost_p50_ms: m.custo_p50_ms,
        step_cost_p99_ms: m.custo_p99_ms,
        steps_per_second: m.passos_por_s,
        input_latency_ms: m.latencia_entrada_ms,
        input_latency_max_ms: m.latencia_entrada_max_ms,
        scripts_ms: m.scripts_ms,
        scripts_mean_ms: m.scripts_ms_medio,
        scripts_max_ms: m.scripts_ms_maximo,
    }
}

fn entity_to_proto(e: EntityView) -> proto::Entity {
    proto::Entity {
        id: e.id,
        name: e.nome,
        kind: e.tipo,
        transform: Some(transform_to_proto(&e.transform)),
        alive: e.vivo,
        health: e.vida,
        tags: e.tags,
        props: map_to_proto(&e.props),
    }
}

fn camera_to_proto(c: CameraView) -> proto::Camera {
    proto::Camera {
        id: c.id,
        name: c.nome,
        mode_json: c.modo_json,
        fov_deg: c.fov_deg,
        active: c.ativa,
    }
}

fn history_to_proto(h: &History) -> proto::History {
    proto::History {
        entries: h
            .entradas
            .iter()
            .map(|e| proto::HistoryEntry {
                index: e.indice,
                author: e.autor.as_str().to_string(),
                description: e.descricao.clone(),
                timestamp_ms: e.horario_ms,
                undone: e.desfeita,
            })
            .collect(),
    }
}

pub(crate) fn snapshot_to_proto(s: SnapshotInfo) -> proto::SnapshotInfo {
    proto::SnapshotInfo {
        name: s.nome,
        path: s.caminho.display().to_string(),
        step: s.passo,
        world_years: s.anos_mundo,
        size_bytes: s.tamanho,
        format_version: s.versao_formato,
    }
}

fn replay_to_proto(r: ReplayInfo) -> proto::ReplayInfo {
    proto::ReplayInfo {
        path: r.caminho.display().to_string(),
        seed: r.seed,
        steps: r.passos,
        final_hash: r.hash_final,
    }
}

pub(crate) fn event_to_proto(e: EngineEvent) -> proto::GameEvent {
    proto::GameEvent {
        r#type: e.tipo,
        step: e.passo,
        time_s: e.tempo_s,
        source: e.origem,
        target: e.alvo,
        data: map_to_proto(&e.dados),
        dt: e.dt,
    }
}

fn status_from_proto(s: proto::ScriptStatus) -> ScriptStatus {
    ScriptStatus {
        host: s.host,
        estado: s.state,
        scripts: s.scripts,
        diagnosticos: s
            .diagnostics
            .into_iter()
            .map(|d| ScriptDiagnostic {
                arquivo: d.file,
                linha: d.line,
                coluna: d.column,
                severidade: d.severity,
                codigo: d.code,
                mensagem: d.message,
            })
            .collect(),
        ultima_recarga_ms: s.last_reload_ms,
        recargas: s.reload_count,
        pesados: s.heavy.into_iter().map(|h| (h.name, h.worst_us)).collect(),
    }
}

fn status_to_proto(s: ScriptStatus) -> proto::ScriptStatus {
    proto::ScriptStatus {
        host: s.host,
        state: s.estado,
        scripts: s.scripts,
        diagnostics: s
            .diagnosticos
            .into_iter()
            .map(|d| proto::Diagnostic {
                file: d.arquivo,
                line: d.linha,
                column: d.coluna,
                severity: d.severidade,
                code: d.codigo,
                message: d.mensagem,
            })
            .collect(),
        last_reload_ms: s.ultima_recarga_ms,
        reload_count: s.recargas,
        heavy: s
            .pesados
            .into_iter()
            .map(|(name, worst_us)| proto::HeavyScript { name, worst_us })
            .collect(),
    }
}

fn body_to_proto(b: world::BodyInfo) -> proto::BodyInfo {
    proto::BodyInfo {
        entity: b.entidade,
        bones: b.ossos.into_iter().map(|o| o.0).collect(),
        muscles: b.musculos,
        activations: b.ativacoes,
        tensions: b.tensoes,
        joint_angles: b.angulos.into_iter().map(|a| a.1).collect(),
        center_of_mass: Some(vec3_to_proto(b.centro_massa)),
        pain: b.dor,
        temperature: b.temperatura_nucleo,
        grounded: b.apoio,
    }
}

// ---------------------------------------------------------------------------------------------
// Serviços
// ---------------------------------------------------------------------------------------------

/// Ids das assinaturas de eventos abertas pelo gRPC (fechadas quando o servidor para).
type Assinaturas = Arc<Mutex<Vec<u64>>>;

/// Implementação de todos os serviços sobre a alça da engine.
#[derive(Clone, Debug)]
pub struct Servico {
    pub(crate) h: EngineHandle,
    assinaturas: Assinaturas,
}

impl Servico {
    /// Serviços sobre a alça dada.
    pub fn new(h: EngineHandle) -> Self {
        Self {
            h,
            assinaturas: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) async fn ler<R, F>(&self, f: F) -> Result<R, Status>
    where
        F: FnOnce(&Engine) -> ApiResult<R> + Send + 'static,
        R: Send + 'static,
    {
        Ok(self.h.call(f).await??)
    }

    pub(crate) async fn mudar<R, F>(&self, f: F) -> Result<R, Status>
    where
        F: FnOnce(&mut Engine) -> ApiResult<R> + Send + 'static,
        R: Send + 'static,
    {
        Ok(self.h.call_mut(f).await??)
    }
}

fn autor_metadado<T>(req: &Request<T>) -> Result<Author, Status> {
    let texto = req
        .metadata()
        .get(METADADO_AUTOR)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("script");
    Ok(parse_author(texto)?)
}

pub(crate) fn ok<T>(v: T) -> Result<Response<T>, Status> {
    Ok(Response::new(v))
}

#[tonic::async_trait]
impl proto::engine_server::Engine for Servico {
    async fn get_info(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::EngineInfo>, Status> {
        ok(info_to_proto(self.ler(|e| Ok(e.info())).await?))
    }

    async fn log(&self, r: Request<proto::LogRequest>) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        let nivel = LogLevel::parse(&r.level).ok_or_else(|| {
            Status::invalid_argument(format!(
                "nível de log desconhecido \"{}\" (use trace, debug, info, warn ou error)",
                r.level
            ))
        })?;
        self.ler(move |e| {
            e.log(nivel, &r.source, &r.message);
            Ok(())
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn get_logs(
        &self,
        r: Request<proto::GetLogsRequest>,
    ) -> Result<Response<proto::LogLines>, Status> {
        let r = r.into_inner();
        let minimo = LogLevel::parse(&r.min_level).ok_or_else(|| {
            Status::invalid_argument(format!("nível mínimo desconhecido \"{}\"", r.min_level))
        })?;
        let minimo = if r.min_level.trim().is_empty() {
            LogLevel::Trace
        } else {
            minimo
        };
        let linhas = self.h.logs().lines(r.max_lines as usize, minimo);
        ok(proto::LogLines {
            lines: linhas.into_iter().map(|l| l.to_string()).collect(),
        })
    }
}

#[tonic::async_trait]
impl proto::simulation_server::Simulation for Servico {
    async fn get_state(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::SimState>, Status> {
        ok(state_to_proto(self.ler(|e| Ok(e.state())).await?))
    }

    async fn play(&self, _r: Request<proto::Empty>) -> Result<Response<proto::SimState>, Status> {
        ok(state_to_proto(self.mudar(|e| Ok(e.play())).await?))
    }

    async fn pause(&self, _r: Request<proto::Empty>) -> Result<Response<proto::SimState>, Status> {
        ok(state_to_proto(self.mudar(|e| Ok(e.pause())).await?))
    }

    async fn step(
        &self,
        r: Request<proto::StepRequest>,
    ) -> Result<Response<proto::SimState>, Status> {
        let n = r.into_inner().steps;
        if n > 1_000_000 {
            return Err(Status::invalid_argument(format!(
                "{n} passos de uma vez é demais (máximo 1 000 000)"
            )));
        }
        ok(state_to_proto(self.mudar(move |e| Ok(e.step(n))).await?))
    }

    async fn set_speed(
        &self,
        r: Request<proto::SetSpeedRequest>,
    ) -> Result<Response<proto::SimState>, Status> {
        let v = r.into_inner().speed;
        ok(state_to_proto(self.mudar(move |e| e.set_speed(v)).await?))
    }

    async fn rewind(
        &self,
        r: Request<proto::RewindRequest>,
    ) -> Result<Response<proto::SimState>, Status> {
        let n = r.into_inner().steps;
        ok(state_to_proto(self.mudar(move |e| e.rewind(n)).await?))
    }

    async fn fast_forward(
        &self,
        r: Request<proto::FastForwardRequest>,
    ) -> Result<Response<proto::FastForwardReply>, Status> {
        let r = r.into_inner();
        let nome = (!r.snapshot_name.trim().is_empty()).then_some(r.snapshot_name);
        let res = self
            .mudar(move |e| e.fast_forward(r.years, nome.as_deref()))
            .await?;
        ok(proto::FastForwardReply {
            state: Some(state_to_proto(res.estado)),
            wall_seconds: res.segundos_parede,
            snapshot: res
                .snapshot
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        })
    }

    async fn get_metrics(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::SimMetrics>, Status> {
        ok(metrics_to_proto(self.ler(|e| Ok(e.metrics())).await?))
    }

    async fn read_particles(
        &self,
        r: Request<proto::ReadParticlesRequest>,
    ) -> Result<Response<proto::ParticleBatch>, Status> {
        let r = r.into_inner();
        let caixa = match (&r.min, &r.max) {
            (Some(a), Some(b)) => Some((vec3_from_proto(Some(a)), vec3_from_proto(Some(b)))),
            (None, None) => None,
            _ => {
                return Err(Status::invalid_argument(
                    "caixa incompleta: informe min e max (ou nenhum)",
                ));
            }
        };
        let limite = r.limit as usize;
        let lote = self
            .ler(move |e| Ok(e.read_particles(caixa, limite)))
            .await?;
        ok(proto::ParticleBatch {
            ids: lote.ids,
            positions: lote.posicoes,
            materials: lote.materiais,
            temperatures: lote.temperaturas,
            moistures: lote.umidades,
        })
    }

    async fn open_shared_memory(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::SharedMemoryInfo>, Status> {
        let i = self.mudar(|e| e.open_shared_memory()).await?;
        ok(proto::SharedMemoryInfo {
            path: i.caminho.display().to_string(),
            size_bytes: i.tamanho,
            layout_version: i.versao,
        })
    }
}

#[tonic::async_trait]
impl proto::entities_server::Entities for Servico {
    async fn list(
        &self,
        r: Request<proto::ListEntitiesRequest>,
    ) -> Result<Response<proto::EntityList>, Status> {
        let r = r.into_inner();
        let v = self.ler(move |e| Ok(e.entities(&r.kind, &r.tag))).await?;
        ok(proto::EntityList {
            entities: v.into_iter().map(entity_to_proto).collect(),
        })
    }

    async fn get(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::Entity>, Status> {
        let id = r.into_inner().id;
        ok(entity_to_proto(self.ler(move |e| e.entity(&id)).await?))
    }

    async fn r#move(
        &self,
        r: Request<proto::MoveEntityRequest>,
    ) -> Result<Response<proto::Entity>, Status> {
        let autor = autor_metadado(&r)?;
        let r = r.into_inner();
        let t = transform_from_proto(r.transform.as_ref())?;
        ok(entity_to_proto(
            self.mudar(move |e| e.move_entity(&r.id, t, autor)).await?,
        ))
    }

    async fn despawn(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let id = r.into_inner().id;
        self.mudar(move |e| e.despawn(&id)).await?;
        ok(proto::Empty {})
    }

    async fn inspect_body(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::BodyInfo>, Status> {
        let id = r.into_inner().id;
        ok(body_to_proto(self.ler(move |e| e.inspect_body(&id)).await?))
    }

    async fn send_action(
        &self,
        r: Request<proto::ActionRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        let a = ActionInput {
            entidade: r.entity,
            acao: r.action,
            valor: r.value,
            eixo: Vec2::new(r.x, r.y),
            params: map_from_proto(&r.params),
        };
        self.mudar(move |e| e.send_action(a)).await?;
        ok(proto::Empty {})
    }

    async fn set_muscles(
        &self,
        r: Request<proto::MuscleRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| e.set_muscles(&r.entity, r.activations))
            .await?;
        ok(proto::Empty {})
    }
}

#[tonic::async_trait]
impl proto::scene_server::Scene for Servico {
    async fn apply_ops(
        &self,
        r: Request<proto::ApplyOpsRequest>,
    ) -> Result<Response<proto::ApplyOpsReply>, Status> {
        let r = r.into_inner();
        let autor = parse_author(&r.author)?;
        let jsons: Vec<String> = r.ops.into_iter().map(|o| o.json).collect();
        let unico = r.single_undo_step;
        let res: ApplyResult = self
            .mudar(move |e| e.apply_ops_json(&jsons, autor, unico))
            .await?;
        ok(proto::ApplyOpsReply {
            ids: res.ids,
            history_len: res.tamanho_historico,
        })
    }

    async fn undo(&self, _r: Request<proto::Empty>) -> Result<Response<proto::History>, Status> {
        let h = self.mudar(|e| e.undo()).await?;
        ok(history_to_proto(&h))
    }

    async fn redo(&self, _r: Request<proto::Empty>) -> Result<Response<proto::History>, Status> {
        let h = self.mudar(|e| e.redo()).await?;
        ok(history_to_proto(&h))
    }

    async fn get_history(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::History>, Status> {
        ok(self.ler(|e| Ok(history_to_proto(e.history()))).await?)
    }

    async fn load(
        &self,
        r: Request<proto::SceneFileRequest>,
    ) -> Result<Response<proto::EngineInfo>, Status> {
        let p = r.into_inner().path;
        ok(info_to_proto(self.mudar(move |e| e.load_scene(&p)).await?))
    }

    async fn save(
        &self,
        r: Request<proto::SceneFileRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let p = r.into_inner().path;
        self.mudar(move |e| e.save_scene(&p)).await?;
        ok(proto::Empty {})
    }

    async fn get_text(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::SceneText>, Status> {
        let (path, ron) = self.ler(|e| e.scene_text()).await?;
        ok(proto::SceneText { path, ron })
    }
}

#[tonic::async_trait]
impl proto::cameras_server::Cameras for Servico {
    async fn list(&self, _r: Request<proto::Empty>) -> Result<Response<proto::CameraList>, Status> {
        let v = self.ler(|e| Ok(e.cameras())).await?;
        ok(proto::CameraList {
            cameras: v.into_iter().map(camera_to_proto).collect(),
        })
    }

    async fn upsert(&self, r: Request<proto::Camera>) -> Result<Response<proto::Camera>, Status> {
        let autor = autor_metadado(&r)?;
        let c = r.into_inner();
        let ativar = c.active;
        let v = self
            .mudar(move |e| {
                let v = e.upsert_camera_json(&c.id, &c.name, &c.mode_json, c.fov_deg, autor)?;
                if ativar && !v.ativa {
                    return e.set_active_camera(&c.id, 0.0);
                }
                Ok(v)
            })
            .await?;
        ok(camera_to_proto(v))
    }

    async fn set_active(
        &self,
        r: Request<proto::SetActiveCameraRequest>,
    ) -> Result<Response<proto::Camera>, Status> {
        let r = r.into_inner();
        ok(camera_to_proto(
            self.mudar(move |e| e.set_active_camera(&r.id, r.transition_s))
                .await?,
        ))
    }
}

#[tonic::async_trait]
impl proto::game_server::Game for Servico {
    async fn get_var(
        &self,
        r: Request<proto::VarRequest>,
    ) -> Result<Response<proto::Value>, Status> {
        let nome = r.into_inner().name;
        let v = self
            .ler(move |e| {
                e.var(&nome)
                    .ok_or_else(|| ApiError::not_found(format!("variável \"{nome}\" não existe")))
            })
            .await?;
        ok(value_to_proto(&v))
    }

    async fn set_var(
        &self,
        r: Request<proto::SetVarRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        let valor = r.value.as_ref().and_then(value_from_proto);
        self.mudar(move |e| e.set_var(&r.name, valor)).await?;
        ok(proto::Empty {})
    }

    async fn get_vars(&self, _r: Request<proto::Empty>) -> Result<Response<proto::VarMap>, Status> {
        let m = self.ler(|e| Ok(e.vars())).await?;
        ok(proto::VarMap {
            vars: map_to_proto(&m),
        })
    }

    async fn get_objectives(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::ObjectiveList>, Status> {
        let (objs, outcome) = self.ler(|e| Ok(e.objectives())).await?;
        ok(proto::ObjectiveList {
            objectives: objs
                .into_iter()
                .map(|o| proto::Objective {
                    id: o.id,
                    title: o.titulo,
                    status: o.status.as_str().to_string(),
                    optional: o.opcional,
                    depends_on: o.depende_de,
                })
                .collect(),
            outcome: outcome.as_str().to_string(),
        })
    }

    async fn fire_event(
        &self,
        r: Request<proto::FireEventRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        let dados = map_from_proto(&r.data);
        self.mudar(move |e| e.fire_event(&r.r#type, &r.source, &r.target, dados))
            .await?;
        ok(proto::Empty {})
    }

    async fn evaluate(
        &self,
        r: Request<proto::ConditionRequest>,
    ) -> Result<Response<proto::ConditionReply>, Status> {
        let expr = r.into_inner().expression;
        let res = self.ler(move |e| Ok(e.evaluate_bool(&expr))).await?;
        ok(match res {
            Ok(v) => proto::ConditionReply {
                value: v,
                error: String::new(),
            },
            Err(m) => proto::ConditionReply {
                value: false,
                error: m,
            },
        })
    }
}

#[tonic::async_trait]
impl proto::snapshots_server::Snapshots for Servico {
    async fn save(
        &self,
        r: Request<proto::SnapshotRequest>,
    ) -> Result<Response<proto::SnapshotInfo>, Status> {
        let nome = r.into_inner().name;
        // só a cópia segura a engine; comprimir e gravar é fora dela
        let c = self.mudar(move |e| e.capturar_snapshot(&nome)).await?;
        let s = tokio::task::spawn_blocking(move || c.gravar())
            .await
            .map_err(|e| Status::internal(format!("gravação do snapshot: {e}")))??;
        ok(snapshot_to_proto(s))
    }

    async fn load(
        &self,
        r: Request<proto::SnapshotRequest>,
    ) -> Result<Response<proto::SimState>, Status> {
        let nome = r.into_inner().name;
        ok(state_to_proto(
            self.mudar(move |e| e.load_snapshot(&nome)).await?,
        ))
    }

    async fn list(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::SnapshotList>, Status> {
        let v = self.ler(|e| e.snapshots()).await?;
        ok(proto::SnapshotList {
            snapshots: v.into_iter().map(snapshot_to_proto).collect(),
        })
    }

    async fn start_replay_recording(
        &self,
        r: Request<proto::ReplayRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let p = r.into_inner().path;
        self.mudar(move |e| e.start_replay_recording(&p)).await?;
        ok(proto::Empty {})
    }

    async fn stop_replay_recording(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::ReplayInfo>, Status> {
        ok(replay_to_proto(
            self.mudar(|e| e.stop_replay_recording()).await?,
        ))
    }

    async fn play_replay(
        &self,
        r: Request<proto::ReplayRequest>,
    ) -> Result<Response<proto::ReplayInfo>, Status> {
        let p = r.into_inner().path;
        let res = self.mudar(move |e| e.play_replay(&p)).await?;
        if !res.relatorio.ok() {
            return Err(Status::failed_precondition(format!(
                "replay {}",
                res.relatorio.resumo()
            )));
        }
        ok(replay_to_proto(res.info))
    }
}

#[tonic::async_trait]
impl proto::media_server::Media for Servico {
    async fn screenshot(
        &self,
        r: Request<proto::ScreenshotRequest>,
    ) -> Result<Response<proto::Image>, Status> {
        let r = r.into_inner();
        let req = CaptureRequest {
            camera: r.camera,
            largura: r.width,
            altura: r.height,
            visualizacao: r.debug_view,
        };
        let png = self.ler(move |e| e.screenshot(req)).await?;
        ok(proto::Image {
            width: png.largura,
            height: png.altura,
            png: png.bytes,
        })
    }
}

/// Fluxo de eventos de uma assinatura; soltar encerra a assinatura na hora.
pub struct FluxoEventos {
    rx: mpsc::Receiver<EngineEvent>,
    id: u64,
    hub: EventHub,
    assinaturas: Assinaturas,
}

impl Stream for FluxoEventos {
    type Item = Result<proto::GameEvent, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx
            .poll_recv(cx)
            .map(|o| o.map(|e| Ok(event_to_proto(e))))
    }
}

impl Drop for FluxoEventos {
    fn drop(&mut self) {
        self.assinaturas.lock().retain(|x| *x != self.id);
        self.hub.unsubscribe(self.id);
    }
}

#[tonic::async_trait]
impl proto::events_server::Events for Servico {
    type SubscribeStream = FluxoEventos;

    async fn subscribe(
        &self,
        r: Request<proto::SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let r = r.into_inner();
        let opcoes = SubscribeOptions {
            prefixos: r
                .types
                .into_iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            tick_a_cada: r.tick_every,
            cliente: r.client,
        };
        let sub = self.ler(move |e| Ok(e.subscribe(opcoes))).await?;
        self.assinaturas.lock().push(sub.id);
        ok(FluxoEventos {
            rx: sub.rx,
            id: sub.id,
            hub: self.h.events(),
            assinaturas: self.assinaturas.clone(),
        })
    }
}

#[tonic::async_trait]
impl proto::scripts_server::Scripts for Servico {
    async fn report_status(
        &self,
        r: Request<proto::ScriptStatus>,
    ) -> Result<Response<proto::Empty>, Status> {
        let s = status_from_proto(r.into_inner());
        self.mudar(move |e| {
            e.report_script_status(s);
            Ok(())
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn get_status(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::ScriptStatus>, Status> {
        ok(status_to_proto(self.ler(|e| Ok(e.script_status())).await?))
    }
}
