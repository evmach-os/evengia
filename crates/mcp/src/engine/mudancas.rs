//! O que uma ferramenta mudou, com o valor de antes e o de depois. Toda alteração passa por
//! [`super::Ctx::mudar`], que compara a cena, as variáveis e o estado da simulação; a resposta sai com a
//! lista ou com "Nada mudou".

use std::cell::RefCell;
use std::collections::BTreeMap;

use api::Engine;
use game::rules::GameRules;
use serde_json::{Map, Value, json};
use world::Scene;

use crate::tool::{Content, ToolOutput};

/// Mudanças na resposta estruturada; além disso, só a contagem.
const MAX: usize = 40;
/// Mudanças escritas no texto.
const NO_TEXTO: usize = 8;
/// Tamanho de um valor mostrado, bytes.
const VALOR_MAX: usize = 200;

/// Um valor que mudou. `Null` = não havia, ou deixou de haver.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mudanca {
    pub onde: String,
    pub antes: Value,
    pub depois: Value,
}

#[derive(Default)]
struct Registro {
    lista: Vec<Mudanca>,
    /// A ferramenta existe para mudar algo aqui: sem mudança, a resposta diz.
    tentou: bool,
}

tokio::task_local! {
    static REGISTRO: RefCell<Registro>;
}

/// Roda a ferramenta anotando o que ela muda e completa a resposta.
pub(super) async fn anotar<F>(chamada: F) -> crate::tool::ToolResult
where
    F: Future<Output = crate::tool::ToolResult>,
{
    REGISTRO
        .scope(RefCell::default(), async move {
            let r = chamada.await;
            let g = REGISTRO.with(RefCell::take);
            r.map(|s| completar(s, g))
        })
        .await
}

/// Soma mudanças à chamada em andamento.
pub(crate) fn somar(l: Vec<Mudanca>) {
    let _ = REGISTRO.try_with(|r| r.borrow_mut().lista.extend(l));
}

/// A chamada quer mudar algo que é comparado: se nada mudar, a resposta avisa.
pub(crate) fn tentou() {
    let _ = REGISTRO.try_with(|r| r.borrow_mut().tentou = true);
}

fn completar(mut s: ToolOutput, g: Registro) -> ToolOutput {
    if g.lista.is_empty() && !g.tentou {
        return s;
    }
    let mut linha = if g.lista.is_empty() {
        "Nada mudou: já estava assim.".to_string()
    } else {
        let l: Vec<String> = g.lista.iter().take(NO_TEXTO).map(frase).collect();
        format!("Mudou: {}", l.join("; "))
    };
    if g.lista.len() > NO_TEXTO {
        linha.push_str(&format!("; e mais {}", g.lista.len() - NO_TEXTO));
    }
    match s.conteudo.iter_mut().find_map(|c| match c {
        Content::Text { text } => Some(text),
        Content::Image { .. } => None,
    }) {
        Some(t) => {
            t.push('\n');
            t.push_str(&linha);
        }
        None => s.conteudo.push(Content::texto(linha)),
    }
    let itens: Vec<Value> = g
        .lista
        .iter()
        .take(MAX)
        .map(|m| json!({ "onde": m.onde, "antes": curto(&m.antes), "depois": curto(&m.depois) }))
        .collect();
    if let Some(o) = s.estruturado.as_mut().and_then(Value::as_object_mut) {
        o.insert("mudou".into(), json!(!g.lista.is_empty()));
        o.insert("mudancas".into(), json!(itens));
        if g.lista.len() > MAX {
            o.insert("mudancas_total".into(), json!(g.lista.len()));
        }
    }
    s
}

fn frase(m: &Mudanca) -> String {
    let t = |v: &Value| match curto(v) {
        Value::Null => "nada".to_string(),
        Value::String(s) => s,
        v => v.to_string(),
    };
    match (&m.antes, &m.depois) {
        (Value::Null, d) if d.is_object() => format!("`{}` criado", m.onde),
        (_, Value::Null) => format!("`{}` removido (era {})", m.onde, t(&m.antes)),
        _ => format!("`{}`: {} → {}", m.onde, t(&m.antes), t(&m.depois)),
    }
}

/// Valor para mostrar: números sem o resto da conversão de `f32`, e o que é grande vira um resumo.
fn curto(v: &Value) -> Value {
    fn arredondar(v: &Value) -> Value {
        match v {
            Value::Number(n) if n.is_f64() => {
                json!((n.as_f64().unwrap_or_default() * 1e4).round() / 1e4)
            }
            Value::Array(l) => l.iter().map(arredondar).collect(),
            Value::Object(o) => o
                .iter()
                .map(|(k, v)| (k.clone(), arredondar(v)))
                .collect::<Map<_, _>>()
                .into(),
            _ => v.clone(),
        }
    }
    let a = arredondar(v);
    let texto = match &a {
        Value::String(s) => s.clone(),
        a => a.to_string(),
    };
    if texto.len() <= VALOR_MAX {
        a
    } else {
        let corte = texto.floor_char_boundary(VALOR_MAX);
        json!(format!("{}… ({} bytes)", &texto[..corte], texto.len()))
    }
}

/// Estado que se compara antes e depois de uma alteração.
pub(super) struct Retrato {
    caminho: String,
    cena: Scene<GameRules>,
    vars: world::ValueMap,
    simulacao: Value,
}

impl Retrato {
    pub(super) fn de(e: &Engine) -> Self {
        let s = e.state();
        Self {
            caminho: e.scene_path().to_string(),
            cena: e.scene().clone(),
            vars: e.vars(),
            simulacao: json!({ "tocando": s.tocando, "velocidade": s.velocidade }),
        }
    }

