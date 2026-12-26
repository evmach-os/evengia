//! `evengia mcp registrar|remover|estado`: o servidor MCP no Claude Code, no Codex e no Grok
//! (`mcp::registro`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Subcommand, ValueEnum};
use mcp::registro::{Ligacao, Programa, conferir};

/// Programa de IA.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum QualPrograma {
    /// Claude Code.
    Claude,
    /// Codex CLI.
    Codex,
    /// Grok CLI.
    Grok,
}

impl From<QualPrograma> for Programa {
    fn from(q: QualPrograma) -> Self {
        match q {
            QualPrograma::Claude => Programa::Claude,
            QualPrograma::Codex => Programa::Codex,
            QualPrograma::Grok => Programa::Grok,
        }
    }
}

/// Onde mexer.
#[derive(Clone, Debug, Args)]
pub struct Onde {
    /// Programa.
    pub programa: QualPrograma,
    /// Pasta de configuração do programa (padrão: a da variável dele, ou a do usuário).
    #[arg(long, value_name = "PASTA")]
    pub config: Option<PathBuf>,
}

impl Onde {
    fn arquivo(&self) -> anyhow::Result<PathBuf> {
        let p: Programa = self.programa.into();
        match &self.config {
            Some(c) => Ok(p.arquivo_em(c)),
            None => p
                .arquivos()
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("a pasta do usuário não foi encontrada")),
        }
    }
}

/// Ações sobre o registro.
#[derive(Clone, Debug, Subcommand)]
pub enum AcaoMcp {
    /// Registra o servidor da Evengia no programa (faz cópia de segurança da configuração dele).
    Registrar {
        #[command(flatten)]
        onde: Onde,
        /// Liga pelo HTTP do editor neste endereço, em vez de abrir o `evengia-mcp`.
        #[arg(long, value_name = "URL", num_args = 0..=1, default_missing_value = "http://127.0.0.1:47961/mcp")]
        http: Option<String>,
        /// Atende sempre este projeto, também sem editor (padrão: segue o editor aberto).
        #[arg(long, value_name = "PASTA", conflicts_with = "http")]
        projeto: Option<PathBuf>,
        /// Ferramentas na lista: essencial, cena, jogo, assets ou tudo, separados por vírgula (padrão: o que
        /// serve melhor ao programa).
        #[arg(long, value_name = "PERFIS")]
        perfil: Option<mcp::Perfis>,
        /// Só mostra o comando equivalente do programa.
        #[arg(long)]
        mostrar: bool,
    },
    /// Tira o servidor da Evengia do programa.
    Remover {
        #[command(flatten)]
        onde: Onde,
    },
    /// Mostra os programas instalados e como a Evengia está registrada em cada um.
    Estado {
        /// Também abre o servidor registrado e pede ao programa para conferir a ligação (sem usar modelo).
        #[arg(long)]
        testar: bool,
    },
}

/// Executa.
pub fn executar(a: AcaoMcp) -> anyhow::Result<ExitCode> {
    match a {
        AcaoMcp::Registrar {
            onde,
            http,
            projeto,
            perfil,
            mostrar,
        } => {
            let p: Programa = onde.programa.into();
            let perfis = perfil.unwrap_or_else(|| p.perfis());
            let l = match (http, projeto) {
                (Some(url), _) if perfis.completo() => Ligacao::Http { url },
                (Some(url), _) => Ligacao::Http {
                    url: format!("{url}?perfil={perfis}"),
                },
                (None, projeto) => {
                    let mut l = Ligacao::padrao(&perfis).ok_or_else(|| {
                        anyhow::anyhow!("o evengia-mcp não está ao lado deste executável")
                    })?;
                    if let (Some(pasta), Ligacao::Stdio { args, .. }) = (projeto, &mut l) {
                        let pasta = super::pasta_do_projeto(Some(pasta))?;
                        let pasta = std::path::absolute(pasta)?;
                        // troca só o `--editor`; o perfil fica
                        args.splice(..1, ["--projeto".into(), pasta.display().to_string()]);
                    }
                    l
                }
            };
            if mostrar {
                println!("{}", p.comando_manual(&l));
                return Ok(ExitCode::SUCCESS);
            }
            let arquivo = onde.arquivo()?;
            let copia = p.registrar(&arquivo, &l)?;
            println!(
                "{}: `evengia` registrado em {}",
                p.nome(),
                arquivo.display()
            );
            println!("  {l}");
            if let Some(c) = copia {
                println!("  cópia do anterior: {}", c.display());
            }
            if p.executavel().is_none() {
                println!(
                    "  {} não foi encontrado neste computador; o registro vale quando ele for instalado.",
                    p.nome()
                );
            }
            println!("  Uma sessão já aberta precisa ser reiniciada para ver o servidor.");
        }
        AcaoMcp::Remover { onde } => {
            let p: Programa = onde.programa.into();
            let arquivo = onde.arquivo()?;
            match p.remover(&arquivo)? {
                Some(c) => println!(
                    "{}: `evengia` retirado de {} (cópia: {})",
                    p.nome(),
                    arquivo.display(),
                    c.display()
                ),
                None => println!(
                    "{}: `evengia` não estava em {}",
                    p.nome(),
                    arquivo.display()
                ),
            }
        }
        AcaoMcp::Estado { testar } => return Ok(estado(testar)),
    }
    Ok(ExitCode::SUCCESS)
}

fn estado(testar: bool) -> ExitCode {
    let mut falhou = false;
    for p in Programa::TODOS {
        match p.executavel() {
            Some(e) => println!("{}: {}", p.nome(), e.display()),
            None => println!("{}: não encontrado", p.nome()),
        }
        for arquivo in p.arquivos() {
            let l = match p.ler(&arquivo) {
                Ok(Some(l)) => l,
                Ok(None) => {
                    println!("  {}: não registrado", arquivo.display());
                    continue;
                }
                Err(e) => {
                    falhou = true;
                    println!("  {e}");
                    continue;
                }
            };
            println!("  {}: {l}", arquivo.display());
            if !l.existe() {
                falhou = true;
                println!("    o executável não existe mais: registre de novo");
            } else if testar {
                match conferir(&l) {
                    Ok(n) => println!("    servidor: {n} ferramentas"),
                    Err(e) => {
                        falhou = true;
                        println!("    servidor: {e}");
                    }
                }
                match p.testar(&arquivo) {
                    Ok((ok, texto)) => {
                        falhou |= !ok;
                        for linha in texto.lines() {
                            println!("    {}> {linha}", p.chave());
                        }
                    }
                    Err(e) => println!("    {e}"),
                }
            }
        }
    }
    if falhou {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
