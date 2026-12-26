//! Localização do Blender e do add-on, sem abrir programa nenhum.

use crate::ErroBlender;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// Menor versão aceita.
pub const VERSAO_MINIMA: (u32, u32) = (5, 0);
/// Variável que aponta o executável.
pub const VAR_EXECUTAVEL: &str = "EVENGIA_BLENDER";
/// Variável que aponta a pasta do add-on.
pub const VAR_ADDON: &str = "EVENGIA_BLENDER_ADDON";

/// Instalação do Blender.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Instalacao {
    /// Executável.
    pub executavel: PathBuf,
    /// Versão (maior, menor). `None` = não deu para saber sem abrir.
    pub versao: Option<(u32, u32)>,
}

impl Instalacao {
    /// Versão em texto.
    pub fn versao_texto(&self) -> String {
        self.versao
            .map_or_else(|| "desconhecida".into(), |(a, b)| format!("{a}.{b}"))
    }
}

fn ler_versao(texto: &str) -> Option<(u32, u32)> {
    let (a, b) = texto.split_once('.')?;
    let b: String = b.chars().take_while(char::is_ascii_digit).collect();
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// O Blender guarda os dados numa pasta com o nome da versão ao lado do executável (`5.3/scripts`).
fn versao_pela_pasta(exe: &Path) -> Option<(u32, u32)> {
    let pasta = exe.parent()?;
    std::fs::read_dir(pasta)
        .ok()?
        .flatten()
        .filter(|e| e.path().join("scripts").is_dir())
        .filter_map(|e| ler_versao(&e.file_name().to_string_lossy()))
        .max()
}

fn nome_executavel() -> &'static str {
    if cfg!(windows) {
        "blender.exe"
    } else {
        "blender"
    }
}

fn examinar(caminho: &Path) -> Option<Instalacao> {
    let exe = if caminho.is_dir() {
        caminho.join(nome_executavel())
    } else {
        caminho.to_path_buf()
    };
    exe.is_file().then(|| Instalacao {
        versao: versao_pela_pasta(&exe),
        executavel: exe,
    })
}

#[cfg(windows)]
fn do_registro() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
    let mut achados = Vec::new();
    for (raiz, chave) in [
        (HKEY_CLASSES_ROOT, r"blendfile\shell\open\command"),
        (
            HKEY_CURRENT_USER,
            r"Software\Classes\blendfile\shell\open\command",
        ),
    ] {
        let Ok(k) = RegKey::predef(raiz).open_subkey(chave) else {
            continue;
        };
        let Ok(comando) = k.get_value::<String, _>("") else {
            continue;
        };
        // "C:\...\blender-launcher.exe" "%1"
        let exe = comando
            .strip_prefix('"')
            .and_then(|r| r.split('"').next())
            .unwrap_or(&comando);
        if let Some(p) = Path::new(exe).parent() {
            achados.push(p.to_path_buf());
        }
    }
    achados
}

#[cfg(not(windows))]
fn do_registro() -> Vec<PathBuf> {
    Vec::new()
}

