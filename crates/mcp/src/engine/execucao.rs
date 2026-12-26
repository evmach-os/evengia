//! Grupo Execução: tocar, pausar, avançar, voltar no tempo, acelerar, rodar uma fase em headless,
//! mandar ações nomeadas a um personagem, interações, diálogos, músculos e replays.

use api::ActionInput;
use glam::Vec2;
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::fase::{AcaoAgendada, rodar_fase_com};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Execucao;

fn estado_texto(s: &api::SimState) -> String {
    format!(
        "{} · passo {} · {:.2} s · velocidade ×{} · {} partículas",
        if s.tocando { "Tocando" } else { "Pausada" },
        s.passo,
        s.tempo_s,
        s.velocidade,
        s.particulas
    )
}

fn estado_json(s: &api::SimState) -> Value {
    json!({ "tocando": s.tocando, "passo": s.passo, "tempo_s": s.tempo_s, "velocidade": s.velocidade, "particulas": s.particulas })
}

fn eixo_de(a: &Value) -> Result<Vec2, ToolError> {
    match a.get("eixo") {
        None | Some(Value::Null) => Ok(Vec2::ZERO),
        Some(Value::Array(l)) if l.len() == 2 => Ok(Vec2::new(
            l[0].as_f64().unwrap_or(0.0) as f32,
            l[1].as_f64().unwrap_or(0.0) as f32,
        )),
        Some(_) => Err(ToolError::new("`eixo` deve ser [x, y]")),
    }
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "sim_tocar",
            G,
            "Tocar simulação",
            "Começa a simulação em tempo real × velocidade (o jogo roda: gravidade, clima, corpos, regras).",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                super::mudancas::tentou();
                let s = c.mudar(|e| Ok(e.play())).await?;
                Ok(ToolOutput::texto_e_json(estado_texto(&s), estado_json(&s)))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "sim_pausar",
            G,
            "Pausar simulação",
            "Pausa a simulação.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                super::mudancas::tentou();
                let s = c.mudar(|e| Ok(e.pause())).await?;
                Ok(ToolOutput::texto_e_json(estado_texto(&s), estado_json(&s)))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "sim_passo",
            G,
            "Avançar passos",
            "Avança a simulação um número de passos fixos (a 60 Hz, 60 passos = 1 s), mesmo pausada.",
            objeto(
                json!({ "passos": { "type": "integer", "minimum": 1, "maximum": 36000, "description": "Padrão: 1." } }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let n = inteiro_opcional(&a, "passos").unwrap_or(1) as u32;
                let inicio = std::time::Instant::now();
                let s = c.mudar(move |e| Ok(e.step(n))).await?;
                Ok(ToolOutput::texto_e_json(
                    format!("{n} passo(s) em {:.0} ms. {}", inicio.elapsed().as_secs_f64() * 1000.0, estado_texto(&s)),
                    estado_json(&s),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "sim_voltar",
            G,
            "Voltar no tempo",
            "Volta a simulação alguns passos (restaura o snapshot automático mais próximo e simula de novo com as mesmas entradas). Pausa antes. Precisa do voltar no tempo ligado (editor).",
            objeto(json!({ "passos": { "type": "integer", "minimum": 1 } }), &["passos"], false),
            |c, a, _ctx| async move {
                let n = inteiro_opcional(&a, "passos").unwrap_or(1) as u32;
                let s = c.mudar(move |e| e.rewind(n)).await?;
                Ok(ToolOutput::texto_e_json(estado_texto(&s), estado_json(&s)))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "sim_velocidade",
            G,
            "Acelerar ou desacelerar",
            "Troca o multiplicador de tempo da simulação (0 < v ≤ 1000; 1 = tempo real).",
            objeto(json!({ "velocidade": { "type": "number", "exclusiveMinimum": 0, "maximum": 1000 } }), &["velocidade"], false),
            |c, a, _ctx| async move {
                let v = numero_ou(&a, "velocidade", 1.0) as f32;
                super::mudancas::tentou();
                let s = c.mudar(move |e| e.set_speed(v)).await?;
                Ok(ToolOutput::texto_e_json(estado_texto(&s), estado_json(&s)))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "fase_rodar_headless",
            G,
            "Rodar fase em headless",
            "Roda uma cena à parte, sem janela, pelo tempo pedido, com ações agendadas; devolve resultado, objetivos, métricas e eventos. Salve a cena antes.",
            objeto(
                json!({
                    "cena": { "type": "string", "description": "Cena do projeto (padrão: a aberta)." },
                    "segundos": { "type": "number", "exclusiveMinimum": 0, "maximum": 3600, "description": "Tempo simulado (padrão: 10)." },
                    "seed": { "type": "integer", "minimum": 0 },
                    "acoes": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "segundo": { "type": "number" }, "entidade": { "type": "string" }, "acao": { "type": "string" },
                                "valor": { "type": "number" }, "eixo": { "type": "array", "items": { "type": "number" } }
                            },
                            "required": ["entidade", "acao"]
                        }
                    },
                    "max_eventos": { "type": "integer", "minimum": 0, "maximum": 2000, "description": "Padrão: 100." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let (raiz, atual) = c.ler(|e| Ok((e.project().raiz.clone(), e.scene_path().to_string()))).await?;
                let cena = match texto_opcional(&a, "cena") {
                    Some(p) if !p.trim().is_empty() => c.sandbox.relativo(&c.sandbox.resolver(p)?),
                    _ => atual,
                };
                let segundos = numero_ou(&a, "segundos", 10.0);
                let seed = inteiro_opcional(&a, "seed");
                let max_eventos = inteiro_opcional(&a, "max_eventos").unwrap_or(100) as usize;
                let mut acoes = Vec::new();
                for (i, x) in a.get("acoes").and_then(Value::as_array).cloned().unwrap_or_default().iter().enumerate() {
                    let eixo = eixo_de(x)?;
                    acoes.push(AcaoAgendada {
                        segundo: x.get("segundo").and_then(Value::as_f64).unwrap_or(0.0),
                        entidade: x.get("entidade").and_then(Value::as_str).ok_or_else(|| ToolError::new(format!("ação {}: falta `entidade`", i + 1)))?.to_string(),
                        acao: x.get("acao").and_then(Value::as_str).ok_or_else(|| ToolError::new(format!("ação {}: falta `acao`", i + 1)))?.to_string(),
                        valor: x.get("valor").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                        eixo: [eixo.x, eixo.y],
                    });
                }
                // com as extensões da engine principal (políticas ONNX dos corpos de IA)
                let extensoes = c.extensoes.clone();
                let r = tokio::task::spawn_blocking(move || rodar_fase_com(&raiz, Some(&cena), segundos, seed, &acoes, max_eventos, extensoes))
                    .await
                    .map_err(|e| ToolError::new(format!("execução interrompida: {e}")))?
                    .map_err(|e| ToolError::new(format!("não foi possível rodar a fase: {e}")))?;
                Ok(ToolOutput::texto_e_json(
                    r.texto(),
                    serde_json::to_value(&r).unwrap_or(Value::Null),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "personagem_acao",
            G,
            "Ação nomeada para um personagem",
            "Manda uma ação de controle a uma entidade no mundo do editor (`andar` com eixo, `pular`, `interagir`...). `passos_depois` avança a simulação.",
            objeto(
                json!({
                    "entidade": { "type": "string" },
                    "acao": { "type": "string" },
                    "valor": { "type": "number", "description": "Botão (0/1) ou eixo (-1..1); padrão: 1." },
                    "eixo": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2 },
                    "params": { "type": "object" },
                    "passos_depois": { "type": "integer", "minimum": 0, "maximum": 36000 }
                }),
                &["entidade", "acao"],
                false,
            ),
            |c, a, _ctx| async move {
                let acao = ActionInput {
                    entidade: texto(&a, "entidade")?.to_string(),
                    acao: texto(&a, "acao")?.to_string(),
                    valor: numero_ou(&a, "valor", 1.0) as f32,
                    eixo: eixo_de(&a)?,
                    params: mapa_world(a.get("params"), "params")?,
                };
                let passos = inteiro_opcional(&a, "passos_depois").unwrap_or(0) as u32;
                let rotulo = format!("'{}' → {}", acao.acao, acao.entidade);
                let id = acao.entidade.clone();
                let (s, v) = c
                    .mudar(move |e| {
                        e.send_action(acao)?;
                        let s = if passos > 0 { e.step(passos) } else { e.state() };
                        Ok((s, e.entity(&id).ok()))
                    })
                    .await?;
                let pos = v
                    .as_ref()
                    .map(|v| format!(" '{}' em ({:.2}, {:.2}, {:.2}).", v.id, v.transform.translation.x, v.transform.translation.y, v.transform.translation.z))
                    .unwrap_or_default();
                Ok(ToolOutput::texto(format!("Ação {rotulo} enviada; {}.{pos}", estado_texto(&s))))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_interagir",
            G,
            "Interagir",
            "Executa uma interação de jogo de um ator (abrir porta, pegar item, falar), com alvo opcional. Sem `interacao`, lista as interações ao alcance.",
            objeto(
                json!({ "ator": { "type": "string" }, "interacao": { "type": "string" }, "alvo": { "type": "string" } }),
                &["ator"],
                false,
            ),
            |c, a, _ctx| async move {
                let ator = texto(&a, "ator")?.to_string();
                match texto_opcional(&a, "interacao").map(str::to_string) {
                    None => {
                        let lista = c.ler(move |e| Ok(e.interactions_for(&ator))).await?;
                        Ok(ToolOutput::texto(format!("{} interação(ões) ao alcance: {lista:?}", lista.len())))
                    }
                    Some(i) => {
                        let alvo = texto_opcional(&a, "alvo").map(str::to_string);
                        let r = c.mudar(move |e| e.interact(&ator, &i, alvo.as_deref())).await?;
                        Ok(ToolOutput::texto(format!("Interação feita: {r:?}")))
                    }
                }
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "dialogo_responder",
            G,
            "Responder diálogo",
            "No diálogo ativo, escolhe a opção (índice a partir de 0) ou, sem `opcao`, pula a fala atual.",
            objeto(json!({ "opcao": { "type": "integer", "minimum": 0 } }), &[], false),
            |c, a, _ctx| async move {
                let opcao = inteiro_opcional(&a, "opcao").map(|o| o as usize);
                let d = c
                    .mudar(move |e| {
                        match opcao {
                            Some(o) => e.choose(o)?,
                            None => e.advance_dialog()?,
                        }
                        Ok(e.dialog())
                    })
                    .await?;
                Ok(ToolOutput::json(json!({ "dialogo": serde_json::to_value(&d).unwrap_or(Value::Null) })))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_respawn",
            G,
            "Renascer",
            "Volta o jogador ao último checkpoint (ou ao nascimento).",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let cp = c.mudar(|e| e.respawn()).await?;
                Ok(ToolOutput::texto(format!("Renascido no checkpoint '{cp}'.")))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "entidade_despawn",
            G,
            "Tirar entidade do jogo em andamento",
            "Tira uma entidade (e os filhos) do jogo em andamento, como uma morte no jogo; a cena não muda (volta com `cena_carregar` vazio).",
            objeto(json!({ "id": { "type": "string" } }), &["id"], false),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let i2 = id.clone();
                c.mudar(move |e| e.despawn(&i2)).await?;
                Ok(ToolOutput::texto(format!("'{id}' saiu do mundo vivo.")))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "musculos_definir",
            G,
            "Ativar músculos",
            "Ativações (0..1) dos músculos de um corpo articulado, na ordem de `corpo_inspecionar`.",
            objeto(
                json!({ "id": { "type": "string" }, "ativacoes": { "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 } } }),
                &["id", "ativacoes"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let ativ: Vec<f32> = a
                    .get("ativacoes")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().filter_map(Value::as_f64).map(|x| x as f32).collect())
                    .unwrap_or_default();
                let n = ativ.len();
                let i2 = id.clone();
                c.mudar(move |e| e.set_muscles(&i2, ativ)).await?;
                Ok(ToolOutput::texto(format!("{n} ativação(ões) aplicada(s) em '{id}'.")))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "replay_gravar",
            G,
            "Gravar replay",
            "Começa (`iniciar`) ou termina (`parar`) a gravação de um replay determinístico (`.evengia/replays/` por padrão).",
            objeto(
                json!({ "acao": { "type": "string", "enum": ["iniciar", "parar"] }, "caminho": { "type": "string" } }),
                &["acao"],
                false,
            ),
            |c, a, ctx| async move {
                let caminho = texto_opcional(&a, "caminho").unwrap_or("").to_string();
                match texto(&a, "acao")? {
                    "iniciar" => {
                        // o arquivo só é gravado no `parar`
                        let c2 = caminho.clone();
                        let destino = c.ler(move |e| e.replay_path(&c2)).await?;
                        ctx.desfazer().antes_de_gravar(&destino)?;
                        let p = c.mudar(move |e| e.start_replay_recording(&caminho)).await?;
                        Ok(ToolOutput::texto(format!("Gravando replay em {}.", crate::sandbox::caminho_exibicao(&p))))
                    }
                    _ => {
                        let r = c.mudar(|e| e.stop_replay_recording()).await?;
                        ctx.desfazer().depois_de_gravar(&r.caminho);
                        Ok(ToolOutput::texto_e_json(
                            format!("Replay gravado: {} ({} passos, hash final {:016x}).", crate::sandbox::caminho_exibicao(&r.caminho), r.passos, r.hash_final),
                            json!({ "caminho": crate::sandbox::caminho_exibicao(&r.caminho), "passos": r.passos, "seed": r.seed }),
                        ))
                    }
                }
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "replay_reproduzir",
            G,
            "Reproduzir replay",
            "Reproduz um replay no jogo em andamento (pausado) e confere os hashes: diz se a simulação foi idêntica e onde divergiu.",
            objeto(json!({ "caminho": { "type": "string" } }), &["caminho"], false),
            |c, a, _ctx| async move {
                let caminho = texto(&a, "caminho")?.to_string();
                let r = c.mudar(move |e| e.play_replay(&caminho)).await?;
                let rel = &r.relatorio;
                Ok(ToolOutput::texto_e_json(
                    format!("Replay {}.", rel.resumo()),
                    json!({ "passos": rel.passos, "identico": rel.ok(), "outro_motor": rel.outro_motor, "outra_fisica": rel.outra_fisica }),
                ))
            },
        )
        .destrutiva(),
    ]
}
