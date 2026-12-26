//! Auxiliares das ferramentas da engine: argumentos, esquemas JSON e conversões.

use glam::{EulerRot, Quat, Vec3};
use serde_json::{Map, Value, json};
use sim_core::Transform;

use crate::tool::ToolError;

pub(crate) use crate::tools::{booleano, inteiro_opcional, texto, texto_opcional};

/// Número opcional.
pub(crate) fn numero(args: &Value, campo: &str) -> Option<f64> {
    args.get(campo).and_then(Value::as_f64)
}

/// Número com padrão.
pub(crate) fn numero_ou(args: &Value, campo: &str, padrao: f64) -> f64 {
    numero(args, campo).unwrap_or(padrao)
}

/// Vetor 3D de `[x, y, z]` (ou `{x, y, z}`).
pub(crate) fn vec3_de(v: &Value, campo: &str) -> Result<Vec3, ToolError> {
    let erro = || ToolError::new(format!("`{campo}` deve ser [x, y, z]"));
    match v {
        Value::Array(a) if a.len() == 3 => {
            let n: Vec<f32> = a
                .iter()
                .map(|x| x.as_f64().map(|f| f as f32))
                .collect::<Option<_>>()
                .ok_or_else(erro)?;
            Ok(Vec3::new(n[0], n[1], n[2]))
        }
        Value::Object(m) => {
            let c = |k: &str| m.get(k).and_then(Value::as_f64).map(|f| f as f32);
            match (c("x"), c("y"), c("z")) {
                (Some(x), Some(y), Some(z)) => Ok(Vec3::new(x, y, z)),
                _ => Err(erro()),
            }
        }
        _ => Err(erro()),
    }
}

/// Vetor 3D opcional.
pub(crate) fn vec3_opcional(args: &Value, campo: &str) -> Result<Option<Vec3>, ToolError> {
    match args.get(campo) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => vec3_de(v, campo).map(Some),
    }
}

/// Transformação de `posicao`, `rotacao_graus` (Euler XYZ, graus) e `escala` (número ou
/// vetor), partindo de `base`.
pub(crate) fn transform_de(args: &Value, base: Transform) -> Result<Transform, ToolError> {
    let mut t = base;
    if let Some(p) = vec3_opcional(args, "posicao")? {
        t.translation = p;
    }
    if let Some(r) = vec3_opcional(args, "rotacao_graus")? {
        t.rotation = Quat::from_euler(
            EulerRot::XYZ,
            r.x.to_radians(),
            r.y.to_radians(),
            r.z.to_radians(),
        );
    }
    match args.get("escala") {
        None | Some(Value::Null) => {}
        Some(Value::Number(n)) => {
            let s = n.as_f64().unwrap_or(1.0) as f32;
            if !(s.is_finite() && s > 0.0) {
                return Err(ToolError::new("`escala` deve ser positiva"));
            }
            t.scale = Vec3::splat(s);
        }
        Some(v) => t.scale = vec3_de(v, "escala")?,
    }
    if !(t.translation.is_finite() && t.scale.is_finite()) {
        return Err(ToolError::new("transformação com valores não finitos"));
    }
    Ok(t)
}

/// Transformação em JSON legível.
pub(crate) fn transform_json(t: &Transform) -> Value {
    let (x, y, z) = t.rotation.to_euler(EulerRot::XYZ);
    json!({
        "posicao": [t.translation.x, t.translation.y, t.translation.z],
        "rotacao_graus": [x.to_degrees(), y.to_degrees(), z.to_degrees()],
        "escala": [t.scale.x, t.scale.y, t.scale.z],
    })
}

/// `[x, y, z]`.
pub(crate) fn vec3_json(v: Vec3) -> Value {
    json!([v.x, v.y, v.z])
}

/// JSON → valor dinâmico do `world` (mapas `{x, y, z}` viram vetores).
pub(crate) fn valor_world(v: &Value, campo: &str) -> Result<world::Value, ToolError> {
    serde_json::from_value(v.clone())
        .map_err(|e| ToolError::new(format!("`{campo}` inválido: {e}")))
}

