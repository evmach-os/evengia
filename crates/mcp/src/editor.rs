//! Anúncio do editor aberto em `<projeto>/.evengia/editor.json` (docs/CONTRACTS.md §12).
//!
//! O editor escreve `{"mcp_http": "127.0.0.1:47961", "pid": 1234}` ao subir o servidor MCP HTTP;
//! o `evengia-mcp` lê, confere se o processo está vivo e se a porta responde, e faz a ponte.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::McpError;
use crate::http::validar_endereco;

/// Nome do arquivo de anúncio dentro de `<projeto>/.evengia/`.
pub const ARQUIVO_EDITOR: &str = "editor.json";

/// Conteúdo de `editor.json` (campos extras escritos pelo editor são ignorados).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorInfo {
    /// Endereço do MCP HTTP (`127.0.0.1:47961`).
    pub mcp_http: String,
    /// PID do processo do editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
}

impl EditorInfo {
    /// Caminho do arquivo no projeto.
    pub fn caminho(projeto: &Path) -> PathBuf {
        projeto.join(".evengia").join(ARQUIVO_EDITOR)
    }

    /// Lê o anúncio, se existir.
    pub fn ler(projeto: &Path) -> Result<Option<Self>, McpError> {
        match fs::read_to_string(Self::caminho(projeto)) {
            Ok(texto) => Ok(Some(serde_json::from_str(&texto)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Endereço anunciado; recusa qualquer coisa fora de 127.0.0.1 (um `editor.json` adulterado
    /// não pode desviar o tráfego para a rede).
    pub fn endereco(&self) -> Result<SocketAddr, McpError> {
        let endereco: SocketAddr = self.mcp_http.trim().parse().map_err(|_| {
            McpError::Outro(format!(
                "endereço inválido em editor.json: `{}`",
                self.mcp_http
            ))
        })?;
        validar_endereco(endereco)?;
        Ok(endereco)
    }

    /// Grava o anúncio (escrita atômica).
    pub fn escrever(&self, projeto: &Path) -> Result<(), McpError> {
        let caminho = Self::caminho(projeto);
        if let Some(pasta) = caminho.parent() {
            fs::create_dir_all(pasta)?;
        }
        let temporario = caminho.with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&temporario, serde_json::to_string_pretty(self)?)?;
        if let Err(e) = fs::rename(&temporario, &caminho) {
            let _ = fs::remove_file(&temporario);
            return Err(e.into());
        }
        Ok(())
    }
}

/// Anúncio publicado por este processo; apaga o arquivo ao ser solto (se ainda for nosso).
#[derive(Debug)]
pub struct AnuncioEditor {
    projeto: PathBuf,
    pid: u32,
}

impl AnuncioEditor {
    /// Publica `editor.json` com o endereço e o PID deste processo.
    pub fn publicar(projeto: &Path, endereco: SocketAddr) -> Result<Self, McpError> {
        let pid = std::process::id();
        EditorInfo {
            mcp_http: endereco.to_string(),
            pid: Some(pid),
        }
        .escrever(projeto)?;
        tracing::info!(
            "anúncio publicado em {}",
            EditorInfo::caminho(projeto).display()
        );
        Ok(Self {
            projeto: projeto.to_path_buf(),
            pid,
        })
    }
}

impl Drop for AnuncioEditor {
    fn drop(&mut self) {
        if let Ok(Some(info)) = EditorInfo::ler(&self.projeto)
            && info.pid == Some(self.pid)
        {
            let _ = fs::remove_file(EditorInfo::caminho(&self.projeto));
        }
    }
}

/// Editor aberto, visto por este usuário: qual projeto e onde atende.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorAberto {
    /// Endereço do MCP HTTP.
    pub mcp_http: SocketAddr,
    /// Processo.
    pub pid: u32,
    /// Pasta do projeto aberto.
    pub projeto: PathBuf,
    /// Quando o projeto foi aberto, ms desde a época Unix.
    pub desde_ms: u64,
}

/// Pasta dos anúncios por usuário: `%APPDATA%/Evengia/editores`, um arquivo por processo. É por ela
/// que o `evengia-mcp` acompanha o editor quando ele troca de projeto, e que `--editor` acha o que
/// está aberto.
pub fn pasta_de_editores() -> PathBuf {
    pastas::dados()
        .unwrap_or_else(|| std::env::temp_dir().join("Evengia"))
        .join("editores")
}

/// Anúncio do editor para o usuário; some com o editor.
#[derive(Debug)]
pub struct AnuncioDoUsuario(PathBuf);

impl AnuncioDoUsuario {
    /// Publica em `pasta` ([`pasta_de_editores`]).
    pub fn publicar(pasta: &Path, projeto: &Path, mcp_http: SocketAddr) -> Result<Self, McpError> {
        validar_endereco(mcp_http)?;
        fs::create_dir_all(pasta)?;
        let pid = std::process::id();
        let caminho = pasta.join(format!("{pid}.json"));
        let info = EditorAberto {
            mcp_http,
            pid,
            projeto: PathBuf::from(crate::sandbox::caminho_exibicao(projeto)),
            desde_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
        };
        let tmp = pasta.join(format!("{pid}.tmp"));
        fs::write(&tmp, serde_json::to_string_pretty(&info)?)?;
        fs::rename(&tmp, &caminho)?;
        Ok(Self(caminho))
    }
}

impl Drop for AnuncioDoUsuario {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Editores vivos anunciados em `pasta`, do aberto por último ao mais antigo. Apaga o que sobrou de
/// processos que já fecharam.
pub fn editores_abertos(pasta: &Path) -> Vec<EditorAberto> {
    let mut v: Vec<EditorAberto> = fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| {
            let i: EditorAberto = serde_json::from_str(&fs::read_to_string(&p).ok()?).ok()?;
            validar_endereco(i.mcp_http).ok()?;
            if processo_vivo(i.pid) == Some(false) {
                let _ = fs::remove_file(&p);
                return None;
            }
            Some(i)
        })
        .collect();
    v.sort_by_key(|i| std::cmp::Reverse((i.desde_ms, i.pid)));
    v
}

/// A porta aceita conexão.
pub(crate) async fn responde(endereco: SocketAddr) -> bool {
    matches!(
        tokio::time::timeout(
            Duration::from_millis(800),
            tokio::net::TcpStream::connect(endereco)
        )
        .await,
        Ok(Ok(_))
    )
}

/// Consulta direta ao kernel32 (instantânea; `tasklist` levaria segundos).
#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(acesso: u32, herdar: i32, pid: u32) -> *mut c_void;
        fn GetExitCodeProcess(processo: *mut c_void, codigo: *mut u32) -> i32;
        fn CloseHandle(objeto: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_INVALID_PARAMETER: u32 = 87;

    pub(super) fn processo_vivo(pid: u32) -> Option<bool> {
        // SAFETY: funções do kernel32 chamadas com argumentos por valor; o ponteiro de saída
        // aponta para uma variável local viva, e o handle aberto é sempre fechado.
        unsafe {
            let processo = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if processo.is_null() {
                return match GetLastError() {
                    // Não existe processo com esse PID.
                    ERROR_INVALID_PARAMETER => Some(false),
                    // Existe, mas é de outro usuário.
                    ERROR_ACCESS_DENIED => Some(true),
                    _ => None,
                };
            }
            let mut codigo = 0u32;
            let ok = GetExitCodeProcess(processo, &mut codigo);
            CloseHandle(processo);
            if ok == 0 {
                None
            } else {
                Some(codigo == STILL_ACTIVE)
            }
        }
    }
}

/// `Some(true/false)` se deu para saber se o processo existe; `None` se não deu.
pub fn processo_vivo(pid: u32) -> Option<bool> {
    #[cfg(windows)]
    {
        win32::processo_vivo(pid)
    }
    #[cfg(not(windows))]
    {
        use std::process::{Command, Stdio};
        if Path::new("/proc").is_dir() {
            return Some(Path::new(&format!("/proc/{pid}")).exists());
        }
        let status = Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        Some(status.success())
    }
}

/// Procura um editor vivo do projeto: lê `editor.json`, confere o PID e tenta conectar na
/// porta. Devolve o endereço e o PID se tudo responder.
pub async fn detectar_editor(projeto: &Path) -> Option<(SocketAddr, Option<u32>)> {
    let info = match EditorInfo::ler(projeto) {
        Ok(Some(i)) => i,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!("editor.json ignorado: {e}");
            return None;
        }
    };
    let endereco = match info.endereco() {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("editor.json ignorado: {e}");
            return None;
        }
    };
    if let Some(pid) = info.pid {
        let vivo = tokio::task::spawn_blocking(move || processo_vivo(pid))
            .await
            .ok()
            .flatten();
        if vivo == Some(false) {
            tracing::info!(
                "editor.json aponta para o processo {pid}, que não está rodando; usando o modo headless"
            );
            return None;
        }
    }
    if responde(endereco).await {
        return Some((endereco, info.pid));
    }
    tracing::info!("o editor anunciado em {endereco} não respondeu; usando o modo headless");
    None
}