    pub(super) fn diferencas(&self, e: &Engine) -> Vec<Mudanca> {
        let novo = Self::de(e);
        let mut l = Vec::new();
        if self.caminho != novo.caminho {
            // outra cena: comparar entidade por entidade não diria nada
            l.push(Mudanca {
                onde: "cena".into(),
                antes: json!(self.caminho),
                depois: json!(novo.caminho),
            });
            return l;
        }
        if self.cena != novo.cena {
            comparar_cenas(&self.cena, &novo.cena, &mut l);
        }
        comparar(&self.simulacao, &novo.simulacao, "simulacao", &mut l);
        if self.vars != novo.vars {
            comparar(&em_json(&self.vars), &em_json(&novo.vars), "vars", &mut l);
        }
        l
    }
}

fn em_json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_default()
}

fn comparar_cenas(a: &Scene<GameRules>, b: &Scene<GameRules>, l: &mut Vec<Mudanca>) {
    let antes: BTreeMap<&str, _> = a.entidades.iter().map(|e| (e.id.as_str(), e)).collect();
    let depois: BTreeMap<&str, _> = b.entidades.iter().map(|e| (e.id.as_str(), e)).collect();
    for e in &a.entidades {
        if !depois.contains_key(e.id.as_str()) {
            l.push(Mudanca {
                onde: e.id.clone(),
                antes: json!(e.kind_name()),
                depois: Value::Null,
            });
        }
    }
    for e in &b.entidades {
        match antes.get(e.id.as_str()) {
            None => l.push(Mudanca {
                onde: e.id.clone(),
                antes: Value::Null,
                depois: json!({ "tipo": e.kind_name() }),
            }),
            Some(x) if *x != e => comparar(&em_json(x), &em_json(e), &e.id, l),
            _ => {}
        }
    }
    let resto = |c: &Scene<GameRules>| {
        let mut c = c.clone();
        c.entidades.clear();
        em_json(&c)
    };
    comparar(&resto(a), &resto(b), "", l);
}

/// Anota as folhas diferentes. O nome da opção (`kind.Modelo.material`) sai do caminho, como em
/// `entidade_propriedade`.
fn comparar(a: &Value, b: &Value, onde: &str, l: &mut Vec<Mudanca>) {
    if a == b {
        return;
    }
    let junto = |k: &str| {
        if onde.is_empty() {
            k.to_string()
        } else {
            format!("{onde}.{k}")
        }
    };
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let opcao = |o: &Map<String, Value>| {
                o.len() == 1
                    && o.keys()
                        .all(|k| k.starts_with(|c: char| c.is_ascii_uppercase()))
            };
            if opcao(x) && opcao(y) && x.keys().eq(y.keys()) {
                for (x, y) in x.values().zip(y.values()) {
                    comparar(x, y, onde, l);
                }
                return;
            }
            for (k, v) in x {
                comparar(v, y.get(k).unwrap_or(&Value::Null), &junto(k), l);
            }
            for (k, v) in y.iter().filter(|(k, _)| !x.contains_key(*k)) {
                comparar(&Value::Null, v, &junto(k), l);
            }
        }
        // listas de elementos com id (regras, itens, objetivos)
        (Value::Array(x), Value::Array(y)) if com_id(x) && com_id(y) && x.len() + y.len() > 0 => {
            let achar = |v: &[Value], id: &Value| v.iter().find(|e| e["id"] == *id).cloned();
            for e in x {
                let par = achar(y, &e["id"]).unwrap_or_default();
                comparar(e, &par, &junto(e["id"].as_str().unwrap_or_default()), l);
            }
            for e in y.iter().filter(|e| achar(x, &e["id"]).is_none()) {
                comparar(
                    &Value::Null,
                    e,
                    &junto(e["id"].as_str().unwrap_or_default()),
                    l,
                );
            }
        }
        _ => l.push(Mudanca {
            onde: onde.to_string(),
            antes: a.clone(),
            depois: b.clone(),
        }),
    }
}

fn com_id(l: &[Value]) -> bool {
    l.iter().all(|e| e["id"].is_string())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn dif(a: Value, b: Value) -> Vec<String> {
        let mut l = Vec::new();
        comparar(&a, &b, "x", &mut l);
        l.iter().map(frase).collect()
    }

    #[test]
    fn diz_o_caminho_o_antes_e_o_depois() {
        assert_eq!(
            dif(
                json!({ "kind": { "Modelo": { "material": "pedra", "cor": [0.1f32, 1.0] } }, "tags": [] }),
                json!({ "kind": { "Modelo": { "material": "ferro", "cor": [0.1f32, 1.0] } }, "tags": ["a"] }),
            ),
            ["`x.kind.material`: pedra → ferro", "`x.tags`: [] → [\"a\"]"]
        );
        assert_eq!(
            dif(
                json!({ "itens": [{ "id": "a", "n": 1 }, { "id": "b", "n": 0.1f32 }] }),
                json!({ "itens": [{ "id": "b", "n": 2 }, { "id": "c" }] }),
            ),
            [
                "`x.itens.a` removido (era {\"id\":\"a\",\"n\":1})",
                "`x.itens.b.n`: 0.1 → 2",
                "`x.itens.c` criado"
            ]
        );
    }

    #[tokio::test]
    async fn resposta_diz_quando_nada_mudou() {
        let r = anotar(async {
            tentou();
            Ok(ToolOutput::texto_e_json("Feito.", json!({ "id": "a" })))
        })
        .await
        .unwrap();
        assert_eq!(r.estruturado.unwrap()["mudou"], false);
        assert!(matches!(&r.conteudo[0], Content::Text { text } if text.contains("Nada mudou")));
        let r = anotar(async { Ok(ToolOutput::texto("Lido.")) })
            .await
            .unwrap();
        assert_eq!(r, ToolOutput::texto("Lido."));
    }
}
