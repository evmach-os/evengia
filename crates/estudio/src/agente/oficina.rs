//! O Blender como ações: cada operação do add-on vira uma ferramenta com o formulário dela. O modelo não
//! tem como adivinhar o nome de uma operação.

use super::*;
use mcp::DescricaoFerramenta;

const EXECUTAR: &str = "blender_executar";
/// Marca das ações que são operações do Blender.
const PREFIXO: &str = "blender_executar:";

/// O pedido é para o Blender: diz o nome dele, ou continua um pedido que o usou.
pub(super) fn e_do_blender(pedido: &str, lembranca: &[String]) -> bool {
    let t = internas::sem_acento(pedido);
    if t.contains("blender") {
        return true;
    }
    // "na cena", "no jogo": o assunto voltou para a engine.
    let saiu = ["cena", "jogo", "fase"]
        .iter()
        .any(|p| t.split(|c: char| !c.is_alphanumeric()).any(|x| x == *p));
    !saiu && lembranca.last().is_some_and(|l| l.contains("blender"))
}

/// Tipo do add-on em JSON Schema.
fn tipo(a: &Value) -> Value {
    let numeros = |n: u32| json!({ "type": "array", "items": { "type": "number" }, "minItems": n, "maxItems": n });
    let mut e = match a["tipo"].as_str().unwrap_or_default() {
        "inteiro" => json!({ "type": "integer" }),
        "numero" => json!({ "type": "number" }),
        "logico" => json!({ "type": "boolean" }),
        "vetor2" => numeros(2),
        "vetor3" => numeros(3),
        "cor" => {
            json!({ "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 }, "minItems": 3, "maxItems": 4 })
        }
        "lista" => json!({ "type": "array", "items": { "type": "string" } }),
        "objeto" => json!({ "type": "object" }),
        _ => json!({ "type": "string" }),
    };
    if let Some(o) = a["opcoes"].as_array().filter(|o| !o.is_empty()) {
        e["enum"] = json!(o);
    }
    e["description"] = a["descricao"].clone();
    e
}

/// Uma operação do add-on como ferramenta.
fn acao(op: &Value) -> Option<DescricaoFerramenta> {
    let nome = op["nome"].as_str()?;
    let args = op["argumentos"].as_object()?;
    let propriedades: serde_json::Map<String, Value> =
        args.iter().map(|(k, a)| (k.clone(), tipo(a))).collect();
    let obrigatorios: Vec<&String> = args
        .iter()
        .filter(|(_, a)| a["obrigatorio"] == true)
        .map(|(k, _)| k)
        .collect();
    Some(DescricaoFerramenta {
        nome: format!("{PREFIXO}{nome}"),
        titulo: format!("Blender: {nome}"),
        descricao: format!(
            "{} (no Blender; Z é para cima, metros)",
            op["descricao"]
                .as_str()
                .unwrap_or_default()
                .trim_end_matches('.')
        ),
        esquema: json!({
            "type": "object", "properties": propriedades,
            "required": obrigatorios, "additionalProperties": false
        }),
        grupo: mcp::ToolGroup::Modelagem,
        somente_leitura: false,
    })
}

/// A chamada de verdade: uma operação vira argumentos de `blender_executar`.
pub(super) fn traduzir(nome: &str, args: &Value) -> (String, Value) {
    match nome.strip_prefix(PREFIXO) {
        Some(op) => (
            EXECUTAR.into(),
            json!({ "operacao": op, "argumentos": args }),
        ),
        None => (nome.into(), args.clone()),
    }
}

impl Agente {
    /// As operações do Blender, sem abri-lo, e quantas das primeiras se parecem com o pedido.
    pub(super) async fn acoes_do_blender(&self, pedido: &str) -> (Vec<DescricaoFerramenta>, usize) {
        let s = self
            .p
            .ferramentas
            .chamar("blender_estado", json!({ "operacoes": true }), &|_| {})
            .await;
        let vazio = Vec::new();
        let todas: Vec<DescricaoFerramenta> = s.dados["operacoes"]
            .as_array()
            .unwrap_or(&vazio)
            .iter()
            .filter(|o| o["nome"] != "python.executar")
            .filter_map(acao)
            .collect();
        let parecidas = internas::parecidas_com(&todas, pedido);
        // As parecidas com o pedido vêm antes: são as que aparecem na primeira lista.
        let (mut antes, depois): (Vec<_>, Vec<_>) =
            todas.into_iter().partition(|d| parecidas.contains(&d.nome));
        let quantas = antes.len();
        antes.extend(depois);
        (antes, quantas)
    }

    /// O que há agora no Blender, para o modelo usar os nomes certos.
    pub(super) async fn cena_do_blender(&self) -> String {
        let args = json!({ "operacao": "cena.listar", "argumentos": {} });
        let s = self.p.ferramentas.chamar(EXECUTAR, args, &|_| {}).await;
        let Some(id) = s.dados["tarefa"].as_str() else {
            return String::new();
        };
        for _ in 0..300 {
            match self.p.ferramentas.tarefa(id) {
                Some(e) if !e.fase.terminou() => {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
                _ => break,
            }
        }
        self.p
            .ferramentas
            .resultado(id)
            .filter(|s| !s.erro)
            .map(|s| s.texto)
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn operacao_vira_formulario_e_volta() {
        let op = json!({
            "nome": "malha.criar", "descricao": "Cria uma forma.",
            "argumentos": {
                "forma": { "tipo": "texto", "descricao": "qual", "obrigatorio": true, "opcoes": ["cubo", "esfera"] },
                "tamanho": { "tipo": "vetor3", "descricao": "m", "obrigatorio": false }
            }
        });
        let d = acao(&op).unwrap();
        let ok = json!({ "forma": "cubo", "tamanho": [1, 2, 3] });
        assert!(motor::validar_esquema(&ok, &d.esquema, "x").is_ok());
        assert!(motor::validar_esquema(&json!({ "forma": "gato" }), &d.esquema, "x").is_err());
        assert!(motor::validar_esquema(&json!({}), &d.esquema, "x").is_err());
        let (nome, args) = traduzir(&d.nome, &ok);
        assert_eq!(nome, "blender_executar");
        assert_eq!(args, json!({ "operacao": "malha.criar", "argumentos": ok }));
        assert_eq!(traduzir("cena_salvar", &json!({})).0, "cena_salvar");
    }

    #[test]
    fn conversa_continua_no_blender_ate_voltar_para_a_cena() {
        let l = ["Pedido: mesa -> blender_executar:malha.criar {} (feito)".to_string()];
        assert!(e_do_blender("No Blender, faça uma mesa", &[]));
        assert!(e_do_blender("deixa a mesa mais baixa", &l));
        assert!(!e_do_blender("põe a mesa na cena", &l));
        assert!(!e_do_blender("deixa a mesa mais baixa", &[]));
    }
}
