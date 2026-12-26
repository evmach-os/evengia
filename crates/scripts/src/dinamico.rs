//! A tabela de funções vista por Lua e TypeScript: pedidos e respostas viram objetos comuns, pelo descritor do proto. O
//! `Value` do proto vira o próprio valor (número, texto, lista, `{x, y, z}`). Daqui saem também os arquivos de tipos.

use api::scripts::Chamadas;
use prost_reflect::prost::Message as _;
use prost_reflect::{
    Cardinality, DescriptorPool, DynamicMessage, FieldDescriptor, Kind, MapKey, MessageDescriptor,
    ReflectMessage, Value,
};
use serde_json::{Map, Value as Json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::OnceLock;

const VALOR: &str = "evengia.v1.Value";

/// Uma função para Lua e TypeScript.
pub struct Funcao {
    /// Serviço (`Entities`).
    pub servico: String,
    /// Função (`Get`).
    pub nome: String,
    /// Número em [`Chamadas::chamar`].
    pub numero: usize,
    pedido: MessageDescriptor,
    resposta: MessageDescriptor,
}

/// Todas as funções, na ordem do proto.
pub fn funcoes() -> &'static [Funcao] {
    static F: OnceLock<Vec<Funcao>> = OnceLock::new();
    F.get_or_init(|| {
        let pool = match DescriptorPool::decode(api::proto::DESCRITOR) {
            Ok(p) => p,
            Err(e) => {
                tracing::error!("descritor da API ilegível: {e}");
                return Vec::new();
            }
        };
        pool.services()
            .flat_map(|s| s.methods().collect::<Vec<_>>())
            .filter_map(|m| {
                let servico = m.parent_service().name().to_string();
                Some(Funcao {
                    numero: Chamadas::metodo(&format!("{servico}.{}", m.name()))?,
                    nome: m.name().to_string(),
                    pedido: m.input(),
                    resposta: m.output(),
                    servico,
                })
            })
            .collect()
    })
}

impl Funcao {
    /// Pedido em protobuf.
    pub fn codificar(&self, pedido: &Json) -> Result<Vec<u8>, String> {
        para_mensagem(pedido, &self.pedido)
            .map(|m| m.encode_to_vec())
            .map_err(|e| format!("{}.{}: {e}", self.servico, self.nome))
    }

    /// Resposta como objeto.
    pub fn decodificar(&self, resposta: &[u8]) -> Result<Json, String> {
        DynamicMessage::decode(self.resposta.clone(), resposta)
            .map(|m| para_json(&m))
            .map_err(|e| format!("{}.{}: resposta ilegível: {e}", self.servico, self.nome))
    }
}

fn para_mensagem(j: &Json, d: &MessageDescriptor) -> Result<DynamicMessage, String> {
    let mut m = DynamicMessage::new(d.clone());
    if d.full_name() == VALOR {
        let (campo, v) = match j {
            Json::Null => return Ok(m),
            Json::Bool(b) => ("bool_value", Value::Bool(*b)),
            Json::Number(n) => match n.as_i64() {
                Some(i) => ("int_value", Value::I64(i)),
                None => ("double_value", Value::F64(n.as_f64().unwrap_or_default())),
            },
            Json::String(s) => ("string_value", Value::String(s.clone())),
            Json::Array(v) => ("list_value", {
                let lista = serde_json::json!({ "values": v });
                Value::Message(para_mensagem(&lista, &mensagem_do_campo(d, "list_value")?)?)
            }),
            Json::Object(_) => ("vec3_value", {
                Value::Message(para_mensagem(j, &mensagem_do_campo(d, "vec3_value")?)?)
            }),
        };
        m.set_field_by_name(campo, v);
        return Ok(m);
    }
    let vazio = Map::new();
    let campos = match j {
        Json::Object(o) => o,
        Json::Null => &vazio,
        Json::Array(v) if v.is_empty() => &vazio,
        _ => return Err(format!("{} precisa ser um objeto", d.name())),
    };
    for (nome, v) in campos {
        let campo = d.get_field_by_name(nome).ok_or_else(|| {
            let lista: Vec<String> = d.fields().map(|f| f.name().to_string()).collect();
            format!(
                "{} não tem o campo '{nome}' (tem: {})",
                d.name(),
                lista.join(", ")
            )
        })?;
        if !v.is_null() {
            m.set_field(&campo, para_campo(v, &campo)?);
        }
    }
    Ok(m)
}

fn mensagem_do_campo(d: &MessageDescriptor, nome: &str) -> Result<MessageDescriptor, String> {
    d.get_field_by_name(nome)
        .and_then(|f| f.kind().as_message().cloned())
        .ok_or_else(|| format!("{} sem {nome}", d.name()))
}

