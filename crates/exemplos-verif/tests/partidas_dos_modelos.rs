//! As partidas gravadas de cada modelo de jogo, do começo ao fim: a de vencer vence e a de perder perde. Uma mudança na
//! física pode deixar uma fase impossível sem nenhum outro teste perceber.

use agents::partida::{Partida, jogar, partidas_do_projeto};
use std::path::Path;

fn joga(modelo: &str) {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../templates/jogos")
        .join(modelo);
    let arquivos = partidas_do_projeto(&raiz);
    assert!(arquivos.len() >= 2, "{modelo}: sem partidas gravadas");
    let erros: Vec<String> = std::thread::scope(|s| {
        let fios: Vec<_> = arquivos
            .iter()
            .map(|a| {
                let raiz = &raiz;
                s.spawn(move || {
                    let r = Partida::carregar(a).and_then(|p| jogar(raiz, &p));
                    let nome = a.file_name().unwrap_or_default().to_string_lossy();
                    r.err().map(|e| format!("{nome}: {e:#}"))
                })
            })
            .collect();
        fios.into_iter().filter_map(|f| f.join().unwrap()).collect()
    });
    assert!(erros.is_empty(), "{modelo}:\n{}", erros.join("\n"));
}

#[test]
fn acao_primeira_pessoa() {
    joga("acao-primeira-pessoa");
}

#[test]
fn acao_terceira_pessoa() {
    joga("acao-terceira-pessoa");
}

#[test]
fn aventura_sobrevivencia() {
    joga("aventura-sobrevivencia");
}

#[test]
fn corrida() {
    joga("corrida");
}

#[test]
fn quebra_cabeca_particulas() {
    joga("quebra-cabeca-particulas");
}
