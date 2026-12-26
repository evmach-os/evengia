//! Adaptador nativo do ModBridge: a engine serve o **Control API** do ModBridge
//! (`proto/modbridge/v1/control.proto`, protocolo 1.9) dentro do próprio processo — sem shim e
//! sem Game Link —, em `127.0.0.1:47910` (`EVENGIA_MODBRIDGE`; só loopback). O host C# do
//! ModBridge conecta com `MODBRIDGE_CONTROL=tcp://127.0.0.1:47910` e os cérebros, scripts e
//! exemplos dele rodam sobre a engine.
//!
//! Nos executáveis o adaptador sobe com `--modbridge [endereço]` (`evengia-runtime`,
//! `evengia-editor`, `evengia servidor`), com `EVENGIA_MODBRIDGE` definida ou com
//! `configuracoes: {"modbridge": true}` (ou o endereço) no `projeto.evengia.ron`
//! ([`start_requested`]); o endereço aberto aparece no log.
//!
//! - **Sessão**: uma só, `evengia-1` (`game = "evengia"`), com as capacidades que a engine
//!   suporta de fato (lista em [`capabilities`]) e as extras `sim.batch_agents`,
//!   `sim.snapshot`, `sim.fast_forward` e `sim.genome` (os parâmetros apontam para a API da
//!   engine, onde estão o pool headless, os snapshots, as eras e as definições de corpo).
//! - **Papéis**: jogador = entidade com a etiqueta `jogador`/`player` (o local é o jogador da
//!   regra de jogo, ou o primeiro); companheiro = etiqueta `companion`/`companheiro`; NPC =
//!   etiqueta `npc` (ou corpo com controlador de IA).
//! - **Convenções**: metros, graus, milissegundos, ids string; yaw 0 = +Z, horário visto de
//!   cima (como o Minecraft); Y para cima.
//! - **Movimento** e **navegação** pela extensão `nav` ([`crate::navegacao`]); fala = evento
//!   `dialog.line`; animação = `anim.play`; percepção pelos sentidos do `world` com FOV, alcance
//!   e oclusão.
//! - **Entrada** ([`entrada`]): `Input.*` é um teclado, um mouse e um controle virtuais que passam
//!   pelo mapa de controles do projeto e viram ações do protagonista. Menus, texto e ponteiro na
//!   tela dependem da janela e não são alcançados.
//! - **Primitivas** ([`tarefas`]): `player.autopilot`, `player.tasks` e as ações do companheiro
//!   (`break_block`, `walk`, `pick_up`, `craft`, `interact`, `wait`) só executam; quem decide aonde ir e
//!   o que quebrar é o host. As longas têm andamento, interrupção, tempo máximo e motivo de falha.
//!   Blocos são células de 1 m com partículas sólidas ([`materia`]); receitas, comida e itens do chão
//!   vêm das regras do jogo ([`receitas`]); `World.GetObjects` lista o que dá para usar
//!   ([`objetos`]).
//! - **Captura contínua** ([`captura`]): `media.screen` publica em `Local\\ModBridge.Frames` e
//!   `media.audio` ([`audio`]), quando a sessão toca som, em `Local\\ModBridge.Audio`.
//! - **Aposentadas no 1.8** (sempre `UNIMPLEMENTED`): `mine`, `explore`, `obtain`, `staircase` e `scan`.
//! - **Não suportado** (capacidade não declarada → `UNIMPLEMENTED`): `world.blocks` (a matéria é
//!   contínua; ver [`materia`]), `companion.abilities`, `companion.appearance`, `companion.voice`,
//!   clipes de áudio e de vídeo, replay de vídeo, print em JPEG e o serviço `Listening`.
//!
//! Tudo que muda o mundo passa pela [`crate::Engine`] (entradas gravadas no replay).

mod audio;
mod captura;
pub mod conv;
mod entrada;
mod eventos;
mod materia;
mod memoria;
mod objetos;
mod receitas;
mod servicos;
mod tarefas;

/// Código gerado do Control API do ModBridge (`modbridge.v1`).
#[allow(missing_docs, clippy::all, clippy::pedantic)]
pub mod proto {
    tonic::include_proto!("modbridge.v1");
}

