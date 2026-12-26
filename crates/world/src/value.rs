//! Valor dinâmico do mundo: parâmetros de gerador, formas SDF, definições de corpo, variáveis de
//! jogo, propriedades de marcador e dados de evento.
//!
//! [`Value`] é a ponte entre partes da cena que ainda não têm tipo fixo no `world` (os crates de
//! geradores, corpos e jogo definem os seus) e os formatos de arquivo:
//!
//! - Em formatos legíveis (RON, JSON) o valor aparece na forma natural: `true`, `3`, `2.5`,
//!   `"pedra"`, `[1, 2]`, `{"chave": 1}`; um vetor 3D aparece como `(x: 1.0, y: 2.0, z: 3.0)`
//!   em RON e `{"x": 1.0, "y": 2.0, "z": 3.0}` em JSON. Um mapa com exatamente as chaves
//!   `x`, `y`, `z` numéricas é lido como vetor.
//! - Em formatos binários (postcard, nos snapshots e replays) o valor vai marcado pelo tipo.
//!
//! [`Value::from_serialize`] e [`Value::deserialize_into`] convertem de e para qualquer tipo
//! `serde`, o que permite trocar um `Value` pelo tipo definitivo sem mudar os arquivos.

use glam::Vec3;
use serde::de::{self, DeserializeOwned, IntoDeserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{self, SerializeMap, SerializeStruct};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;

/// Mapa ordenado de valores (ordem estável: determinismo e diffs limpos).
pub type ValueMap = BTreeMap<String, Value>;

/// Valor dinâmico.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Booleano.
    Bool(bool),
    /// Inteiro com sinal de 64 bits.
    Int(i64),
    /// Número real de 64 bits.
    Float(f64),
    /// Texto.
    Text(String),
    /// Vetor 3D (posições, direções, escalas).
    Vec3(Vec3),
    /// Lista.
    List(Vec<Value>),
    /// Mapa ordenado por chave.
    Map(ValueMap),
}

/// Erro de conversão ou de acesso a um [`Value`].
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ValueError {
    /// Mensagem livre (vinda do serde ou da conversão).
    #[error("{0}")]
    Mensagem(String),
    /// Caminho inexistente.
    #[error("caminho '{0}' não existe no valor")]
    CaminhoInexistente(String),
    /// Tipo inesperado.
    #[error("esperado {esperado}, encontrado {encontrado}")]
    Tipo {
        /// Tipo esperado.
        esperado: &'static str,
        /// Tipo encontrado.
        encontrado: &'static str,
    },
    /// Texto RON inválido.
    #[error("RON inválido: {0}")]
    Ron(String),
}

impl de::Error for ValueError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        ValueError::Mensagem(msg.to_string())
    }
}

impl ser::Error for ValueError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        ValueError::Mensagem(msg.to_string())
    }
}

impl Default for Value {
    fn default() -> Self {
        Value::Map(ValueMap::new())
    }
}

impl Value {
    /// Mapa vazio.
    pub fn map() -> Self {
        Value::Map(ValueMap::new())
    }

    /// Mapa a partir de pares chave/valor.
    pub fn map_from<K: Into<String>, V: Into<Value>>(
        pares: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Value::Map(
            pares
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    /// Nome do tipo em português (mensagens de erro e validação).
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Bool(_) => "booleano",
            Value::Int(_) => "inteiro",
            Value::Float(_) => "real",
            Value::Text(_) => "texto",
            Value::Vec3(_) => "vetor",
            Value::List(_) => "lista",
            Value::Map(_) => "mapa",
        }
    }

