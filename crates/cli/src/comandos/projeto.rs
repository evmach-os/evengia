//! `evengia novo`, `abrir`, `empacotar` e `desempacotar`.

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use clap::Args;

use super::{bytes_legiveis, pasta_do_projeto};

/// `evengia novo`.
#[derive(Debug, Clone, Args)]
pub struct ArgsNovo {
    /// Pasta do projeto novo (vazia ou inexistente).
    #[arg(required_unless_present = "listar_modelos")]
    pub pasta: Option<PathBuf>,
    /// Modelo de jogo para começar (veja `--listar-modelos`; sem ele, um projeto básico).
    #[arg(long, value_name = "NOME")]
    pub modelo: Option<String>,
    /// Lista os modelos de jogo e sai.
    #[arg(long)]
    pub listar_modelos: bool,
    /// Nome do projeto (padrão: o nome da pasta).
    #[arg(long)]
    pub nome: Option<String>,
    /// Grava no `.mcp.json` o caminho absoluto do `evengia-mcp` ao lado deste executável (em vez
    /// de depender do PATH).
    #[arg(long)]
    pub mcp_absoluto: bool,
}

/// Caminho do `evengia-mcp` ao lado do executável atual.
pub fn evengia_mcp_ao_lado() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let nome = if cfg!(windows) {
        "evengia-mcp.exe"
    } else {
        "evengia-mcp"
    };
    let p = exe.parent()?.join(nome);
    p.is_file().then_some(p)
}

fn listar_modelos() -> anyhow::Result<ExitCode> {
    let modelos = api::modelos_de_jogo();
    if modelos.is_empty() {
        anyhow::bail!("esta instalação não tem a pasta templates/jogos");
    }
    println!("Modelos de jogo (evengia novo <pasta> --modelo <nome>):");
    for m in modelos {
        println!("  {}\n      {}. {}", m.nome, m.titulo, m.descricao);
    }
    Ok(ExitCode::SUCCESS)
}

/// Cria o projeto a partir do modelo básico (com `.mcp.json` e `CLAUDE.md`) ou de um de jogo.
pub fn novo(a: ArgsNovo) -> anyhow::Result<ExitCode> {
    if a.listar_modelos {
        return listar_modelos();
    }
    let pasta = std::path::absolute(a.pasta.context("informe a pasta do projeto novo")?)?;
    let nome = match &a.nome {
        Some(n) => n.clone(),
        None => pasta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Projeto".into()),
    };
    api::criar_projeto(&pasta, &nome, a.modelo.as_deref())
        .map_err(|e| anyhow::anyhow!("{e}"))
        .with_context(|| format!("criar o projeto em {}", pasta.display()))?;
    let (p, _) = world::Project::open(&pasta)?;
    if a.mcp_absoluto {
        let exe = evengia_mcp_ao_lado().context(
            "evengia-mcp não está ao lado do evengia; compile o crate cli ou use o .mcp.json padrão (evengia-mcp no PATH)",
        )?;
        let mcp = serde_json::json!({
            "mcpServers": {
                "evengia": {
                    "type": "stdio",
                    "command": exe.to_string_lossy().replace('\\', "/"),
                    "args": ["--projeto", "."],
                }
            }
        });
        super::gravar_json(&p.raiz.join(".mcp.json"), &mcp)?;
    }
    let arquivos = p.list_files();
    println!(
        "Projeto \"{nome}\" criado em {} ({} arquivos).",
        p.raiz.display(),
        arquivos.len()
    );
    println!("Cena inicial: {}", p.manifesto.cena_inicial);
    println!(
        "Claude Code: abra a pasta com `claude` e aprove o servidor `evengia` do .mcp.json (uma vez)."
    );
    println!("Validar: evengia validar {}", pasta.display());
    Ok(ExitCode::SUCCESS)
}

/// `evengia abrir`.
#[derive(Debug, Clone, Args)]
pub struct ArgsAbrir {
    /// Pasta do projeto (padrão: a atual ou acima).
    pub pasta: Option<PathBuf>,
    /// Cena a abrir (padrão: a cena inicial).
    #[arg(long)]
    pub cena: Option<String>,
    /// Reescreve arquivos de formato antigo no formato atual (com cópia em `.evengia/migracao/`).
    #[arg(long)]
    pub migrar: bool,
}

