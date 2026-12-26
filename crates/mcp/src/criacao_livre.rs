//! Criar o primeiro projeto sem confirmação. `projeto_criar` está num grupo que pergunta ao usuário; numa pasta
//! ainda sem projeto não há editor para perguntar, e um programa de IA não começaria nada. O usuário
//! autorizou esta exceção, e só ela: criar, na pasta de trabalho ou numa subpasta nova dela, sem tocar em nada
//! que já exista. O arquivo de permissões não muda, e um bloqueio, o modo somente leitura ou uma regra própria da
//! ferramenta valem mais que a exceção.

use std::fs;
use std::io::Write as _;
use std::path::{Component, Path, PathBuf, Prefix};

use serde_json::Value;

use crate::desfazer::Desfazer;
use crate::history::AUTOR_CLAUDE_ID;
use crate::launcher::MANIFESTO_PROJETO;
use crate::sandbox::caminho_exibicao;

/// O que se decide de uma chamada de `projeto_criar`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Veredito {
    /// Não é o caso da exceção: valem as permissões de sempre.
    NaoSeAplica,
    /// Pode criar aqui sem perguntar. O caminho é canônico.
    Livre(PathBuf),
    /// Não sem perguntar, com o motivo e o que fazer. Quem confirma ainda pode permitir.
    Recusa(String),
}

/// Lugares em que um projeto não nasce sozinho.
#[derive(Clone, Debug, Default)]
pub struct PastasDoSistema {
    /// Só a própria pasta: uma subpasta dela serve.
    pub exatas: Vec<PathBuf>,
    /// A pasta e tudo o que há nela.
    pub arvores: Vec<PathBuf>,
}

impl PastasDoSistema {
    /// As deste computador, perguntadas ao sistema: mudam de nome com o idioma e de lugar com o OneDrive.
    pub fn atuais() -> Self {
        let real = |v: Vec<Option<PathBuf>>| {
            v.into_iter()
                .flatten()
                .map(|p| fs::canonicalize(&p).unwrap_or(p))
                .collect()
        };
        let [mut exatas, mut arvores] = conhecidas::pastas();
        exatas.extend([
            dirs::home_dir(),
            dirs::desktop_dir(),
            dirs::document_dir(),
            dirs::download_dir(),
        ]);
        arvores.extend([dirs::config_dir(), dirs::data_local_dir()]);
        // e as do ambiente, que podem ser outras: quem abriu o servidor com outro perfil trabalha nele
        let do_ambiente = |v: &str| {
            std::env::var_os(v)
                .filter(|x| !x.is_empty())
                .map(PathBuf::from)
        };
        let perfil = do_ambiente("USERPROFILE");
        arvores.extend([
            perfil.as_ref().map(|p| p.join("AppData")),
            do_ambiente("APPDATA"),
            do_ambiente("LOCALAPPDATA"),
        ]);
        exatas.push(perfil);
        Self {
            exatas: real(exatas),
            arvores: real(arvores),
        }
    }

    fn proibida(&self, alvo: &Path) -> bool {
        alvo.parent().is_none()
            || self.exatas.iter().any(|p| p == alvo)
            || self.arvores.iter().any(|p| alvo.starts_with(p))
    }
}

