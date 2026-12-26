//! Registro do servidor MCP nos programas de IA de linha de comando: Claude Code, Codex e Grok. Cada um
//! guarda os servidores no seu arquivo; aqui só entra e sai a parte da Evengia, com cópia de
//! segurança, e o resto do arquivo fica como está, byte a byte no JSON e com os comentários no TOML.
//!
//! Formatos conferidos na documentação de cada um (dezembro de 2026):
//! - Claude Code: `mcpServers` em `~/.claude.json` (ou `$CLAUDE_CONFIG_DIR/.claude.json`),
//!   <https://code.claude.com/docs/en/mcp>;
//! - Codex: `[mcp_servers.<nome>]` em `~/.codex/config.toml` (ou `$CODEX_HOME`),
//!   <https://learn.chatgpt.com/docs/extend/mcp>;
//! - Grok: `[mcp_servers.<nome>]` em `~/.grok/config.toml` (ou `$GROK_HOME`),
//!   <https://docs.x.ai/build/features/mcp-servers>.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use toml_edit::{DocumentMut, Item, Table, value};

/// Nome do servidor nos programas.
pub const NOME: &str = "evengia";
/// Cópias de segurança guardadas por arquivo.
const COPIAS: usize = 5;
/// Abrir a engine e a lista de ferramentas pode passar do prazo padrão do Codex (10 s).
const PRAZO_INICIO_S: i64 = 60;
/// Ferramentas que esperam uma tarefa passam do prazo padrão do Codex (60 s).
const PRAZO_FERRAMENTA_S: i64 = 900;

/// Programa que fala MCP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Programa {
    /// Claude Code.
    Claude,
    /// Codex CLI.
    Codex,
    /// Grok CLI.
    Grok,
}

/// Problema ao mexer na configuração.
#[derive(Debug, thiserror::Error)]
pub enum ErroRegistro {
    /// Leitura ou escrita.
    #[error("{caminho}: {origem}")]
    Io {
        /// Arquivo.
        caminho: String,
        /// Causa.
        #[source]
        origem: std::io::Error,
    },
    /// O arquivo não está no formato esperado; nada foi mudado.
    #[error("{caminho} não foi mudado: {motivo}")]
    Formato {
        /// Arquivo.
        caminho: String,
        /// O que há de errado.
        motivo: String,
    },
    /// O programa gravou o arquivo enquanto ele era editado; nada foi mudado.
    #[error("{0} mudou enquanto era editado; tente de novo")]
    Mudou(String),
}

/// Como o programa chega ao servidor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ligacao {
    /// Ele abre o processo e fala por stdin/stdout.
    Stdio {
        /// Executável.
        comando: String,
        /// Argumentos.
        args: Vec<String>,
    },
    /// Servidor HTTP já no ar (o do editor).
    Http {
        /// Endereço.
        url: String,
    },
}

impl std::fmt::Display for Ligacao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ligacao::Stdio { comando, args } => {
                f.write_str(&citar(comando))?;
                args.iter().try_for_each(|a| write!(f, " {}", citar(a)))
            }
            Ligacao::Http { url } => f.write_str(url),
        }
    }
}

/// Aspas em volta de um argumento com espaço (serve no cmd, no PowerShell e no bash).
fn citar(a: &str) -> String {
    if a.is_empty() || a.contains([' ', '(', ')', '&', ';']) {
        format!("\"{a}\"")
    } else {
        a.to_string()
    }
}

impl Ligacao {
    /// `comando` (o `evengia-mcp`) seguindo o editor aberto, com estes perfis de ferramentas.
    pub fn do_editor(comando: String, perfis: &crate::Perfis) -> Self {
        let mut args = vec!["--editor".to_string()];
        if !perfis.completo() {
            args.extend(["--perfil".into(), perfis.to_string()]);
        }
        Ligacao::Stdio { comando, args }
    }

    /// O `evengia-mcp` ao lado do executável atual, seguindo o editor aberto.
    pub fn padrao(perfis: &crate::Perfis) -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let pasta = exe.parent()?;
        let nome = format!("evengia-mcp{}", std::env::consts::EXE_SUFFIX);
        // exemplos e testes do cargo ficam numa subpasta
        [Some(pasta), pasta.parent()]
            .into_iter()
            .flatten()
            .map(|p| p.join(&nome))
            .find(|p| p.is_file())
            .map(|p| Self::do_editor(crate::sandbox::caminho_exibicao(&p), perfis))
    }

    /// O executável existe (stdio); HTTP não é conferido.
    pub fn existe(&self) -> bool {
        match self {
            Ligacao::Stdio { comando, .. } => {
                let p = Path::new(comando);
                !p.is_absolute() || p.is_file()
            }
            Ligacao::Http { .. } => true,
        }
    }
}

impl Programa {
    /// Todos.
    pub const TODOS: [Programa; 3] = [Programa::Claude, Programa::Codex, Programa::Grok];

