//! `evengia exportar`: o jogo pronto para distribuir (pasta e zip), pelo crate `exportar`.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use exportar::{Acompanhar, Instalacao, Opcoes, Progresso};
use parking_lot::Mutex;

use super::{ao_interromper, bytes_legiveis, pasta_do_projeto};

/// `evengia exportar`.
#[derive(Debug, Clone, Args)]
pub struct ArgsExportar {
    /// Pasta do projeto (padrão: a atual ou acima).
    pub pasta: Option<PathBuf>,
    /// Onde nasce a pasta `<nome>/` do jogo (padrão: `<projeto>-exportado`, ao lado do
    /// projeto; não pode ficar dentro dele).
    #[arg(long, visible_alias = "saida")]
    pub destino: Option<PathBuf>,
    /// Nome do jogo (padrão: o do projeto).
    #[arg(long, default_value = "")]
    pub nome: String,
    /// Versão do jogo.
    #[arg(long, default_value = "1.0.0")]
    pub versao: String,
    /// Autor ou estúdio, nas propriedades do executável.
    #[arg(long, default_value = "")]
    pub empresa: String,
    /// Ícone `.png` ou `.ico` (padrão: o da Evengia).
    #[arg(long)]
    pub icone: Option<PathBuf>,
    /// Não gera o `.zip`.
    #[arg(long)]
    pub sem_zip: bool,
    /// Troca uma exportação anterior deste jogo no destino.
    #[arg(long)]
    pub substituir: bool,
    /// O jogo guarda saves e opções na própria pasta (padrão: na pasta do usuário).
    #[arg(long)]
    pub dados_na_pasta: bool,
    /// Executável do runtime a usar (padrão: o desta instalação).
    #[arg(long, value_name = "ARQUIVO")]
    pub runtime: Option<PathBuf>,
    /// Pasta do host de scripts publicado (padrão: o desta instalação).
    #[arg(long, value_name = "PASTA")]
    pub host: Option<PathBuf>,
    /// Pasta `assets/` da engine (padrão: a desta instalação).
    #[arg(long, value_name = "PASTA")]
    pub assets: Option<PathBuf>,
    /// Resultado em JSON.
    #[arg(long)]
    pub json: bool,
}

fn instalacao(a: &ArgsExportar) -> anyhow::Result<Instalacao> {
    // com tudo informado, não depende de achar uma instalação
    if let (Some(runtime), Some(assets)) = (&a.runtime, &a.assets) {
        return Ok(Instalacao {
            runtime: runtime.clone(),
            host: match &a.host {
                Some(h) => Some(h.clone()),
                None => Instalacao::localizar().ok().and_then(|i| i.host),
            },
            assets: assets.clone(),
        });
    }
    let mut i = Instalacao::localizar()?;
    if let Some(r) = &a.runtime {
        i.runtime.clone_from(r);
    }
    if let Some(p) = &a.assets {
        i.assets.clone_from(p);
    }
    if a.host.is_some() {
        i.host.clone_from(&a.host);
    }
    Ok(i)
}

/// Exporta e imprime o resultado.
pub fn executar(a: ArgsExportar) -> anyhow::Result<ExitCode> {
    let projeto = pasta_do_projeto(a.pasta.clone())?;
    let op = Opcoes {
        destino: a
            .destino
            .clone()
            .unwrap_or_else(|| exportar::destino_padrao(&projeto)),
        nome: a.nome.clone(),
        versao: a.versao.clone(),
        empresa: a.empresa.clone(),
        // um caminho relativo digitado aqui vale a partir da pasta atual
        icone: a.icone.as_ref().map(std::path::absolute).transpose()?,
        zip: !a.sem_zip,
        substituir: a.substituir,
        dados_na_pasta: a.dados_na_pasta,
        instalacao: instalacao(&a)?,
        projeto,
    };
    let cancelar = ao_interromper()?;
    let etapa = Mutex::new(String::new());
    let progresso = |p: Progresso| {
        let mut ultima = etapa.lock();
        if *ultima != p.etapa {
            eprintln!("[{:>3.0}%] {}", p.fracao * 100.0, p.etapa);
            *ultima = p.etapa;
        }
    };
    let r = exportar::exportar(
        &op,
        &Acompanhar {
            progresso: &progresso,
            cancelar: &cancelar,
        },
    )?;
    if a.json {
        println!("{}", serde_json::to_string_pretty(&r)?);
        return Ok(ExitCode::SUCCESS);
    }
    println!("Jogo exportado em {}", r.pasta.display());
    println!("  executável: {}", r.executavel.display());
    println!("  {} arquivo(s), {}", r.arquivos, bytes_legiveis(r.bytes));
    if let Some(z) = &r.zip {
        println!("  zip: {}", z.display());
    }
    if !r.avisos.is_empty() {
        println!("Avisos:");
        for x in &r.avisos {
            println!("  - {x}");
        }
    }
    Ok(ExitCode::SUCCESS)
}
