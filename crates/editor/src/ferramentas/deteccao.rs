//! Detecção das ferramentas externas: Blender (caminhos padrão, registro do Windows, PATH e
//! versão por `blender --version`), MPFB (pastas de extensões e addons do Blender do usuário),
//! OpenSim (pastas padrão e `opensim-cmd` no PATH) e Claude Code (`claude` no PATH e versão).
//!
//! Nada aqui é obrigatório: sem nenhuma ferramenta externa a engine continua funcional com SDF e
//! geradores. A detecção roda numa thread (os comandos de versão têm prazo) e o resultado vai
//! para a tela "Ferramentas externas".

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Prazo para os comandos de versão (`blender --version` abre o programa).
pub const PRAZO_VERSAO: Duration = Duration::from_secs(12);

/// Ferramenta externa conhecida.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Ferramenta {
    /// Blender (modelagem, exportação glTF).
    Blender,
    /// MPFB (extensão do Blender para humanos do MakeHuman).
    Mpfb,
    /// OpenSim (edição de modelos musculoesqueléticos `.osim`).
    OpenSim,
    /// Claude Code (o comando `claude`).
    ClaudeCode,
}

impl Ferramenta {
    /// Todas, na ordem de exibição.
    pub const TODAS: [Ferramenta; 4] = [
        Ferramenta::Blender,
        Ferramenta::Mpfb,
        Ferramenta::OpenSim,
        Ferramenta::ClaudeCode,
    ];

    /// Nome para exibir.
    pub fn nome(self) -> &'static str {
        match self {
            Ferramenta::Blender => "Blender",
            Ferramenta::Mpfb => "MPFB (MakeHuman para Blender)",
            Ferramenta::OpenSim => "OpenSim",
            Ferramenta::ClaudeCode => "Claude Code",
        }
    }

    /// Para que serve na Evengia.
    pub fn para_que_serve(self) -> &'static str {
        match self {
            Ferramenta::Blender => {
                "Modelar e editar assets (malhas, materiais por nome com prefixo mb:) e exportá-los \
                 em glTF para o projeto; a engine voxeliza os modelos em partículas. Sem o Blender, \
                 os assets vêm dos geradores (terreno, árvore, rocha, corpo) e das formas SDF."
            }
            Ferramenta::Mpfb => {
                "Criar humanos parametrizados (MakeHuman) dentro do Blender e salvar .mhm; a engine \
                 lê .mhm e gera o corpo articulado com esqueleto e músculos. Precisa do Blender."
            }
            Ferramenta::OpenSim => {
                "Editar modelos musculoesqueléticos .osim (músculos de Hill, articulações). Só é \
                 necessário para editar: a leitura de .osim funciona sem ele."
            }
            Ferramenta::ClaudeCode => {
                "Assistente no terminal que usa o servidor MCP da Evengia para montar cenas, tirar \
                 prints, editar regras e scripts. Com o editor aberto, as alterações do Claude \
                 entram no desfazer e no histórico marcadas como \"Claude\"."
            }
        }
    }

    /// Site oficial.
    pub fn link(self) -> &'static str {
        match self {
            Ferramenta::Blender => "https://www.blender.org/download/",
            Ferramenta::Mpfb => "https://extensions.blender.org/add-ons/mpfb/",
            Ferramenta::OpenSim => "https://simtk.org/projects/opensim",
            Ferramenta::ClaudeCode => "https://code.claude.com/docs/en/setup",
        }
    }

    /// Passo a passo de instalação.
    pub fn passo_a_passo(self) -> &'static [&'static str] {
        match self {
            Ferramenta::Blender => &[
                "Abra o site oficial (link acima) e baixe o instalador do Windows (.msi), versão 4.2 LTS ou mais nova.",
                "Rode o instalador e mantenha a pasta padrão (C:\\Program Files\\Blender Foundation\\Blender <versão>).",
                "Abra o Blender uma vez para criar a pasta de configuração do usuário.",
                "Volte aqui e clique em \"Verificar de novo\" (ou informe o caminho do blender.exe manualmente).",
            ],
            Ferramenta::Mpfb => &[
                "No Blender, abra Edit > Preferences > Get Extensions.",
                "Procure por \"MPFB\" e clique em Install (ou baixe o .zip pelo link acima e use Install from Disk).",
                "Ative a extensão e, no painel MPFB, baixe o pacote de assets básicos (System assets).",
                "Volte aqui e clique em \"Verificar de novo\".",
            ],
            Ferramenta::OpenSim => &[
                "Crie uma conta gratuita no SimTK e baixe o OpenSim (versão 4.5 ou mais nova) pelo link acima.",
                "Rode o instalador; a pasta padrão é C:\\OpenSim <versão>.",
                "Marque a opção de acrescentar o OpenSim ao PATH (para o comando opensim-cmd).",
                "Volte aqui e clique em \"Verificar de novo\". Lembre: só é preciso para editar .osim.",
            ],
            Ferramenta::ClaudeCode => &[
                "Abra o PowerShell e rode: irm https://claude.ai/install.ps1 | iex",
                "(Alternativa com Node.js 18+: npm install -g @anthropic-ai/claude-code)",
                "Feche e abra o terminal, rode \"claude\" uma vez e faça o login.",
                "Volte aqui, clique em \"Verificar de novo\" e depois em \"Registrar no Claude Code\".",
            ],
        }
    }

    /// Chave estável (arquivo de estado).
    pub fn chave(self) -> &'static str {
        match self {
            Ferramenta::Blender => "blender",
            Ferramenta::Mpfb => "mpfb",
            Ferramenta::OpenSim => "opensim",
            Ferramenta::ClaudeCode => "claude",
        }
    }
}

