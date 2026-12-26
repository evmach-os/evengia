//! Sessão de um projeto aberto no editor: a engine em modo Editor (com o capturador de tela do
//! editor e as políticas ONNX dos corpos de IA), a API gRPC local com o host de scripts C#, o
//! servidor MCP HTTP com o anúncio e, quando pedido, o adaptador do ModBridge.

use crate::claude::{CanalClaude, McpEditor};
use api::{
    EngineConfig, EngineHandle, EngineInfo, EngineMode, FrameCapture, GrpcServer, ScriptHostMode,
    ServerConfig,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// O que sobe junto com a engine.
#[derive(Clone, Debug)]
pub struct OpcoesSessao {
    /// API gRPC local (127.0.0.1:47960 ou `EVENGIA_API`).
    pub grpc: bool,
    /// Host de scripts C# (precisa do gRPC).
    pub scripts: bool,
    /// Servidor MCP HTTP.
    pub mcp: bool,
    /// Porta do MCP HTTP.
    pub porta_mcp: u16,
    /// Opção `--modbridge [endereço]` (`Some("")` = sem endereço). O adaptador também sobe com
    /// `EVENGIA_MODBRIDGE` definida ou com a chave `modbridge` no projeto.
    pub modbridge: Option<String>,
    /// Cliente do motor-llm, um só para o editor inteiro (ferramentas do MCP e chat).
    pub motor: motor::Motor,
}

/// Projeto aberto.
pub struct Sessao {
    /// Agente do chat, ou por que não abriu. Primeiro campo: é solto antes do MCP e da engine.
    pub estudio: Result<estudio::Estudio, String>,
    /// Engine.
    pub handle: EngineHandle,
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Informações da sessão na abertura.
    pub info: EngineInfo,
    /// API gRPC.
    pub grpc: Option<GrpcServer>,
    /// Servidor MCP.
    pub mcp: Option<McpEditor>,
    /// Adaptador do ModBridge (Control API), quando pedido.
    pub modbridge: Option<api::ModBridgeServer>,
    /// Avisos da abertura (servidores que não subiram).
    pub avisos: Vec<String>,
    /// Eventos dos passos para o som do jogo no viewport.
    pub fisica: crate::jogar::som::CanalSonoro,
    /// Janela do jogo do projeto (a mesma das ferramentas `jogo_*`).
    pub jogo: mcp::JogoDoProjeto,
    /// Notas da abertura (adaptador do ModBridge no ar, corpos com política ONNX).
    pub notas: Vec<String>,
    /// Cena que é só o fundo do menu, se o projeto tem uma.
    pub menu: Option<CenaDoMenu>,
}

/// Projeto em que a cena inicial é o fundo do menu, e o "Novo jogo" abre outra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CenaDoMenu {
    /// Cena do menu.
    pub cena: String,
    /// Fase que o "Novo jogo" abre.
    pub fase: String,
}

impl CenaDoMenu {
    fn do_projeto(p: &world::Project) -> Option<Self> {
        let pasta = p.raiz.join("ui");
        if !pasta.is_dir() {
            return None;
        }
        let mut ui = ui::UiRuntime::new();
        ui.carregar_pasta(&pasta).ok()?;
        let fase = ui.tema().texto("cena_inicial")?.trim().replace('\\', "/");
        let cena = p.manifesto.cena_inicial.replace('\\', "/");
        let existe = p.resolve(&fase).is_ok_and(|a| a.is_file());
        (!fase.is_empty() && fase != cena && existe).then_some(Self { cena, fase })
    }
}