    /// Booleano, se for.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Inteiro (aceita real sem parte fracionária).
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            Value::Float(f) if f.fract() == 0.0 && f.is_finite() => Some(*f as i64),
            _ => None,
        }
    }

    /// Número real (aceita inteiro).
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// Número real de 32 bits (aceita inteiro).
    pub fn as_f32(&self) -> Option<f32> {
        self.as_f64().map(|f| f as f32)
    }

    /// Texto, se for.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    /// Vetor 3D. Aceita `Vec3`, lista de 3 números ou mapa `{x, y, z}`.
    pub fn as_vec3(&self) -> Option<Vec3> {
        match self {
            Value::Vec3(v) => Some(*v),
            Value::List(l) if l.len() == 3 => {
                Some(Vec3::new(l[0].as_f32()?, l[1].as_f32()?, l[2].as_f32()?))
            }
            Value::Map(m) => xyz_from_map(m),
            _ => None,
        }
    }

    /// Lista, se for.
    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }

    /// Mapa, se for.
    pub fn as_map(&self) -> Option<&ValueMap> {
        match self {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }

    /// Mapa mutável, se for.
    pub fn as_map_mut(&mut self) -> Option<&mut ValueMap> {
        match self {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }

    /// Valor de uma chave (só em mapas).
    pub fn get(&self, chave: &str) -> Option<&Value> {
        self.as_map().and_then(|m| m.get(chave))
    }

    /// Real de uma chave do mapa, com padrão.
    pub fn get_f32(&self, chave: &str, padrao: f32) -> f32 {
        self.get(chave).and_then(Value::as_f32).unwrap_or(padrao)
    }

    /// Texto de uma chave do mapa, com padrão.
    pub fn get_str<'a>(&'a self, chave: &str, padrao: &'a str) -> &'a str {
        self.get(chave).and_then(Value::as_str).unwrap_or(padrao)
    }

    /// Booleano de uma chave do mapa, com padrão.
    pub fn get_bool(&self, chave: &str, padrao: bool) -> bool {
        self.get(chave).and_then(Value::as_bool).unwrap_or(padrao)
    }

    /// Vetor de uma chave do mapa, com padrão.
    pub fn get_vec3(&self, chave: &str, padrao: Vec3) -> Vec3 {
        self.get(chave).and_then(Value::as_vec3).unwrap_or(padrao)
    }

    /// "Verdade" do valor: booleano, número diferente de zero, texto não vazio, coleção não vazia.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Text(s) => !s.is_empty() && s != "false",
            Value::Vec3(v) => *v != Vec3::ZERO,
            Value::List(l) => !l.is_empty(),
            Value::Map(m) => !m.is_empty(),
        }
    }

    /// Valor no caminho (`"a.b.0.c"`: chaves de mapa e índices de lista separados por ponto).
    /// Num vetor, os componentes são `x`, `y` e `z`.
    pub fn get_path(&self, caminho: &str) -> Option<Value> {
        let mut atual = self.clone();
        for seg in split_path(caminho) {
            atual = match &atual {
                Value::Map(m) => m.get(seg)?.clone(),
                Value::List(l) => l.get(seg.parse::<usize>().ok()?)?.clone(),
                Value::Vec3(v) => Value::Float(vec3_component(*v, seg)? as f64),
                _ => return None,
            };
        }
        Some(atual)
    }

    /// Define (ou remove, com `None`) o valor no caminho e devolve o anterior. Mapas
    /// intermediários que faltam são criados.
    pub fn set_path(
        &mut self,
        caminho: &str,
        valor: Option<Value>,
    ) -> Result<Option<Value>, ValueError> {
        let segs: Vec<&str> = split_path(caminho).collect();
        if segs.is_empty() {
            let antes = std::mem::replace(self, valor.unwrap_or_default());
            return Ok(Some(antes));
        }
        set_path_rec(self, &segs, valor, caminho)
    }

    /// Visita todos os textos (inclusive chaves não), permitindo trocá-los por outro valor.
    pub fn visit_texts_mut(&mut self, f: &mut impl FnMut(&str) -> Option<Value>) {
        match self {
            Value::Text(s) => {
                if let Some(novo) = f(s) {
                    *self = novo;
                }
            }
            Value::List(l) => l.iter_mut().for_each(|v| v.visit_texts_mut(f)),
            Value::Map(m) => m.values_mut().for_each(|v| v.visit_texts_mut(f)),
            _ => {}
        }
    }

    /// Converte qualquer valor `serde` em [`Value`]. Vetores `glam::Vec3` viram [`Value::Vec3`];
    /// campos `None` são omitidos; variantes de enum viram `"Nome"` ou `{"Nome": conteúdo}`.
    pub fn from_serialize<T: Serialize + ?Sized>(valor: &T) -> Result<Value, ValueError> {
        valor
            .serialize(ValueSerializer)?
            .ok_or_else(|| ValueError::Mensagem("valor ausente (None) no topo".into()))
    }

    /// Converte o valor num tipo `serde` (o inverso de [`Value::from_serialize`]).
    pub fn deserialize_into<T: DeserializeOwned>(&self) -> Result<T, ValueError> {
        T::deserialize(ValueDe(self))
    }

    /// Texto RON compacto.
    pub fn to_ron(&self) -> String {
        ron::to_string(self).unwrap_or_else(|e| format!("<erro: {e}>"))
    }

    /// Texto RON legível (com quebras de linha).
    pub fn to_ron_pretty(&self) -> String {
        let cfg = ron::ser::PrettyConfig::new().new_line("\n".to_string());
        ron::ser::to_string_pretty(self, cfg).unwrap_or_else(|e| format!("<erro: {e}>"))
    }

    /// Lê de texto RON.
    pub fn from_ron(texto: &str) -> Result<Value, ValueError> {
        ron::from_str(texto).map_err(|e| ValueError::Ron(e.to_string()))
    }

    /// Converte para JSON (vetores viram `{"x", "y", "z"}`).
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Value::Bool(b) => serde_json::Value::Bool(*b),
            Value::Int(i) => serde_json::Value::from(*i),
            Value::Float(f) => serde_json::Number::from_f64(*f)
                .map(serde_json::Value::Number)
                .unwrap_or_else(|| serde_json::Value::String(f.to_string())),
            Value::Text(s) => serde_json::Value::String(s.clone()),
            Value::Vec3(v) => serde_json::json!({ "x": v.x, "y": v.y, "z": v.z }),
            Value::List(l) => serde_json::Value::Array(l.iter().map(Value::to_json).collect()),
            Value::Map(m) => {
                serde_json::Value::Object(m.iter().map(|(k, v)| (k.clone(), v.to_json())).collect())
            }
        }
    }

    /// Converte de JSON. `null` não tem equivalente e dá erro (em mapas, a chave é omitida).
    pub fn from_json(json: &serde_json::Value) -> Result<Value, ValueError> {
        Ok(match json {
            serde_json::Value::Null => {
                return Err(ValueError::Mensagem(
                    "JSON null não tem valor equivalente".into(),
                ));
            }
            serde_json::Value::Bool(b) => Value::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Value::Int(i)
                } else {
                    Value::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => Value::Text(s.clone()),
            serde_json::Value::Array(a) => {
                Value::List(a.iter().map(Value::from_json).collect::<Result<_, _>>()?)
            }
            serde_json::Value::Object(o) => {
                let mut m = ValueMap::new();
                for (k, v) in o {
                    if !v.is_null() {
                        m.insert(k.clone(), Value::from_json(v)?);
                    }
                }
                normalize_map(m)
            }
        })
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Text(s) => f.write_str(s),
            outro => f.write_str(&outro.to_ron()),
        }
    }
}

