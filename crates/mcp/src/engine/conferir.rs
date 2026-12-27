//! Confere, antes de alterar, se cada campo existe: numa entidade inteira (com os parâmetros livres dos
//! geradores, formas e corpos), numa operação de cena e num caminho de propriedade.

use std::collections::BTreeMap;

use api::Engine;
use game::rules::GameRules;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use world::{Scene, SceneEntity, SceneOp};

use crate::campos::{self, Desconhecido, desconhecidos};
use crate::tool::ToolError;

/// Parâmetros que todo gerador de partículas aceita.
const DO_NASCIMENTO: &[&str] = &["temperatura", "umidade", "velocidade", "importante"];

/// Tipos de gerador.
const GERADORES: &[&str] = &[
    "plano",
    "chao",
    "caixa_estatica",
    "mapa_alturas",
    "bloco",
    "terreno",
    "arvore",
    "arvore_cenario",
    "mata",
    "rocha",
    "agua",
    "agua_cenario",
    "sdf",
    "spec",
    "arquivo",
    "construcao",
    "construção",
];

/// Campos de `v` fora de `aceitos`.
fn fora(v: &Value, em: &str, aceitos: &[&str]) -> Vec<Desconhecido> {
    v.as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .filter(|k| !aceitos.contains(&k.as_str()))
        .map(|k| Desconhecido {
            em: em.into(),
            campo: k.clone(),
            aceitos: aceitos.iter().map(|a| a.to_string()).collect(),
        })
        .collect()
}

/// Como [`desconhecidos`], com campos a mais aceitos na raiz.
fn com_extras<T: DeserializeOwned>(v: &Value, em: &str, extras: &[&str]) -> Vec<Desconhecido> {
    desconhecidos::<T>(v)
        .into_iter()
        .filter(|d| !(d.em.is_empty() && extras.contains(&d.campo.as_str())))
        .map(|mut d| {
            if d.em.is_empty() {
                d.aceitos.extend(extras.iter().map(|e| e.to_string()));
                d.em = em.to_string();
            } else {
                d.em = format!("{em}.{}", d.em);
            }
            d
        })
        .collect()
}

fn do_gerador(tipo: &str, p: &Value) -> Vec<Desconhecido> {
    let em = "kind.params";
    let lista = |proprios: &[&str]| fora(p, em, &[proprios, DO_NASCIMENTO].concat());
    match tipo {
        "plano" | "chao" => fora(p, em, &["material", "altura", "normal"]),
        "caixa_estatica" => fora(p, em, &["material", "meia"]),
        "mapa_alturas" => fora(p, em, &["material", "nx", "nz", "celula", "alturas"]),
        "bloco" => lista(&[
            "material", "tamanho", "raio", "fase", "ligado", "rigidez", "quebra", "rigido",
            "fratura",
        ]),
        "agua" => lista(&[
            "tipo",
            "material",
            "espacamento",
            "max_particulas",
            "contorno",
            "profundidade_max",
            "pontos",
            "larguras",
            "profundidade",
            "corrente",
            "janela",
            "meia",
        ]),
        "arquivo" => lista(&["caminho"]),
        "terreno" => com_extras::<generators::TerrainSpec>(p, em, DO_NASCIMENTO),
        "arvore" => com_extras::<generators::TreeParams>(p, em, DO_NASCIMENTO),
        "arvore_cenario" => com_extras::<generators::TreeParams>(p, em, &["colisor"]),
        "agua_cenario" => com_extras::<generators::AguaCenario>(p, em, &[]),
        "mata" => com_extras::<generators::mata::MataParams>(p, em, &[]),
        "rocha" => com_extras::<generators::RockParams>(p, em, DO_NASCIMENTO),
        "sdf" => com_extras::<generators::SdfSpec>(p, em, DO_NASCIMENTO),
        "spec" => com_extras::<generators::GeneratorSpec>(p, em, DO_NASCIMENTO),
        "construcao" | "construção" => {
            com_extras::<generators::ConstrucaoSpec>(p, em, DO_NASCIMENTO)
        }
        _ => Vec::new(),
    }
}

fn do_corpo(def: &Value) -> Vec<Desconhecido> {
    let em = "kind.def";
    let tem = |k: &str| def.get(k).is_some();
    if tem("bones") {
        com_extras::<bodies::BodyDef>(def, em, &[])
    } else if def.is_object() && !tem("osim") && !tem("mhm") && !tem("arquivo") {
        com_extras::<bodies::BodyParams>(def, em, &["escala"])
    } else {
        Vec::new()
    }
}

