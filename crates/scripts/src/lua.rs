//! Lua 5.4 (mlua). Sem `io`, `os`, `package` nem `debug`: só as bibliotecas de cálculo e texto, `require` limitado a
//! `scripts/` e a tabela `evengia`.

use crate::dinamico::funcoes;
use crate::relogio::Relogio;
use crate::roteiro::{
    Fontes, Gancho, Interprete, Momento, Script, a_cada, localizar, nome_do_arquivo,
};
use api::ScriptDiagnostic;
use api::scripts::Chamadas;
use mlua::serde::SerializeOptions;
use mlua::{Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, StdLib, Table, Value, VmState};
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::project::linguagem::Linguagem;

/// Instruções entre duas olhadas no relógio.
const INSTRUCOES: u32 = 10_000;
/// Memória dos scripts.
const MEMORIA: usize = 256 << 20;
/// Prefixo dos blocos nas mensagens do Lua (`scripts/arquivo.lua:12:`).
const PREFIXO: &str = "scripts/";

pub struct InterpreteLua {
    /// `chamar(numero, gancho, nome, passo, tempo, perdido, argumento)`, do preâmbulo.
    chamar: Function,
    lua: Lua,
}

fn opcoes() -> SerializeOptions {
    SerializeOptions::new()
        .set_array_metatable(false)
        .serialize_none_to_null(false)
        .serialize_unit_to_null(false)
}

/// Mensagem com o arquivo e a linha do script na frente, sem a pilha.
fn descrever(e: &mlua::Error) -> String {
    let texto = e.to_string();
    let primeira = texto.lines().next().unwrap_or_default();
    let curta = primeira.strip_prefix("runtime error: ").unwrap_or(primeira);
    let curta = curta.strip_prefix("syntax error: ").unwrap_or(curta);
    if let Some(resto) = curta.strip_prefix(PREFIXO) {
        return resto.to_string();
    }
    // erro vindo da engine: a linha é a da chamada, na pilha
    let onde = texto.lines().find_map(|l| {
        let l = l.trim().strip_prefix(PREFIXO)?;
        let mut p = l.splitn(3, ':');
        let (a, n) = (p.next()?, p.next()?);
        n.parse::<u32>().ok().map(|n| format!("{a}:{n}"))
    });
    match onde {
        Some(o) => format!("{o}: {curta}"),
        None => curta.to_string(),
    }
}

