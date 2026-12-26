//! Inicialização do `evengia-mcp` (também usada pelo `evengia mcp` do crate `cli`).
//!
//! - `--http <endereço>`: servidor HTTP próprio (modo headless), até Ctrl+C;
//! - sem `--http`: se `<projeto>/.evengia/editor.json` anunciar um editor vivo, faz a ponte
//!   stdio ↔ HTTP com ele; senão sobe o servidor no próprio processo (modo headless) em stdio.
//!
//! A engine headless entra por [`HeadlessFactory`]: [`EngineHeadless`] abre a engine do projeto
//! (`api::EngineHandle`, modo headless, sob demanda e aquecida em segundo plano) e registra as
//! ferramentas dela ([`crate::EngineToolsProvider`]); o capturador de tela (render) vem de quem
//! tem o render (o `cli`). [`MinimalHeadless`] serve pastas sem projeto (só `engine_info`).

use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;

use api::{EngineConfig, EngineHandle, EngineMode, ExtensionFactory, FrameCapture, ScriptHostMode};

use crate::bridge::{FabricaLocal, OpcoesPonte, Seguir, executar_ponte};
use crate::editor::{AnuncioEditor, pasta_de_editores};
use crate::engine::{EngineToolsProvider, FonteEngine};
use crate::error::McpError;
use crate::http::HttpServer;
use crate::protocol::{VERSAO_REFERENCIA, VERSOES_SUPORTADAS};
use crate::sandbox::{ProjectSandbox, caminho_exibicao};
use crate::server::{McpConfig, McpServer};
use crate::tool::{BoxFuture, ToolDef, ToolGroup, ToolOutput, ToolProvider};

/// Manifesto do projeto (docs/CONTRACTS.md §7), usado para achar a raiz.
pub const MANIFESTO_PROJETO: &str = "projeto.evengia.ron";

/// O que a fábrica recebe para montar a engine headless.
#[derive(Debug, Clone)]
pub struct HeadlessContext {
    /// Raiz canônica do projeto.
    pub projeto: PathBuf,
    /// Sandbox de arquivos do projeto.
    pub sandbox: Arc<ProjectSandbox>,
}

/// Gancho para a engine em modo headless: prepara a engine (sem janela) e devolve os
/// provedores de ferramentas dela, que o servidor registra ao lado das de arquivo.
pub trait HeadlessFactory: Send + Sync {
    /// Modo informado ao Claude e às ferramentas (padrão: `headless`).
    fn modo(&self) -> &str {
        "headless"
    }

    /// Provedores além dos da engine, que não dependem do projeto (os do `estudio`).
    fn extras(&self) -> Vec<Arc<dyn ToolProvider>> {
        Vec::new()
    }

    /// Fábrica para outro projeto aberto no mesmo processo (sem a cena escolhida para este).
    fn para_outro_projeto(&self) -> Arc<dyn HeadlessFactory>;

    /// Sobe a engine e devolve os provedores de ferramentas.
    fn provedores<'a>(
        &'a self,
        contexto: &'a HeadlessContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn ToolProvider>>, McpError>>;
}

/// Cria o capturador de tela da engine headless (implementado por quem tem o render).
pub type FabricaCaptura = Arc<dyn Fn() -> Box<dyn FrameCapture> + Send + Sync>;

/// Cria os provedores que vêm de crates acima deste.
pub type FabricaExtras = Arc<dyn Fn() -> Vec<Arc<dyn ToolProvider>> + Send + Sync>;

/// Cria o cliente do motor-llm de um projeto, com as escolhas de modelo e o `Fiscal` dele.
pub type FabricaMotor = Arc<dyn Fn(&Path) -> motor::Motor + Send + Sync>;

/// Fábrica com a engine de verdade: abre o projeto em modo headless (com voltar no tempo; os
/// scripts C# sobem na primeira execução autorizada) na primeira chamada ou no aquecimento, e expõe as ferramentas da engine. Pasta sem
/// `projeto.evengia.ron`: só `engine_info` (as ferramentas de arquivo continuam).
#[derive(Clone, Default)]
pub struct EngineHeadless {
    captura: Option<FabricaCaptura>,
    cena: Option<String>,
    extensoes: Option<ExtensionFactory>,
    motor: Option<FabricaMotor>,
    extras: Option<FabricaExtras>,
}