    /// Nome na linha de comando.
    pub fn chave(self) -> &'static str {
        match self {
            Programa::Claude => "claude",
            Programa::Codex => "codex",
            Programa::Grok => "grok",
        }
    }

    /// Nome de exibição.
    pub fn nome(self) -> &'static str {
        match self {
            Programa::Claude => "Claude Code",
            Programa::Codex => "Codex",
            Programa::Grok => "Grok",
        }
    }

    /// Perfis que servem melhor a cada um. O Claude Code e o Grok guardam as ferramentas e só trazem as
    /// que o modelo procura; no Codex, a lista inteira vai no contexto.
    pub fn perfis(self) -> crate::Perfis {
        match self {
            Programa::Codex => crate::Perfis::um(crate::Perfil::Essencial),
            _ => crate::Perfis::default(),
        }
    }

    /// Pelo nome na linha de comando.
    pub fn de_chave(s: &str) -> Option<Self> {
        Self::TODOS.into_iter().find(|p| p.chave() == s)
    }

    /// Variável que muda a pasta de configuração.
    pub fn variavel(self) -> &'static str {
        match self {
            Programa::Claude => "CLAUDE_CONFIG_DIR",
            Programa::Codex => "CODEX_HOME",
            Programa::Grok => "GROK_HOME",
        }
    }

    /// Arquivo de configuração dentro de uma pasta de configuração.
    pub fn arquivo_em(self, pasta: &Path) -> PathBuf {
        pasta.join(match self {
            Programa::Claude => ".claude.json",
            _ => "config.toml",
        })
    }

    /// Arquivos de configuração possíveis neste computador, o em uso primeiro: o da variável de ambiente,
    /// o padrão e, no Claude Code, os de outras contas (`~/.claude-*`).
    pub fn arquivos(self) -> Vec<PathBuf> {
        let var = std::env::var_os(self.variavel()).filter(|v| !v.is_empty());
        dirs::home_dir().map_or_else(Vec::new, |c| self.arquivos_em(&c, var))
    }

    fn arquivos_em(self, casa: &Path, variavel: Option<OsString>) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = variavel
            .map(|p| self.arquivo_em(Path::new(&p)))
            .into_iter()
            .collect();
        v.push(match self {
            Programa::Claude => casa.join(".claude.json"),
            Programa::Codex => casa.join(".codex/config.toml"),
            Programa::Grok => casa.join(".grok/config.toml"),
        });
        if self == Programa::Claude {
            let mut outras: Vec<PathBuf> = std::fs::read_dir(casa)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with(".claude"))
                .map(|e| e.path().join(".claude.json"))
                .filter(|p| p.is_file())
                .collect();
            outras.sort();
            v.extend(outras);
        }
        let mut unicos: Vec<PathBuf> = Vec::new();
        for p in v {
            if !unicos.contains(&p) {
                unicos.push(p);
            }
        }
        unicos
    }

    /// Executável instalado, pelo PATH e pelos lugares onde os instaladores o põem.
    pub fn executavel(self) -> Option<PathBuf> {
        let nomes: &[&str] = if cfg!(windows) {
            &["exe", "cmd"]
        } else {
            &[""]
        };
        let casa = dirs::home_dir().unwrap_or_default();
        let mut pastas: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        pastas.push(casa.join(".local/bin"));
        pastas.push(casa.join(format!(".{}/bin", self.chave())));
        if let Some(local) = dirs::data_local_dir() {
            pastas.push(local.join("Programs/OpenAI/Codex/bin"));
        }
        if let Some(d) = dirs::config_dir() {
            pastas.push(d.join("npm"));
        }
        pastas
            .iter()
            .flat_map(|p| {
                nomes.iter().map(|e| {
                    let mut f = p.join(self.chave());
                    if !e.is_empty() {
                        f.set_extension(e);
                    }
                    f
                })
            })
            .find(|p| p.is_file())
    }

    /// O comando que o usuário rodaria para registrar à mão, pela CLI do próprio programa.
    pub fn comando_manual(self, l: &Ligacao) -> String {
        match (self, l) {
            (Programa::Claude, Ligacao::Stdio { .. }) => {
                format!("claude mcp add --scope user {NOME} -- {l}")
            }
            (Programa::Claude, Ligacao::Http { url }) => {
                format!("claude mcp add --scope user --transport http {NOME} {url}")
            }
            (Programa::Codex, Ligacao::Stdio { .. }) => format!("codex mcp add {NOME} -- {l}"),
            (Programa::Codex, Ligacao::Http { url }) => {
                format!("codex mcp add {NOME} --url {url}")
            }
            (Programa::Grok, Ligacao::Stdio { .. }) => format!("grok mcp add {NOME} -- {l}"),
            (Programa::Grok, Ligacao::Http { url }) => {
                format!("grok mcp add --transport http {NOME} {url}")
            }
        }
    }

    /// Argumentos do comando do programa que lista os servidores e, se ele fizer isso, testa a ligação.
    /// Não usa modelo.
    pub fn comando_de_teste(self) -> &'static [&'static str] {
        match self {
            Programa::Claude => &["mcp", "get", NOME],
            Programa::Codex => &["mcp", "get", NOME],
            Programa::Grok => &["mcp", "doctor", NOME],
        }
    }

    /// Roda [`Self::comando_de_teste`] sobre este arquivo de configuração e devolve o que o programa disse.
    /// `Ok(false, ..)` = ele respondeu com erro.
    pub fn testar(self, arquivo: &Path) -> Result<(bool, String), String> {
        let exe = self
            .executavel()
            .ok_or_else(|| format!("{} não está instalado", self.nome()))?;
        let mut c = sem_janela(&exe);
        c.args(self.comando_de_teste());
        let padrao = dirs::home_dir().and_then(|h| self.arquivos_em(&h, None).into_iter().next());
        if padrao.as_deref() == Some(arquivo) {
            c.env_remove(self.variavel());
        } else if let Some(pasta) = arquivo.parent() {
            c.env(self.variavel(), pasta);
        }
        rodar(c, Duration::from_secs(90))
    }

    /// Como a Evengia está registrada no arquivo (`None` = não está).
    pub fn ler(self, arquivo: &Path) -> Result<Option<Ligacao>, ErroRegistro> {
        let texto = ler_texto(arquivo)?;
        if texto.trim().is_empty() {
            return Ok(None);
        }
        let formato = |motivo: String| ErroRegistro::Formato {
            caminho: arquivo.display().to_string(),
            motivo,
        };
        match self {
            Programa::Claude => {
                let v: Value =
                    serde_json::from_str(sem_bom(&texto)).map_err(|e| formato(e.to_string()))?;
                let Some(s) = v.pointer("/mcpServers").and_then(|m| m.get(NOME)) else {
                    return Ok(None);
                };
                Ok(ligacao(
                    s.get("url").and_then(Value::as_str),
                    s.get("command").and_then(Value::as_str),
                    s.get("args").and_then(Value::as_array).map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    }),
                ))
            }
            _ => {
                let d: DocumentMut = sem_bom(&texto)
                    .parse()
                    .map_err(|e: toml_edit::TomlError| formato(e.to_string()))?;
                let Some(s) = d.get("mcp_servers").and_then(|m| m.get(NOME)) else {
                    return Ok(None);
                };
                Ok(ligacao(
                    s.get("url").and_then(Item::as_str),
                    s.get("command").and_then(Item::as_str),
                    s.get("args").and_then(Item::as_array).map(|a| {
                        a.iter()
                            .filter_map(toml_edit::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    }),
                ))
            }
        }
    }

    /// Registra ou atualiza. Devolve a cópia de segurança, se o arquivo já existia e mudou. Do que já
    /// houver no registro da Evengia, só a ligação muda.
    pub fn registrar(self, arquivo: &Path, l: &Ligacao) -> Result<Option<PathBuf>, ErroRegistro> {
        self.mudar(arquivo, Some(l))
    }

    /// Tira o registro. Sem ele, não mexe no arquivo.
    pub fn remover(self, arquivo: &Path) -> Result<Option<PathBuf>, ErroRegistro> {
        self.mudar(arquivo, None)
    }

    fn mudar(
        self,
        arquivo: &Path,
        novo: Option<&Ligacao>,
    ) -> Result<Option<PathBuf>, ErroRegistro> {
        // um link simbólico (dotfiles) continua link: muda o arquivo de verdade
        let real = std::fs::canonicalize(arquivo).unwrap_or_else(|_| arquivo.to_path_buf());
        let antes = ler_texto(&real)?;
        let (bom, corpo) = match antes.strip_prefix('\u{feff}') {
            Some(r) => ("\u{feff}", r),
            None => ("", antes.as_str()),
        };
        let depois = match self {
            Programa::Claude => mudar_json(corpo, novo),
            _ => mudar_toml(corpo, novo),
        }
        .map_err(|motivo| ErroRegistro::Formato {
            caminho: arquivo.display().to_string(),
            motivo,
        })?;
        if depois == corpo {
            return Ok(None);
        }
        gravar(&real, &antes, &format!("{bom}{depois}"))
    }
}

