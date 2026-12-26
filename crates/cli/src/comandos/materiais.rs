//! `evengia materiais atualizar`: mostra os materiais do projeto que têm versão nova na engine e, para os que
//! forem ditos pelo nome, faz a troca mantendo o que a pessoa mudou. Sem nome, só mostra.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Subcommand};
use materials::atualizar::{Campo, Tipo};
use mcp::materiais::{MaterialAntigo, atualizar, aviso, com_grupo, explicar, levantar};

use super::pasta_do_projeto;

/// `evengia materiais`.
#[derive(Debug, Clone, Args)]
pub struct ArgsMateriais {
    #[command(subcommand)]
    acao: Acao,
}

#[derive(Debug, Clone, Subcommand)]
enum Acao {
    /// Mostra o que mudou na engine; com nomes, troca esses materiais (feche o projeto no Studio antes).
    Atualizar {
        /// Materiais a trocar. Os que se transformam uns nos outros vão juntos.
        nomes: Vec<String>,
        /// Campo que você e a engine mudaram e que deve ficar com o valor novo, como `lama.physics.friction`
        /// (sem isto, fica o seu). Pode repetir.
        #[arg(long, value_name = "MATERIAL.CAMPO")]
        usar_novo: Vec<String>,
        /// Pasta do projeto (padrão: a atual ou acima).
        #[arg(long)]
        projeto: Option<PathBuf>,
    },
}

fn valor(v: Option<&String>) -> &str {
    v.map_or("(sem o campo)", String::as_str)
}

fn mostrar(m: &MaterialAntigo) {
    println!("\n{} ({})", m.plano.nome, m.arquivo);
    for l in explicar(&m.plano) {
        println!("  - {l}");
    }
    if let Some(g) = &m.plano.novidade.grupo {
        println!("  - troca junto com os outros do grupo \"{g}\"");
    }
    for Campo {
        nome,
        tipo,
        seu,
        novo,
        ..
    } in &m.plano.campos
    {
        let (seu, novo) = (valor(seu.as_ref()), valor(novo.as_ref()));
        match tipo {
            Tipo::Atualiza => println!("    {nome}: {seu} -> {novo}"),
            Tipo::Mantem => println!("    {nome}: fica o seu, {seu} (na engine: {novo})"),
            Tipo::Escolher => println!(
                "    {nome}: você e a engine mudaram; fica o seu, {seu}. Para o novo, {novo}: --usar-novo {}.{nome}",
                m.plano.nome
            ),
        }
    }
}

/// Mostra ou troca.
pub fn executar(a: ArgsMateriais) -> anyhow::Result<ExitCode> {
    let Acao::Atualizar {
        nomes,
        usar_novo,
        projeto,
    } = a.acao;
    let raiz = pasta_do_projeto(projeto)?;
    let lista = levantar(&raiz);
    let Some(resumo) = aviso(lista.len()) else {
        println!("Nenhum material do projeto tem versão nova na engine.");
        return Ok(ExitCode::SUCCESS);
    };
    if nomes.is_empty() {
        if !usar_novo.is_empty() {
            anyhow::bail!(
                "diga também o material: evengia materiais atualizar <nome> --usar-novo ..."
            );
        }
        println!("{resumo}.");
        lista.iter().for_each(mostrar);
        println!(
            "\nNada foi trocado. Para trocar, diga quais: evengia materiais atualizar <nome> [<nome>...]"
        );
        return Ok(ExitCode::SUCCESS);
    }
    let mut pedidos = BTreeSet::new();
    for n in &nomes {
        let achados: Vec<_> = lista.iter().filter(|m| m.plano.nome == *n).collect();
        if achados.is_empty() {
            if let Some(d) = materials::atualizar::novidades()
                .get(n)
                .and_then(|x| x.defeito.as_deref())
            {
                anyhow::bail!("a versão nova de `{n}` não é oferecida por enquanto: {d}");
            }
            anyhow::bail!("`{n}` não tem versão nova neste projeto");
        }
        pedidos.extend(achados.into_iter().map(|m| m.arquivo.clone()));
    }
    let arquivos = com_grupo(&lista, &pedidos);
    let mut novos: BTreeSet<&str> = usar_novo.iter().map(String::as_str).collect();
    let mut escolhidos = Vec::new();
    for m in lista.into_iter().filter(|m| arquivos.contains(&m.arquivo)) {
        let campos: BTreeSet<String> = m
            .plano
            .do_tipo(Tipo::Escolher)
            .filter(|c| usar_novo.contains(&format!("{}.{}", m.plano.nome, c.nome)))
            .map(|c| c.nome.clone())
            .collect();
        for c in &campos {
            novos.remove(format!("{}.{c}", m.plano.nome).as_str());
        }
        mostrar(&m);
        escolhidos.push((m, campos));
    }
    if let Some(n) = novos.first() {
        anyhow::bail!("`{n}` não é um campo que você e a engine mudaram; nada foi trocado");
    }
    let sandbox = Arc::new(mcp::sandbox::ProjectSandbox::new(&raiz)?);
    let r =
        atualizar(&mcp::Desfazer::new(sandbox), "user", &escolhidos).map_err(anyhow::Error::msg)?;
    println!(
        "\nTrocados: {}.\nO que havia ficou em {}; para voltar, copie de lá (o indice.txt diz de onde veio cada arquivo).\nTeste as fases que usam estes materiais antes de publicar o jogo.",
        r.arquivos.join(", "),
        mcp::sandbox::caminho_exibicao(&r.copia)
    );
    Ok(ExitCode::SUCCESS)
}
