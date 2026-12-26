//! JSON-RPC 2.0: códigos de erro, montagem de mensagens e classificação do que chega.

use serde_json::{Value, json};

/// Códigos de erro JSON-RPC usados pelo servidor.
pub mod codigos {
    /// JSON malformado.
    pub const PARSE_ERROR: i64 = -32700;
    /// Mensagem que não é uma requisição JSON-RPC válida.
    pub const INVALID_REQUEST: i64 = -32600;
    /// Método inexistente.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Parâmetros inválidos.
    pub const INVALID_PARAMS: i64 = -32602;
    /// Erro interno do servidor.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// Sessão HTTP desconhecida ou encerrada (faixa reservada a erros do servidor).
    pub const SESSAO_NAO_ENCONTRADA: i64 = -32001;
}

/// Erro de protocolo JSON-RPC (vai no campo `error` da resposta).
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    /// Código (ver [`codigos`]).
    pub code: i64,
    /// Mensagem legível.
    pub message: String,
    /// Dados extras opcionais.
    pub data: Option<Value>,
}

impl RpcError {
    /// Cria um erro com código e mensagem.
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    /// `-32700`: JSON malformado.
    pub fn parse(detalhe: impl std::fmt::Display) -> Self {
        Self::new(codigos::PARSE_ERROR, format!("JSON inválido: {detalhe}"))
    }

    /// `-32600`: requisição inválida.
    pub fn requisicao_invalida(detalhe: impl Into<String>) -> Self {
        Self::new(codigos::INVALID_REQUEST, detalhe)
    }

    /// `-32601`: método não encontrado.
    pub fn metodo_nao_encontrado(metodo: &str) -> Self {
        Self::new(
            codigos::METHOD_NOT_FOUND,
            format!("método não encontrado: `{metodo}`"),
        )
    }

    /// `-32602`: parâmetros inválidos.
    pub fn parametros_invalidos(detalhe: impl Into<String>) -> Self {
        Self::new(codigos::INVALID_PARAMS, detalhe)
    }

    /// `-32603`: erro interno.
    pub fn interno(detalhe: impl Into<String>) -> Self {
        Self::new(codigos::INTERNAL_ERROR, detalhe)
    }

    /// Objeto `error` da resposta.
    pub fn para_json(&self) -> Value {
        let mut erro = json!({ "code": self.code, "message": self.message });
        if let Some(dados) = &self.data {
            erro["data"] = dados.clone();
        }
        erro
    }
}

/// Monta uma resposta de sucesso.
pub fn resposta(id: Value, resultado: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": resultado })
}

/// Monta uma resposta de erro (`id` nulo quando não deu para identificar a requisição).
pub fn resposta_erro(id: Value, erro: &RpcError) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": erro.para_json() })
}

/// Monta uma notificação (sem `id`).
pub fn notificacao(metodo: &str, params: Option<Value>) -> Value {
    match params {
        Some(p) => json!({ "jsonrpc": "2.0", "method": metodo, "params": p }),
        None => json!({ "jsonrpc": "2.0", "method": metodo }),
    }
}

/// O que uma mensagem recebida é.
#[derive(Debug, Clone, PartialEq)]
pub enum Mensagem {
    /// Requisição: espera resposta.
    Requisicao {
        /// Identificador (string ou número).
        id: Value,
        /// Método.
        metodo: String,
        /// Parâmetros (objeto), se houver.
        params: Option<Value>,
    },
    /// Notificação: não tem resposta.
    Notificacao {
        /// Método.
        metodo: String,
        /// Parâmetros, se houver.
        params: Option<Value>,
    },
    /// Resposta do cliente a uma requisição nossa (o servidor não faz requisições; é ignorada).
    Resposta,
    /// Mensagem inválida: responder com o erro.
    Invalida {
        /// Identificador, se aproveitável; senão `null`.
        id: Value,
        /// Erro a devolver.
        erro: RpcError,
    },
}

/// `true` se o valor é um identificador aceito pelo MCP (string ou número; nunca `null`).
pub fn id_valido(id: &Value) -> bool {
    matches!(id, Value::String(_) | Value::Number(_))
}

/// Classifica uma mensagem JSON-RPC isolada (não um lote).
pub fn classificar(valor: &Value) -> Mensagem {
    let Some(obj) = valor.as_object() else {
        return Mensagem::Invalida {
            id: Value::Null,
            erro: RpcError::requisicao_invalida("a mensagem JSON-RPC deve ser um objeto"),
        };
    };
    let id_bruto = obj.get("id");
    let id_resposta = match id_bruto {
        Some(id) if id_valido(id) => id.clone(),
        _ => Value::Null,
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Mensagem::Invalida {
            id: id_resposta,
            erro: RpcError::requisicao_invalida("o campo `jsonrpc` deve ser \"2.0\""),
        };
    }
    match obj.get("method") {
        Some(Value::String(metodo)) => {
            let params = match obj.get("params") {
                None => None,
                Some(p @ (Value::Object(_) | Value::Array(_))) => Some(p.clone()),
                Some(Value::Null) => None,
                Some(_) => {
                    return Mensagem::Invalida {
                        id: id_resposta,
                        erro: RpcError::requisicao_invalida(
                            "o campo `params` deve ser um objeto ou uma lista",
                        ),
                    };
                }
            };
            match id_bruto {
                None => Mensagem::Notificacao {
                    metodo: metodo.clone(),
                    params,
                },
                Some(id) if id_valido(id) => Mensagem::Requisicao {
                    id: id.clone(),
                    metodo: metodo.clone(),
                    params,
                },
                Some(_) => Mensagem::Invalida {
                    id: Value::Null,
                    erro: RpcError::requisicao_invalida(
                        "o campo `id` deve ser uma string ou um número (não pode ser nulo)",
                    ),
                },
            }
        }
        Some(_) => Mensagem::Invalida {
            id: id_resposta,
            erro: RpcError::requisicao_invalida("o campo `method` deve ser uma string"),
        },
        None if obj.contains_key("result") || obj.contains_key("error") => Mensagem::Resposta,
        None => Mensagem::Invalida {
            id: id_resposta,
            erro: RpcError::requisicao_invalida("a mensagem não tem `method` nem `result`/`error`"),
        },
    }
}

/// `true` se a mensagem (ou algum item do lote) é uma requisição que espera resposta.
pub fn contem_requisicao(valor: &Value) -> bool {
    match valor {
        Value::Array(itens) => itens.iter().any(contem_requisicao),
        Value::Object(obj) if obj.contains_key("method") => obj.contains_key("id"),
        // Sem `method`: resposta do cliente (não pede nada) ou mensagem inválida (pede erro).
        Value::Object(obj) => !(obj.contains_key("result") || obj.contains_key("error")),
        _ => true,
    }
}

/// `true` se a mensagem é uma requisição `initialize` isolada.
pub fn eh_initialize(valor: &Value) -> bool {
    valor.get("method").and_then(Value::as_str) == Some("initialize") && valor.get("id").is_some()
}

/// `true` se a mensagem é uma resposta (tem `result` ou `error` e nenhum `method`), ou um lote
/// de respostas. Usado para fechar fluxos SSE de POST depois da resposta.
pub fn eh_resposta(valor: &Value) -> bool {
    match valor {
        Value::Array(_) => true,
        Value::Object(obj) => {
            !obj.contains_key("method") && (obj.contains_key("result") || obj.contains_key("error"))
        }
        _ => false,
    }
}
