//! O guia do agente: o fluxo de trabalho e as referências, entregues pelo próprio servidor (ferramenta
//! `guia`). Os formatos e as regras vêm dos documentos da engine, e a API de C# vem dos fontes do
//! SDK, então não há uma segunda versão deles para manter. O `initialize` leva só o resumo:
//! clientes cortam instruções longas.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};
use crate::tools::texto_opcional;

const FLUXO: &str = include_str!("guia_fluxo.md");
const FORMATOS: &str = include_str!("../../../docs/FORMATOS.md");
const MANUAL: &str = include_str!("../../../docs/GUIA.md");

/// Fontes do SDK de onde saem as assinaturas.
const SDK: &[(&str, &str)] = &[
    (
        "AiApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/AiApi.cs"),
    ),
    (
        "AnimationApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/AnimationApi.cs"),
    ),
    (
        "AudioApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/AudioApi.cs"),
    ),
    (
        "CamerasApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/CamerasApi.cs"),
    ),
    (
        "EffectsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/EffectsApi.cs"),
    ),
    (
        "EngineApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/EngineApi.cs"),
    ),
    (
        "EntitiesApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/EntitiesApi.cs"),
    ),
    (
        "FilesApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/FilesApi.cs"),
    ),
    (
        "GameApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/GameApi.cs"),
    ),
    (
        "InputApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/InputApi.cs"),
    ),
    (
        "ItemsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/ItemsApi.cs"),
    ),
    (
        "MediaApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/MediaApi.cs"),
    ),
    (
        "NeedsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/NeedsApi.cs"),
    ),
    (
        "PhysicsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/PhysicsApi.cs"),
    ),
    (
        "RaceApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/RaceApi.cs"),
    ),
    (
        "SaveApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/SaveApi.cs"),
    ),
    (
        "SceneApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/SceneApi.cs"),
    ),
    (
        "SimulationApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/SimulationApi.cs"),
    ),
    (
        "SnapshotsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/SnapshotsApi.cs"),
    ),
    (
        "UiApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/UiApi.cs"),
    ),
    (
        "WeaponsApi",
        include_str!("../../../scripting/src/Evengia.Sdk/Apis/WeaponsApi.cs"),
    ),
    (
        "ScriptContext",
        include_str!("../../../scripting/src/Evengia.Sdk/ScriptContext.cs"),
    ),
    (
        "IGameScript",
        include_str!("../../../scripting/src/Evengia.Sdk/IGameScript.cs"),
    ),
    (
        "GameEvent",
        include_str!("../../../scripting/src/Evengia.Sdk/GameEvent.cs"),
    ),
    (
        "Effect",
        include_str!("../../../scripting/src/Evengia.Sdk/Effect.cs"),
    ),
    (
        "Math",
        include_str!("../../../scripting/src/Evengia.Sdk/Math.cs"),
    ),
];

/// Maior texto por resposta, bytes (os clientes cortam por volta de 25 mil tokens).
const TEXTO_MAX: usize = 40_000;

/// Uma seção de um documento, com as subseções dentro.
struct Secao<'a> {
    numero: &'a str,
    titulo: &'a str,
    nivel: usize,
    texto: &'a str,
}

/// Seções `##` e `###` numeradas de um documento, fora dos blocos de código.
fn secoes(doc: &str) -> Vec<Secao<'_>> {
    let mut inicios: Vec<(usize, usize, &str)> = Vec::new();
    let (mut pos, mut codigo) = (0, false);
    for linha in doc.split_inclusive('\n') {
        let l = linha.trim_end();
        if l.trim_start().starts_with("```") {
            codigo = !codigo;
        } else if !codigo {
            for (marca, nivel) in [("## ", 2), ("### ", 3)] {
                if let Some(t) = l.strip_prefix(marca) {
                    inicios.push((pos, nivel, t));
                }
            }
        }
        pos += linha.len();
    }
    inicios
        .iter()
        .enumerate()
        .map(|(i, &(ini, nivel, t))| {
            let fim = inicios[i + 1..]
                .iter()
                .find(|x| x.1 <= nivel)
                .map_or(doc.len(), |x| x.0);
            let (numero, titulo) = match t.split_once(' ') {
                Some((n, r)) if n.starts_with(|c: char| c.is_ascii_digit()) => {
                    (n.trim_end_matches('.'), r)
                }
                _ => ("", t),
            };
            Secao {
                numero,
                titulo,
                nivel,
                texto: &doc[ini..fim],
            }
        })
        .collect()
}