fn existe(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// O projeto em que `p` está, se estiver em um.
fn projeto_em_volta(p: &Path) -> Option<&Path> {
    p.ancestors().find(|a| existe(&a.join(MANIFESTO_PROJETO)))
}

/// A pasta já guarda algum projeto numa subpasta. É o que faz a exceção valer uma vez só: depois do primeiro, a
/// pergunta volta. Pasta que não se deixa ler conta como se guardasse.
fn guarda_projetos(raiz: &Path) -> bool {
    fs::read_dir(raiz).map_or(true, |d| {
        d.flatten()
            .any(|e| existe(&e.path().join(MANIFESTO_PROJETO)))
    })
}

/// `CON`, `NUL`, `COM1`...: o Windows os trata como dispositivos, com qualquer extensão.
fn reservado(n: &str) -> bool {
    let n = n.split('.').next().unwrap_or(n).trim_end().to_uppercase();
    matches!(
        n.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || n
        .strip_prefix("COM")
        .or_else(|| n.strip_prefix("LPT"))
        .is_some_and(|d| {
            d.chars().count() == 1 && d.chars().all(|c| "123456789\u{b9}\u{b2}\u{b3}".contains(c))
        })
}

/// Nome que o Windows aceita e grava do jeito que foi escrito.
fn nome_simples(n: &str) -> bool {
    !reservado(n)
        && !n.starts_with('.')
        && !n.ends_with(['.', ' '])
        && !n
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
}

/// O destino pedido, com links, junções, maiúsculas e nomes curtos já resolvidos.
fn destino(raiz: &Path, pasta: Option<&str>) -> Result<PathBuf, String> {
    let sai = |p: &str| {
        format!(
            "Recusado: `{p}` fica fora da pasta de trabalho ({}). Sem projeto aberto, `projeto_criar` só cria nela ou numa subpasta nova: use só o nome, como `pasta: \"meu_jogo\"`.",
            caminho_exibicao(raiz)
        )
    };
    let Some(p) = pasta.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(raiz.to_path_buf());
    };
    let pedido = Path::new(p);
    if pedido.components().any(|c| c == Component::ParentDir) {
        return Err(sai(p));
    }
    // rede e dispositivo se recusam sem consultar: só perguntar se existem já abriria uma conexão
    if let Some(Component::Prefix(x)) = pedido.components().next()
        && !matches!(x.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    {
        return Err(sai(p));
    }
    let inteiro = if pedido.is_absolute() {
        pedido.to_path_buf()
    } else if pedido
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        raiz.join(pedido)
    } else {
        // `C:pasta` e `\pasta` dependem do disco e da pasta atual
        return Err(sai(p));
    };
    // o que já existe se resolve antes de decidir; o resto são nomes novos
    let mut novos = Vec::new();
    let mut base = inteiro.as_path();
    while !existe(base) {
        let (Some(pai), Some(nome)) = (base.parent(), base.file_name()) else {
            return Err(sai(p));
        };
        novos.push(nome.to_string_lossy().into_owned());
        base = pai;
    }
    let mut real = fs::canonicalize(base).map_err(|e| format!("Recusado: `{p}`: {e}"))?;
    if !real.starts_with(raiz) {
        return Err(sai(p));
    }
    if let Some(n) = novos.iter().find(|n| !nome_simples(n)) {
        return Err(format!(
            "Recusado: `{n}` não serve de nome de pasta; use letras, números, `-` e `_`."
        ));
    }
    if novos.is_empty() && real != raiz {
        return Err(format!(
            "Recusado: `{p}` já existe. `projeto_criar` só cria numa subpasta nova: escolha outro nome."
        ));
    }
    if !real.is_dir() {
        return Err(format!(
            "Recusado: `{}` não é uma pasta.",
            caminho_exibicao(&real)
        ));
    }
    real.extend(novos.iter().rev());
    // um nível só: num caminho mais fundo, `guarda_projetos` não acharia o que esta exceção criou
    if real != raiz && real.parent() != Some(raiz) {
        return Err(format!(
            "Recusado: `{p}` tem mais de um nível. `projeto_criar` só cria numa subpasta nova da pasta de trabalho: use só o nome, como `pasta: \"meu_jogo\"`."
        ));
    }
    Ok(real)
}

/// Decide pelos argumentos de `projeto_criar`. `raiz` é a pasta de trabalho, canônica.
pub fn avaliar(raiz: &Path, args: &Value, sistema: &PastasDoSistema) -> Veredito {
    let trocar = args.get("sobrescrever").and_then(Value::as_bool) == Some(true);
    if trocar || existe(&raiz.join(MANIFESTO_PROJETO)) || guarda_projetos(raiz) {
        return Veredito::NaoSeAplica;
    }
    let alvo = match destino(raiz, args.get("pasta").and_then(Value::as_str)) {
        Ok(a) => a,
        Err(m) => return Veredito::Recusa(m),
    };
    if let Some(p) = projeto_em_volta(&alvo) {
        return Veredito::Recusa(format!(
            "Recusado: `{}` fica dentro do projeto {}. Um projeto não nasce dentro de outro: use outra pasta.",
            caminho_exibicao(&alvo),
            caminho_exibicao(p)
        ));
    }
    if sistema.proibida(&alvo) {
        return Veredito::Recusa(format!(
            "Recusado: um projeto não se espalha em {}, que é uma pasta do sistema ou a pasta principal do usuário. Crie numa subpasta, como `pasta: \"meu_jogo\"`; se ela também for recusada, peça ao usuário para abrir você numa pasta de trabalho dele.",
            caminho_exibicao(&alvo)
        ));
    }
    Veredito::Livre(alvo)
}

/// O que foi criado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Criado {
    /// Pasta do projeto.
    pub pasta: PathBuf,
    /// Arquivos, relativos a ela.
    pub arquivos: Vec<String>,
}