impl std::fmt::Debug for EngineHeadless {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineHeadless")
            .field("captura", &self.captura.is_some())
            .field("cena", &self.cena)
            .field("extensoes", &self.extensoes.is_some())
            .field("motor", &self.motor.is_some())
            .finish()
    }
}

impl EngineHeadless {
    /// Sem capturador de tela (as ferramentas de print respondem que não há render).
    pub fn new() -> Self {
        Self::default()
    }

    /// Com capturador de tela.
    pub fn com_captura(mut self, fabrica: FabricaCaptura) -> Self {
        self.captura = Some(fabrica);
        self
    }

    /// Abre esta cena em vez da cena inicial do manifesto.
    pub fn com_cena(mut self, cena: impl Into<String>) -> Self {
        self.cena = Some(cena.into());
        self
    }

    /// Com extensões extras no mundo (as do executável, como as políticas ONNX dos corpos de
    /// IA), também nos mundos refeitos.
    pub fn com_extensoes(mut self, fabrica: ExtensionFactory) -> Self {
        self.extensoes = Some(fabrica);
        self
    }

    /// Com o cliente do motor-llm de cada projeto aberto (também depois de `projeto_abrir`). Sem
    /// ele, o `Motor` fica sem `Fiscal` e só usa modelos desta máquina.
    pub fn com_motor(mut self, fabrica: FabricaMotor) -> Self {
        self.motor = Some(fabrica);
        self
    }

    /// Com provedores de crates acima deste (os do `estudio`).
    pub fn com_extras(mut self, fabrica: FabricaExtras) -> Self {
        self.extras = Some(fabrica);
        self
    }
}

impl HeadlessFactory for EngineHeadless {
    fn extras(&self) -> Vec<Arc<dyn ToolProvider>> {
        self.extras.as_ref().map(|f| f()).unwrap_or_default()
    }

    fn para_outro_projeto(&self) -> Arc<dyn HeadlessFactory> {
        Arc::new(Self {
            cena: None,
            ..self.clone()
        })
    }

    fn provedores<'a>(
        &'a self,
        contexto: &'a HeadlessContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn ToolProvider>>, McpError>> {
        Box::pin(async move {
            let raiz = PathBuf::from(contexto.sandbox.raiz_exibicao());
            let ja_e_projeto = raiz.join(MANIFESTO_PROJETO).is_file();
            if !ja_e_projeto {
                tracing::warn!(
                    "{} não tem {MANIFESTO_PROJETO}: a engine abre depois de `projeto_criar`",
                    raiz.display()
                );
            }
            let captura = self.captura.clone();
            let cena = self.cena.clone();
            let extensoes = self.extensoes.clone();
            let extensoes_ferramentas = extensoes.clone();
            let projeto = raiz.clone();
            let raiz_livro = raiz.clone();
            let motor = self.motor.as_ref().map(|f| f(&raiz));
            let abrir = move || {
                let mut cfg = EngineConfig::new(&raiz, EngineMode::Headless);
                // só ligam quando uma ferramenta de execução pede ([`crate::scripts`])
                cfg.scripts = ScriptHostMode::Auto;
                cfg.voltar_no_tempo = Some((120, 30));
                if let Some(c) = &cena {
                    cfg = cfg.with_scene(c);
                }
                if let Some(f) = &extensoes {
                    cfg = cfg.with_extension_factory(f.clone());
                }
                if let Some(f) = &captura {
                    cfg.captura = Some(f());
                }
                let inicio = std::time::Instant::now();
                let h = EngineHandle::open(cfg).map_err(|e| e.to_string())?;
                tracing::info!(
                    "engine headless aberta em {:.1} s",
                    inicio.elapsed().as_secs_f64()
                );
                Ok(h)
            };
            let fonte = FonteEngine::sem_editor(abrir, Some(projeto));
            if ja_e_projeto {
                fonte.aquecer();
            }
            let mut provedor = EngineToolsProvider::com_fonte(fonte, contexto.sandbox.clone());
            // as ferramentas que abrem outro mundo (`fase_rodar_headless`) usam as mesmas
            // extensões (políticas ONNX)
            if let Some(f) = extensoes_ferramentas {
                provedor = provedor.com_extensoes(f);
            }
            if let Some(m) = motor {
                let (livro, m2) = (crate::Consentimento::do_projeto(&raiz_livro), m.clone());
                tokio::spawn(async move {
                    match livro.conciliar_pendentes(&m2).await {
                        Ok(0) => {}
                        Ok(n) => tracing::info!("{n} reserva(s) de gasto conciliada(s)"),
                        Err(e) => tracing::warn!("conciliar gastos: {e}"),
                    }
                });
                provedor = provedor.com_motor(m);
            }
            let p: Arc<dyn ToolProvider> = Arc::new(provedor);
            Ok(vec![p])
        })
    }
}