/// Onde a ferramenta foi encontrada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origem {
    /// Caminho informado manualmente.
    Manual,
    /// Pasta padrão de instalação.
    PastaPadrao,
    /// Registro do Windows.
    Registro,
    /// Variável PATH.
    Path,
    /// Pasta de extensões do Blender do usuário.
    ExtensoesBlender,
    /// Pasta de addons do Blender do usuário.
    AddonsBlender,
}

impl Origem {
    /// Descrição curta.
    pub fn descricao(&self) -> &'static str {
        match self {
            Origem::Manual => "caminho manual",
            Origem::PastaPadrao => "pasta padrão",
            Origem::Registro => "registro do Windows",
            Origem::Path => "PATH",
            Origem::ExtensoesBlender => "extensões do Blender",
            Origem::AddonsBlender => "addons do Blender",
        }
    }
}

/// Resultado da detecção de uma ferramenta.
#[derive(Clone, Debug, PartialEq)]
pub struct Deteccao {
    /// Ferramenta.
    pub ferramenta: Ferramenta,
    /// Caminho do executável (ou da pasta, no MPFB), se encontrado.
    pub caminho: Option<PathBuf>,
    /// Versão, se deu para descobrir.
    pub versao: Option<String>,
    /// Onde foi encontrada.
    pub origem: Option<Origem>,
    /// Observações (candidatos recusados, erros do comando de versão).
    pub notas: Vec<String>,
    /// Tempo gasto na detecção, ms.
    pub ms: f64,
}

impl Deteccao {
    fn nova(f: Ferramenta) -> Self {
        Self {
            ferramenta: f,
            caminho: None,
            versao: None,
            origem: None,
            notas: Vec::new(),
            ms: 0.0,
        }
    }

    /// Foi encontrada.
    pub fn encontrada(&self) -> bool {
        self.caminho.is_some()
    }
}

/// Caminhos manuais conhecidos (vindos do estado persistido).
#[derive(Clone, Debug, Default)]
pub struct CaminhosManuais {
    /// Blender (`blender.exe`).
    pub blender: Option<PathBuf>,
    /// Pasta do MPFB.
    pub mpfb: Option<PathBuf>,
    /// OpenSim (`opensim-cmd.exe` ou a pasta de instalação).
    pub opensim: Option<PathBuf>,
    /// Claude Code (`claude.exe`/`claude.cmd`).
    pub claude: Option<PathBuf>,
}