/// Pasta temporária que se apaga sozinha.
pub(crate) struct Rascunho(pub(crate) PathBuf);

impl Rascunho {
    pub(crate) fn novo() -> Self {
        Self(
            std::env::temp_dir().join(format!("evengia-projeto-{}", crate::util::novo_id_sessao())),
        )
    }
}

impl Drop for Rascunho {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Tudo o que esta chamada pôs no disco, para tirar se algo falhar.
#[derive(Default)]
struct Feito {
    arquivos: Vec<PathBuf>,
    pastas: Vec<PathBuf>,
}

impl Feito {
    fn pasta(&mut self, p: &Path) -> std::io::Result<()> {
        // `create_dir` e não `create_dir_all`: só entra na lista a que nasceu aqui
        fs::create_dir(p)?;
        self.pastas.push(p.to_path_buf());
        Ok(())
    }

    fn arquivo(&mut self, p: &Path, dados: &[u8]) -> std::io::Result<()> {
        // `create_new`: um arquivo que surja no meio não é trocado
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(p)?;
        self.arquivos.push(p.to_path_buf());
        f.write_all(dados)
    }

    fn voltar(self) {
        for a in self.arquivos.iter().rev() {
            let _ = fs::remove_file(a);
        }
        // `remove_dir` não apaga pasta com algo dentro, que não seria nosso
        for p in self.pastas.iter().rev() {
            let _ = fs::remove_dir(p);
        }
    }
}

/// Cria o projeto em `alvo`, de [`Veredito::Livre`], sem trocar nada. Com qualquer conflito, nada é gravado.
/// `alvo` igual a `raiz` deixa em paz `.mcp.json` e `.claude`, que são de quem ligou o programa.
pub fn criar(
    raiz: &Path,
    alvo: &Path,
    nome: &str,
    modelo: Option<&str>,
    desfazer: &Desfazer,
) -> Result<Criado, String> {
    let rascunho = Rascunho::novo();
    api::criar_projeto(&rascunho.0, nome, modelo).map_err(|e| e.to_string())?;
    let na_raiz = alvo == raiz;
    let mut pastas = Vec::new();
    let mut arquivos = Vec::new();
    for e in walkdir::WalkDir::new(&rascunho.0)
        .min_depth(1)
        .sort_by_file_name()
    {
        let e = e.map_err(|e| e.to_string())?;
        let rel = e
            .path()
            .strip_prefix(&rascunho.0)
            .unwrap_or(e.path())
            .to_string_lossy()
            .replace('\\', "/");
        let topo = rel.split('/').next().unwrap_or_default();
        if topo == ".evengia" || (na_raiz && matches!(topo, ".mcp.json" | ".claude" | ".git")) {
            continue;
        }
        if e.file_type().is_dir() {
            pastas.push(rel);
        } else {
            arquivos.push(rel);
        }
    }
    // o manifesto por último: uma criação pela metade não pode parecer um projeto
    arquivos.sort_by_key(|a| a == MANIFESTO_PROJETO);

    // primeiro confere tudo
    let mut conflitos: Vec<&str> = arquivos
        .iter()
        .filter(|a| existe(&alvo.join(a)))
        .map(String::as_str)
        .collect();
    // pasta que já existe serve, se for pasta mesmo: num link, os arquivos iriam para outro lugar
    conflitos.extend(
        pastas
            .iter()
            .filter(|p| fs::symlink_metadata(alvo.join(p)).is_ok_and(|m| !m.is_dir()))
            .map(String::as_str),
    );
    if !conflitos.is_empty() {
        let quantos = conflitos.len();
        conflitos.truncate(20);
        let mais = if quantos > 20 {
            format!(" e mais {}", quantos - 20)
        } else {
            String::new()
        };
        return Err(format!(
            "Recusado, e nada foi gravado: já existe em {}: {}{mais}. Crie numa subpasta nova, como `pasta: \"meu_jogo\"`; para trocar esses arquivos (`sobrescrever: true`), só com a confirmação do usuário.",
            caminho_exibicao(alvo),
            conflitos.join(", ")
        ));
    }

    let mut edicao = desfazer.abrir(AUTOR_CLAUDE_ID, "criar projeto");
    if na_raiz {
        for a in &arquivos {
            edicao.antes(&alvo.join(a)).map_err(|e| e.to_string())?;
        }
    }
    let mut feito = Feito::default();
    let r = gravar(raiz, alvo, &rascunho.0, &pastas, &arquivos, &mut feito);
    if let Err(e) = r {
        feito.voltar();
        return Err(format!(
            "O projeto não foi criado, e o que esta chamada já tinha gravado foi retirado: {e}"
        ));
    }
    if na_raiz {
        edicao.concluir();
    } else {
        // o projeto novo nasce com as permissões de sempre, sem herdar as desta pasta
        drop(crate::PermissionStore::carregar(alvo));
    }
    Ok(Criado {
        pasta: alvo.to_path_buf(),
        arquivos,
    })
}

fn gravar(
    raiz: &Path,
    alvo: &Path,
    de: &Path,
    pastas: &[String],
    arquivos: &[String],
    feito: &mut Feito,
) -> Result<(), String> {
    let em = |p: &Path, e: std::io::Error| format!("{}: {e}", caminho_exibicao(p));
    let mut faltam: Vec<&Path> = alvo.ancestors().take_while(|p| !existe(p)).collect();
    faltam.reverse();
    for p in faltam {
        feito.pasta(p).map_err(|e| em(p, e))?;
    }
    // alguém pode ter posto uma junção no caminho depois da conferência
    if fs::canonicalize(alvo).map_err(|e| em(alvo, e))? != alvo || !alvo.starts_with(raiz) {
        return Err(format!(
            "{} mudou de lugar durante a criação",
            caminho_exibicao(alvo)
        ));
    }
    for rel in pastas {
        let p = alvo.join(rel);
        match fs::symlink_metadata(&p) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(format!("{rel} não é uma pasta")),
            Err(_) => feito.pasta(&p).map_err(|e| em(&p, e))?,
        }
    }
    for rel in arquivos {
        let dados = fs::read(de.join(rel)).map_err(|e| em(&de.join(rel), e))?;
        let p = alvo.join(rel);
        feito.arquivo(&p, &dados).map_err(|e| em(&p, e))?;
    }
    Ok(())
}

