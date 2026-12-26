//! Campos que não existem. O `serde` pula em silêncio o campo que o tipo não tem, e quem chamou acredita
//! que ele valeu. Aqui o mesmo JSON é lido anotando cada campo pulado e os que o tipo aceita ali.

use std::cell::RefCell;

use serde::de::{
    self, DeserializeOwned, DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, MapAccess,
    SeqAccess, VariantAccess, Visitor,
};
use serde_json::{Map, Value};

use crate::tool::ToolError;

/// Um campo pulado.
#[derive(Clone, Debug, PartialEq)]
pub struct Desconhecido {
    /// Onde ele está (vazio = na raiz).
    pub em: String,
    /// O nome dado.
    pub campo: String,
    /// Os que existem ali.
    pub aceitos: Vec<String>,
}

/// Campos de `v` que `T` não tem. Um valor que `T` recusa por outro motivo devolve o que se achou até ali: o
/// erro dele é de quem lê de verdade.
pub fn desconhecidos<T: DeserializeOwned>(v: &Value) -> Vec<Desconhecido> {
    let achados = RefCell::new(Vec::new());
    let _ = T::deserialize(De {
        v,
        em: String::new(),
        achados: &achados,
    });
    achados.into_inner()
}

/// Lê `v` como `T`, recusando campo que não existe. `onde` = nome para a mensagem.
pub fn ler<T: DeserializeOwned>(v: &Value, onde: &str) -> Result<T, ToolError> {
    recusar(&desconhecidos::<T>(v), onde)?;
    serde_json::from_value(v.clone()).map_err(|e| {
        let m = traduzir(&e.to_string());
        ToolError::new(match onde {
            "" => m,
            o => format!("`{o}` inválido: {m}"),
        })
    })
}

/// Erro com cada campo desconhecido, o mais parecido e os aceitos.
pub fn recusar(l: &[Desconhecido], onde: &str) -> Result<(), ToolError> {
    if l.is_empty() {
        return Ok(());
    }
    let linhas: Vec<String> = l
        .iter()
        .map(|d| {
            let em = match (onde, d.em.as_str()) {
                (o, "") => o.to_string(),
                ("", e) => e.to_string(),
                (o, e) => format!("{o}.{e}"),
            };
            frase(&d.campo, &em, d.aceitos.iter().map(String::as_str))
        })
        .collect();
    Err(ToolError::new(format!(
        "{}. Nada foi alterado.",
        linhas.join("; ")
    )))
}

/// "campo desconhecido `x` em `y`: quis dizer `z`? Aceitos: ...".
pub fn frase<'a>(campo: &str, em: &str, aceitos: impl Iterator<Item = &'a str> + Clone) -> String {
    let em = if em.is_empty() {
        String::new()
    } else {
        format!(" em `{em}`")
    };
    let palpite = parecido(campo, aceitos.clone())
        .map(|p| format!(": quis dizer `{p}`?"))
        .unwrap_or_else(|| ".".into());
    let lista: Vec<&str> = aceitos.take(60).collect();
    if lista.is_empty() {
        format!("campo desconhecido `{campo}`{em}{palpite} Nenhum é aceito aqui")
    } else {
        format!(
            "campo desconhecido `{campo}`{em}{palpite} Aceitos: {}",
            lista.join(", ")
        )
    }
}

/// O mais parecido com `nome`, se algum chega perto.
pub fn parecido<'a>(nome: &str, opcoes: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let nome = nome.to_lowercase();
    opcoes
        .map(|o| {
            let b = o.to_lowercase();
            // parte do nome vale como perto: `vida` e `vida_maxima`
            let longos = nome.len() >= 3 && b.len() >= 3;
            let d = distancia(&nome, &b);
            let perto = if longos && (b.starts_with(&nome) || nome.starts_with(&b)) {
                0
            } else if longos && (b.contains(&nome) || nome.contains(&b)) {
                d.min(1)
            } else {
                d
            };
            (perto, d, o)
        })
        .filter(|(d, _, _)| *d <= 2.max(nome.chars().count() / 3))
        .min_by_key(|(d, real, _)| (*d, *real))
        .map(|(_, _, o)| o)
}

