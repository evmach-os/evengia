//! Ferramentas da engine: [`EngineToolsProvider`] expõe as operações da `api`
//! ([`api::EngineHandle`]) como ferramentas MCP, por grupo de permissão.
//!
//! Regras:
//! - toda alteração de cena entra no desfazer e no histórico do `world` com o autor
//!   `Author::Claude` (o histórico do MCP também registra a chamada, marcada "Claude");
//! - caminhos de arquivo passam pela [`ProjectSandbox`] (fora do projeto ou em área protegida é
//!   recusado), além da checagem da própria engine;
//! - **regra de crescimento**: toda operação nova da `api` ganha a sua ferramenta aqui, no grupo
//!   certo, na mesma fase em que é criada.
//!
//! A engine pode estar pronta (o editor passa o `EngineHandle` dele) ou ser aberta sob demanda
//! ([`FonteEngine::sob_demanda`], modo headless): as ferramentas aparecem na hora e a primeira
//! chamada espera a abertura terminar.

mod assets;
mod blender;
mod cena;
mod conferir;
mod criacao;
mod execucao;
#[cfg(feature = "ia")]
mod ia;
mod jogo;
mod jogo_real;
mod kit;
mod leitura;
mod modelagem;
pub(crate) mod mudancas;
mod objetos;
mod projeto;
mod prontos;
mod som;
mod tarefas;
#[cfg(test)]
mod testes_escrita;
mod tratar;
mod util;
mod validacao;
mod visao;

#[cfg(feature = "ia")]
pub use ia::construir_rascunho;

use std::future::Future;
use std::sync::Arc;

use api::{ApiError, ApplyResult, Engine, EngineHandle, ExtensionFactory};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::OnceCell;
use world::{Author, SceneOp};

use crate::sandbox::ProjectSandbox;
use crate::tool::{
    ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput, ToolProvider, ToolResult,
};

/// Única ferramenta que pode passar sem confirmação numa pasta ainda sem projeto ([`crate::criacao_livre`]).
pub(crate) const PROJETO_CRIAR: &str = "projeto_criar";

type Abridor = Box<dyn FnOnce() -> Result<EngineHandle, String> + Send>;

/// De onde vem a engine das ferramentas: pronta ou aberta na primeira necessidade.
pub struct FonteEngine {
    celula: OnceCell<Result<EngineHandle, String>>,
    abridor: Mutex<Option<Abridor>>,
    /// Engine sem editor: projeto cujos scripts sobem na primeira execução autorizada.
    scripts_de: Option<std::path::PathBuf>,
    scripts: OnceCell<Option<crate::scripts::HostScripts>>,
}

impl std::fmt::Debug for FonteEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FonteEngine")
            .field("aberta", &self.celula.initialized())
            .finish_non_exhaustive()
    }
}

impl FonteEngine {
    /// Engine já aberta (editor, runtime, `evengia servidor`).
    pub fn pronta(handle: EngineHandle) -> Arc<Self> {
        Arc::new(Self {
            celula: OnceCell::new_with(Some(Ok(handle))),
            abridor: Mutex::new(None),
            scripts_de: None,
            scripts: OnceCell::new(),
        })
    }

    /// Engine aberta na primeira chamada (ou em [`Self::aquecer`]); `abrir` roda numa thread de
    /// bloqueio. Um erro de abertura fica guardado e é devolvido às ferramentas.
    pub fn sob_demanda(
        abrir: impl FnOnce() -> Result<EngineHandle, String> + Send + 'static,
    ) -> Arc<Self> {
        Self::sem_editor(abrir, None)
    }

