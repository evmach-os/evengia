//! `evengia dist`: monta a instalação em `dist/evengia-<versão>/` — executáveis (`evengia`,
//! `evengia-mcp`, `evengia-editor`, `evengia-runtime`) e o host de scripts C# publicado em `bin/`,
//! a biblioteca padrão (`assets/materials`, `assets/rules`, `assets/audio`), os modelos de projeto
//! (`templates/`) e a documentação (`docs/`) — e mede o tamanho total (critério: < 5 GB).
//!
//! Com `--portatil`, monta o **portátil autocontido** em `dist/evengia-portatil-<versão>/` (e,
//! com `--zip`, `dist/evengia-portatil-<versão>.zip`) para rodar noutra máquina Windows sem nada
//! instalado: os executáveis (compilados com CRT estática — ver `tools/portatil.ps1`), o host de
//! scripts publicado autocontido (`--host`, com o .NET e o Roslyn), `assets/` inteiro, `templates/`
//! (com os modelos de jogo de `templates/jogos/`), `exemplos/` (sem as pastas `.evengia/` de
//! cache), `docs/`, os atalhos `.cmd` e o `LEIA-ME-PORTATIL.md` de `tools/portatil/raiz/`. O add-on
//! do Blender (`tools/evengia-blender/`, GPL, processo separado) vai como pasta à parte, com a
//! licença dele. Um conteúdo opcional que o repositório ainda não tem vira aviso. Confere as DLLs importadas pelos executáveis
//! nativos de `bin/` (o equivalente ao `dumpbin /dependents`): VCRUNTIME/MSVCP fazem o portátil
//! falhar.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::Context as _;
use clap::Args;
use serde_json::json;

use super::{bytes_legiveis, gravar_json, tamanho};

/// Limite do critério de instalação.
const LIMITE: u64 = 5 * 1000 * 1000 * 1000;

/// Executáveis da instalação.
const EXECUTAVEIS: &[&str] = &[
    "evengia",
    "evengia-mcp",
    "evengia-editor",
    "evengia-runtime",
];

/// `evengia dist`.
#[derive(Debug, Clone, Args)]
pub struct ArgsDist {
    /// Pasta de saída (a instalação fica em `<saida>/evengia-<versão>/`).
    #[arg(long, default_value = "dist")]
    pub saida: PathBuf,
    /// Pasta(s) com os executáveis release, procuradas em ordem (pode repetir; padrão:
    /// `$CARGO_TARGET_DIR/release` ou `target/release`).
    #[arg(long)]
    pub bins: Vec<PathBuf>,
    /// Compila antes: `cargo build --release -p cli -p editor -p runtime` e `dotnet publish` do host.
    #[arg(long)]
    pub compilar: bool,
    /// Raiz do repositório (padrão: procura o workspace a partir da pasta atual).
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// Monta o portátil autocontido (`evengia-portatil-<versão>/`: tudo o que a outra máquina
    /// precisa, atalhos e o LEIA-ME-PORTATIL.md).
    #[arg(long)]
    pub portatil: bool,
    /// Pasta do host de scripts já publicado (`dotnet publish ... --self-contained`), copiada
    /// para `bin/` (padrão: a saída de build do repositório).
    #[arg(long, value_name = "PASTA")]
    pub host: Option<PathBuf>,
    /// Avisos de licença das bibliotecas (`tools/portatil/licencas.py --estudio`), copiados para a raiz
    /// do portátil como `LICENCAS-TERCEIROS.txt`.
    #[arg(long, value_name = "ARQUIVO")]
    pub licencas: Option<PathBuf>,
    /// Gera também o `.zip` da pasta montada, ao lado dela.
    #[arg(long)]
    pub zip: bool,
}

fn achar_repo(informado: Option<PathBuf>) -> anyhow::Result<PathBuf> {
    if let Some(r) = informado {
        return Ok(r);
    }
    let atual = std::env::current_dir()?;
    for p in atual.ancestors() {
        let toml = p.join("Cargo.toml");
        if p.join("crates").is_dir()
            && std::fs::read_to_string(&toml).is_ok_and(|t| t.contains("[workspace]"))
        {
            return Ok(p.to_path_buf());
        }
    }
    anyhow::bail!("raiz do repositório da Evengia não encontrada; use --repo")
}

