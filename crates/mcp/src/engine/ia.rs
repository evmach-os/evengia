//! Grupo IA e projeto, parte de IA (crate `agents`): rascunho de fase por IA (motor-llm local ou
//! planejador por regras) aplicado com autor Claude, teste automático de fases (playtest) e
//! experimentos longos em segundo plano (neuroevolução, estratégia de evolução, playtest, eras).

use std::sync::Arc;
use std::time::Duration;

use agents::builder::{Backend, ContextoProjeto, Rascunho, construir, construir_com_motor};
use agents::experimentos::{Experimentos, TipoExperimento};
use agents::playtest::{PlaytestConfig, executar as executar_playtest};
use parking_lot::Mutex;
use serde_json::{Value, json};
use world::Author;

use super::util::*;
use super::{Ctx, ferramenta, saida_aplicada};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::IaProjeto;

/// Estado das ferramentas de IA (rascunho pendente e gerente de experimentos).
#[derive(Default)]
pub(crate) struct EstadoIa {
    rascunho: Mutex<Option<Rascunho>>,
    experimentos: Mutex<Option<Arc<Experimentos>>>,
}

impl EstadoIa {
    fn experimentos(&self, raiz: &std::path::Path) -> Result<Arc<Experimentos>, ToolError> {
        let mut g = self.experimentos.lock();
        if let Some(e) = g.as_ref() {
            return Ok(e.clone());
        }
        let e = Arc::new(
            Experimentos::abrir(raiz).map_err(|e| ToolError::new(format!("experimentos: {e}")))?,
        );
        *g = Some(e.clone());
        Ok(e)
    }
}

/// Rascunho de fase pelo `Motor` do projeto; sem motor (`None`), pelas regras locais. O gasto da
/// conversa é reservado dentro do `Motor`, pelo `Fiscal`. Bloqueia.
pub fn construir_rascunho(
    pedido: &str,
    ctx: &ContextoProjeto,
    motor: Option<&motor::Motor>,
) -> Result<Rascunho, String> {
    match motor {
        Some(m) => construir_com_motor(pedido, ctx, m),
        None => construir(pedido, ctx, &Backend::Regras),
    }
    .map_err(|e| e.to_string())
}

fn raiz(c: &Ctx) -> std::path::PathBuf {
    std::path::PathBuf::from(c.sandbox.raiz_exibicao())
}

