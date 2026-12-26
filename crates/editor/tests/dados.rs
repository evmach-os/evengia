//! Com `EVENGIA_DADOS`, o editor não cria nada em `%APPDATA%` nem em `%LOCALAPPDATA%` (perfil falso do
//! Windows; o do usuário não é tocado).

use std::process::{Command, Stdio};

#[path = "../../pastas/tests/apoio/perfil.rs"]
mod perfil;

#[test]
fn editor_guarda_tudo_na_pasta_pedida() {
    let p = perfil::Perfil::novo("editor");
    let raiz = p.raiz.display().to_string().replace('\\', "/");
    // criar e abrir um projeto grava os recentes e o anúncio para o MCP
    std::fs::write(
        p.raiz.join("roteiro.ron"),
        format!(
            r#"(saida: Some("{raiz}/prints"), passos: [CriarProjeto(pasta: "{raiz}/projeto", nome: "Dados"), Esperar(60), Sair])"#
        ),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-editor"));
    c.arg("--roteiro")
        .arg(p.raiz.join("roteiro.ron"))
        .args(["--sem-scripts", "--sem-assistente", "--porta-mcp", "0"])
        .stdin(Stdio::null());
    let log = p.rodar(&mut c);
    assert!(log.contains("(de EVENGIA_DADOS)"), "{log}");
    assert!(p.dados.join("editor.ron").is_file(), "{log}");
    p.conferir();
}