fn copiar(origem: &Path, destino: &Path) -> anyhow::Result<u64> {
    let mut n = 0;
    for e in walkdir::WalkDir::new(origem).follow_links(false) {
        let e = e?;
        let rel = e.path().strip_prefix(origem)?;
        let alvo = destino.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&alvo)?;
        } else if e.file_type().is_file() {
            if let Some(p) = alvo.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(e.path(), &alvo)
                .with_context(|| format!("copiar {}", e.path().display()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// Copia uma pasta pulando as pastas com estes nomes (caches de projeto, saídas de build).
fn copiar_sem(origem: &Path, destino: &Path, pular: &[&str]) -> anyhow::Result<u64> {
    let mut n = 0;
    let it = walkdir::WalkDir::new(origem)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            !(e.file_type().is_dir()
                && e.file_name()
                    .to_str()
                    .is_some_and(|nome| pular.contains(&nome)))
        });
    for e in it {
        let e = e?;
        let rel = e.path().strip_prefix(origem)?;
        let alvo = destino.join(rel);
        if e.file_type().is_dir() {
            std::fs::create_dir_all(&alvo)?;
        } else if e.file_type().is_file() {
            if let Some(p) = alvo.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(e.path(), &alvo)
                .with_context(|| format!("copiar {}", e.path().display()))?;
            n += 1;
        }
    }
    Ok(n)
}

/// DLLs importadas por um executável ou DLL nativo do Windows, como o `dumpbin /dependents`.
/// `None` se o arquivo não for PE (um assembly .NET volta só com `mscoree.dll`).
pub fn importacoes_pe(caminho: &Path) -> anyhow::Result<Option<Vec<String>>> {
    let b = std::fs::read(caminho).with_context(|| format!("ler {}", caminho.display()))?;
    Ok(exportar::pe::importacoes(&b))
}

/// Add-on do Blender: pasta à parte, que só entra com a licença dele.
const ADDON_BLENDER: &str = "tools/evengia-blender";

/// Conteúdo da versão 2 que uma cópia do repositório pode ainda não ter.
fn avisos_do_repo(repo: &Path) -> Vec<String> {
    let mut v = Vec::new();
    let jogos = repo.join("templates/jogos");
    let modelos = std::fs::read_dir(&jogos)
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().join(world::project::MANIFEST_FILE).is_file())
                .count()
        })
        .unwrap_or(0);
    if modelos == 0 {
        v.push("sem modelos de jogo: templates/jogos ainda não existe ou está vazia".into());
    }
    let addon = repo.join(ADDON_BLENDER);
    if !addon.join("LICENSE").is_file() {
        v.push(format!(
            "sem o add-on do Blender: {ADDON_BLENDER} não existe ou está sem o LICENSE"
        ));
    } else if !addon.join("iniciar.py").is_file() {
        v.push(format!(
            "o add-on do Blender está incompleto: falta {ADDON_BLENDER}/iniciar.py"
        ));
    }
    v
}

/// Confere as DLLs dos executáveis e DLLs nativos de `bin/`. Devolve o relatório e os
/// arquivos que dependem do redistribuível do Visual C++.
fn conferir_dependencias(bin: &Path) -> anyhow::Result<(serde_json::Value, Vec<String>)> {
    let mut itens = Vec::new();
    let mut ruins = Vec::new();
    let mut arquivos: Vec<PathBuf> = std::fs::read_dir(bin)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("exe") || x.eq_ignore_ascii_case("dll"))
        })
        .collect();
    arquivos.sort();
    for p in arquivos {
        let Some(dlls) = importacoes_pe(&p)? else {
            continue;
        };
        // assemblies .NET (só mscoree) não interessam
        if dlls.len() == 1 && dlls[0].eq_ignore_ascii_case("mscoree.dll") {
            continue;
        }
        let nome = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let vc: Vec<&String> = dlls.iter().filter(|d| exportar::pe::dll_do_vc(d)).collect();
        if !vc.is_empty() {
            ruins.push(format!(
                "{nome}: {}",
                vc.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        itens.push(json!({ "arquivo": nome, "dlls": dlls }));
    }
    Ok((json!(itens), ruins))
}

/// Compacta a pasta num `.zip` (a pasta vira a raiz do zip).
fn compactar(pasta: &Path, zip: &Path) -> anyhow::Result<u64> {
    use std::io::Write as _;
    let raiz = pasta
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "evengia".into());
    let arquivo = std::fs::File::create(zip).with_context(|| format!("criar {}", zip.display()))?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(arquivo));
    let opcoes = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut n = 0;
    for e in walkdir::WalkDir::new(pasta).sort_by_file_name() {
        let e = e?;
        let rel = e.path().strip_prefix(pasta)?;
        if rel.as_os_str().is_empty() {
            continue;
        }
        let nome = format!(
            "{raiz}/{}",
            rel.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        );
        if e.file_type().is_dir() {
            z.add_directory(nome, opcoes)?;
        } else if e.file_type().is_file() {
            z.start_file(nome, opcoes)?;
            let dados = std::fs::read(e.path())?;
            z.write_all(&dados)?;
            n += 1;
        }
    }
    z.finish()?.flush()?;
    Ok(n)
}