/// Fábrica mínima: sem engine, só a ferramenta `engine_info`.
#[derive(Debug, Default, Clone, Copy)]
pub struct MinimalHeadless;

impl HeadlessFactory for MinimalHeadless {
    fn para_outro_projeto(&self) -> Arc<dyn HeadlessFactory> {
        Arc::new(*self)
    }

    fn provedores<'a>(
        &'a self,
        contexto: &'a HeadlessContext,
    ) -> BoxFuture<'a, Result<Vec<Arc<dyn ToolProvider>>, McpError>> {
        Box::pin(async move {
            let provedor: Arc<dyn ToolProvider> = Arc::new(EngineInfoProvider::new(
                &contexto.projeto,
                self.modo(),
                false,
            ));
            Ok(vec![provedor])
        })
    }
}

/// Provedor da ferramenta `engine_info` (grupo Leitura) para quando a engine não está conectada.
#[derive(Debug, Clone)]
pub struct EngineInfoProvider {
    nome_projeto: String,
    pasta_projeto: String,
    modo: String,
    engine_conectada: bool,
}

impl EngineInfoProvider {
    /// Cria o provedor para o projeto.
    pub fn new(projeto: &Path, modo: &str, engine_conectada: bool) -> Self {
        Self {
            nome_projeto: nome_do_projeto(projeto),
            pasta_projeto: caminho_exibicao(projeto),
            modo: modo.to_string(),
            engine_conectada,
        }
    }
}

impl ToolProvider for EngineInfoProvider {
    fn nome(&self) -> &str {
        "engine-info"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let info = self.clone();
        vec![
            ToolDef::new(
                "engine_info",
                ToolGroup::Leitura,
                "Informações da engine",
                "Mostra a versão da engine, o projeto aberto, o modo (editor ou headless), as capacidades \
disponíveis e as revisões do protocolo MCP suportadas.",
                json!({ "type": "object", "properties": {}, "additionalProperties": false }),
                move |_args, ctx| {
                    let info = info.clone();
                    let versao_sessao = ctx.versao_protocolo();
                    async move {
                        let mut capacidades = vec!["mcp.arquivos", "mcp.permissoes", "mcp.historico"];
                        if info.engine_conectada {
                            capacidades.push("engine");
                        }
                        let dados = json!({
                            "engine_version": env!("CARGO_PKG_VERSION"),
                            "api_version": 0,
                            "project_name": info.nome_projeto,
                            "project_dir": info.pasta_projeto,
                            "scene": "",
                            "dim": "",
                            "mode": info.modo,
                            "capabilities": capacidades,
                            "mcp": {
                                "servidor": "evengia",
                                "revisao_sessao": versao_sessao,
                                "revisao_referencia": VERSAO_REFERENCIA,
                                "revisoes_suportadas": VERSOES_SUPORTADAS,
                                "engine_conectada": info.engine_conectada,
                            },
                        });
                        let mut texto = format!(
                            "Evengia {} · projeto \"{}\" em {} · modo {}",
                            env!("CARGO_PKG_VERSION"),
                            info.nome_projeto,
                            info.pasta_projeto,
                            info.modo
                        );
                        if !info.engine_conectada {
                            texto.push_str(
                                "\nA simulação ainda não está conectada a este servidor: por enquanto há as ferramentas de arquivo e de consulta do MCP.",
                            );
                        }
                        Ok(ToolOutput::texto_e_json(texto, dados))
                    }
                },
            )
            .somente_leitura(),
        ]
    }
}

/// Nome do projeto: campo `nome` (ou `name`) do manifesto, senão o nome da pasta.
fn nome_do_projeto(projeto: &Path) -> String {
    let da_pasta = || {
        projeto
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "projeto".into())
    };
    let Ok(texto) = fs::read_to_string(projeto.join(MANIFESTO_PROJETO)) else {
        return da_pasta();
    };
    for campo in ["nome", "name"] {
        let mut resto = texto.as_str();
        while let Some(pos) = resto.find(campo) {
            let antes_ok = resto[..pos]
                .chars()
                .last()
                .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let depois = resto[pos + campo.len()..].trim_start();
            if antes_ok
                && let Some(valor) = depois.strip_prefix(':')
                && let Some(aspas) = valor.trim_start().strip_prefix('"')
                && let Some(fim) = aspas.find('"')
            {
                return aspas[..fim].to_string();
            }
            resto = &resto[pos + campo.len()..];
        }
    }
    da_pasta()
}

