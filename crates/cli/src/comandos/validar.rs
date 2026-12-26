//! `evengia validar` (apelido `validate`): esquema de todos os RON (projetos, pastas ou
//! arquivos) e, com `--scripts`, os scripts C#. Diagnósticos `arquivo:linha:coluna`; sai com 1
//! se houver erro (usado pela CI: `cargo run -p cli -- validate assets examples`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use mcp::validacao::{validar, validar_scripts};

/// `evengia validar`.
#[derive(Debug, Clone, Args)]
pub struct ArgsValidar {
    /// Projetos, pastas ou arquivos (padrão: a pasta atual).
    pub caminhos: Vec<PathBuf>,
    /// Também compila os scripts C# dos projetos (`evengia-scripthost --check`).
    #[arg(long)]
    pub scripts: bool,
    /// Saída em JSON.
    #[arg(long)]
    pub json: bool,
    /// Avisos também fazem sair com erro.
    #[arg(long)]
    pub estrito: bool,
}

/// Valida e imprime.
pub fn executar(a: ArgsValidar) -> anyhow::Result<ExitCode> {
    let caminhos = if a.caminhos.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        a.caminhos.clone()
    };
    let base = std::env::current_dir()?;
    let mut rel = validar(&caminhos, &base);
    let mut problemas_scripts = Vec::new();
    if a.scripts {
        for c in &caminhos {
            let mut projetos = Vec::new();
            if c.join(world::project::MANIFEST_FILE).is_file() {
                projetos.push(c.clone());
            } else if c.is_dir() {
                for e in walkdir::WalkDir::new(c).max_depth(3).into_iter().flatten() {
                    if e.file_type().is_dir()
                        && e.path().join(world::project::MANIFEST_FILE).is_file()
                    {
                        projetos.push(e.path().to_path_buf());
                    }
                }
            }
            for p in projetos {
                match validar_scripts(&p) {
                    Ok(s) => {
                        let prefixo = p
                            .strip_prefix(&base)
                            .unwrap_or(&p)
                            .to_string_lossy()
                            .replace('\\', "/");
                        for mut d in s.diagnosticos {
                            if !prefixo.is_empty() && prefixo != "." {
                                d.arquivo = format!("{prefixo}/{}", d.arquivo);
                            }
                            rel.diagnosticos.push(d);
                        }
                    }
                    Err(e) => problemas_scripts.push(format!("{}: {e}", p.display())),
                }
            }
        }
    }
    let erros = rel.erros();
    let avisos = rel.avisos();
    if a.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "ok": erros == 0,
                "erros": erros,
                "avisos": avisos,
                "arquivos": rel.arquivos,
                "projetos": rel.projetos,
                "diagnosticos": rel.diagnosticos,
                "ignorados": rel.ignorados,
                "scripts_nao_verificados": problemas_scripts,
            }))?
        );
    } else {
        for d in &rel.diagnosticos {
            println!("{d}");
        }
        for p in &problemas_scripts {
            println!("aviso: scripts não verificados: {p}");
        }
        println!("{}", rel.resumo());
    }
    let falhou = erros > 0 || (a.estrito && avisos > 0);
    Ok(if falhou {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