fn rodar(cmd: &mut Command, nome: &str) -> anyhow::Result<()> {
    println!("$ {nome}");
    let st = cmd.status().with_context(|| format!("executar {nome}"))?;
    if !st.success() {
        anyhow::bail!("{nome} falhou ({st})");
    }
    Ok(())
}

/// Saída de build do host de scripts mais recente.
fn host_compilado(repo: &Path) -> Option<PathBuf> {
    let base = repo.join("scripting/src/Evengia.ScriptHost/bin");
    let candidatos = [
        base.join("Release/net10.0/publish"),
        base.join("Release/net10.0"),
        base.join("Debug/net10.0"),
    ];
    candidatos.into_iter().find(|p| {
        p.join("evengia-scripthost.dll").is_file() || p.join("evengia-scripthost.exe").is_file()
    })
}

/// Pastas de cache e saídas de build que não vão para o portátil.
const PULAR: &[&str] = &[
    ".evengia",
    "target",
    "bin",
    "obj",
    "prints",
    ".git",
    "__pycache__",
];

/// Monta a instalação (ou o portátil, com `--portatil`).
pub fn executar(a: ArgsDist) -> anyhow::Result<ExitCode> {
    let repo = achar_repo(a.repo.clone())?;
    let versao = env!("CARGO_PKG_VERSION");
    let alvo_cargo = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("target"));
    let bins = if a.bins.is_empty() {
        vec![alvo_cargo.join("release")]
    } else {
        a.bins.clone()
    };
    let publicado = std::env::temp_dir().join(format!("evengia-scripthost-{}", std::process::id()));
    if a.compilar {
        rodar(
            Command::new("cargo").current_dir(&repo).args([
                "build",
                "--release",
                "-p",
                "cli",
                "-p",
                "editor",
                "-p",
                "runtime",
            ]),
            "cargo build --release -p cli -p editor -p runtime",
        )?;
        let mut publicar = Command::new("dotnet");
        publicar.current_dir(&repo).args([
            "publish",
            "scripting/src/Evengia.ScriptHost",
            "-c",
            "Release",
        ]);
        if a.portatil {
            publicar.args(["-r", "win-x64", "--self-contained", "true"]);
        }
        publicar.arg("-o").arg(&publicado);
        rodar(
            &mut publicar,
            "dotnet publish scripting/src/Evengia.ScriptHost -c Release",
        )?;
    }
    let nome_pasta = if a.portatil {
        format!("evengia-portatil-{versao}")
    } else {
        format!("evengia-{versao}")
    };
    let destino = a.saida.join(&nome_pasta);
    if destino.join(pastas::PASTA_PORTATIL).exists() {
        anyhow::bail!(
            "{} tem dados do usuário ({}): escolha outra --saida ou guarde essa pasta antes",
            destino.display(),
            pastas::PASTA_PORTATIL
        );
    }
    if destino.exists() {
        std::fs::remove_dir_all(&destino)
            .with_context(|| format!("limpar {}", destino.display()))?;
    }
    let pasta_bin = destino.join("bin");
    std::fs::create_dir_all(&pasta_bin)?;

    let ext = if cfg!(windows) { ".exe" } else { "" };
    let mut faltando = Vec::new();
    for nome in EXECUTAVEIS {
        let arquivo = format!("{nome}{ext}");
        match bins.iter().map(|b| b.join(&arquivo)).find(|p| p.is_file()) {
            Some(origem) => {
                std::fs::copy(&origem, pasta_bin.join(&arquivo))?;
            }
            None => faltando.push(arquivo),
        }
    }
    let runtime = pasta_bin.join(format!("evengia-runtime{ext}"));
    if a.portatil && runtime.is_file() {
        // o jogo exportado sai deste runtime
        let perfil = exportar::perfil_do_runtime(&runtime)?;
        if perfil != exportar::PerfilRuntime::Lancamento {
            faltando.push(format!("runtime de lançamento (este é: {perfil:?})"));
        }
    }
    let origem_host = match (&a.host, a.compilar) {
        (Some(h), _) => Some(h.clone()),
        (None, true) => Some(publicado.clone()),
        (None, false) => host_compilado(&repo),
    };
    let host = match &origem_host {
        Some(p) if p.is_dir() => {
            let n = copiar(p, &pasta_bin)?;
            Some((p.clone(), n))
        }
        _ => {
            faltando
                .push("evengia-scripthost (compile scripting/ ou use --compilar/--host)".into());
            None
        }
    };
    let pastas: &[&str] = if a.portatil {
        &["assets", "templates", "exemplos", "docs"]
    } else {
        &[
            "assets/materials",
            "assets/rules",
            "assets/audio",
            "templates",
            "docs",
        ]
    };
    let mut copiados = Vec::new();
    for rel in pastas {
        let origem = repo.join(rel);
        if origem.is_dir() {
            let n = copiar_sem(&origem, &destino.join(rel), PULAR)?;
            copiados
                .push(json!({ "pasta": rel, "arquivos": n, "bytes": tamanho(&destino.join(rel)) }));
        } else {
            faltando.push(rel.to_string());
        }
    }
    let avisos = avisos_do_repo(&repo);
    let addon = repo.join(ADDON_BLENDER);
    // GPL: sem o texto da licença junto, não é distribuído
    if addon.join("LICENSE").is_file() {
        let alvo = destino.join(ADDON_BLENDER);
        let n = copiar_sem(&addon, &alvo, &["__pycache__", ".git", "testes"])?;
        copiados.push(json!({ "pasta": ADDON_BLENDER, "arquivos": n, "bytes": tamanho(&alvo) }));
    }
    // a licença da engine acompanha toda cópia dela
    for nome in ["LICENSE", "LICENCA.md"] {
        let origem = repo.join(nome);
        if origem.is_file() {
            std::fs::copy(&origem, destino.join(nome))?;
        } else {
            faltando.push(nome.into());
        }
    }
    match &a.licencas {
        Some(l) => {
            std::fs::copy(l, destino.join("LICENCAS-TERCEIROS.txt"))
                .with_context(|| format!("copiar {}", l.display()))?;
        }
        None if a.portatil => faltando.push("LICENCAS-TERCEIROS.txt (use --licencas)".into()),
        None => {}
    }
    if a.portatil {
        // os dados ficam na pasta dele: não toca nos da versão instalada
        std::fs::write(destino.join(pastas::ARQUIVO_PORTATIL), "")?;
        // atalhos `.cmd` e o LEIA-ME-PORTATIL.md (com a versão)
        let raiz = repo.join("tools/portatil/raiz");
        let mut n = 0;
        for e in std::fs::read_dir(&raiz).with_context(|| format!("ler {}", raiz.display()))? {
            let e = e?;
            if !e.file_type()?.is_file() {
                continue;
            }
            let alvo = destino.join(e.file_name());
            let texto = std::fs::read(e.path())?;
            match String::from_utf8(texto) {
                Ok(t) => std::fs::write(&alvo, t.replace("{versao}", versao))?,
                Err(b) => std::fs::write(&alvo, b.into_bytes())?,
            }
            n += 1;
        }
        copiados.push(json!({ "pasta": "tools/portatil/raiz", "arquivos": n }));
    } else {
        std::fs::write(
            destino.join("LEIAME.txt"),
            format!(
                "Evengia {versao}\n\n\
                 bin/evengia            projeto novo, validar, rodar em headless, empacotar, exportar, playtest, bench, eras, mundo, servidor, mcp\n\
                 bin/evengia-mcp        servidor MCP do Claude Code (registrado no .mcp.json dos projetos)\n\
                 bin/evengia-editor     editor\n\
                 bin/evengia-runtime    jogo sem editor\n\
                 bin/evengia-scripthost host de scripts C# (Roslyn, recarga a quente; precisa do .NET 10)\n\n\
                 Ponha bin/ no PATH e crie um projeto: evengia novo meu_projeto\n"
            ),
        )?;
    }
    if publicado.exists() {
        let _ = std::fs::remove_dir_all(&publicado);
    }

    // DLLs dos executáveis nativos (o redistribuível do Visual C++ não pode aparecer)
    let (dependencias, com_vc) = if cfg!(windows) {
        conferir_dependencias(&pasta_bin)?
    } else {
        (json!([]), Vec::new())
    };

    let total = tamanho(&destino);
    let por_pasta: Vec<_> = ["bin", "assets", "templates", "exemplos", "docs", "tools"]
        .iter()
        .filter(|p| destino.join(p).is_dir())
        .map(|p| json!({ "pasta": p, "bytes": tamanho(&destino.join(p)) }))
        .collect();
    let ok = total < LIMITE && (!a.portatil || (com_vc.is_empty() && faltando.is_empty()));
    let mut relatorio = json!({
        "versao": versao,
        // de onde saiu: o commit que o tools/portatil.ps1 pôs nos executáveis
        "commit": option_env!("EVENGIA_COMMIT"),
        "portatil": a.portatil,
        "destino": destino.display().to_string(),
        "total_bytes": total,
        "total": bytes_legiveis(total),
        "limite_bytes": LIMITE,
        "abaixo_do_limite": total < LIMITE,
        "por_pasta": por_pasta,
        "copiados": copiados,
        "host_de_scripts": host.as_ref().map(|(p, n)| json!({ "origem": p.display().to_string(), "arquivos": n })),
        "dependencias": dependencias,
        "dependem_do_vc_redist": com_vc,
        "faltando": faltando,
        "avisos": avisos,
    });
    gravar_json(&destino.join("instalacao.json"), &relatorio)?;
    println!(
        "{} em {}",
        if a.portatil {
            "Portátil"
        } else {
            "Instalação"
        },
        destino.display()
    );
    for p in relatorio["por_pasta"].as_array().into_iter().flatten() {
        println!(
            "  {:<10} {}",
            p["pasta"].as_str().unwrap_or(""),
            bytes_legiveis(p["bytes"].as_u64().unwrap_or(0))
        );
    }
    println!(
        "Total: {} — critério < 5 GB: {}",
        bytes_legiveis(total),
        if total < LIMITE { "ok" } else { "NÃO" }
    );
    for d in relatorio["dependencias"].as_array().into_iter().flatten() {
        let nome = d["arquivo"].as_str().unwrap_or("");
        if EXECUTAVEIS.iter().any(|e| nome == format!("{e}{ext}")) {
            let dlls: Vec<&str> = d["dlls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str())
                .collect();
            println!("  {nome}: {}", dlls.join(", "));
        }
    }
    if com_vc.is_empty() {
        println!(
            "Dependências: nenhum executável nativo de bin/ precisa do redistribuível do Visual C++"
        );
    }
    for f in &com_vc {
        println!("PRECISA DO VC++ REDIST: {f}");
    }
    for f in &faltando {
        println!("faltando: {f}");
    }
    for x in &avisos {
        println!("aviso: {x}");
    }
    if a.zip {
        let zip = a.saida.join(format!("{nome_pasta}.zip"));
        let n = compactar(&destino, &zip)?;
        let bytes = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
        println!(
            "Zip: {} ({n} arquivos, {})",
            zip.display(),
            bytes_legiveis(bytes)
        );
        relatorio["zip"] =
            json!({ "arquivo": zip.display().to_string(), "bytes": bytes, "arquivos": n });
        gravar_json(&destino.join("instalacao.json"), &relatorio)?;
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn conteudo_que_ainda_nao_existe_vira_aviso() {
        let p = std::env::temp_dir().join(format!("evengia-dist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        assert_eq!(avisos_do_repo(&p).len(), 2);
        let jogo = p.join("templates/jogos/corrida");
        std::fs::create_dir_all(&jogo).unwrap();
        std::fs::write(jogo.join(world::project::MANIFEST_FILE), "()").unwrap();
        let addon = p.join(ADDON_BLENDER);
        std::fs::create_dir_all(&addon).unwrap();
        std::fs::write(addon.join("LICENSE"), "GPL").unwrap();
        assert_eq!(avisos_do_repo(&p).len(), 1, "falta o iniciar.py");
        std::fs::write(addon.join("iniciar.py"), "").unwrap();
        assert!(avisos_do_repo(&p).is_empty());
        let _ = std::fs::remove_dir_all(&p);
    }
}