fn split_path(caminho: &str) -> impl Iterator<Item = &str> {
    caminho.split('.').filter(|s| !s.is_empty())
}

fn vec3_component(v: Vec3, seg: &str) -> Option<f32> {
    match seg {
        "x" | "0" => Some(v.x),
        "y" | "1" => Some(v.y),
        "z" | "2" => Some(v.z),
        _ => None,
    }
}

fn set_path_rec(
    alvo: &mut Value,
    segs: &[&str],
    valor: Option<Value>,
    caminho: &str,
) -> Result<Option<Value>, ValueError> {
    let seg = segs[0];
    let ultimo = segs.len() == 1;
    match alvo {
        Value::Map(m) => {
            if ultimo {
                return Ok(match valor {
                    Some(v) => m.insert(seg.to_string(), v),
                    None => m.remove(seg),
                });
            }
            if valor.is_none() && !m.contains_key(seg) {
                return Ok(None);
            }
            let filho = m.entry(seg.to_string()).or_insert_with(Value::map);
            set_path_rec(filho, &segs[1..], valor, caminho)
        }
        Value::List(l) => {
            let i: usize = seg
                .parse()
                .map_err(|_| ValueError::CaminhoInexistente(caminho.to_string()))?;
            if ultimo {
                return match valor {
                    Some(v) if i < l.len() => Ok(Some(std::mem::replace(&mut l[i], v))),
                    Some(v) if i == l.len() => {
                        l.push(v);
                        Ok(None)
                    }
                    None if i < l.len() => Ok(Some(l.remove(i))),
                    _ => Err(ValueError::CaminhoInexistente(caminho.to_string())),
                };
            }
            let filho = l
                .get_mut(i)
                .ok_or_else(|| ValueError::CaminhoInexistente(caminho.to_string()))?;
            set_path_rec(filho, &segs[1..], valor, caminho)
        }
        Value::Vec3(v) if ultimo => {
            let novo = valor
                .as_ref()
                .and_then(Value::as_f32)
                .ok_or(ValueError::Tipo {
                    esperado: "real",
                    encontrado: valor.as_ref().map_or("nada", Value::type_name),
                })?;
            let comp = match seg {
                "x" | "0" => &mut v.x,
                "y" | "1" => &mut v.y,
                "z" | "2" => &mut v.z,
                _ => return Err(ValueError::CaminhoInexistente(caminho.to_string())),
            };
            let antes = *comp;
            *comp = novo;
            Ok(Some(Value::Float(antes as f64)))
        }
        _ => Err(ValueError::CaminhoInexistente(caminho.to_string())),
    }
}