/// Abre o projeto: manifesto, versões, migração opcional, validação e a cena montada.
pub fn abrir(a: ArgsAbrir) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.pasta)?;
    let (mut proj, avisos) =
        world::Project::open(&raiz).with_context(|| format!("abrir {}", raiz.display()))?;
    let m = &proj.manifesto;
    println!(
        "Projeto \"{}\" (engine {}) em {}",
        m.nome,
        m.versao_engine,
        proj.raiz.display()
    );
    println!("Cena inicial: {}", m.cena_inicial);
    println!("Cenas: {}", proj.scenes().join(", "));
    println!("Prefabs: {}", proj.prefabs().join(", "));
    for av in &avisos {
        println!("aviso de versão: {av:?}");
    }
    if a.migrar {
        let r = proj.migrate::<game::GameRules>()?;
        println!(
            "Migração: {} migrado(s), {} pendente(s), manifesto {}",
            r.migrados.len(),
            r.pendentes.len(),
            if r.manifesto_atualizado {
                "atualizado"
            } else {
                "sem mudança"
            }
        );
    }
    let rel = mcp::validacao::validar_projeto(&raiz, &raiz);
    for d in rel.diagnosticos.iter().take(50) {
        println!("{d}");
    }
    println!("Validação: {}", rel.resumo());
    let mut cfg = EngineConfig::new(&raiz, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    if let Some(c) = &a.cena {
        cfg = cfg.with_scene(c);
    }
    let inicio = std::time::Instant::now();
    let mut e = Engine::open(cfg).map_err(|x| anyhow::anyhow!("a engine não abriu: {x}"))?;
    let info = e.info();
    let s = e.state();
    println!(
        "Cena {} ({}) montada em {:.2} s: {} partículas, {} restrições, {} corpos, {} entidades",
        info.cena,
        info.dim,
        inicio.elapsed().as_secs_f64(),
        s.particulas,
        s.restricoes,
        s.corpos,
        e.entities("", "").len()
    );
    for d in &e.world().diagnosticos {
        println!("mundo: {d}");
    }
    e.close();
    Ok(if rel.ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// `evengia empacotar`.
#[derive(Debug, Clone, Args)]
pub struct ArgsEmpacotar {
    /// Pasta do projeto (padrão: a atual ou acima).
    pub pasta: Option<PathBuf>,
    /// Arquivo de saída (padrão: `<nome>.evpack` na pasta atual).
    #[arg(long)]
    pub saida: Option<PathBuf>,
}

/// Gera o `.evpack`.
pub fn empacotar(a: ArgsEmpacotar) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.pasta)?;
    let (proj, _) = world::Project::open(&raiz)?;
    let saida = a.saida.unwrap_or_else(|| {
        PathBuf::from(format!(
            "{}.evpack",
            proj.manifesto
                .nome
                .chars()
                .map(|c| if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                })
                .collect::<String>()
        ))
    });
    let r =
        world::pack(&raiz, &saida).with_context(|| format!("empacotar em {}", saida.display()))?;
    println!(
        "Pacote {}: {} arquivo(s), {} → {}{}",
        r.saida.display(),
        r.arquivos,
        bytes_legiveis(r.bytes_originais),
        bytes_legiveis(r.bytes_pacote),
        if r.ignorados.is_empty() {
            String::new()
        } else {
            format!(" ({} ignorado(s))", r.ignorados.len())
        }
    );
    Ok(ExitCode::SUCCESS)
}

/// `evengia desempacotar`.
#[derive(Debug, Clone, Args)]
pub struct ArgsDesempacotar {
    /// Arquivo `.evpack`.
    pub arquivo: PathBuf,
    /// Pasta de destino (vazia ou inexistente).
    pub destino: PathBuf,
}

/// Abre o `.evpack` numa pasta.
pub fn desempacotar(a: ArgsDesempacotar) -> anyhow::Result<ExitCode> {
    let r = world::unpack(&a.arquivo, &a.destino)
        .with_context(|| format!("desempacotar {}", a.arquivo.display()))?;
    println!(
        "Projeto aberto em {}: {} arquivo(s).",
        r.destino.display(),
        r.arquivos.len()
    );
    Ok(ExitCode::SUCCESS)
}
