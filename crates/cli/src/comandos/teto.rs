//! `evengia teto`: mostra e muda o limite de gasto com IA do projeto (`mcp::Consentimento`).
//!
//! Mudar é decisão só do usuário: exige um terminal e o nome do projeto digitado. Não há opção que
//! pule a confirmação, nem comando para o modo autônomo, que só liga no editor.

use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Args;
use mcp::Consentimento;
use mcp::consentimento::{Gasto, ReservaPendente, Teto};

use super::pasta_do_projeto;

/// `evengia teto`.
#[derive(Debug, Clone, Default, Args)]
pub struct ArgsTeto {
    /// Pasta do projeto (padrão: a atual ou acima).
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Novo limite em dólares. Sem `--tokens`, a conversa fica sem limite de tokens.
    #[arg(long, value_name = "N")]
    pub usd: Option<f64>,
    /// Novo limite em tokens de conversa (o de dólares fica como está, se não for informado).
    #[arg(long, value_name = "N")]
    pub tokens: Option<u64>,
    /// Tira o teto: nada pago passa.
    #[arg(long, conflicts_with_all = ["usd", "tokens"])]
    pub remover: bool,
    /// Zera o que já foi gasto (as reservas abertas ficam).
    #[arg(long, conflicts_with_all = ["usd", "tokens", "remover"])]
    pub zerar_gasto: bool,
    /// Lista as reservas abertas.
    #[arg(long)]
    pub pendentes: bool,
    /// Fecha uma reserva aberta, pelo id mostrado em `--pendentes`.
    #[arg(long, value_name = "ID", conflicts_with_all = ["usd", "tokens", "remover", "zerar_gasto"])]
    pub encerrar: Option<String>,
    /// Quanto a reserva encerrada custou de verdade, em dólares (padrão: o valor reservado).
    #[arg(long, value_name = "N", requires = "encerrar")]
    pub usd_real: Option<f64>,
}

/// Mudança pedida.
#[derive(Debug, Clone, PartialEq)]
enum Mudanca {
    Teto(Teto),
    ZerarGasto,
    Encerrar {
        reserva: ReservaPendente,
        usd_real: Option<f64>,
    },
}

/// Texto de arquivo do projeto ou de tarefa sem códigos de controle do terminal, que poderiam
/// esconder ou trocar o que o usuário está confirmando.
fn limpo(t: &str) -> String {
    t.chars().filter(|c| !c.is_control()).collect()
}

fn texto_dos_tokens(t: Option<u64>) -> String {
    match t {
        Some(t) => format!("{t} tokens"),
        None => "sem limite de tokens".into(),
    }
}

fn texto_do_teto(t: Teto) -> String {
    if t.definido() {
        format!("US$ {:.2}, {}", t.usd, texto_dos_tokens(t.tokens))
    } else {
        "sem teto (nada pago passa)".into()
    }
}

fn texto_do_gasto(g: &Gasto) -> String {
    format!(
        "Teto:      {}\nGasto:     US$ {:.4} e {} tokens\nReservado: US$ {:.4} e {} tokens\n\
         Livre:     US$ {:.4}, {}",
        texto_do_teto(g.teto),
        g.usd,
        g.tokens,
        g.reservado_usd,
        g.reservado_tokens,
        g.livre_usd(),
        texto_dos_tokens(g.livre_tokens())
    )
}

fn texto_da_reserva(r: &ReservaPendente) -> String {
    let tarefa = r
        .tarefa
        .as_ref()
        .map(|t| format!(", tarefa {}", limpo(t)))
        .unwrap_or_default();
    format!(
        "{}  US$ {:.4} e {} tokens  {} (processo {}{tarefa})",
        r.id,
        r.usd,
        r.tokens,
        limpo(&r.descricao),
        r.pid
    )
}

