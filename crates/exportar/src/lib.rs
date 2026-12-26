//! Exportação do jogo para Windows: executável com nome e ícone, dados e licenças, sem o editor.
//!
//! Contrato: docs/CONTRACTS.md. [`exportar()`] monta o jogo; o runtime exportado se reconhece por
//! [`ManifestoJogo::ao_lado_do_executavel`] e abre os dados com [`ManifestoJogo::preparar_dados`].
//! O resultado é uma pasta (e um `.zip`, se pedido):
//!
//! ```text
//! <Nome>/
//!   <Nome>.exe          evengia-runtime com nome, versão e ícone do jogo
//!   jogo.ron            [`ManifestoJogo`]
//!   dados.evpack        projeto sem `.evengia/`, sem fontes C# e sem caminhos do autor
//!   assets/             biblioteca padrão que o jogo usa
//!   scripts/            host C# e `jogo.scripts.dll` (só se o jogo tem scripts)
//!   LICENCAS.txt
//!   .evengia-exportacao.json   marca do exportador: só uma pasta com ela pode ser trocada
//! ```

#![warn(missing_docs)]

mod autor;
mod exportacao;
pub mod icone;
mod instalacao;
mod jogo;
mod licencas;
mod marca;
mod nomes;
mod pacote;
pub mod pe;
pub mod procedencia;
mod scripts;
#[cfg(test)]
mod testes;

pub use exportacao::{PerfilRuntime, exportar, perfil_do_runtime};
pub use jogo::PASTA_SCRIPTS;
pub use nomes::{higienizar_nome, identificador};
pub use scripts::tem_scripts;

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Nome do manifesto ao lado do executável exportado: a presença dele diz ao runtime que este é
/// um jogo exportado (sem `--projeto`, sem canal de controle, sem API aberta).
pub const MANIFESTO_JOGO: &str = "jogo.ron";
/// Pacote de dados.
pub const DADOS: &str = "dados.evpack";
/// Scripts compilados, dentro da pasta de scripts.
pub const SCRIPTS_COMPILADOS: &str = "jogo.scripts.dll";
/// Versão do formato de [`ManifestoJogo`].
pub const VERSAO_MANIFESTO: u32 = 1;

/// Onde exportar quando ninguém escolhe: `<projeto>-exportado`, ao lado do projeto.
pub fn destino_padrao(projeto: &Path) -> PathBuf {
    let absoluto = std::path::absolute(projeto).unwrap_or_else(|_| projeto.to_path_buf());
    let nome = absoluto
        .file_name()
        .map_or_else(|| "jogo".into(), |n| n.to_string_lossy().into_owned());
    absoluto.with_file_name(format!("{nome}-exportado"))
}

/// O destino fica dentro do projeto, onde uma exportação entraria na seguinte. Segue links.
pub fn destino_no_projeto(projeto: &Path, destino: &Path) -> bool {
    let real = |p: &Path| -> PathBuf {
        let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        // o destino pode não existir ainda: resolve a parte que existe
        p.ancestors()
            .find_map(|a| {
                let base = std::fs::canonicalize(a).ok()?;
                Some(match p.strip_prefix(a) {
                    Ok(resto) if !resto.as_os_str().is_empty() => base.join(resto),
                    _ => base,
                })
            })
            .unwrap_or(p)
    };
    let partes = |p: &Path| -> Vec<String> {
        real(p)
            .components()
            .map(|c| {
                let c = c.as_os_str().to_string_lossy();
                if cfg!(windows) {
                    c.to_lowercase()
                } else {
                    c.into_owned()
                }
            })
            .collect()
    };
    partes(destino).starts_with(&partes(projeto))
}

/// O que exportar.
#[derive(Clone, Debug)]
pub struct Opcoes {
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Pasta onde nasce `<nome>/` (e `<nome>.zip`), fora do projeto ([`destino_padrao`]).
    pub destino: PathBuf,
    /// Nome do jogo. Vazio = o do manifesto do projeto.
    pub nome: String,
    /// Versão do jogo (`1.0.0`).
    pub versao: String,
    /// Autor ou estúdio, nas propriedades do executável.
    pub empresa: String,
    /// Ícone: `.ico` ou `.png`. `None` = o da Evengia.
    pub icone: Option<PathBuf>,
    /// Gera também o `.zip`.
    pub zip: bool,
    /// Troca uma exportação anterior deste jogo no destino. Só a que o exportador criou e em que
    /// ninguém pôs nada: outra pasta, ou uma com arquivos a mais, é recusada.
    pub substituir: bool,
    /// O jogo guarda saves e opções na própria pasta, em `dados/`. Desligado, na pasta do usuário.
    pub dados_na_pasta: bool,
    /// De onde vêm runtime, host e biblioteca.
    pub instalacao: Instalacao,
}

