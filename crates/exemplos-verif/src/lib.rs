//! Verificação dos projetos de exemplo da pasta `exemplos/` da raiz do repositório.
//!
//! - [`postura`]: quanto um corpo simulado andou e se ficou em pé.
//! - [`validacao`]: valida um projeto inteiro com as APIs da engine — manifesto
//!   (`world::Project::open`), cenas e prefabs (`Project::validate` com a seção de jogo do
//!   `game`), análise estática da fase (`game::analyze_scene`), telas (`ui::validar_pasta`),
//!   materiais (`materials::validate_dir`), controles (`game::ActionMap::load_project`), regras
//!   de música (`audio::MusicRules`), arquivos de áudio citados pelas falas e políticas ONNX
//!   citadas pelos controladores `ia:`.
//! - [`sessao`] (do `agents`): roda um projeto sem janela (`api::Engine` em modo headless) com ajudas para
//!   andar até um ponto, interagir, escolher opções de diálogo e contar eventos.
//! - [`partida`] (do `agents`): joga as partidas automáticas (`testes/*.partida.ron`) dos modelos de jogo até a
//!   vitória e até a derrota.
//! - [`fala`]: síntese de falas por formantes (as vozes dos projetos são geradas por código).
//!
//! Os programas ficam em `examples/`: `gerar_falas`, `gerar_mundo_aberto` e
//! `verificar_projetos`.

pub mod fala;
pub mod medidas;
pub mod postura;
pub mod validacao;

pub use agents::{partida, sessao};

use std::path::{Path, PathBuf};

/// Raiz do repositório: a árvore em volta da pasta atual; fora de uma, a de que este programa foi compilado.
pub fn raiz_repositorio() -> PathBuf {
    let atual = std::env::current_dir().unwrap_or_default();
    pastas::desenvolvimento::arvore_em_volta(&atual)
        .or_else(pastas::desenvolvimento::repositorio)
        .unwrap_or(atual)
}

/// A árvore que está sendo verificada e o commit dela, com aviso do que não está commitado.
pub fn qual_arvore() -> String {
    let raiz = raiz_repositorio();
    if pastas::desenvolvimento::arvore_em_volta(&raiz).is_none() {
        return format!(
            "nenhuma árvore do repositório em volta de {}: rode de dentro de uma",
            raiz.display()
        );
    }
    let git = |args: &[&str]| {
        let s = std::process::Command::new("git")
            .arg("-C")
            .arg(&raiz)
            .args(args)
            .output()
            .ok()?;
        (s.status.success()).then(|| String::from_utf8_lossy(&s.stdout).trim().to_string())
    };
    let commit = git(&["log", "-1", "--format=%h %s"]).unwrap_or_else(|| "sem commit".into());
    let mudado = git(&["status", "--porcelain"]).map_or(0, |t| t.lines().count());
    let extra = match mudado {
        0 => String::new(),
        n => format!(", com {n} arquivos não commitados"),
    };
    format!("árvore {} em {commit}{extra}", raiz.display())
}

/// Pasta `exemplos/` da raiz.
pub fn pasta_exemplos() -> PathBuf {
    raiz_repositorio().join("exemplos")
}

/// Modelos de jogo (`templates/jogos/*` com manifesto), em ordem de nome.
pub fn modelos_de_jogo() -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(raiz_repositorio().join("templates/jogos")) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("projeto.evengia.ron").is_file())
        .collect();
    v.sort();
    v
}

/// Copia um projeto para uma pasta de trabalho (sem `.evengia/`, `bin/` e `obj/`), para rodar
/// sem sujar o exemplo com caches, snapshots e eras. Devolve a pasta da cópia.
pub fn copiar_projeto(origem: &Path, destino: &Path) -> std::io::Result<PathBuf> {
    if destino.exists() {
        std::fs::remove_dir_all(destino)?;
    }
    copiar_pasta(origem, destino)?;
    Ok(destino.to_path_buf())
}

fn copiar_pasta(origem: &Path, destino: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destino)?;
    let mut entradas: Vec<_> = std::fs::read_dir(origem)?.collect::<Result<_, _>>()?;
    entradas.sort_by_key(|e| e.file_name());
    for e in entradas {
        let nome = e.file_name();
        let n = nome.to_string_lossy();
        if n == ".evengia" || n == "bin" || n == "obj" {
            continue;
        }
        let de = e.path();
        let para = destino.join(&nome);
        if e.file_type()?.is_dir() {
            copiar_pasta(&de, &para)?;
        } else {
            std::fs::copy(&de, &para)?;
        }
    }
    Ok(())
}

/// Pasta de trabalho da verificação (`<CARGO_TARGET_DIR ou target>/exemplos-verif/<nome>`).
pub fn pasta_trabalho(nome: &str) -> PathBuf {
    let alvo = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| raiz_repositorio().join("target"));
    alvo.join("exemplos-verif").join(nome)
}

#[cfg(test)]
mod testes {
    use super::*;
    use agents::partida::{Fim, Partida, partidas_do_projeto};

    /// Todo modelo de jogo tem uma partida que vence e outra que perde, com texto válido.
    #[test]
    fn modelos_tem_partidas_de_vitoria_e_derrota() {
        for m in modelos_de_jogo() {
            let fins: Vec<Fim> = partidas_do_projeto(&m)
                .iter()
                .map(|c| Partida::carregar(c).expect("partida legível").espera)
                .collect();
            assert!(fins.contains(&Fim::Vitoria), "{}", m.display());
            assert!(fins.contains(&Fim::Derrota), "{}", m.display());
        }
    }
}
