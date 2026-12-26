//! As ferramentas do servidor chamadas no próprio processo, para o agente do `estudio`.
//!
//! O caminho é o mesmo dos clientes MCP: permissões, confirmação do usuário, validação de
//! argumentos e histórico. O modo autônomo e o livro de gastos ficam em
//! [`McpServer::consentimento`].
//!
//! ```ignore
//! let catalogo = Catalogo::novo(&servidor, "Assistente");
//! for f in catalogo.ferramentas() { /* f.nome, f.descricao, f.esquema → modelo */ }
//! let r = catalogo.chamar("cena_estado", json!({}), |p| mostrar(p)).await;
//! ```

use serde_json::{Value, json};
use std::sync::Arc;

use crate::permissions::Decisao;
use crate::server::{McpServer, Session};
use crate::tool::{ToolError, ToolGroup, ToolResult};

/// Descrição de uma ferramenta para entregar ao modelo.
#[derive(Clone, Debug, PartialEq)]
pub struct DescricaoFerramenta {
    /// Nome.
    pub nome: String,
    /// Título para a interface.
    pub titulo: String,
    /// O que faz e quando usar.
    pub descricao: String,
    /// JSON Schema dos argumentos.
    pub esquema: Value,
    /// Grupo de permissão.
    pub grupo: ToolGroup,
    /// Não altera nada.
    pub somente_leitura: bool,
}

/// Progresso informado por uma ferramenta em execução.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgressoChamada {
    /// Quanto já foi.
    pub feito: f64,
    /// De quanto, se souber.
    pub total: Option<f64>,
    /// O que está fazendo.
    pub mensagem: String,
}

/// Sessão em processo com as ferramentas de um servidor. Soltar encerra a sessão.
pub struct Catalogo {
    servidor: McpServer,
    sessao: Arc<Session>,
}

impl std::fmt::Debug for Catalogo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalogo")
            .field("sessao", &self.sessao.id())
            .finish_non_exhaustive()
    }
}

impl Catalogo {
    /// Abre uma sessão; `autor` é o nome no histórico.
    pub fn novo(servidor: &McpServer, autor: &str) -> Self {
        Self {
            servidor: servidor.clone(),
            sessao: servidor.criar_sessao_interna(autor),
        }
    }

    /// O servidor.
    pub fn servidor(&self) -> &McpServer {
        &self.servidor
    }

    /// Ferramentas registradas agora, sem as bloqueadas pelo usuário.
    pub fn ferramentas(&self) -> Vec<DescricaoFerramenta> {
        self.servidor
            .definicoes()
            .iter()
            .filter(|t| !matches!(self.servidor.permissoes().avaliar(t), Decisao::Bloquear(_)))
            .map(|t| DescricaoFerramenta {
                nome: t.nome.clone(),
                titulo: t.titulo.clone(),
                descricao: t.descricao.clone(),
                esquema: t.input_schema.clone(),
                grupo: t.grupo,
                somente_leitura: t.eh_somente_leitura(),
            })
            .collect()
    }

    /// Permissão atual de uma ferramenta.
    pub fn decisao(&self, nome: &str) -> Option<Decisao> {
        self.servidor.decisao(nome)
    }

    /// Chama uma ferramenta e espera. Soltar o futuro cancela a chamada. Tarefas longas voltam na
    /// hora com um id (ver [`McpServer::tarefas`]).
    pub async fn chamar(
        &self,
        nome: &str,
        argumentos: Value,
        mut progresso: impl FnMut(ProgressoChamada) + Send,
    ) -> ToolResult {
        let def = self
            .servidor
            .definicoes()
            .into_iter()
            .find(|t| t.nome == nome)
            .ok_or_else(|| ToolError::new(format!("ferramenta desconhecida: `{nome}`")))?;
        let argumentos = match argumentos {
            Value::Null => json!({}),
            v @ Value::Object(_) => v,
            _ => return Err(ToolError::new("os argumentos devem ser um objeto")),
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let chamada =
            self.servidor
                .executar(&self.sessao, def, argumentos, Some(tx), Some(json!(1)));
        tokio::pin!(chamada);
        loop {
            tokio::select! {
                r = &mut chamada => return r,
                Some(msg) = rx.recv() => {
                    if msg["method"] == "notifications/progress" {
                        let p = &msg["params"];
                        progresso(ProgressoChamada {
                            feito: p["progress"].as_f64().unwrap_or(0.0),
                            total: p["total"].as_f64(),
                            mensagem: p["message"].as_str().unwrap_or_default().to_string(),
                        });
                    }
                }
            }
        }
    }
}

impl Drop for Catalogo {
    fn drop(&mut self) {
        self.servidor.encerrar_sessao(self.sessao.id());
    }
}
