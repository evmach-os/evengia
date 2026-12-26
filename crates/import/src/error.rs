//! Erros de importação.

use generators::GenError;
use std::path::PathBuf;
use thiserror::Error;

/// Erro ao importar, voxelizar, ler cache ou observar arquivos.
#[derive(Debug, Error)]
pub enum ImportError {
    /// Falha de entrada/saída.
    #[error("erro de E/S em {path}: {source}")]
    Io {
        /// Arquivo.
        path: PathBuf,
        /// Erro original.
        source: std::io::Error,
    },
    /// glTF inválido.
    #[error("glTF inválido: {0}")]
    Gltf(String),
    /// XML inválido.
    #[error("XML inválido: {0}")]
    Xml(String),
    /// Modelo OpenSim com conteúdo inconsistente.
    #[error("modelo OpenSim inválido: {0}")]
    Osim(String),
    /// Linha inválida num `.mhm`.
    #[error(".mhm inválido na linha {line}: {msg}")]
    Mhm {
        /// Linha (1 = primeira).
        line: usize,
        /// Mensagem.
        msg: String,
    },
    /// Malha que não dá para voxelizar.
    #[error("voxelização: {0}")]
    Voxel(String),
    /// Erro dos geradores.
    #[error(transparent)]
    Gen(#[from] GenError),
    /// Cache corrompido ou de outra versão.
    #[error("cache inválido: {0}")]
    Cache(String),
    /// Extensão sem importador.
    #[error("formato não suportado: {0}")]
    UnsupportedFormat(PathBuf),
    /// Modelo, textura ou material visual que não dá para usar.
    #[error("{caminho}: {msg}")]
    Modelo {
        /// Arquivo, como foi pedido.
        caminho: String,
        /// Mensagem.
        msg: String,
    },
    /// Falha ao converter pelo Blender.
    #[error("{caminho}: a conversão depende do Blender: {erro}")]
    Blender {
        /// Arquivo de origem.
        caminho: String,
        /// Erro.
        erro: blender::ErroBlender,
    },
    /// Falha do observador de arquivos.
    #[error("observador de arquivos: {0}")]
    Watch(String),
}

impl ImportError {
    /// Atalho para erro de modelo.
    pub fn modelo(caminho: impl Into<String>, msg: impl std::fmt::Display) -> Self {
        Self::Modelo {
            caminho: caminho.into(),
            msg: msg.to_string(),
        }
    }

    /// Atalho para erro de E/S com caminho.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