    /// Como [`Self::sob_demanda`], com os scripts C# do projeto `scripts_de`. O host só sobe na
    /// primeira ferramenta de Execução que passar pelas permissões: abrir um projeto para ler não
    /// roda o código dele.
    pub fn sem_editor(
        abrir: impl FnOnce() -> Result<EngineHandle, String> + Send + 'static,
        scripts_de: Option<std::path::PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            celula: OnceCell::new(),
            abridor: Mutex::new(Some(Box::new(abrir))),
            scripts_de,
            scripts: OnceCell::new(),
        })
    }

    /// Sobe os scripts, se for o caso. Falhou: avisa no log e tenta de novo na próxima.
    async fn ligar_scripts(&self) {
        let Some(projeto) = self.scripts_de.clone() else {
            return;
        };
        let r = self
            .scripts
            .get_or_try_init(|| async {
                let h = self.obter().await.map_err(|e| e.mensagem)?;
                tokio::task::spawn_blocking(move || {
                    crate::scripts::HostScripts::ligar(&h, &projeto)
                })
                .await
                .map_err(|e| e.to_string())?
            })
            .await;
        if let Err(e) = r {
            tracing::warn!("scripts C# desligados: {e}");
        }
    }

    /// Começa a abrir a engine em segundo plano (precisa de um runtime tokio).
    pub fn aquecer(self: &Arc<Self>) {
        let fonte = self.clone();
        tokio::spawn(async move {
            if let Err(e) = fonte.obter().await {
                tracing::error!("não foi possível abrir a engine: {}", e.mensagem);
            }
        });
    }

    /// A engine (espera a abertura, se preciso).
    pub async fn obter(&self) -> Result<EngineHandle, ToolError> {
        // pasta ainda sem projeto: não guarda o erro, porque `projeto_criar` resolve
        if !self.celula.initialized()
            && let Some(p) = &self.scripts_de
            && !p.join(crate::launcher::MANIFESTO_PROJETO).is_file()
        {
            return Err(ToolError::new(
                "esta pasta ainda não é um projeto da Evengia: crie um aqui com `projeto_criar` (sem `pasta`; `modelos_de_jogo` lista os modelos) e repita a chamada",
            ));
        }
        let r = self
            .celula
            .get_or_init(|| async {
                let abrir = self.abridor.lock().take();
                match abrir {
                    Some(f) => tokio::task::spawn_blocking(f)
                        .await
                        .unwrap_or_else(|e| Err(format!("a abertura da engine falhou: {e}"))),
                    None => Err("a engine não está disponível".to_string()),
                }
            })
            .await;
        r.clone().map_err(|e| {
            ToolError::new(format!(
                "a engine não abriu neste projeto: {e}. As ferramentas de arquivo continuam disponíveis; corrija o projeto (veja `projeto_validar`) e reinicie o servidor MCP."
            ))
        })
    }

    /// A engine, se já estiver aberta.
    pub fn se_aberta(&self) -> Option<EngineHandle> {
        self.celula.get().and_then(|r| r.as_ref().ok().cloned())
    }
}

/// Provedor das ferramentas da engine (Leitura, Visão, Modelagem, Cena, Jogo, Execução,
/// Validação, IA e projeto).
#[derive(Clone)]
pub struct EngineToolsProvider {
    ctx: Ctx,
    #[cfg(feature = "ia")]
    ia: Arc<ia::EstadoIa>,
}

impl std::fmt::Debug for EngineToolsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineToolsProvider")
            .field("projeto", &self.ctx.sandbox.raiz_exibicao())
            .finish_non_exhaustive()
    }
}

impl EngineToolsProvider {
    /// Provedor sobre uma engine já aberta.
    pub fn new(handle: EngineHandle, sandbox: Arc<ProjectSandbox>) -> Self {
        Self::com_fonte(FonteEngine::pronta(handle), sandbox)
    }

    /// Provedor sobre uma fonte (pronta ou sob demanda).
    pub fn com_fonte(fonte: Arc<FonteEngine>, sandbox: Arc<ProjectSandbox>) -> Self {
        Self {
            ctx: Ctx {
                fonte,
                sandbox,
                extensoes: None,
                motor: None,
            },
            #[cfg(feature = "ia")]
            ia: Arc::default(),
        }
    }

    /// Extensões extras dos mundos que as ferramentas abrem à parte (`fase_rodar_headless`):
    /// as mesmas da engine principal (as políticas ONNX do `agents`, que a `api` não conhece),
    /// para a fase rodar como no editor e no runtime.
    pub fn com_extensoes(mut self, fabrica: ExtensionFactory) -> Self {
        self.ctx.extensoes = Some(fabrica);
        self
    }

    /// Usa este cliente do motor-llm (o do editor ou da CLI, com o `Fiscal` já instalado). Sem ele,
    /// um cliente novo com as escolhas de modelo do projeto e sem `Fiscal`: aí o `Motor` recusa
    /// o que não roda nesta máquina ou exige aceite. O teto vale nos dois casos ([`crate::Consentimento`]).
    pub fn com_motor(mut self, motor: motor::Motor) -> Self {
        self.ctx.motor = Some(motor);
        self
    }

    /// A fonte da engine.
    pub fn fonte(&self) -> &Arc<FonteEngine> {
        &self.ctx.fonte
    }
}

