//! Com `EVENGIA_DADOS`, o jogo não cria nada em `%APPDATA%` nem em `%LOCALAPPDATA%`. O perfil do Windows
//! do processo é falso, e tudo o que aparecer nele reprova: o do usuário não é tocado nem olhado.

use std::path::Path;
use std::process::{Command, Stdio};

#[path = "../../pastas/tests/apoio/perfil.rs"]
mod perfil;

const MANIFESTO: &str = r#"(
    version: 1,
    nome: "Dados",
    versao_engine: "0.1.0",
    formatos: (cena: 2, material: 1, snapshot: 1, replay: 2, ui: 1, corpo: 1, pacote: 1),
    cena_inicial: "cenas/inicial.scene.ron",
)
"#;
const CENA: &str = r#"(version: 2, nome: "Dados", dim: D3, seed: 1, entidades: [])"#;

fn projeto(pasta: &Path) {
    std::fs::create_dir_all(pasta.join("cenas")).unwrap();
    std::fs::write(pasta.join("projeto.evengia.ron"), MANIFESTO).unwrap();
    std::fs::write(pasta.join("cenas/inicial.scene.ron"), CENA).unwrap();
}

#[test]
fn jogo_guarda_tudo_na_pasta_pedida() {
    let p = perfil::Perfil::novo("jogo");
    projeto(&p.raiz.join("projeto"));
    let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-runtime"));
    c.arg("--projeto")
        .arg(p.raiz.join("projeto"))
        .args(["--janela", "480x270", "--sem-scripts", "--frames", "90"])
        .stdin(Stdio::null());
    let log = p.rodar(&mut c);
    assert!(log.contains("(de EVENGIA_DADOS)"), "{log}");
    assert!(p.dados.join("janela.ron").is_file(), "{log}");
    p.conferir();
}