pub(super) fn ferramentas(c: &Ctx, estado: Arc<EstadoIa>) -> Vec<ToolDef> {
    let e1 = estado.clone();
    let e2 = estado.clone();
    let e3 = estado.clone();
    let e4 = estado.clone();
    let e5 = estado;
    vec![
        ferramenta(
            c,
            "ia_rascunho_fase",
            G,
            "Rascunho de fase por IA",
            "Transforma um pedido em texto num rascunho de fase: mudanças numeradas, sem aplicar. Usa o motor-llm local ou, sem ele, regras. Aplique com `ia_rascunho_aplicar`.",
            objeto(
                json!({
                    "pedido": { "type": "string" },
                    "backend": { "type": "string", "enum": ["automatico", "regras"], "description": "Padrão: automatico." }
                }),
                &["pedido"],
                false,
            ),
            move |c, a, _ctx| {
                let estado = e1.clone();
                async move {
                    let pedido = texto(&a, "pedido")?.to_string();
                    let regras = texto_opcional(&a, "backend") == Some("regras");
                    let h = c.fonte.obter().await?;
                    let motor = c.motor.clone().filter(|_| !regras);
                    let r = tokio::task::spawn_blocking(move || {
                        construir_rascunho(&pedido, &ContextoProjeto::da_engine(&h), motor.as_ref())
                    })
                    .await
                    .map_err(|e| ToolError::new(format!("construção interrompida: {e}")))?
                    .map_err(|e| ToolError::new(format!("construção por IA: {e}")))?;
                    let texto = format!(
                        "Rascunho ({}): {}\n{}{}\nAplique com `ia_rascunho_aplicar` (todas ou os índices escolhidos).",
                        r.backend,
                        r.resumo,
                        r.lista(),
                        if r.avisos.is_empty() { String::new() } else { format!("\nAvisos: {}", r.avisos.join("; ")) }
                    );
                    let dados = serde_json::to_value(&r).unwrap_or(Value::Null);
                    *estado.rascunho.lock() = Some(r);
                    Ok(ToolOutput::texto_e_json(texto, dados))
                }
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "ia_rascunho_aplicar",
            G,
            "Aplicar rascunho de fase",
            "Aplica as mudanças do último rascunho, todas ou as de `indices` (a partir de 1).",
            objeto(
                json!({ "indices": { "type": "array", "items": { "type": "integer", "minimum": 1 } } }),
                &[],
                false,
            ),
            move |c, a, _ctx| {
                let estado = e2.clone();
                async move {
                    let mut r = estado
                        .rascunho
                        .lock()
                        .take()
                        .ok_or_else(|| ToolError::new("não há rascunho pendente: use `ia_rascunho_fase` primeiro"))?;
                    match a.get("indices").and_then(Value::as_array) {
                        Some(l) => {
                            for i in l.iter().filter_map(Value::as_u64) {
                                if i == 0 || !r.aceitar(i as usize - 1) {
                                    *estado.rascunho.lock() = Some(r);
                                    return Err(ToolError::new(format!("índice {i} fora do rascunho")));
                                }
                            }
                        }
                        None => r.aceitar_todas(),
                    }
                    let ops: Vec<world::SceneOp> = r
                        .operacoes
                        .iter()
                        .filter(|m| m.aceita == Some(true))
                        .map(|m| m.op.clone())
                        .collect();
                    if ops.is_empty() {
                        return Err(ToolError::new("nenhuma mudança escolhida"));
                    }
                    let n = ops.len();
                    let res = c.mudar(move |e| e.apply_ops(ops, Author::Claude, false)).await?;
                    Ok(saida_aplicada(&format!("{n} mudança(s) do rascunho aplicada(s), uma por passo de desfazer"), &res))
                }
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "ia_playtest",
            G,
            "Teste automático da fase",
            "Agentes jogam a cena sem janela, muitas vezes em paralelo, e devolvem vitórias, tempo, causas de derrota e onde travam. Salve a cena antes. Para muitas partidas, `experimento_iniciar`.",
            objeto(
                json!({
                    "cena": { "type": "string" },
                    "partidas": { "type": "integer", "minimum": 1, "maximum": 512, "description": "Padrão: 16." },
                    "tempo_max_s": { "type": "number", "exclusiveMinimum": 0, "description": "Por partida (padrão: 60)." },
                    "seed": { "type": "integer", "minimum": 0 },
                    "config": { "type": "object", "description": "Outros campos de `PlaytestConfig`, mesclados por cima." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let raiz = raiz(&c);
                let atual = c.ler(|e| Ok(e.scene_path().to_string())).await?;
                let mut cfg = serde_json::to_value(PlaytestConfig::new(&raiz)).unwrap_or_default();
                cfg["cena"] = json!(texto_opcional(&a, "cena").unwrap_or(&atual));
                cfg["partidas"] = json!(inteiro_opcional(&a, "partidas").unwrap_or(16));
                cfg["tempo_max_s"] = json!(numero_ou(&a, "tempo_max_s", 60.0));
                if let Some(s) = inteiro_opcional(&a, "seed") {
                    cfg["seed"] = json!(s);
                }
                if let Some(extra) = a.get("config") {
                    mesclar(&mut cfg, extra);
                }
                let cfg: PlaytestConfig = crate::campos::ler(&cfg, "config")?;
                let rel = tokio::task::spawn_blocking(move || executar_playtest(&cfg))
                    .await
                    .map_err(|e| ToolError::new(format!("playtest interrompido: {e}")))?
                    .map_err(|e| ToolError::new(format!("playtest: {e}")))?;
                Ok(ToolOutput::texto_e_json(
                    rel.texto(),
                    json!({
                        "partidas": rel.partidas, "vitorias": rel.vitorias, "derrotas": rel.derrotas,
                        "tempo_esgotado": rel.tempo_esgotado, "venceu_pct": rel.venceu_pct,
                        "perdeu_pct": rel.perdeu_pct, "causas_derrota": rel.causas_derrota,
                    }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "experimento_iniciar",
            G,
            "Iniciar experimento",
            "Começa um experimento longo em segundo plano: `playtest`, `eras` (cena, anos_por_bloco, blocos), `neuroevolucao` ou `estrategia`. Acompanhe com `experimento_estado`.",
            objeto(
                json!({
                    "tipo": { "type": "string", "enum": ["playtest", "eras", "neuroevolucao", "estrategia"] },
                    "config": { "type": "object" }
                }),
                &["tipo"],
                false,
            ),
            move |c, a, _ctx| {
                let estado = e3.clone();
                async move {
                    let raiz = raiz(&c);
                    let tipo = texto(&a, "tipo")?.to_string();
                    let config = a.get("config").cloned().unwrap_or(json!({}));
                    let variante = match tipo.as_str() {
                        "playtest" => {
                            let mut base = serde_json::to_value(PlaytestConfig::new(&raiz)).unwrap_or_default();
                            mesclar(&mut base, &config);
                            json!({ "Playtest": base })
                        }
                        "eras" => json!({ "Eras": config }),
                        "neuroevolucao" => json!({ "Neuroevolucao": config }),
                        _ => json!({ "Estrategia": config }),
                    };
                    let t: TipoExperimento = crate::campos::ler(&variante, "config")?;
                    let exps = estado.experimentos(&raiz)?;
                    let id = exps.iniciar(t).map_err(|e| ToolError::new(format!("experimento: {e}")))?;
                    Ok(ToolOutput::texto_e_json(
                        format!("Experimento '{id}' ({tipo}) iniciado em segundo plano."),
                        json!({ "id": id }),
                    ))
                }
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "experimento_estado",
            G,
            "Estado dos experimentos",
            "Progresso de um experimento ou, sem `id`, a lista. `esperar_s` espera; `resultado` traz o resumo final.",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "esperar_s": { "type": "number", "minimum": 0, "maximum": 600 },
                    "resultado": { "type": "boolean" }
                }),
                &[],
                false,
            ),
            move |c, a, _ctx| {
                let estado = e4.clone();
                async move {
                    let exps = estado.experimentos(&raiz(&c))?;
                    let Some(id) = texto_opcional(&a, "id").map(str::to_string) else {
                        let lista = exps.listar();
                        return Ok(ToolOutput::texto_e_json(
                            if lista.is_empty() {
                                "Nenhum experimento.".to_string()
                            } else {
                                lista
                                    .iter()
                                    .map(|x| format!("{} [{}] {:?} {:.0}% — {}", x.id, x.tipo, x.situacao, x.progresso * 100.0, x.mensagem))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            },
                            json!({ "experimentos": serde_json::to_value(&lista).unwrap_or_default() }),
                        ));
                    };
                    let espera = numero_ou(&a, "esperar_s", 0.0);
                    let resultado = booleano(&a, "resultado", false);
                    let r = tokio::task::spawn_blocking(move || {
                        if espera > 0.0 {
                            exps.esperar(&id, Duration::from_secs_f64(espera))?;
                        }
                        if resultado {
                            exps.resultado(&id).map(|r| serde_json::to_value(&r).unwrap_or_default())
                        } else {
                            exps.estado(&id).map(|r| serde_json::to_value(&r).unwrap_or_default())
                        }
                    })
                    .await
                    .map_err(|e| ToolError::new(format!("consulta interrompida: {e}")))?
                    .map_err(|e| ToolError::new(format!("experimento: {e}")))?;
                    Ok(ToolOutput::json(r))
                }
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "experimento_parar",
            G,
            "Parar experimento",
            "Cancela um experimento em andamento (o que já foi gravado fica).",
            objeto(json!({ "id": { "type": "string" } }), &["id"], false),
            move |c, a, _ctx| {
                let estado = e5.clone();
                async move {
                    let id = texto(&a, "id")?.to_string();
                    let exps = estado.experimentos(&raiz(&c))?;
                    let s = exps.parar(&id).map_err(|e| ToolError::new(format!("experimento: {e}")))?;
                    Ok(ToolOutput::texto(format!("Experimento '{}' {:?}.", s.id, s.situacao)))
                }
            },
        )
        .aditiva(),
    ]
}