fn preparar(fontes: &Fontes, chamadas: &Chamadas, relogio: &Arc<Relogio>) -> mlua::Result<Lua> {
    let lua = Lua::new_with(
        StdLib::COROUTINE | StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::MATH,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(MEMORIA)?;
    let g = lua.globals();
    // carregar arquivo ou código pronto (bytecode) fugiria da caixa
    for nome in ["load", "loadfile", "dofile", "collectgarbage"] {
        g.set(nome, Value::Nil)?;
    }
    let evengia = lua.create_table()?;
    for f in funcoes() {
        let servico: Table = match evengia.get::<Option<Table>>(f.servico.as_str())? {
            Some(t) => t,
            None => {
                let t = lua.create_table()?;
                evengia.set(f.servico.as_str(), &t)?;
                t
            }
        };
        let (c, r) = (chamadas.clone(), relogio.clone());
        servico.set(
            f.nome.as_str(),
            lua.create_function(move |lua, pedido: Option<Value>| {
                let json = match pedido {
                    None | Some(Value::Nil) => serde_json::Value::Null,
                    Some(v) => lua.from_value(v)?,
                };
                let bytes = f.codificar(&json).map_err(mlua::Error::runtime)?;
                let t = Instant::now();
                let resposta = c.chamar(f.numero, &bytes, Duration::from_secs(30));
                r.descontar(t.elapsed());
                let resposta = resposta
                    .map_err(|e| mlua::Error::runtime(format!("{}.{}: {e}", f.servico, f.nome)))?;
                let json = f.decodificar(&resposta).map_err(mlua::Error::runtime)?;
                lua.to_value_with(&json, opcoes())
            })?,
        )?;
    }
    g.set("evengia", evengia)?;
    let textos = lua.create_table()?;
    for (arquivo, texto) in fontes {
        textos.set(arquivo.as_str(), texto.as_str())?;
    }
    let compilar = lua.create_function(|lua, (arquivo, texto): (String, mlua::LuaString)| {
        lua.load(texto.as_bytes().to_vec())
            .set_name(format!("@{PREFIXO}{arquivo}"))
            .set_mode(mlua::chunk::ChunkMode::Text)
            .into_function()
    })?;
    lua.load(include_str!("preambulo.lua"))
        .set_name("=evengia")
        .call::<()>((textos, compilar))?;
    let r = relogio.clone();
    lua.set_global_hook(
        HookTriggers::new().every_nth_instruction(INSTRUCOES),
        move |_, d| {
            if r.conferir() {
                // o Lua não põe o lugar em erro vindo daqui
                let onde = match (d.source().short_src, d.current_line()) {
                    (Some(a), Some(l)) => format!("{a}:{l}: "),
                    _ => String::new(),
                };
                Err(mlua::Error::runtime(format!(
                    "{onde}passou do tempo máximo e foi interrompido (laço infinito?)"
                )))
            } else {
                Ok(VmState::Continue)
            }
        },
    )?;
    Ok(lua)
}

impl Interprete for InterpreteLua {
    const LINGUAGEM: Linguagem = Linguagem::Lua;

    fn carregar(
        fontes: &Fontes,
        chamadas: &Chamadas,
        relogio: &Arc<Relogio>,
    ) -> Result<(Self, Vec<Script>), Vec<ScriptDiagnostic>> {
        let geral = |e: mlua::Error| vec![localizar(&descrever(&e))];
        relogio.comecar(Duration::from_secs(5));
        let lua = preparar(fontes, chamadas, relogio).map_err(geral)?;
        let abrir: Function = lua.globals().get("__abrir").map_err(geral)?;
        let (mut scripts, mut erros) = (Vec::new(), Vec::new());
        for arquivo in fontes.keys() {
            relogio.comecar(Duration::from_secs(5));
            match abrir.call::<(
                Option<usize>,
                Option<String>,
                Option<i64>,
                bool,
                Option<f64>,
            )>(arquivo.as_str())
            {
                Ok((None, ..)) => {}
                Ok((Some(numero), nome, ordem, critico, cada)) => scripts.push(Script {
                    nome: nome.unwrap_or_else(|| nome_do_arquivo(arquivo)),
                    ordem: ordem.unwrap_or(0),
                    critico,
                    cada: a_cada(cada, critico),
                    numero,
                }),
                Err(e) => erros.extend(geral(e)),
            }
        }
        if !erros.is_empty() {
            return Err(erros);
        }
        let chamar = lua.globals().get("__chamar").map_err(geral)?;
        for nome in ["__abrir", "__chamar"] {
            lua.globals().set(nome, Value::Nil).map_err(geral)?;
        }
        Ok((Self { chamar, lua }, scripts))
    }

    fn chamar(&mut self, script: &Script, g: Gancho, m: Momento) -> Result<(), String> {
        let argumento = match g {
            Gancho::Tique(dt) => Ok(Value::Number(dt as f64)),
            Gancho::Evento(e) => self.lua.to_value_with(&crate::evento_json(e), opcoes()),
            _ => Ok(Value::Nil),
        };
        argumento
            .and_then(|a| {
                self.chamar.call::<()>((
                    script.numero,
                    g.nome(),
                    script.nome.as_str(),
                    m.passo,
                    m.tempo_s,
                    m.perdido_s,
                    a,
                ))
            })
            .map_err(|e| descrever(&e))
    }
}
