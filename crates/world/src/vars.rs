//! Variáveis de jogo: estado de alto nível (reputação, chaves, progresso) salvo junto do
//! snapshot e lido pela linguagem de condições do `game` (`var("chaves") >= 2`).

use crate::value::{Value, ValueMap};
use serde::{Deserialize, Serialize};

/// Variáveis de jogo, em ordem de nome (determinismo e diffs estáveis).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Vars {
    valores: ValueMap,
}

impl Vars {
    /// Sem variáveis.
    pub fn new() -> Self {
        Self::default()
    }

    /// A partir de um mapa (variáveis iniciais da cena).
    pub fn from_map(valores: ValueMap) -> Self {
        Self { valores }
    }

    /// Valor de uma variável.
    pub fn get(&self, nome: &str) -> Option<&Value> {
        self.valores.get(nome)
    }

    /// Define e devolve o valor anterior.
    pub fn set(&mut self, nome: &str, valor: impl Into<Value>) -> Option<Value> {
        self.valores.insert(nome.to_string(), valor.into())
    }

    /// Remove e devolve o valor anterior.
    pub fn remove(&mut self, nome: &str) -> Option<Value> {
        self.valores.remove(nome)
    }

    /// Existe.
    pub fn contains(&self, nome: &str) -> bool {
        self.valores.contains_key(nome)
    }

    /// Número (inteiro ou real), com padrão.
    pub fn get_f64(&self, nome: &str, padrao: f64) -> f64 {
        self.get(nome).and_then(Value::as_f64).unwrap_or(padrao)
    }

    /// Inteiro, com padrão.
    pub fn get_i64(&self, nome: &str, padrao: i64) -> i64 {
        self.get(nome).and_then(Value::as_i64).unwrap_or(padrao)
    }

    /// Booleano, com padrão.
    pub fn get_bool(&self, nome: &str, padrao: bool) -> bool {
        self.get(nome).and_then(Value::as_bool).unwrap_or(padrao)
    }

    /// Texto, com padrão.
    pub fn get_str<'a>(&'a self, nome: &str, padrao: &'a str) -> &'a str {
        self.get(nome).and_then(Value::as_str).unwrap_or(padrao)
    }

    /// Soma `delta` a uma variável numérica (ausente = 0) e devolve o valor novo. Inteiro com
    /// delta inteiro continua inteiro.
    pub fn add(&mut self, nome: &str, delta: f64) -> Value {
        let novo = match self.get(nome) {
            Some(Value::Int(i)) if delta.fract() == 0.0 => Value::Int(i + delta as i64),
            Some(v) => Value::Float(v.as_f64().unwrap_or(0.0) + delta),
            None if delta.fract() == 0.0 => Value::Int(delta as i64),
            None => Value::Float(delta),
        };
        self.valores.insert(nome.to_string(), novo.clone());
        novo
    }

    /// Todas, em ordem de nome.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.valores.iter()
    }

    /// Quantidade.
    pub fn len(&self) -> usize {
        self.valores.len()
    }

    /// Sem variáveis.
    pub fn is_empty(&self) -> bool {
        self.valores.is_empty()
    }

    /// Mapa interno.
    pub fn as_map(&self) -> &ValueMap {
        &self.valores
    }

    /// Hash estável do conteúdo.
    pub fn state_hash(&self) -> u64 {
        let bytes = postcard::to_allocvec(&self.valores).unwrap_or_default();
        crate::format::hash64(&bytes)
    }
}
