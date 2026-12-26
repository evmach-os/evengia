//! Os modelos de jogo tocados no viewport do editor: projeto criado do modelo, que abre na primeira fase, tecla W pelo
//! egui. O personagem tem de sair do lugar.

use std::path::Path;
use std::process::{Command, Stdio};

// dividido com os testes de `pastas`; aqui só se usa parte dele
#[allow(dead_code)]
#[path = "../../pastas/tests/apoio/perfil.rs"]
mod perfil;

#[test]
fn a_faixa_da_cena_do_menu_leva_a_primeira_fase() {
    let p = perfil::Perfil::novo("faixa-do-menu");
    let raiz = p.raiz.display().to_string().replace('\\', "/");
    std::fs::write(
        p.raiz.join("roteiro.ron"),
        format!(
            r#"(saida: Some("{raiz}/prints"), passos: [
                CriarProjeto(pasta: "{raiz}/projeto", nome: "Modelo", modelo: "acao-terceira-pessoa"),
                EsperarSegundos(2.0),
                AbrirCena("cenas/menu.scene.ron"),
                EsperarSegundos(2.0),
                Conferir(CenaAberta("cenas/menu.scene.ron")),
                ClicarPrimeiraFase,
                EsperarSegundos(2.0),
                Conferir(CenaAberta("cenas/fase1.scene.ron")),
                Sair,
            ])"#
        ),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-editor"));
    c.arg("--roteiro")
        .arg(p.raiz.join("roteiro.ron"))
        .args(["--sem-scripts", "--sem-assistente", "--porta-mcp", "0"])
        .stdin(Stdio::null());
    let log = p.rodar(&mut c);
    assert!(
        log.contains(r#"conferido CenaAberta("cenas/fase1.scene.ron")"#),
        "{log}"
    );
}

#[test]
fn w_move_o_personagem_de_todo_modelo_no_viewport() {
    let modelos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos");
    let mut n = 0;
    let mut falhas = Vec::new();
    let nomes = std::fs::read_dir(modelos)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap());
    // sem modelo, o projeto novo
    for modelo in nomes.chain([String::new()]) {
        let fase = match modelo.as_str() {
            "aventura-sobrevivencia" => "ilha",
            "corrida" => "pista1",
            "" => "inicial",
            _ => "fase1",
        };
        let p = perfil::Perfil::novo(&format!("viewport-{modelo}"));
        let raiz = p.raiz.display().to_string().replace('\\', "/");
        std::fs::write(
            p.raiz.join("roteiro.ron"),
            format!(
                r#"(saida: Some("{raiz}/prints"), passos: [
                    CriarProjeto(pasta: "{raiz}/projeto", nome: "Modelo", modelo: "{modelo}"),
                    Esperar(20),
                    Conferir(CenaAberta("cenas/{fase}.scene.ron")),
                    Jogar,
                    EsperarSegundos(8.0),
                    LembrarPosicaoViva("jogador"),
                    TeclasDoJogo(teclas: ["W"], quadros: 400),
                    EsperarSegundos(0.5),
                    Conferir(AndouDaLembrada(id: "jogador", metros: 1.0)),
                    Sair,
                ])"#
            ),
        )
        .unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-editor"));
        c.arg("--roteiro")
            .arg(p.raiz.join("roteiro.ron"))
            .args(["--sem-scripts", "--sem-assistente", "--porta-mcp", "0"])
            .stdin(Stdio::null());
        let log = p.rodar(&mut c);
        if !log.contains("conferido AndouDaLembrada") {
            falhas.push(format!("{modelo}: {log}"));
        }
        n += 1;
    }
    assert!(falhas.is_empty(), "{}", falhas.join("\n"));
    assert!(n >= 6, "{n}");
}