/// Campos que a entidade não tem, também dentro das partes livres.
fn da_entidade(e: &Value) -> Vec<Desconhecido> {
    let mut l = desconhecidos::<SceneEntity>(e);
    let kind = &e["kind"];
    if let Some(g) = kind.get("Gerador") {
        l.extend(do_gerador(
            g["tipo"].as_str().unwrap_or_default(),
            &g["params"],
        ));
    }
    if let Some(s) = kind.get("Sdf") {
        let f = &s["forma"];
        // `forma` com `tipo` é a escrita antiga, e com `forma` dentro leva opções ao lado dela
        if f.get("forma").is_some() {
            l.extend(com_extras::<world::build::SdfEntityParams>(
                f,
                "kind.forma",
                &[],
            ));
        } else if f.get("tipo").is_none() {
            l.extend(com_extras::<generators::SdfNode>(f, "kind.forma", &[]));
        }
    }
    if let Some(c) = kind.get("Corpo") {
        l.extend(do_corpo(&c["def"]));
    }
    l
}

/// Recusa a entidade com campo que não existe ou gerador de tipo desconhecido.
pub(super) fn entidade(e: &Value) -> Result<(), ToolError> {
    if let Some(t) = e.pointer("/kind/Gerador/tipo").and_then(Value::as_str)
        && !GERADORES.contains(&t)
    {
        let palpite = campos::parecido(t, GERADORES.iter().copied())
            .map(|p| format!(" Quis dizer `{p}`?"))
            .unwrap_or_default();
        return Err(ToolError::new(format!(
            "gerador `{t}` não existe.{palpite} Tipos: {}. Nada foi alterado.",
            GERADORES.join(", ")
        )));
    }
    campos::recusar(&da_entidade(e), e["id"].as_str().unwrap_or("entidade"))?;
    // a forma errada só apareceria ao montar o mundo, como aviso
    match e.pointer("/kind/Sdf/forma") {
        Some(f) if f.get("tipo").is_none() && f.get("forma").is_none() => {
            campos::ler::<generators::SdfNode>(f, "forma").map(|_| ())
        }
        _ => Ok(()),
    }
}

/// Recusa a operação de jogo com campo que não existe, também nos efeitos livres de `AddRule`.
pub(super) fn jogo(op: &Value, onde: &str) -> Result<(), ToolError> {
    campos::recusar(&desconhecidos::<game::GameOp>(op), onde)?;
    for (i, x) in lista(op, "/AddRule/then").enumerate() {
        campos::recusar(
            &desconhecidos::<game::Effect>(x),
            &format!("{onde}.entao.{i}"),
        )?;
    }
    for (i, x) in lista(op, "/Lote/ops").enumerate() {
        jogo(x, &format!("{onde}.{i}"))?;
    }
    Ok(())
}

fn lista<'a>(v: &'a Value, em: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(em)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// O mesmo para uma entidade já montada.
pub(super) fn entidade_nova(e: &SceneEntity) -> Result<(), ToolError> {
    entidade(&serde_json::to_value(e).map_err(|x| ToolError::new(x.to_string()))?)
}

/// Põe `valor` no caminho, com a mesma regra do mundo: o nome da opção (`kind.Modelo`) pode faltar.
/// `false` = o caminho entra num vetor ou número, e quem o confere é o mundo.
fn por(alvo: &mut Value, passos: &[&str], valor: Value) -> bool {
    let Some((passo, resto)) = passos.split_first() else {
        *alvo = valor;
        return true;
    };
    match alvo {
        Value::Object(o) => {
            if !o.contains_key(*passo) && o.len() == 1 {
                let opcao = o
                    .iter_mut()
                    .next()
                    .filter(|(k, v)| {
                        k.starts_with(|c: char| c.is_ascii_uppercase()) && v.is_object()
                    })
                    .map(|(_, v)| v);
                if let Some(dentro) = opcao {
                    return por(dentro, passos, valor);
                }
            }
            por(
                o.entry(passo.to_string()).or_insert_with(|| {
                    if resto.is_empty() {
                        Value::Null
                    } else {
                        json!({})
                    }
                }),
                resto,
                valor,
            )
        }
        Value::Null => {
            *alvo = json!({});
            por(alvo, passos, valor)
        }
        Value::Array(l) => match passo.parse::<usize>().ok().and_then(|i| l.get_mut(i)) {
            Some(x) => por(x, resto, valor),
            None => false,
        },
        _ => false,
    }
}