fn candidatos() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
        let Some(base) = std::env::var_os(var).map(PathBuf::from) else {
            continue;
        };
        if let Ok(lista) = std::fs::read_dir(base.join("Blender Foundation")) {
            v.extend(lista.flatten().map(|e| e.path()));
        }
        v.push(base.join("Steam/steamapps/common/Blender"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        && let Ok(lista) = std::fs::read_dir(local.join("Programs/Blender Foundation"))
    {
        v.extend(lista.flatten().map(|e| e.path()));
    }
    v.extend(do_registro());
    if let Ok(p) = which::which("blender") {
        v.push(p);
    }
    v
}

/// Todas as instalações achadas, da mais nova para a mais antiga.
pub fn localizar_todas() -> Vec<Instalacao> {
    let mut v: Vec<Instalacao> = candidatos().iter().filter_map(|c| examinar(c)).collect();
    v.sort_by(|a, b| {
        b.versao
            .cmp(&a.versao)
            .then_with(|| a.executavel.cmp(&b.executavel))
    });
    v.dedup_by(|a, b| a.executavel == b.executavel);
    v
}

fn conferir(i: Instalacao) -> Result<Instalacao, ErroBlender> {
    match i.versao {
        Some(v) if v < VERSAO_MINIMA => Err(ErroBlender::VersaoAntiga {
            versao: i.versao_texto(),
            caminho: i.executavel,
            minimo: minimo(),
        }),
        // versão ilegível: o add-on confere ao ligar
        _ => Ok(i),
    }
}

fn minimo() -> String {
    format!("{}.{}", VERSAO_MINIMA.0, VERSAO_MINIMA.1)
}

/// Parte de `%APPDATA%/Evengia/ferramentas.ron` (Ferramentas externas do editor) que interessa aqui.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct FerramentasDoUsuario {
    ferramentas: std::collections::BTreeMap<String, EscolhaDoUsuario>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct EscolhaDoUsuario {
    caminho_manual: Option<PathBuf>,
}

/// Caminho do Blender num texto de `ferramentas.ron`. Arquivo de outra versão ou estragado: nenhum.
fn caminho_no_arquivo(texto: &str) -> Option<PathBuf> {
    ron::from_str::<FerramentasDoUsuario>(texto)
        .ok()?
        .ferramentas
        .remove("blender")?
        .caminho_manual
}

/// Caminho que o usuário informou no editor, em Ferramentas externas.
fn do_usuario() -> Option<PathBuf> {
    let arquivo = pastas::para_ler("ferramentas.ron")?;
    caminho_no_arquivo(&std::fs::read_to_string(arquivo).ok()?)
}

/// Acha o Blender: `manual` (executável ou pasta), depois `EVENGIA_BLENDER`, o caminho informado no
/// editor, as pastas conhecidas, o registro e o `PATH`. Caminho informado que não serve é erro, não
/// é ignorado.
pub fn localizar(manual: Option<&Path>) -> Result<Instalacao, ErroBlender> {
    let informado = manual
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os(VAR_EXECUTAVEL).map(PathBuf::from))
        .or_else(do_usuario);
    if let Some(p) = informado {
        return examinar(&p)
            .ok_or_else(|| {
                ErroBlender::es(
                    "caminho informado do Blender",
                    format!("{} não existe", p.display()),
                )
            })
            .and_then(conferir);
    }
    match localizar_todas().into_iter().next() {
        Some(i) => conferir(i),
        None => Err(ErroBlender::NaoInstalado { minimo: minimo() }),
    }
}

/// Pasta do add-on: `manual`, `EVENGIA_BLENDER_ADDON`, `tools/evengia-blender` ao lado do executável
/// (ou acima dele) e, em desenvolvimento, a do repositório.
pub fn localizar_addon(manual: Option<&Path>) -> Result<PathBuf, ErroBlender> {
    let serve = |p: &Path| p.join("iniciar.py").is_file();
    if let Some(p) = manual
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os(VAR_ADDON).map(PathBuf::from))
    {
        return if serve(&p) {
            Ok(p)
        } else {
            Err(ErroBlender::AddonAusente(p.display().to_string()))
        };
    }
    let mut tentados = Vec::new();
    let exe = std::env::current_exe().ok();
    let acima = exe.iter().flat_map(|e| e.ancestors().skip(1).take(5));
    let repo = pastas::desenvolvimento::repositorio();
    for base in acima.map(Path::to_path_buf).chain(repo) {
        let p = base.join("tools").join("evengia-blender");
        if serve(&p) {
            return Ok(p);
        }
        tentados.push(p.display().to_string());
    }
    Err(ErroBlender::AddonAusente(tentados.join("; ")))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_o_caminho_informado_no_editor() {
        let t = r#"// Ferramentas externas da Evengia (editado pelo editor).
(
    versao: 1,
    primeira_abertura_concluida: true,
    ferramentas: {
        "blender": (pulada: false, lembrar_depois_ate: None, caminho_manual: Some("D:/b/blender.exe")),
        "claude": (pulada: true, lembrar_depois_ate: Some(5), caminho_manual: None),
    },
    registros_claude: {},
)"#;
        assert_eq!(
            caminho_no_arquivo(t),
            Some(PathBuf::from("D:/b/blender.exe"))
        );
        assert_eq!(caminho_no_arquivo("(versao: 1)"), None);
        assert_eq!(caminho_no_arquivo("lixo"), None);
    }

    #[test]
    fn le_versao() {
        assert_eq!(ler_versao("5.3"), Some((5, 3)));
        assert_eq!(ler_versao("4.2.1 LTS"), Some((4, 2)));
        assert_eq!(ler_versao("scripts"), None);
    }

    #[test]
    fn caminho_informado_errado_da_erro() {
        let e = localizar(Some(Path::new("Z:/nao/existe/blender.exe"))).unwrap_err();
        assert!(matches!(e, ErroBlender::Es { .. }), "{e}");
    }

    #[test]
    fn versao_antiga_e_recusada() {
        let i = Instalacao {
            executavel: "blender.exe".into(),
            versao: Some((4, 2)),
        };
        assert!(matches!(conferir(i), Err(ErroBlender::VersaoAntiga { .. })));
    }

    #[test]
    fn acha_addon_do_repositorio() {
        assert!(localizar_addon(None).is_ok());
    }
}