impl ToolProvider for EngineToolsProvider {
    fn nome(&self) -> &str {
        "engine"
    }

    fn engine(&self) -> Option<Arc<FonteEngine>> {
        Some(self.ctx.fonte.clone())
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let mut c = self.ctx.clone();
        c.motor.get_or_insert_with(|| {
            let m = motor::Motor::novo();
            match motor::Escolhas::carregar(c.sandbox.raiz()) {
                Ok(e) => m.definir_escolhas(e),
                Err(e) => tracing::warn!("{e}; usando os modelos padrão do motor-llm"),
            }
            m
        });
        let c = &c;
        let mut v = Vec::new();
        v.extend(leitura::ferramentas(c));
        v.extend(visao::ferramentas(c));
        v.extend(modelagem::ferramentas(c));
        v.extend(cena::ferramentas(c));
        v.extend(objetos::ferramentas(c));
        v.extend(kit::ferramentas(c));
        v.extend(prontos::ferramentas(c));
        v.extend(jogo::ferramentas(c));
        v.extend(execucao::ferramentas(c));
        v.extend(validacao::ferramentas(c));
        v.extend(projeto::ferramentas(c));
        v.extend(criacao::ferramentas(c));
        v.extend(assets::ferramentas(c));
        v.extend(som::ferramentas(c));
        v.extend(blender::ferramentas(c));
        v.extend(jogo_real::ferramentas(c));
        v.extend(tarefas::ferramentas(c));
        #[cfg(feature = "ia")]
        v.extend(ia::ferramentas(c, self.ia.clone()));
        v
    }
}

/// Contexto compartilhado pelas ferramentas.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub(crate) fonte: Arc<FonteEngine>,
    pub(crate) sandbox: Arc<ProjectSandbox>,
    /// Extensões dos mundos abertos à parte (ver [`EngineToolsProvider::com_extensoes`]).
    pub(crate) extensoes: Option<ExtensionFactory>,
    /// Cliente do motor-llm (ver [`EngineToolsProvider::com_motor`]).
    pub(crate) motor: Option<motor::Motor>,
}

/// Converte um erro da `api` em erro de ferramenta (permissão negada vira recusa).
pub(crate) fn erro_api(e: ApiError) -> ToolError {
    match e {
        ApiError::PermissionDenied(m) => ToolError::recusa(format!("acesso recusado: {m}")),
        outro => ToolError::new(crate::campos::traduzir(&outro.to_string())),
    }
}

impl Ctx {
    /// Salva a cena aberta em `rel` (`real` na sandbox), guardando antes o que havia no arquivo.
    pub(crate) async fn salvar_cena(
        &self,
        ctx: &ToolContext,
        rel: String,
        real: &std::path::Path,
    ) -> Result<String, ToolError> {
        ctx.desfazer().antes_de_gravar(real)?;
        let (rel, so_ia) = self
            .mudar(move |e| {
                let so_ia = e
                    .history()
                    .entradas
                    .iter()
                    .all(|x| x.autor == Author::Claude);
                Ok((e.save_scene(&rel)?, so_ia))
            })
            .await?;
        // com passos da pessoa no meio, o arquivo leva trabalho dela: a próxima troca o guarda de novo
        if so_ia {
            ctx.desfazer().depois_de_gravar(real);
        }
        Ok(rel)
    }

    /// Lê da engine (com o lock, fora do executor quando preciso).
    pub(crate) async fn ler<R, F>(&self, f: F) -> Result<R, ToolError>
    where
        R: Send + 'static,
        F: FnOnce(&Engine) -> Result<R, ApiError> + Send + 'static,
    {
        let h = self.fonte.obter().await?;
        h.call(f).await.map_err(erro_api)?.map_err(erro_api)
    }

    /// Muda a engine.
    pub(crate) async fn mudar<R, F>(&self, f: F) -> Result<R, ToolError>
    where
        R: Send + 'static,
        F: FnOnce(&mut Engine) -> Result<R, ApiError> + Send + 'static,
    {
        let h = self.fonte.obter().await?;
        let (r, mudou) = h
            .call_mut(move |e| {
                let antes = mudancas::Retrato::de(e);
                let r = f(e);
                (r, antes.diferencas(e))
            })
            .await
            .map_err(erro_api)?;
        mudancas::somar(mudou);
        r.map_err(erro_api)
    }

