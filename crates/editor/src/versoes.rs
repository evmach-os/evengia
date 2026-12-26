//! Versões dos arquivos que o editor abre. Uma cena antiga é migrada na memória, e isso é dito; o
//! que não dá para abrir é explicado com o arquivo, a versão dele, a suportada e o que fazer.

use crate::app::EditorApp;
use std::io::Read;
use std::path::Path;
use world::SCENE_FORMAT_VERSION;
use world::replay::{REPLAY_FORMAT_VERSION, REPLAY_MAGIC};
use world::snapshot::Snapshot;

/// Tipo de arquivo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    /// Cena.
    Cena,
    /// Replay.
    Replay,
}

/// Por que esta engine não abre um snapshot (`None` = abre), só pelo cabeçalho.
pub fn snapshot_nao_abre(arquivo: &Path) -> Option<String> {
    match Snapshot::load_header(arquivo) {
        Ok((versao, cabecalho)) => Snapshot::incompatibilidade(versao, &cabecalho),
        Err(e) => Some(e.to_string()),
    }
}

/// Como está a versão de um arquivo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Situacao {
    /// A atual, ou o arquivo não diz (o erro de leitura explica melhor).
    Atual,
    /// Antiga, e o editor migra na memória.
    Migra(u32),
    /// Não abre nesta versão.
    NaoAbre(u32),
}

impl Tipo {
    fn suportada(self) -> u32 {
        match self {
            Tipo::Cena => SCENE_FORMAT_VERSION,
            Tipo::Replay => REPLAY_FORMAT_VERSION,
        }
    }

    fn nome(self) -> &'static str {
        match self {
            Tipo::Cena => "cena",
            Tipo::Replay => "replay",
        }
    }

    fn versao(self, arquivo: &Path) -> Option<u32> {
        let magica = match self {
            Tipo::Cena => {
                let t = std::fs::read_to_string(arquivo).ok()?;
                return world::scene::read_scene_version(&t, "").ok();
            }
            Tipo::Replay => REPLAY_MAGIC,
        };
        // o cabeçalho muda entre versões; a marca e o número, não
        let mut b = [0u8; 8];
        std::fs::File::open(arquivo).ok()?.read_exact(&mut b).ok()?;
        (b[..4] == magica[..]).then(|| u32::from_le_bytes([b[4], b[5], b[6], b[7]]))
    }

    fn classificar(self, versao: u32) -> Situacao {
        match versao.cmp(&self.suportada()) {
            std::cmp::Ordering::Equal => Situacao::Atual,
            std::cmp::Ordering::Less if self == Tipo::Cena => Situacao::Migra(versao),
            _ => Situacao::NaoAbre(versao),
        }
    }

    /// Lê a versão do arquivo.
    pub fn conferir(self, arquivo: &Path) -> Situacao {
        self.versao(arquivo)
            .map_or(Situacao::Atual, |v| self.classificar(v))
    }

    /// O que dizer ao usuário (`None` = nada).
    pub fn explicar(self, arquivo: &str, s: &Situacao) -> Option<String> {
        let (nome, atual) = (self.nome(), self.suportada());
        match s {
            Situacao::Atual => None,
            Situacao::Migra(v) => Some(format!(
                "{arquivo}: {nome} no formato {v}, migrada para o {atual} na memória. O arquivo só muda no disco quando você salvar."
            )),
            Situacao::NaoAbre(v) => {
                let fazer = if *v > atual {
                    "Foi gravado por uma Evengia mais nova: atualize a engine para abrir."
                        .to_string()
                } else {
                    format!(
                        "Um {nome} antigo não é migrado: abra a cena e grave outro, ou use a versão da Evengia que o gravou."
                    )
                };
                Some(format!(
                    "{arquivo}: {nome} no formato {v}, e esta Evengia abre o formato {atual}. {fazer} O arquivo não foi alterado."
                ))
            }
        }
    }
}

impl EditorApp {
    /// Confere a versão antes de abrir. `Err` = não abre, com a explicação; `Ok(Some)` = abre
    /// migrado, com o aviso para depois.
    pub(crate) fn conferir_versao(
        tipo: Tipo,
        arquivo: &Path,
        nome: &str,
    ) -> Result<Option<String>, String> {
        let s = tipo.conferir(arquivo);
        let texto = tipo.explicar(nome, &s);
        match s {
            Situacao::NaoAbre(_) => Err(texto.unwrap_or_default()),
            _ => Ok(texto),
        }
    }

    /// Janela com um aviso de formato, que não some sozinha.
    pub(crate) fn dialogo_formato(&mut self, ctx: &egui::Context) {
        let Some(t) = self.ui.dialogos.formato.clone() else {
            return;
        };
        let mut aberto = true;
        let mut fechar = false;
        egui::Window::new("Formato do arquivo")
            .open(&mut aberto)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.label(t);
                fechar = ui.button("Entendi").clicked();
            });
        if !aberto || fechar {
            self.ui.dialogos.formato = None;
        }
    }

    /// Mostra o aviso de formato na janela e na barra de status.
    pub(crate) fn avisar_formato(&mut self, texto: String) {
        self.avisar(texto.clone());
        if self.roteiro.is_none() {
            self.ui.dialogos.formato = Some(texto);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cena_antiga_migra_e_a_nova_demais_nao_abre() {
        let p = std::env::temp_dir().join(format!("evengia-versao-{}.ron", std::process::id()));
        std::fs::write(&p, "(version: 1, nome: \"a\")").unwrap();
        assert_eq!(Tipo::Cena.conferir(&p), Situacao::Migra(1));
        std::fs::write(&p, "(version: 999)").unwrap();
        let s = Tipo::Cena.conferir(&p);
        assert_eq!(s, Situacao::NaoAbre(999));
        let t = Tipo::Cena.explicar("cenas/a.scene.ron", &s).unwrap();
        for parte in [
            "cenas/a.scene.ron",
            "999",
            &SCENE_FORMAT_VERSION.to_string(),
            "atualize",
        ] {
            assert!(t.contains(parte), "{t}");
        }
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn replay_antigo_nao_e_migrado() {
        let p =
            std::env::temp_dir().join(format!("evengia-versao-{}.evreplay", std::process::id()));
        let mut b = REPLAY_MAGIC.to_vec();
        b.extend(1u32.to_le_bytes());
        std::fs::write(&p, b).unwrap();
        assert_eq!(Tipo::Replay.conferir(&p), Situacao::NaoAbre(1));
        let _ = std::fs::remove_file(&p);
    }
}