fn xyz_from_map(m: &ValueMap) -> Option<Vec3> {
    if m.len() != 3 {
        return None;
    }
    Some(Vec3::new(
        m.get("x")?.as_f32()?,
        m.get("y")?.as_f32()?,
        m.get("z")?.as_f32()?,
    ))
}

/// Mapa `{x, y, z}` numérico vira vetor; os demais ficam como mapa.
fn normalize_map(m: ValueMap) -> Value {
    match xyz_from_map(&m) {
        Some(v) => Value::Vec3(v),
        None => Value::Map(m),
    }
}

/// Real de 32 bits guardado como 64 bits com a menor representação decimal (sem "ruído" como
/// `0.10000000149011612` nos arquivos de texto).
fn f32_to_f64_limpo(v: f32) -> f64 {
    if !v.is_finite() {
        return v as f64;
    }
    format!("{v}").parse::<f64>().unwrap_or(v as f64)
}

// ---------------------------------------------------------------------------------------------
// From
// ---------------------------------------------------------------------------------------------

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Value::Int(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v as i64)
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Value::Int(v as i64)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}
impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Value::Float(f32_to_f64_limpo(v))
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Text(v.to_string())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::Text(v)
    }
}
impl From<Vec3> for Value {
    fn from(v: Vec3) -> Self {
        Value::Vec3(v)
    }
}
impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Self {
        Value::List(v)
    }
}
impl From<ValueMap> for Value {
    fn from(v: ValueMap) -> Self {
        Value::Map(v)
    }
}

// ---------------------------------------------------------------------------------------------
// Serialize / Deserialize do próprio Value
// ---------------------------------------------------------------------------------------------

/// Representação binária marcada (formatos não autodescritivos, como postcard).
#[derive(Serialize, Deserialize)]
enum ValueRepr {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Vec3([f32; 3]),
    List(Vec<Value>),
    Map(ValueMap),
}