    /// Completa o erro de id que não existe com os que existem e o mais parecido.
    async fn com_ids(&self, e: ToolError, pedidos: &[String]) -> ToolError {
        const MOSTRA: usize = 30;
        let m = e.mensagem.to_lowercase();
        if !["encontrad", "não existe", "não está", "desconhecid"]
            .iter()
            .any(|t| m.contains(t))
        {
            return e;
        }
        let citados: Vec<String> = pedidos
            .iter()
            .filter(|p| !p.is_empty() && e.mensagem.contains(p.as_str()))
            .cloned()
            .collect();
        if citados.is_empty() {
            return e;
        }
        let r = self
            .ler(move |x| {
                let mut ids: Vec<String> = x.entities("", "").into_iter().map(|v| v.id).collect();
                for d in &x.scene().entidades {
                    if !ids.contains(&d.id) {
                        ids.push(d.id.clone());
                    }
                }
                let total = ids.len();
                // regras, itens, objetivos: elemento de jogo também se chama pelo id
                let regras = serde_json::to_value(&x.scene().game).unwrap_or_default();
                for lista in regras.as_object().into_iter().flat_map(|o| o.values()) {
                    for i in lista.as_array().into_iter().flatten() {
                        ids.extend(i["id"].as_str().map(str::to_string));
                    }
                }
                Ok((ids, total))
            })
            .await;
        let Ok((ids, total)) = r else { return e };
        let mut texto = e.mensagem.clone();
        for p in citados.iter().filter(|p| !ids.contains(p)) {
            if let Some(x) = crate::campos::parecido(p, ids.iter().map(String::as_str)) {
                texto.push_str(&format!(". Em vez de `{p}`, quis dizer `{x}`?"));
            }
        }
        if citados.iter().any(|p| !ids.contains(p)) {
            let mostra = &ids[..total.min(MOSTRA)];
            texto.push_str(&format!(" Entidades: {}", mostra.join(", ")));
            if total > MOSTRA {
                texto.push_str(&format!(" e mais {} (`entidades_listar`)", total - MOSTRA));
            }
        }
        ToolError::new(texto)
    }

    /// Aplica operações de cena como um passo de desfazer, com autor Claude.
    pub(crate) async fn aplicar(&self, ops: Vec<SceneOp>) -> Result<ApplyResult, ToolError> {
        mudancas::tentou();
        self.mudar(move |e| e.apply_ops(ops, Author::Claude, true))
            .await
    }

    /// Aplica e monta a resposta padrão.
    pub(crate) async fn aplicar_e_responder(
        &self,
        descricao: &str,
        ops: Vec<SceneOp>,
    ) -> ToolResult {
        let r = self.aplicar(ops).await?;
        Ok(saida_aplicada(descricao, &r))
    }
}

/// Resposta padrão de uma alteração de cena.
pub(crate) fn saida_aplicada(descricao: &str, r: &ApplyResult) -> ToolOutput {
    let ids = if r.ids.is_empty() {
        String::new()
    } else {
        format!(" (ids: {})", r.ids.join(", "))
    };
    ToolOutput::texto_e_json(
        format!(
            "{descricao}{ids}. Entrou no desfazer com autor \"claude\" ({} entradas no histórico de edição); salve com `cena_salvar` para gravar no arquivo.",
            r.tamanho_historico
        ),
        json!({
            "ids": r.ids,
            "tamanho_historico": r.tamanho_historico,
            "so_no_mundo_vivo": r.so_no_mundo_vivo,
        }),
    )
}

/// Monta uma ferramenta da engine.
pub(crate) fn ferramenta<F, Fut>(
    ctx: &Ctx,
    nome: &str,
    grupo: ToolGroup,
    titulo: &str,
    descricao: &str,
    schema: Value,
    f: F,
) -> ToolDef
where
    F: Fn(Ctx, Value, ToolContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ToolResult> + Send + 'static,
{
    let c = ctx.clone();
    ToolDef::new(nome, grupo, titulo, descricao, schema, move |args, tctx| {
        let fonte = (grupo == ToolGroup::Execucao).then(|| c.fonte.clone());
        let ids: Vec<String> = ["id", "entidade", "ator", "alvo", "origem"]
            .iter()
            .filter_map(|k| args.get(k)?.as_str().map(str::to_string))
            .collect();
        let c = c.clone();
        let chamada = f(c.clone(), args, tctx);
        async move {
            if let Some(fonte) = fonte {
                fonte.ligar_scripts().await;
            }
            match mudancas::anotar(chamada).await {
                Err(e) if !e.recusa => Err(c.com_ids(e, &ids).await),
                r => r,
            }
        }
    })
}