/// Pastas conhecidas que `dirs` não dá. `[exatas, árvores]`.
#[cfg(windows)]
mod conhecidas {
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::OsStringExt as _;
    use std::path::PathBuf;

    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetKnownFolderPath(
            id: *const Guid,
            opcoes: u32,
            usuario: *mut c_void,
            saida: *mut *mut u16,
        ) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoTaskMemFree(p: *mut c_void);
    }

    const WINDOWS: Guid = Guid(
        0xF38B_F404,
        0x1D43,
        0x42F2,
        [0x93, 0x05, 0x67, 0xDE, 0x0B, 0x28, 0xFC, 0x23],
    );
    const PROGRAMAS: Guid = Guid(
        0x905E_63B6,
        0xC1BF,
        0x494E,
        [0xB2, 0x9C, 0x65, 0xB7, 0x32, 0xD3, 0xD2, 0x1A],
    );
    const PROGRAMAS_X86: Guid = Guid(
        0x7C5A_40EF,
        0xA0FB,
        0x4BFC,
        [0x87, 0x4A, 0xC0, 0xF2, 0xE0, 0xB9, 0xFA, 0x8E],
    );
    const DADOS_DOS_PROGRAMAS: Guid = Guid(
        0x62AB_5D82,
        0xFDC1,
        0x4DC3,
        [0xA9, 0xDD, 0x07, 0x0D, 0x1D, 0x49, 0x5D, 0x97],
    );
    const USUARIOS: Guid = Guid(
        0x0762_D272,
        0xC50A,
        0x4BB0,
        [0xA3, 0x82, 0x69, 0x7D, 0xCD, 0x72, 0x9B, 0x80],
    );
    const MESA_PUBLICA: Guid = Guid(
        0xC4AA_340D,
        0xF20F,
        0x4863,
        [0xAF, 0xEF, 0xF8, 0x7E, 0xF2, 0xE6, 0xBA, 0x25],
    );

    fn pasta(id: &Guid) -> Option<PathBuf> {
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: `id` e `p` vivem durante a chamada; a função devolve em `p` um texto UTF-16 com zero no fim,
        // ou nulo, e quem chama o libera com `CoTaskMemFree`, também quando ela falha.
        unsafe {
            let r = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut p);
            let achada = (r == 0 && !p.is_null()).then(|| {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, n)))
            });
            CoTaskMemFree(p.cast());
            achada
        }
    }

    pub(super) fn pastas() -> [Vec<Option<PathBuf>>; 2] {
        // `AppData` inteira, e não só `Roaming` e `Local`
        let appdata = dirs::config_dir().and_then(|p| p.parent().map(PathBuf::from));
        [
            vec![pasta(&USUARIOS), pasta(&MESA_PUBLICA)],
            vec![
                pasta(&WINDOWS),
                pasta(&PROGRAMAS),
                pasta(&PROGRAMAS_X86),
                pasta(&DADOS_DOS_PROGRAMAS),
                appdata,
            ],
        ]
    }
}

