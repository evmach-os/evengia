//! Linguagem dos scripts do projeto: uma só, declarada em `configuracoes.scripts.linguagem` do
//! manifesto ou, sem declaração, a dos arquivos de `scripts/` (docs/CONTRATO-SCRIPTS.md §1).

use super::Project;
use crate::value::Value;
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// Chave das `configuracoes` do manifesto com os ajustes dos scripts.
pub const CONFIG_SCRIPTS: &str = "scripts";
/// Tempo máximo de uma chamada a um script com o jogo andando, em CPU, sem declaração no projeto.
pub const TEMPO_MAXIMO_PADRAO: Duration = Duration::from_millis(50);

/// Linguagem dos scripts do jogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Linguagem {
    /// C# (`.cs`).
    CSharp,
    /// Lua (`.lua`).
    Lua,
    /// TypeScript e JavaScript (`.ts` e `.js`, que podem andar juntos).
    TypeScript,
}

impl Linguagem {
    /// Nome no manifesto.
    pub fn nome(self) -> &'static str {
        match self {
            Linguagem::CSharp => "csharp",
            Linguagem::Lua => "lua",
            Linguagem::TypeScript => "typescript",
        }
    }

    /// Extensões dos arquivos, sem ponto.
    pub fn extensoes(self) -> &'static [&'static str] {
        match self {
            Linguagem::CSharp => &["cs"],
            Linguagem::Lua => &["lua"],
            Linguagem::TypeScript => &["ts", "js"],
        }
    }

    /// Pelo nome do manifesto (`javascript` é o mesmo que `typescript`).
    pub fn do_nome(nome: &str) -> Option<Self> {
        if nome == "javascript" {
            return Some(Self::TypeScript);
        }
        [Self::CSharp, Self::Lua, Self::TypeScript]
            .into_iter()
            .find(|l| l.nome() == nome)
    }

    fn do_arquivo(nome: &str) -> Option<Self> {
        let nome = nome.to_lowercase();
        if nome.ends_with(".d.ts") {
            return None;
        }
        let (_, ext) = nome.rsplit_once('.')?;
        [Self::CSharp, Self::Lua, Self::TypeScript]
            .into_iter()
            .find(|l| l.extensoes().contains(&ext))
    }
}

/// Arquivos de script da pasta, relativos a ela, com `/`, em ordem. `bin/`, `obj/`, pastas ocultas e
/// `.d.ts` não contam.
pub fn arquivos_de_script(pasta: &Path) -> Vec<(Linguagem, String)> {
    let mut v = Vec::new();
    for e in walkdir::WalkDir::new(pasta)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.depth() == 0 || !(n == "bin" || n == "obj" || n.starts_with('.'))
        })
        .filter_map(Result::ok)
    {
        if e.file_type().is_file()
            && let Some(l) = Linguagem::do_arquivo(&e.file_name().to_string_lossy())
        {
            let rel = e.path().strip_prefix(pasta).unwrap_or(e.path());
            v.push((l, rel.to_string_lossy().replace('\\', "/")));
        }
    }
    v
}

fn ajuste<'a>(projeto: &'a Project, nome: &str) -> Result<Option<&'a Value>, String> {
    match projeto.setting(CONFIG_SCRIPTS) {
        None => Ok(None),
        Some(Value::Map(m)) => Ok(m.get(nome)),
        Some(_) => Err(format!(
            "projeto.evengia.ron: configuracoes.{CONFIG_SCRIPTS} precisa ser um mapa, como {{\"linguagem\": \"csharp\"}}"
        )),
    }
}

/// Linguagem dos scripts do projeto. `Ok(None)` = sem declaração e sem scripts.
pub fn linguagem_dos_scripts(projeto: &Project) -> Result<Option<Linguagem>, String> {
    let declarada = match ajuste(projeto, "linguagem")? {
        None => None,
        Some(v) => {
            let nome = v.as_str().unwrap_or_default();
            Some(Linguagem::do_nome(nome).ok_or_else(|| {
                format!(
                    "projeto.evengia.ron: linguagem de scripts desconhecida \"{nome}\" (use csharp, lua, typescript ou javascript)"
                )
            })?)
        }
    };
    let mut achadas: BTreeMap<Linguagem, String> = BTreeMap::new();
    for (l, arquivo) in arquivos_de_script(&projeto.raiz.join("scripts")) {
        achadas.entry(l).or_insert(arquivo);
    }
    if let Some(l) = declarada {
        if let Some((outra, arquivo)) = achadas.iter().find(|(x, _)| **x != l) {
            return Err(format!(
                "o projeto declara scripts em {}, mas scripts/{arquivo} é {}: use uma linguagem só",
                l.nome(),
                outra.nome()
            ));
        }
        return Ok(Some(l));
    }
    if achadas.len() > 1 {
        let lista: Vec<String> = achadas
            .iter()
            .map(|(l, a)| format!("{} (scripts/{a})", l.nome()))
            .collect();
        return Err(format!(
            "scripts em mais de uma linguagem: {}; o projeto usa uma só",
            lista.join(", ")
        ));
    }
    Ok(achadas.into_keys().next())
}