use crate::engine::Engine;
use crate::error::{ApiError, ApiResult};
use crate::grpc::{MAX_MENSAGEM, parse_address};
use crate::handle::EngineHandle;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use world::{Value, ValueMap};

/// Variável de ambiente com o endereço do adaptador (`tcp://127.0.0.1:porta`).
pub const ENV_MODBRIDGE: &str = "EVENGIA_MODBRIDGE";
/// Porta padrão.
pub const PORTA_PADRAO_MODBRIDGE: u16 = 47910;
/// Id da sessão.
pub const ID_SESSAO: &str = "evengia-1";
/// Nome do jogo.
pub const JOGO: &str = "evengia";
/// Versão do protocolo do ModBridge implementada.
pub const PROTOCOLO: (u32, u32) = (1, 9);

/// Configuração do adaptador.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModBridgeConfig {
    /// Endereço (loopback). Porta 0 = escolhida pelo sistema.
    pub endereco: SocketAddr,
    /// Endereço da API gRPC da engine (`tcp://...`), anunciado nas capacidades `sim.*`.
    pub evengia_api: Option<String>,
}

impl Default for ModBridgeConfig {
    fn default() -> Self {
        Self {
            endereco: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), PORTA_PADRAO_MODBRIDGE),
            evengia_api: None,
        }
    }
}

impl ModBridgeConfig {
    /// Endereço de `EVENGIA_MODBRIDGE` (ou o padrão).
    pub fn from_env() -> ApiResult<Self> {
        let mut c = Self::default();
        if let Ok(v) = std::env::var(ENV_MODBRIDGE)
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

    /// Decide se um executável (runtime, editor, `evengia servidor`) sobe o adaptador, e onde.
    ///
    /// - `opcao`: a opção `--modbridge [endereço]` (`None` = não veio; `Some("")` = veio sem
    ///   endereço);
    /// - `projeto`: as `configuracoes` do `projeto.evengia.ron`, com a chave
    ///   [`CHAVE_PROJETO`] (`true` ou o endereço, `"tcp://127.0.0.1:47910"`).
    ///
    /// Liga com a opção, com `EVENGIA_MODBRIDGE` definida ou com a chave do projeto. Endereço:
    /// o da opção; senão o de `EVENGIA_MODBRIDGE`; senão o do projeto; senão 127.0.0.1:47910.
    /// `Ok(None)` = desligado.
    pub fn requested(opcao: Option<&str>, projeto: Option<&ValueMap>) -> ApiResult<Option<Self>> {
        let env = std::env::var(ENV_MODBRIDGE)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let (ligado_projeto, endereco_projeto) = match projeto.and_then(|c| c.get(CHAVE_PROJETO)) {
            Some(Value::Bool(b)) => (*b, None),
            Some(Value::Text(t)) if t.trim().is_empty() => (true, None),
            Some(Value::Text(t)) => (true, Some(t.trim().to_string())),
            Some(outro) => {
                return Err(ApiError::invalid(format!(
                    "configuracoes.{CHAVE_PROJETO} do projeto: use true/false ou o endereço (\"tcp://127.0.0.1:{PORTA_PADRAO_MODBRIDGE}\"), não {outro:?}"
                )));
            }
            None => (false, None),
        };
        let opcao = opcao.map(str::trim);
        if opcao.is_none() && env.is_none() && !ligado_projeto {
            return Ok(None);
        }
        let mut c = Self::default();
        if let Some(e) = opcao
            .filter(|o| !o.is_empty())
            .map(str::to_string)
            .or(env)
            .or(endereco_projeto)
        {
            c.endereco = parse_address(&e)?;
        }
        Ok(Some(c))
    }
}

/// Chave das `configuracoes` do `projeto.evengia.ron` que liga o adaptador nos executáveis
/// (`true` ou o endereço). Ver [`ModBridgeConfig::requested`].
pub const CHAVE_PROJETO: &str = "modbridge";

/// Sobe o adaptador se o executável, a variável ou o projeto pedirem (ver
/// [`ModBridgeConfig::requested`]). `evengia_api` = endereço da API gRPC da engine (anunciado
/// nas capacidades `sim.*`). `Ok(None)` = não pedido; `Err` = pedido e não subiu (o executável
/// segue sem ele e mostra a mensagem).
pub fn start_requested(
    handle: &EngineHandle,
    opcao: Option<&str>,
    projeto: Option<&ValueMap>,
    evengia_api: Option<String>,
) -> Result<Option<ModBridgeServer>, String> {
    let Some(mut cfg) = ModBridgeConfig::requested(opcao, projeto)
        .map_err(|e| format!("adaptador do ModBridge: {e}"))?
    else {
        return Ok(None);
    };
    cfg.evengia_api = evengia_api;
    let endereco = cfg.endereco;
    ModBridgeServer::start(handle.clone(), cfg)
        .map(Some)
        .map_err(|e| format!("adaptador do ModBridge em {endereco} não subiu: {e}"))
}

/// Estado compartilhado do adaptador.
pub(crate) struct Adaptador {
    pub(crate) h: EngineHandle,
    pub(crate) conectada_em_ms: i64,
    pub(crate) instancia: String,
    pub(crate) evengia_api: Option<String>,
    pub(crate) percepcao_padrao: Mutex<proto::PerceptionParams>,
    pub(crate) percepcao: Mutex<BTreeMap<String, proto::PerceptionParams>>,
    pub(crate) eventos: broadcast::Sender<proto::Event>,
    pub(crate) atualizacoes: AtomicUsize,
    pub(crate) parar: AtomicBool,
    /// Trava sempre depois da engine (nunca pegue a engine com ela presa).
    pub(crate) tarefas: Mutex<tarefas::Tarefas>,
    pub(crate) entrada: entrada::Entrada,
    pub(crate) captura: captura::Captura,
    pub(crate) audio: audio::Audio,
}

impl Adaptador {
    /// Parâmetros de percepção de um observador.
    pub(crate) fn params(&self, id: &str) -> proto::PerceptionParams {
        self.percepcao
            .lock()
            .get(id)
            .copied()
            .unwrap_or_else(|| *self.percepcao_padrao.lock())
    }

