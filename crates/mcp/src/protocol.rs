//! Revisões do Model Context Protocol suportadas, negociação de versão e níveis de log.

use serde::{Deserialize, Serialize};

/// Revisão principal implementada (a que o servidor usa como referência).
pub const VERSAO_REFERENCIA: &str = "2025-06-18";

/// Revisões aceitas, da mais nova para a mais antiga.
///
/// - `2025-11-25`: compatível com o que este servidor implementa (só acrescenta recursos
///   opcionais que não anunciamos, como tarefas e ícones).
/// - `2025-06-18`: referência (título de ferramenta, `structuredContent`, `outputSchema`, sem lotes).
/// - `2025-03-26`: Streamable HTTP, anotações de ferramenta e lotes JSON-RPC.
/// - `2024-11-05`: revisão inicial (aceita para clientes antigos).
pub const VERSOES_SUPORTADAS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Escolhe a revisão da sessão: a pedida, se suportada; senão a mais nova suportada (o cliente
/// decide se aceita ou desconecta, como manda a especificação).
pub fn negociar_versao(pedida: &str) -> &'static str {
    VERSOES_SUPORTADAS
        .iter()
        .copied()
        .find(|v| *v == pedida)
        .unwrap_or(VERSOES_SUPORTADAS[0])
}

/// `true` se a revisão é uma das suportadas.
pub fn versao_suportada(versao: &str) -> bool {
    VERSOES_SUPORTADAS.contains(&versao)
}

/// Lotes JSON-RPC existem até a revisão 2025-03-26 (removidos em 2025-06-18).
pub fn aceita_lotes(versao: &str) -> bool {
    versao <= "2025-03-26"
}

/// `title`, `outputSchema` e `structuredContent` existem a partir de 2025-06-18.
pub fn tem_conteudo_estruturado(versao: &str) -> bool {
    versao >= "2025-06-18"
}

/// Níveis de log do MCP (severidades do syslog, RFC 5424), em ordem crescente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Depuração.
    Debug,
    /// Informação.
    Info,
    /// Evento normal, porém relevante.
    Notice,
    /// Aviso.
    Warning,
    /// Erro.
    Error,
    /// Crítico.
    Critical,
    /// Ação imediata necessária.
    Alert,
    /// Sistema inutilizável.
    Emergency,
}

impl LogLevel {
    /// Interpreta o nome do nível como enviado pelo cliente (`"info"`, `"warning"`...).
    pub fn de_nome(nome: &str) -> Option<Self> {
        Some(match nome {
            "debug" => Self::Debug,
            "info" => Self::Info,
            "notice" => Self::Notice,
            "warning" => Self::Warning,
            "error" => Self::Error,
            "critical" => Self::Critical,
            "alert" => Self::Alert,
            "emergency" => Self::Emergency,
            _ => return None,
        })
    }

    /// Nome do nível no protocolo.
    pub fn nome(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
            Self::Alert => "alert",
            Self::Emergency => "emergency",
        }
    }
}
