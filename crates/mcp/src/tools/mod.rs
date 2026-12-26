//! Ferramentas que vêm com o servidor: arquivos do projeto e consulta do próprio MCP.

pub mod arquivos;
pub(crate) mod interno;

use serde_json::Value;

use crate::tool::ToolError;

/// Campo de texto obrigatório.
pub(crate) fn texto<'a>(args: &'a Value, campo: &str) -> Result<&'a str, ToolError> {
    args.get(campo)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::new(format!("falta o argumento `{campo}` (texto)")))
}

/// Campo de texto opcional.
pub(crate) fn texto_opcional<'a>(args: &'a Value, campo: &str) -> Option<&'a str> {
    args.get(campo).and_then(Value::as_str)
}

/// Campo inteiro não negativo opcional.
pub(crate) fn inteiro_opcional(args: &Value, campo: &str) -> Option<u64> {
    let v = args.get(campo)?;
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| *f >= 0.0 && f.fract() == 0.0)
            .map(|f| f as u64)
    })
}

/// Campo booleano com padrão.
pub(crate) fn booleano(args: &Value, campo: &str, padrao: bool) -> bool {
    args.get(campo).and_then(Value::as_bool).unwrap_or(padrao)
}
