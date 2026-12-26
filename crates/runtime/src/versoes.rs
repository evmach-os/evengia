//! Arquivos de outra versão do formato (cenas e saves): o que dizer ao jogador.

use std::path::Path;
use world::scene::{SCENE_FORMAT_VERSION, read_scene_version};
use world::{Project, WorldError};

/// Mensagem para a tela: o arquivo, a versão dele, a suportada e o que fazer. Os outros erros
/// saem com o arquivo e o texto deles.
pub fn explicar(arquivo: &Path, e: &WorldError) -> String {
    let nome = arquivo.display();
    let WorldError::Versao {
        formato,
        versao,
        suportada,
    } = e
    else {
        return format!("{nome}: {e}");
    };
    let fazer = if versao > suportada {
        "Atualize o jogo para abri-lo."
    } else {
        "Abra e salve o projeto no editor desta versão, ou use a versão que o gravou."
    };
    format!(
        "{nome}\nVersão do arquivo: {versao} ({formato}). Esta versão do jogo lê a {suportada}.\n{fazer}\nO arquivo não foi alterado."
    )
}

/// A cena é de um formato que esta versão abre (as antigas migram ao abrir).
pub fn conferir_cena(projeto: &Project, cena: &str) -> Result<(), String> {
    let caminho = projeto.resolve(cena).map_err(|e| e.to_string())?;
    let texto = std::fs::read_to_string(&caminho)
        .map_err(|e| explicar(&caminho, &WorldError::io(&caminho, e)))?;
    match read_scene_version(&texto, cena) {
        Ok(v) if v > SCENE_FORMAT_VERSION => Err(explicar(
            &caminho,
            &WorldError::Versao {
                formato: "cena",
                versao: v,
                suportada: SCENE_FORMAT_VERSION,
            },
        )),
        Ok(_) => Ok(()),
        Err(e) => Err(explicar(&caminho, &e)),
    }
}

/// Mensagem para um save que esta versão não abre; `motivo` = o de
/// `world::Snapshot::incompatibilidade`.
pub fn explicar_save(arquivo: &Path, motivo: &str) -> String {
    format!(
        "{}\nJogo {motivo}.\nComece uma partida nova, ou abra-o com a versão do jogo que o gravou.",
        arquivo.display()
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn a_mensagem_diz_arquivo_versoes_e_o_que_fazer() {
        let e = |versao, suportada| WorldError::Versao {
            formato: "cena",
            versao,
            suportada,
        };
        let nova = explicar(Path::new("cenas/a.scene.ron"), &e(9, 2));
        for parte in [
            "a.scene.ron",
            ": 9",
            "lê a 2",
            "Atualize",
            "não foi alterado",
        ] {
            assert!(nova.contains(parte), "{parte}: {nova}");
        }
        assert!(explicar(Path::new("a.scene.ron"), &e(0, 2)).contains("editor"));
    }

    #[test]
    fn save_de_outra_versao_diz_o_arquivo_e_o_que_fazer() {
        let m = explicar_save(Path::new("saves/auto.evsnap"), "salvo pela engine 0.1");
        assert!(m.contains("auto.evsnap") && m.contains("partida nova"));
    }
}