fn distancia(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut linha: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = linha[0];
        linha[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let troca = diagonal + usize::from(x != *y);
            diagonal = linha[j + 1];
            linha[j + 1] = troca.min(diagonal + 1).min(linha[j] + 1);
        }
    }
    linha[b.len()]
}

/// Mensagens do `serde` sobre nomes, em português e com o mais parecido.
pub fn traduzir(m: &str) -> String {
    for (ingles, nosso) in [("unknown field `", "campo"), ("unknown variant `", "opção")] {
        let Some((antes, resto)) = m.split_once(ingles) else {
            continue;
        };
        let Some((nome, resto)) = resto.split_once('`') else {
            continue;
        };
        // ", expected one of `a`, `b`" ou ", expected `a` or `b`", e às vezes a posição no fim
        let nomes: Vec<&str> = resto.split('`').skip(1).step_by(2).collect();
        let palpite = parecido(nome, nomes.iter().copied())
            .map(|p| format!(": quis dizer `{p}`?"))
            .unwrap_or_else(|| ".".into());
        let genero = if nosso == "opção" {
            "desconhecida"
        } else {
            "desconhecido"
        };
        return format!(
            "{antes}{nosso} {genero} `{nome}`{palpite} Aceitos: {}",
            nomes.join(", ")
        );
    }
    if let Some((antes, resto)) = m.split_once("missing field `")
        && let Some((nome, _)) = resto.split_once('`')
    {
        return format!("{antes}falta o campo `{nome}`");
    }
    m.to_string()
}

struct De<'a> {
    v: &'a Value,
    em: String,
    achados: &'a RefCell<Vec<Desconhecido>>,
}

type Erro = serde_json::Error;

impl<'a> De<'a> {
    fn mapa(&self, m: &'a Map<String, Value>, campos: Option<&'static [&'static str]>) -> Mapa<'a> {
        Mapa {
            achados: self.achados,
            em: self.em.clone(),
            itens: m.iter(),
            valor: None,
            campos,
        }
    }

    fn lista(&self, l: &'a [Value]) -> Lista<'a> {
        Lista {
            em: self.em.clone(),
            itens: l.iter().enumerate(),
            achados: self.achados,
        }
    }
}

impl<'de> Deserializer<'de> for De<'de> {
    type Error = Erro;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        match self.v {
            Value::Null => v.visit_unit(),
            Value::Bool(b) => v.visit_bool(*b),
            Value::Number(n) => match (n.as_u64(), n.as_i64(), n.as_f64()) {
                (Some(x), _, _) => v.visit_u64(x),
                (_, Some(x), _) => v.visit_i64(x),
                (_, _, x) => v.visit_f64(x.unwrap_or_default()),
            },
            Value::String(s) => v.visit_borrowed_str(s),
            Value::Array(l) => v.visit_seq(self.lista(l)),
            Value::Object(m) => v.visit_map(self.mapa(m, None)),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        if self.v.is_null() {
            v.visit_none()
        } else {
            v.visit_some(self)
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _nome: &'static str,
        v: V,
    ) -> Result<V::Value, Erro> {
        v.visit_newtype_struct(self)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _nome: &'static str,
        campos: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Erro> {
        match self.v {
            Value::Object(m) => v.visit_map(self.mapa(m, Some(campos))),
            _ => self.deserialize_any(v),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _nome: &'static str,
        variantes: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Erro> {
        match self.v {
            Value::String(s) => v.visit_enum(s.as_str().into_deserializer()),
            // uma chave só, a da opção: outra ao lado dela é um campo que não existe ali
            Value::Object(m) => match m
                .iter()
                .find(|(k, _)| variantes.contains(&k.as_str()))
                .or_else(|| m.iter().next())
                .inspect(|(opcao, _)| {
                    let sobra = m.keys().filter(|k| k != opcao);
                    self.achados
                        .borrow_mut()
                        .extend(sobra.map(|k| Desconhecido {
                            em: self.em.clone(),
                            campo: k.clone(),
                            aceitos: vec![opcao.to_string()],
                        }));
                }) {
                Some((nome, dentro)) => v.visit_enum(Variante {
                    nome,
                    de: De {
                        v: dentro,
                        em: juntar(&self.em, nome),
                        achados: self.achados,
                    },
                }),
                None => Err(de::Error::custom("opção vazia")),
            },
            _ => Err(de::Error::custom("esperado uma opção")),
        }
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf unit
        unit_struct seq tuple tuple_struct map identifier ignored_any
    }
}

struct Mapa<'a> {
    achados: &'a RefCell<Vec<Desconhecido>>,
    em: String,
    itens: serde_json::map::Iter<'a>,
    valor: Option<(&'a str, &'a Value)>,
    campos: Option<&'static [&'static str]>,
}

/// Chave de mapa: texto ou, nos mapas com chave numérica, o número escrito nela.
struct Chave<'a>(&'a str);

impl<'de> Deserializer<'de> for Chave<'de> {
    type Error = Erro;

    fn deserialize_any<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        v.visit_borrowed_str(self.0)
    }

    fn deserialize_u32<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        self.deserialize_u64(v)
    }

