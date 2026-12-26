//! Recupera chamadas de ferramenta que o modelo escreveu como texto em vez de emitir.
//!
//! Só vale o bloco no fim da resposta, com o nome de uma ferramenta oferecida: exemplos no meio de
//! uma explicação não viram chamada.

use crate::conversa::ChamadaFerramenta;
use serde_json::{Map, Value};

/// As chamadas escritas no fim de `texto`, se houver.
pub fn recuperar_chamadas(texto: &str, ferramentas: &[&str]) -> Option<Vec<ChamadaFerramenta>> {
    recuperar_com_trecho(texto, ferramentas).map(|(c, _)| c)
}

/// As chamadas e onde o bloco começa.
pub(crate) fn recuperar_com_trecho(
    texto: &str,
    ferramentas: &[&str],
) -> Option<(Vec<ChamadaFerramenta>, usize)> {
    let fim = texto.trim_end().len();
    let t = &texto[..fim];
    let (brutas, inicio) = etiquetas(t, "<tool_call>", "</tool_call>", corpo_tool_call)
        .or_else(|| etiquetas(t, "<function=", "</function>", corpo_function))
        .or_else(|| cercado(t))
        .or_else(|| solto(t))
        .or_else(|| nome_e_yaml(t, ferramentas))?;
    let chamadas: Vec<ChamadaFerramenta> = brutas
        .into_iter()
        .enumerate()
        .map(|(i, (nome, argumentos))| ChamadaFerramenta {
            id: format!("texto-{inicio}-{i}"),
            nome,
            argumentos,
            recuperada: true,
            invalida: None,
        })
        .collect();
    (!chamadas.is_empty()
        && chamadas
            .iter()
            .all(|c| ferramentas.contains(&c.nome.as_str())))
    .then_some((chamadas, inicio))
}

type Bruta = (String, Value);

/// Blocos `abre ... fecha` seguidos, até o fim do texto (o último pode não ter fechado).
fn etiquetas(
    t: &str,
    abre: &str,
    fecha: &str,
    ler: fn(&str) -> Option<Bruta>,
) -> Option<(Vec<Bruta>, usize)> {
    let mut inicio = None;
    let mut chamadas = Vec::new();
    let mut pos = 0;
    while let Some(i) = t[pos..].find(abre).map(|i| i + pos) {
        // Texto entre dois blocos: os anteriores não estavam no fim.
        if inicio.is_none() || !t[pos..i].trim().is_empty() {
            inicio = Some(i);
            chamadas.clear();
        }
        let corpo = i + abre.len();
        let (dentro, depois) = match t[corpo..].find(fecha) {
            Some(j) => (&t[corpo..corpo + j], corpo + j + fecha.len()),
            None => (&t[corpo..], t.len()),
        };
        chamadas.push(ler(dentro)?);
        pos = depois;
    }
    t[pos..].trim().is_empty().then_some((chamadas, inicio?))
}

fn corpo_tool_call(s: &str) -> Option<Bruta> {
    let s = s.trim();
    if let Some(r) = s.strip_prefix("<function=") {
        return corpo_function(r.split("</function>").next()?);
    }
    objeto(&serde_json::from_str(s).ok()?)
}

/// `nome><parameter=x>valor</parameter>...`
fn corpo_function(s: &str) -> Option<Bruta> {
    let (nome, mut resto) = s.split_once('>')?;
    let mut args = Map::new();
    while let Some((_, r)) = resto.split_once("<parameter=") {
        let (chave, r) = r.split_once('>')?;
        let (valor, r) = r.split_once("</parameter>")?;
        let valor = valor.trim_matches('\n');
        let v = serde_json::from_str(valor).unwrap_or_else(|_| Value::String(valor.into()));
        args.insert(chave.trim().into(), v);
        resto = r;
    }
    Some((nome.trim().into(), Value::Object(args)))
}

/// Bloco cercado por crases no fim da resposta.
fn cercado(t: &str) -> Option<(Vec<Bruta>, usize)> {
    let sem = t.strip_suffix("```")?;
    let inicio = sem.rfind("```")?;
    let corpo = &sem[inicio + 3..];
    let (rotulo, corpo) = corpo.split_once('\n')?;
    if !matches!(rotulo.trim(), "" | "json" | "tool_call" | "tool_code") {
        return None;
    }
    Some((lista(&serde_json::from_str(corpo.trim()).ok()?)?, inicio))
}

