//! Motores de script dentro do processo do jogo (docs/CONTRATO-SCRIPTS.md): C#, Lua e TypeScript, todos sobre a
//! tabela de funções de [`api::scripts`].
//!
//! Quem abre jogo (editor, runtime, `evengia servidor`) chama [`registrar`] uma vez, no `main`.

#![warn(missing_docs)]

mod csharp;
mod dinamico;
mod dotnet;
mod lua;
mod relogio;
mod roteiro;
mod typescript;

#[cfg(test)]
extern crate self as scripts;
#[cfg(test)]
#[path = "../tests/apoio/mod.rs"]
mod apoio;

use api::EngineEvent;
use api::scripts::{Ambiente, MotorDeScripts};
use serde_json::{Map, Value as Json, json};
use world::Value;
use world::project::linguagem::Linguagem;

/// Registra os motores na `api`.
pub fn registrar() {
    api::scripts::registrar_fabrica(abrir);
}

fn abrir(a: Ambiente) -> Result<Box<dyn MotorDeScripts>, String> {
    Ok(match a.linguagem {
        Linguagem::CSharp => Box::new(csharp::CSharp::abrir(a)?),
        Linguagem::Lua => Box::new(roteiro::Roteiro::<lua::InterpreteLua>::abrir(a)),
        Linguagem::TypeScript => Box::new(roteiro::Roteiro::<typescript::InterpreteTs>::abrir(a)),
    })
}

/// Evento como Lua e TypeScript o recebem (os campos do `GameEvent` do proto).
fn evento_json(e: &EngineEvent) -> Json {
    let dados: Map<String, Json> = e
        .dados
        .iter()
        .map(|(k, v)| (k.clone(), valor_json(v)))
        .collect();
    json!({
        "type": e.tipo,
        "step": e.passo,
        "time_s": e.tempo_s,
        "source": e.origem,
        "target": e.alvo,
        "data": dados,
    })
}

fn valor_json(v: &Value) -> Json {
    match v {
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!(f),
        Value::Text(t) => json!(t),
        Value::Vec3(p) => json!({ "x": p.x, "y": p.y, "z": p.z }),
        Value::List(l) => l.iter().map(valor_json).collect(),
        Value::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.clone(), valor_json(v))).collect()),
    }
}