impl Sessao {
    /// Abre o projeto e sobe os servidores pedidos.
    pub fn abrir(
        projeto: &Path,
        cena: Option<&str>,
        captura: Box<dyn FrameCapture>,
        opcoes: &OpcoesSessao,
        rt: &tokio::runtime::Runtime,
        canal: Arc<CanalClaude>,
    ) -> anyhow::Result<Sessao> {
        let projeto = projeto
            .canonicalize()
            .map(|p| simplificar_caminho(&p))
            .unwrap_or_else(|_| projeto.to_path_buf());
        let mut avisos = Vec::new();
        let escolhas = motor::Escolhas::carregar(&projeto).unwrap_or_else(|e| {
            avisos.push(format!("escolhas de modelo de IA: {e}; usando as do motor"));
            Default::default()
        });
        opcoes.motor.definir_escolhas(escolhas);
        // versão que não abre: dito antes, com o arquivo e o que fazer
        let (p, _) = world::Project::open(&projeto)?;
        let menu = CenaDoMenu::do_projeto(&p);
        // sem cena pedida, a primeira fase: na do menu não há o que jogar
        let cena = cena.or(menu.as_ref().map(|m| m.fase.as_str()));
        let inicial = cena.unwrap_or(&p.manifesto.cena_inicial);
        if let Ok(a) = p.resolve(inicial) {
            crate::app::EditorApp::conferir_versao(crate::versoes::Tipo::Cena, &a, inicial)
                .map_err(anyhow::Error::msg)?;
        }
        let mut cfg = EngineConfig::new(&projeto, EngineMode::Editor);
        cfg.cena = cena.map(str::to_string);
        cfg.captura = Some(captura);
        cfg.scripts = if opcoes.scripts {
            ScriptHostMode::Auto
        } else {
            ScriptHostMode::Off
        };
        // políticas ONNX dos corpos com controlador `ia:<arquivo.onnx>` (também nos mundos
        // refeitos: outra cena, recarregar)
        let fisica = crate::jogar::som::CanalSonoro::default();
        cfg = cfg
            .with_extension_factory(agents::politicas::fabrica())
            .with_extension_factory(fisica.fabrica());
        let handle = EngineHandle::open(cfg)?;
        let info = handle.with(|e| e.info());
        let mut notas = Vec::new();
        if let Some(r) = handle.with(|e| agents::politicas::resumo(e.world())) {
            let m = format!("políticas ONNX: {r}");
            tracing::info!("{m}");
            notas.push(m);
        }
        let grpc = if opcoes.grpc {
            let mut sc = ServerConfig::from_env().unwrap_or_default();
            sc.iniciar_scripts = opcoes.scripts;
            // outro Studio ou um jogo aberto pode estar com a porta padrão
            let mut livre = sc.clone();
            livre.endereco.set_port(0);
            GrpcServer::start(handle.clone(), sc)
                .or_else(|e| {
                    tracing::info!(
                        "API gRPC na porta padrão indisponível ({e}); tentando uma porta livre"
                    );
                    GrpcServer::start(handle.clone(), livre)
                })
                .map_err(|e| {
                    let m = format!("API gRPC não subiu ({e}): sem ferramentas externas por ela");
                    tracing::warn!("{m}");
                    avisos.push(m);
                })
                .ok()
        } else {
            None
        };
        // os scripts rodam aqui dentro, com ou sem a API
        if grpc.is_none() && opcoes.scripts {
            handle.iniciar_scripts(None);
        }
        let configuracoes = handle.with(|e| e.project().manifesto.configuracoes.clone());
        let modbridge = match api::modbridge::start_requested(
            &handle,
            opcoes.modbridge.as_deref(),
            Some(&configuracoes),
            grpc.as_ref().map(|g| g.uri()),
        ) {
            Ok(Some(m)) => {
                notas.push(format!("ModBridge (Control API) em {}", m.uri()));
                Some(m)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!("{e}");
                avisos.push(e);
                None
            }
        };
        let canal_chat = canal.clone();
        let mcp = if opcoes.mcp {
            match McpEditor::iniciar(
                rt,
                &projeto,
                &handle,
                canal,
                opcoes.porta_mcp,
                &opcoes.motor,
            ) {
                Ok(m) => Some(m),
                Err(e) => {
                    let m = format!("servidor MCP não subiu: {e}");
                    tracing::warn!("{m}");
                    avisos.push(m);
                    None
                }
            }
        } else {
            None
        };
        tracing::info!(
            "projeto aberto no editor: {} ({})",
            info.projeto,
            projeto.display()
        );
        let jogo = mcp
            .as_ref()
            .map(|m| m.servidor.jogo().clone())
            .unwrap_or_default();
        let estudio = match &mcp {
            Some(m) => {
                let c = canal_chat.clone();
                abrir_estudio(&projeto, &handle, &m.servidor, &opcoes.motor, move || {
                    c.acordar()
                })
            }
            None => Err("O chat precisa do servidor MCP, desligado nesta sessão.".into()),
        };
        if let Some(m) = &mcp {
            // fecha, pelo custo que o motor informar, o que um processo que caiu deixou reservado
            let (gastos, motor) = (m.servidor.consentimento().clone(), opcoes.motor.clone());
            rt.spawn(async move {
                match gastos.conciliar_pendentes(&motor).await {
                    Ok(0) => {}
                    Ok(n) => tracing::info!("{n} reserva(s) de gasto conciliada(s)"),
                    Err(e) => tracing::warn!("conciliar gastos: {e}"),
                }
            });
        }
        Ok(Sessao {
            estudio,
            fisica,
            jogo,
            handle,
            projeto,
            info,
            grpc,
            mcp,
            modbridge,
            avisos,
            notas,
            menu,
        })
    }

    /// Fecha: servidor MCP (e anúncio), host de scripts (até ~1 s; depois é morto), gRPC e
    /// engine.
    pub fn fechar(mut self, rt: &tokio::runtime::Runtime) {
        self.estudio = Err("projeto fechado".into());
        if let Some(j) = self.jogo.trocar(None) {
            j.fechar();
        }
        if let Some(m) = self.mcp.take() {
            m.encerrar(rt);
        }
        if let Some(mut m) = self.modbridge.take() {
            m.stop();
        }
        if let Some(mut h) = self.handle.with_mut(api::Engine::take_script_host) {
            h.stop(std::time::Duration::from_millis(800));
        }
        if let Some(mut g) = self.grpc.take() {
            g.stop();
        }
        self.handle.shutdown();
        tracing::info!("projeto fechado: {}", self.projeto.display());
    }
}

/// Autor das edições do agente no histórico.
const AUTOR_CHAT: &str = "Estúdio";

fn abrir_estudio(
    projeto: &Path,
    handle: &EngineHandle,
    servidor: &mcp::McpServer,
    motor: &motor::Motor,
    avisar: impl Fn() + Send + Sync + 'static,
) -> Result<estudio::Estudio, String> {
    estudio::Estudio::abrir(
        estudio::Ligacao {
            projeto: projeto.to_path_buf(),
            motor: motor.clone(),
            ferramentas: Arc::new(mcp::Catalogo::novo(servidor, AUTOR_CHAT)),
            desfazer: Arc::new(estudio::DesfazerEngine::novo(
                handle.clone(),
                servidor.desfazer().clone(),
                AUTOR_CHAT,
            )),
            gastos: servidor.consentimento().clone(),
            avisar: Arc::new(avisar),
        },
        estudio::Config::default(),
    )
    .map_err(|e| format!("O chat não abriu: {e}"))
}

/// Tira o prefixo `\\?\` do caminho canônico do Windows (para mostrar e passar adiante).
pub fn simplificar_caminho(p: &Path) -> PathBuf {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\") {
        Some(r) if !r.starts_with("UNC\\") => PathBuf::from(r),
        _ => p.to_path_buf(),
    }
}
