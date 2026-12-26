//! Scripts do jogo (docs/CONTRATO-SCRIPTS.md). Rodam no processo, no ponto fixo do passo
//! ([`MotorDeScripts`], ligados por [`crate::EngineHandle::iniciar_scripts`]), e chamam a API direto por
//! [`Chamadas`]. Aqui ficam também o estado da compilação (lido pelo MCP para devolver erros com arquivo e
//! linha) e o host C# em processo separado, por gRPC, que resta como opção de depuração.

mod camada;
mod tabela;

pub(crate) use camada::Camada;
pub use camada::{
    Ambiente, Chamadas, Fabrica, Falha, MotorDeScripts, Resto, codificar_eventos, registrar_fabrica,
};

use crate::chave::Acesso;
use crate::logs::ALVO_JA_REGISTRADO;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

/// Variável de ambiente com o caminho do executável do host.
pub const ENV_SCRIPTHOST: &str = "EVENGIA_SCRIPTHOST";

/// Variável de ambiente: `processo` = scripts C# no host separado, por gRPC (depuração).
pub const ENV_SCRIPTS: &str = "EVENGIA_SCRIPTS";

/// Foi pedido o host separado.
pub(crate) fn em_processo_separado() -> bool {
    std::env::var(ENV_SCRIPTS).is_ok_and(|v| v.trim().eq_ignore_ascii_case("processo"))
}

/// Diagnóstico de compilação de um script.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptDiagnostic {
    /// Arquivo (relativo ao projeto quando a engine sobe o host; senão, à pasta de scripts).
    pub arquivo: String,
    /// Linha, a partir de 1.
    pub linha: u32,
    /// Coluna, a partir de 1.
    pub coluna: u32,
    /// `error` | `warning`.
    pub severidade: String,
    /// Código (`CS0103`, `EVS0003`...).
    pub codigo: String,
    /// Mensagem.
    pub mensagem: String,
}

impl std::fmt::Display for ScriptDiagnostic {
    /// `arquivo(linha,coluna): severidade código: mensagem` (como o compilador C#).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}({},{}): {} {}: {}",
            self.arquivo, self.linha, self.coluna, self.severidade, self.codigo, self.mensagem
        )
    }
}

/// Estado dos scripts reportado pelo host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptStatus {
    /// Nome do host (vazio = nenhum host reportou ainda).
    pub host: String,
    /// `ok` | `error` (vazio = nenhum host reportou ainda).
    pub estado: String,
    /// Scripts carregados.
    pub scripts: Vec<String>,
    /// Diagnósticos da última compilação.
    pub diagnosticos: Vec<ScriptDiagnostic>,
    /// Duração da última carga, ms.
    pub ultima_recarga_ms: i64,
    /// Recargas feitas.
    pub recargas: u32,
    /// Scripts que pesam no passo agora: nome e pior tick da última conta, µs.
    pub pesados: Vec<(String, u32)>,
}

impl ScriptStatus {
    /// Há erro de compilação.
    pub fn has_errors(&self) -> bool {
        self.estado == "error" || self.diagnosticos.iter().any(|d| d.severidade == "error")
    }
}

/// Procura o executável do host: `EVENGIA_SCRIPTHOST`, ao lado do executável atual ou em `scripthost/`
/// ali (ou na pasta acima, para exemplos e testes do cargo) ou, em desenvolvimento, a saída de compilação em
/// `scripting/src/Evengia.ScriptHost/bin/*/net10.0/` da árvore de que o executável foi compilado (a mais
/// recente dela; nunca a de outra árvore).
pub fn find_script_host() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV_SCRIPTHOST) {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
        tracing::warn!(
            "{ENV_SCRIPTHOST} aponta para '{}', que não existe",
            p.display()
        );
    }
    let nomes = if cfg!(windows) {
        ["evengia-scripthost.exe", "evengia-scripthost.dll"]
    } else {
        ["evengia-scripthost", "evengia-scripthost.dll"]
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(c) = host_perto(&exe, &nomes)
    {
        return Some(c);
    }
    let bin = pastas::desenvolvimento::repositorio()?.join("scripting/src/Evengia.ScriptHost/bin");
    let mut achados: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for c in std::fs::read_dir(&bin).ok()?.flatten() {
        for n in nomes {
            let p = c.path().join("net10.0").join(n);
            if let Ok(m) = p.metadata() {
                achados.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), p));
                break;
            }
        }
    }
    achados.sort();
    achados.pop().map(|(_, p)| p)
}

/// O host na pasta do executável ou na de cima, solto ou em `scripthost/`.
fn host_perto(exe: &Path, nomes: &[&str]) -> Option<PathBuf> {
    exe.ancestors()
        .skip(1)
        .take(2)
        .flat_map(|p| [p.to_path_buf(), p.join("scripthost")])
        .flat_map(|p| nomes.iter().map(move |n| p.join(n)))
        .find(|c| c.is_file())
}

/// Processo do host de scripts.
#[derive(Debug)]
pub struct ScriptHostProcess {
    filho: Child,
    entrada: Option<ChildStdin>,
    exe: PathBuf,
    pasta: PathBuf,
    iniciado: Instant,
}