fn para_campo(v: &Json, f: &FieldDescriptor) -> Result<Value, String> {
    if f.is_map() {
        let par = f.kind().as_message().cloned().ok_or("mapa sem tipo")?;
        let tipo = par.map_entry_value_field().kind();
        return match v {
            Json::Object(o) => o
                .iter()
                .map(|(k, x)| Ok((MapKey::String(k.clone()), escalar(x, &tipo, f.name())?)))
                .collect::<Result<_, String>>()
                .map(Value::Map),
            Json::Array(a) if a.is_empty() => Ok(Value::Map(Default::default())),
            _ => Err(format!("'{}' precisa ser um objeto", f.name())),
        };
    }
    if f.is_list() {
        return match v {
            Json::Array(a) => a
                .iter()
                .map(|x| escalar(x, &f.kind(), f.name()))
                .collect::<Result<_, _>>()
                .map(Value::List),
            Json::Object(o) if o.is_empty() => Ok(Value::List(Vec::new())),
            _ => Err(format!("'{}' precisa ser uma lista", f.name())),
        };
    }
    escalar(v, &f.kind(), f.name())
}

fn escalar(v: &Json, k: &Kind, nome: &str) -> Result<Value, String> {
    // Lua e JavaScript têm inteiros que chegam como 3.0
    let inteiro = || {
        v.as_i64()
            .or_else(|| v.as_f64().filter(|x| x.fract() == 0.0).map(|x| x as i64))
    };
    let r = match k {
        Kind::Message(d) => return para_mensagem(v, d).map(Value::Message),
        Kind::Bool => v.as_bool().map(Value::Bool),
        Kind::String => v.as_str().map(|s| Value::String(s.into())),
        Kind::Double => v.as_f64().map(Value::F64),
        Kind::Float => v.as_f64().map(|x| Value::F32(x as f32)),
        Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 => {
            inteiro().and_then(|x| x.try_into().ok()).map(Value::I32)
        }
        Kind::Uint32 | Kind::Fixed32 => inteiro().and_then(|x| x.try_into().ok()).map(Value::U32),
        Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => inteiro().map(Value::I64),
        Kind::Uint64 | Kind::Fixed64 => inteiro().and_then(|x| x.try_into().ok()).map(Value::U64),
        Kind::Bytes => v
            .as_str()
            .map(|s| Value::Bytes(s.as_bytes().to_vec().into())),
        Kind::Enum(e) => v
            .as_str()
            .and_then(|s| e.get_value_by_name(s))
            .map(|x| Value::EnumNumber(x.number())),
    };
    r.ok_or_else(|| format!("'{nome}': {v} não serve, precisa ser {}", tipo_ts(k)))
}

fn para_json(m: &DynamicMessage) -> Json {
    let d = m.descriptor();
    if d.full_name() == VALOR {
        return match m.fields().next() {
            None => Json::Null,
            Some((_, Value::Message(x))) if x.descriptor().name() == "ValueList" => para_json(x)
                .get_mut("values")
                .map(Json::take)
                .unwrap_or_default(),
            Some((f, v)) => json(v, &f.kind()),
        };
    }
    Json::Object(
        d.fields()
            .filter(|f| !f.supports_presence() || m.has_field(f))
            .map(|f| (f.name().to_string(), json(&m.get_field(&f), &f.kind())))
            .collect(),
    )
}

fn json(v: &Value, k: &Kind) -> Json {
    match v {
        Value::Bool(b) => (*b).into(),
        Value::I32(x) => (*x).into(),
        Value::I64(x) => (*x).into(),
        Value::U32(x) => (*x).into(),
        Value::U64(x) => (*x).into(),
        Value::F32(x) => (*x as f64).into(),
        Value::F64(x) => (*x).into(),
        Value::String(s) => s.clone().into(),
        Value::Bytes(b) => b.iter().copied().collect(),
        Value::EnumNumber(n) => k
            .as_enum()
            .and_then(|e| e.get_value(*n))
            .map_or((*n).into(), |x| x.name().into()),
        Value::Message(m) => para_json(m),
        Value::List(l) => l.iter().map(|x| json(x, k)).collect(),
        Value::Map(m) => {
            let tipo = k.as_message().map(|d| d.map_entry_value_field().kind());
            // em ordem de chave: a do mapa de origem varia
            let ordenado: BTreeMap<String, &Value> = m.iter().map(|(k, v)| (chave(k), v)).collect();
            ordenado
                .into_iter()
                .map(|(c, v)| (c, json(v, tipo.as_ref().unwrap_or(k))))
                .collect::<Map<_, _>>()
                .into()
        }
    }
}

