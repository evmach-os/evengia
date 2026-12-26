//! Onde estão as peças da engine que entram no jogo.

use crate::{ErroExportar, Instalacao};
use std::path::{Path, PathBuf};

/// Variável que aponta o host de scripts (a mesma da `api`).
const VAR_HOST: &str = "EVENGIA_SCRIPTHOST";

/// Nome do executável do runtime.
pub(crate) fn nome_do_runtime() -> &'static str {
    if cfg!(windows) {
        "evengia-runtime.exe"
    } else {
        "evengia-runtime"
    }
}

/// A pasta tem o host de scripts.
pub(crate) fn tem_host(pasta: &Path) -> bool {
    pasta.join("evengia-scripthost.exe").is_file() || pasta.join("evengia-scripthost.dll").is_file()
}

/// O host na pasta leva o .NET junto.
pub(crate) fn autocontido(pasta: &Path) -> bool {
    pasta.join("evengia-scripthost.exe").is_file()
        && (pasta.join("coreclr.dll").is_file() || pasta.join("hostfxr.dll").is_file())
}

/// Raízes do repositório a considerar em desenvolvimento.
fn raizes_de_desenvolvimento() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Ok(atual) = std::env::current_dir() {
        v.extend(atual.ancestors().map(Path::to_path_buf));
    }
    // só no build de desenvolvimento: o caminho não vai para os executáveis distribuídos
    #[cfg(debug_assertions)]
    v.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    v.retain(|p| p.join("crates/exportar").is_dir() && p.join("assets/materials").is_dir());
    v
}

impl Instalacao {
    /// Procura as peças ao lado do executável atual (layout do `evengia dist` e do portátil:
    /// `bin/` com os executáveis e o host, `assets/` acima) e, em desenvolvimento, no repositório.
    pub fn localizar() -> Result<Self, ErroExportar> {
        let exe = std::env::current_exe().map_err(|origem| ErroExportar::Io {
            caminho: "executável atual".into(),
            origem,
        })?;
        let acima: Vec<PathBuf> = exe
            .ancestors()
            .skip(1)
            .take(4)
            .map(Path::to_path_buf)
            .collect();
        let raizes = raizes_de_desenvolvimento();
        let host_manual = std::env::var_os(VAR_HOST)
            .map(PathBuf::from)
            .and_then(|p| p.parent().map(Path::to_path_buf));
        Self::procurar(&acima, &raizes, host_manual)
    }

    pub(crate) fn procurar(
        acima: &[PathBuf],
        raizes: &[PathBuf],
        host_manual: Option<PathBuf>,
    ) -> Result<Self, ErroExportar> {
        // a pasta do executável e a de cima (exemplos e testes do cargo ficam numa subpasta)
        let runtime = acima
            .iter()
            .take(2)
            .map(|p| p.join(nome_do_runtime()))
            .find(|p| p.is_file())
            .ok_or_else(|| {
                ErroExportar::Opcao(format!(
                    "{} não está ao lado do executável atual: use a instalação completa ou, em \
                     desenvolvimento, compile com `cargo build --release -p runtime`",
                    nome_do_runtime()
                ))
            })?;
        let assets = acima
            .iter()
            .chain(raizes)
            .map(|p| p.join("assets"))
            .find(|p| p.join("materials").is_dir())
            .ok_or_else(|| {
                ErroExportar::Opcao(
                    "pasta `assets` da engine não encontrada perto do executável".into(),
                )
            })?;
        let mut hosts: Vec<PathBuf> = host_manual.into_iter().collect();
        hosts.extend(acima.iter().take(2).cloned());
        for r in raizes {
            hosts.push(r.join("target/dist/scripthost"));
            let bin = r.join("scripting/src/Evengia.ScriptHost/bin");
            for perfil in ["Release", "Debug"] {
                let base = bin.join(perfil).join("net10.0");
                hosts.push(base.join("win-x64/publish"));
                hosts.push(base.join("publish"));
                hosts.push(base.join("win-x64"));
                hosts.push(base);
            }
        }
        // o autocontido vale mais que a ordem: o jogador não precisa instalar o .NET
        let host = hosts
            .iter()
            .find(|p| autocontido(p))
            .or_else(|| hosts.iter().find(|p| tem_host(p)))
            .cloned();
        Ok(Self {
            runtime,
            host,
            assets,
        })
    }
}