impl ScriptHostProcess {
    /// Sobe o host: `--engine <endereço> --chave-stdin --scripts <pasta> --parent-pid <este processo>`,
    /// com a chave da API na primeira linha da entrada padrão, que outros processos não leem. A
    /// saída do host aparece nos logs do terminal (as linhas de nível info para cima ele mesmo
    /// manda pelo `Engine.Log`).
    pub fn spawn(exe: &Path, acesso: &Acesso, pasta_scripts: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(pasta_scripts)?;
        let mut cmd = if exe
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        {
            let mut c = Command::new("dotnet");
            c.arg(exe);
            c
        } else {
            Command::new(exe)
        };
        cmd.arg("--engine")
            .arg(&acesso.endereco)
            .arg("--chave-stdin")
            .arg("--scripts")
            .arg(pasta_scripts)
            .arg("--parent-pid")
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // o jogo pronto não tem console: sem isto o host abriria uma janela preta
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut filho = cmd.spawn()?;
        // A saída padrão do host repete o que ele já manda pelo `Engine.Log` (fica em depuração);
        // a saída de erro (falha ao subir, exceções do runtime .NET) aparece como aviso.
        let saidas: [(Option<Box<dyn std::io::Read + Send>>, bool); 2] = [
            (
                filho
                    .stdout
                    .take()
                    .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
                false,
            ),
            (
                filho
                    .stderr
                    .take()
                    .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
                true,
            ),
        ];
        for (leitor, erro) in saidas {
            let Some(leitor) = leitor else {
                continue;
            };
            std::thread::Builder::new()
                .name("evengia-scripthost-saida".into())
                .spawn(move || {
                    for linha in BufReader::new(leitor).lines().map_while(Result::ok) {
                        if linha.trim().is_empty() {
                            continue;
                        }
                        if erro {
                            tracing::warn!(target: ALVO_JA_REGISTRADO, "[scripthost] {linha}");
                        } else {
                            tracing::debug!(target: ALVO_JA_REGISTRADO, "[scripthost] {linha}");
                        }
                    }
                })?;
        }
        let mut entrada = filho.stdin.take();
        if let Some(e) = &mut entrada
            && let Err(x) = writeln!(e, "{}", acesso.chave.texto()).and_then(|()| e.flush())
        {
            let _ = filho.kill();
            let _ = filho.wait();
            return Err(x);
        }
        tracing::info!(
            "host de scripts iniciado (pid {}): {} --scripts {}",
            filho.id(),
            exe.display(),
            pasta_scripts.display()
        );
        Ok(Self {
            filho,
            entrada,
            exe: exe.to_path_buf(),
            pasta: pasta_scripts.to_path_buf(),
            iniciado: Instant::now(),
        })
    }

    /// Pid do processo.
    pub fn pid(&self) -> u32 {
        self.filho.id()
    }

    /// Executável.
    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// Pasta de scripts.
    pub fn scripts_dir(&self) -> &Path {
        &self.pasta
    }

    /// Há quanto tempo foi iniciado.
    pub fn uptime(&self) -> Duration {
        self.iniciado.elapsed()
    }

    /// Ainda rodando.
    pub fn is_running(&mut self) -> bool {
        matches!(self.filho.try_wait(), Ok(None))
    }

    /// Manda um comando de console (`recarregar`, `estado`, `sair`).
    pub fn command(&mut self, linha: &str) -> std::io::Result<()> {
        match self.entrada.as_mut() {
            Some(e) => {
                writeln!(e, "{linha}")?;
                e.flush()
            }
            None => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "entrada do host fechada",
            )),
        }
    }

    /// Encerra: pede `sair`, espera até `prazo` e mata se ainda estiver rodando.
    pub fn stop(&mut self, prazo: Duration) {
        if !self.is_running() {
            return;
        }
        let _ = self.command("sair");
        self.entrada = None;
        let fim = Instant::now() + prazo;
        while Instant::now() < fim {
            if !self.is_running() {
                tracing::info!("host de scripts encerrado");
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.filho.kill();
        let _ = self.filho.wait();
        tracing::info!("host de scripts encerrado à força");
    }
}

impl Drop for ScriptHostProcess {
    fn drop(&mut self) {
        self.stop(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn acha_o_host_solto_ou_na_pasta_dele() {
        let raiz = std::env::temp_dir().join(format!("evengia-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let (bin, sub) = (raiz.join("bin"), raiz.join("bin/scripthost"));
        std::fs::create_dir_all(&sub).unwrap();
        let exe = bin.join("jogo.exe");
        assert_eq!(host_perto(&exe, &["host.exe"]), None);
        std::fs::write(sub.join("host.exe"), "").unwrap();
        assert_eq!(host_perto(&exe, &["host.exe"]), Some(sub.join("host.exe")));
        // ao lado do executável vale antes
        std::fs::write(bin.join("host.exe"), "").unwrap();
        assert_eq!(host_perto(&exe, &["host.exe"]), Some(bin.join("host.exe")));
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