#[derive(Serialize)]
enum ValueReprRef<'a> {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(&'a str),
    Vec3([f32; 3]),
    List(&'a [Value]),
    Map(&'a ValueMap),
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if !s.is_human_readable() {
            let r = match self {
                Value::Bool(b) => ValueReprRef::Bool(*b),
                Value::Int(i) => ValueReprRef::Int(*i),
                Value::Float(f) => ValueReprRef::Float(*f),
                Value::Text(t) => ValueReprRef::Text(t),
                Value::Vec3(v) => ValueReprRef::Vec3(v.to_array()),
                Value::List(l) => ValueReprRef::List(l),
                Value::Map(m) => ValueReprRef::Map(m),
            };
            return r.serialize(s);
        }
        match self {
            Value::Bool(b) => s.serialize_bool(*b),
            Value::Int(i) => s.serialize_i64(*i),
            Value::Float(f) => s.serialize_f64(*f),
            Value::Text(t) => s.serialize_str(t),
            Value::Vec3(v) => {
                let mut st = s.serialize_struct("Vec3", 3)?;
                st.serialize_field("x", &v.x)?;
                st.serialize_field("y", &v.y)?;
                st.serialize_field("z", &v.z)?;
                st.end()
            }
            Value::List(l) => l.serialize(s),
            Value::Map(m) => {
                let mut mp = s.serialize_map(Some(m.len()))?;
                for (k, v) in m {
                    mp.serialize_entry(k, v)?;
                }
                mp.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if !d.is_human_readable() {
            let r = ValueRepr::deserialize(d)?;
            return Ok(match r {
                ValueRepr::Bool(b) => Value::Bool(b),
                ValueRepr::Int(i) => Value::Int(i),
                ValueRepr::Float(f) => Value::Float(f),
                ValueRepr::Text(t) => Value::Text(t),
                ValueRepr::Vec3(v) => Value::Vec3(Vec3::from_array(v)),
                ValueRepr::List(l) => Value::List(l),
                ValueRepr::Map(m) => Value::Map(m),
            });
        }
        d.deserialize_any(ValueVisitor)
    }
}

struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("um valor (booleano, número, texto, vetor, lista ou mapa)")
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Int(v))
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Value, E> {
        Ok(i64::try_from(v).map_or(Value::Float(v as f64), Value::Int))
    }
    fn visit_i128<E: de::Error>(self, v: i128) -> Result<Value, E> {
        Ok(i64::try_from(v).map_or(Value::Float(v as f64), Value::Int))
    }
    fn visit_u128<E: de::Error>(self, v: u128) -> Result<Value, E> {
        Ok(i64::try_from(v).map_or(Value::Float(v as f64), Value::Int))
    }
    fn visit_f32<E: de::Error>(self, v: f32) -> Result<Value, E> {
        Ok(Value::Float(f32_to_f64_limpo(v)))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Value, E> {
        Ok(Value::Float(v))
    }
    fn visit_char<E: de::Error>(self, v: char) -> Result<Value, E> {
        Ok(Value::Text(v.to_string()))
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::Text(v.to_string()))
    }
    fn visit_string<E: de::Error>(self, v: String) -> Result<Value, E> {
        Ok(Value::Text(v))
    }
    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::map())
    }
    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Err(E::custom("None não tem valor equivalente (omita o campo)"))
    }
    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        Value::deserialize(d)
    }
    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        Value::deserialize(d)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut l = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
        while let Some(v) = seq.next_element::<Value>()? {
            l.push(v);
        }
        Ok(Value::List(l))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut m = ValueMap::new();
        while let Some(k) = map.next_key::<Value>()? {
            let chave = match k {
                Value::Text(s) => s,
                outro => outro.to_ron(),
            };
            let v = map.next_value::<Value>()?;
            m.insert(chave, v);
        }
        Ok(normalize_map(m))
    }
}

// ---------------------------------------------------------------------------------------------
// Deserializador: Value → tipo serde
// ---------------------------------------------------------------------------------------------

struct ValueDe<'a>(&'a Value);

struct SeqDe<'a> {
    itens: std::slice::Iter<'a, Value>,
}

impl<'de> SeqAccess<'de> for SeqDe<'_> {
    type Error = ValueError;
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ValueError> {
        match self.itens.next() {
            Some(v) => seed.deserialize(ValueDe(v)).map(Some),
            None => Ok(None),
        }
    }
    fn size_hint(&self) -> Option<usize> {
        Some(self.itens.len())
    }
}

struct FloatSeq {
    itens: Vec<f32>,
    i: usize,
}

impl<'de> SeqAccess<'de> for FloatSeq {
    type Error = ValueError;
    fn next_element_seed<T: de::DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, ValueError> {
        if self.i >= self.itens.len() {
            return Ok(None);
        }
        let v = self.itens[self.i];
        self.i += 1;
        seed.deserialize(v.into_deserializer()).map(Some)
    }
}

struct MapDe<'a> {
    itens: std::collections::btree_map::Iter<'a, String, Value>,
    pendente: Option<&'a Value>,
}

impl<'de> MapAccess<'de> for MapDe<'_> {
    type Error = ValueError;
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, ValueError> {
        match self.itens.next() {
            Some((k, v)) => {
                self.pendente = Some(v);
                seed.deserialize(k.as_str().into_deserializer()).map(Some)
            }
            None => Ok(None),
        }
    }
    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, ValueError> {
        let v = self
            .pendente
            .take()
            .ok_or_else(|| ValueError::Mensagem("valor de mapa sem chave".into()))?;
        seed.deserialize(ValueDe(v))
    }
}