/// Detecta todas as ferramentas (o MPFB usa o Blender encontrado).
pub fn detectar_todas(manuais: &CaminhosManuais) -> Vec<Deteccao> {
    let blender = detectar_blender(manuais.blender.as_deref());
    let mpfb = detectar_mpfb(manuais.mpfb.as_deref(), blender.versao.as_deref());
    let opensim = detectar_opensim(manuais.opensim.as_deref());
    let claude = detectar_claude(manuais.claude.as_deref());
    vec![blender, mpfb, opensim, claude]
}

// ---------------------------------------------------------------------------------------------
// Comandos com prazo
// ---------------------------------------------------------------------------------------------

/// Saída de um comando com prazo.
#[derive(Clone, Debug, Default)]
pub struct SaidaComando {
    /// Saída padrão.
    pub stdout: String,
    /// Saída de erro.
    pub stderr: String,
    /// Estourou o prazo (o processo foi morto).
    pub estourou: bool,
}

/// Prepara um comando sem janela de console (no Windows).
pub fn comando_sem_janela(exe: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Roda um comando com prazo, capturando as saídas (o processo é morto se estourar).
pub fn rodar_com_prazo(mut cmd: Command, prazo: Duration) -> std::io::Result<SaidaComando> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut filho = cmd.spawn()?;
    let mut out = filho.stdout.take();
    let mut err = filho.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(o) = out.as_mut() {
            let _ = o.read_to_end(&mut s);
        }
        s
    });
    let t_err = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(e) = err.as_mut() {
            let _ = e.read_to_end(&mut s);
        }
        s
    });
    let inicio = Instant::now();
    let mut estourou = false;
    loop {
        match filho.try_wait()? {
            Some(_) => break,
            None if inicio.elapsed() > prazo => {
                estourou = true;
                let _ = filho.kill();
                let _ = filho.wait();
                break;
            }
            None => std::thread::sleep(Duration::from_millis(25)),
        }
    }
    let stdout = String::from_utf8_lossy(&t_out.join().unwrap_or_default()).into_owned();
    let stderr = String::from_utf8_lossy(&t_err.join().unwrap_or_default()).into_owned();
    Ok(SaidaComando {
        stdout,
        stderr,
        estourou,
    })
}

// ---------------------------------------------------------------------------------------------
// Blender
// ---------------------------------------------------------------------------------------------

/// Pastas `Program Files` do sistema (64 e 32 bits) e a de programas do usuário.
fn pastas_de_programas() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(var) {
            let p = PathBuf::from(p);
            if !v.contains(&p) {
                v.push(p);
            }
        }
    }
    if v.is_empty() {
        v.push(PathBuf::from("C:\\Program Files"));
        v.push(PathBuf::from("C:\\Program Files (x86)"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        v.push(PathBuf::from(l).join("Programs"));
    }
    v
}

/// Subpastas de `dir` (ordenadas por nome, decrescente: versões novas primeiro).
fn subpastas(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| {
            it.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| comparar_versoes_em_nome(b, a));
    v
}

/// Compara nomes de pasta pelas versões numéricas contidas (`Blender 4.10` > `Blender 4.2`).
fn comparar_versoes_em_nome(a: &Path, b: &Path) -> std::cmp::Ordering {
    let na = numeros(&a.file_name().unwrap_or_default().to_string_lossy());
    let nb = numeros(&b.file_name().unwrap_or_default().to_string_lossy());
    na.cmp(&nb).then_with(|| a.cmp(b))
}

fn numeros(s: &str) -> Vec<u64> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .filter_map(|p| p.parse().ok())
        .collect()
}

/// Candidatos do Blender nas pastas padrão.
fn blender_pastas_padrao() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for base in pastas_de_programas() {
        let fundacao = base.join("Blender Foundation");
        for d in subpastas(&fundacao) {
            v.push(d.join("blender.exe"));
        }
        v.push(base.join("Steam/steamapps/common/Blender/blender.exe"));
    }
    v
}

