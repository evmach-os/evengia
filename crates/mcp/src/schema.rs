//! Validação dos argumentos de ferramenta contra o `inputSchema` (subconjunto de JSON Schema).
//!
//! Palavras-chave tratadas: `type` (texto ou lista), `enum`, `const`, `properties`, `required`,
//! `additionalProperties` (booleano ou esquema), `items`, `minItems`, `maxItems`, `minLength`,
//! `maxLength`, `minimum`, `maximum`, `exclusiveMinimum`, `exclusiveMaximum`, `allOf`, `anyOf`,
//! `oneOf`. As demais são ignoradas (o esquema continua válido para o cliente).

use serde_json::Value;

/// Valida `valor` contra `esquema`; devolve a lista de problemas (vazia se válido), cada um com o
/// caminho do campo (`argumentos.linha_inicial: ...`).
pub fn validar(esquema: &Value, valor: &Value) -> Vec<String> {
    let mut erros = Vec::new();
    validar_em(esquema, valor, "argumentos", &mut erros);
    erros
}

/// Troca, nos argumentos, o texto que devia ser outro tipo pelo valor JSON que há nele: `"[1, 2]"` onde
/// se espera lista, `"3"` onde se espera número. Alguns clientes só deixam o modelo mandar texto em
/// campo de tipo livre. Onde o esquema aceita texto, fica como está.
pub fn acomodar(esquema: &Value, valor: &mut Value) {
    if let Value::String(s) = valor {
        let tipos: Vec<&str> = match esquema.get("type") {
            Some(Value::String(t)) => vec![t.as_str()],
            Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let restrito = ["enum", "const", "anyOf", "oneOf", "allOf"]
            .iter()
            .any(|k| esquema.get(k).is_some());
        if tipos.contains(&"string") || (tipos.is_empty() && restrito) {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(s.trim())
            && !v.is_string()
            && (tipos.is_empty() || tipos.iter().any(|t| tipo_casa(t, &v)))
        {
            *valor = v;
        } else {
            return;
        }
    }
    match valor {
        Value::Object(o) => {
            for (k, v) in o {
                if let Some(e) = esquema.get("properties").and_then(|p| p.get(k)) {
                    acomodar(e, v);
                }
            }
        }
        Value::Array(l) => {
            if let Some(e) = esquema.get("items") {
                l.iter_mut().for_each(|v| acomodar(e, v));
            }
        }
        _ => {}
    }
}

fn nome_tipo(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn tipo_casa(tipo: &str, v: &Value) -> bool {
    match tipo {
        "null" => v.is_null(),
        "boolean" => v.is_boolean(),
        "string" => v.is_string(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "number" => v.is_number(),
        "integer" => match v {
            Value::Number(n) => {
                n.is_i64() || n.is_u64() || n.as_f64().is_some_and(|f| f.fract() == 0.0)
            }
            _ => false,
        },
        _ => true,
    }
}

fn validar_em(esquema: &Value, valor: &Value, caminho: &str, erros: &mut Vec<String>) {
    let Some(esq) = esquema.as_object() else {
        if esquema == &Value::Bool(false) {
            erros.push(format!("{caminho}: nenhum valor é aceito aqui"));
        }
        return;
    };

    if let Some(tipo) = esq.get("type") {
        let tipos: Vec<&str> = match tipo {
            Value::String(t) => vec![t.as_str()],
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !tipos.is_empty() && !tipos.iter().any(|t| tipo_casa(t, valor)) {
            erros.push(format!(
                "{caminho}: esperado {}, recebido {}",
                tipos.join(" ou "),
                nome_tipo(valor)
            ));
            return;
        }
    }

    if let Some(Value::Array(opcoes)) = esq.get("enum")
        && !opcoes.contains(valor)
    {
        let lista: Vec<String> = opcoes.iter().map(Value::to_string).collect();
        let palpite = valor
            .as_str()
            .and_then(|v| crate::campos::parecido(v, opcoes.iter().filter_map(Value::as_str)))
            .map(|p| format!(": quis dizer \"{p}\"?"))
            .unwrap_or_default();
        erros.push(format!(
            "{caminho}: valor {valor} não é um dos aceitos{palpite} ({})",
            lista.join(", ")
        ));
    }
    if let Some(constante) = esq.get("const")
        && constante != valor
    {
        erros.push(format!("{caminho}: deve ser {constante}"));
    }

    match valor {
        Value::Object(mapa) => {
            if let Some(Value::Array(obrigatorios)) = esq.get("required") {
                for campo in obrigatorios.iter().filter_map(Value::as_str) {
                    if !mapa.contains_key(campo) {
                        erros.push(format!("{caminho}: falta o campo obrigatório `{campo}`"));
                    }
                }
            }
            let propriedades = esq.get("properties").and_then(Value::as_object);
            for (campo, v) in mapa {
                let sub = format!("{caminho}.{campo}");
                match propriedades.and_then(|p| p.get(campo)) {
                    Some(s) => validar_em(s, v, &sub, erros),
                    None => match esq.get("additionalProperties") {
                        Some(s @ Value::Object(_)) => validar_em(s, v, &sub, erros),
                        // quem lista os campos e não diz nada também recusa: um campo pulado em silêncio
                        // faz o modelo acreditar que ele valeu
                        aberto
                            if aberto == Some(&Value::Bool(false))
                                || (aberto.is_none() && propriedades.is_some()) =>
                        {
                            let aceitos: Vec<&str> = propriedades
                                .map(|p| p.keys().map(String::as_str).collect())
                                .unwrap_or_default();
                            erros.push(crate::campos::frase(campo, caminho, aceitos.into_iter()));
                        }
                        _ => {}
                    },
                }
            }
        }
        Value::Array(itens) => {
            if let Some(min) = esq.get("minItems").and_then(Value::as_u64)
                && (itens.len() as u64) < min
            {
                erros.push(format!("{caminho}: precisa de pelo menos {min} itens"));
            }
            if let Some(max) = esq.get("maxItems").and_then(Value::as_u64)
                && (itens.len() as u64) > max
            {
                erros.push(format!("{caminho}: aceita no máximo {max} itens"));
            }
            if let Some(s @ Value::Object(_)) = esq.get("items") {
                for (i, item) in itens.iter().enumerate() {
                    validar_em(s, item, &format!("{caminho}[{i}]"), erros);
                }
            }
        }
        Value::String(s) => {
            let n = s.chars().count() as u64;
            if let Some(min) = esq.get("minLength").and_then(Value::as_u64)
                && n < min
            {
                erros.push(format!("{caminho}: precisa de pelo menos {min} caracteres"));
            }
            if let Some(max) = esq.get("maxLength").and_then(Value::as_u64)
                && n > max
            {
                erros.push(format!("{caminho}: aceita no máximo {max} caracteres"));
            }
        }
        Value::Number(n) => {
            if let Some(x) = n.as_f64() {
                let limite = |chave: &str| esq.get(chave).and_then(Value::as_f64);
                if let Some(min) = limite("minimum")
                    && x < min
                {
                    erros.push(format!("{caminho}: deve ser no mínimo {min}"));
                }
                if let Some(max) = limite("maximum")
                    && x > max
                {
                    erros.push(format!("{caminho}: deve ser no máximo {max}"));
                }
                if let Some(min) = limite("exclusiveMinimum")
                    && x <= min
                {
                    erros.push(format!("{caminho}: deve ser maior que {min}"));
                }
                if let Some(max) = limite("exclusiveMaximum")
                    && x >= max
                {
                    erros.push(format!("{caminho}: deve ser menor que {max}"));
                }
            }
        }
        _ => {}
    }

    if let Some(Value::Array(todos)) = esq.get("allOf") {
        for s in todos {
            validar_em(s, valor, caminho, erros);
        }
    }
    if let Some(Value::Array(algum)) = esq.get("anyOf") {
        let ok = algum.iter().any(|s| {
            let mut e = Vec::new();
            validar_em(s, valor, caminho, &mut e);
            e.is_empty()
        });
        if !ok {
            erros.push(format!(
                "{caminho}: não corresponde a nenhuma das formas aceitas"
            ));
        }
    }
    if let Some(Value::Array(um)) = esq.get("oneOf") {
        let casados = um
            .iter()
            .filter(|s| {
                let mut e = Vec::new();
                validar_em(s, valor, caminho, &mut e);
                e.is_empty()
            })
            .count();
        if casados != 1 {
            erros.push(format!(
                "{caminho}: deve corresponder a exatamente uma das formas aceitas ({casados} correspondem)"
            ));
        }
    }
}

#[cfg(test)]
mod testes_acomodar {
    use super::acomodar;
    use serde_json::json;

    #[test]
    fn texto_com_json_vira_o_tipo_pedido() {
        let e = json!({ "type": "object", "properties": {
            "pos": { "type": "array", "items": { "type": "number" } },
            "n": { "type": "integer" },
            "nome": { "type": "string" },
            "livre": { "description": "qualquer" },
            "misto": { "type": ["string", "object"] }
        } });
        let mut v = json!({ "pos": "[1, \"2\", 3]", "n": "4", "nome": "5", "livre": "{\"x\": 1}", "misto": "{}", "outro": "1" });
        acomodar(&e, &mut v);
        assert_eq!(
            v,
            json!({ "pos": [1, 2, 3], "n": 4, "nome": "5", "livre": { "x": 1 }, "misto": "{}", "outro": "1" })
        );
        let mut v = json!({ "n": "quatro", "livre": "texto solto" });
        acomodar(&e, &mut v);
        assert_eq!(v, json!({ "n": "quatro", "livre": "texto solto" }));
    }
}