struct Vec3MapDe {
    v: [f32; 3],
    i: usize,
}

impl<'de> MapAccess<'de> for Vec3MapDe {
    type Error = ValueError;
    fn next_key_seed<K: de::DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, ValueError> {
        const NOMES: [&str; 3] = ["x", "y", "z"];
        if self.i >= 3 {
            return Ok(None);
        }
        seed.deserialize(NOMES[self.i].into_deserializer())
            .map(Some)
    }
    fn next_value_seed<V: de::DeserializeSeed<'de>>(
        &mut self,
        seed: V,
    ) -> Result<V::Value, ValueError> {
        let v = self.v[self.i.min(2)];
        self.i += 1;
        seed.deserialize(v.into_deserializer())
    }
}

struct EnumDe<'a> {
    variante: &'a str,
    conteudo: Option<&'a Value>,
}

impl<'de, 'a> de::EnumAccess<'de> for EnumDe<'a> {
    type Error = ValueError;
    type Variant = VariantDe<'a>;
    fn variant_seed<V: de::DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, VariantDe<'a>), ValueError> {
        let v = seed.deserialize(self.variante.into_deserializer())?;
        Ok((v, VariantDe(self.conteudo)))
    }
}

struct VariantDe<'a>(Option<&'a Value>);

impl<'de> de::VariantAccess<'de> for VariantDe<'_> {
    type Error = ValueError;
    fn unit_variant(self) -> Result<(), ValueError> {
        Ok(())
    }
    fn newtype_variant_seed<T: de::DeserializeSeed<'de>>(
        self,
        seed: T,
    ) -> Result<T::Value, ValueError> {
        match self.0 {
            Some(v) => seed.deserialize(ValueDe(v)),
            None => seed.deserialize(ValueDe(&Value::map())),
        }
    }
    fn tuple_variant<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        match self.0 {
            Some(v) => de::Deserializer::deserialize_seq(ValueDe(v), visitor),
            None => Err(ValueError::Mensagem(
                "variante de tupla sem conteúdo".into(),
            )),
        }
    }
    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        match self.0 {
            Some(v) => de::Deserializer::deserialize_struct(ValueDe(v), "", fields, visitor),
            None => visitor.visit_map(MapDe {
                itens: EMPTY_MAP.iter(),
                pendente: None,
            }),
        }
    }
}

static EMPTY_MAP: ValueMap = ValueMap::new();

macro_rules! de_int {
    ($($m:ident),*) => {$(
        fn $m<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
            match self.0 {
                Value::Float(f) if f.fract() == 0.0 => visitor.visit_i64(*f as i64),
                _ => self.deserialize_any(visitor),
            }
        }
    )*};
}

impl<'de> Deserializer<'de> for ValueDe<'_> {
    type Error = ValueError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Bool(b) => visitor.visit_bool(*b),
            Value::Int(i) => visitor.visit_i64(*i),
            Value::Float(f) => visitor.visit_f64(*f),
            Value::Text(s) => visitor.visit_str(s),
            // Na forma "qualquer", o vetor aparece como mapa {x, y, z}: assim um campo do tipo
            // `Value` o reconhece como vetor; tipos que pedem sequência (glam) recebem sequência.
            Value::Vec3(v) => visitor.visit_map(Vec3MapDe {
                v: v.to_array(),
                i: 0,
            }),
            Value::List(l) => visitor.visit_seq(SeqDe { itens: l.iter() }),
            Value::Map(m) => visitor.visit_map(MapDe {
                itens: m.iter(),
                pendente: None,
            }),
        }
    }

    fn deserialize_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Vec3(v) => visitor.visit_seq(FloatSeq {
                itens: v.to_array().to_vec(),
                i: 0,
            }),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_tuple<V: Visitor<'de>>(
        self,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.deserialize_seq(visitor)
    }

    fn deserialize_tuple_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _len: usize,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.deserialize_seq(visitor)
    }

    de_int!(
        deserialize_i8,
        deserialize_i16,
        deserialize_i32,
        deserialize_i64,
        deserialize_u8,
        deserialize_u16,
        deserialize_u32,
        deserialize_u64
    );

    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Int(i) => visitor.visit_f32(*i as f32),
            Value::Float(f) => visitor.visit_f32(*f as f32),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_f64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Int(i) => visitor.visit_f64(*i as f64),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        visitor.visit_some(self)
    }

    fn deserialize_unit<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Map(m) if m.is_empty() => visitor.visit_unit(),
            Value::List(l) if l.is_empty() => visitor.visit_unit(),
            outro => Err(ValueError::Tipo {
                esperado: "vazio",
                encontrado: outro.type_name(),
            }),
        }
    }

    fn deserialize_unit_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        self.deserialize_unit(visitor)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Vec3(v) => visitor.visit_map(Vec3MapDe {
                v: v.to_array(),
                i: 0,
            }),
            _ => self.deserialize_any(visitor),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, ValueError> {
        match self.0 {
            Value::Text(s) => visitor.visit_enum(EnumDe {
                variante: s,
                conteudo: None,
            }),
            Value::Map(m) if m.len() == 1 => {
                let (k, v) = m
                    .iter()
                    .next()
                    .ok_or_else(|| ValueError::Mensagem("mapa vazio".into()))?;
                visitor.visit_enum(EnumDe {
                    variante: k,
                    conteudo: Some(v),
                })
            }
            outro => Err(ValueError::Tipo {
                esperado: "variante (texto ou mapa de uma chave)",
                encontrado: outro.type_name(),
            }),
        }
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, ValueError> {
        visitor.visit_unit()
    }

    serde::forward_to_deserialize_any! {
        bool i128 u128 char str string bytes byte_buf map identifier
    }
}