    fn deserialize_u64<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        v.visit_u64(self.0.parse().map_err(de::Error::custom)?)
    }

    fn deserialize_i64<V: Visitor<'de>>(self, v: V) -> Result<V::Value, Erro> {
        v.visit_i64(self.0.parse().map_err(de::Error::custom)?)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _nome: &'static str,
        _variantes: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Erro> {
        v.visit_enum(self.0.into_deserializer())
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _nome: &'static str,
        v: V,
    ) -> Result<V::Value, Erro> {
        v.visit_newtype_struct(self)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i128 u8 u16 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

impl<'de> MapAccess<'de> for Mapa<'de> {
    type Error = Erro;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, k: K) -> Result<Option<K::Value>, Erro> {
        let Some((nome, valor)) = self.itens.next() else {
            return Ok(None);
        };
        if let Some(campos) = self.campos
            && !campos.contains(&nome.as_str())
        {
            self.achados.borrow_mut().push(Desconhecido {
                em: self.em.clone(),
                campo: nome.clone(),
                aceitos: campos.iter().map(|c| c.to_string()).collect(),
            });
        }
        self.valor = Some((nome, valor));
        k.deserialize(Chave(nome)).map(Some)
    }

    fn next_value_seed<S: DeserializeSeed<'de>>(&mut self, s: S) -> Result<S::Value, Erro> {
        let (nome, valor) = self
            .valor
            .take()
            .ok_or_else(|| de::Error::custom("valor sem chave"))?;
        s.deserialize(De {
            v: valor,
            em: juntar(&self.em, nome),
            achados: self.achados,
        })
    }
}

fn juntar(em: &str, passo: &str) -> String {
    if em.is_empty() {
        passo.to_string()
    } else {
        format!("{em}.{passo}")
    }
}

struct Lista<'a> {
    em: String,
    itens: std::iter::Enumerate<std::slice::Iter<'a, Value>>,
    achados: &'a RefCell<Vec<Desconhecido>>,
}

impl<'de> SeqAccess<'de> for Lista<'de> {
    type Error = Erro;

    fn next_element_seed<S: DeserializeSeed<'de>>(
        &mut self,
        s: S,
    ) -> Result<Option<S::Value>, Erro> {
        let Some((i, v)) = self.itens.next() else {
            return Ok(None);
        };
        s.deserialize(De {
            v,
            em: juntar(&self.em, &i.to_string()),
            achados: self.achados,
        })
        .map(Some)
    }
}