    /// Capacidades da sessão: as da engine e o áudio, que se lê pela alça.
    pub(crate) fn capacidades(&self, e: &Engine) -> Vec<proto::Capability> {
        let mut v = capabilities(e, self.evengia_api.as_deref());
        if self.audio.disponivel(&self.h) {
            v.push(cap(
                "media.audio",
                &[
                    ("mapping", conv::texto(audio::MAPEAMENTO)),
                    ("format", conv::texto("f32le")),
                ],
            ));
            v.sort_by(|a, b| a.name.cmp(&b.name));
        }
        v
    }

    /// Estado da captura de tela e de áudio.
    pub(crate) fn midia(&self) -> proto::MediaStatus {
        let mut s = self.captura.estado();
        self.audio.estado(&mut s);
        s
    }

    /// Manda eventos aos assinantes.
    pub(crate) fn publicar(&self, eventos: impl IntoIterator<Item = proto::Event>) {
        for ev in eventos {
            // erro = ninguém assinando
            let _ = self.eventos.send(ev);
        }
    }

    /// Começa uma ação longa (com a engine presa).
    pub(crate) fn iniciar_tarefa(
        &self,
        e: &mut Engine,
        id: &str,
        quem: tarefas::Quem,
        t: tarefas::Tarefa,
    ) {
        let ev = self.tarefas.lock().iniciar(e, id, quem, t);
        self.publicar(ev);
    }

    /// Interrompe a ação da entidade, se houver (com a engine presa). Devolve o nome dela.
    pub(crate) fn cancelar_tarefa(
        &self,
        e: &mut Engine,
        id: &str,
        motivo: &str,
    ) -> Option<&'static str> {
        let (acao, ev) = self.tarefas.lock().cancelar(e, id, motivo)?;
        self.publicar(ev);
        Some(acao)
    }

    /// Larga tudo o que o adaptador mantinha no mundo (tarefas e teclas apertadas).
    fn largar(&self) {
        self.captura.parar();
        self.audio.parar();
        if self.h.is_shutdown() || (self.tarefas.lock().vazia() && !self.entrada.apertada()) {
            return;
        }
        self.h.with_mut(|e| {
            let ev = self.tarefas.lock().cancelar_todas(e, tarefas::INTERROMPIDA);
            self.publicar(ev);
            if let Err(x) = self.entrada.soltar_tudo(e) {
                tracing::debug!("ModBridge: soltar a entrada: {x}");
            }
        });
    }
}

