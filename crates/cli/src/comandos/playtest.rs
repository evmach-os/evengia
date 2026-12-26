//! `evengia playtest`: agentes jogam as fases sem janela (`agents::playtest`) e o comando sai com 1
//! se alguma não cumprir o critério pedido, para servir em automação. Com `--gravadas`, joga as
//! partidas do próprio projeto (`testes/*.partida.ron`), que dizem o fim esperado.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use agents::playtest::{
    AnaliseEstatica, Controle, Estrategia, PlaytestConfig, RelatorioPlaytest, ResultadoPartida,
    SalvarReplays, Veredito, analisar_cena, executar_com,
};
use clap::{Args, ValueEnum};
use exemplos_verif::partida::{Partida, jogar, partidas_do_projeto};
use serde_json::{Value, json};

use super::{ao_interromper, pasta_do_projeto};

/// Estratégia dos agentes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ArgEstrategia {
    /// Faz também os opcionais e explora.
    Curioso,
    /// Vai direto ao que falta.
    Direto,
    /// Evita perigos.
    Cauteloso,
    /// Metas ao acaso.
    Aleatorio,
    /// Não faz nada: mostra as derrotas que vêm até o jogador.
    Passivo,
    /// Vai para os perigos: prova as derrotas.
    Imprudente,
}

impl From<ArgEstrategia> for Estrategia {
    fn from(e: ArgEstrategia) -> Self {
        match e {
            ArgEstrategia::Curioso => Self::Curioso,
            ArgEstrategia::Direto => Self::Direto,
            ArgEstrategia::Cauteloso => Self::Cauteloso,
            ArgEstrategia::Aleatorio => Self::Aleatorio,
            ArgEstrategia::Passivo => Self::Passivo,
            ArgEstrategia::Imprudente => Self::Imprudente,
        }
    }
}

/// Quais replays gravar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ArgReplays {
    /// Nenhum.
    Nenhum,
    /// Só os das partidas com problema.
    Problematicas,
    /// Todos.
    Todas,
}

/// `evengia playtest`.
#[derive(Debug, Clone, Args)]
pub struct ArgsPlaytest {
    /// Pasta do projeto (padrão: a atual ou acima).
    pub pasta: Option<PathBuf>,
    /// Cena relativa ao projeto (pode repetir; padrão: a cena inicial).
    #[arg(long)]
    pub cena: Vec<String>,
    /// Testa todas as cenas do projeto.
    #[arg(long, conflicts_with = "cena")]
    pub todas: bool,
    /// Partidas por cena.
    #[arg(long, default_value_t = 128, value_parser = clap::value_parser!(u32).range(1..))]
    pub partidas: u32,
    /// Tempo máximo de jogo por partida, s.
    #[arg(long, default_value_t = 120.0)]
    pub tempo_max: f64,
    /// Semente do teste: a mesma dá as mesmas partidas.
    #[arg(long, default_value_t = 1)]
    pub semente: u64,
    /// Estratégias em rodízio, separadas por vírgula (padrão: curioso, direto, cauteloso e
    /// aleatório).
    #[arg(long, value_enum, value_delimiter = ',')]
    pub estrategias: Vec<ArgEstrategia>,
    /// Cada partida monta o mundo com a própria semente (mais lento).
    #[arg(long)]
    pub variar_mundo: bool,
    /// Partidas ao mesmo tempo (0 = todos os núcleos).
    #[arg(long, default_value_t = 0)]
    pub fios: usize,
    /// Pasta dos relatórios (padrão: `.evengia/playtest` no projeto). Com mais de uma cena, cada
    /// uma ganha uma subpasta.
    #[arg(long)]
    pub saida: Option<PathBuf>,
    /// Replays gravados.
    #[arg(long, value_enum, default_value = "problematicas")]
    pub replays: ArgReplays,
    /// Não grava os mapas de calor em PNG.
    #[arg(long)]
    pub sem_png: bool,
    /// Critério: vitórias mínimas, % das partidas. Sem ele, basta uma vitória.
    #[arg(long, value_name = "PCT")]
    pub min_vitorias: Option<f64>,
    /// Critério: maior tempo mediano até vencer, s.
    #[arg(long, value_name = "S")]
    pub max_mediana: Option<f64>,
    /// Critério: alguma partida precisa terminar em derrota.
    #[arg(long)]
    pub exigir_derrota: bool,
    /// Só a análise das regras e da navegação, sem jogar (critério: vitória alcançável).
    #[arg(long, conflicts_with_all = ["min_vitorias", "max_mediana", "exigir_derrota"])]
    pub so_analise: bool,
    /// Joga as partidas gravadas do projeto (`testes/*.partida.ron`) no lugar dos agentes. Critério:
    /// cada uma termina como ela mesma espera.
    #[arg(long, conflicts_with_all = [
        "cena", "todas", "so_analise", "min_vitorias", "max_mediana", "exigir_derrota", "partidas",
        "tempo_max", "semente", "estrategias", "variar_mundo", "fios", "saida", "replays", "sem_png"
    ])]
    pub gravadas: bool,
    /// Relatório em JSON na saída padrão.
    #[arg(long)]
    pub json: bool,
}

