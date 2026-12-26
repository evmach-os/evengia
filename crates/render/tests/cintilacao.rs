//! Nenhuma cena de exemplo pode piscar: roda `perfil_quadro --cintila` em cada uma. Precisa de placa
//! de vídeo e leva alguns minutos, por isso é pedido à parte:
//!
//! `cargo test --release -p render --test cintilacao -- --ignored --nocapture`

use std::path::Path;
use std::process::Command;

const CENAS: [(&str, &str); 14] = [
    ("exemplos/criatura", ""),
    ("exemplos/eras", ""),
    ("exemplos/fase-2d", ""),
    ("exemplos/fase-3d", ""),
    ("exemplos/humano", ""),
    ("exemplos/mundo-aberto", ""),
    ("exemplos/vale-v1", ""),
    (
        "templates/jogos/acao-primeira-pessoa",
        "cenas/fase1.scene.ron",
    ),
    (
        "templates/jogos/acao-terceira-pessoa",
        "cenas/fase1.scene.ron",
    ),
    (
        "templates/jogos/aventura-sobrevivencia",
        "cenas/ilha.scene.ron",
    ),
    ("templates/jogos/corrida", "cenas/pista1.scene.ron"),
    (
        "templates/jogos/quebra-cabeca-particulas",
        "cenas/fase1.scene.ron",
    ),
    (
        "crates/render/tests/projeto-lama",
        "cenas/lama_perto.scene.ron",
    ),
    (
        "crates/render/tests/projeto-lama",
        "cenas/lama_carro.scene.ron",
    ),
];

#[test]
#[ignore = "precisa de placa de vídeo e leva minutos"]
fn cenas_nao_piscam() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // o exemplo fica ao lado do teste: target/<perfil>/examples
    let teste = std::env::current_exe().expect("caminho do teste");
    let exe = teste
        .parent()
        .and_then(Path::parent)
        .expect("pasta do perfil")
        .join("examples")
        .join(format!("perfil_quadro{}", std::env::consts::EXE_SUFFIX));
    assert!(
        exe.exists(),
        "compile antes: cargo build -p render --example perfil_quadro"
    );
    let pasta = std::env::temp_dir().join("evengia-cintilacao");
    let mut ruins = Vec::new();
    for (projeto, cena) in CENAS {
        let mut c = Command::new(&exe);
        c.current_dir(&raiz)
            .arg(projeto)
            .arg("--cintila")
            .arg(&pasta);
        if !cena.is_empty() {
            c.args(["--cena", cena]);
        }
        let s = c.status().expect("roda o exemplo");
        if !s.success() {
            ruins.push(format!("{projeto} {cena}"));
        }
    }
    assert!(
        ruins.is_empty(),
        "piscam: {ruins:?}; mapas em {}",
        pasta.display()
    );
}
