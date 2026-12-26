//! Com as portas da API e do MCP ocupadas (outro Studio, um jogo aberto), o Studio usa portas livres e os
//! scripts do jogo rodam no Play.

use std::net::TcpListener;
use std::process::{Command, Stdio};

// dividido com os testes de `pastas`; aqui só se usa parte dele
#[allow(dead_code)]
#[path = "../../pastas/tests/apoio/perfil.rs"]
mod perfil;

const MANIFESTO: &str = r#"(
    version: 1,
    nome: "Portas",
    versao_engine: "0.1.0",
    formatos: (cena: 2, material: 1, snapshot: 1, replay: 2, ui: 1, corpo: 1, pacote: 1),
    cena_inicial: "cenas/inicial.scene.ron",
)
"#;
const CENA: &str = r#"(version: 2, nome: "Portas", dim: D3, seed: 1, entidades: [])"#;

/// Abre o Studio com as duas portas dadas, joga um pouco e devolve o log.
fn jogar(nome: &str, arquivo: &str, script: &str, api: u16, mcp: u16) -> String {
    let p = perfil::Perfil::novo(nome);
    let projeto = p.raiz.join("projeto");
    for d in ["cenas", "scripts"] {
        std::fs::create_dir_all(projeto.join(d)).unwrap();
    }
    std::fs::write(projeto.join("projeto.evengia.ron"), MANIFESTO).unwrap();
    std::fs::write(projeto.join("cenas/inicial.scene.ron"), CENA).unwrap();
    std::fs::write(projeto.join("scripts").join(arquivo), script).unwrap();
    let raiz = p.raiz.display().to_string().replace('\\', "/");
    std::fs::write(
        p.raiz.join("roteiro.ron"),
        format!(
            r#"(saida: Some("{raiz}/prints"), passos: [AbrirProjeto(pasta: "{raiz}/projeto"), Esperar(30), Jogar, EsperarSegundos(4.0), PararJogo, Sair])"#
        ),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-editor"));
    c.arg("--roteiro")
        .arg(p.raiz.join("roteiro.ron"))
        .args(["--sem-assistente", "--porta-mcp", &mcp.to_string()])
        .env("EVENGIA_API", format!("tcp://127.0.0.1:{api}"))
        .stdin(Stdio::null());
    p.rodar(&mut c)
}

fn ocupar() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    (l, p)
}

#[test]
fn porta_ocupada_nao_desliga_os_scripts() {
    let (_api, api) = ocupar();
    let (_mcp, mcp) = ocupar();
    for (nome, arquivo, script) in [
        (
            "portas-lua",
            "sinal.lua",
            "local s = {}\nfunction s.onStart(ctx) ctx.log.info(\"SCRIPT RODOU\") end\nreturn s\n",
        ),
        (
            "portas-ts",
            "sinal.ts",
            "export default { onStart(ctx) { ctx.log.info(\"SCRIPT RODOU\"); } } satisfies Script;\n",
        ),
    ] {
        let log = jogar(nome, arquivo, script, api, mcp);
        assert!(log.contains("SCRIPT RODOU"), "{arquivo}:\n{log}");
        // a API e o MCP subiram, noutras portas
        assert!(log.contains("tentando uma porta livre"), "{log}");
        assert!(log.contains("MCP do editor em http://127.0.0.1:"), "{log}");
        assert!(
            !log.contains(&format!("MCP do editor em http://127.0.0.1:{mcp}/")),
            "{log}"
        );
        assert!(!log.contains("API gRPC não subiu"), "{log}");
    }
}