/// Candidatos do Blender no registro do Windows (chave da Blender Foundation, desinstaladores e
/// associação de `.blend`).
#[cfg(windows)]
fn blender_registro() -> Vec<PathBuf> {
    use winreg::{HKCR, HKCU, HKLM};
    let mut v = Vec::new();
    for raiz in [&HKLM, &HKCU] {
        if let Ok(k) = raiz.open_subkey("SOFTWARE\\BlenderFoundation") {
            for nome in ["Install_Dir", "InstallDir", ""] {
                if let Ok(s) = k.get_value::<String, _>(nome) {
                    v.push(PathBuf::from(s).join("blender.exe"));
                }
            }
        }
        for desinstalar in [
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
            "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        ] {
            let Ok(k) = raiz.open_subkey(desinstalar) else {
                continue;
            };
            for sub in k.enum_keys().filter_map(Result::ok) {
                let Ok(app) = k.open_subkey(&sub) else {
                    continue;
                };
                let nome: String = app.get_value("DisplayName").unwrap_or_default();
                if !nome.to_lowercase().contains("blender") {
                    continue;
                }
                if let Ok(local) = app.get_value::<String, _>("InstallLocation")
                    && !local.trim().is_empty()
                {
                    v.push(PathBuf::from(local.trim().trim_matches('"')).join("blender.exe"));
                }
                if let Ok(icone) = app.get_value::<String, _>("DisplayIcon") {
                    let exe = icone
                        .split(',')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .trim_matches('"');
                    if exe.to_lowercase().ends_with("blender.exe") {
                        v.push(PathBuf::from(exe));
                    }
                }
            }
        }
    }
    if let Ok(k) = HKCR.open_subkey("blendfile\\shell\\open\\command")
        && let Ok(cmd) = k.get_value::<String, _>("")
    {
        let exe = if let Some(resto) = cmd.strip_prefix('"') {
            resto.split('"').next().unwrap_or("")
        } else {
            cmd.split_whitespace().next().unwrap_or("")
        };
        if !exe.is_empty() {
            v.push(PathBuf::from(exe));
        }
    }
    v
}

#[cfg(not(windows))]
fn blender_registro() -> Vec<PathBuf> {
    Vec::new()
}

/// Lê a versão de `blender --version` ("Blender 4.2.1 LTS").
pub fn versao_blender(exe: &Path) -> Result<String, String> {
    let mut c = comando_sem_janela(exe);
    c.arg("--version");
    let s = rodar_com_prazo(c, PRAZO_VERSAO).map_err(|e| e.to_string())?;
    if s.estourou {
        return Err(format!(
            "blender --version não respondeu em {} s",
            PRAZO_VERSAO.as_secs()
        ));
    }
    s.stdout
        .lines()
        .chain(s.stderr.lines())
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("Blender ").map(|r| r.trim().to_string())
        })
        .ok_or_else(|| "a saída de blender --version não trouxe a versão".to_string())
}

/// Detecta o Blender: manual, pastas padrão, registro, PATH (nessa ordem).
pub fn detectar_blender(manual: Option<&Path>) -> Deteccao {
    let t0 = Instant::now();
    let mut d = Deteccao::nova(Ferramenta::Blender);
    let mut candidatos: Vec<(PathBuf, Origem)> = Vec::new();
    if let Some(m) = manual {
        let m = if m.is_dir() {
            m.join("blender.exe")
        } else {
            m.to_path_buf()
        };
        candidatos.push((m, Origem::Manual));
    }
    candidatos.extend(
        blender_pastas_padrao()
            .into_iter()
            .map(|p| (p, Origem::PastaPadrao)),
    );
    candidatos.extend(
        blender_registro()
            .into_iter()
            .map(|p| (p, Origem::Registro)),
    );
    if let Ok(p) = which::which("blender") {
        candidatos.push((p, Origem::Path));
    }
    for (c, origem) in candidatos {
        if !c.is_file() {
            if origem == Origem::Manual {
                d.notas
                    .push(format!("caminho manual {} não existe", c.display()));
            }
            continue;
        }
        match versao_blender(&c) {
            Ok(v) => {
                d.versao = Some(v);
            }
            Err(e) => d.notas.push(format!("{}: {e}", c.display())),
        }
        d.caminho = Some(c);
        d.origem = Some(origem);
        break;
    }
    d.ms = t0.elapsed().as_secs_f64() * 1000.0;
    d
}