fn sem_bom(t: &str) -> &str {
    t.strip_prefix('\u{feff}').unwrap_or(t)
}

fn ligacao(url: Option<&str>, comando: Option<&str>, args: Option<Vec<String>>) -> Option<Ligacao> {
    match (url, comando) {
        (Some(u), _) => Some(Ligacao::Http { url: u.to_string() }),
        (None, Some(c)) => Some(Ligacao::Stdio {
            comando: c.to_string(),
            args: args.unwrap_or_default(),
        }),
        (None, None) => None,
    }
}

fn io_em(p: &Path) -> impl FnOnce(std::io::Error) -> ErroRegistro + '_ {
    move |origem| ErroRegistro::Io {
        caminho: p.display().to_string(),
        origem,
    }
}

/// Texto do arquivo; vazio se não existe.
fn ler_texto(p: &Path) -> Result<String, ErroRegistro> {
    match std::fs::read_to_string(p) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(io_em(p)(e)),
    }
}

/// Copia o arquivo de agora e troca pelo novo de uma vez.
fn gravar(p: &Path, antes: &str, depois: &str) -> Result<Option<PathBuf>, ErroRegistro> {
    if let Some(pasta) = p.parent() {
        std::fs::create_dir_all(pasta).map_err(io_em(pasta))?;
    }
    let nome = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let copia = if p.is_file() {
        let prefixo = format!("{nome}.evengia-");
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let copia = p.with_file_name(format!("{prefixo}{ms}.bak"));
        // `copy` leva as permissões: estes arquivos podem guardar chaves
        std::fs::copy(p, &copia).map_err(io_em(&copia))?;
        apagar_copias_velhas(p, &prefixo);
        Some(copia)
    } else {
        None
    };
    let tmp = p.with_file_name(format!("{nome}.evengia-{}.tmp", std::process::id()));
    let r = (|| {
        if p.is_file() {
            // herda as permissões do original
            std::fs::copy(p, &tmp).map_err(io_em(&tmp))?;
        }
        std::fs::write(&tmp, depois).map_err(io_em(&tmp))?;
        // o programa pode estar aberto e gravar o mesmo arquivo
        if ler_texto(p)? != antes {
            return Err(ErroRegistro::Mudou(p.display().to_string()));
        }
        std::fs::rename(&tmp, p).map_err(io_em(p))
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map(|()| copia)
}

/// Deixa só as [`COPIAS`] mais novas das cópias feitas aqui.
fn apagar_copias_velhas(p: &Path, prefixo: &str) {
    let Some(pasta) = p.parent() else { return };
    let mut v: Vec<(u128, PathBuf)> = std::fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let ms = n
                .strip_prefix(prefixo)?
                .strip_suffix(".bak")?
                .parse()
                .ok()?;
            Some((ms, e.path()))
        })
        .collect();
    v.sort();
    let sobra = v.len().saturating_sub(COPIAS);
    for (_, f) in v.into_iter().take(sobra) {
        let _ = std::fs::remove_file(f);
    }
}