/// Recusa campo de `v` fora de `aceitos` (o objeto lido à mão, sem um tipo que o confira).
pub(crate) fn so_campos(v: &Value, campo: &str, aceitos: &[&str]) -> Result<(), ToolError> {
    match v
        .as_object()
        .and_then(|o| o.keys().find(|k| !aceitos.contains(&k.as_str())))
    {
        Some(k) => Err(ToolError::new(crate::campos::frase(
            k,
            campo,
            aceitos.iter().copied(),
        ))),
        None => Ok(()),
    }
}

/// Mapa de valores do `world` a partir de um objeto JSON.
pub(crate) fn mapa_world(v: Option<&Value>, campo: &str) -> Result<world::ValueMap, ToolError> {
    match v {
        None | Some(Value::Null) => Ok(Default::default()),
        Some(v @ Value::Object(_)) => serde_json::from_value(v.clone())
            .map_err(|e| ToolError::new(format!("`{campo}` inválido: {e}"))),
        Some(_) => Err(ToolError::new(format!("`{campo}` deve ser um objeto"))),
    }
}

/// Valor do `world` → JSON.
pub(crate) fn valor_json(v: &world::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Mescla `extra` (objeto) sobre `base` (objeto), recursivamente.
pub(crate) fn mesclar(base: &mut Value, extra: &Value) {
    match (base, extra) {
        (Value::Object(b), Value::Object(e)) => {
            for (k, v) in e {
                match b.get_mut(k) {
                    Some(atual) if atual.is_object() && v.is_object() => mesclar(atual, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, e) => *b = e.clone(),
    }
}

/// Tira os campos nulos. O JSON não tem infinito (`ignition_point` de quem não queima vira `null`),
/// e sem o campo volta o valor padrão, que nesses casos é infinito.
pub(crate) fn sem_nulos(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|_, x| !x.is_null());
            o.values_mut().for_each(sem_nulos);
        }
        Value::Array(a) => a.iter_mut().for_each(sem_nulos),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------------
// Esquemas
// ---------------------------------------------------------------------------------------------

/// Esquema de vetor 3D.
pub(crate) fn esquema_vec3(descricao: &str) -> Value {
    json!({
        "type": "array",
        "items": { "type": "number" },
        "minItems": 3,
        "maxItems": 3,
        "description": descricao,
    })
}

/// Esquema de objeto com as propriedades dadas, campos obrigatórios e, se pedido, os campos de
/// transformação (`posicao`, `rotacao_graus`, `escala`).
pub(crate) fn objeto(propriedades: Value, obrigatorios: &[&str], com_transform: bool) -> Value {
    let mut props: Map<String, Value> = match propriedades {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    if com_transform {
        props.insert("posicao".into(), esquema_vec3("Metros."));
        props.insert("rotacao_graus".into(), esquema_vec3("Euler."));
        props.insert(
            "escala".into(),
            json!({ "type": ["number", "array"], "description": "Número ou [x, y, z]." }),
        );
    }
    let mut o = json!({
        "type": "object",
        "properties": Value::Object(props),
        "additionalProperties": false,
    });
    if !obrigatorios.is_empty() {
        o["required"] = json!(obrigatorios);
    }
    o
}

/// Esquema de objeto vazio.
pub(crate) fn sem_argumentos() -> Value {
    objeto(json!({}), &[], false)
}

/// Id sem caracteres problemáticos, a partir de um nome base.
pub(crate) fn id_base(nome: &str) -> String {
    let limpo: String = nome
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if limpo.is_empty() {
        "entidade".into()
    } else {
        limpo
    }
}

#[cfg(test)]
mod testes_json {
    use super::sem_nulos;

    #[test]
    fn todo_material_da_biblioteca_vai_e_volta_em_json() {
        let biblioteca = materials::MaterialRegistry::builtin();
        for def in biblioteca.defs() {
            let mut j = serde_json::to_value(def).unwrap();
            sem_nulos(&mut j);
            let volta: materials::MaterialDef = serde_json::from_value(j).unwrap();
            assert_eq!(&volta, def, "{}", def.name);
        }
        assert!(!biblioteca.is_empty());
    }
}