/// Assinaturas públicas de um fonte do SDK, cada uma com o resumo dela.
fn assinaturas(fonte: &str) -> String {
    let (mut saida, mut resumo) = (String::new(), String::new());
    let mut lendo = false;
    for linha in fonte.lines() {
        let l = linha.trim();
        if let Some(d) = l.strip_prefix("///") {
            let d = d.trim();
            if d.contains("<summary>") {
                resumo.clear();
                lendo = true;
            }
            if lendo {
                let limpo = sem_marcas(d);
                if !limpo.is_empty() {
                    if !resumo.is_empty() {
                        resumo.push(' ');
                    }
                    resumo.push_str(&limpo);
                }
            }
            if d.contains("</summary>") {
                lendo = false;
            }
            continue;
        }
        if l.starts_with('[') || l.is_empty() {
            continue;
        }
        // as versões assíncronas repetem as síncronas
        if l.starts_with("public ") && !l.contains("Async(") {
            let tipo = [" class ", " record ", " struct ", " enum ", " interface "]
                .iter()
                .any(|t| l.contains(t));
            let corte = if tipo {
                None
            } else {
                l.find(" =>").or_else(|| l.find(" = "))
            };
            let assinatura = corte.map_or(l, |i| &l[..i]).trim_end_matches(['{', ' ']);
            let recuo = if tipo { "" } else { "  " };
            saida.push_str(&format!("{recuo}{assinatura}"));
            if !resumo.is_empty() {
                saida.push_str(&format!("  // {resumo}"));
            }
            saida.push('\n');
        }
        resumo.clear();
    }
    saida
}

/// Tira as marcas XML de um comentário: `<see cref="Show"/>` vira `Show`.
fn sem_marcas(t: &str) -> String {
    let mut saida = String::new();
    let mut resto = t;
    while let Some(i) = resto.find('<') {
        saida.push_str(&resto[..i]);
        let Some(f) = resto[i..].find('>') else {
            break;
        };
        let marca = &resto[i..i + f];
        if let Some(nome) = marca.split('"').nth(1) {
            saida.push_str(nome);
        }
        resto = &resto[i + f + 1..];
    }
    saida.push_str(resto);
    saida
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

fn limitar(t: &str) -> String {
    if t.len() <= TEXTO_MAX {
        return t.to_string();
    }
    let mut fim = TEXTO_MAX;
    while !t.is_char_boundary(fim) {
        fim -= 1;
    }
    format!("{}\n\n(cortado: peça uma subseção pelo número)", &t[..fim])
}

fn indice() -> String {
    let mut t = String::from("\n## Tópicos de `guia`\n\n- `fluxo`: este texto.\n");
    for (nome, doc) in [("formatos", FORMATOS), ("manual", MANUAL)] {
        t.push_str(&format!("- `{nome} <número>`:"));
        for s in secoes(doc).iter().filter(|s| !s.numero.is_empty()) {
            // subseções do manual são detalhe; as dos formatos são o que se procura
            if s.nivel == 2 || nome == "formatos" {
                t.push_str(&format!(" {} {};", s.numero, s.titulo.replace('`', "")));
            }
        }
        t.push('\n');
    }
    let apis: Vec<&str> = SDK.iter().map(|x| x.0).collect();
    t.push_str(&format!("- `csharp <nome>`: {}.\n- `ferramentas`: todas, por grupo; `ferramentas <nome>`: argumentos e exemplo.\n", apis.join(", ")));
    t
}

/// Texto de um tópico.
pub fn topico(pedido: &str) -> Result<String, ToolError> {
    let pedido = pedido.trim();
    let (doc, resto) = pedido.split_once(' ').unwrap_or((pedido, ""));
    let resto = resto.trim();
    match doc.to_lowercase().as_str() {
        "" | "fluxo" => Ok(format!("{FLUXO}{}", indice())),
        d @ ("formatos" | "manual") => {
            let texto = if d == "formatos" { FORMATOS } else { MANUAL };
            let n = resto.trim_start_matches('§').trim_end_matches('.');
            secoes(texto)
                .iter()
                .find(|s| !s.numero.is_empty() && s.numero == n)
                .map(|s| limitar(s.texto))
                .ok_or_else(|| {
                    ToolError::new(format!(
                        "`{d}` precisa do número de uma seção, por exemplo `{d} 4`.{}",
                        indice()
                    ))
                })
        }
        "csharp" => {
            let nome = resto.to_lowercase();
            if let Some((n, f)) = SDK.iter().find(|(n, _)| {
                let n = n.to_lowercase();
                n == nome || n.strip_suffix("api") == Some(nome.as_str())
            }) {
                return Ok(limitar(&format!("SDK de C#, {n}:\n{}", assinaturas(f))));
            }
            if resto.is_empty() {
                return Ok(format!(
                    "{}\nMembros de cada API: `guia` com `csharp <nome>`.\n\n{}",
                    topico("manual 14")?,
                    assinaturas(sdk("ScriptContext"))
                ));
            }
            Err(ToolError::new(format!(
                "não há `{resto}` no SDK.{}",
                indice()
            )))
        }
        _ => Err(ToolError::new(format!(
            "tópico desconhecido: `{pedido}`. Use `busca` para procurar uma palavra.{}",
            indice()
        ))),
    }
}

fn sdk(nome: &str) -> &'static str {
    SDK.iter().find(|x| x.0 == nome).map_or("", |x| x.1)
}