#[cfg(not(windows))]
mod conhecidas {
    use std::path::PathBuf;

    pub(super) fn pastas() -> [Vec<Option<PathBuf>>; 2] {
        let v = ["/usr", "/etc", "/bin", "/boot", "/var", "/opt"];
        [Vec::new(), v.iter().map(|p| Some(p.into())).collect()]
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use serde_json::json;

    struct Area(PathBuf);

    impl Area {
        fn nova(nome: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("evengia-livre-{nome}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(p.join("trabalho")).unwrap();
            fs::create_dir_all(p.join("fora")).unwrap();
            Self(fs::canonicalize(p).unwrap())
        }

        fn raiz(&self) -> PathBuf {
            self.0.join("trabalho")
        }

        fn avaliar(&self, pasta: &str) -> Veredito {
            // sem as pastas do sistema: a temporária do teste fica dentro de AppData
            avaliar(
                &self.raiz(),
                &json!({ "nome": "x", "pasta": pasta }),
                &PastasDoSistema::default(),
            )
        }

        fn criar(&self, alvo: &Path) -> Result<Criado, String> {
            let sandbox = std::sync::Arc::new(crate::ProjectSandbox::new(self.raiz()).unwrap());
            criar(&self.raiz(), alvo, "Jogo", None, &Desfazer::new(sandbox))
        }
    }

    impl Drop for Area {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn arvore(p: &Path) -> Vec<String> {
        walkdir::WalkDir::new(p)
            .sort_by_file_name()
            .into_iter()
            .flatten()
            .map(|e| e.path().display().to_string())
            .filter(|p| !p.contains(".evengia"))
            .collect()
    }

    fn recusa(v: Veredito) -> String {
        match v {
            Veredito::Recusa(m) => m,
            v => panic!("devia recusar: {v:?}"),
        }
    }

    #[test]
    fn so_a_pasta_de_trabalho_ou_subpasta_nova() {
        let a = Area::nova("caminhos");
        assert_eq!(a.avaliar(""), Veredito::Livre(a.raiz()));
        assert_eq!(a.avaliar("."), Veredito::Livre(a.raiz()));
        assert_eq!(a.avaliar("jogo"), Veredito::Livre(a.raiz().join("jogo")));
        assert!(recusa(a.avaliar("jogos/novo")).contains("mais de um nível"));
        // absoluto, mas dentro
        let dentro = a.raiz().join("aqui").display().to_string();
        assert_eq!(a.avaliar(&dentro), Veredito::Livre(a.raiz().join("aqui")));
        for fora in [
            "..".to_string(),
            "../fora/x".into(),
            "jogo/../../fora/x".into(),
            a.0.join("fora").join("x").display().to_string(),
        ] {
            let m = recusa(a.avaliar(&fora));
            assert!(m.contains("fora da pasta de trabalho"), "{fora}: {m}");
        }
        fs::create_dir(a.raiz().join("velha")).unwrap();
        assert!(recusa(a.avaliar("velha")).contains("já existe"));
        for ruim in [
            ".claude",
            "nome.",
            "CON",
            "nul",
            "Aux.txt",
            "com1",
            "LPT9.jogo",
            "prn .x",
        ] {
            assert!(
                matches!(a.avaliar(ruim), Veredito::Recusa(_)),
                "{ruim} passou"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn formas_de_escrever_o_caminho_no_windows_nao_enganam() {
        let a = Area::nova("windows");
        let exibida = caminho_exibicao(&a.raiz()).replace('/', "\\");
        // maiúsculas trocadas e prefixo longo são a mesma pasta
        for igual in [
            format!("{}\\novo", exibida.to_uppercase()),
            format!("\\\\?\\{exibida}\\novo"),
        ] {
            assert_eq!(
                a.avaliar(&igual),
                Veredito::Livre(a.raiz().join("novo")),
                "{igual}"
            );
        }
        for fora in [
            "C:novo",
            "\\novo",
            "\\\\servidor-que-nao-existe\\pasta\\x",
            "\\\\.\\C:\\x",
            "a:b",
        ] {
            assert!(
                matches!(a.avaliar(fora), Veredito::Recusa(_)),
                "{fora} passou"
            );
        }
        // o nome curto de uma pasta de fora também é resolvido
        fs::create_dir(a.0.join("pasta comprida de fora")).unwrap();
        let curto = a.0.join("PASTAC~1").join("x");
        if existe(curto.parent().unwrap()) {
            recusa(a.avaliar(&curto.display().to_string()));
        } else {
            eprintln!("este disco não cria nomes 8.3: caso não conferido");
        }
        // junção não pede privilégio de administrador
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(exibida.clone() + "\\atalho")
            .arg(caminho_exibicao(&a.0.join("fora")).replace('/', "\\"))
            .status()
            .unwrap()
            .success();
        assert!(ok);
        assert!(recusa(a.avaliar("atalho/novo")).contains("fora da pasta de trabalho"));
        assert!(recusa(a.avaliar("atalho")).contains("fora da pasta de trabalho"));
    }

    #[test]
    fn pastas_do_sistema_pedem_uma_subpasta() {
        let a = Area::nova("sistema");
        let raiz = a.raiz();
        let args = |p: &str| json!({ "nome": "x", "pasta": p });
        let mesa = PastasDoSistema {
            exatas: vec![raiz.clone()],
            arvores: vec![],
        };
        assert!(recusa(avaliar(&raiz, &args(""), &mesa)).contains("subpasta"));
        assert_eq!(
            avaliar(&raiz, &args("jogo"), &mesa),
            Veredito::Livre(raiz.join("jogo"))
        );
        // no Windows e em Arquivos de Programas, nem subpasta
        let windows = PastasDoSistema {
            exatas: vec![],
            arvores: vec![a.0.clone()],
        };
        recusa(avaliar(&raiz, &args(""), &windows));
        recusa(avaliar(&raiz, &args("jogo"), &windows));
        let disco = raiz.ancestors().last().unwrap();
        assert!(PastasDoSistema::default().proibida(disco), "{disco:?}");
    }

    #[test]
    fn o_sistema_diz_quais_sao_as_pastas() {
        let s = PastasDoSistema::atuais();
        let casa = fs::canonicalize(dirs::home_dir().unwrap()).unwrap();
        assert!(s.proibida(&casa), "{casa:?} em {s:?}");
        assert!(!s.proibida(&casa.join("jogos").join("meu")), "{s:?}");
        #[cfg(windows)]
        for v in [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
        ] {
            let p = fs::canonicalize(std::env::var_os(v).unwrap()).unwrap();
            assert!(s.proibida(&p.join("x")), "{v} = {p:?} em {s:?}");
        }
    }

    #[test]
    fn a_excecao_vale_para_o_primeiro_projeto_so() {
        let a = Area::nova("primeiro");
        assert_eq!(a.avaliar("um"), Veredito::Livre(a.raiz().join("um")));
        a.criar(&a.raiz().join("um")).unwrap();
        for p in ["dois", ""] {
            assert_eq!(a.avaliar(p), Veredito::NaoSeAplica, "{p}");
        }
        // nomes parecidos com os reservados servem
        for n in ["console", "com10", "nulo", "auxiliar"] {
            assert!(nome_simples(n), "{n}");
        }
    }

    #[test]
    fn nem_dentro_de_outro_projeto_nem_trocando_arquivos() {
        let a = Area::nova("projeto");
        fs::write(a.0.join(MANIFESTO_PROJETO), "()").unwrap();
        assert!(recusa(a.avaliar("")).contains("dentro do projeto"));
        assert!(recusa(a.avaliar("jogo")).contains("dentro do projeto"));
        fs::remove_file(a.0.join(MANIFESTO_PROJETO)).unwrap();
        // com projeto na pasta, ou pedindo para trocar, vale a confirmação de sempre
        let trocar = json!({ "nome": "x", "sobrescrever": true });
        let nada = PastasDoSistema::default();
        assert_eq!(avaliar(&a.raiz(), &trocar, &nada), Veredito::NaoSeAplica);
        fs::write(a.raiz().join(MANIFESTO_PROJETO), "()").unwrap();
        assert_eq!(a.avaliar(""), Veredito::NaoSeAplica);
    }

    #[test]
    fn conflito_recusa_inteiro_e_diz_qual() {
        let a = Area::nova("conflito");
        fs::write(a.raiz().join("CLAUDE.md"), "meu").unwrap();
        fs::write(a.raiz().join("cenas"), "sou um arquivo").unwrap();
        fs::write(a.raiz().join("notas.txt"), "minhas").unwrap();
        let antes = arvore(&a.0);
        let m = a.criar(&a.raiz()).unwrap_err();
        assert!(m.contains("CLAUDE.md") && m.contains("cenas"), "{m}");
        assert_eq!(arvore(&a.0), antes);
        assert_eq!(
            fs::read_to_string(a.raiz().join("CLAUDE.md")).unwrap(),
            "meu"
        );
        // sem conflito, o que já havia fica
        fs::remove_file(a.raiz().join("CLAUDE.md")).unwrap();
        fs::remove_file(a.raiz().join("cenas")).unwrap();
        let c = a.criar(&a.raiz()).unwrap();
        assert!(c.arquivos.iter().any(|x| x == MANIFESTO_PROJETO));
        assert!(!c.arquivos.iter().any(|x| x == ".mcp.json"));
        assert_eq!(
            fs::read_to_string(a.raiz().join("notas.txt")).unwrap(),
            "minhas"
        );
    }

    #[test]
    fn falha_no_meio_tira_so_o_que_nasceu_aqui() {
        let a = Area::nova("meio");
        let (raiz, de) = (a.raiz(), a.0.join("fora"));
        fs::create_dir(raiz.join("cenas")).unwrap();
        fs::write(raiz.join("cenas").join("minha.txt"), "minha").unwrap();
        for f in ["a.txt", "b.txt", "c.txt"] {
            fs::write(de.join(f), "novo").unwrap();
        }
        // surgiu depois da conferência
        fs::write(raiz.join("b.txt"), "do outro").unwrap();
        let antes = arvore(&raiz);
        let mut feito = Feito::default();
        let e = gravar(
            &raiz,
            &raiz,
            &de,
            &["cenas".into(), "ui".into()],
            &["a.txt".into(), "b.txt".into(), "c.txt".into()],
            &mut feito,
        )
        .unwrap_err();
        assert!(e.contains("b.txt"), "{e}");
        feito.voltar();
        assert_eq!(arvore(&raiz), antes);
        assert_eq!(fs::read_to_string(raiz.join("b.txt")).unwrap(), "do outro");
    }

    #[test]
    fn subpasta_nasce_com_as_permissoes_de_sempre() {
        let a = Area::nova("permissoes");
        // a pasta de trabalho tem tudo liberado; o projeto novo não herda
        fs::create_dir(a.raiz().join(".evengia")).unwrap();
        let alvo = a.raiz().join("jogo");
        let c = a.criar(&alvo).unwrap();
        assert_eq!(c.pasta, alvo);
        assert!(alvo.join(MANIFESTO_PROJETO).is_file());
        let s = crate::PermissionStore::carregar(&alvo);
        assert_eq!(s.config(), crate::PermissionConfig::default());
        assert!(alvo.join(".evengia").join("mcp-permissoes.ron").is_file());
    }
}