/// Recusa uma propriedade que não existe na entidade ou, sem `id`, na cena. `novas` = entidades criadas
/// na mesma leva.
fn propriedade(
    e: &Engine,
    novas: &BTreeMap<String, Value>,
    id: Option<&str>,
    caminho: &str,
    valor: &Value,
) -> Result<(), ToolError> {
    let passos: Vec<&str> = caminho.split('.').filter(|p| !p.is_empty()).collect();
    if passos.is_empty() {
        return Err(ToolError::new("`caminho` vazio"));
    }
    let (mut j, onde) = match id {
        Some(id) => {
            let def = novas.get(id).cloned().or_else(|| {
                e.scene()
                    .entity(id)
                    .and_then(|d| serde_json::to_value(d).ok())
            });
            // id desconhecido: o mundo recusa, e a resposta leva os parecidos
            let Some(def) = def else { return Ok(()) };
            (def, id)
        }
        None => {
            let mut c = e.scene().clone();
            c.entidades.clear();
            (serde_json::to_value(&c).unwrap_or_default(), "cena")
        }
    };
    if !por(&mut j, &passos, valor.clone()) {
        return Ok(());
    }
    let achados = match id {
        Some(_) => da_entidade(&j),
        None => desconhecidos::<Scene<GameRules>>(&j),
    };
    campos::recusar(&achados, onde)
}

/// Recusa a operação de cena, em JSON, com campo que não existe.
pub(super) fn operacao(
    e: &Engine,
    novas: &mut BTreeMap<String, Value>,
    op: &Value,
    onde: &str,
) -> Result<(), ToolError> {
    campos::recusar(&desconhecidos::<SceneOp>(op), onde)?;
    let Some((nome, c)) = op.as_object().and_then(|o| o.iter().next()) else {
        return Ok(());
    };
    match nome.as_str() {
        "AdicionarEntidade" => {
            entidade(&c["entidade"])?;
            if let Some(id) = c["entidade"]["id"].as_str() {
                novas.insert(id.into(), c["entidade"].clone());
            }
        }
        "DefinirPropriedade" => propriedade(
            e,
            novas,
            c["id"].as_str(),
            c["caminho"].as_str().unwrap_or_default(),
            &c["valor"],
        )?,
        "Jogo" => jogo(c, onde)?,
        "Lote" => {
            for (i, x) in c["ops"].as_array().into_iter().flatten().enumerate() {
                operacao(e, novas, x, &format!("{onde}.{}", i + 1))?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn erro(e: Value) -> String {
        entidade(&e).unwrap_err().mensagem
    }

    #[test]
    fn campo_inventado_em_cada_parte_da_entidade() {
        let com = |kind: Value| json!({ "id": "x", "kind": kind });
        assert!(entidade(&com(json!({ "Gerador": { "tipo": "bloco", "params": { "material": "terra", "umidade": 1 } } }))).is_ok());
        let e = erro(com(
            json!({ "Gerador": { "tipo": "bloco", "params": { "materiall": "terra" } } }),
        ));
        assert!(e.contains("quis dizer `material`"), "{e}");
        let e = erro(com(
            json!({ "Gerador": { "tipo": "arvore", "params": { "idade": 3 } } }),
        ));
        assert!(e.contains("`idade_anos`"), "{e}");
        let e = erro(com(
            json!({ "Gerador": { "tipo": "blocos", "params": {} } }),
        ));
        assert!(e.contains("`bloco`"), "{e}");
        let e = erro(com(
            json!({ "Modelo": { "caminho": "forma:caixa", "fisica": { "masa": 1 } } }),
        ));
        assert!(e.contains("`massa`"), "{e}");
        let e = erro(com(
            json!({ "Corpo": { "def": { "species": "Humanoid", "altura": 2 } } }),
        ));
        assert!(e.contains("`altura`") && e.contains("height"), "{e}");
    }

    #[test]
    fn caminho_pula_o_nome_da_opcao() {
        let mut j = json!({ "kind": { "Modelo": { "material": "pedra" } }, "pos": [1, 2] });
        assert!(por(&mut j, &["kind", "material"], json!("ferro")));
        assert!(por(&mut j, &["pos", "1"], json!(5)));
        assert!(!por(&mut j, &["pos", "y"], json!(5)));
        assert_eq!(
            j,
            json!({ "kind": { "Modelo": { "material": "ferro" } }, "pos": [1, 5] })
        );
    }
}