/// Peças da engine que entram no jogo.
#[derive(Clone, Debug)]
pub struct Instalacao {
    /// `evengia-runtime.exe`.
    pub runtime: PathBuf,
    /// Pasta do host C# publicado autocontido (com `evengia-scripthost.exe`).
    pub host: Option<PathBuf>,
    /// Pasta `assets/` da engine.
    pub assets: PathBuf,
}

/// Manifesto do jogo exportado.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestoJogo {
    /// [`VERSAO_MANIFESTO`].
    pub formato: u32,
    /// Nome do jogo.
    pub nome: String,
    /// Versão do jogo.
    pub versao: String,
    /// Identificador estável (pasta dos saves e das opções).
    pub id: String,
    /// blake3 de `dados.evpack`, em hexadecimal.
    pub dados_blake3: String,
    /// O jogo tem scripts C#.
    pub scripts: bool,
}

/// Andamento.
#[derive(Clone, Debug, PartialEq)]
pub struct Progresso {
    /// Fração, 0..1.
    pub fracao: f32,
    /// O que está fazendo.
    pub etapa: String,
}

/// Resultado.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Relatorio {
    /// Pasta do jogo.
    pub pasta: PathBuf,
    /// Executável.
    pub executavel: PathBuf,
    /// Zip, se pedido.
    pub zip: Option<PathBuf>,
    /// Arquivos na pasta.
    pub arquivos: usize,
    /// Bytes na pasta.
    pub bytes: u64,
    /// Avisos de licença e procedência, e o que ficou de fora. Não bloqueiam.
    pub avisos: Vec<String>,
}

/// Falha ao exportar.
#[derive(Debug, thiserror::Error)]
pub enum ErroExportar {
    /// Leitura ou escrita.
    #[error("{caminho}: {origem}")]
    Io {
        /// Arquivo ou pasta.
        caminho: String,
        /// Causa.
        origem: std::io::Error,
    },
    /// Projeto inválido.
    #[error("projeto: {0}")]
    Projeto(String),
    /// Opção inválida ou peça da instalação que falta.
    #[error("{0}")]
    Opcao(String),
    /// Os scripts não compilaram.
    #[error("os scripts C# não compilaram:\n{0}")]
    Scripts(String),
    /// Executável fora do formato esperado.
    #[error("executável: {0}")]
    Executavel(String),
    /// Jogo exportado incompleto ou alterado.
    #[error("dados do jogo: {0}")]
    Dados(String),
    /// Interrompida; o que estava pela metade foi apagado.
    #[error("exportação cancelada")]
    Cancelada,
}

/// Quem acompanha a exportação.
pub struct Acompanhar<'a> {
    /// Recebe o andamento.
    pub progresso: &'a (dyn Fn(Progresso) + Send + Sync),
    /// `true` interrompe.
    pub cancelar: &'a AtomicBool,
}

/// Erro de leitura ou escrita com o caminho.
pub(crate) fn io(caminho: &Path) -> impl FnOnce(std::io::Error) -> ErroExportar + '_ {
    move |origem| ErroExportar::Io {
        caminho: caminho.display().to_string(),
        origem,
    }
}

pub(crate) fn cancelada(cancelar: &AtomicBool) -> Result<(), ErroExportar> {
    if cancelar.load(Ordering::Relaxed) {
        Err(ErroExportar::Cancelada)
    } else {
        Ok(())
    }
}

/// Informa o andamento e para se foi cancelada.
pub(crate) fn avancar(ac: &Acompanhar<'_>, fracao: f32, etapa: &str) -> Result<(), ErroExportar> {
    cancelada(ac.cancelar)?;
    (ac.progresso)(Progresso {
        fracao,
        etapa: etapa.into(),
    });
    Ok(())
}

/// Copia só o conteúdo (sem atributos como o de somente leitura), criando a pasta.
pub(crate) fn copiar(de: &Path, para: &Path, cancelar: &AtomicBool) -> Result<(), ErroExportar> {
    if let Some(p) = para.parent() {
        std::fs::create_dir_all(p).map_err(io(p))?;
    }
    let mut r = std::fs::File::open(de).map_err(io(de))?;
    let mut w = std::fs::File::create(para).map_err(io(para))?;
    let mut b = vec![0u8; 1 << 20];
    loop {
        cancelada(cancelar)?;
        let n = r.read(&mut b).map_err(io(de))?;
        if n == 0 {
            return Ok(());
        }
        w.write_all(&b[..n]).map_err(io(para))?;
    }
}