// ---------------------------------------------------------------------------------------------
// Serializador: tipo serde → Value
// ---------------------------------------------------------------------------------------------

/// Serializa em `Option<Value>`: `None` = ausente (campo omitido).
struct ValueSerializer;

type Saida = Option<Value>;

fn presente(v: Saida, onde: &str) -> Result<Value, ValueError> {
    v.ok_or_else(|| ValueError::Mensagem(format!("valor ausente (None) em {onde}")))
}

impl Serializer for ValueSerializer {
    type Ok = Saida;
    type Error = ValueError;
    type SerializeSeq = SeqSer;
    type SerializeTuple = SeqSer;
    type SerializeTupleStruct = SeqSer;
    type SerializeTupleVariant = VariantSeqSer;
    type SerializeMap = MapSer;
    type SerializeStruct = MapSer;
    type SerializeStructVariant = VariantMapSer;

    fn serialize_bool(self, v: bool) -> Result<Saida, ValueError> {
        Ok(Some(Value::Bool(v)))
    }
    fn serialize_i8(self, v: i8) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_i16(self, v: i16) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_i32(self, v: i32) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_i64(self, v: i64) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v)))
    }
    fn serialize_u8(self, v: u8) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_u16(self, v: u16) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_u32(self, v: u32) -> Result<Saida, ValueError> {
        Ok(Some(Value::Int(v as i64)))
    }
    fn serialize_u64(self, v: u64) -> Result<Saida, ValueError> {
        Ok(Some(
            i64::try_from(v).map_or(Value::Float(v as f64), Value::Int),
        ))
    }
    fn serialize_f32(self, v: f32) -> Result<Saida, ValueError> {
        Ok(Some(Value::Float(f32_to_f64_limpo(v))))
    }
    fn serialize_f64(self, v: f64) -> Result<Saida, ValueError> {
        Ok(Some(Value::Float(v)))
    }
    fn serialize_char(self, v: char) -> Result<Saida, ValueError> {
        Ok(Some(Value::Text(v.to_string())))
    }
    fn serialize_str(self, v: &str) -> Result<Saida, ValueError> {
        Ok(Some(Value::Text(v.to_string())))
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Saida, ValueError> {
        Ok(Some(Value::List(
            v.iter().map(|b| Value::Int(*b as i64)).collect(),
        )))
    }
    fn serialize_none(self) -> Result<Saida, ValueError> {
        Ok(None)
    }
    fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Saida, ValueError> {
        v.serialize(self)
    }
    fn serialize_unit(self) -> Result<Saida, ValueError> {
        Ok(Some(Value::map()))
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<Saida, ValueError> {
        Ok(Some(Value::map()))
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _idx: u32,
        variante: &'static str,
    ) -> Result<Saida, ValueError> {
        Ok(Some(Value::Text(variante.to_string())))
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        v: &T,
    ) -> Result<Saida, ValueError> {
        v.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _idx: u32,
        variante: &'static str,
        v: &T,
    ) -> Result<Saida, ValueError> {
        let inner = v.serialize(ValueSerializer)?.unwrap_or_default();
        Ok(Some(Value::map_from([(variante, inner)])))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<SeqSer, ValueError> {
        Ok(SeqSer {
            itens: Vec::with_capacity(len.unwrap_or(0)),
            nome: "",
        })
    }
    fn serialize_tuple(self, len: usize) -> Result<SeqSer, ValueError> {
        self.serialize_seq(Some(len))
    }
    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<SeqSer, ValueError> {
        Ok(SeqSer {
            itens: Vec::with_capacity(len),
            nome: name,
        })
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _idx: u32,
        variante: &'static str,
        len: usize,
    ) -> Result<VariantSeqSer, ValueError> {
        Ok(VariantSeqSer {
            variante,
            itens: Vec::with_capacity(len),
        })
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<MapSer, ValueError> {
        Ok(MapSer {
            mapa: ValueMap::new(),
            chave: None,
        })
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<MapSer, ValueError> {
        self.serialize_map(None)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _idx: u32,
        variante: &'static str,
        _len: usize,
    ) -> Result<VariantMapSer, ValueError> {
        Ok(VariantMapSer {
            variante,
            mapa: ValueMap::new(),
        })
    }
}

struct SeqSer {
    itens: Vec<Value>,
    nome: &'static str,
}

impl SeqSer {
    fn push<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        let v = presente(v.serialize(ValueSerializer)?, "lista")?;
        self.itens.push(v);
        Ok(())
    }
    fn fim(self) -> Saida {
        if (self.nome == "Vec3" || self.nome == "Vec3A")
            && self.itens.len() == 3
            && let Some(v) = Value::List(self.itens.clone()).as_vec3()
        {
            return Some(Value::Vec3(v));
        }
        Some(Value::List(self.itens))
    }
}

impl ser::SerializeSeq for SeqSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        self.push(v)
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(self.fim())
    }
}

impl ser::SerializeTuple for SeqSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        self.push(v)
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(self.fim())
    }
}

