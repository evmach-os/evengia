//! Transporte stdio: uma mensagem JSON-RPC por linha em stdin/stdout. Logs vão só para stderr.
//!
//! Requisições rodam em paralelo (cada uma numa tarefa); `initialize`, notificações e respostas
//! são tratadas na ordem de chegada. Ao fechar o stdin, o servidor espera as chamadas em
//! andamento terminarem e encerra.

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

use crate::error::McpError;
use crate::jsonrpc::{self, RpcError};
use crate::server::McpServer;

/// A saída padrão, só para o protocolo: daqui em diante, o que qualquer biblioteca escrever nela vai para a
/// saída de erro. Uma linha solta no meio quebraria a conversa com o cliente.
pub fn saida_do_protocolo() -> Box<dyn AsyncWrite + Unpin + Send> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsHandle;
        if let Ok(copia) = std::io::stdout().as_handle().try_clone_to_owned()
            && win32::saida_padrao_vai_para_a_de_erro()
        {
            return Box::new(tokio::fs::File::from_std(copia.into()));
        }
    }
    Box::new(tokio::io::stdout())
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(qual: u32) -> *mut c_void;
        fn SetStdHandle(qual: u32, objeto: *mut c_void) -> i32;
    }

    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;

    /// Troca a saída padrão do processo pela de erro.
    pub(super) fn saida_padrao_vai_para_a_de_erro() -> bool {
        // SAFETY: funções do kernel32 com argumentos por valor; os objetos são os do próprio
        // processo e continuam abertos.
        unsafe { SetStdHandle(STD_OUTPUT_HANDLE, GetStdHandle(STD_ERROR_HANDLE)) != 0 }
    }
}

impl McpServer {
    /// Atende um cliente pelo stdin/stdout do processo até o stdin fechar.
    pub async fn serve_stdio(&self) -> Result<(), McpError> {
        self.serve_io(tokio::io::stdin(), saida_do_protocolo())
            .await
    }

    /// Atende um cliente por qualquer par leitor/escritor (uma mensagem JSON por linha).
    pub async fn serve_io<R, W>(&self, leitor: R, escritor: W) -> Result<(), McpError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (saida, escritora) = iniciar_escritor(escritor);
        let mut servidor = self.clone();
        let mut sessao = servidor.criar_sessao("stdio", Some(saida.clone()));
        let mut leitor = BufReader::new(leitor);
        let mut tarefas = JoinSet::new();
        let mut buffer = Vec::new();
        let resultado = loop {
            buffer.clear();
            match leitor.read_until(b'\n', &mut buffer).await {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(e) => break Err(McpError::Io(e)),
            }
            while tarefas.try_join_next().is_some() {}
            let Some(valor) = interpretar_linha(&buffer, &saida) else {
                continue;
            };
            // `projeto_abrir` trocou de projeto: as chamadas em andamento terminam no servidor
            // antigo; daqui em diante responde o novo
            if let Some(novo) = servidor.tomar_sucessor() {
                let continuada = novo.criar_sessao("stdio", Some(saida.clone()));
                continuada.continuar(&sessao);
                (servidor, sessao) = (novo, continuada);
                servidor.notificar_ferramentas_alteradas();
            }
            let em_ordem = jsonrpc::eh_initialize(&valor) || !jsonrpc::contem_requisicao(&valor);
            if em_ordem {
                if let Some(resposta) = servidor
                    .processar(&sessao, valor, Some(saida.clone()))
                    .await
                {
                    let _ = saida.send(resposta);
                }
            } else {
                let servidor = servidor.clone();
                let s = sessao.clone();
                let canal = saida.clone();
                tarefas.spawn(async move {
                    if let Some(resposta) = servidor.processar(&s, valor, Some(canal.clone())).await
                    {
                        let _ = canal.send(resposta);
                    }
                });
            }
        };
        while tarefas.join_next().await.is_some() {}
        servidor.encerrar_sessao(sessao.id());
        drop(sessao);
        drop(servidor);
        drop(saida);
        // Alguma tarefa solta de ferramenta pode segurar uma cópia do canal; não espera para sempre.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), escritora).await;
        resultado
    }
}

/// Interpreta uma linha recebida. Linhas vazias são ignoradas; JSON inválido gera a resposta
/// de erro `-32700` na hora.
pub(crate) fn interpretar_linha(
    bytes: &[u8],
    saida: &mpsc::UnboundedSender<Value>,
) -> Option<Value> {
    let texto = match std::str::from_utf8(bytes) {
        Ok(t) => t.trim(),
        Err(e) => {
            let _ = saida.send(jsonrpc::resposta_erro(Value::Null, &RpcError::parse(e)));
            return None;
        }
    };
    if texto.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(texto) {
        Ok(v) => Some(v),
        Err(e) => {
            let _ = saida.send(jsonrpc::resposta_erro(Value::Null, &RpcError::parse(e)));
            None
        }
    }
}

/// Cria o canal de saída e a tarefa que escreve cada mensagem numa linha (com flush).
pub(crate) fn iniciar_escritor<W>(
    escritor: W,
) -> (mpsc::UnboundedSender<Value>, tokio::task::JoinHandle<()>)
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let tarefa = tokio::spawn(async move {
        let mut escritor = escritor;
        while let Some(msg) = rx.recv().await {
            let mut linha = match serde_json::to_string(&msg) {
                Ok(l) => l,
                Err(e) => {
                    tracing::error!("mensagem não serializável descartada: {e}");
                    continue;
                }
            };
            linha.push('\n');
            if let Err(e) = escritor.write_all(linha.as_bytes()).await {
                tracing::error!("falha ao escrever no stdout: {e}");
                break;
            }
            if let Err(e) = escritor.flush().await {
                tracing::error!("falha ao escrever no stdout: {e}");
                break;
            }
        }
    });
    (tx, tarefa)
}
