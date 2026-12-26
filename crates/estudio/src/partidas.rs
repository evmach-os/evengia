//! Partidas gravadas do projeto (`testes/*.partida.ron`): a ferramenta que as joga sem janela e o
//! que mudou nelas durante um pedido.

use crate::ferramentas::Saida;
use agents::partida::{Fim, Partida, Passo, jogar_ate, partidas_do_projeto};
use mcp::{ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Nome da ferramenta.
pub(crate) const JOGAR: &str = "partidas_jogar";
/// Partidas ao mesmo tempo.
const PARALELO: usize = 3;

/// Definição da ferramenta.
pub(crate) fn ferramenta() -> ToolDef {
    ToolDef::new(
        JOGAR,
        ToolGroup::Execucao,
        "Jogar as partidas gravadas",
        "Joga sem janela todas as `testes/*.partida.ron` do projeto e diz, de cada uma, se terminou no fim esperado (`Vitoria` ou `Derrota`) ou em que passo falhou. Rode depois de mudar cena, regras ou números do jogo.",
        json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        |_args: Value, ctx: ToolContext| async move { jogar(ctx).await },
    )
    .idempotente()
}

struct PararAoSoltar(Arc<AtomicBool>);

impl Drop for PararAoSoltar {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn jogar(ctx: ToolContext) -> Result<ToolOutput, ToolError> {
    let raiz = PathBuf::from(ctx.sandbox().raiz_exibicao());
    let arquivos = partidas_do_projeto(&raiz);
    let total = arquivos.len();
    let parar = Arc::new(AtomicBool::new(false));
    let _guarda = PararAoSoltar(parar.clone());
    let feitas = Arc::new(AtomicUsize::new(0));
    let f2 = feitas.clone();
    let mut trabalho =
        tokio::task::spawn_blocking(move || jogar_todas(&raiz, &arquivos, &parar, &f2));
    let v = loop {
        tokio::select! {
            r = &mut trabalho => break r.map_err(|e| ToolError::new(e.to_string()))?,
            () = tokio::time::sleep(Duration::from_millis(500)) => {
                let n = feitas.load(Ordering::Relaxed);
                ctx.progresso(n as f64, Some(total as f64), Some("jogando as partidas"));
            }
        }
    };
    let texto = if v.is_empty() {
        "Nenhuma partida em testes/*.partida.ron.".to_string()
    } else {
        v.iter()
            .map(|p| {
                format!(
                    "[{}] {} (espera {}): {}",
                    if p["ok"] == true { "ok" } else { "falhou" },
                    p["arquivo"].as_str().unwrap_or_default(),
                    p["espera"].as_str().unwrap_or("?"),
                    p["detalhe"].as_str().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    Ok(ToolOutput::texto_e_json(texto, json!({ "partidas": v })))
}

fn jogar_todas(
    raiz: &Path,
    arquivos: &[PathBuf],
    parar: &Arc<AtomicBool>,
    feitas: &AtomicUsize,
) -> Vec<Value> {
    let proxima = AtomicUsize::new(0);
    let resultados = Mutex::new(vec![Value::Null; arquivos.len()]);
    std::thread::scope(|s| {
        for _ in 0..PARALELO.min(arquivos.len()) {
            s.spawn(|| {
                loop {
                    let i = proxima.fetch_add(1, Ordering::Relaxed);
                    let Some(a) = arquivos.get(i) else { return };
                    let r = jogar_uma(raiz, a, parar);
                    resultados.lock().unwrap_or_else(|e| e.into_inner())[i] = r;
                    feitas.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    resultados.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn jogar_uma(raiz: &Path, arquivo: &Path, parar: &Arc<AtomicBool>) -> Value {
    let nome = nome_no_projeto(arquivo);
    let p = match Partida::carregar(arquivo) {
        Ok(p) => p,
        Err(e) => {
            return json!({ "arquivo": nome, "ok": false, "detalhe": format!("{e:#}") });
        }
    };
    let (ok, detalhe) = match jogar_ate(raiz, &p, Some(parar.clone())) {
        Ok(s) => (
            true,
            format!("{} em {:.0} s de jogo", s.resultado(), s.tempo()),
        ),
        Err(e) => (false, format!("{e:#}")),
    };
    json!({
        "arquivo": nome, "espera": fim(p.espera), "cena": p.cena,
        "ok": ok, "detalhe": detalhe,
    })
}

fn fim(f: Fim) -> &'static str {
    match f {
        Fim::Vitoria => "vitoria",
        Fim::Derrota => "derrota",
    }
}

fn nome_no_projeto(arquivo: &Path) -> String {
    let n = arquivo.file_name().unwrap_or_default();
    format!("testes/{}", n.to_string_lossy())
}

/// Critérios `partidas`, `vence` e `perde` a partir da saída da ferramenta, e as cenas vencidas.
pub(crate) fn avaliar(
    s: &Saida,
) -> (
    [(&'static str, &'static str, Result<String, String>); 3],
    Vec<Option<String>>,
) {
    let vazia = Vec::new();
    let v = s.dados["partidas"].as_array().unwrap_or(&vazia);
    let todas = if s.erro {
        Err(s.texto.clone())
    } else if v.is_empty() {
        Err(
            "faltam partidas: crie `testes/vencer.partida.ron` e `testes/perder.partida.ron`"
                .into(),
        )
    } else if v.iter().all(|p| p["ok"] == true) {
        Ok(format!(
            "{} de {} terminaram no fim esperado",
            v.len(),
            v.len()
        ))
    } else {
        Err(s.texto.clone())
    };
    let com = |f: &str| {
        let nomes: Vec<&str> = v
            .iter()
            .filter(|p| p["ok"] == true && p["espera"] == f)
            .filter_map(|p| p["arquivo"].as_str())
            .collect();
        if nomes.is_empty() {
            Err(format!(
                "nenhuma partida termina em {f} pelas regras do jogo"
            ))
        } else {
            Ok(nomes.join(", "))
        }
    };
    let mut cenas: Vec<Option<String>> = Vec::new();
    for p in v
        .iter()
        .filter(|p| p["espera"] == "vitoria" && p["ok"] == true)
    {
        let c = p["cena"].as_str().map(str::to_string);
        if !cenas.contains(&c) {
            cenas.push(c);
        }
    }
    (
        [
            ("partidas", "Partidas gravadas", todas),
            ("vence", "Vence", com("vitoria")),
            ("perde", "Perde", com("derrota")),
        ],
        cenas,
    )
}

/// Conteúdo dos testes do projeto, para comparar no fim do pedido.
pub(crate) type Retrato = BTreeMap<String, String>;

pub(crate) fn retrato(projeto: &Path) -> Retrato {
    partidas_do_projeto(projeto)
        .into_iter()
        .filter_map(|a| Some((nome_no_projeto(&a), std::fs::read_to_string(&a).ok()?)))
        .collect()
}

/// O que mudou nas partidas, para a pessoa conferir. Vazio = nada.
pub(crate) fn mudancas(antes: &Retrato, depois: &Retrato) -> Vec<String> {
    let mut v = Vec::new();
    for (nome, texto) in depois {
        match antes.get(nome) {
            None => v.push(format!("{nome}: criada")),
            Some(a) if a != texto => v.push(format!("{nome}: {}", comparar(a, texto))),
            _ => {}
        }
    }
    for nome in antes.keys().filter(|n| !depois.contains_key(*n)) {
        v.push(format!(
            "{nome}: apagada (ATENÇÃO: o jogo passou a ser menos testado)"
        ));
    }
    v
}

fn conferencias(p: &Partida) -> usize {
    p.passos
        .iter()
        .filter(|p| matches!(p, Passo::Conferir { .. } | Passo::Esperar { .. }))
        .count()
}

fn comparar(antes: &str, depois: &str) -> String {
    let (Ok(a), Ok(d)) = (Partida::de_texto(antes), Partida::de_texto(depois)) else {
        return "alterada".into();
    };
    let mut partes = Vec::new();
    let mut frouxa = false;
    if a.espera != d.espera {
        partes.push(format!(
            "fim esperado de {} para {}",
            fim(a.espera),
            fim(d.espera)
        ));
        frouxa = true;
    }
    if a.cena != d.cena {
        partes.push("outra cena".into());
    }
    if a.limite_s != d.limite_s {
        partes.push(format!("limite de {} s para {} s", a.limite_s, d.limite_s));
        frouxa |= d.limite_s > a.limite_s;
    }
    let (ca, cd) = (conferencias(&a), conferencias(&d));
    if ca != cd {
        partes.push(format!("conferências de {ca} para {cd}"));
        frouxa |= cd < ca;
    }
    if a.passos.len() != d.passos.len() {
        partes.push(format!(
            "passos de {} para {}",
            a.passos.len(),
            d.passos.len()
        ));
    } else if a.passos != d.passos {
        partes.push("passos alterados".into());
    }
    if partes.is_empty() {
        return "só comentários ou formatação".into();
    }
    let t = partes.join(", ");
    if frouxa {
        format!("{t} (ATENÇÃO: pode ter ficado mais fácil de passar)")
    } else {
        t
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn p(limite: u32, passos: &str) -> String {
        format!("(version: 1, espera: Vitoria, limite_s: {limite}.0, passos: [{passos}])")
    }

    #[test]
    fn mudanca_que_afrouxa_e_destacada() {
        let conferir = "Conferir(condicao: \"true\"),";
        let r = |t: String| Retrato::from([("testes/a.partida.ron".to_string(), t)]);
        let antes = r(p(60, conferir));
        assert!(mudancas(&antes, &antes).is_empty());
        let m = mudancas(&antes, &r(p(90, "")));
        assert_eq!(m.len(), 1);
        assert!(
            m[0].contains("60 s para 90 s") && m[0].contains("ATENÇÃO"),
            "{m:?}"
        );
        let mais = mudancas(&antes, &r(p(60, &conferir.repeat(2))));
        assert!(!mais[0].contains("ATENÇÃO"), "{mais:?}");
        assert!(mudancas(&antes, &Retrato::new())[0].contains("apagada"));
        assert!(mudancas(&Retrato::new(), &antes)[0].contains("criada"));
    }

    #[test]
    fn exige_uma_que_vence_e_uma_que_perde() {
        let item = |f: &str, ok: bool| json!({ "arquivo": f, "espera": f, "ok": ok, "cena": "c" });
        let s = |v: Value| Saida {
            dados: json!({ "partidas": v }),
            ..Default::default()
        };
        let (c, cenas) = avaliar(&s(json!([item("vitoria", true), item("derrota", true)])));
        assert!(c.iter().all(|x| x.2.is_ok()));
        assert_eq!(cenas, [Some("c".to_string())]);
        let (c, _) = avaliar(&s(json!([item("vitoria", true), item("derrota", false)])));
        assert!(c[0].2.is_err() && c[1].2.is_ok() && c[2].2.is_err());
        let (c, cenas) = avaliar(&s(json!([])));
        assert!(c.iter().all(|x| x.2.is_err()) && cenas.is_empty());
    }
}
