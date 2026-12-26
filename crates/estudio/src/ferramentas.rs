//! Ferramentas vistas pelo agente. A implementação real é o [`mcp::Catalogo`]: mesma permissão,
//! confirmação e histórico de quem chega pelo MCP.

use base64::Engine;
use mcp::{BoxFuture, Catalogo, Content, DescricaoFerramenta, EstadoTarefa, ProgressoChamada};
use motor::Imagem;
use serde_json::Value;

/// O que uma ferramenta devolveu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saida {
    /// Texto.
    pub texto: String,
    /// Imagens (prints, prévias).
    pub imagens: Vec<Imagem>,
    /// Resultado estruturado.
    pub dados: Value,
    /// Falhou.
    pub erro: bool,
    /// Foi recusada (permissão, usuário, área protegida).
    pub recusada: bool,
}

impl Saida {
    /// Sucesso com texto.
    pub fn ok(texto: impl Into<String>) -> Self {
        Self {
            texto: texto.into(),
            ..Default::default()
        }
    }

    /// Erro com texto.
    pub fn erro(texto: impl Into<String>) -> Self {
        Self {
            texto: texto.into(),
            erro: true,
            ..Default::default()
        }
    }
}

/// Conjunto de ferramentas de um projeto.
pub trait Ferramentas: Send + Sync {
    /// Ferramentas liberadas agora.
    fn catalogo(&self) -> Vec<DescricaoFerramenta>;

    /// Chama e espera. Soltar o futuro cancela.
    fn chamar<'a>(
        &'a self,
        nome: &'a str,
        argumentos: Value,
        progresso: &'a (dyn Fn(ProgressoChamada) + Send + Sync),
    ) -> BoxFuture<'a, Saida>;

    /// Situação de uma tarefa longa.
    fn tarefa(&self, id: &str) -> Option<EstadoTarefa>;

    /// Resultado de uma tarefa concluída.
    fn resultado(&self, id: &str) -> Option<Saida>;

    /// Pede o cancelamento de uma tarefa.
    fn cancelar_tarefa(&self, id: &str);

    /// O usuário ligou o modo autônomo neste projeto.
    fn autonomo(&self) -> bool;

    /// Confere, ao abrir, se as ferramentas do próprio estúdio ([`crate::provedores`]) estão lá.
    fn preparar(&self) {}
}

/// De volta ao formato do MCP, para uma ferramenta feita de outras.
pub(crate) fn para_mcp(s: Saida) -> mcp::ToolResult {
    if s.recusada {
        return Err(mcp::ToolError::recusa(s.texto));
    }
    if s.erro {
        return Err(mcp::ToolError::new(s.texto));
    }
    let mut o = mcp::ToolOutput::texto(s.texto);
    o.estruturado = (!s.dados.is_null()).then_some(s.dados);
    for i in &s.imagens {
        o.conteudo.push(Content::imagem(&i.dados, i.mime.clone()));
    }
    Ok(o)
}

fn converter(o: mcp::ToolOutput) -> Saida {
    let mut s = Saida {
        dados: o.estruturado.unwrap_or(Value::Null),
        ..Default::default()
    };
    for c in o.conteudo {
        match c {
            Content::Text { text } => {
                if !s.texto.is_empty() {
                    s.texto.push('\n');
                }
                s.texto.push_str(&text);
            }
            Content::Image { data, .. } => {
                let bytes = base64::engine::general_purpose::STANDARD.decode(data);
                match bytes
                    .map_err(|e| e.to_string())
                    .and_then(|b| Imagem::nova(b).map_err(|e| e.to_string()))
                {
                    Ok(i) => s.imagens.push(i),
                    Err(e) => s.texto.push_str(&format!("\n(imagem ilegível: {e})")),
                }
            }
        }
    }
    s
}

impl Ferramentas for Catalogo {
    fn catalogo(&self) -> Vec<DescricaoFerramenta> {
        self.ferramentas()
    }

    fn chamar<'a>(
        &'a self,
        nome: &'a str,
        argumentos: Value,
        progresso: &'a (dyn Fn(ProgressoChamada) + Send + Sync),
    ) -> BoxFuture<'a, Saida> {
        Box::pin(async move {
            match Catalogo::chamar(self, nome, argumentos, progresso).await {
                Ok(o) => converter(o),
                Err(e) => Saida {
                    texto: e.mensagem,
                    erro: true,
                    recusada: e.recusa,
                    ..Default::default()
                },
            }
        })
    }

    fn tarefa(&self, id: &str) -> Option<EstadoTarefa> {
        self.servidor().tarefas().estado(id)
    }

    fn resultado(&self, id: &str) -> Option<Saida> {
        self.servidor().tarefas().resultado(id).map(converter)
    }

    fn cancelar_tarefa(&self, id: &str) {
        self.servidor().tarefas().cancelar(id);
    }

    fn autonomo(&self) -> bool {
        self.servidor().consentimento().autonomo()
    }

    fn preparar(&self) {
        let registradas = self.servidor().ferramentas();
        for p in crate::provedores() {
            for f in p.ferramentas() {
                if !registradas.iter().any(|r| r.nome == f.nome) {
                    tracing::error!(
                        "`{}` não está no servidor MCP: registre `estudio::provedores()` ao criá-lo",
                        f.nome
                    );
                }
            }
        }
    }
}