/// Opções do `evengia-mcp`.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// Pasta do projeto (`None`: procura `projeto.evengia.ron` a partir da pasta atual, subindo;
    /// se não achar, usa a pasta atual).
    pub projeto: Option<PathBuf>,
    /// Sobe o servidor HTTP próprio neste endereço em vez do stdio.
    pub http: Option<SocketAddr>,
    /// Com `http`, publica `<projeto>/.evengia/editor.json` para que o `evengia-mcp` em stdio
    /// faça a ponte com este processo.
    pub anunciar: bool,
    /// Ignora o editor aberto e atende em modo headless.
    pub forcar_headless: bool,
    /// Atende pelo editor aberto, seja qual for o projeto; sem editor, as ferramentas pedem para
    /// abri-lo.
    pub editor: bool,
    /// Ferramentas na lista do cliente.
    pub perfis: Option<crate::Perfis>,
}

/// Resolve a pasta do projeto.
pub fn descobrir_projeto(informado: Option<PathBuf>) -> Result<PathBuf, McpError> {
    if let Some(p) = informado {
        if !p.is_dir() {
            return Err(McpError::Outro(format!(
                "a pasta do projeto `{}` não existe",
                p.display()
            )));
        }
        return Ok(p);
    }
    let atual = std::env::current_dir()?;
    let mut pasta = Some(atual.as_path());
    while let Some(p) = pasta {
        if p.join(MANIFESTO_PROJETO).is_file() {
            return Ok(p.to_path_buf());
        }
        pasta = p.parent();
    }
    Ok(atual)
}

/// Monta o servidor do modo headless: ferramentas de arquivo, do MCP e as da fábrica.
pub async fn criar_servidor_headless(
    projeto: &Path,
    fabrica: &dyn HeadlessFactory,
) -> Result<McpServer, McpError> {
    criar_servidor_com(projeto, fabrica, None).await
}

async fn criar_servidor_com(
    projeto: &Path,
    fabrica: &dyn HeadlessFactory,
    perfis: Option<crate::Perfis>,
) -> Result<McpServer, McpError> {
    let mut config = McpConfig::new(projeto).modo(fabrica.modo());
    config.perfis = perfis.unwrap_or_default();
    let servidor = McpServer::new(config)?;
    let contexto = HeadlessContext {
        projeto: servidor.sandbox().raiz().to_path_buf(),
        sandbox: servidor.sandbox().clone(),
    };
    for provedor in fabrica.provedores(&contexto).await? {
        servidor.adicionar_provedor(provedor)?;
    }
    for provedor in fabrica.extras() {
        servidor.adicionar_provedor(provedor)?;
    }
    Ok(servidor)
}

/// Executa o `evengia-mcp` com as opções dadas, até o cliente fechar o stdin (ou Ctrl+C no
/// modo `--http`).
pub async fn executar(
    opcoes: LaunchOptions,
    fabrica: Arc<dyn HeadlessFactory>,
) -> Result<(), McpError> {
    if opcoes.editor {
        return seguir_editor(opcoes.perfis, fabrica).await;
    }
    let projeto = descobrir_projeto(opcoes.projeto.clone())?;

    if let Some(endereco) = opcoes.http {
        let servidor =
            criar_servidor_com(&projeto, fabrica.as_ref(), opcoes.perfis.clone()).await?;
        let http = HttpServer::iniciar(servidor.clone(), endereco).await?;
        tracing::info!(
            "evengia-mcp: servidor HTTP em {} (projeto {}); Ctrl+C encerra",
            http.url(),
            servidor.sandbox().raiz_exibicao()
        );
        let anuncio = if opcoes.anunciar {
            Some(AnuncioEditor::publicar(
                servidor.sandbox().raiz(),
                http.endereco(),
            )?)
        } else {
            None
        };
        tokio::signal::ctrl_c().await?;
        tracing::info!("evengia-mcp: encerrando o servidor HTTP");
        drop(anuncio);
        return http.encerrar().await;
    }

    if opcoes.forcar_headless {
        let servidor =
            criar_servidor_com(&projeto, fabrica.as_ref(), opcoes.perfis.clone()).await?;
        tracing::info!(
            "evengia-mcp: modo headless em stdio (projeto {})",
            servidor.sandbox().raiz_exibicao()
        );
        ligar_troca_de_projeto(&servidor, fabrica.para_outro_projeto());
        return servidor.serve_stdio().await;
    }

    let do_projeto = projeto.clone();
    let local: FabricaLocal = Arc::new(move || {
        let (fabrica, projeto) = (fabrica.clone(), do_projeto.clone());
        Box::pin(async move {
            let servidor = criar_servidor_headless(&projeto, fabrica.as_ref()).await?;
            ligar_troca_de_projeto(&servidor, fabrica.para_outro_projeto());
            tracing::info!(
                "evengia-mcp: modo headless (projeto {})",
                servidor.sandbox().raiz_exibicao()
            );
            Ok(servidor)
        })
    });
    executar_ponte(
        OpcoesPonte {
            seguir: Seguir::Projeto(projeto),
            editores: pasta_de_editores(),
            local,
            perfis: opcoes.perfis,
            sem_editor: None,
        },
        tokio::io::stdin(),
        crate::stdio::saida_do_protocolo(),
    )
    .await
}

