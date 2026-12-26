//! Scripts C# do jogo: compilação pelo host (`--compilar`/`--saida`) e cópia do host.

use crate::autor::Autor;
use crate::instalacao::{autocontido, nome_do_runtime, tem_host};
use crate::{ErroExportar, SCRIPTS_COMPILADOS, cancelada, copiar, io, pe};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// Maior espera pela compilação.
const PRAZO: Duration = Duration::from_secs(300);

/// O projeto tem fontes C# em `scripts/`.
pub fn tem_scripts(projeto: &Path) -> bool {
    walkdir::WalkDir::new(projeto.join("scripts"))
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.depth() == 0 || !(n == "bin" || n == "obj" || n.starts_with('.'))
        })
        .filter_map(Result::ok)
        .any(|e| {
            e.file_type().is_file()
                && e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("cs"))
        })
}

fn comando(host: &Path) -> Command {
    let exe = host.join("evengia-scripthost.exe");
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = if exe.is_file() {
        Command::new(exe)
    } else {
        let mut c = Command::new("dotnet");
        c.arg(host.join("evengia-scripthost.dll"));
        c
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Compila `<projeto>/scripts` em `<saida>/jogo.scripts.dll`, sem símbolos nem caminhos do autor.
pub fn compilar(
    host: &Path,
    projeto: &Path,
    saida: &Path,
    autor: &Autor,
    cancelar: &AtomicBool,
) -> Result<(), ErroExportar> {
    if !tem_host(host) {
        return Err(ErroExportar::Opcao(format!(
            "host de scripts não encontrado em {}",
            host.display()
        )));
    }
    let dll = saida.join(SCRIPTS_COMPILADOS);
    let mut c = comando(host);
    c.arg("--compilar")
        .arg(projeto.join("scripts"))
        .arg("--saida")
        .arg(&dll)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut filho = c.spawn().map_err(io(host))?;
    let ler = |s: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut s) = s {
                let _ = s.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).trim().to_string()
        })
    };
    let stdout = ler(filho.stdout.take().map(|s| Box::new(s) as _));
    let stderr = ler(filho.stderr.take().map(|s| Box::new(s) as _));
    let inicio = Instant::now();
    let estado = loop {
        match filho.try_wait() {
            Ok(Some(e)) => break e,
            Ok(None) if inicio.elapsed() < PRAZO && cancelada(cancelar).is_ok() => {
                std::thread::sleep(Duration::from_millis(50));
            }
            outro => {
                let _ = filho.kill();
                let _ = filho.wait();
                cancelada(cancelar)?;
                return Err(match outro {
                    Err(origem) => io(host)(origem),
                    Ok(_) => ErroExportar::Opcao(format!(
                        "a compilação dos scripts passou de {} s",
                        PRAZO.as_secs()
                    )),
                });
            }
        }
    };
    let texto = [stderr.join(), stdout.join()]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    match estado.code() {
        Some(0) if dll.is_file() => {}
        Some(1) => return Err(ErroExportar::Scripts(texto)),
        codigo => {
            return Err(ErroExportar::Opcao(format!(
                "o host de scripts não gerou {SCRIPTS_COMPILADOS} (código {codigo:?}; ele precisa \
                 aceitar --compilar): {texto}"
            )));
        }
    }
    let pdb = dll.with_extension("pdb");
    if pdb.is_file() {
        std::fs::remove_file(&pdb).map_err(io(&pdb))?;
    }
    let mut b = std::fs::read(&dll).map_err(io(&dll))?;
    if !pe::e_pe(&b) {
        return Err(ErroExportar::Executavel(format!(
            "{SCRIPTS_COMPILADOS} não é uma DLL"
        )));
    }
    if autor.cobrir(&mut b) > 0 {
        std::fs::write(&dll, b).map_err(io(&dll))?;
    }
    Ok(())
}

/// Arquivo com texto de licença, pelo nome.
pub(crate) fn e_licenca(nome: &str) -> bool {
    let n = nome.to_lowercase();
    [
        "licen",
        "copying",
        "notice",
        "third-party",
        "thirdparty",
        "ofl",
        "ufl",
        "credit",
    ]
    .iter()
    .any(|p| n.starts_with(p))
}

/// Arquivos do host, relativos à pasta dele. No portátil ele divide a pasta com o editor e o MCP:
/// aí vale só o que o `.deps.json` declara.
fn arquivos_do_host(host: &Path) -> Result<Vec<PathBuf>, ErroExportar> {
    let dividida = host.join(nome_do_runtime()).is_file();
    let declarados = if dividida {
        Some(declarados(host)?)
    } else {
        None
    };
    let mut v = Vec::new();
    for e in walkdir::WalkDir::new(host).sort_by_file_name() {
        let e = e.map_err(|e| io(host)(e.into()))?;
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e
            .path()
            .strip_prefix(host)
            .unwrap_or(e.path())
            .to_path_buf();
        let nome = e.file_name().to_string_lossy().to_lowercase();
        let entra = match &declarados {
            Some(d) => {
                d.contains(&rel.to_string_lossy().replace('\\', "/").to_lowercase())
                    || (rel.components().count() == 1 && e_licenca(&nome))
            }
            None => !(nome.ends_with(".pdb") || nome.ends_with(".xml")),
        };
        if entra {
            v.push(rel);
        }
    }
    Ok(v)
}