// ---------------------------------------------------------------------------------------------
// MPFB
// ---------------------------------------------------------------------------------------------

/// Pasta de configuração do Blender do usuário (`%APPDATA%/Blender Foundation/Blender`).
fn pasta_blender_usuario() -> Option<PathBuf> {
    dirs::config_dir().map(|c| c.join("Blender Foundation").join("Blender"))
}

/// Versão "maior.menor" de uma versão completa do Blender ("4.2.1 LTS" → "4.2").
fn versao_curta(v: &str) -> Option<String> {
    let n = numeros(v);
    (n.len() >= 2).then(|| format!("{}.{}", n[0], n[1]))
}

/// Versão do MPFB pelo `blender_manifest.toml` (extensão) ou pelo `bl_info` (addon antigo).
fn versao_mpfb(pasta: &Path) -> Option<String> {
    if let Ok(t) = std::fs::read_to_string(pasta.join("blender_manifest.toml")) {
        for l in t.lines() {
            let l = l.trim();
            if let Some(resto) = l.strip_prefix("version")
                && let Some(valor) = resto.trim_start().strip_prefix('=')
            {
                return Some(valor.trim().trim_matches('"').to_string());
            }
        }
    }
    if let Ok(t) = std::fs::read_to_string(pasta.join("__init__.py"))
        && let Some(i) = t.find("\"version\"")
    {
        let resto = &t[i..];
        if let (Some(a), Some(b)) = (resto.find('('), resto.find(')'))
            && a < b
        {
            let n = numeros(&resto[a..b]);
            if !n.is_empty() {
                return Some(n.iter().map(u64::to_string).collect::<Vec<_>>().join("."));
            }
        }
    }
    None
}

/// Procura `mpfb*` dentro de uma pasta.
fn procurar_mpfb_em(pasta: &Path) -> Option<PathBuf> {
    std::fs::read_dir(pasta)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|e| {
            let nome = e.file_name().to_string_lossy().to_lowercase();
            (nome.starts_with("mpfb") && e.path().is_dir()).then(|| e.path())
        })
}

/// Detecta o MPFB nas pastas do Blender do usuário (extensões em
/// `<versão>/extensions/<repositório>/mpfb` e addons em `<versão>/scripts/addons/mpfb`), da
/// versão do Blender encontrado primeiro e depois das demais.
pub fn detectar_mpfb(manual: Option<&Path>, versao_blender: Option<&str>) -> Deteccao {
    let t0 = Instant::now();
    let mut d = Deteccao::nova(Ferramenta::Mpfb);
    if let Some(m) = manual {
        if m.is_dir() {
            d.caminho = Some(m.to_path_buf());
            d.versao = versao_mpfb(m);
            d.origem = Some(Origem::Manual);
            d.ms = t0.elapsed().as_secs_f64() * 1000.0;
            return d;
        }
        d.notas
            .push(format!("pasta manual {} não existe", m.display()));
    }
    let Some(base) = pasta_blender_usuario() else {
        d.notas
            .push("pasta de configuração do usuário desconhecida".into());
        return d;
    };
    let mut versoes = subpastas(&base);
    if let Some(curta) = versao_blender.and_then(versao_curta)
        && let Some(i) = versoes
            .iter()
            .position(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == curta))
    {
        let p = versoes.remove(i);
        versoes.insert(0, p);
    }
    if versoes.is_empty() {
        d.notas.push(format!(
            "nenhuma pasta de versão em {} (abra o Blender uma vez)",
            base.display()
        ));
    }
    for v in versoes {
        for repo in subpastas(&v.join("extensions")) {
            if let Some(p) = procurar_mpfb_em(&repo) {
                d.versao = versao_mpfb(&p);
                d.caminho = Some(p);
                d.origem = Some(Origem::ExtensoesBlender);
                d.ms = t0.elapsed().as_secs_f64() * 1000.0;
                return d;
            }
        }
        if let Some(p) = procurar_mpfb_em(&v.join("scripts").join("addons")) {
            d.versao = versao_mpfb(&p);
            d.caminho = Some(p);
            d.origem = Some(Origem::AddonsBlender);
            d.ms = t0.elapsed().as_secs_f64() * 1000.0;
            return d;
        }
    }
    d.ms = t0.elapsed().as_secs_f64() * 1000.0;
    d
}

