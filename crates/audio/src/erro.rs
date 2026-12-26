//! Erros do módulo de áudio.

use crate::musica::EstadoMusica;
use std::path::PathBuf;

/// Erro do módulo de áudio. Nenhuma operação de áudio entra em pânico: falhas de arquivo,
/// dispositivo ou configuração voltam como um destes casos.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// Falha ao abrir ou decodificar um arquivo WAV.
    #[error("falha ao ler o arquivo WAV {caminho}: {fonte}")]
    Wav {
        /// Arquivo.
        caminho: PathBuf,
        /// Erro do decodificador.
        #[source]
        fonte: hound::Error,
    },
    /// O WAV abriu, mas o formato não é suportado.
    #[error("formato de WAV não suportado em {caminho}: {detalhe}")]
    FormatoWav {
        /// Arquivo.
        caminho: PathBuf,
        /// O que não é suportado.
        detalhe: String,
    },
    /// O arquivo OGG Vorbis está corrompido ou usa algo não suportado.
    #[error("falha ao ler o arquivo OGG {caminho}: {detalhe}")]
    Ogg {
        /// Arquivo.
        caminho: PathBuf,
        /// O que deu errado.
        detalhe: String,
    },
    /// O conteúdo não é de nenhum formato de áudio aceito.
    #[error("formato de áudio não reconhecido em {caminho}: {detalhe}")]
    FormatoDesconhecido {
        /// Arquivo.
        caminho: PathBuf,
        /// O que foi encontrado.
        detalhe: String,
    },
    /// O áudio passaria do limite de memória depois de decodificado.
    #[error("áudio grande demais em {caminho}: passa de {limite_mib} MiB decodificado")]
    GrandeDemais {
        /// Arquivo.
        caminho: PathBuf,
        /// Limite, MiB.
        limite_mib: usize,
    },
    /// Caminho recusado ou inexistente dentro do projeto.
    #[error("arquivo de áudio '{caminho}': {detalhe}")]
    Caminho {
        /// Caminho pedido.
        caminho: String,
        /// Motivo.
        detalhe: String,
    },
    /// Falha ao gravar um arquivo WAV.
    #[error("falha ao gravar o arquivo WAV {caminho}: {fonte}")]
    GravarWav {
        /// Arquivo.
        caminho: PathBuf,
        /// Erro do codificador.
        #[source]
        fonte: hound::Error,
    },
    /// Buffer de amostras inconsistente (taxa zero, canais fora de 1..=2, tamanho errado).
    #[error("buffer de áudio inválido: {0}")]
    BufferInvalido(String),
    /// Falha de entrada/saída.
    #[error("falha de E/S em {caminho}: {fonte}")]
    Io {
        /// Arquivo.
        caminho: PathBuf,
        /// Erro do sistema.
        #[source]
        fonte: std::io::Error,
    },
    /// O arquivo de regras de música não é RON válido para o formato.
    #[error("falha ao interpretar as regras de música {caminho}: {detalhe}")]
    RegrasRon {
        /// Arquivo (ou `<texto>` quando veio de uma string).
        caminho: PathBuf,
        /// Mensagem do parser, com linha e coluna.
        detalhe: String,
    },
    /// As regras de música foram lidas, mas são inconsistentes.
    #[error("regras de música inválidas: {0}")]
    RegrasInvalidas(String),
    /// Versão do formato das regras de música desconhecida.
    #[error(
        "versão {encontrada} das regras de música não suportada (a mais nova conhecida é {suportada})"
    )]
    VersaoRegras {
        /// Versão no arquivo.
        encontrada: u32,
        /// Versão mais nova suportada.
        suportada: u32,
    },
    /// Nenhuma regra de música foi carregada no diretor.
    #[error("nenhuma regra de música carregada; use MusicDirector::carregar_regras antes")]
    SemRegras,
    /// O estado de música pedido não tem regra.
    #[error("o estado de música {0:?} não tem regra no arquivo de música")]
    EstadoSemRegra(EstadoMusica),
    /// A fila de comandos para a thread de áudio está cheia.
    #[error(
        "fila de comandos de áudio cheia ({0} comandos pendentes); no modo offline renderize antes de enviar mais"
    )]
    FilaCheia(usize),
    /// A thread de áudio foi encerrada.
    #[error("a thread de áudio foi encerrada e não recebe mais comandos")]
    Desconectado,
    /// Não há dispositivo de saída de áudio.
    #[error("nenhum dispositivo de saída de áudio encontrado no sistema")]
    SemDispositivo,
    /// Erro do dispositivo de áudio (cpal).
    #[error("erro do dispositivo de áudio: {0}")]
    Dispositivo(String),
    /// Operação disponível só no backend offline (renderização para buffer ou WAV).
    #[error("operação disponível só no backend offline (renderização para buffer/WAV)")]
    SoOffline,
    /// Parâmetro fora da faixa aceita.
    #[error("parâmetro inválido: {0}")]
    Parametro(String),
}
