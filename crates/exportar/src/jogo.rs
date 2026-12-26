//! O jogo exportado visto de dentro: manifesto ao lado do executável, conferência e extração dos
//! dados na pasta de cache do usuário.

use crate::pacote::{extraido_inteiro, extrair, resumo_do_arquivo};
use crate::{
    Acompanhar, DADOS, ErroExportar, MANIFESTO_JOGO, ManifestoJogo, SCRIPTS_COMPILADOS,
    VERSAO_MANIFESTO, io, nomes,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Pasta do host e dos scripts compilados no jogo exportado.
pub const PASTA_SCRIPTS: &str = "scripts";

fn pasta_unica(base: &Path, nome: &str) -> PathBuf {
    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    base.join(format!("{nome}-{}-{agora}", std::process::id()))
}

impl ManifestoJogo {
    /// Lê e confere um `jogo.ron`.
    pub fn ler(caminho: &Path) -> Result<Self, ErroExportar> {
        let texto = std::fs::read_to_string(caminho).map_err(io(caminho))?;
        // a versão é conferida antes: um formato mais novo pode ter campos que não conhecemos
        #[derive(serde::Deserialize)]
        struct SoFormato {
            formato: u32,
        }
        let invalido =
            |e: &dyn std::fmt::Display| ErroExportar::Dados(format!("{MANIFESTO_JOGO}: {e}"));
        let f: SoFormato = ron::from_str(&texto).map_err(|e| invalido(&e))?;
        if f.formato != VERSAO_MANIFESTO {
            return Err(invalido(&format!(
                "formato {} e este executável lê o {VERSAO_MANIFESTO}",
                f.formato
            )));
        }
        let m: Self = ron::from_str(&texto).map_err(|e| invalido(&e))?;
        if !nomes::id_valido(&m.id) {
            return Err(invalido(&format!("identificador inválido: {:?}", m.id)));
        }
        if m.dados_blake3.len() != 64 || !m.dados_blake3.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(invalido(&"dados_blake3 inválido"));
        }
        Ok(m)
    }

    /// Manifesto ao lado do executável atual, com a pasta do jogo. `None` = não é um jogo exportado.
    pub fn ao_lado_do_executavel() -> Option<Result<(Self, PathBuf), ErroExportar>> {
        let exe = std::env::current_exe().ok()?;
        Self::na_pasta(exe.parent()?)
    }

    /// Manifesto numa pasta de jogo. `None` = a pasta não tem `jogo.ron`.
    pub fn na_pasta(pasta: &Path) -> Option<Result<(Self, PathBuf), ErroExportar>> {
        let arquivo = pasta.join(MANIFESTO_JOGO);
        arquivo
            .is_file()
            .then(|| Self::ler(&arquivo).map(|m| (m, pasta.to_path_buf())))
    }

    /// Confere o blake3 de `dados.evpack`.
    pub fn conferir_dados(&self, pasta: &Path, cancelar: &AtomicBool) -> Result<(), ErroExportar> {
        let obtido = resumo_do_arquivo(&pasta.join(DADOS), cancelar)?;
        if obtido.eq_ignore_ascii_case(&self.dados_blake3) {
            Ok(())
        } else {
            Err(ErroExportar::Dados(format!(
                "{DADOS} não confere com o manifesto; instale o jogo de novo"
            )))
        }
    }

    /// Confere os dados e devolve a pasta do projeto extraído, pronta para abrir. Fica em
    /// `%LOCALAPPDATA%\Evengia\jogos\<id>\<blake3>`: a segunda abertura não extrai de novo, e uma
    /// versão nova do jogo troca a antiga. Nada que deva durar (saves, opções) pode ficar nela:
    /// use [`Self::pasta_do_jogador`].
    pub fn preparar_dados(
        &self,
        pasta: &Path,
        ac: &Acompanhar<'_>,
    ) -> Result<PathBuf, ErroExportar> {
        let base = pastas::cache()
            .ok_or_else(|| ErroExportar::Dados("pasta de cache do usuário não encontrada".into()))?
            .join("jogos");
        self.preparar_em(pasta, &base, ac)
    }

    /// Como [`Self::preparar_dados`], com a pasta de cache escolhida.
    pub fn preparar_em(
        &self,
        pasta: &Path,
        cache: &Path,
        ac: &Acompanhar<'_>,
    ) -> Result<PathBuf, ErroExportar> {
        self.conferir_dados(pasta, ac.cancelar)?;
        let pacote = pasta.join(DADOS);
        let casa = cache.join(&self.id);
        std::fs::create_dir_all(&casa).map_err(io(&casa))?;
        let chave = self.dados_blake3.to_ascii_lowercase()[..32].to_string();
        let pronta = casa.join(&chave);
        if pronta.is_dir() {
            if extraido_inteiro(&pacote, &pronta)? {
                return Ok(pronta);
            }
            descartar(&casa, &pronta)?;
        }
        let nova = pasta_unica(&casa, "extraindo");
        let resultado = extrair(&pacote, &nova, ac).and_then(|_| {
            match std::fs::rename(&nova, &pronta) {
                Ok(()) => Ok(()),
                // outra janela do mesmo jogo terminou primeiro
                Err(_) if extraido_inteiro(&pacote, &pronta).unwrap_or(false) => {
                    let _ = std::fs::remove_dir_all(&nova);
                    Ok(())
                }
                Err(e) => Err(io(&pronta)(e)),
            }
        });
        if let Err(e) = resultado {
            let _ = std::fs::remove_dir_all(&nova);
            return Err(e);
        }
        limpar_antigas(&casa, &chave);
        Ok(pronta)
    }

    /// Pasta dos saves e das opções deste jogo (`%APPDATA%\Evengia\<id>`; ver [`pastas`]), estável entre
    /// versões. Não é criada aqui.
    pub fn pasta_do_jogador(&self) -> Option<PathBuf> {
        Some(pastas::dados()?.join(&self.id))
    }

    /// Host C# e pasta dos scripts compilados (`--scripts`). `None` = o jogo não tem scripts.
    pub fn scripts_em(&self, pasta: &Path) -> Option<Result<(PathBuf, PathBuf), ErroExportar>> {
        if !self.scripts {
            return None;
        }
        let p = pasta.join(PASTA_SCRIPTS);
        let host = ["evengia-scripthost.exe", "evengia-scripthost.dll"]
            .iter()
            .map(|n| p.join(n))
            .find(|h| h.is_file());
        Some(match host {
            Some(h) if p.join(SCRIPTS_COMPILADOS).is_file() => Ok((h, p)),
            _ => Err(ErroExportar::Dados(
                "faltam arquivos da pasta `scripts`; instale o jogo de novo".into(),
            )),
        })
    }
}

/// Tira uma pasta do caminho e apaga. Com arquivo aberto o Windows recusa a mudança de nome, e a
/// pasta fica inteira.
fn descartar(casa: &Path, pasta: &Path) -> Result<(), ErroExportar> {
    let lixo = pasta_unica(casa, "descarte");
    std::fs::rename(pasta, &lixo).map_err(io(pasta))?;
    let _ = std::fs::remove_dir_all(&lixo);
    Ok(())
}

/// Apaga extrações de outras versões e restos de extração interrompida há mais de um dia.
fn limpar_antigas(casa: &Path, atual: &str) {
    for e in std::fs::read_dir(casa).into_iter().flatten().flatten() {
        let nome = e.file_name().to_string_lossy().into_owned();
        let e_versao = nome.len() == 32 && nome.bytes().all(|c| c.is_ascii_hexdigit());
        if e_versao && nome != atual {
            let _ = descartar(casa, &e.path());
        } else if nome.starts_with("extraindo-") || nome.starts_with("descarte-") {
            let velha = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d.as_secs() > 24 * 3600);
            if velha {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}