/// `--editor`: segue o editor aberto por último, também quando ele troca de projeto.
async fn seguir_editor(
    perfis: Option<crate::Perfis>,
    fabrica: Arc<dyn HeadlessFactory>,
) -> Result<(), McpError> {
    let vazio = std::env::temp_dir().join(format!("evengia-mcp-{}", std::process::id()));
    fs::create_dir_all(&vazio)?;
    let r = executar_ponte(
        OpcoesPonte {
            seguir: Seguir::Qualquer,
            editores: pasta_de_editores(),
            local: servidor_de_espera(vazio.clone(), move || fabrica.extras()),
            perfis,
            sem_editor: Some(SEM_EDITOR.into()),
        },
        tokio::io::stdin(),
        crate::stdio::saida_do_protocolo(),
    )
    .await;
    let _ = fs::remove_dir_all(vazio);
    r
}

/// O que as ferramentas respondem em `--editor` enquanto não há editor.
pub const SEM_EDITOR: &str = "Nenhum projeto aberto no editor da Evengia. Peça ao usuário para abrir o editor (`evengia-editor`) com um projeto, e repita a chamada: a ligação é automática. `guia` já funciona.";

/// Servidor com a lista completa de ferramentas e nenhum projeto: o cliente vê o que existe antes de
/// o editor abrir. Quem responde às chamadas é a ponte.
pub fn servidor_de_espera(
    vazio: PathBuf,
    extras: impl Fn() -> Vec<Arc<dyn ToolProvider>> + Send + Sync + 'static,
) -> FabricaLocal {
    Arc::new(move || {
        let (vazio, extras) = (vazio.clone(), extras());
        Box::pin(async move {
            let mut cfg = McpConfig::new(vazio).modo("sem editor aberto");
            cfg.historico_em_arquivo = false;
            cfg.permissoes_em_arquivo = false;
            let servidor = McpServer::new(cfg)?;
            let fonte = FonteEngine::sob_demanda(|| Err("nenhum editor aberto".into()));
            servidor.adicionar_provedor(Arc::new(EngineToolsProvider::com_fonte(
                fonte,
                servidor.sandbox().clone(),
            )))?;
            for p in extras {
                servidor.adicionar_provedor(p)?;
            }
            Ok(servidor)
        })
    })
}

/// No modo headless em stdio, `projeto_abrir` monta um servidor para o outro projeto, que assume a
/// conexão.
fn ligar_troca_de_projeto(servidor: &McpServer, fabrica: Arc<dyn HeadlessFactory>) {
    let fraco = servidor.fraco();
    servidor.definir_troca_de_projeto(Arc::new(move |pasta| {
        let (fraco, fabrica) = (fraco.clone(), fabrica.clone());
        Box::pin(async move {
            let novo = criar_servidor_headless(&pasta, fabrica.as_ref())
                .await
                .map_err(|e| e.to_string())?;
            ligar_troca_de_projeto(&novo, fabrica);
            let raiz = novo.sandbox().raiz_exibicao().to_string();
            fraco
                .obter()
                .ok_or("o servidor está encerrando")?
                .definir_sucessor(novo);
            Ok(format!(
                "Projeto {raiz} aberto; as próximas chamadas já são nele."
            ))
        })
    }));
}