struct Variante<'a> {
    nome: &'a str,
    de: De<'a>,
}

impl<'de> EnumAccess<'de> for Variante<'de> {
    type Error = Erro;
    type Variant = Conteudo<'de>;

    fn variant_seed<S: DeserializeSeed<'de>>(
        self,
        s: S,
    ) -> Result<(S::Value, Conteudo<'de>), Erro> {
        Ok((s.deserialize(Chave(self.nome))?, Conteudo(self.de)))
    }
}

struct Conteudo<'a>(De<'a>);

impl<'de> VariantAccess<'de> for Conteudo<'de> {
    type Error = Erro;

    fn unit_variant(self) -> Result<(), Erro> {
        if self.0.v.is_null() {
            Ok(())
        } else {
            Err(de::Error::custom("esta opção não leva campos"))
        }
    }

    fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, s: S) -> Result<S::Value, Erro> {
        s.deserialize(self.0)
    }

    fn tuple_variant<V: Visitor<'de>>(self, _n: usize, v: V) -> Result<V::Value, Erro> {
        self.0.deserialize_any(v)
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        campos: &'static [&'static str],
        v: V,
    ) -> Result<V::Value, Erro> {
        self.0.deserialize_struct("", campos, v)
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde::Deserialize;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default)]
    struct Dentro {
        raio: f32,
        #[serde(alias = "nome_antigo")]
        nome: Option<String>,
        extras: BTreeMap<u32, f32>,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    enum Forma {
        Vazia,
        Bola(Dentro),
        Caixa { meia: [f32; 3] },
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Fora {
        formas: Vec<Forma>,
        livre: Value,
    }

    #[test]
    fn acha_o_campo_em_qualquer_nivel() {
        let v = json!({
            "formas": ["Vazia", { "Bola": { "raioo": 2, "extras": { "3": 1 } } }, { "Caixa": { "meia": [1, 2, 3], "cor": 1 } }],
            "livre": { "qualquer": 1 }, "nada": true
        });
        let d = desconhecidos::<Fora>(&v);
        let nomes: Vec<(&str, &str)> = d
            .iter()
            .map(|x| (x.em.as_str(), x.campo.as_str()))
            .collect();
        assert_eq!(
            nomes,
            [
                ("formas.1.Bola", "raioo"),
                ("formas.2.Caixa", "cor"),
                ("", "nada")
            ]
        );
        let e = ler::<Fora>(&v, "peça").unwrap_err().mensagem;
        assert!(
            e.contains("`raioo` em `peça.formas.1.Bola`: quis dizer `raio`?"),
            "{e}"
        );
    }

    #[test]
    fn o_que_existe_passa_e_apelido_vale() {
        let v = json!({ "formas": [{ "Bola": { "nome_antigo": "a" } }], "livre": null });
        // o apelido não está na lista de campos do serde; se o tipo o lê, ele não é desconhecido
        assert!(desconhecidos::<Fora>(&v).is_empty());
        let f: Fora = ler(&v, "").unwrap();
        assert!(matches!(&f.formas[0], Forma::Bola(d) if d.nome.as_deref() == Some("a")));
    }

    #[test]
    fn palpite_e_traducao() {
        assert_eq!(
            parecido("vida", ["mana", "vida_maxima"].into_iter()),
            Some("vida_maxima")
        );
        assert_eq!(
            parecido("idade", ["umidade", "idade_anos"].into_iter()),
            Some("idade_anos")
        );
        assert_eq!(parecido("zzz", ["mana"].into_iter()), None);
        let d = desconhecidos::<Forma>(&json!({ "zz": 1, "Bola": {} }));
        assert_eq!(d[0].campo, "zz");
        let m = traduzir("unknown field `peso`, expected one of `massa`, `pesos`");
        assert_eq!(
            m,
            "campo desconhecido `peso`: quis dizer `pesos`? Aceitos: massa, pesos"
        );
    }
}