/// O que o teste precisa cumprir.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Criterio {
    /// Vitórias mínimas, %.
    pub min_vitorias: Option<f64>,
    /// Maior mediana até vencer, s.
    pub max_mediana: Option<f64>,
    /// Precisa haver derrota.
    pub exigir_derrota: bool,
}

/// Números de um teste que o critério olha.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Medidas {
    /// Vitórias.
    pub vitorias: usize,
    /// Vitórias, %.
    pub venceu_pct: f64,
    /// Derrotas.
    pub derrotas: usize,
    /// Partidas com erro.
    pub erros: usize,
    /// Mediana até vencer, s.
    pub mediana_s: Option<f64>,
    /// Interrompido.
    pub cancelado: bool,
    /// A análise prova que não dá para vencer.
    pub impossivel: bool,
}

impl From<&RelatorioPlaytest> for Medidas {
    fn from(r: &RelatorioPlaytest) -> Self {
        Self {
            vitorias: r.vitorias,
            venceu_pct: r.venceu_pct,
            derrotas: r.derrotas,
            erros: r.erros,
            mediana_s: r.tempo_vitoria.as_ref().map(|t| t.mediana),
            cancelado: r.cancelado,
            impossivel: r.veredito == Veredito::Impossivel,
        }
    }
}

impl Criterio {
    /// Por que não passou (vazio = passou).
    pub fn falhas(&self, m: &Medidas) -> Vec<String> {
        let mut v = Vec::new();
        if m.cancelado {
            v.push("teste interrompido antes do fim".into());
        }
        if m.erros > 0 {
            v.push(format!("{} partida(s) terminaram em erro", m.erros));
        }
        if m.impossivel {
            v.push("a análise das regras diz que a fase não pode ser vencida".into());
        }
        match self.min_vitorias {
            Some(min) if m.venceu_pct < min => v.push(format!(
                "venceu {:.1}% das partidas; o mínimo pedido é {min:.1}%",
                m.venceu_pct
            )),
            None if m.vitorias == 0 && !m.impossivel => v.push("nenhuma partida venceu".into()),
            _ => {}
        }
        if let Some(max) = self.max_mediana {
            match m.mediana_s {
                Some(t) if t > max => v.push(format!(
                    "a mediana até vencer foi {t:.1} s; o máximo pedido é {max:.1} s"
                )),
                None => v.push("sem vitórias para medir o tempo até vencer".into()),
                Some(_) => {}
            }
        }
        if self.exigir_derrota && m.derrotas == 0 {
            v.push("nenhuma partida terminou em derrota".into());
        }
        v
    }
}

/// Resultado de uma cena.
struct Resultado {
    cena: String,
    falhas: Vec<String>,
    texto: String,
    json: Value,
}

fn texto_da_analise(a: &AnaliseEstatica) -> String {
    let mut linhas = vec![
        format!(
            "vitória: {}",
            if a.vitoria_alcancavel {
                format!("alcançável ({})", a.vitorias.join(", "))
            } else {
                "NÃO alcançável".into()
            }
        ),
        format!(
            "derrota: {}",
            if a.derrota_alcancavel {
                format!("alcançável ({})", a.derrotas.join(", "))
            } else {
                "não alcançável".into()
            }
        ),
    ];
    if !a.ordem_objetivos.is_empty() {
        linhas.push(format!("objetivos: {}", a.ordem_objetivos.join(" → ")));
    }
    for b in &a.bloqueios {
        let onde = b
            .onde
            .map(|p| format!(" perto de ({:.1}, {:.1}, {:.1})", p.x, p.y, p.z))
            .unwrap_or_default();
        linhas.push(format!("bloqueio em '{}': {}{onde}", b.objetivo, b.motivo));
    }
    linhas.extend(a.problemas.iter().map(|p| format!("problema: {p}")));
    linhas.join("\n")
}

/// Resumo do relatório: as partidas e os mapas ficam no `relatorio.json` da pasta de saída.
fn resumo_json(r: &RelatorioPlaytest) -> anyhow::Result<Value> {
    let mut v = serde_json::to_value(r)?;
    if let Some(m) = v.as_object_mut() {
        for grande in ["resultados", "mapa_mortes", "mapa_paradas", "mapa_caminhos"] {
            m.remove(grande);
        }
    }
    Ok(v)
}