fn mudanca(a: &ArgsTeto, c: &Consentimento, atual: &Gasto) -> anyhow::Result<Option<Mudanca>> {
    if a.usd.is_some_and(|v| !v.is_finite() || v < 0.0)
        || a.usd_real.is_some_and(|v| !v.is_finite() || v < 0.0)
    {
        anyhow::bail!("o valor em dólares precisa ser zero ou maior");
    }
    if a.usd.is_some() || a.tokens.is_some() {
        return Ok(Some(Mudanca::Teto(Teto {
            usd: a.usd.unwrap_or(atual.teto.usd),
            tokens: a.tokens,
        })));
    }
    if a.remover {
        return Ok(Some(Mudanca::Teto(Teto::default())));
    }
    if a.zerar_gasto {
        return Ok(Some(Mudanca::ZerarGasto));
    }
    let Some(id) = &a.encerrar else {
        return Ok(None);
    };
    let reserva = c
        .pendentes()?
        .into_iter()
        .find(|r| r.id == *id)
        .ok_or_else(|| {
            anyhow::anyhow!("não há reserva aberta com o id {id}; veja `evengia teto --pendentes`")
        })?;
    Ok(Some(Mudanca::Encerrar {
        reserva,
        usd_real: a.usd_real,
    }))
}

fn descrever(m: &Mudanca, atual: &Gasto) -> String {
    match m {
        Mudanca::Teto(novo) => {
            let mut t = format!(
                "Teto atual: {}\nTeto novo:  {}",
                texto_do_teto(atual.teto),
                texto_do_teto(*novo)
            );
            if novo.definido() && novo.tokens.is_none() {
                t.push_str(
                    "\nAtenção: sem limite de tokens, um modelo online sem preço conhecido não \
                     passa. Para usar um, informe também --tokens.",
                );
            }
            t
        }
        Mudanca::ZerarGasto => format!(
            "Gasto atual: US$ {:.4} e {} tokens\nGasto novo:  US$ 0.0000 e 0 tokens (o teto inteiro \
             volta a ficar livre, menos as reservas abertas)",
            atual.usd, atual.tokens
        ),
        Mudanca::Encerrar { reserva, usd_real } => format!(
            "Reserva: {}\nGasto atual: US$ {:.4}\nGasto novo:  US$ {:.4}",
            texto_da_reserva(reserva),
            atual.usd,
            atual.usd + usd_real.unwrap_or(reserva.usd)
        ),
    }
}

/// Mostra a mudança e pede o nome do projeto. Sem terminal, recusa antes de ler qualquer coisa.
fn confirmar(
    terminal: bool,
    nome: &str,
    descricao: &str,
    entrada: &mut impl BufRead,
    saida: &mut impl Write,
) -> anyhow::Result<()> {
    if !terminal {
        anyhow::bail!(
            "mudar o teto é decisão do usuário e só funciona digitando num terminal (entrada e \
             saída de erro sem redirecionamento). Rode `evengia teto` você mesmo num terminal, ou \
             mude no editor da Evengia"
        );
    }
    writeln!(saida, "Projeto: {nome}\n{descricao}")?;
    write!(saida, "Para confirmar, digite o nome do projeto: ")?;
    saida.flush()?;
    let mut resposta = String::new();
    entrada.read_line(&mut resposta)?;
    if nome.is_empty() || resposta.trim() != nome {
        anyhow::bail!("o nome não confere: nada foi mudado");
    }
    Ok(())
}

fn aplicar(
    c: &Consentimento,
    m: &Mudanca,
    visto: &Gasto,
    nome: &str,
    terminal: bool,
    entrada: &mut impl BufRead,
    saida: &mut impl Write,
) -> anyhow::Result<()> {
    confirmar(terminal, nome, &descrever(m, visto), entrada, saida)?;
    // o que foi confirmado precisa continuar valendo: a IA pode ter gasto enquanto isso
    if c.gasto()? != *visto {
        anyhow::bail!("os valores mudaram durante a confirmação: nada foi mudado; rode de novo");
    }
    match m {
        Mudanca::Teto(t) => c.definir_teto(*t)?,
        Mudanca::ZerarGasto => c.zerar_gasto()?,
        Mudanca::Encerrar { reserva, usd_real } => c.conciliar(&reserva.id, *usd_real, None)?,
    }
    Ok(())
}