/// Todas as ferramentas por grupo ou, com o nome, a descrição, os argumentos e um exemplo de uma.
fn das_ferramentas(nome: &str, todas: &[Arc<ToolDef>]) -> Result<String, ToolError> {
    if let Some(t) = todas.iter().find(|t| t.nome == nome) {
        let mut s = format!(
            "`{}` ({}): {}\n\nArgumentos: {}",
            t.nome,
            t.grupo.nome_exibicao(),
            t.descricao,
            t.input_schema
        );
        if let Some(e) = crate::exemplos::exemplo(nome) {
            s.push_str(&format!("\n\nExemplo: {e}"));
        }
        return Ok(s);
    }
    if !nome.is_empty() {
        return Err(ToolError::new(format!(
            "não há a ferramenta `{nome}`; veja a lista com `topico: \"ferramentas\"`"
        )));
    }
    let mut s = String::from(
        "Ferramentas por grupo de permissão. As que não estão na sua lista: `ferramenta_usar`. Argumentos e exemplo de uma: `ferramentas <nome>`.\n",
    );
    for g in ToolGroup::TODOS {
        s.push_str(&format!("\n**{}**\n", g.nome_exibicao()));
        for t in todas.iter().filter(|t| t.grupo == g) {
            s.push_str(&format!("- `{}`: {}\n", t.nome, t.titulo));
        }
    }
    Ok(s)
}

/// Trechos dos documentos, do SDK e das ferramentas com a palavra dada.
fn buscar(palavra: &str, ferramentas: &[Arc<ToolDef>]) -> Result<String, ToolError> {
    let p = palavra.trim().to_lowercase();
    if p.chars().count() < 3 {
        return Err(ToolError::new("`busca` precisa de pelo menos 3 letras"));
    }
    let mut t = String::new();
    let mut n = 0;
    for (nome, doc) in [("formatos", FORMATOS), ("manual", MANUAL)] {
        let todas = secoes(doc);
        for (i, s) in todas.iter().enumerate() {
            // só o texto próprio, sem as subseções, que vêm em seguida
            let proprio = match todas.get(i + 1) {
                Some(f) if f.nivel > s.nivel => {
                    &s.texto[..s
                        .texto
                        .len()
                        .min(f.texto.as_ptr() as usize - s.texto.as_ptr() as usize)]
                }
                _ => s.texto,
            };
            let achados: Vec<&str> = proprio
                .lines()
                .filter(|l| l.to_lowercase().contains(&p))
                .collect();
            if achados.is_empty() || s.numero.is_empty() {
                continue;
            }
            t.push_str(&format!("\n`{nome} {}` {}\n", s.numero, s.titulo));
            for l in achados.iter().take(3) {
                let curta: String = l.trim().chars().take(260).collect();
                t.push_str(&format!("  {curta}\n"));
            }
            n += achados.len();
        }
    }
    for (nome, fonte) in SDK {
        let assinaturas = assinaturas(fonte);
        let achados: Vec<&str> = assinaturas
            .lines()
            .filter(|l| l.to_lowercase().contains(&p))
            .collect();
        if !achados.is_empty() {
            t.push_str(&format!("\n`csharp {nome}`\n"));
            for l in achados.iter().take(6) {
                t.push_str(&format!("  {}\n", l.trim()));
            }
            n += achados.len();
        }
    }
    for f in ferramentas {
        let achou = [&f.nome, &f.titulo, &f.descricao]
            .iter()
            .any(|x| x.to_lowercase().contains(&p));
        if achou {
            t.push_str(&format!("\n`ferramentas {}` {}\n", f.nome, f.titulo));
            n += 1;
        }
    }
    if n == 0 {
        return Err(ToolError::new(format!(
            "nada sobre `{palavra}`. Tente outra palavra, ou leia um tópico.{}",
            indice()
        )));
    }
    Ok(limitar(&format!(
        "{n} linha(s) com `{palavra}`. Leia a seção inteira com `topico`.\n{t}"
    )))
}