fn chave(k: &MapKey) -> String {
    match k {
        MapKey::Bool(x) => x.to_string(),
        MapKey::I32(x) => x.to_string(),
        MapKey::I64(x) => x.to_string(),
        MapKey::U32(x) => x.to_string(),
        MapKey::U64(x) => x.to_string(),
        MapKey::String(x) => x.clone(),
    }
}

// ---------------------------------------------------------------------------------------------
// Tipos para o editor de texto
// ---------------------------------------------------------------------------------------------

fn mensagens() -> BTreeMap<String, MessageDescriptor> {
    let mut v = BTreeMap::new();
    let mut fila: Vec<MessageDescriptor> = funcoes()
        .iter()
        .flat_map(|f| [f.pedido.clone(), f.resposta.clone()])
        .collect();
    while let Some(m) = fila.pop() {
        if m.full_name() == VALOR || v.contains_key(m.name()) {
            continue;
        }
        for f in m.fields() {
            let k = match f.is_map() {
                true => f
                    .kind()
                    .as_message()
                    .map(|p| p.map_entry_value_field().kind()),
                false => Some(f.kind()),
            };
            if let Some(Kind::Message(x)) = k {
                fila.push(x);
            }
        }
        v.insert(m.name().to_string(), m);
    }
    v
}

fn tipo_ts(k: &Kind) -> String {
    match k {
        Kind::Message(m) if m.full_name() == VALOR => "Valor".into(),
        Kind::Message(m) => m.name().into(),
        Kind::Bool => "boolean".into(),
        Kind::String | Kind::Bytes | Kind::Enum(_) => "string".into(),
        _ => "number".into(),
    }
}

fn tipo_lua(k: &Kind) -> String {
    match k {
        Kind::Double | Kind::Float => "number".into(),
        Kind::Message(_) | Kind::Bool | Kind::String | Kind::Bytes | Kind::Enum(_) => tipo_ts(k),
        _ => "integer".into(),
    }
}

fn tipo_do_campo(f: &FieldDescriptor, tipo: fn(&Kind) -> String, lua: bool) -> String {
    if f.is_map() {
        let v = f
            .kind()
            .as_message()
            .map(|p| tipo(&p.map_entry_value_field().kind()))
            .unwrap_or_default();
        return if lua {
            format!("table<string, {v}>")
        } else {
            format!("Record<string, {v}>")
        };
    }
    let t = tipo(&f.kind());
    if f.cardinality() == Cardinality::Repeated {
        format!("{t}[]")
    } else {
        t
    }
}

fn por_servico() -> Vec<(&'static str, Vec<&'static Funcao>)> {
    let mut v: Vec<(&str, Vec<&Funcao>)> = Vec::new();
    for f in funcoes() {
        match v.last_mut() {
            Some((s, l)) if *s == f.servico => l.push(f),
            _ => v.push((&f.servico, vec![f])),
        }
    }
    v
}

/// `evengia.d.ts`.
pub fn tipos_typescript() -> String {
    let mut s = String::from(include_str!("tipos.d.ts"));
    for (nome, m) in mensagens() {
        let _ = writeln!(s, "\ndeclare interface {nome} {{");
        for f in m.fields() {
            let t = tipo_do_campo(&f, tipo_ts, false);
            let _ = writeln!(s, "  {}?: {t};", f.name());
        }
        s.push_str("}\n");
    }
    s.push_str("\ndeclare const evengia: {\n");
    for (servico, fs) in por_servico() {
        let _ = writeln!(s, "  {servico}: {{");
        for f in fs {
            let _ = writeln!(
                s,
                "    {}(pedido?: {}): Required<{}>;",
                f.nome,
                f.pedido.name(),
                f.resposta.name()
            );
        }
        s.push_str("  };\n");
    }
    s.push_str("};\n");
    s
}

/// `evengia.lua` (anotações do Lua Language Server).
pub fn tipos_lua() -> String {
    let mut s = String::from(include_str!("tipos.lua"));
    for (nome, m) in mensagens() {
        let _ = writeln!(s, "\n---@class {nome}");
        for f in m.fields() {
            let t = tipo_do_campo(&f, tipo_lua, true);
            let _ = writeln!(s, "---@field {}? {t}", f.name());
        }
    }
    s.push_str("\nevengia = {}\n");
    for (servico, fs) in por_servico() {
        let _ = writeln!(s, "\nevengia.{servico} = {{}}");
        for f in fs {
            let _ = writeln!(
                s,
                "\n---@param pedido? {}\n---@return {}\nfunction evengia.{servico}.{}(pedido) end",
                f.pedido.name(),
                f.resposta.name(),
                f.nome
            );
        }
    }
    s
}