// ---------------------------------------------------------------------------------------------
// OpenSim
// ---------------------------------------------------------------------------------------------

/// Pastas de instalação do OpenSim (`C:\OpenSim <versão>` e `Program Files\OpenSim*`).
fn opensim_pastas_padrao() -> Vec<PathBuf> {
    let mut bases = vec![PathBuf::from("C:\\")];
    bases.extend(pastas_de_programas());
    let mut v = Vec::new();
    for b in bases {
        for d in subpastas(&b) {
            let nome = d
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if nome.starts_with("opensim") {
                v.push(d);
            }
        }
    }
    v
}

/// Executável `opensim-cmd` dentro de uma instalação.
fn opensim_cmd_em(pasta: &Path) -> Option<PathBuf> {
    ["bin/opensim-cmd.exe", "opensim-cmd.exe", "bin/opensim-cmd"]
        .iter()
        .map(|r| pasta.join(r))
        .find(|p| p.is_file())
}

/// Versão pelo `opensim-cmd --version` ("OpenSim version 4.5 ...").
fn versao_opensim(exe: &Path) -> Option<String> {
    let mut c = comando_sem_janela(exe);
    c.arg("--version");
    let s = rodar_com_prazo(c, PRAZO_VERSAO).ok()?;
    s.stdout
        .lines()
        .chain(s.stderr.lines())
        .find(|l| l.to_lowercase().contains("version"))
        .map(|l| {
            let n = numeros(l);
            if n.is_empty() {
                l.trim().to_string()
            } else {
                n.iter()
                    .take(3)
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(".")
            }
        })
}

/// Detecta o OpenSim: manual, pastas padrão, PATH (`opensim-cmd`).
pub fn detectar_opensim(manual: Option<&Path>) -> Deteccao {
    let t0 = Instant::now();
    let mut d = Deteccao::nova(Ferramenta::OpenSim);
    let mut candidatos: Vec<(PathBuf, Origem)> = Vec::new();
    if let Some(m) = manual {
        candidatos.push((m.to_path_buf(), Origem::Manual));
    }
    candidatos.extend(
        opensim_pastas_padrao()
            .into_iter()
            .map(|p| (p, Origem::PastaPadrao)),
    );
    if let Ok(p) = which::which("opensim-cmd") {
        candidatos.push((p, Origem::Path));
    }
    for (c, origem) in candidatos {
        let (exe, pasta) = if c.is_dir() {
            (opensim_cmd_em(&c), Some(c.clone()))
        } else if c.is_file() {
            (Some(c.clone()), None)
        } else {
            if origem == Origem::Manual {
                d.notas
                    .push(format!("caminho manual {} não existe", c.display()));
            }
            continue;
        };
        d.versao = exe.as_deref().and_then(versao_opensim).or_else(|| {
            pasta.as_ref().and_then(|p| {
                let n = numeros(&p.file_name().unwrap_or_default().to_string_lossy());
                (!n.is_empty()).then(|| n.iter().map(u64::to_string).collect::<Vec<_>>().join("."))
            })
        });
        d.caminho = exe.or(pasta);
        d.origem = Some(origem);
        break;
    }
    d.ms = t0.elapsed().as_secs_f64() * 1000.0;
    d
}

// ---------------------------------------------------------------------------------------------
// Claude Code
// ---------------------------------------------------------------------------------------------

