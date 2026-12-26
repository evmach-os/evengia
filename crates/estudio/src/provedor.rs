//! As ferramentas do estúdio no servidor MCP: as mesmas que o agente do chat tem, para qualquer
//! cliente. Quem cria o servidor (editor, `evengia-mcp`) registra [`provedores`].

use crate::ferramentas::{Ferramentas, Saida, para_mcp};
use crate::internas::{self, PLANO_DEFINIR, PLANO_MARCAR, ROBO, VERIFICAR};
use crate::jogo::{self, JogoPelasFerramentas};
use crate::partidas;
use crate::plano::Plano;
use crate::verificacao::verificar;
use agents::playtest::real::robo;
use mcp::{Catalogo, ToolContext, ToolDef, ToolError, ToolGroup, ToolProvider, ToolResult};
use motor::Cancelamento;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Os provedores a registrar no [`mcp::McpServer`] do projeto, uma vez.
pub fn provedores() -> Vec<Arc<dyn ToolProvider>> {
    vec![Arc::new(ProvedorEstudio::default())]
}

/// `partidas_jogar`, `verificar_pronto`, `jogo_robo` e o plano. O plano dos clientes MCP vive com o
/// servidor; o do agente do chat, com a conversa.
#[derive(Default)]
struct ProvedorEstudio {
    plano: Arc<Mutex<Plano>>,
}

/// Cancela ao soltar: a chamada MCP cancelada solta o futuro dela.
struct CancelarAoSoltar(Cancelamento, Arc<AtomicBool>);

impl Drop for CancelarAoSoltar {
    fn drop(&mut self) {
        self.0.cancelar();
        self.1.store(true, Ordering::SeqCst);
    }
}

impl ToolProvider for ProvedorEstudio {
    fn nome(&self) -> &str {
        "estudio"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let (definir, marcar) = (self.plano.clone(), self.plano.clone());
        vec![
            partidas::ferramenta(),
            def(
                VERIFICAR,
                ToolGroup::Execucao,
                "Verificar se está pronto",
                |_, ctx| async move { medir(ctx).await },
            ),
            def(
                ROBO,
                ToolGroup::Execucao,
                "Robô jogador",
                |a, ctx| async move { jogar_robo(&a, ctx).await },
            ),
            def(
                PLANO_DEFINIR,
                ToolGroup::Leitura,
                "Definir o plano",
                move |a, _| {
                    let p = definir.clone();
                    async move { mudar(&p, |p| internas::plano_definir(p, &a)) }
                },
            ),
            def(
                PLANO_MARCAR,
                ToolGroup::Leitura,
                "Marcar etapa do plano",
                move |a, _| {
                    let p = marcar.clone();
                    async move { mudar(&p, |p| internas::plano_marcar(p, &a).map(|_| ())) }
                },
            ),
        ]
    }
}

/// Definição com a mesma descrição e o mesmo esquema que o agente do chat recebe.
fn def<F, Fut>(nome: &str, grupo: ToolGroup, titulo: &str, f: F) -> ToolDef
where
    F: Fn(Value, ToolContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ToolResult> + Send + 'static,
{
    let d = internas::proprias()
        .into_iter()
        .find(|d| d.nome == nome)
        .unwrap_or_default();
    ToolDef::new(nome, grupo, titulo, d.descricao, d.esquema, f).idempotente()
}

fn mudar(plano: &Mutex<Plano>, f: impl FnOnce(&mut Plano) -> Result<(), String>) -> ToolResult {
    let mut p = plano.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut p).map_err(ToolError::new)?;
    para_mcp(Saida {
        dados: json!(*p),
        ..Saida::ok(p.texto())
    })
}

async fn medir(ctx: ToolContext) -> ToolResult {
    let projeto = PathBuf::from(ctx.sandbox().raiz_exibicao());
    let catalogo = Catalogo::novo(ctx.servidor(), "Verificação");
    let cancelar = Cancelamento::new();
    let _guarda = CancelarAoSoltar(cancelar.clone(), Arc::default());
    let etapa = |t: &str| ctx.progresso(0.0, None, Some(t));
    let (r, imagens) = verificar(&catalogo, &projeto, &cancelar, &etapa).await;
    para_mcp(Saida {
        texto: r.texto(),
        imagens,
        dados: json!({ "aprovado": r.aprovado(), "relatorio": r }),
        recusada: r.interrompida,
        ..Default::default()
    })
}

async fn jogar_robo(a: &Value, ctx: ToolContext) -> ToolResult {
    let cfg = jogo::config_do_robo(a);
    let catalogo: Arc<dyn Ferramentas> = Arc::new(Catalogo::novo(ctx.servidor(), "Robô"));
    let parar = Arc::new(AtomicBool::new(false));
    let _guarda = CancelarAoSoltar(Cancelamento::new(), parar.clone());
    let runtime = tokio::runtime::Handle::current();
    let r = tokio::task::spawn_blocking(move || {
        robo(
            &mut JogoPelasFerramentas::novo(catalogo, runtime),
            &cfg,
            &parar,
        )
    })
    .await
    .map_err(|e| ToolError::new(format!("o robô parou: {e}")))?;
    para_mcp(Saida {
        texto: r.texto(),
        erro: !r.ok(),
        dados: json!(r),
        ..Default::default()
    })
}