fn cap(nome: &str, params: &[(&str, proto::Value)]) -> proto::Capability {
    proto::Capability {
        name: nome.to_string(),
        version: 1,
        params: params
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    }
}

fn lista(v: &[&str]) -> proto::Value {
    conv::valor(&Value::List(
        v.iter().map(|x| Value::Text(x.to_string())).collect(),
    ))
}

/// Capacidades declaradas pela sessão da engine (nomes do catálogo do ModBridge + `sim.*`), menos
/// `media.audio`, que o servidor soma quando a sessão toca som.
pub fn capabilities(e: &Engine, evengia_api: Option<&str>) -> Vec<proto::Capability> {
    use conv::{booleano, inteiro, texto};
    let api = texto(evengia_api.unwrap_or(""));
    let mut v = vec![
        cap("player.query", &[]),
        cap("player.movement", &[]),
        cap(
            "player.look",
            &[
                (
                    "convention",
                    texto(
                        "yaw 0 = +Z, cresce no sentido horário visto de cima (90 = -X); pitch -90 = para cima, +90 = para baixo; Y para cima",
                    ),
                ),
                ("smooth", booleano(false)),
            ],
        ),
        cap("player.jump", &[]),
        cap("player.teleport", &[]),
        cap("player.use_item", &[("acao", texto("interagir"))]),
        cap("player.attack", &[("acao", texto("atacar"))]),
        cap(
            "player.chat",
            &[(
                "comandos",
                texto(
                    "/tp x y z, /hora <0-24>, /tempo <clear|rain|thunder>, /snapshot <salvar|carregar> <nome>, /eras <anos>",
                ),
            )],
        ),
        cap(
            "player.inventory",
            &[("hotbar", inteiro(conv::SLOTS_BARRA as i64))],
        ),
        cap("player.equip", &[]),
        cap(
            "world.query",
            &[("up_axis", texto("y")), ("day_start_hour", inteiro(0))],
        ),
        cap("world.time", &[]),
        cap(
            "world.weather",
            &[("duracao", texto("ignorada: o clima segue a simulação"))],
        ),
        cap(
            "world.block",
            &[(
                "formato",
                texto(
                    "material da Evengia (pedra, terra, areia, madeira, agua...) ou minecraft:<id> comum; ar/air = tira as partículas do cubo de 1 m",
                ),
            )],
        ),
        cap(
            "world.spawn",
            &[(
                "tipos",
                texto(
                    "npc, companheiro, marcador:<tipo>, prefab:<caminho>, corpo:<espécie>, asset:<caminho>, gerador:<tipo>; outro nome (zombie, minecraft:villager) vira um NPC desse tipo",
                ),
            )],
        ),
        cap("world.despawn", &[]),
        cap("entity.parameters", &[]),
        cap("npc.query", &[]),
        cap(
            "npc.move_to",
            &[(
                "navegacao",
                texto("nav (caminho por região, refeito com o Sim)"),
            )],
        ),
        cap("npc.follow", &[]),
        cap("npc.attack", &[]),
        cap("npc.look_at", &[]),
        cap("npc.animation", &[("evento", texto("anim.play"))]),
        cap("npc.say", &[("evento", texto("dialog.line"))]),
        cap("companion.spawn", &[]),
        cap(
            "companion.control",
            &[
                (
                    "walk_default_arrive_m",
                    conv::real(tarefas::CHEGADA_PADRAO as f64),
                ),
                (
                    "sem_suporte",
                    texto("follow não teleporta; a cor de expression.skin só fica guardada"),
                ),
            ],
        ),
        cap("companion.inventory", &[]),
        cap("perception.vision", &[]),
        cap("perception.hearing", &[]),
        cap("events.entity", &[]),
        cap("events.perception", &[]),
        cap("events.companion", &[]),
        cap(
            "sim.batch_agents",
            &[
                ("evengia_api", api.clone()),
                (
                    "memoria_compartilhada",
                    texto(&e.shared_memory_path().display().to_string()),
                ),
                (
                    "pool",
                    texto("api::HeadlessPool (N mundos em paralelo, reinício por snapshot)"),
                ),
            ],
        ),
        cap(
            "sim.snapshot",
            &[
                ("evengia_api", api.clone()),
                ("pasta", texto(&e.snapshots_dir().display().to_string())),
                (
                    "chat",
                    texto("/snapshot salvar <nome> | /snapshot carregar <nome>"),
                ),
            ],
        ),
        cap(
            "sim.fast_forward",
            &[
                ("evengia_api", api.clone()),
                ("chat", texto("/eras <anos>")),
            ],
        ),
        cap(
            "sim.genome",
            &[
                ("evengia_api", api),
                (
                    "formato",
                    texto(
                        "def do corpo (species, height, mass, proportions, seed) em SpawnEntity extra.def com type corpo:<espécie>",
                    ),
                ),
            ],
        ),
    ];
    v.push(cap(
        "world.objects",
        &[
            ("max_radius_m", conv::real(objetos::RAIO_MAX)),
            ("default_radius_m", conv::real(objetos::RAIO_PADRAO)),
            ("max_limit", inteiro(objetos::LIMITE_MAX as i64)),
            ("kinds", lista(objetos::KINDS)),
        ],
    ));
    if e.nav_metrics().is_some() {
        let usa = |tags: &[&str]| receitas::usa_algo(e, tags);
        let blocos = texto(
            "células de 1 m com partículas sólidas; 1 item do material por bloco; sem ferramentas; chão estático e terreno sem partículas não são blocos",
        );
        v.push(cap("npc.goals", &[("metas", texto("só as em curso"))]));
        // as ações que dependem do jogo só entram se ele as tiver
        let mut autopilot = vec!["walk", "mine_block", "place", "collect", "activate", "stop"];
        if receitas::existe(e, conv::TAGS_JOGADOR, true) {
            autopilot.push("eat");
        }
        v.push(cap(
            "player.autopilot",
            &[
                ("actions", lista(&autopilot)),
                ("reach_m", conv::real(materia::ALCANCE as f64)),
                ("blocos", blocos.clone()),
            ],
        ));
        let mut tarefas = vec!["path", "stop"];
        if receitas::existe(e, conv::TAGS_JOGADOR, false) {
            tarefas.extend(["craft", "smelt"]);
        }
        v.push(cap("player.tasks", &[("actions", lista(&tarefas))]));
        v.push(cap(
            "companion.dig",
            &[
                ("reach_m", conv::real(materia::ALCANCE as f64)),
                ("blocos", blocos),
            ],
        ));
        if receitas::existe(e, conv::TAGS_COMPANHEIRO, false) {
            v.push(cap(
                "companion.craft",
                &[
                    (
                        "receitas",
                        texto("GameRules::receitas e interações que trocam itens"),
                    ),
                    ("sem_suporte", texto("place com pick_up_after")),
                ],
            ));
        }
        if usa(conv::TAGS_COMPANHEIRO) {
            v.push(cap("companion.interact", &[]));
        }
    }
    if entrada::disponivel(e).is_ok() {
        let alcance = texto("ações do jogo (contexto jogo); sem menus, texto nem ponteiro na tela");
        for nome in ["input.keyboard", "input.mouse", "input.gamepad"] {
            v.push(cap(nome, &[("alcance", alcance.clone())]));
        }
    }
    if cfg!(windows) && e.has_capture() {
        v.push(cap(
            "media.screen",
            &[("mapping", texto(captura::MAPEAMENTO))],
        ));
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

/// Servidor do Control API do ModBridge (thread própria com runtime tokio). Soltar = parar.
pub struct ModBridgeServer {
    endereco: SocketAddr,
    parar: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
    adaptador: Arc<Adaptador>,
}

impl std::fmt::Debug for ModBridgeServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModBridgeServer")
            .field("endereco", &self.endereco)
            .finish()
    }
}