impl ser::SerializeTupleStruct for SeqSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        self.push(v)
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(self.fim())
    }
}

struct VariantSeqSer {
    variante: &'static str,
    itens: Vec<Value>,
}

impl ser::SerializeTupleVariant for VariantSeqSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        let v = presente(v.serialize(ValueSerializer)?, self.variante)?;
        self.itens.push(v);
        Ok(())
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(Some(Value::map_from([(
            self.variante,
            Value::List(self.itens),
        )])))
    }
}

struct MapSer {
    mapa: ValueMap,
    chave: Option<String>,
}

impl ser::SerializeMap for MapSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, k: &T) -> Result<(), ValueError> {
        let k = presente(k.serialize(ValueSerializer)?, "chave de mapa")?;
        self.chave = Some(match k {
            Value::Text(s) => s,
            outro => outro.to_ron(),
        });
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, v: &T) -> Result<(), ValueError> {
        let k = self
            .chave
            .take()
            .ok_or_else(|| ValueError::Mensagem("valor de mapa sem chave".into()))?;
        if let Some(v) = v.serialize(ValueSerializer)? {
            self.mapa.insert(k, v);
        }
        Ok(())
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(Some(Value::Map(self.mapa)))
    }
}

impl ser::SerializeStruct for MapSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        nome: &'static str,
        v: &T,
    ) -> Result<(), ValueError> {
        if let Some(v) = v.serialize(ValueSerializer)? {
            self.mapa.insert(nome.to_string(), v);
        }
        Ok(())
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(Some(Value::Map(self.mapa)))
    }
}

struct VariantMapSer {
    variante: &'static str,
    mapa: ValueMap,
}

impl ser::SerializeStructVariant for VariantMapSer {
    type Ok = Saida;
    type Error = ValueError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        nome: &'static str,
        v: &T,
    ) -> Result<(), ValueError> {
        if let Some(v) = v.serialize(ValueSerializer)? {
            self.mapa.insert(nome.to_string(), v);
        }
        Ok(())
    }
    fn end(self) -> Result<Saida, ValueError> {
        Ok(Some(Value::map_from([(
            self.variante,
            Value::Map(self.mapa),
        )])))
    }
}