/// Comando sem janela de console no Windows.
fn sem_janela(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// Roda até o fim ou até o prazo; devolve se saiu com sucesso e o que escreveu.
fn rodar(mut c: Command, prazo: Duration) -> Result<(bool, String), String> {
    let mut filho = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (tx, rx) = channel();
    let saidas: [Option<Box<dyn Read + Send>>; 2] = [
        filho.stdout.take().map(|s| Box::new(s) as _),
        filho.stderr.take().map(|s| Box::new(s) as _),
    ];
    for (i, s) in saidas.into_iter().enumerate() {
        let (tx, Some(mut s)) = (tx.clone(), s) else {
            continue;
        };
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = s.read_to_end(&mut b);
            let _ = tx.send((i, String::from_utf8_lossy(&b).into_owned()));
        });
    }
    drop(tx);
    let fim = Instant::now() + prazo;
    let ok = loop {
        match filho.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s.success(),
            None if Instant::now() > fim => {
                let _ = filho.kill();
                let _ = filho.wait();
                return Err(format!("sem resposta em {} s", prazo.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    // um neto que herdou a saída não pode prender a leitura
    let mut partes = [String::new(), String::new()];
    while let Ok((i, t)) = rx.recv_timeout(Duration::from_secs(2)) {
        partes[i] = t;
    }
    let texto = partes.join("\n");
    Ok((ok, texto.trim().to_string()))
}

/// Fala com o servidor como um programa de IA falaria, até a lista de ferramentas. Serve para saber se a
/// ligação está boa mesmo sem o programa instalado. Devolve quantas ferramentas há.
pub fn conferir(l: &Ligacao) -> Result<usize, String> {
    let (comando, args) = match l {
        Ligacao::Stdio { comando, args } => (comando, args),
        Ligacao::Http { url } => {
            return Err(format!(
                "{url} só responde com o editor aberto; use a ligação por processo (stdio) para não depender disso"
            ));
        }
    };
    let mut filho = sem_janela(Path::new(comando))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{comando}: {e}"))?;
    let (tx, rx) = channel();
    if let Some(saida) = filho.stdout.take() {
        std::thread::spawn(move || {
            for linha in BufReader::new(saida).lines().map_while(Result::ok) {
                if tx.send(linha).is_err() {
                    break;
                }
            }
        });
    }
    let r = (|| {
        let mut entrada = filho.stdin.take().ok_or("sem entrada")?;
        let mut enviar = |v: Value| writeln!(entrada, "{v}").map_err(|e| e.to_string());
        enviar(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": crate::protocol::VERSAO_REFERENCIA, "capabilities": {},
            "clientInfo": { "name": "evengia-registro", "version": env!("CARGO_PKG_VERSION") }
        } }),
        )?;
        esperar(&rx, 1)?;
        enviar(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
        enviar(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))?;
        let r = esperar(&rx, 2)?;
        Ok(r.pointer("/result/tools")
            .and_then(Value::as_array)
            .map_or(0, Vec::len))
    })();
    // a entrada já fechou: ele sai sozinho; se não, é encerrado
    let fim = Instant::now() + Duration::from_secs(3);
    while Instant::now() < fim && matches!(filho.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = filho.kill();
    let _ = filho.wait();
    r
}

fn esperar(rx: &std::sync::mpsc::Receiver<String>, id: u64) -> Result<Value, String> {
    let fim = Instant::now() + Duration::from_secs(60);
    loop {
        let resta = fim.saturating_duration_since(Instant::now());
        let linha = rx
            .recv_timeout(resta)
            .map_err(|_| "o servidor não respondeu".to_string())?;
        let Ok(v) = serde_json::from_str::<Value>(&linha) else {
            continue;
        };
        if v.get("id").and_then(Value::as_u64) == Some(id) {
            return match v.pointer("/error/message").and_then(Value::as_str) {
                Some(e) => Err(e.to_string()),
                None => Ok(v),
            };
        }
    }
}

// --- TOML -------------------------------------------------------------------------------------

fn mudar_toml(texto: &str, novo: Option<&Ligacao>) -> Result<String, String> {
    let mut d: DocumentMut = texto
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let Some(l) = novo else {
        let Some(m) = d.get_mut("mcp_servers").and_then(Item::as_table_like_mut) else {
            return Ok(texto.to_string());
        };
        if m.remove(NOME).is_none() {
            return Ok(texto.to_string());
        }
        // uma tabela que só existia para a Evengia sai junto
        if m.is_empty() {
            d.remove("mcp_servers");
        }
        return Ok(d.to_string());
    };
    let servidores = d.entry("mcp_servers").or_insert_with(|| {
        let mut t = Table::new();
        t.set_implicit(true);
        Item::Table(t)
    });
    let servidores = servidores
        .as_table_like_mut()
        .ok_or("`mcp_servers` não é uma tabela")?;
    let s = servidores
        .entry(NOME)
        .or_insert_with(|| Item::Table(Table::new()));
    let s = s
        .as_table_like_mut()
        .ok_or("`mcp_servers.evengia` não é uma tabela")?;
    match l {
        Ligacao::Stdio { comando, args } => {
            s.remove("url");
            trocar(s, "command", value(comando.as_str()));
            trocar(s, "args", value(args.iter().collect::<toml_edit::Array>()));
        }
        Ligacao::Http { url } => {
            s.remove("command");
            s.remove("args");
            trocar(s, "url", value(url.as_str()));
        }
    }
    for (chave, prazo) in [
        ("startup_timeout_sec", PRAZO_INICIO_S),
        ("tool_timeout_sec", PRAZO_FERRAMENTA_S),
    ] {
        if s.get(chave).is_none() {
            s.insert(chave, value(prazo));
        }
    }
    Ok(d.to_string())
}

/// Troca o valor sem mexer no comentário da linha; igual, não toca.
fn trocar(t: &mut dyn toml_edit::TableLike, chave: &str, novo: Item) {
    let igual = t.get(chave).is_some_and(|x| {
        x.to_string()
            .split_whitespace()
            .eq(novo.to_string().split_whitespace())
    });
    if igual {
        return;
    }
    let enfeite = t
        .get(chave)
        .and_then(Item::as_value)
        .map(|v| v.decor().clone());
    t.insert(chave, novo);
    if let (Some(e), Some(v)) = (enfeite, t.get_mut(chave).and_then(Item::as_value_mut)) {
        *v.decor_mut() = e;
    }
}

// --- JSON -------------------------------------------------------------------------------------

/// Um campo de um objeto: a chave e onde estão, no texto, a chave e o valor.
struct Campo {
    chave: String,
    inicio: usize,
    valor: std::ops::Range<usize>,
}

/// Campos do objeto que começa em `abre` (posição do `{`) e a posição do `}`. O texto já passou pelo
/// `serde_json`: aqui só se acham as posições.
fn campos(t: &str, abre: usize) -> Option<(Vec<Campo>, usize)> {
    let b = t.as_bytes();
    let vazio = |mut i: usize| {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    };
    let mut v = Vec::new();
    let mut i = vazio(abre + 1);
    while *b.get(i)? != b'}' {
        let fim = fim_do_valor(b, i)?;
        let chave: String = serde_json::from_str(&t[i..fim]).ok()?;
        let dois = vazio(fim);
        if *b.get(dois)? != b':' {
            return None;
        }
        let ini = vazio(dois + 1);
        let z = fim_do_valor(b, ini)?;
        v.push(Campo {
            chave,
            inicio: i,
            valor: ini..z,
        });
        i = vazio(z);
        if *b.get(i)? == b',' {
            i = vazio(i + 1);
        }
    }
    Some((v, i))
}

/// Fim (exclusivo) do valor JSON que começa em `i`.
fn fim_do_valor(b: &[u8], mut i: usize) -> Option<usize> {
    let mut nivel = 0usize;
    loop {
        match *b.get(i)? {
            b'"' => {
                i += 1;
                while *b.get(i)? != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'{' | b'[' => {
                nivel += 1;
                i += 1;
                continue;
            }
            b'}' | b']' => {
                nivel = nivel.checked_sub(1)?;
                i += 1;
            }
            b',' | b':' | b' ' | b'\n' | b'\r' | b'\t' if nivel > 0 => {
                i += 1;
                continue;
            }
            _ => {
                while b.get(i).is_some_and(|c| {
                    !matches!(c, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t')
                }) {
                    i += 1;
                }
            }
        }
        if nivel == 0 {
            return Some(i);
        }
    }
}

/// O registro da Evengia no Claude Code, por cima do que já houver.
fn servidor_json(atual: Option<&Value>, l: &Ligacao) -> Value {
    let mut o: Map<String, Value> = atual
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match l {
        Ligacao::Stdio { comando, args } => {
            o.remove("url");
            o.remove("headers");
            o.insert("type".into(), json!("stdio"));
            o.insert("command".into(), json!(comando));
            o.insert("args".into(), json!(args));
        }
        Ligacao::Http { url } => {
            for k in ["command", "args", "env"] {
                o.remove(k);
            }
            o.insert("type".into(), json!("http"));
            o.insert("url".into(), json!(url));
        }
    }
    Value::Object(o)
}

/// Texto de um valor com o recuo do lugar onde entra.
fn recuado(v: &Value, recuo: usize) -> String {
    serde_json::to_string_pretty(v)
        .unwrap_or_default()
        .replace('\n', &format!("\n{}", " ".repeat(recuo)))
}

fn mudar_json(texto: &str, novo: Option<&Ligacao>) -> Result<String, String> {
    if texto.trim().is_empty() {
        return Ok(match novo {
            Some(l) => {
                let v = json!({ "mcpServers": { NOME: servidor_json(None, l) } });
                serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
            }
            None => texto.to_string(),
        });
    }
    let antes: Value = serde_json::from_str(texto).map_err(|e| e.to_string())?;
    if !antes.is_object() {
        return Err("o conteúdo não é um objeto JSON".into());
    }
    if antes.get("mcpServers").is_some_and(|m| !m.is_object()) {
        return Err("`mcpServers` não é um objeto".into());
    }
    let atual = antes.pointer("/mcpServers").and_then(|m| m.get(NOME));
    let mut esperado = antes.clone();
    let desejado = novo.map(|l| servidor_json(atual, l));
    if desejado.as_ref() == atual {
        return Ok(texto.to_string());
    }
    if let Some(d) = &desejado {
        esperado["mcpServers"][NOME] = d.clone();
    } else if let Some(m) = esperado["mcpServers"].as_object_mut() {
        m.remove(NOME);
    }
    let perdido = || "não foi possível localizar `mcpServers` no texto".to_string();
    let abre = texto.find('{').ok_or_else(perdido)?;
    let (raiz, fecha) = campos(texto, abre).ok_or_else(perdido)?;
    // com chave repetida vale a última, como no JavaScript e no serde
    let servidores = raiz.iter().rev().find(|c| c.chave == "mcpServers");
    let depois = match (servidores, &desejado) {
        (None, Some(d)) => inserir(
            texto,
            &raiz,
            fecha,
            2,
            &format!(
                "\"mcpServers\": {{\n    \"{NOME}\": {}\n  }}",
                recuado(d, 4)
            ),
        ),
        (Some(s), _) => {
            let (dentro, fecha) = campos(texto, s.valor.start).ok_or_else(perdido)?;
            let meu = dentro.iter().rposition(|c| c.chave == NOME);
            match (meu, &desejado) {
                (Some(i), Some(d)) => {
                    let v = &dentro[i].valor;
                    format!("{}{}{}", &texto[..v.start], recuado(d, 4), &texto[v.end..])
                }
                (Some(i), None) => {
                    // sai com a vírgula que o separa do vizinho
                    let (a, z) = if let Some(p) = dentro.get(i + 1) {
                        (dentro[i].inicio, p.inicio)
                    } else if i > 0 {
                        (dentro[i - 1].valor.end, dentro[i].valor.end)
                    } else {
                        (s.valor.start + 1, fecha)
                    };
                    format!("{}{}", &texto[..a], &texto[z..])
                }
                (None, Some(d)) => inserir(
                    texto,
                    &dentro,
                    fecha,
                    4,
                    &format!("\"{NOME}\": {}", recuado(d, 4)),
                ),
                (None, None) => texto.to_string(),
            }
        }
        (None, None) => texto.to_string(),
    };
    // a edição é no texto: só vale se o resto continuar exatamente igual
    match serde_json::from_str::<Value>(&depois) {
        Ok(v) if v == esperado => Ok(depois),
        _ => Err("a edição não daria o resultado esperado".into()),
    }
}

/// Acrescenta um campo no fim de um objeto.
fn inserir(texto: &str, campos: &[Campo], fecha: usize, recuo: usize, novo: &str) -> String {
    let espaco = " ".repeat(recuo);
    match campos.last() {
        Some(u) => format!(
            "{},\n{espaco}{novo}{}",
            &texto[..u.valor.end],
            &texto[u.valor.end..]
        ),
        None => format!(
            "{}\n{espaco}{novo}\n{}{}",
            texto[..fecha].trim_end(),
            " ".repeat(recuo.saturating_sub(2)),
            &texto[fecha..]
        ),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn stdio() -> Ligacao {
        Ligacao::Stdio {
            comando: r"C:\Studio Evengia\bin\evengia-mcp.exe".into(),
            args: vec!["--editor".into()],
        }
    }

    fn http() -> Ligacao {
        Ligacao::Http {
            url: "http://127.0.0.1:47961/mcp".into(),
        }
    }

    struct Pasta(PathBuf);
    impl Pasta {
        fn nova(nome: &str) -> Self {
            let p = std::env::temp_dir()
                .join(format!("evengia-registro-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CLAUDE: &str = r#"{
  "numStartups": 12,
  "tipsHistory": { "a\"b}": 1, "x": [1, {"y": "]"}] },
  "mcpServers": {
    "outro": { "command": "npx", "args": ["-y", "x"], "env": {"K": "v"} }
  },
  "projects": {"C:/x": {"mcpServers": {"evengia": {"command": "local"}}}},
  "ultimo": 1.50
}
"#;

    const CODEX: &str = "# minhas preferências\nmodel = \"gpt\"  # o de sempre\n\n[mcp_servers.outro]\ncommand = \"npx\"\n\n[tui]\ntheme = \"escuro\"\n";

    #[test]
    fn json_registra_atualiza_e_remove_sem_tocar_no_resto() {
        let com = mudar_json(CLAUDE, Some(&stdio())).unwrap();
        let v: Value = serde_json::from_str(&com).unwrap();
        assert_eq!(v["mcpServers"]["evengia"]["args"][0], "--editor");
        assert_eq!(
            v["projects"]["C:/x"]["mcpServers"]["evengia"]["command"],
            "local"
        );
        assert!(com.contains("\"ultimo\": 1.50") && com.contains(r#"{ "a\"b}": 1, "x""#));
        // registrar de novo não muda nada
        assert_eq!(mudar_json(&com, Some(&stdio())).unwrap(), com);
        let h = mudar_json(&com, Some(&http())).unwrap();
        let v: Value = serde_json::from_str(&h).unwrap();
        assert_eq!(
            v["mcpServers"]["evengia"],
            json!({ "type": "http", "url": "http://127.0.0.1:47961/mcp" })
        );
        // remover volta ao original, byte a byte
        assert_eq!(mudar_json(&com, None).unwrap(), CLAUDE);
        assert_eq!(mudar_json(CLAUDE, None).unwrap(), CLAUDE);
    }

    #[test]
    fn json_nos_formatos_incomuns() {
        for t in [
            "",
            "{}",
            "{\n}\n",
            r#"{"mcpServers":{}}"#,
            r#"{"a":1}"#,
            r#"{"mcpServers":{"evengia":{"command":"velho","env":{"A":"1"}},"b":{"url":"x"}}}"#,
            r#"{"mcpServers":{"b":{"url":"x"},"evengia":{"command":"velho"}},"z":[]}"#,
        ] {
            let com = mudar_json(t, Some(&stdio())).unwrap_or_else(|e| panic!("{t}: {e}"));
            let v: Value = serde_json::from_str(&com).unwrap();
            assert_eq!(v["mcpServers"]["evengia"]["type"], "stdio", "{t}");
            let sem = mudar_json(&com, None).unwrap();
            let v: Value = serde_json::from_str(&sem).unwrap();
            assert!(v["mcpServers"].get("evengia").is_none(), "{t}");
        }
        // o que o usuário pôs no registro da Evengia fica
        let com = mudar_json(
            r#"{"mcpServers":{"evengia":{"command":"velho","env":{"A":"1"},"timeout":5000}}}"#,
            Some(&stdio()),
        )
        .unwrap();
        let v: Value = serde_json::from_str(&com).unwrap();
        assert_eq!(v["mcpServers"]["evengia"]["env"]["A"], "1");
        assert_eq!(v["mcpServers"]["evengia"]["timeout"], 5000);
        assert!(mudar_json("{ quebrado", Some(&stdio())).is_err());
        assert!(mudar_json("[]", Some(&stdio())).is_err());
        assert!(mudar_json(r#"{"mcpServers":3}"#, Some(&stdio())).is_err());
    }

    #[test]
    fn toml_registra_atualiza_e_remove_sem_tocar_no_resto() {
        let com = mudar_toml(CODEX, Some(&stdio())).unwrap();
        assert!(com.contains("model = \"gpt\"  # o de sempre") && com.contains("[tui]"));
        assert!(com.contains("[mcp_servers.evengia]"), "{com}");
        assert_eq!(mudar_toml(&com, Some(&stdio())).unwrap(), com);
        let d: DocumentMut = com.parse().unwrap();
        let s = &d["mcp_servers"]["evengia"];
        assert_eq!(
            s["command"].as_str().unwrap(),
            r"C:\Studio Evengia\bin\evengia-mcp.exe"
        );
        assert_eq!(s["tool_timeout_sec"].as_integer(), Some(PRAZO_FERRAMENTA_S));
        let h = mudar_toml(&com, Some(&http())).unwrap();
        assert!(
            h.contains("url = ") && !h.contains("evengia-mcp.exe"),
            "{h}"
        );
        assert_eq!(mudar_toml(&com, None).unwrap(), CODEX);
        assert_eq!(mudar_toml(CODEX, None).unwrap(), CODEX);
        // sem nenhum servidor antes, a tabela criada também sai
        let so = "model = \"x\"\n";
        let com = mudar_toml(so, Some(&stdio())).unwrap();
        assert_eq!(mudar_toml(&com, None).unwrap(), so);
        assert!(mudar_toml("a = [", Some(&stdio())).is_err());
    }

    #[test]
    fn arquivo_ganha_copia_e_erro_nao_muda_nada() {
        let p = Pasta::nova("copia");
        for prog in Programa::TODOS {
            let f = prog.arquivo_em(&p.0.join(prog.chave()));
            // ainda não existe: cria, sem cópia
            assert_eq!(prog.ler(&f).unwrap(), None);
            assert!(prog.registrar(&f, &stdio()).unwrap().is_none());
            assert_eq!(prog.ler(&f).unwrap(), Some(stdio()));
            let antes = std::fs::read_to_string(&f).unwrap();
            let copia = prog.registrar(&f, &http()).unwrap().unwrap();
            assert_eq!(std::fs::read_to_string(copia).unwrap(), antes);
            assert_eq!(prog.ler(&f).unwrap(), Some(http()));
            assert!(prog.registrar(&f, &http()).unwrap().is_none());
            prog.remover(&f).unwrap().unwrap();
            assert_eq!(prog.ler(&f).unwrap(), None);
            std::fs::write(&f, "{ [ quebrado").unwrap();
            assert!(prog.registrar(&f, &stdio()).is_err());
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ [ quebrado");
        }
    }

    #[test]
    fn guarda_poucas_copias() {
        let p = Pasta::nova("poucas");
        let f = p.0.join("config.toml");
        std::fs::write(&f, "a = 1\n").unwrap();
        for i in 0..8 {
            let l = Ligacao::Http {
                url: format!("http://127.0.0.1:{}/mcp", 5000 + i),
            };
            Programa::Codex.registrar(&f, &l).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        let n = std::fs::read_dir(&p.0)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".bak")
            })
            .count();
        assert_eq!(n, COPIAS);
    }

    #[test]
    fn arquivos_de_configuracao_na_ordem_de_uso() {
        let p = Pasta::nova("casa");
        std::fs::create_dir_all(p.0.join(".claude-trabalho")).unwrap();
        std::fs::write(p.0.join(".claude-trabalho/.claude.json"), "{}").unwrap();
        let v = Programa::Claude.arquivos_em(&p.0, Some(p.0.join(".claude-pessoal").into()));
        assert_eq!(
            v,
            [
                p.0.join(".claude-pessoal/.claude.json"),
                p.0.join(".claude.json"),
                p.0.join(".claude-trabalho/.claude.json")
            ]
        );
        assert_eq!(
            Programa::Codex.arquivos_em(&p.0, None),
            [p.0.join(".codex/config.toml")]
        );
    }

    #[test]
    fn comandos_manuais() {
        assert_eq!(
            Programa::Claude.comando_manual(&stdio()),
            "claude mcp add --scope user evengia -- \"C:\\Studio Evengia\\bin\\evengia-mcp.exe\" --editor"
        );
        assert_eq!(
            Programa::Codex.comando_manual(&http()),
            "codex mcp add evengia --url http://127.0.0.1:47961/mcp"
        );
        assert!(
            Programa::Grok
                .comando_manual(&http())
                .contains("--transport http")
        );
        assert_eq!(Programa::de_chave("grok"), Some(Programa::Grok));
    }
}