/// A resposta inteira é o JSON da chamada.
fn solto(t: &str) -> Option<(Vec<Bruta>, usize)> {
    let inicio = t.len() - t.trim_start().len();
    let v = serde_json::from_str(t.trim()).ok()?;
    Some((lista(&v)?, inicio))
}

/// Formato do Gemma pequeno: uma linha só com o nome da ferramenta (entre crases ou em negrito) e os
/// argumentos em YAML nas linhas de baixo, até o fim do texto.
fn nome_e_yaml(t: &str, ferramentas: &[&str]) -> Option<(Vec<Bruta>, usize)> {
    let nome_de = |l: &str| {
        let n = l.trim().trim_matches(['`', '*', ':', '#', ' ']);
        ferramentas.iter().find(|f| **f == n).copied()
    };
    let mut inicio = None;
    let mut blocos: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut pos = 0;
    for l in t.split_inclusive('\n') {
        if let Some(n) = nome_de(l) {
            inicio.get_or_insert(pos);
            blocos.push((n, Vec::new()));
        } else if let Some((_, linhas)) = blocos.last_mut()
            && !l.trim().is_empty()
            && !l.trim_start().starts_with("```")
        {
            linhas.push(l.trim_end());
        }
        pos += l.len();
    }
    let chamadas = blocos
        .into_iter()
        .map(|(n, linhas)| {
            let v = if linhas.is_empty() {
                Value::Object(Map::new())
            } else {
                yaml(&linhas)?
            };
            v.is_object().then(|| (n.to_string(), v))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((chamadas, inicio?))
}

fn recuo(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// YAML simples: mapas, listas com `-`, textos, números e JSON numa linha. `None` se não for isso.
fn yaml(linhas: &[&str]) -> Option<Value> {
    let base = recuo(linhas.first()?);
    // Os itens deste nível e as linhas mais fundas de cada um.
    let mut itens: Vec<(&str, Vec<String>)> = Vec::new();
    for l in linhas {
        let lista_do_mapa = recuo(l) == base
            && l.trim_start().starts_with("- ")
            && itens.last().is_some_and(|(t, _)| t.ends_with(':'));
        match recuo(l).cmp(&base) {
            std::cmp::Ordering::Less => return None,
            std::cmp::Ordering::Equal if !lista_do_mapa => itens.push((l.trim(), Vec::new())),
            _ => itens.last_mut()?.1.push((*l).to_string()),
        }
    }
    if itens.iter().all(|(t, _)| t.starts_with("- ") || *t == "-") {
        return itens
            .iter()
            .map(|(t, dentro)| {
                let t = t[1..].trim_start();
                if !tem_chave(t) {
                    return Some(escalar(t));
                }
                let mut v = vec![format!("{}{t}", " ".repeat(base + 2))];
                v.extend(dentro.iter().cloned());
                yaml(&v.iter().map(String::as_str).collect::<Vec<_>>())
            })
            .collect::<Option<Vec<_>>>()
            .map(Value::Array);
    }
    let mut m = Map::new();
    for (t, dentro) in &itens {
        if !tem_chave(t) {
            return None;
        }
        let (k, v) = t.split_once(':')?;
        let v = match (v.trim(), dentro.is_empty()) {
            ("", true) => Value::Null,
            ("", false) => yaml(&dentro.iter().map(String::as_str).collect::<Vec<_>>())?,
            (v, true) => escalar(v),
            _ => return None,
        };
        m.insert(k.trim().trim_matches(['"', '`']).into(), v);
    }
    Some(Value::Object(m))
}

fn tem_chave(t: &str) -> bool {
    t.split_once(':').is_some_and(|(k, _)| {
        let k = k.trim().trim_matches(['"', '`']);
        !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_')
    })
}

fn escalar(t: &str) -> Value {
    serde_json::from_str(t)
        .unwrap_or_else(|_| Value::String(t.trim_matches(['"', '\'']).to_string()))
}

fn lista(v: &Value) -> Option<Vec<Bruta>> {
    match v {
        Value::Array(a) if !a.is_empty() => a.iter().map(objeto).collect(),
        Value::Object(_) => Some(vec![objeto(v)?]),
        _ => None,
    }
}

fn objeto(v: &Value) -> Option<Bruta> {
    let o = v.as_object()?;
    let o = o.get("function").and_then(Value::as_object).unwrap_or(o);
    let nome = ["name", "nome", "tool"]
        .iter()
        .find_map(|k| o.get(*k).and_then(Value::as_str))?;
    let args = ["arguments", "argumentos", "parameters", "input"]
        .iter()
        .find_map(|k| o.get(*k))?;
    let args = match args {
        Value::String(s) => serde_json::from_str(s).ok()?,
        a => a.clone(),
    };
    args.is_object().then(|| (nome.into(), args))
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    const F: [&str; 2] = ["arquivo_ler", "jogo_print"];

    #[test]
    fn formatos_no_fim_da_resposta() {
        for t in [
            "Vou ler.\n<tool_call>{\"name\":\"arquivo_ler\",\"arguments\":{\"caminho\":\"a.cs\"}}</tool_call>",
            "<tool_call>\n<function=arquivo_ler>\n<parameter=caminho>\na.cs\n</parameter>\n</function>\n</tool_call>",
            "<function=arquivo_ler><parameter=caminho>a.cs</parameter></function>",
            "Agora:\n```json\n{\"nome\":\"arquivo_ler\",\"argumentos\":{\"caminho\":\"a.cs\"}}\n```\n",
            "{\"name\":\"arquivo_ler\",\"arguments\":\"{\\\"caminho\\\":\\\"a.cs\\\"}\"}",
        ] {
            let c = recuperar_chamadas(t, &F).unwrap_or_default();
            assert_eq!(c.len(), 1, "{t}");
            assert_eq!(c[0].nome, "arquivo_ler");
            assert_eq!(c[0].argumentos, json!({"caminho": "a.cs"}), "{t}");
            assert!(c[0].recuperada);
        }
    }

    /// Resposta real do gemma-4-E2B-it, 23/12/2026.
    #[test]
    fn nome_e_yaml_do_gemma_pequeno() {
        let t = "`plano_definir`\netapas:\n  - id: \"1\"\n    titulo: \"Criar o material 'tijolo_azul'\"\n  - id: \"2\"\n    titulo: \"Colocar 3 caixas\"\n`plano_marcar`\nid: \"1\"\nestado: \"pendente\"";
        let c = recuperar_chamadas(t, &["plano_definir", "plano_marcar"]).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(
            c[0].argumentos,
            json!({"etapas": [
                {"id": "1", "titulo": "Criar o material 'tijolo_azul'"},
                {"id": "2", "titulo": "Colocar 3 caixas"}
            ]})
        );
        assert_eq!(c[1].argumentos, json!({"id": "1", "estado": "pendente"}));
        let posicao = "Vou colocar.\n**modelo_colocar**\nmodelo: caixa\nposicao: [1, 0, 2.5]\ntags:\n- a\n- b";
        let c = recuperar_chamadas(posicao, &["modelo_colocar"]).unwrap();
        assert_eq!(
            c[0].argumentos,
            json!({"modelo": "caixa", "posicao": [1, 0, 2.5], "tags": ["a", "b"]})
        );
        // Explicação depois do nome não é argumento.
        assert!(recuperar_chamadas("Use\n`jogo_print`\npara ver a tela.", &F).is_none());
    }

    #[test]
    fn varias_chamadas_seguidas() {
        let t = "<tool_call>{\"name\":\"arquivo_ler\",\"arguments\":{}}</tool_call>\n<tool_call>{\"name\":\"jogo_print\",\"arguments\":{}}</tool_call>";
        assert_eq!(recuperar_chamadas(t, &F).map(|c| c.len()), Some(2));
    }

    #[test]
    fn exemplo_no_meio_e_ferramenta_desconhecida_nao_valem() {
        let meio =
            "Ex.: <tool_call>{\"name\":\"jogo_print\",\"arguments\":{}}</tool_call> é o formato.";
        assert!(recuperar_chamadas(meio, &F).is_none());
        let outra = "<tool_call>{\"name\":\"apagar_tudo\",\"arguments\":{}}</tool_call>";
        assert!(recuperar_chamadas(outra, &F).is_none());
        assert!(recuperar_chamadas("{\"name\":\"João\"}", &F).is_none());
        assert!(recuperar_chamadas("texto comum", &F).is_none());
    }
}