/// Tempo máximo de uma chamada a um script (`configuracoes.scripts.tempo_maximo_ms`).
pub fn tempo_maximo_dos_scripts(projeto: &Project) -> Result<Duration, String> {
    let Some(v) = ajuste(projeto, "tempo_maximo_ms")? else {
        return Ok(TEMPO_MAXIMO_PADRAO);
    };
    v.as_i64()
        .filter(|n| (10..=60_000).contains(n))
        .map(|n| Duration::from_millis(n as u64))
        .ok_or_else(|| {
            "projeto.evengia.ron: configuracoes.scripts.tempo_maximo_ms precisa ser um inteiro de 10 a 60000".into()
        })
}

/// Orçamento de tempo de todos os scripts juntos em cada passo, se o projeto o fixa
/// (`configuracoes.scripts.orcamento_ms`). Sem isso, [`orcamento_do_passo`].
pub fn orcamento_dos_scripts(projeto: &Project) -> Result<Option<Duration>, String> {
    let Some(v) = ajuste(projeto, "orcamento_ms")? else {
        return Ok(None);
    };
    v.as_f64()
        .filter(|n| (0.5..=100.0).contains(n))
        .map(|n| Some(Duration::from_secs_f64(n / 1000.0)))
        .ok_or_else(|| {
            "projeto.evengia.ron: configuracoes.scripts.orcamento_ms precisa ser um número de 0,5 a 100".into()
        })
}

/// Orçamento padrão num passo de `dt` segundos: 25% do passo, de 2 a 4 ms.
pub fn orcamento_do_passo(dt: f64) -> Duration {
    Duration::from_secs_f64((dt * 0.25).clamp(0.002, 0.004))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn extensao_decide_e_declaracao_de_tipos_nao_conta() {
        assert_eq!(Linguagem::do_arquivo("A.CS"), Some(Linguagem::CSharp));
        assert_eq!(Linguagem::do_arquivo("a.lua"), Some(Linguagem::Lua));
        assert_eq!(Linguagem::do_arquivo("a.ts"), Some(Linguagem::TypeScript));
        assert_eq!(Linguagem::do_arquivo("a.js"), Some(Linguagem::TypeScript));
        assert_eq!(
            Linguagem::do_nome("javascript"),
            Some(Linguagem::TypeScript)
        );
        assert_eq!(Linguagem::do_arquivo("evengia.d.ts"), None);
        assert_eq!(Linguagem::do_arquivo("leia"), None);
    }

    #[test]
    fn duas_linguagens_ou_arquivo_fora_da_declarada_dao_erro() {
        let raiz = std::env::temp_dir().join(format!("evengia-linguagem-{}", std::process::id()));
        let mut p = Project::create(&raiz, "teste").expect("projeto");
        for (_, a) in arquivos_de_script(&raiz.join("scripts")) {
            std::fs::remove_file(raiz.join("scripts").join(a)).expect("limpar");
        }
        std::fs::write(raiz.join("scripts/a.lua"), "").expect("lua");
        assert_eq!(linguagem_dos_scripts(&p), Ok(Some(Linguagem::Lua)));
        std::fs::write(raiz.join("scripts/b.cs"), "").expect("cs");
        let e = linguagem_dos_scripts(&p).expect_err("mistura");
        assert!(
            e.contains("scripts/a.lua") && e.contains("scripts/b.cs"),
            "{e}"
        );
        std::fs::remove_file(raiz.join("scripts/b.cs")).expect("apagar");
        p.manifesto.configuracoes.insert(
            CONFIG_SCRIPTS.into(),
            Value::Map([("linguagem".to_string(), Value::Text("csharp".into()))].into()),
        );
        let e = linguagem_dos_scripts(&p).expect_err("declarada");
        assert!(e.contains("scripts/a.lua"), "{e}");
        let _ = std::fs::remove_dir_all(&raiz);
    }
}