/// Caminhos (minúsculos, com `/`) que o `.deps.json` do host declara, mais os fixos dele.
fn declarados(host: &Path) -> Result<BTreeSet<String>, ErroExportar> {
    let deps = host.join("evengia-scripthost.deps.json");
    let texto = std::fs::read_to_string(&deps).map_err(io(&deps))?;
    let json: serde_json::Value = serde_json::from_str(&texto)
        .map_err(|e| ErroExportar::Opcao(format!("{}: {e}", deps.display())))?;
    let mut v: BTreeSet<String> = [
        "evengia-scripthost.exe",
        "evengia-scripthost.dll",
        "evengia-scripthost.deps.json",
        "evengia-scripthost.runtimeconfig.json",
        "hostfxr.dll",
        "hostpolicy.dll",
    ]
    .map(String::from)
    .into();
    let bibliotecas = json["targets"]
        .as_object()
        .into_iter()
        .flat_map(|t| t.values())
        .filter_map(|t| t.as_object())
        .flat_map(|t| t.values());
    for b in bibliotecas {
        let secao = |nome: &str| b[nome].as_object().into_iter().flatten();
        for (caminho, _) in secao("runtime").chain(secao("native")) {
            let nome = caminho.rsplit('/').next().unwrap_or(caminho);
            v.insert(nome.to_lowercase());
        }
        for (caminho, dados) in secao("resources") {
            let nome = caminho.rsplit('/').next().unwrap_or(caminho);
            let idioma = dados["locale"].as_str().unwrap_or_default();
            v.insert(format!("{idioma}/{nome}").to_lowercase());
        }
        for (caminho, _) in secao("runtimeTargets") {
            v.insert(caminho.to_lowercase());
        }
    }
    Ok(v)
}

/// Copia o host para `destino`. O executável dele vira programa de janela, para não abrir um
/// console sobre o jogo. Devolve os avisos.
pub fn copiar_host(
    host: &Path,
    destino: &Path,
    autor: &Autor,
    cancelar: &AtomicBool,
) -> Result<Vec<String>, ErroExportar> {
    for rel in arquivos_do_host(host)? {
        copiar(&host.join(&rel), &destino.join(&rel), cancelar)?;
    }
    for nome in [
        "evengia-scripthost.exe",
        "evengia-scripthost.dll",
        "Evengia.Sdk.dll",
        "Evengia.Protocol.dll",
    ] {
        let p = destino.join(nome);
        if !p.is_file() {
            continue;
        }
        let mut b = std::fs::read(&p).map_err(io(&p))?;
        let mudou = autor.cobrir(&mut b) > 0;
        let exe = nome.ends_with(".exe");
        if exe {
            pe::sem_console(&mut b)?;
        }
        if mudou || exe {
            std::fs::write(&p, b).map_err(io(&p))?;
        }
    }
    let mut avisos = Vec::new();
    if !autocontido(host) {
        avisos.push(
            "o host de scripts desta instalação não leva o .NET: o jogador vai precisar do .NET 10 \
             instalado (publique com `dotnet publish -r win-x64 --self-contained`)"
                .into(),
        );
    }
    Ok(avisos)
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::testes::Pasta;

    #[test]
    fn host_do_portatil_nao_leva_o_editor() {
        let p = Pasta::nova("host");
        for n in [
            nome_do_runtime(),
            "evengia-editor.exe",
            "evengia-mcp.exe",
            "evengia-scripthost.exe",
            "evengia-scripthost.dll",
            "coreclr.dll",
            "Google.Protobuf.dll",
            "pt-BR/Roslyn.resources.dll",
            "Evengia.Sdk.pdb",
            "LICENCA-DOTNET.txt",
        ] {
            p.escrever(n, b"x");
        }
        p.escrever(
            "evengia-scripthost.deps.json",
            br#"{"targets":{"net10.0/win-x64":{
                "a/1":{"runtime":{"lib/net8.0/Google.Protobuf.dll":{}},"native":{"coreclr.dll":{}}},
                "b/1":{"resources":{"lib/pt-BR/Roslyn.resources.dll":{"locale":"pt-BR"}}}}}}"#,
        );
        let v: Vec<String> = arquivos_do_host(p.caminho())
            .unwrap()
            .iter()
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .collect();
        for n in [
            "evengia-scripthost.exe",
            "coreclr.dll",
            "Google.Protobuf.dll",
            "LICENCA-DOTNET.txt",
        ] {
            assert!(v.iter().any(|x| x == n), "{n}: {v:?}");
        }
        assert!(v.iter().any(|x| x == "pt-BR/Roslyn.resources.dll"));
        assert!(
            !v.iter().any(|x| x.contains("editor") || x.contains("mcp")),
            "{v:?}"
        );
        assert!(
            !v.iter()
                .any(|x| x.contains("runtime.exe") || x.ends_with(".pdb"))
        );
    }

    #[test]
    fn so_conta_fontes_de_verdade() {
        let p = Pasta::nova("tem-scripts");
        assert!(!tem_scripts(p.caminho()));
        p.escrever("scripts/obj/Gerado.cs", b"x");
        assert!(!tem_scripts(p.caminho()));
        p.escrever("scripts/npc/Iara.cs", b"x");
        assert!(tem_scripts(p.caminho()));
    }
}