fn pasta_da_cena(saida: &Path, cena: &str, varias: bool) -> PathBuf {
    if varias {
        saida.join(
            cena.trim_end_matches(".scene.ron")
                .replace(['/', '\\'], "_"),
        )
    } else {
        saida.to_path_buf()
    }
}

fn testar(cfg: &PlaytestConfig, a: &ArgsPlaytest, ctl: &Controle) -> anyhow::Result<Resultado> {
    let cena = cfg.cena.clone().unwrap_or_default();
    if a.so_analise {
        let r = analisar_cena(cfg)?;
        let falhas = if r.vitoria_alcancavel {
            Vec::new()
        } else {
            vec!["a vitória não é alcançável".to_string()]
        };
        return Ok(Resultado {
            cena,
            falhas,
            texto: texto_da_analise(&r),
            json: json!({ "analise": r }),
        });
    }
    let r = executar_com(cfg, ctl)?;
    let criterio = Criterio {
        min_vitorias: a.min_vitorias,
        max_mediana: a.max_mediana,
        exigir_derrota: a.exigir_derrota,
    };
    let mut texto = r.texto().trim_end().to_string();
    if !r.arquivos.pasta.as_os_str().is_empty() {
        texto.push_str(&format!("\nrelatório em {}", r.arquivos.pasta.display()));
    }
    Ok(Resultado {
        cena,
        falhas: criterio.falhas(&Medidas::from(&r)),
        texto,
        json: json!({ "relatorio": resumo_json(&r)? }),
    })
}

/// Mostra o andamento no terminal a cada décimo das partidas.
fn com_andamento(partidas: usize, cancelar: Arc<std::sync::atomic::AtomicBool>) -> Controle {
    let passo = (partidas / 10).max(1);
    let mut ctl = Controle {
        cancelar,
        ..Controle::default()
    };
    let feitas = Arc::clone(&ctl.feitas);
    ctl.ao_terminar = Some(Arc::new(move |_: &ResultadoPartida| {
        let n = feitas.load(std::sync::atomic::Ordering::Relaxed);
        if n.is_multiple_of(passo) {
            eprintln!("  {n}/{partidas} partidas");
        }
    }));
    ctl
}