/// Versão pelo `claude --version` ("2.1.3 (Claude Code)").
pub fn versao_claude(exe: &Path) -> Result<String, String> {
    let mut c = comando_sem_janela(exe);
    c.arg("--version");
    let s = rodar_com_prazo(c, PRAZO_VERSAO).map_err(|e| e.to_string())?;
    if s.estourou {
        return Err("claude --version não respondeu a tempo".into());
    }
    let linha = s
        .stdout
        .lines()
        .chain(s.stderr.lines())
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    if linha.is_empty() {
        Err("claude --version não escreveu nada".into())
    } else {
        Ok(linha)
    }
}

/// Detecta o Claude Code: manual ou `claude` no PATH.
pub fn detectar_claude(manual: Option<&Path>) -> Deteccao {
    let t0 = Instant::now();
    let mut d = Deteccao::nova(Ferramenta::ClaudeCode);
    let candidato = match manual {
        Some(m) if m.is_file() => Some((m.to_path_buf(), Origem::Manual)),
        Some(m) => {
            d.notas
                .push(format!("caminho manual {} não existe", m.display()));
            which::which("claude").ok().map(|p| (p, Origem::Path))
        }
        None => which::which("claude").ok().map(|p| (p, Origem::Path)),
    };
    if let Some((exe, origem)) = candidato {
        match versao_claude(&exe) {
            Ok(v) => d.versao = Some(v),
            Err(e) => d.notas.push(e),
        }
        d.caminho = Some(exe);
        d.origem = Some(origem);
    }
    d.ms = t0.elapsed().as_secs_f64() * 1000.0;
    d
}

/// Nome do executável do servidor MCP (bin `evengia-mcp` do crate `cli`).
pub const NOME_EVENGIA_MCP: &str = if cfg!(windows) {
    "evengia-mcp.exe"
} else {
    "evengia-mcp"
};

/// `evengia-mcp` dentro das pastas de compilação de uma pasta `target/`: `target/<perfil>/` e
/// `target/<pasta>/<perfil>/` (pastas de compilação próprias, `CARGO_TARGET_DIR`). Devolve o
/// mais recente.
fn evengia_mcp_em_target(target: &Path) -> Option<PathBuf> {
    let mut achados: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut olhar = |p: PathBuf| {
        if let Ok(m) = p.metadata()
            && m.is_file()
        {
            achados.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), p));
        }
    };
    for d in std::fs::read_dir(target).into_iter().flatten().flatten() {
        let d = d.path();
        if !d.is_dir() {
            continue;
        }
        olhar(d.join(NOME_EVENGIA_MCP));
        for p in ["debug", "release"] {
            olhar(d.join(p).join(NOME_EVENGIA_MCP));
        }
    }
    achados.sort();
    achados.pop().map(|(_, p)| p)
}

/// Caminho do `evengia-mcp` (bin do crate `cli`): ao lado do executável do editor; nas pastas
/// `target/*/` (a `target` acima do executável do editor e, em desenvolvimento, a da árvore dele, o mais
/// recente); depois no PATH.
pub fn caminho_evengia_mcp() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    if let Some(pasta) = exe.as_deref().and_then(Path::parent) {
        let p = pasta.join(NOME_EVENGIA_MCP);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut targets: Vec<PathBuf> = Vec::new();
    if let Some(t) = exe.as_deref().and_then(|e| {
        e.ancestors()
            .find(|a| a.file_name().is_some_and(|n| n == "target"))
    }) {
        targets.push(t.to_path_buf());
    }
    let repo = pastas::desenvolvimento::repositorio().map(|r| r.join("target"));
    targets.extend(repo.filter(|r| r.is_dir()));
    if let Some(p) = targets.iter().find_map(|t| evengia_mcp_em_target(t)) {
        return Some(
            p.canonicalize()
                .map(|c| crate::sessao::simplificar_caminho(&c))
                .unwrap_or(p),
        );
    }
    which::which("evengia-mcp").ok()
}
