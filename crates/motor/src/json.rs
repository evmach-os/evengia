//! JSON dentro de respostas de modelo: achar e validar contra um esquema.

/// Acha o JSON na resposta: o texto inteiro, ou o primeiro objeto/lista balanceado dentro dele
/// (modelos às vezes cercam o JSON com ```).
pub fn extrair_json(texto: &str) -> Option<serde_json::Value> {
    let t = texto.trim();
    if let Ok(v) = serde_json::from_str(t) {
        return Some(v);
    }
    let bytes = t.as_bytes();
    for (inicio, &c) in bytes.iter().enumerate() {
        if c != b'{' && c != b'[' {
            continue;
        }
        let mut pilha = Vec::new();
        let mut em_texto = false;
        let mut escape = false;
        for (i, &b) in bytes.iter().enumerate().skip(inicio) {
            if em_texto {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    em_texto = false;
                }
                continue;
            }
            match b {
                b'"' => em_texto = true,
                b'{' | b'[' => pilha.push(b),
                b'}' | b']' => {
                    let abre = if b == b'}' { b'{' } else { b'[' };
                    if pilha.pop() != Some(abre) {
                        break;
                    }
                    if pilha.is_empty() {
                        if let Ok(v) = serde_json::from_str(&t[inicio..=i]) {
                            return Some(v);
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn tipo_de(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "object",
    }
}

fn tipo_aceita(esperado: &str, real: &str) -> bool {
    esperado == real || (esperado == "number" && real == "integer")
}

/// Valida `valor` contra o subconjunto de JSON Schema usado nas respostas estruturadas:
/// `type`, `enum`, `const`, `properties`, `required`, `additionalProperties`, `items`,
/// `minimum`, `maximum`, `minLength`, `maxLength`, `minItems`, `maxItems`, `anyOf`.
/// Esquema `null` aceita tudo.
pub fn validar_esquema(
    valor: &serde_json::Value,
    esquema: &serde_json::Value,
    caminho: &str,
) -> Result<(), String> {
    use serde_json::Value;
    let Value::Object(s) = esquema else {
        return Ok(());
    };
    if let Some(any) = s.get("anyOf").and_then(Value::as_array)
        && !any
            .iter()
            .any(|e| validar_esquema(valor, e, caminho).is_ok())
    {
        return Err(format!("{caminho}: não segue nenhuma opção de anyOf"));
    }
    let real = tipo_de(valor);
    match s.get("type") {
        Some(Value::String(t)) if !tipo_aceita(t, real) => {
            return Err(format!("{caminho}: esperado {t}, veio {real}"));
        }
        Some(Value::Array(ts))
            if !ts
                .iter()
                .filter_map(Value::as_str)
                .any(|t| tipo_aceita(t, real)) =>
        {
            return Err(format!("{caminho}: tipo {real} não permitido"));
        }
        _ => {}
    }
    if let Some(e) = s.get("enum").and_then(Value::as_array)
        && !e.contains(valor)
    {
        return Err(format!("{caminho}: {valor} fora do enum"));
    }
    if let Some(c) = s.get("const")
        && c != valor
    {
        return Err(format!("{caminho}: esperado {c}"));
    }
    match valor {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            if let Some(m) = s.get("minimum").and_then(Value::as_f64)
                && x < m
            {
                return Err(format!("{caminho}: {x} < mínimo {m}"));
            }
            if let Some(m) = s.get("maximum").and_then(Value::as_f64)
                && x > m
            {
                return Err(format!("{caminho}: {x} > máximo {m}"));
            }
        }
        Value::String(t) => {
            let n = t.chars().count() as u64;
            if let Some(m) = s.get("minLength").and_then(Value::as_u64)
                && n < m
            {
                return Err(format!("{caminho}: texto com {n} caracteres (mínimo {m})"));
            }
            if let Some(m) = s.get("maxLength").and_then(Value::as_u64)
                && n > m
            {
                return Err(format!("{caminho}: texto com {n} caracteres (máximo {m})"));
            }
        }
        Value::Array(itens) => {
            let n = itens.len() as u64;
            if let Some(m) = s.get("minItems").and_then(Value::as_u64)
                && n < m
            {
                return Err(format!("{caminho}: {n} itens (mínimo {m})"));
            }
            if let Some(m) = s.get("maxItems").and_then(Value::as_u64)
                && n > m
            {
                return Err(format!("{caminho}: {n} itens (máximo {m})"));
            }
            if let Some(e) = s.get("items") {
                for (i, item) in itens.iter().enumerate() {
                    validar_esquema(item, e, &format!("{caminho}[{i}]"))?;
                }
            }
        }
        Value::Object(o) => {
            if let Some(req) = s.get("required").and_then(Value::as_array) {
                for k in req.iter().filter_map(Value::as_str) {
                    if !o.contains_key(k) {
                        return Err(format!("{caminho}: falta o campo \"{k}\""));
                    }
                }
            }
            let props = s.get("properties").and_then(Value::as_object);
            for (k, v) in o {
                match props.and_then(|p| p.get(k)) {
                    Some(e) => validar_esquema(v, e, &format!("{caminho}.{k}"))?,
                    None => match s.get("additionalProperties") {
                        Some(Value::Bool(false)) => {
                            return Err(format!("{caminho}: campo \"{k}\" não permitido"));
                        }
                        Some(e @ Value::Object(_)) => {
                            validar_esquema(v, e, &format!("{caminho}.{k}"))?
                        }
                        _ => {}
                    },
                }
            }
        }
        _ => {}
    }
    Ok(())
}