/// Joga `testes/*.partida.ron` e imprime o resultado de cada uma.
fn jogar_gravadas(raiz: &Path, em_json: bool) -> anyhow::Result<ExitCode> {
    let arquivos = partidas_do_projeto(raiz);
    if arquivos.is_empty() {
        anyhow::bail!("o projeto não tem partidas gravadas em testes/*.partida.ron");
    }
    let cancelar = ao_interromper()?;
    let mut itens = Vec::new();
    let mut passaram = 0;
    for arquivo in &arquivos {
        if cancelar.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let nome = arquivo
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        eprintln!("Jogando {nome}...");
        let r = Partida::carregar(arquivo).and_then(|p| jogar(raiz, &p));
        let item = match &r {
            Ok(s) => {
                passaram += 1;
                json!({
                    "partida": nome,
                    "ok": true,
                    "resultado": s.resultado(),
                    "tempo_s": s.tempo(),
                    "duracao_s": s.parede_s,
                })
            }
            Err(e) => json!({ "partida": nome, "ok": false, "falha": format!("{e:#}") }),
        };
        if !em_json {
            match &r {
                Ok(s) => println!(
                    "{nome}: PASSOU ({} em {:.1} s de jogo)",
                    s.resultado(),
                    s.tempo()
                ),
                Err(e) => println!("{nome}: NÃO PASSOU\n  - {e:#}"),
            }
        }
        itens.push(item);
    }
    let ok = passaram == arquivos.len();
    if em_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": ok,
                "projeto": raiz.display().to_string(),
                "nao_testadas": arquivos.len() - itens.len(),
                "gravadas": itens,
            }))?
        );
    } else {
        println!("{passaram} de {} partidas passaram", arquivos.len());
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Joga as cenas pedidas e imprime o relatório.
pub fn executar(a: ArgsPlaytest) -> anyhow::Result<ExitCode> {
    if a.min_vitorias.is_some_and(|m| !(0.0..=100.0).contains(&m)) {
        anyhow::bail!("--min-vitorias vai de 0 a 100");
    }
    let raiz = pasta_do_projeto(a.pasta.clone())?;
    if a.gravadas {
        return jogar_gravadas(&raiz, a.json);
    }
    let (projeto, _) = world::Project::open(&raiz)?;
    let cenas = if a.todas {
        projeto.scenes()
    } else if a.cena.is_empty() {
        vec![projeto.manifesto.cena_inicial.clone()]
    } else {
        a.cena.clone()
    };
    if cenas.is_empty() {
        anyhow::bail!("o projeto não tem cenas");
    }
    let partidas = a.partidas as usize;
    let cancelar = ao_interromper()?;
    let mut resultados = Vec::new();
    for cena in &cenas {
        if cancelar.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let mut cfg = PlaytestConfig::new(&raiz);
        cfg.cena = Some(cena.clone());
        cfg.partidas = partidas;
        cfg.tempo_max_s = a.tempo_max;
        cfg.seed = a.semente;
        cfg.variar_seed_mundo = a.variar_mundo;
        cfg.threads = a.fios;
        cfg.gerar_png = !a.sem_png;
        cfg.salvar_replays = match a.replays {
            ArgReplays::Nenhum => SalvarReplays::Nenhum,
            ArgReplays::Problematicas => SalvarReplays::Problematicas,
            ArgReplays::Todas => SalvarReplays::Todas,
        };
        if !a.estrategias.is_empty() {
            cfg.estrategias = a.estrategias.iter().copied().map(Into::into).collect();
        }
        cfg.pasta_saida = a
            .saida
            .as_ref()
            .map(|s| pasta_da_cena(s, cena, cenas.len() > 1));
        eprintln!("Testando {cena}...");
        let ctl = com_andamento(partidas, Arc::clone(&cancelar));
        // uma cena que não abre não impede o teste das outras
        let r = testar(&cfg, &a, &ctl).unwrap_or_else(|e| Resultado {
            cena: cena.clone(),
            falhas: vec![format!("{e:#}")],
            texto: String::new(),
            json: json!({}),
        });
        if !a.json {
            if !r.texto.is_empty() {
                println!("{}", r.texto);
            }
            if r.falhas.is_empty() {
                println!("{}: PASSOU\n", r.cena);
            } else {
                println!("{}: NÃO PASSOU", r.cena);
                for f in &r.falhas {
                    println!("  - {f}");
                }
                println!();
            }
        }
        resultados.push(r);
    }
    let puladas = cenas.len() - resultados.len();
    let passaram = resultados.iter().filter(|r| r.falhas.is_empty()).count();
    let ok = passaram == cenas.len();
    if a.json {
        let itens: Vec<Value> = resultados
            .into_iter()
            .map(|r| {
                let mut v = r.json;
                v["cena"] = json!(r.cena);
                v["ok"] = json!(r.falhas.is_empty());
                v["falhas"] = json!(r.falhas);
                v
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": ok,
                "projeto": raiz.display().to_string(),
                "nao_testadas": puladas,
                "cenas": itens,
            }))?
        );
    } else if cenas.len() > 1 {
        println!("{passaram} de {} cenas passaram", cenas.len());
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    fn medidas() -> Medidas {
        Medidas {
            vitorias: 6,
            venceu_pct: 60.0,
            derrotas: 4,
            mediana_s: Some(40.0),
            ..Medidas::default()
        }
    }

    #[test]
    fn sem_criterio_basta_uma_vitoria() {
        let c = Criterio::default();
        assert!(c.falhas(&medidas()).is_empty());
        let zero = Medidas::default();
        assert_eq!(c.falhas(&zero), ["nenhuma partida venceu"]);
    }

    #[test]
    fn cada_criterio_reprova() {
        let falha = |c: Criterio, m: Medidas| c.falhas(&m).len();
        let min = |v| Criterio {
            min_vitorias: Some(v),
            ..Criterio::default()
        };
        assert_eq!(falha(min(60.0), medidas()), 0);
        assert_eq!(falha(min(61.0), medidas()), 1);
        let max = |v| Criterio {
            max_mediana: Some(v),
            ..Criterio::default()
        };
        assert_eq!(falha(max(40.0), medidas()), 0);
        assert_eq!(falha(max(39.0), medidas()), 1);
        let derrota = Criterio {
            exigir_derrota: true,
            ..Criterio::default()
        };
        assert_eq!(falha(derrota, medidas()), 0);
        let sem_derrota = Medidas {
            derrotas: 0,
            ..medidas()
        };
        assert_eq!(falha(derrota, sem_derrota), 1);
    }

    #[test]
    fn erro_e_interrupcao_sempre_reprovam() {
        let m = Medidas {
            erros: 1,
            cancelado: true,
            ..medidas()
        };
        assert_eq!(Criterio::default().falhas(&m).len(), 2);
    }

    #[test]
    fn cada_cena_tem_a_sua_pasta() {
        let s = Path::new("rel");
        assert_eq!(
            pasta_da_cena(s, "cenas/fase1.scene.ron", true),
            s.join("cenas_fase1")
        );
        assert_eq!(pasta_da_cena(s, "cenas/fase1.scene.ron", false), s);
    }
}