impl ModBridgeServer {
    /// Abre a porta e serve o Control API sobre a engine.
    pub fn start(handle: EngineHandle, cfg: ModBridgeConfig) -> ApiResult<ModBridgeServer> {
        if !cfg.endereco.ip().is_loopback() {
            return Err(ApiError::denied(format!(
                "o adaptador do ModBridge só escuta em loopback; recusado {}",
                cfg.endereco
            )));
        }
        let ouvinte = std::net::TcpListener::bind(cfg.endereco).map_err(|e| {
            ApiError::precondition(format!("não foi possível abrir {}: {e}", cfg.endereco))
        })?;
        ouvinte
            .set_nonblocking(true)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let endereco = ouvinte
            .local_addr()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let (tx, _) = broadcast::channel(4096);
        let adaptador = Arc::new(Adaptador {
            h: handle,
            conectada_em_ms: conv::agora_ms(),
            instancia: format!("evengia-{}", std::process::id()),
            evengia_api: cfg.evengia_api.clone(),
            percepcao_padrao: Mutex::new(conv::percepcao_padrao()),
            percepcao: Mutex::new(BTreeMap::new()),
            eventos: tx,
            atualizacoes: AtomicUsize::new(0),
            parar: AtomicBool::new(false),
            tarefas: Mutex::new(tarefas::Tarefas::default()),
            entrada: entrada::Entrada::default(),
            captura: captura::Captura::default(),
            audio: audio::Audio::default(),
        });
        let (parar_tx, parar_rx) = oneshot::channel::<()>();
        let (pronto_tx, pronto_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let a2 = adaptador.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-modbridge".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .thread_name("evengia-modbridge-rt")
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
                    let ponte = tokio::spawn(eventos::ponte(a2.clone()));
                    let _ = pronto_tx.send(Ok(()));
                    let (graca_tx, graca_rx) = oneshot::channel::<()>();
                    let servidor =
                        servicos::rotas(a2.clone()).serve_with_incoming_shutdown(entrada, async {
                            let _ = parar_rx.await;
                            let _ = graca_tx.send(());
                        });
                    tokio::pin!(servidor);
                    tokio::select! {
                        r = &mut servidor => {
                            if let Err(e) = r {
                                tracing::error!("ModBridge: servidor parou com erro: {e}");
                            }
                        }
                        _ = async {
                            if graca_rx.await.is_ok() {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                            } else {
                                std::future::pending::<()>().await;
                            }
                        } => {
                            tracing::debug!("ModBridge: conexões ainda abertas fechadas à força");
                        }
                    }
                    ponte.abort();
                });
                rt.shutdown_timeout(Duration::from_millis(500));
            })
            .map_err(|e| ApiError::internal(format!("thread do ModBridge: {e}")))?;
        match pronto_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(ApiError::internal(format!("ModBridge: {e}"))),
            Err(_) => return Err(ApiError::internal("o adaptador do ModBridge não subiu")),
        }
        tracing::info!("Control API do ModBridge em tcp://{endereco} (sessão {ID_SESSAO})");
        Ok(ModBridgeServer {
            endereco,
            parar: Some(parar_tx),
            thread: Some(thread),
            adaptador,
        })
    }

    /// Endereço aberto.
    pub fn local_addr(&self) -> SocketAddr {
        self.endereco
    }

    /// Endereço no formato do `MODBRIDGE_CONTROL` (`tcp://127.0.0.1:porta`).
    pub fn uri(&self) -> String {
        format!("tcp://{}", self.endereco)
    }

    /// Endereço HTTP para clientes tonic.
    pub fn http_uri(&self) -> String {
        format!("http://{}", self.endereco)
    }

    /// Para o servidor: fecha os fluxos de eventos e espera as chamadas em curso (até 2 s).
    pub fn stop(&mut self) {
        let Some(p) = self.parar.take() else {
            return;
        };
        self.adaptador
            .parar
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = p.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.adaptador.largar();
        tracing::info!("Control API do ModBridge em tcp://{} parado", self.endereco);
    }
}

impl Drop for ModBridgeServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Mensagens do status gRPC no padrão do ModBridge (erros da API).
pub(crate) fn status(e: ApiError) -> tonic::Status {
    e.to_status()
}

/// Tamanho máximo de mensagem do adaptador.
pub(crate) const MAX_MSG: usize = MAX_MENSAGEM;
