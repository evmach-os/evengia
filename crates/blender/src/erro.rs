//! Erros da ligação com o Blender.

use std::path::PathBuf;
use thiserror::Error;

/// Erro ao localizar, abrir ou comandar o Blender.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum ErroBlender {
    /// Nenhuma instalação servível.
    #[error(
        "Blender não encontrado: instale o Blender {minimo} ou mais novo (https://www.blender.org/download/) \
         ou informe o caminho do blender.exe"
    )]
    NaoInstalado {
        /// Versão mínima (`5.0`).
        minimo: String,
    },
    /// Instalação antiga demais.
    #[error("o Blender {versao} em {caminho} é antigo: é preciso o {minimo} ou mais novo")]
    VersaoAntiga {
        /// Executável.
        caminho: PathBuf,
        /// Versão achada.
        versao: String,
        /// Versão mínima.
        minimo: String,
    },
    /// Pasta do add-on da engine ausente.
    #[error("add-on evengia-blender não encontrado (procurado em {0})")]
    AddonAusente(String),
    /// Entrada, saída ou rede.
    #[error("Blender: {contexto}: {erro}")]
    Es {
        /// O que se tentava fazer.
        contexto: String,
        /// Erro do sistema.
        erro: String,
    },
    /// O processo saiu ou não ligou a tempo.
    #[error("o Blender não abriu: {0}")]
    NaoAbriu(String),
    /// Sem Blender ligado.
    #[error("nenhum Blender ligado")]
    Desconectado,
    /// Já há um Blender ligado nesta sessão.
    #[error("já há um Blender ligado nesta sessão")]
    JaConectado,
    /// Caiu com a operação em curso. A próxima operação abre outro.
    #[error("o Blender caiu durante a operação: {0}")]
    Caiu(String),
    /// Caiu vezes demais seguidas.
    #[error("o Blender caiu {0} vezes em poucos minutos; confira o log antes de tentar de novo")]
    QuedasDemais(usize),
    /// Prazo esgotado.
    #[error("a operação {op} passou do prazo de {segundos} s")]
    Prazo {
        /// Operação.
        op: String,
        /// Prazo, s.
        segundos: u64,
    },
    /// Cancelada.
    #[error("operação cancelada")]
    Cancelada,
    /// Python livre sem permissão.
    #[error("Python livre no Blender não está permitido nesta sessão")]
    SemPermissao,
    /// Tarefa desconhecida.
    #[error("tarefa {0} não existe")]
    TarefaInexistente(u64),
    /// O add-on recusou ou falhou.
    #[error("{mensagem} [{codigo}]")]
    Operacao {
        /// Código curto e estável (`argumento`, `arquivo`, `malha`...).
        codigo: String,
        /// Mensagem.
        mensagem: String,
    },
    /// Mensagem fora do protocolo.
    #[error("protocolo do Blender: {0}")]
    Protocolo(String),
}

impl ErroBlender {
    pub(crate) fn es(contexto: impl Into<String>, erro: impl std::fmt::Display) -> Self {
        Self::Es {
            contexto: contexto.into(),
            erro: erro.to_string(),
        }
    }
}
