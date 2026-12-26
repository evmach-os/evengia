//! O que os textos do jogo citam tem de existir: "Faça um arpão" sem receita de arpão deixa o jogador
//! preso. Confere objetivos e falas contra os nomes, etiquetas, itens e receitas do projeto.

use crate::internas::{raizes, sem_acento};
use game::rules::GameRules;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use world::Scene;

/// Verbos que mandam o jogador fazer algo: o que vem depois é coisa do jogo.
const VERBOS: &str = "fale converse siga pegue junte colete reuna ache encontre procure busque faca crie \
    construa monte acenda apague compre venda leve entregue traga abra feche use mate venca derrote limpe \
    destrua quebre colha beba coma alcance entre fuja proteja escolte resgate chame ative empurre puxe suba \
    desca prepare plante cozinhe";
/// Palavras entre o verbo e a coisa.
const LIGACAO: &str = "o a os as um uma uns umas com ao aos na no nas nos em de do da dos das ate para pelo \
    pela por seu sua seus suas este esta esse essa aquele aquela todo toda todos todas mais outro outra dois \
    duas tres quatro cinco seis sete oito nove dez";
/// Depois do verbo, não são coisa do jogo ("Resgate a caminho").
const EXPRESSOES: &str = "caminho tempo noite dia cuidado calma vontade";

fn em(lista: &str, p: &str) -> bool {
    lista.split_whitespace().any(|x| x == p)
}

/// Uma coisa citada num texto.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Citacao {
    palavra: String,
    /// Vem depois de um verbo de instrução.
    instrucao: bool,
}

fn citacoes(texto: &str) -> Vec<Citacao> {
    let mut v: Vec<Citacao> = Vec::new();
    let mut por = |palavra: &str, instrucao: bool| match v.iter_mut().find(|c| c.palavra == palavra)
    {
        Some(c) => c.instrucao |= instrucao,
        None => v.push(Citacao {
            palavra: palavra.into(),
            instrucao,
        }),
    };
    for frase in texto.split(['.', '!', '?', ':', ';', '—']) {
        let palavras: Vec<&str> = frase
            .split(|c: char| !c.is_alphanumeric())
            .filter(|p| !p.is_empty())
            .collect();
        let simples: Vec<String> = palavras.iter().map(|p| sem_acento(p)).collect();
        for (i, p) in palavras.iter().enumerate() {
            if i > 0 && p.starts_with(char::is_uppercase) && p.chars().count() > 2 {
                por(p, false);
            }
            if !em(VERBOS, &simples[i]) {
                continue;
            }
            let coisa = (i + 1..palavras.len()).find(|k| {
                !em(LIGACAO, &simples[*k]) && !simples[*k].starts_with(|c: char| c.is_ascii_digit())
            });
            // Sem artigo ou número no meio, costuma ser advérbio ou outro verbo.
            if let Some(k) = coisa.filter(|k| *k > i + 1)
                && palavras[k].chars().count() > 2
                && !em(EXPRESSOES, &simples[k])
            {
                por(palavras[k], true);
            }
        }
    }
    v
}

/// O que existe no jogo e o que os textos dizem.
#[derive(Debug, Default)]
pub(crate) struct Citacoes {
    existe: BTreeSet<String>,
    /// (cena, texto, é objetivo).
    textos: Vec<(String, String, bool)>,
}

impl Citacoes {
    /// Uma cena, com tudo que ela nomeia fora das falas e dos objetivos.
    pub(crate) fn da_cena(arquivo: &str, cena: &Scene<GameRules>) -> Self {
        let mut c = Self::default();
        if let Ok(v) = serde_json::to_value(cena) {
            c.andar(arquivo, &v, "", false);
        }
        c
    }

    /// Todas as cenas do projeto. Cena ilegível fica para a validação dos arquivos.
    fn do_projeto(raiz: &Path) -> Self {
        let mut c = Self::default();
        let pasta = std::fs::read_dir(raiz.join("cenas"));
        let mut arquivos: Vec<_> = pasta
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        arquivos.sort();
        for a in arquivos {
            let nome = a
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if let Ok(t) = std::fs::read_to_string(&a)
                && nome.ends_with(".scene.ron")
                && let Ok(cena) = Scene::<GameRules>::from_ron_str(&t, &nome)
            {
                let outra = Self::da_cena(&nome, &cena);
                c.existe.extend(outra.existe);
                c.textos.extend(outra.textos);
            }
        }
        c
    }

