//! O Visitante tem uma fonte só, `templates/projeto`; os exemplos guardam cópias para abrir sozinhos.

use exemplos_verif::{pasta_exemplos, raiz_repositorio};
use std::path::{Path, PathBuf};

/// Modelo, malha e texturas do Visitante, relativos a `assets/pessoas`.
fn arquivos(pasta: &Path) -> Vec<String> {
    let texto = std::fs::read_to_string(pasta.join("visitante.gltf")).expect("gltf");
    let g: serde_json::Value = serde_json::from_str(&texto).expect("json");
    let mut v = vec!["visitante.gltf".to_string()];
    for lista in ["buffers", "images"] {
        for x in g[lista].as_array().expect(lista) {
            v.push(x["uri"].as_str().expect("uri").to_string());
        }
    }
    v
}

#[test]
fn copias_do_visitante_sao_iguais_a_fonte() {
    let fonte = raiz_repositorio().join("templates/projeto/assets/pessoas");
    let copias: Vec<PathBuf> = std::fs::read_dir(pasta_exemplos())
        .expect("exemplos")
        .filter_map(Result::ok)
        .map(|e| e.path().join("assets/pessoas"))
        .filter(|p| p.join("visitante.gltf").is_file())
        .collect();
    assert!(!copias.is_empty(), "nenhum exemplo usa o Visitante");
    for c in &copias {
        for f in arquivos(&fonte) {
            let igual = std::fs::read(fonte.join(&f)).ok() == std::fs::read(c.join(&f)).ok();
            assert!(
                igual,
                "{} difere da fonte: rode templates/ferramentas/gente/distribuir.py",
                c.join(&f).display()
            );
        }
    }
}