/// A ferramenta `guia`.
pub(crate) fn ferramenta() -> ToolDef {
    ToolDef::new(
        "guia",
        ToolGroup::Leitura,
        "Guia da engine",
        "Como trabalhar nesta engine: leia primeiro, sem argumentos, o fluxo de criação de um jogo, as convenções e a lista de tópicos. Com `topico`, uma referência: `formatos 4.4` (cena, regras, telas, controles...), `manual 9`, `csharp Physics` (assinaturas do SDK). Com `busca`, os trechos que têm uma palavra.",
        json!({
            "type": "object",
            "properties": {
                "topico": { "type": "string", "description": "`fluxo`, `ferramentas`, `ferramentas <nome>`, `formatos <número>`, `manual <número>`, `csharp` ou `csharp <API>`." },
                "busca": { "type": "string", "description": "Palavra a procurar em tudo." }
            },
            "additionalProperties": false
        }),
        |args: Value, ctx| async move {
            let pedido = texto_opcional(&args, "topico").unwrap_or("").trim();
            let t = match (texto_opcional(&args, "busca"), pedido.strip_prefix("ferramentas")) {
                (Some(b), _) => buscar(b, &ctx.servidor().definicoes())?,
                (None, Some(nome)) => das_ferramentas(nome.trim(), &ctx.servidor().definicoes())?,
                (None, None) => topico(pedido)?,
            };
            Ok(ToolOutput::texto(t))
        },
    )
    .somente_leitura()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn fluxo_e_indice() {
        let t = topico("").unwrap();
        assert!(
            t.contains("jogo_abrir") && t.contains("4.4 Entidades") && t.contains("PhysicsApi")
        );
        assert!(t.len() < 24_000, "{} bytes", t.len());
    }

    #[test]
    fn secoes_pelo_numero() {
        let t = topico("formatos 4.4").unwrap();
        assert!(t.starts_with("### 4.4") && !t.contains("\n### 4.5"));
        let t = topico("formatos 5").unwrap();
        assert!(t.contains("### 5.1") && !t.contains("\n## 6"));
        assert!(topico("manual 14").unwrap().contains("IGameScript"));
        assert!(topico("formatos").is_err());
        assert!(topico("nada").is_err());
    }

    #[test]
    fn todas_as_secoes_cabem_ou_tem_subsecoes() {
        for doc in [FORMATOS, MANUAL] {
            let v = secoes(doc);
            for (i, s) in v.iter().enumerate() {
                let tem_filhas = v.get(i + 1).is_some_and(|f| f.nivel > s.nivel);
                assert!(
                    s.texto.len() <= TEXTO_MAX || tem_filhas,
                    "{} {}",
                    s.numero,
                    s.titulo
                );
            }
        }
    }

    #[test]
    fn sdk_completo_e_legivel() {
        let pasta = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../scripting/src/Evengia.Sdk/Apis");
        for e in std::fs::read_dir(pasta).unwrap() {
            let n = e.unwrap().file_name().to_string_lossy().replace(".cs", "");
            assert!(
                n == "GameplayCalls" || SDK.iter().any(|x| x.0 == n),
                "{n} não está no guia"
            );
        }
        for (n, f) in SDK {
            let a = assinaturas(f);
            assert!(
                !a.is_empty() && a.len() <= TEXTO_MAX,
                "{n}: {} bytes",
                a.len()
            );
            assert!(!a.contains("<see") && !a.contains("Async("), "{n}");
        }
        let ui = topico("csharp ui").unwrap();
        assert!(ui.contains("public void Show(string screen"), "{ui}");
        assert!(ui.contains("// Mostra uma tela."), "{ui}");
        assert!(topico("csharp").unwrap().contains("PhysicsApi Physics"));
    }

    #[test]
    fn busca_acha_nos_documentos_e_no_sdk() {
        let t = buscar("checkpoint", &[]).unwrap();
        assert!(t.contains("`formatos 5"), "{t}");
        assert!(
            buscar("raycast", &[])
                .unwrap()
                .contains("csharp PhysicsApi")
        );
        assert!(buscar("zzzxxyy", &[]).is_err());
    }
}
