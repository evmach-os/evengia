//! A árvore do repositório de um programa que roda da pasta de compilação. O caminho não fica gravado no
//! executável: ele iria junto para a máquina dos outros, e um cache reaproveitado apontaria para outra árvore.

use std::path::{Path, PathBuf};

/// Arquivo que o cargo põe em toda pasta de compilação.
const MARCA_DO_CARGO: &str = "CACHEDIR.TAG";
/// Arquivo do `tools/checar.py` com a árvore a que a pasta de compilação pertence.
const DONA: &str = "dona.txt";

/// `p` é a raiz de uma árvore do repositório.
fn e_arvore(p: &Path) -> bool {
    p.join("Cargo.toml").is_file() && p.join("crates/pastas").is_dir()
}

/// A árvore do repositório em volta de `de`.
pub fn arvore_em_volta(de: &Path) -> Option<PathBuf> {
    de.ancestors().find(|p| e_arvore(p)).map(Path::to_path_buf)
}

/// Pasta de compilação em que o executável está. `None` = instalado, exportado ou copiado.
pub fn pasta_de_compilacao(exe: &Path) -> Option<PathBuf> {
    (exe.ancestors().skip(1))
        .find(|p| p.join(MARCA_DO_CARGO).is_file())
        .map(Path::to_path_buf)
}

/// A árvore de que o executável foi compilado, em desenvolvimento: a que contém a pasta de compilação ou, com
/// a pasta fora dela, a dona anotada; sem anotação, a da pasta atual.
fn arvore_de(exe: &Path, atual: Option<&Path>) -> Option<PathBuf> {
    let pasta = pasta_de_compilacao(exe)?;
    if let Some(a) = arvore_em_volta(&pasta) {
        return Some(a);
    }
    match std::fs::read_to_string(pasta.join(DONA)) {
        // a árvore anotada que sumiu não é trocada por outra
        Ok(t) => Some(PathBuf::from(t.trim())).filter(|p| e_arvore(p)),
        Err(_) => atual.and_then(arvore_em_volta),
    }
}

/// A árvore do repositório de que este programa foi compilado. `None` fora do desenvolvimento.
pub fn repositorio() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    arvore_de(&exe, std::env::current_dir().ok().as_deref())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn arvore(p: &Path) {
        std::fs::create_dir_all(p.join("crates/pastas")).unwrap();
        std::fs::write(p.join("Cargo.toml"), "").unwrap();
    }

    #[test]
    fn a_arvore_vem_da_pasta_de_compilacao() {
        let raiz = std::env::temp_dir().join(format!("evengia-arvore-{}", std::process::id()));
        let (a, b) = (raiz.join("a"), raiz.join("b"));
        arvore(&a);
        arvore(&b);
        let compilada = |alvo: &Path| {
            std::fs::create_dir_all(alvo.join("release/examples")).unwrap();
            std::fs::write(alvo.join(MARCA_DO_CARGO), "").unwrap();
            alvo.join("release/examples/x.exe")
        };
        // dentro da árvore
        let dentro = compilada(&a.join("target"));
        assert_eq!(arvore_de(&dentro, Some(&b)), Some(a.clone()));
        // fora dela: a dona anotada vale mais que a pasta atual
        let alvo = raiz.join("cache");
        let fora = compilada(&alvo);
        assert_eq!(arvore_de(&fora, Some(&b.join("crates"))), Some(b.clone()));
        std::fs::write(alvo.join(DONA), format!("{}\n", a.display())).unwrap();
        assert_eq!(arvore_de(&fora, Some(&b)), Some(a.clone()));
        std::fs::write(alvo.join(DONA), raiz.join("apagada").display().to_string()).unwrap();
        assert_eq!(arvore_de(&fora, Some(&b)), None);
        // instalado: não há árvore, nem com a pasta atual dentro de uma
        assert_eq!(arvore_de(&raiz.join("bin/x.exe"), Some(&a)), None);
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
