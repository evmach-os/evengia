//! Conversões entre os tipos do `world`/`game` e as mensagens do proto.

use crate::error::{ApiError, ApiResult};
use crate::proto;
use glam::{Quat, Vec3};
use sim_core::Transform;
use world::{Value, ValueMap};

/// `Vec3` → proto.
pub fn vec3_to_proto(v: Vec3) -> proto::Vec3 {
    proto::Vec3 {
        x: v.x,
        y: v.y,
        z: v.z,
    }
}

/// proto → `Vec3` (ausente = zero).
pub fn vec3_from_proto(v: Option<&proto::Vec3>) -> Vec3 {
    v.map_or(Vec3::ZERO, |v| Vec3::new(v.x, v.y, v.z))
}

/// `Transform` → proto.
pub fn transform_to_proto(t: &Transform) -> proto::Transform {
    proto::Transform {
        translation: Some(vec3_to_proto(t.translation)),
        rotation: Some(proto::Quat {
            x: t.rotation.x,
            y: t.rotation.y,
            z: t.rotation.z,
            w: t.rotation.w,
        }),
        scale: Some(vec3_to_proto(t.scale)),
    }
}

/// proto → `Transform`. Rotação ausente ou nula = identidade; escala ausente ou nula = 1.
pub fn transform_from_proto(t: Option<&proto::Transform>) -> ApiResult<Transform> {
    let Some(t) = t else {
        return Ok(Transform::IDENTITY);
    };
    let translation = vec3_from_proto(t.translation.as_ref());
    let rotation = match &t.rotation {
        Some(q) if q.x != 0.0 || q.y != 0.0 || q.z != 0.0 || q.w != 0.0 => {
            let q = Quat::from_xyzw(q.x, q.y, q.z, q.w);
            if !q.is_finite() {
                return Err(ApiError::invalid("rotação com valores não finitos"));
            }
            q.normalize()
        }
        _ => Quat::IDENTITY,
    };
    let scale = match &t.scale {
        Some(s) if s.x != 0.0 || s.y != 0.0 || s.z != 0.0 => Vec3::new(s.x, s.y, s.z),
        _ => Vec3::ONE,
    };
    if !translation.is_finite() || !scale.is_finite() {
        return Err(ApiError::invalid("transformação com valores não finitos"));
    }
    Ok(Transform {
        translation,
        rotation,
        scale,
    })
}

/// Valor do `world` → proto. Mapas viram texto JSON (o proto não tem mapa em `Value`).
pub fn value_to_proto(v: &Value) -> proto::Value {
    use proto::value::Kind;
    let kind = match v {
        Value::Bool(b) => Kind::BoolValue(*b),
        Value::Int(i) => Kind::IntValue(*i),
        Value::Float(f) => Kind::DoubleValue(*f),
        Value::Text(s) => Kind::StringValue(s.clone()),
        Value::Vec3(v) => Kind::Vec3Value(vec3_to_proto(*v)),
        Value::List(l) => Kind::ListValue(proto::ValueList {
            values: l.iter().map(value_to_proto).collect(),
        }),
        Value::Map(_) => Kind::StringValue(serde_json::to_string(v).unwrap_or_default()),
    };
    proto::Value { kind: Some(kind) }
}

/// proto → valor do `world` (`None` = valor vazio, sem `kind`).
pub fn value_from_proto(v: &proto::Value) -> Option<Value> {
    use proto::value::Kind;
    Some(match v.kind.as_ref()? {
        Kind::BoolValue(b) => Value::Bool(*b),
        Kind::IntValue(i) => Value::Int(*i),
        Kind::DoubleValue(d) => Value::Float(*d),
        Kind::StringValue(s) => Value::Text(s.clone()),
        Kind::Vec3Value(v) => Value::Vec3(Vec3::new(v.x, v.y, v.z)),
        Kind::ListValue(l) => Value::List(l.values.iter().filter_map(value_from_proto).collect()),
    })
}

/// Mapa do `world` → mapa do proto.
pub fn map_to_proto(m: &ValueMap) -> std::collections::HashMap<String, proto::Value> {
    m.iter()
        .map(|(k, v)| (k.clone(), value_to_proto(v)))
        .collect()
}

/// Mapa do proto → mapa do `world` (ordenado; valores vazios saem).
pub fn map_from_proto(m: &std::collections::HashMap<String, proto::Value>) -> ValueMap {
    m.iter()
        .filter_map(|(k, v)| value_from_proto(v).map(|v| (k.clone(), v)))
        .collect()
}