    fn andar(&mut self, arquivo: &str, v: &Value, chave: &str, objetivo: bool) {
        match v {
            Value::String(s) => {
                let do_objetivo = objetivo && matches!(chave, "titulo" | "descricao");
                if chave == "texto" || do_objetivo {
                    // Texto com `${...}` mostra um valor; o nome dele já está nas variáveis.
                    if !s.contains("${") {
                        self.textos.push((arquivo.into(), s.clone(), do_objetivo));
                    }
                } else {
                    self.existe.extend(raizes(&s.replace(['_', '`'], " ")));
                }
            }
            Value::Array(l) => l
                .iter()
                .for_each(|x| self.andar(arquivo, x, chave, objetivo)),
            Value::Object(o) => {
                for (k, x) in o {
                    // Mapas de variáveis e itens têm o nome na chave.
                    self.existe.extend(raizes(&k.replace('_', " ")));
                    self.andar(arquivo, x, k, objetivo || k == "objetivos");
                }
            }
            _ => {}
        }
    }

    fn falta(&self, palavra: &str) -> bool {
        raizes(palavra).iter().any(|r| !self.existe.contains(r))
    }

    /// Coisas que uma fala manda fazer ou nomeia e o jogo não tem.
    pub(crate) fn inventadas(&self, fala: &str) -> Vec<String> {
        citacoes(fala)
            .into_iter()
            .filter(|c| self.falta(&c.palavra))
            .map(|c| c.palavra)
            .collect()
    }

    /// Textos que citam o que não existe, como `arquivo: "texto" cita X`.
    fn problemas(&self) -> Vec<String> {
        // Um nome próprio que só aparece em conversa, e mais de uma vez, é da história.
        let mut vezes = BTreeMap::<String, u32>::new();
        for (_, t, _) in &self.textos {
            for c in citacoes(t) {
                *vezes.entry(c.palavra).or_default() += 1;
            }
        }
        self.textos
            .iter()
            .filter_map(|(arquivo, t, objetivo)| {
                let v: Vec<String> = citacoes(t)
                    .into_iter()
                    .filter(|c| self.falta(&c.palavra))
                    .filter(|c| c.instrucao || *objetivo || vezes[&c.palavra] < 2)
                    .map(|c| format!("`{}`", c.palavra))
                    .collect();
                (!v.is_empty()).then(|| format!("{arquivo}: \"{t}\" cita {}", v.join(", ")))
            })
            .collect()
    }
}

/// Critério do `verificar_pronto`.
pub(crate) fn conferir(raiz: &Path) -> Result<String, String> {
    let c = Citacoes::do_projeto(raiz);
    let p = c.problemas();
    if p.is_empty() {
        Ok(format!(
            "{} textos citam só o que existe no jogo",
            c.textos.len()
        ))
    } else {
        let mais = p.len().saturating_sub(8);
        let mut t = p.into_iter().take(8).collect::<Vec<_>>().join("\n");
        if mais > 0 {
            t.push_str(&format!("\n... e mais {mais}"));
        }
        Err(format!(
            "os textos citam o que não existe no jogo; corrija o texto ou crie a coisa:\n{t}"
        ))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn modelos() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos")
    }

    #[test]
    fn os_modelos_de_jogo_passam() {
        for g in crate::generos() {
            let r = conferir(&modelos().join(g));
            assert!(r.is_ok(), "{g}: {}", r.unwrap_err());
        }
    }

    /// Falas que um modelo pequeno escreveu de verdade para a aventura.
    #[test]
    fn pega_instrucao_impossivel() {
        let raiz = modelos().join("aventura-sobrevivencia");
        let t = std::fs::read_to_string(raiz.join("cenas/ilha.scene.ron")).unwrap();
        let c = Citacoes::da_cena("ilha", &Scene::from_ron_str(&t, "ilha").unwrap());
        for ruim in [
            "Converse com a Guardiã da Represa",
            "Crie um Talismã de Busca",
            "Bandidos. Faça um arpão e fique próximo à luz.",
            "Você encontrou a represa! Eu sou a Ana.",
        ] {
            assert!(!c.inventadas(ruim).is_empty(), "{ruim}");
        }
        for boa in [
            "Faça uma lança",
            "Fale com o Tomé",
            "Que frio! Preciso de um fogo...",
        ] {
            assert!(
                c.inventadas(boa).is_empty(),
                "{boa}: {:?}",
                c.inventadas(boa)
            );
        }
    }
}
