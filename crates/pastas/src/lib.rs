//! Onde a Evengia guarda o que é do usuário: preferências do editor, opções, controles e saves dos
//! jogos, decisões sobre IA e o cache dos jogos exportados. Todo programa daqui (editor, runtime,
//! jogo exportado, `evengia` e `evengia-mcp`) pergunta a este módulo; nenhum procura a pasta sozinho.
//!
//! Vale o primeiro que existir:
//! 1. a variável [`ENV_DADOS`], com a pasta;
//! 2. o arquivo [`ARQUIVO_PORTATIL`] ao lado do programa (ou, com o programa em `bin/`, na pasta
//!    acima): os dados ficam em `dados/`, junto dele;
//! 3. a pasta do usuário no sistema (`%APPDATA%\Evengia`, com o cache em `%LOCALAPPDATA%\Evengia`).

pub mod desenvolvimento;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Variável de ambiente com a pasta dos dados.
pub const ENV_DADOS: &str = "EVENGIA_DADOS";
/// Arquivo que, ao lado do programa, deixa os dados na própria pasta. O conteúdo não importa.
pub const ARQUIVO_PORTATIL: &str = "portatil.txt";
/// Pasta dos dados no modo portátil.
pub const PASTA_PORTATIL: &str = "dados";
/// Nome da pasta dentro das pastas do sistema.
const NOME: &str = "Evengia";

/// De onde veio a escolha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origem {
    /// [`ENV_DADOS`].
    Variavel,
    /// [`ARQUIVO_PORTATIL`].
    Portatil,
    /// A pasta do usuário no sistema.
    Sistema,
}

/// As pastas em uso. Nada é criado aqui.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pastas {
    /// O que tem de durar. `None` = o sistema não informou a pasta do usuário.
    pub dados: Option<PathBuf>,
    /// O que pode ser refeito.
    pub cache: Option<PathBuf>,
    /// Quem escolheu.
    pub origem: Origem,
}

impl Pastas {
    fn em(dados: PathBuf, origem: Origem) -> Self {
        Self {
            cache: Some(dados.join("cache")),
            dados: Some(dados),
            origem,
        }
    }

    /// A escolha para um programa em `exe`, com a variável dada.
    fn escolher(variavel: Option<PathBuf>, exe: Option<&Path>) -> Self {
        if let Some(p) = variavel.filter(|p| !p.as_os_str().is_empty()) {
            // relativa, mudaria com a pasta atual de cada programa
            let p = std::path::absolute(&p).unwrap_or(p);
            return Self::em(p, Origem::Variavel);
        }
        if let Some(ao_lado) = exe.and_then(Path::parent) {
            let acima = ao_lado
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                .then(|| ao_lado.parent())
                .flatten();
            for p in [Some(ao_lado), acima].into_iter().flatten() {
                if p.join(ARQUIVO_PORTATIL).is_file() {
                    return Self::em(p.join(PASTA_PORTATIL), Origem::Portatil);
                }
            }
        }
        Self {
            dados: dirs::config_dir().map(|p| p.join(NOME)),
            cache: dirs::cache_dir().map(|p| p.join(NOME)),
            origem: Origem::Sistema,
        }
    }
}

impl fmt::Display for Pastas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.dados {
            Some(p) => write!(f, "{}", p.display())?,
            None => f.write_str("sem pasta do usuário")?,
        }
        f.write_str(match self.origem {
            Origem::Variavel => " (de EVENGIA_DADOS)",
            Origem::Portatil => " (portátil)",
            Origem::Sistema => "",
        })
    }
}

/// As pastas deste processo, escolhidas na primeira chamada.
pub fn pastas() -> &'static Pastas {
    static P: OnceLock<Pastas> = OnceLock::new();
    P.get_or_init(|| {
        Pastas::escolher(
            std::env::var_os(ENV_DADOS).map(PathBuf::from),
            std::env::current_exe().ok().as_deref(),
        )
    })
}

/// Pasta do que tem de durar.
pub fn dados() -> Option<PathBuf> {
    pastas().dados.clone()
}

/// Onde ler um arquivo de configuração que diz o que há nesta máquina (Blender, IA local). No modo
/// portátil, enquanto ele não existir nos dados daqui, vale o da pasta do sistema, só para leitura.
pub fn para_ler(arquivo: &str) -> Option<PathBuf> {
    let p = pastas();
    let sistema = dirs::config_dir().map(|c| c.join(NOME));
    escolher_leitura(p, sistema, arquivo)
}

fn escolher_leitura(p: &Pastas, sistema: Option<PathBuf>, arquivo: &str) -> Option<PathBuf> {
    let daqui = p.dados.as_ref()?.join(arquivo);
    if p.origem == Origem::Portatil
        && !daqui.exists()
        && let Some(s) = sistema.map(|s| s.join(arquivo)).filter(|s| s.is_file())
    {
        return Some(s);
    }
    Some(daqui)
}

/// Pasta do que pode ser refeito.
pub fn cache() -> Option<PathBuf> {
    pastas().cache.clone()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn portatil_acha_o_que_o_sistema_ja_sabe() {
        let raiz = std::env::temp_dir().join(format!("evengia-leitura-{}", std::process::id()));
        let (sistema, dados) = (raiz.join("sistema"), raiz.join("dados"));
        std::fs::create_dir_all(&sistema).unwrap();
        std::fs::create_dir_all(&dados).unwrap();
        std::fs::write(sistema.join("a.ron"), "").unwrap();
        let ler = |origem, nome| {
            escolher_leitura(
                &Pastas::em(dados.clone(), origem),
                Some(sistema.clone()),
                nome,
            )
        };
        assert_eq!(ler(Origem::Portatil, "a.ron"), Some(sistema.join("a.ron")));
        assert_eq!(ler(Origem::Portatil, "b.ron"), Some(dados.join("b.ron")));
        // com a pasta escolhida, nada de fora entra
        assert_eq!(ler(Origem::Variavel, "a.ron"), Some(dados.join("a.ron")));
        std::fs::write(dados.join("a.ron"), "").unwrap();
        assert_eq!(ler(Origem::Portatil, "a.ron"), Some(dados.join("a.ron")));
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    fn ordem_da_escolha() {
        let raiz = std::env::temp_dir().join(format!("evengia-pastas é {}", std::process::id()));
        let bin = raiz.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("programa.exe");
        assert_eq!(Pastas::escolher(None, Some(&exe)).origem, Origem::Sistema);

        // na raiz do portátil, com o programa em bin/
        std::fs::write(raiz.join(ARQUIVO_PORTATIL), "").unwrap();
        let p = Pastas::escolher(None, Some(&exe));
        assert_eq!(p.origem, Origem::Portatil);
        assert_eq!(p.dados, Some(raiz.join("dados")));
        assert_eq!(p.cache, Some(raiz.join("dados").join("cache")));
        // numa pasta que não é bin/, o arquivo da pasta de cima não vale
        let outro = raiz.join("jogo").join("jogo.exe");
        assert_eq!(Pastas::escolher(None, Some(&outro)).origem, Origem::Sistema);

        // a variável vence; vazia, não conta
        let v = Pastas::escolher(Some(raiz.join("meus")), Some(&exe));
        assert_eq!(
            (v.dados, v.origem),
            (Some(raiz.join("meus")), Origem::Variavel)
        );
        let vazia = Pastas::escolher(Some(PathBuf::new()), Some(&exe));
        assert_eq!(vazia.origem, Origem::Portatil);
        let relativa = Pastas::escolher(Some("x".into()), None);
        assert!(relativa.dados.unwrap().is_absolute());
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