/// Mostra a situação e, se pedido e confirmado, muda.
pub fn executar(a: ArgsTeto) -> anyhow::Result<ExitCode> {
    let raiz = pasta_do_projeto(a.projeto.clone())?;
    let c = Consentimento::do_projeto(&raiz);
    let atual = c.gasto()?;
    if let Some(m) = mudanca(&a, &c, &atual)? {
        let texto = std::fs::read_to_string(raiz.join(world::project::MANIFEST_FILE))?;
        let manifesto = world::ProjectManifest::from_ron_str(&texto)?;
        let nome = limpo(&manifesto.nome).trim().to_string();
        // projeto sem nome não pode ficar preso: vale o nome da pasta
        let nome = if nome.is_empty() {
            std::path::absolute(&raiz)?
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            nome
        };
        let entrada = std::io::stdin();
        let mut saida = std::io::stderr();
        let terminal = entrada.is_terminal() && saida.is_terminal();
        aplicar(
            &c,
            &m,
            &atual,
            &nome,
            terminal,
            &mut entrada.lock(),
            &mut saida,
        )?;
        println!("Feito.");
    }
    println!("{}", texto_do_gasto(&c.gasto()?));
    if a.pendentes {
        let v = c.pendentes()?;
        if v.is_empty() {
            println!("Nenhuma reserva aberta.");
        } else {
            println!("Reservas abertas:");
            for r in &v {
                println!("  {}", texto_da_reserva(r));
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn novo(nome: &str) -> (PathBuf, Consentimento) {
        let base = std::env::temp_dir().join(format!("evengia-teto-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("projeto")).unwrap();
        let c = Consentimento::em(&base.join("dados"), &base.join("projeto"));
        (base, c)
    }

    const NOVO: Teto = Teto {
        usd: 5.0,
        tokens: Some(1000),
    };

    fn tentar(c: &Consentimento, terminal: bool, resposta: &str) -> (anyhow::Result<()>, String) {
        let mut saida = Vec::new();
        let r = aplicar(
            c,
            &Mudanca::Teto(NOVO),
            &c.gasto().unwrap(),
            "Vale",
            terminal,
            &mut resposta.as_bytes(),
            &mut saida,
        );
        (r, String::from_utf8(saida).unwrap())
    }

    #[test]
    fn sem_terminal_recusa_mesmo_com_a_resposta_certa() {
        let (base, c) = novo("recusa");
        let (r, saida) = tentar(&c, false, "Vale\n");
        assert!(r.unwrap_err().to_string().contains("terminal"));
        assert!(saida.is_empty(), "nem pergunta");
        assert_eq!(c.gasto().unwrap().teto, Teto::default());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn so_o_nome_do_projeto_confirma() {
        let (base, c) = novo("confirma");
        for errada in ["", "s\n", "sim\n", "vale\n"] {
            assert!(tentar(&c, true, errada).0.is_err(), "{errada:?}");
            assert_eq!(c.gasto().unwrap().teto, Teto::default());
        }
        let (r, saida) = tentar(&c, true, "Vale\r\n");
        r.unwrap();
        assert!(saida.contains("sem teto") && saida.contains("US$ 5.00"));
        assert_eq!(c.gasto().unwrap().teto, NOVO);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn sem_tokens_fica_sem_limite_e_avisa() {
        let (base, c) = novo("parcial");
        let g = Gasto {
            teto: NOVO,
            ..Gasto::default()
        };
        let so_usd = ArgsTeto {
            usd: Some(2.0),
            ..ArgsTeto::default()
        };
        let m = mudanca(&so_usd, &c, &g).unwrap().unwrap();
        let esperado = Teto {
            usd: 2.0,
            tokens: None,
        };
        assert_eq!(m, Mudanca::Teto(esperado));
        assert!(descrever(&m, &g).contains("sem preço conhecido"));
        let so_tokens = ArgsTeto {
            tokens: Some(7),
            ..ArgsTeto::default()
        };
        let m = mudanca(&so_tokens, &c, &g).unwrap().unwrap();
        let esperado = Teto {
            usd: 5.0,
            tokens: Some(7),
        };
        assert_eq!(m, Mudanca::Teto(esperado));
        assert!(!descrever(&m, &g).contains("sem preço conhecido"));
        assert_eq!(mudanca(&ArgsTeto::default(), &c, &g).unwrap(), None);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn texto_de_fora_nao_controla_o_terminal() {
        assert_eq!(limpo("a\u{1b}[2Jb\r\n"), "a[2Jb");
    }
}
