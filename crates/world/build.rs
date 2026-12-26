//! Embute o modelo de projeto (`templates/projeto/`) no binário: gera a lista de arquivos a
//! cada build, para que arquivos novos do modelo (prefabs, telas de UI, imagens) entrem
//! sozinhos em `Project::create`, sem lista mantida à mão.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Extensões tratadas como texto (passam pela troca de `{{nome}}` e `{{versao_engine}}`).
const TEXTO: &[&str] = &[
    "ron",
    "md",
    "json",
    "txt",
    "cs",
    "csproj",
    "toml",
    "gitignore",
    "mhm",
    "osim",
    "xml",
    "py",
];

fn eh_texto(p: &Path) -> bool {
    let nome = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if nome.starts_with('.') && !nome[1..].contains('.') {
        // `.gitignore`, `.mcp.json` tem ponto no meio → cai na extensão abaixo.
        return TEXTO.contains(&&nome[1..]);
    }
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| TEXTO.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn coletar(raiz: &Path, dir: &Path, saida: &mut Vec<PathBuf>) {
    let Ok(entradas) = fs::read_dir(dir) else {
        return;
    };
    let mut lista: Vec<PathBuf> = entradas.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    lista.sort();
    for p in lista {
        let nome = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if p.is_dir() {
            if matches!(nome, ".evengia" | "bin" | "obj" | ".vs") {
                continue;
            }
            coletar(raiz, &p, saida);
        } else if nome != ".gitkeep" {
            saida.push(p.strip_prefix(raiz).unwrap_or(&p).to_path_buf());
        }
    }
}

fn main() {
    let manifesto = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // Sem `canonicalize`: no Windows ele devolve caminhos `\\?\...`, desnecessários aqui.
    let raiz = manifesto
        .join("..")
        .join("..")
        .join("templates")
        .join("projeto");
    println!("cargo:rerun-if-changed={}", raiz.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut arquivos = Vec::new();
    coletar(&raiz, &raiz, &mut arquivos);
    for a in &arquivos {
        // Cada arquivo e cada pasta: mudança de conteúdo ou arquivo novo refaz a lista.
        println!("cargo:rerun-if-changed={}", raiz.join(a).display());
        if let Some(pai) = raiz.join(a).parent() {
            println!("cargo:rerun-if-changed={}", pai.display());
        }
    }

    let saida = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("modelo_projeto.rs");
    let mut f = fs::File::create(&saida).expect("criar modelo_projeto.rs");
    let rel = |a: &Path| a.to_string_lossy().replace('\\', "/");
    writeln!(
        f,
        "/// Arquivos de texto do modelo: (caminho relativo, conteúdo). Gerado pelo build.rs."
    )
    .unwrap();
    writeln!(f, "pub const TEMPLATE_FILES: &[(&str, &str)] = &[").unwrap();
    for a in arquivos.iter().filter(|a| eh_texto(a)) {
        writeln!(
            f,
            "    ({:?}, include_str!({:?})),",
            rel(a),
            raiz.join(a).display().to_string()
        )
        .unwrap();
    }
    writeln!(f, "];").unwrap();
    writeln!(
        f,
        "/// Arquivos binários do modelo (imagens, glb, áudio): (caminho relativo, bytes). Gerado pelo build.rs."
    )
    .unwrap();
    writeln!(f, "pub const TEMPLATE_BINARY_FILES: &[(&str, &[u8])] = &[").unwrap();
    for a in arquivos.iter().filter(|a| !eh_texto(a)) {
        writeln!(
            f,
            "    ({:?}, include_bytes!({:?})),",
            rel(a),
            raiz.join(a).display().to_string()
        )
        .unwrap();
    }
    writeln!(f, "];").unwrap();
}
