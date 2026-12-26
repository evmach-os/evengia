//! `projeto_criar` no projeto aberto: quais arquivos do projeto um modelo de jogo trocaria. A pergunta à pessoa
//! leva esta lista, e a ferramenta só troca o que está nela.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::Desfazer;
use crate::criacao_livre::Rascunho;
use crate::launcher::MANIFESTO_PROJETO;
use crate::sandbox::ProjectSandbox;

/// O que o modelo faz com um arquivo do projeto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Efeito {
    /// Não existe: nasce.
    Novo,
    /// Já existe com o mesmo conteúdo.
    Igual,
    /// Existe com outro conteúdo.
    Troca,
}

/// Um arquivo do modelo e o lugar dele no projeto.
#[derive(Clone, Debug)]
pub(crate) struct Par {
    /// Relativo ao projeto.
    pub rel: String,
    pub origem: PathBuf,
    pub alvo: PathBuf,
    pub efeito: Efeito,
}

/// Compara o modelo em `de` com o projeto. Áreas protegidas (`.claude`, `.mcp.json`) ficam de fora.
pub(crate) fn comparar(sandbox: &ProjectSandbox, de: &Path) -> Result<Vec<Par>, String> {
    let mut v = Vec::new();
    for e in walkdir::WalkDir::new(de).sort_by_file_name() {
        let e = e.map_err(|e| e.to_string())?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(de)
            .unwrap_or(e.path())
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(alvo) = sandbox.resolver_escrita(&rel) else {
            continue;
        };
        let efeito = if fs::symlink_metadata(&alvo).is_err() {
            Efeito::Novo
        } else {
            let novo = fs::read(e.path()).map_err(|e| format!("{rel}: {e}"))?;
            // o que não se deixa ler conta como troca: na dúvida, pergunta
            if fs::read(&alvo).is_ok_and(|atual| atual == novo) {
                Efeito::Igual
            } else {
                Efeito::Troca
            }
        };
        v.push(Par {
            rel,
            origem: e.into_path(),
            alvo,
            efeito,
        });
    }
    Ok(v)
}

/// Dos arquivos que sairiam, os que não são iguais aos de um projeto recém-criado: o que a pessoa perderia.
pub(crate) fn da_pessoa(sandbox: &ProjectSandbox, saem: &[String]) -> Vec<String> {
    world::Project::changed_since_creation(sandbox.raiz(), saem)
}

/// Os arquivos por que esta chamada de `projeto_criar` precisa perguntar, com o que a pessoa mais escreve à
/// frente. Vazio com `pasta`, que cria noutro lugar, e quando nada do que sairia é da pessoa; basta um arquivo
/// dela para perguntar por todos. Só decide esta pergunta: a que as permissões já pedem continua.
pub(crate) fn previa(sandbox: &ProjectSandbox, args: &Value) -> Result<Vec<String>, String> {
    let texto = |k: &str| args.get(k).and_then(Value::as_str);
    if texto("pasta").is_some() {
        return Ok(Vec::new());
    }
    let rascunho = Rascunho::novo();
    api::criar_projeto(
        &rascunho.0,
        texto("nome").unwrap_or_default(),
        texto("modelo"),
    )
    .map_err(|e| e.to_string())?;
    let mut saem: Vec<String> = comparar(sandbox, &rascunho.0)?
        .into_iter()
        .filter(|p| p.efeito == Efeito::Troca)
        .map(|p| p.rel)
        .collect();
    let sobrescrever = args.get("sobrescrever").and_then(Value::as_bool) == Some(true);
    let outros = saem.iter().any(|r| r != MANIFESTO_PROJETO);
    // sem `sobrescrever`, a ferramenta recusa sozinha: ninguém precisa responder por isso
    if outros && !sobrescrever || da_pessoa(sandbox, &saem).is_empty() {
        return Ok(Vec::new());
    }
    saem.sort_by_key(|r| ordem(r));
    Ok(saem)
}

/// Scripts, cenas, telas e textos antes do resto.
fn ordem(rel: &str) -> u8 {
    if rel.starts_with("scripts/") {
        0
    } else if rel.starts_with("cenas/") {
        1
    } else if rel.starts_with("ui/") {
        2
    } else if !rel.starts_with("assets/") && !rel.starts_with("audio/") {
        3
    } else {
        4
    }
}

/// Recusa se a cena aberta tem mudanças por salvar e está entre os arquivos que sairiam: na memória ela
/// continuaria a antiga, e salvar depois apagaria a do modelo.
pub(crate) fn cena_por_salvar(desfazer: &Desfazer, saem: &[String]) -> Result<(), String> {
    let Some(h) = desfazer.engine_aberta() else {
        return Ok(());
    };
    let (cena, sujo) = h.with(|e| (e.scene_path().to_string(), e.editor().is_dirty()));
    if sujo && saem.iter().any(|r| r.eq_ignore_ascii_case(&cena)) {
        return Err(format!(
            "Recusado, e nada foi gravado: a cena aberta, `{cena}`, tem mudanças por salvar e seria trocada. Salve antes com `cena_salvar`."
        ));
    }
    Ok(())
}

/// `a, b e mais 3`.
pub(crate) fn listar(arquivos: &[String]) -> String {
    const MOSTRA: usize = 12;
    let mut t = arquivos[..arquivos.len().min(MOSTRA)].join(", ");
    if arquivos.len() > MOSTRA {
        t.push_str(&format!(" e mais {}", arquivos.len() - MOSTRA));
    }
    t
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_lista_comeca_pelo_que_a_pessoa_escreve() {
        let mut v = [
            "assets/a.png",
            "audio/b.ron",
            "projeto.evengia.ron",
            "ui/hud.ui.ron",
            "cenas/c.scene.ron",
            "scripts/D.cs",
        ];
        v.sort_by_key(|r| ordem(r));
        assert_eq!(
            v,
            [
                "scripts/D.cs",
                "cenas/c.scene.ron",
                "ui/hud.ui.ron",
                "projeto.evengia.ron",
                "assets/a.png",
                "audio/b.ron",
            ]
        );
    }
}
