//! Joga uma partida gravada e imprime os acontecimentos, para entender por que ela não passa.
//!
//! `cargo run -p exemplos-verif --release --example jogar_partida -- <projeto> <arquivo.partida.ron> [opções]`
//!
//! - `--eventos combat,enemy,item`: só os tipos que começam assim;
//! - `--ate N`: para depois do passo N, sem se importar com o fim da fase;
//! - `--valor "health('jogador')"`: condição avaliada no fim (pode repetir).

use agents::partida::{Fim, Partida, Passo, jogar};
use agents::sessao::descrever;
use anyhow::{Context as _, anyhow, bail};
use std::path::Path;
use world::InputEvent;

/// Passo que encerra a fase: sem ele uma partida interrompida não devolve a sessão.
fn encerrar() -> anyhow::Result<Passo> {
    let fim = game::Effect::Vencer {
        motivo: "interrompida".into(),
        saida: Default::default(),
    };
    match game::comandos::efeitos(&[fim], "", "").map_err(|e| anyhow!(e))? {
        InputEvent::Jogo {
            tipo, alvo, dados, ..
        } => Ok(Passo::Comando {
            tipo,
            alvo,
            dados,
            vezes: 1,
        }),
        outro => bail!("comando inesperado: {outro:?}"),
    }
}

fn main() -> anyhow::Result<()> {
    let mut a = std::env::args().skip(1);
    let uso = || {
        anyhow!(
            "uso: jogar_partida <projeto> <arquivo.partida.ron> [--eventos a,b] [--ate N] [--valor expr]"
        )
    };
    let projeto = a.next().ok_or_else(uso)?;
    let arquivo = a.next().ok_or_else(uso)?;
    let mut partida = Partida::carregar(Path::new(&arquivo))?;
    let (mut tipos, mut valores) = (Vec::new(), Vec::new());
    while let Some(o) = a.next() {
        let v = a.next().ok_or_else(uso)?;
        match o.as_str() {
            "--eventos" => tipos.extend(v.split(',').map(str::to_string)),
            "--valor" => valores.push(v),
            "--ate" => {
                partida.passos.truncate(v.parse().context("--ate")?);
                partida.passos.push(encerrar()?);
                partida.espera = Fim::Vitoria;
            }
            _ => return Err(uso()),
        }
    }
    let raiz = Path::new(&projeto);
    let sessao = match jogar(raiz, &partida) {
        Ok(s) => s,
        Err(e) => {
            println!("não passou: {e:#}");
            // com o outro fim esperado, a sessão (e o que aconteceu nela) volta inteira
            partida.espera = match partida.espera {
                Fim::Vitoria => Fim::Derrota,
                Fim::Derrota => Fim::Vitoria,
            };
            jogar(raiz, &partida)?
        }
    };
    for e in &sessao.log {
        if tipos.is_empty() || tipos.iter().any(|t| e.tipo.starts_with(t.as_str())) {
            println!("{}", descrever(e));
        }
    }
    println!("{} em {:.1} s", sessao.resultado(), sessao.tempo());
    for v in &valores {
        println!("{v} = {}", sessao.valor(v));
    }
    Ok(())
}
