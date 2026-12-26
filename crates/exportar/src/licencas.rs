//! `LICENCAS.txt`: engine, .NET, assets da engine e assets do jogo.

use crate::procedencia::Procedencia;
use crate::scripts::e_licenca;
use crate::{ErroExportar, io};
use std::fmt::Write as _;
use std::path::Path;

/// Bibliotecas do executável; gerado por `tools/portatil/licencas.py`.
const ENGINE: &str = include_str!("../licencas/engine.txt");
const DOTNET: &str = include_str!("../licencas/dotnet.txt");
/// Licença da Evengia.
const EVENGIA: &str = include_str!("../../../LICENCA.md");
/// Endereço do código-fonte.
const CODIGO: &str = "https://github.com/evmach-os/evengia";
/// Commit desta compilação, dado por `tools/portatil.ps1`.
const COMMIT: Option<&str> = option_env!("EVENGIA_COMMIT");

/// Onde está o código-fonte da versão que acompanha o jogo.
fn codigo_fonte(commit: Option<&str>) -> String {
    match commit.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => format!("{CODIGO}/tree/{c}"),
        None => format!("{CODIGO} (versão {})", world::ENGINE_VERSION),
    }
}

/// Textos de licença numa pasta: (caminho relativo, conteúdo), em ordem.
fn textos_em(pasta: &Path) -> Result<Vec<(String, String)>, ErroExportar> {
    let mut v = Vec::new();
    if !pasta.is_dir() {
        return Ok(v);
    }
    let it = walkdir::WalkDir::new(pasta)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
    for e in it {
        let e = e.map_err(|e| io(pasta)(e.into()))?;
        let rel = e.path().strip_prefix(pasta).unwrap_or(e.path());
        let texto = rel
            .extension()
            .is_none_or(|x| ["txt", "md"].iter().any(|t| x.eq_ignore_ascii_case(t)));
        if e.file_type().is_file() && texto && e_licenca(&e.file_name().to_string_lossy()) {
            let b = std::fs::read(e.path()).map_err(io(e.path()))?;
            v.push((
                rel.to_string_lossy().replace('\\', "/"),
                String::from_utf8_lossy(&b)
                    .trim_start_matches('\u{feff}')
                    .replace("\r\n", "\n"),
            ));
        }
    }
    Ok(v)
}

/// O que entra no arquivo.
pub struct Fontes<'a> {
    /// Nome do jogo.
    pub nome: &'a str,
    /// Autor ou estúdio.
    pub empresa: &'a str,
    /// Pasta do projeto.
    pub projeto: &'a Path,
    /// `assets/` da engine.
    pub assets: &'a Path,
    /// Host C#, se vai junto.
    pub host: Option<&'a Path>,
    /// Origem dos assets do jogo.
    pub procedencia: &'a Procedencia,
}

/// Monta o texto.
pub fn montar(f: &Fontes<'_>) -> Result<String, ErroExportar> {
    let mut s = String::new();
    let titulo = |s: &mut String, t: &str| {
        let risco = "=".repeat(80);
        let _ = writeln!(s, "\n{risco}\n{t}\n{risco}\n");
    };
    let _ = writeln!(s, "{}", f.nome);
    if !f.empresa.is_empty() {
        let _ = writeln!(s, "{}", f.empresa);
    }
    let _ = writeln!(
        s,
        "\nFeito com Evengia {}\nCopyright (C) 2026 Evmach Tecnologia Ltda.\nCódigo-fonte da versão usada: {}\n\n\
         O motor deste jogo é a Evengia, sob a licença reproduzida abaixo. O conteúdo do jogo continua sob a \
         licença do autor dele.\n\n\
         Abaixo estão as licenças e os créditos do que vai junto com o jogo.",
        world::ENGINE_VERSION,
        codigo_fonte(COMMIT)
    );

    titulo(&mut s, "Assets do jogo");
    let mut algum = false;
    for (arquivo, o) in &f.procedencia.arquivos {
        if !f.projeto.join(arquivo).is_file() {
            continue;
        }
        algum = true;
        // o pedido e o custo são do autor: não aparecem para o jogador
        let mut linha = format!("- {arquivo}");
        let campos = [
            ("origem", o.origem.trim()),
            ("modelo", o.modelo.trim()),
            ("licença", o.licenca.trim()),
            ("restrição", o.restricao.trim()),
        ];
        for (nome, valor) in campos {
            if !valor.is_empty() {
                let _ = write!(linha, "; {nome}: {}", valor.replace(['\n', '\r'], " "));
            }
        }
        let _ = writeln!(s, "{linha}");
    }
    let do_projeto = textos_em(f.projeto)?;
    if !algum && do_projeto.is_empty() {
        let _ = writeln!(s, "Do autor do jogo.");
    }
    for (nome, texto) in do_projeto {
        titulo(&mut s, &format!("Assets do jogo: {nome}"));
        let _ = writeln!(s, "{}", texto.trim());
    }
    for (nome, texto) in textos_em(f.assets)? {
        titulo(&mut s, &format!("Assets da engine: {nome}"));
        let _ = writeln!(s, "{}", texto.trim());
    }
    if let Some(host) = f.host {
        titulo(&mut s, "Scripts C#");
        let _ = writeln!(s, "{}", DOTNET.trim());
        for (nome, texto) in textos_em(host)? {
            titulo(&mut s, &format!("Scripts C#: {nome}"));
            let _ = writeln!(s, "{}", texto.trim());
        }
    }
    titulo(&mut s, "Evengia");
    let _ = writeln!(s, "{}", EVENGIA.trim());
    titulo(&mut s, "Executável do jogo");
    let _ = writeln!(s, "{}", ENGINE.trim());
    Ok(s)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn codigo_fonte_aponta_para_a_versao_usada() {
        assert_eq!(
            codigo_fonte(Some("abc123")),
            format!("{CODIGO}/tree/abc123")
        );
        let sem = codigo_fonte(Some(" "));
        assert!(sem.contains(CODIGO) && sem.contains(world::ENGINE_VERSION));
    }
}
